//! Running one admitted command under the execution guard, the same in both editions.
//!
//! The guard owns process-group confinement, the deadline signal and the reaping, and its proof is
//! the only authority on cleanup. An edition supplies the guard program and the identity its
//! proofs are framed with.

use crate::{GuardCleanCause, ProcessFacts, process_group_exists};
use contract::{ErrorCode, UuidV4};
use domain::DomainError;
use runtime::ExecutionFailure;
use serde::Serialize;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// What `/proc` says about a process a proof names.
pub struct ProcFacts;

impl ProcessFacts for ProcFacts {
    fn is_same_process(&self, pid: u32, start_ticks: u64) -> Result<bool, DomainError> {
        let path = PathBuf::from(format!("/proc/{pid}/stat"));
        match read_start_ticks(&path) {
            Ok(actual) => Ok(actual == start_ticks),
            Err(_) if !path.exists() => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn process_group_exists(&self, group: u32) -> Result<bool, DomainError> {
        process_group_exists(group)
    }
}

pub fn read_boot_id() -> Result<UuidV4, DomainError> {
    let value = fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map_err(|error| DomainError::os(ErrorCode::IoError, "cannot read boot id", &error))?;
    UuidV4::parse(value.trim().to_owned())
        .map_err(|_| DomainError::new(ErrorCode::IoError, "boot id is invalid"))
}

pub fn read_start_ticks(path: &Path) -> Result<u64, DomainError> {
    let stat = fs::read_to_string(path).map_err(|error| {
        DomainError::os(ErrorCode::IoError, "cannot read process identity", &error)
    })?;
    let close = stat
        .rfind(')')
        .ok_or_else(|| DomainError::new(ErrorCode::IoError, "process identity is invalid"))?;
    stat.get(close + 2..)
        .and_then(|tail| tail.split_whitespace().nth(19))
        .and_then(|value| value.parse().ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| DomainError::new(ErrorCode::IoError, "process start ticks are invalid"))
}

/// Whether one more proof fits the bounds recovery reads proofs under.
pub fn guard_proof_capacity_available(base: &Path) -> bool {
    let root = base.join("execution-guards");
    let boot_entries = match fs::read_dir(root) {
        Ok(entries) => match entries.collect::<Result<Vec<_>, _>>() {
            Ok(entries) => entries,
            Err(_) => return false,
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => return true,
        Err(_) => return false,
    };
    let mut count = 0_usize;
    let mut bytes = 0_u64;
    for boot_entry in boot_entries {
        if !fs::symlink_metadata(boot_entry.path()).is_ok_and(|metadata| metadata.is_dir()) {
            return false;
        }
        let entries = match fs::read_dir(boot_entry.path())
            .and_then(|entries| entries.collect::<Result<Vec<_>, _>>())
        {
            Ok(entries) => entries,
            Err(_) => return false,
        };
        for entry in entries {
            let name = match entry.file_name().into_string() {
                Ok(value) => value,
                Err(_) => return false,
            };
            if !name.ends_with(".proof") {
                continue;
            }
            let metadata = match fs::symlink_metadata(entry.path()) {
                Ok(metadata) if metadata.is_file() => metadata,
                _ => return false,
            };
            count = match count.checked_add(1) {
                Some(value) => value,
                None => return false,
            };
            bytes = match bytes.checked_add(metadata.len()) {
                Some(value) => value,
                None => return false,
            };
        }
    }
    count < crate::GUARD_PROOF_COUNT_LIMIT
        && bytes
            .checked_add(crate::GUARD_PROOF_LIMIT_BYTES as u64)
            .is_some_and(|value| value <= crate::GUARD_PROOF_TOTAL_LIMIT_BYTES)
}

/// The record that an execution could not prove descendant cleanup. The Runtime host observes it
/// and withdraws the execution capabilities, so no later admission starts new side effects while
/// the uncertainty stands (S-AUTH-001).
#[derive(Clone, Default)]
pub struct GuardQuarantine {
    flagged: Arc<AtomicBool>,
}

impl GuardQuarantine {
    pub fn observe(&self) {
        self.flagged.store(true, Ordering::SeqCst);
    }

    pub fn is_flagged(&self) -> bool {
        self.flagged.load(Ordering::SeqCst)
    }
}

/// The reading of one guard proof.
#[derive(Serialize)]
pub struct GuardSettlement {
    pub cleanup_verified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell_exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<GuardCleanCause>,
}

impl GuardSettlement {
    pub const UNVERIFIED: Self = Self {
        cleanup_verified: false,
        shell_exit_code: None,
        cause: None,
    };
}

/// The one owner of the proofs a Runtime instance writes: their directory, the identity they are
/// framed with, and the quarantine an unverified one raises.
#[derive(Clone)]
pub struct ExecutionGuard {
    pub base: PathBuf,
    pub boot_id: UuidV4,
    pub runtime_epoch: UuidV4,
    pub runtime_instance_id: UuidV4,
    pub quarantine: GuardQuarantine,
}

/// The failure of a step that sets up a process which never starts. Its I/O failure means the
/// request could not be executed; a resource limit or a more exact cause keeps its own code.
pub fn guard_setup_failure(error: DomainError) -> ExecutionFailure {
    ExecutionFailure {
        error: if error.code == ErrorCode::IoError {
            DomainError {
                code: ErrorCode::ExecutionFailed,
                ..error
            }
        } else {
            error
        },
        cleanup_verified: true,
    }
}

#[cfg(unix)]
pub use unix::{create_guard_directory, guard_command, guard_pipe};

#[cfg(unix)]
mod unix {
    use super::{
        ExecutionGuard, GuardSettlement, ProcFacts, guard_proof_capacity_available,
        guard_setup_failure,
    };
    use crate::{
        GuardClean, GuardCleanCause, GuardIdentity, GuardProofDirectory, GuardProofReader,
        GuardRecovery, artifact::sync_directory, classify_guard_proof, encode_guard_frame,
    };
    use contract::{ErrorCode, UuidV4};
    use domain::DomainError;
    use runtime::{
        CommandProcessCause, CommandProcessOutcome, CommandProcessRequest,
        CommandProcessSettlement, ExecutionFailure, LocalExecutionClaim,
    };
    use std::{
        fs,
        io::{self, Write},
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::{
                fs::{DirBuilderExt, OpenOptionsExt},
                process::{CommandExt, ExitStatusExt},
            },
        },
        path::{Path, PathBuf},
        process::{Child, Command, Stdio},
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc::{Receiver, RecvTimeoutError, channel},
        },
        thread,
        time::{Duration, Instant},
    };

    const CANCEL_SIGNAL: i32 = libc::SIGTERM;
    const TIMEOUT_SIGNAL: i32 = libc::SIGALRM;
    /// The guard's own cleanup budget after a signal is five seconds; this is that budget plus one
    /// poll cycle, after which the guard is no longer trusted to report a verified cleanup.
    const GUARD_SETTLE_MS: u64 = 6_000;
    const PROOF_SETTLE_MS: u64 = 5_000;
    /// One stream reaches end-of-file when the guard and its group release the write ends they
    /// own, so this window normally closes on its own.
    const STREAM_EOF_WAIT_MS: u64 = 2_000;
    const STREAM_STOP_WAIT_MS: u64 = 500;
    const DRAIN_POLL_MS: i32 = 25;
    const REAP_POLL_MS: u64 = 20;
    const READ_CHUNK_BYTES: usize = 16_384;

    struct Reaped {
        exit_code: Option<i32>,
        timed_out: bool,
    }

    struct BoundedStream {
        bytes: Vec<u8>,
        truncated: bool,
    }

    /// Where the bounded prefix of a stream goes.
    enum Sink {
        /// The answer; what arrives also shows as the progress of this execution.
        Memory(Vec<u8>, UuidV4),
        /// A Runtime-owned private file, with no copy in memory.
        File(fs::File),
    }

    /// The guard program started for `program`. The child alone inherits `proof` and `lifetime`,
    /// and starts with the signals blocked that the guard waits for.
    pub fn guard_command(
        guard_path: &Path,
        proof: &fs::File,
        lifetime: &fs::File,
        program: impl AsRef<std::ffi::OsStr>,
    ) -> Command {
        let proof = proof.as_raw_fd();
        let lifetime = lifetime.as_raw_fd();
        let mut command = Command::new(guard_path);
        command
            .arg("--proof-fd")
            .arg(proof.to_string())
            .arg("--lifetime-fd")
            .arg(lifetime.to_string())
            .arg("--")
            .arg(program);
        // SAFETY: the closure only makes async-signal-safe system calls.
        unsafe {
            command.pre_exec(move || {
                block_guard_termination_signals()?;
                clear_cloexec(proof)?;
                clear_cloexec(lifetime)
            });
        }
        command
    }

    pub fn guard_pipe() -> Result<(fs::File, fs::File), DomainError> {
        let mut ends = [0_i32; 2];
        if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return Err(os("cannot create command pipe")(io::Error::last_os_error()));
        }
        Ok(unsafe {
            (
                fs::File::from_raw_fd(ends[0]),
                fs::File::from_raw_fd(ends[1]),
            )
        })
    }

