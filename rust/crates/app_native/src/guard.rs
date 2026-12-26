//! The App-UID execution guard scope.
//!
//! One guarded process owns exactly one proof whose identity is the Runtime instance
//! that admitted it. The APK Runtime host writes those proofs under one scope, so a
//! guarded command has a single proof-ownership path (S-AUTH-CMD-001, S-EXEC-001).

use contract::{ErrorCode, UuidV4};
use domain::DomainError;
use persistence::{ExecutionGuard, GuardQuarantine, read_boot_id};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};

/// The one guard this process runs App commands under, and its program once the App has bound it.
#[derive(Clone)]
pub(crate) struct GuardScope {
    pub(crate) guard: ExecutionGuard,
    guard_path: Arc<Mutex<Option<PathBuf>>>,
}

static GUARD_SCOPE: OnceLock<Mutex<Option<GuardScope>>> = OnceLock::new();

fn scope_slot() -> &'static Mutex<Option<GuardScope>> {
    GUARD_SCOPE.get_or_init(|| Mutex::new(None))
}

/// Publishes the scope this process is the guard owner under, so a proof always names
/// the Runtime instance that admitted it.
pub(crate) fn publish_scope(scope: GuardScope) -> Result<(), DomainError> {
    *scope_slot()
        .lock()
        .map_err(|_| DomainError::new(ErrorCode::InternalError, "guard scope lock failed"))? =
        Some(scope);
    Ok(())
}

pub(crate) fn scope() -> Result<GuardScope, DomainError> {
    scope_slot()
        .lock()
        .map_err(|_| DomainError::new(ErrorCode::InternalError, "guard scope lock failed"))?
        .clone()
        .ok_or_else(|| {
            DomainError::new(
                ErrorCode::CapabilityUnavailable,
                "execution guard scope is unavailable",
            )
        })
}

pub(crate) fn is_quarantined() -> bool {
    scope_slot().lock().ok().is_some_and(|slot| {
        slot.as_ref()
            .is_some_and(|scope| scope.guard.quarantine.is_flagged())
    })
}

impl GuardScope {
    pub(crate) fn new(
        base: PathBuf,
        runtime_epoch: UuidV4,
        runtime_instance_id: UuidV4,
    ) -> Result<Self, DomainError> {
        ignore_sigpipe();
        Ok(Self {
            guard: ExecutionGuard {
                base,
                boot_id: read_boot_id()?,
                runtime_epoch,
                runtime_instance_id,
                quarantine: GuardQuarantine::default(),
            },
            guard_path: Arc::new(Mutex::new(None)),
        })
    }

    /// Binds the guard binary this process launches, from the verified APK native library
    /// directory.
    pub(crate) fn bind_guard_path(&self, guard_path: PathBuf) {
        if let Ok(mut slot) = self.guard_path.lock() {
            *slot = Some(guard_path);
        }
    }

    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn guard_path(&self) -> Result<PathBuf, DomainError> {
        self.guard_path
            .lock()
            .map_err(|_| DomainError::new(ErrorCode::InternalError, "guard path lock failed"))?
            .clone()
            .ok_or_else(|| {
                DomainError::new(
                    ErrorCode::CapabilityUnavailable,
                    "execution guard binary is not bound",
                )
            })
    }
}

/// A guarded command's input is a pipe this process writes, so a command that closes its
/// input early must not deliver a fatal signal to the Runtime process.
#[cfg(unix)]
fn ignore_sigpipe() {
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
}

#[cfg(not(unix))]
fn ignore_sigpipe() {}

#[cfg(unix)]
mod unix {
    use contract::UuidV4;
    use domain::DomainError;
    use persistence::{GuardSettlement, guard_pipe, guard_setup_failure};
    use runtime::{
        CommandProcessRequest, CommandProcessSettlement, ExecutionFailure, LocalExecutionClaim,
    };
    use std::{fs, io::Write, os::fd::OwnedFd, thread};

