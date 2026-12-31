use std::time::Duration;

pub mod stderr_log;

const RESTART_DELAYS_SECONDS: [u64; 6] = [1, 2, 4, 8, 16, 30];
const CLEAN_RUN: Duration = Duration::from_secs(300);

#[derive(Default)]
pub struct RestartBackoff {
    failure_index: usize,
}

impl RestartBackoff {
    pub fn after_run(&mut self, run_time: Duration) -> Duration {
        if run_time >= CLEAN_RUN {
            self.failure_index = 0;
        }
        let delay = Duration::from_secs(
            RESTART_DELAYS_SECONDS[self.failure_index.min(RESTART_DELAYS_SECONDS.len() - 1)],
        );
        self.failure_index = (self.failure_index + 1).min(RESTART_DELAYS_SECONDS.len() - 1);
        delay
    }
}

#[cfg(unix)]
pub mod process {
    use super::{RestartBackoff, stderr_log};
    use chrono::{SecondsFormat, Utc};
    use contract::{ErrorCode, UuidV4};
    use domain::DomainError;
    use persistence::{FaultFileStore, FaultRecord, FaultRole, StagedModule, UPDATE_AT_BOOT};
    use std::{
        fs,
        os::unix::process::{CommandExt, ExitStatusExt},
        path::{Path, PathBuf},
        process::{Child, Command, ExitCode, Stdio},
        thread,
        time::{Duration, Instant},
    };

    /// How long the daemon of a new version has to run without a restart, beside a Runtime that works.
    const PROOF_RUN: Duration = Duration::from_secs(10);
    const PROOF_TIMEOUT: Duration = Duration::from_secs(60);
    const POLL: Duration = Duration::from_millis(250);
    const END_WAIT: Duration = Duration::from_secs(10);