    pub fn create_guard_directory(base: &Path, directory: &Path) -> Result<(), DomainError> {
        let root = base.join("execution-guards");
        for (parent, path) in [(base, root.as_path()), (root.as_path(), directory)] {
            match fs::DirBuilder::new().mode(0o700).create(path) {
                Ok(()) => sync_directory(parent)?,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(os("cannot create execution guard directory")(error)),
            }
        }
        sync_directory(directory)
    }

    impl ExecutionGuard {
        fn directory(&self) -> PathBuf {
            self.base
                .join("execution-guards")
                .join(self.boot_id.as_str())
        }

        fn proof_path(&self, execution_id: &UuidV4) -> PathBuf {
            self.directory()
                .join(format!("{}.proof", execution_id.as_str()))
        }

        pub fn identity(&self, execution_id: &UuidV4) -> GuardIdentity {
            GuardIdentity {
                runtime_epoch: self.runtime_epoch.clone(),
                runtime_instance_id: self.runtime_instance_id.clone(),
                execution_id: execution_id.clone(),
                boot_id: self.boot_id.clone(),
            }
        }

        /// Writes the identity frame and returns the proof the guard must inherit. The header is
        /// the whole proof until the guard records a start, which is what makes an aborted proof
        /// distinguishable from an unsettled one.
        pub fn prepare(&self, execution_id: &UuidV4) -> Result<fs::File, DomainError> {
            if self.quarantine.is_flagged() || !guard_proof_capacity_available(&self.base) {
                return Err(DomainError::new(
                    ErrorCode::ResourceLimit,
                    "execution guard proof admission rejected",
                ));
            }
            let directory = self.directory();
            create_guard_directory(&self.base, &directory)?;
            let header = encode_guard_frame(&self.identity(execution_id))?;
            let proof_path = self.proof_path(execution_id);
            let mut proof = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&proof_path)
                .map_err(os("cannot create execution guard proof"))?;
            if let Err(error) = proof.write_all(&header).and_then(|()| proof.sync_all()) {
                drop(proof);
                let _ = fs::remove_file(proof_path);
                let _ = sync_directory(&directory);
                return Err(os("guard proof header write failed")(error));
            }
            Ok(proof)
        }