    /// Runs one already-admitted command as this process's own identity.
    pub(crate) fn run_guarded_command(
        execution_id: &UuidV4,
        request: CommandProcessRequest,
        claim: &LocalExecutionClaim,
    ) -> Result<CommandProcessSettlement, ExecutionFailure> {
        let scope = super::scope().map_err(guard_setup_failure)?;
        let guard_path = scope.guard_path().map_err(guard_setup_failure)?;
        scope
            .guard
            .run(&guard_path, execution_id, request, claim, None)
    }

    pub(crate) fn settle_proof(execution_id: &UuidV4) -> Result<GuardSettlement, DomainError> {
        super::scope()?.guard.settle(execution_id)
    }

    pub(crate) fn abort_proof(execution_id: &UuidV4) -> Result<bool, DomainError> {
        super::scope()?.guard.abort(execution_id)
    }

    pub(crate) fn prepare_proof(execution_id: &UuidV4) -> Result<fs::File, DomainError> {
        super::scope()?.guard.prepare(execution_id)
    }

    /// The bounded command input as the descriptor a guarded process reads, plus the
    /// writer that feeds it. The reader end is handed to the process owner, which closes
    /// it, so this side only ever owns the writer.
    pub(crate) struct StdinFeed {
        descriptor: Option<OwnedFd>,
        writer: Option<thread::JoinHandle<()>>,
    }

    impl StdinFeed {
        pub(crate) fn open(bytes: Option<Vec<u8>>) -> Result<Self, ExecutionFailure> {
            let Some(bytes) = bytes else {
                return Ok(Self {
                    descriptor: None,
                    writer: None,
                });
            };
            let (read, mut writer) = guard_pipe().map_err(guard_setup_failure)?;
            let descriptor = OwnedFd::from(read);
            let feed = thread::spawn(move || {
                // A command that closes its input early is not a failure.
                let _ = writer.write_all(&bytes);
            });
            Ok(Self {
                descriptor: Some(descriptor),
                writer: Some(feed),
            })
        }

        /// Transfers the reader end to the process owner.
        pub(crate) fn descriptor(&self) -> Option<i32> {
            self.descriptor
                .as_ref()
                .map(std::os::fd::AsRawFd::as_raw_fd)
        }

        /// Waits for the input to be written. It is bounded because the process owner
        /// closes the reader end when the command settles.
        pub(crate) fn finish(mut self) {
            drop(self.descriptor.take());
            if let Some(writer) = self.writer.take() {
                let _ = writer.join();
            }
        }
    }
}

#[cfg(unix)]
pub(crate) use unix::{StdinFeed, abort_proof, prepare_proof, run_guarded_command, settle_proof};

// The guard is a Unix process primitive; a process without it cannot admit a command,
// so every entry point reports the capability instead of degrading to another runner.
#[cfg(not(unix))]
mod fallback {
    use contract::{ErrorCode, UuidV4};
    use domain::DomainError;
    use persistence::GuardSettlement;
    use runtime::{CommandProcessRequest, CommandProcessSettlement, ExecutionFailure};

    fn unavailable() -> DomainError {
        DomainError::new(
            ErrorCode::CapabilityUnavailable,
            "execution guard requires Unix",
        )
    }

    pub(crate) fn run_guarded_command(
        _execution_id: &UuidV4,
        _request: CommandProcessRequest,
        _claim: &runtime::LocalExecutionClaim,
    ) -> Result<CommandProcessSettlement, ExecutionFailure> {
        Err(ExecutionFailure {
            error: unavailable(),
            cleanup_verified: true,
        })
    }

    #[allow(dead_code)] // only reachable via the #[cfg(unix)] JNI entry point.
    pub(crate) fn prepare_proof(_execution_id: &UuidV4) -> Result<std::fs::File, DomainError> {
        Err(unavailable())
    }

    pub(crate) fn settle_proof(_execution_id: &UuidV4) -> Result<GuardSettlement, DomainError> {
        Ok(GuardSettlement::UNVERIFIED)
    }

    pub(crate) fn abort_proof(_execution_id: &UuidV4) -> Result<bool, DomainError> {
        Ok(false)
    }
}

#[cfg(not(unix))]
#[allow(unused_imports)] // prepare_proof is only called from the #[cfg(unix)] JNI entry point.
pub(crate) use fallback::{abort_proof, prepare_proof, run_guarded_command, settle_proof};