    pub fn main() -> ExitCode {
        // Magisk starts services with umask 0; the log and fault files are root's alone.
        unsafe { libc::umask(0o077) };
        match run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::from(1),
        }
    }

    fn run() -> Result<(), DomainError> {
        let executable = fs::canonicalize(
            std::env::current_exe().map_err(|_| error("cannot resolve supervisor executable"))?,
        )
        .map_err(|_| error("cannot canonicalize supervisor executable"))?;
        let module_root = executable
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| error("supervisor is outside a module root"))?
            .to_path_buf();
        if executable != module_root.join("bin/droidbridge-supervisor") {
            return Err(DomainError::new(
                ErrorCode::PermissionDenied,
                "supervisor executable is outside its module root",
            ));
        }
        let module_id = match module_root.file_name().and_then(|value| value.to_str()) {
            Some(id @ ("droidbridge" | "droidbridge_debug")) => id,
            _ => {
                return Err(DomainError::new(
                    ErrorCode::PermissionDenied,
                    "supervisor module identity is invalid",
                ));
            }
        };
        let daemon = fs::canonicalize(module_root.join("bin/droidbridged"))
            .map_err(|_| error("cannot resolve daemon executable"))?;
        if daemon != module_root.join("bin/droidbridged") {
            return Err(DomainError::new(
                ErrorCode::PermissionDenied,
                "daemon executable escapes its module root",
            ));
        }
        let canonical_base = PathBuf::from("/data/adb/droidbridge").join(module_id);
        let mut backoff = RestartBackoff::default();
        // An init-managed supervisor has a fixed process group and boot-parsed RC. Replacing
        // it with a child would make init restart the service and race the replacement.
        let mut update_at_boot = std::env::var_os(UPDATE_AT_BOOT).is_some();
        loop {
            // The daemon's stderr outlives the process that wrote it: it is the only record of a
            // panic, which the fault store reports as an exit code alone. The log lives in the
            // daemon's state base, which the daemon creates on its first start, so stderr is kept
            // once that base exists.
            let log_directory = canonical_base.is_dir().then(|| canonical_base.join("logs"));
            let started = Instant::now();
            let mut command = Command::new(&daemon);
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(if log_directory.is_some() {
                    Stdio::piped()
                } else {
                    Stdio::null()
                });
            if update_at_boot {
                command.env(UPDATE_AT_BOOT, "1");
            }
            unsafe {
                command.pre_exec(|| {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let mut child = match command.spawn() {
                Ok(child) => child,
                Err(spawn_error) => {
                    // A daemon that never started writes no stderr and leaves no fault record, so
                    // this line is the whole record of the failure.
                    if let Some(directory) = &log_directory {
                        let _ = stderr_log::append(
                            directory,
                            format!(
                                "droidbridge-supervisor: cannot spawn {}: {spawn_error}\n",
                                daemon.display()
                            )
                            .as_bytes(),
                        );
                    }
                    return Err(error("cannot supervise daemon"));
                }
            };
            let draining =
                child
                    .stderr
                    .take()
                    .zip(log_directory.clone())
                    .map(|(stderr, directory)| {
                        thread::spawn(move || stderr_log::drain(stderr, &directory))
                    });
            let status = child.wait().map_err(|_| error("cannot supervise daemon"))?;
            if let Some(draining) = draining {
                let _ = draining.join();
            }
            if status.success() && !update_at_boot {
                let failure = match StagedModule::of(&module_root)
                    .ok_or_else(|| std::io::ErrorKind::NotFound.into())
                    .and_then(|staged| {
                        hand_over(
                            &staged,
                            &module_root,
                            &StagedModule::replaced(&canonical_base),
                        )
                    }) {
                    Ok(()) => return Ok(()),
                    Err(failure) => failure,
                };
                if let Some(directory) = &log_directory {
                    let _ = stderr_log::append(
                        directory,
                        format!(
                            "droidbridge-supervisor: the update waits for the next boot: {failure}\n"
                        )
                        .as_bytes(),
                    );
                }
                update_at_boot = true;
                continue;
            }
            if canonical_base.is_dir() {
                let now = Utc::now();
                let record = FaultRecord {
                    record_id: new_uuid()?,
                    at: now.to_rfc3339_opts(SecondsFormat::Millis, true),
                    component: "droidbridge-supervisor".to_owned(),
                    code: "DAEMON_EXIT".to_owned(),
                    phase: "supervise".to_owned(),
                    product_version: env!("CARGO_PKG_VERSION").to_owned(),
                    boot_id: read_boot_id()?,
                    runtime_instance_id: None,
                    execution_id: None,
                    exit_code: status.code(),
                    signal: status.signal(),
                    repeat_count: 1,
                };
                let now_ms = u64::try_from(now.timestamp_millis())
                    .map_err(|_| error("supervisor clock is invalid"))?;
                let _ = FaultFileStore::new(&canonical_base, FaultRole::Supervisor)
                    .append(record, now_ms);
            }
            thread::sleep(backoff.after_run(started.elapsed()));
        }
    }

    /// Puts the staged version to work and answers once its daemon runs. One that does not start is
    /// taken back, because nobody else would be left to do it.
    fn hand_over(
        staged: &StagedModule,
        module_root: &Path,
        replaced: &Path,
    ) -> std::io::Result<()> {
        staged.apply(replaced)?;
        // Started as at boot, in the context the root manager gave this process.
        let tried = Command::new("/system/bin/sh")
            .arg(module_root.join("service.sh"))
            .current_dir(module_root)
            .stdin(Stdio::null())
            .spawn()
            .and_then(|mut service| {
                let daemon = module_root.join("bin/droidbridged");
                let proved = proves_itself(&mut service, &daemon, replaced);
                if proved.is_err() {
                    end(&mut service, &daemon);
                }
                proved
            });
        if let Err(failure) = tried {
            staged.undo(replaced)?;
            return Err(failure);
        }
        StagedModule::keep(replaced);
        Ok(())
    }

    fn proves_itself(service: &mut Child, daemon: &Path, replaced: &Path) -> std::io::Result<()> {
        let deadline = Instant::now() + PROOF_TIMEOUT;
        let mut running: Option<(u32, Instant)> = None;
        while Instant::now() < deadline {
            if let Some(status) = service.try_wait()? {
                return Err(std::io::Error::other(format!(
                    "the new version ended: {status}"
                )));
            }
            running = match (daemon_of(service.id(), daemon), running) {
                (Some(now), Some((known, since))) if now == known => {
                    if since.elapsed() >= PROOF_RUN && StagedModule::proved(replaced) {
                        return Ok(());
                    }
                    Some((known, since))
                }
                (now, _) => now.map(|now| (now, Instant::now())),
            };
            thread::sleep(POLL);
        }
        Err(std::io::Error::other("the new version did not start"))
    }

    /// The daemon that the supervisor `parent` runs now.
    fn daemon_of(parent: u32, daemon: &Path) -> Option<u32> {
        // Kernels of phones often leave out the list of a process's children.
        fs::read_dir("/proc")
            .ok()?
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
            .find(|process: &u32| {
                fs::read_link(format!("/proc/{process}/exe")).is_ok_and(|exe| exe == daemon)
                    && parent_of(*process) == Some(parent)
            })
    }

    fn parent_of(process: u32) -> Option<u32> {
        let stat = fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
        // The name before it may hold spaces and brackets.
        let (_, after_name) = stat.rsplit_once(')')?;
        after_name.split_whitespace().nth(1)?.parse().ok()
    }

    /// Ends a version that is taken back, and the daemon that its supervisor leaves behind.
    fn end(service: &mut Child, daemon: &Path) {
        let left = daemon_of(service.id(), daemon);
        let _ = service.kill();
        let _ = service.wait();
        // It is told to end as its supervisor does; its own cleanup comes first.
        let Some(left) = left.and_then(|left| libc::pid_t::try_from(left).ok()) else {
            return;
        };
        let deadline = Instant::now() + END_WAIT;
        while unsafe { libc::kill(left, 0) } == 0 {
            if Instant::now() >= deadline {
                unsafe { libc::kill(left, libc::SIGKILL) };
                return;
            }
            thread::sleep(POLL);
        }
    }

    fn read_boot_id() -> Result<UuidV4, DomainError> {
        let value = fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .map_err(|_| error("cannot read boot id"))?;
        UuidV4::parse(value.trim().to_owned()).map_err(|_| error("boot id is invalid"))
    }

    fn new_uuid() -> Result<UuidV4, DomainError> {
        UuidV4::parse(uuid::Uuid::new_v4().hyphenated().to_string())
            .map_err(|_| error("UUID generation failed"))
    }

    const fn error(reason: &'static str) -> DomainError {
        DomainError::new(ErrorCode::IoError, reason)
    }
}