        /// Reads the guard's own durable verdict for one execution. The proof is the only
        /// authority: a missing or partial frame is unverified, never a clean run. A guard that has
        /// not started by the end of the wait may no longer do so.
        pub fn settle(&self, execution_id: &UuidV4) -> Result<GuardSettlement, DomainError> {
            let identity = self.identity(execution_id);
            let deadline = Instant::now() + Duration::from_millis(PROOF_SETTLE_MS);
            let recovery = loop {
                let bytes = GuardProofDirectory::new(&self.base)
                    .read_proof(&self.boot_id, execution_id)?
                    .unwrap_or_default();
                let recovery = classify_guard_proof(
                    self.boot_id.as_str(),
                    &self.boot_id,
                    &identity,
                    &bytes,
                    &ProcFacts,
                )?;
                if matches!(recovery, GuardRecovery::Clean { .. }) || Instant::now() >= deadline {
                    break recovery;
                }
                thread::sleep(Duration::from_millis(REAP_POLL_MS));
            };
            let clean = match recovery {
                GuardRecovery::Clean { clean: Some(clean) } => clean,
                _ if self.seal(execution_id)? => GuardClean {
                    shell_exit_code: None,
                    cause: GuardCleanCause::OwnerLost,
                },
                _ => {
                    self.quarantine.observe();
                    return Ok(GuardSettlement::UNVERIFIED);
                }
            };
            self.remove(execution_id)?;
            Ok(GuardSettlement {
                cleanup_verified: true,
                shell_exit_code: clean.shell_exit_code,
                cause: Some(clean.cause),
            })
        }

        /// Retires a proof whose guard never recorded a start, and none can after this.
        pub fn abort(&self, execution_id: &UuidV4) -> Result<bool, DomainError> {
            if !self.seal(execution_id)? {
                return Ok(false);
            }
            self.remove(execution_id)?;
            Ok(true)
        }

        fn seal(&self, execution_id: &UuidV4) -> Result<bool, DomainError> {
            GuardProofDirectory::new(&self.base).seal_unstarted(&self.boot_id, execution_id)
        }

        fn remove(&self, execution_id: &UuidV4) -> Result<(), DomainError> {
            fs::remove_file(self.proof_path(execution_id))
                .map_err(os("cannot remove execution guard proof"))?;
            sync_directory(&self.directory())
        }

        /// Reports a pre-start failure. A proof that is still exactly its identity frame proves no
        /// process was started, so the failure is verified; anything else has to settle before it
        /// is trusted.
        fn unstarted(&self, execution_id: &UuidV4, error: DomainError) -> ExecutionFailure {
            let aborted = self.abort(execution_id).unwrap_or(false);
            let cleanup_verified = aborted
                || self
                    .settle(execution_id)
                    .is_ok_and(|settlement| settlement.cleanup_verified);
            ExecutionFailure {
                error,
                cleanup_verified,
            }
        }

        /// Runs one already-admitted command as this process's own identity, with its standard
        /// output in the answer or in `stdout_file`.
        pub fn run(
            &self,
            guard_path: &Path,
            execution_id: &UuidV4,
            request: CommandProcessRequest,
            claim: &LocalExecutionClaim,
            stdout_file: Option<fs::File>,
        ) -> Result<CommandProcessSettlement, ExecutionFailure> {
            let (stdout_read, stdout_write) = guard_pipe().map_err(guard_setup_failure)?;
            let (stderr_read, stderr_write) = guard_pipe().map_err(guard_setup_failure)?;
            let (stdin_child, stdin_source) = match request.stdin {
                Some(bytes) => {
                    let (read, write) = guard_pipe().map_err(guard_setup_failure)?;
                    (read, Some((write, bytes)))
                }
                None => (
                    fs::File::open("/dev/null")
                        .map_err(os("cannot open command input"))
                        .map_err(guard_setup_failure)?,
                    None,
                ),
            };
            let (lifetime_read, lifetime_write) = guard_pipe().map_err(guard_setup_failure)?;
            let proof = self.prepare(execution_id).map_err(guard_setup_failure)?;

            let mut command = guard_command(guard_path, &proof, &lifetime_read, &request.program);
            command
                .args(&request.arguments)
                .stdin(Stdio::from(stdin_child))
                .stdout(Stdio::from(stdout_write))
                .stderr(Stdio::from(stderr_write))
                .current_dir(request.cwd.as_deref().unwrap_or("/"));
            // It may have been cancelled while it waited for a thread.
            claim
                .checkpoint()
                .map_err(|error| self.unstarted(execution_id, error))?;
            let spawned = command.spawn();
            // `Command` keeps its `Stdio` handles for a possible second spawn. This run has exactly
            // one, so the parent's write ends go now and stream EOF follows the guard's lifetime.
            drop(command);
            drop(proof);
            drop(lifetime_read);
            let mut child = match spawned {
                Ok(child) => child,
                Err(error) => {
                    drop(lifetime_write);
                    return Err(self.unstarted(
                        execution_id,
                        DomainError::os(
                            ErrorCode::ExecutionFailed,
                            "cannot launch the execution guard",
                            &error,
                        ),
                    ));
                }
            };
            let Ok(pid) = i32::try_from(child.id()) else {
                drop(lifetime_write);
                return Err(self.unstarted(
                    execution_id,
                    DomainError::new(ErrorCode::InternalError, "command guard PID is invalid"),
                ));
            };

            let limit = usize::try_from(request.max_output_bytes).unwrap_or(usize::MAX);
            let stop = Arc::new(AtomicBool::new(false));
            let (sender, receiver) = channel();
            let memory = || {
                Sink::Memory(
                    Vec::with_capacity(limit.min(READ_CHUNK_BYTES)),
                    execution_id.clone(),
                )
            };
            for (is_stderr, input, sink) in [
                (
                    false,
                    stdout_read,
                    stdout_file.map_or_else(memory, Sink::File),
                ),
                (true, stderr_read, memory()),
            ] {
                let stop = Arc::clone(&stop);
                let sender = sender.clone();
                thread::spawn(move || {
                    let _ = sender.send((is_stderr, drain(input, limit, &stop, sink)));
                });
            }
            drop(sender);
            if let Some((mut writer, bytes)) = stdin_source {
                thread::spawn(move || {
                    // A command that closes its input early is not a failure.
                    let _ = writer.write_all(&bytes);
                });
            }

            let reaped = reap(&mut child, pid, request.timeout_ms, claim);
            drop(lifetime_write);
            // The threads are not waited for: a process that outlived its guard can hold a pipe open.
            let streams = collect_streams(&receiver, &stop);

            let settlement = self
                .settle(execution_id)
                .map_err(|error| ExecutionFailure {
                    error,
                    cleanup_verified: false,
                })?;
            let failed = |error| ExecutionFailure {
                error,
                cleanup_verified: settlement.cleanup_verified,
            };
            let reaped = reaped.map_err(failed)?;
            let (stdout, stderr) = streams.map_err(failed)?;
            let cause = match settlement.cause {
                Some(GuardCleanCause::Cancelled) => CommandProcessCause::Cancelled,
                Some(GuardCleanCause::Timeout) => CommandProcessCause::Timeout,
                Some(GuardCleanCause::OwnerLost) => CommandProcessCause::OwnerLost,
                _ if reaped.timed_out => CommandProcessCause::Timeout,
                _ => CommandProcessCause::Exited,
            };
            let exit_code = (cause == CommandProcessCause::Exited)
                .then(|| settlement.shell_exit_code.or(reaped.exit_code))
                .flatten();
            Ok(CommandProcessSettlement {
                outcome: CommandProcessOutcome {
                    cause,
                    exit_code,
                    stdout: stdout.bytes,
                    stdout_truncated: stdout.truncated,
                    stderr: stderr.bytes,
                    stderr_truncated: stderr.truncated,
                },
                cleanup_verified: settlement.cleanup_verified,
            })
        }
    }

    /// Waits for the guard while it stays reachable for cancellation and for the deadline. The
    /// guard turns both into verified cleanup, so this only escalates when the guard itself stops
    /// answering.
    fn reap(
        child: &mut Child,
        pid: i32,
        timeout_ms: u64,
        claim: &LocalExecutionClaim,
    ) -> Result<Reaped, DomainError> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut signalled: Option<Instant> = None;
        let mut timed_out = false;
        loop {
            if let Some(status) = child
                .try_wait()
                .map_err(os("cannot observe the execution guard"))?
            {
                return Ok(Reaped {
                    exit_code: status.code().or_else(|| status.signal().map(|s| 128 + s)),
                    timed_out,
                });
            }
            let now = Instant::now();
            if signalled.is_none() {
                let cancelled = claim.checkpoint().is_err();
                if cancelled || now >= deadline {
                    timed_out = !cancelled;
                    signal(
                        pid,
                        if cancelled {
                            CANCEL_SIGNAL
                        } else {
                            TIMEOUT_SIGNAL
                        },
                    );
                    signalled = Some(now);
                }
            }
            if signalled
                .is_some_and(|at| now.duration_since(at) >= Duration::from_millis(GUARD_SETTLE_MS))
            {
                // The guard owns the group and the proof; a guard that ignores its own budget can
                // no longer report verified cleanup for this run.
                signal(pid, libc::SIGKILL);
                let _ = child.wait();
                return Ok(Reaped {
                    exit_code: None,
                    timed_out,
                });
            }
            thread::sleep(Duration::from_millis(REAP_POLL_MS));
        }
    }

    fn os(reason: &'static str) -> impl Fn(io::Error) -> DomainError {
        move |error| DomainError::os(ErrorCode::IoError, reason, &error)
    }

    fn signal(pid: i32, signal: i32) {
        let _ = unsafe { libc::kill(pid, signal) };
    }

    fn clear_cloexec(fd: i32) -> io::Result<()> {
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn block_guard_termination_signals() -> io::Result<()> {
        let mut signals = unsafe { std::mem::zeroed::<libc::sigset_t>() };
        if unsafe { libc::sigemptyset(&mut signals) } != 0 {
            return Err(io::Error::last_os_error());
        }
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGALRM] {
            if unsafe { libc::sigaddset(&mut signals, signal) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        if unsafe { libc::sigprocmask(libc::SIG_BLOCK, &signals, std::ptr::null_mut()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Keeps the bounded prefix of one stream and reads on to end-of-file, so the writer is never
    /// blocked by this process.
    fn drain(
        input: fs::File,
        limit: usize,
        stop: &AtomicBool,
        mut sink: Sink,
    ) -> Result<BoundedStream, DomainError> {
        let fd = input.as_raw_fd();
        let mut kept = 0_usize;
        let mut truncated = false;
        let mut buffer = vec![0_u8; READ_CHUNK_BYTES];
        let mut stopped_at = None;
        loop {
            let stopped = stop.load(Ordering::Acquire);
            // What is still being written by then has no reader left.
            if stopped
                && stopped_at.get_or_insert_with(Instant::now).elapsed()
                    >= Duration::from_millis(STREAM_STOP_WAIT_MS)
            {
                return Err(DomainError::new(
                    ErrorCode::IoError,
                    "command output did not reach end-of-file",
                ));
            }
            let mut descriptor = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let ready =
                unsafe { libc::poll(&mut descriptor, 1, if stopped { 0 } else { DRAIN_POLL_MS }) };
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(os("cannot poll a command stream")(error));
            }
            if ready == 0 {
                if stopped {
                    break;
                }
                continue;
            }
            let count =
                unsafe { libc::read(fd, buffer.as_mut_ptr().cast::<libc::c_void>(), buffer.len()) };
            if count < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(os("cannot read a command stream")(error));
            }
            if count == 0 {
                break;
            }
            let chunk = &buffer[..usize::try_from(count).unwrap_or(buffer.len())];
            let take = chunk.len().min(limit - kept);
            match &mut sink {
                Sink::Memory(bytes, execution_id) => {
                    runtime::progress::command_output(execution_id.as_str(), chunk);
                    bytes.extend_from_slice(&chunk[..take]);
                }
                Sink::File(output) => output
                    .write_all(&chunk[..take])
                    .map_err(os("cannot write command output"))?,
            }
            kept += take;
            truncated |= chunk.len() > take;
        }
        let bytes = match sink {
            Sink::Memory(bytes, _) => bytes,
            Sink::File(output) => {
                output
                    .sync_all()
                    .map_err(os("cannot sync command output"))?;
                Vec::new()
            }
        };
        Ok(BoundedStream { bytes, truncated })
    }

    /// Collects both retained streams. A verified cleanup means the guard's group is gone, so each
    /// write end is closed and this window closes on its own; the stop flag only bounds the case
    /// where a stream outlives its owner, where the settle step already reports unverified cleanup
    /// and these bytes are never used.
    fn collect_streams(
        receiver: &Receiver<(bool, Result<BoundedStream, DomainError>)>,
        stop: &AtomicBool,
    ) -> Result<(BoundedStream, BoundedStream), DomainError> {
        let mut stdout = None;
        let mut stderr = None;
        let mut deadline = Instant::now() + Duration::from_millis(STREAM_EOF_WAIT_MS);
        let mut forced = false;
        loop {
            match (stdout.take(), stderr.take()) {
                (Some(out), Some(err)) => return Ok((out, err)),
                (out, err) => (stdout, stderr) = (out, err),
            }
            let now = Instant::now();
            if now >= deadline {
                if forced {
                    return Err(DomainError::new(
                        ErrorCode::IoError,
                        "command output did not reach end-of-file",
                    ));
                }
                stop.store(true, Ordering::Release);
                forced = true;
                deadline = now + Duration::from_millis(STREAM_STOP_WAIT_MS);
            }
            let wait = deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            match receiver.recv_timeout(wait) {
                Ok((true, Ok(stream))) => stderr = Some(stream),
                Ok((false, Ok(stream))) => stdout = Some(stream),
                Ok((_, Err(error))) => {
                    stop.store(true, Ordering::Release);
                    return Err(error);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    stop.store(true, Ordering::Release);
                    return Err(DomainError::new(
                        ErrorCode::IoError,
                        "command output reader stopped without a result",
                    ));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{guard_setup_failure, read_start_ticks};
    use contract::ErrorCode;
    use domain::DomainError;
    use std::fs;

    #[test]
    fn a_setup_io_failure_is_an_execution_failure_that_keeps_its_cause() {
        let failure = guard_setup_failure(DomainError::os(
            ErrorCode::IoError,
            "cannot create command pipe",
            &std::io::Error::from_raw_os_error(5),
        ));
        assert!(failure.cleanup_verified);
        assert_eq!(failure.error.code, ErrorCode::ExecutionFailed);
        assert_eq!(failure.error.reason, "cannot create command pipe");
        assert_eq!(failure.error.os_error, Some(5));

        let admission = guard_setup_failure(DomainError::new(ErrorCode::ResourceLimit, "x"));
        assert_eq!(admission.error.code, ErrorCode::ResourceLimit);
    }

    #[test]
    fn process_stat_parser_uses_field_twenty_two() {
        let path = std::env::temp_dir().join(format!("droidbridge-stat-{}", uuid::Uuid::new_v4()));
        fs::write(
            &path,
            "42 (name with spaces) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 12345 22",
        )
        .unwrap();
        assert_eq!(read_start_ticks(&path).unwrap(), 12345);
        fs::remove_file(path).unwrap();
    }

    /// Descriptors run out while a pipe is made, which is a limit and not a failed request.
    #[cfg(unix)]
    #[test]
    fn exhausted_descriptors_stay_a_resource_limit() {
        let exhausted = guard_setup_failure(DomainError::os(
            ErrorCode::IoError,
            "cannot create command pipe",
            &std::io::Error::from_raw_os_error(libc::EMFILE),
        ));
        assert_eq!(exhausted.error.code, ErrorCode::ResourceLimit);
    }
}
