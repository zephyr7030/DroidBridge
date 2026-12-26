//! The root edition's Command process port: `root` is the only identity this surface owns, run
//! through this daemon's own guard runner.

use contract::{ErrorCode, RunAs, UuidV4};
use domain::DomainError;
use persistence::{ExecutionGuard, guard_setup_failure};
use runtime::{
    AdmittedExecution, CommandProcessCause, CommandProcessOutcome, CommandProcessPort,
    CommandProcessRequest, CommandProcessSettlement, ExecutionFailure, LocalExecutionClaim,
    validate_command_process_request,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

/// The bound on one `content` command, which starts its own runtime before it reaches the
/// provider.
const CONTENT_TIMEOUT_MS: u64 = 30_000;

/// The daemon's root Command runners. One scope owns the guard proof directory, the
/// packaged guard and the runtime identity its proofs are framed with, so a root command
/// has exactly one owner of its process group, its deadline and its cleanup proof.
pub(crate) struct RootCommandGuard {
    guard: ExecutionGuard,
    guard_path: PathBuf,
}

/// The fixed S-MAGISK-005 package-shell commands.
pub(crate) enum PackageRootPrimitive {
    ListThirdParty,
    ListSystem,
    ForceStop(String),
}

/// The closed visual command vocabulary executed by the daemon's root guard. Public
/// Visual input is converted into these fixed programs and argument positions before
/// this boundary; no caller-supplied shell command reaches it.
pub(crate) enum VisualRootPrimitive {
    ScreenshotPng,
    HierarchyDump { output: PathBuf, apk: PathBuf },
}

impl RootCommandGuard {
    pub(crate) fn new(guard: ExecutionGuard, guard_path: PathBuf) -> Self {
        Self { guard, guard_path }
    }

    /// Runs one already-admitted command as this daemon's root identity. The guard owns
    /// process-group confinement, the deadline signal and the reaping, so the retained
    /// streams and the cleanup fact have one owner.
    fn run(
        &self,
        execution_id: &UuidV4,
        request: CommandProcessRequest,
        claim: &LocalExecutionClaim,
    ) -> Result<CommandProcessSettlement, ExecutionFailure> {
        self.run_with_stdout(execution_id, request, claim, None)
    }

    /// Runs one fixed S-MAGISK-005 package-shell argument array and returns its bounded
    /// standard output. Package names are argument positions, never shell text.
    pub(crate) fn run_package(
        &self,
        execution_id: &UuidV4,
        primitive: PackageRootPrimitive,
        claim: &LocalExecutionClaim,
    ) -> Result<Vec<u8>, ExecutionFailure> {
        let list = |selector: &str| {
            [
                "package",
                "list",
                "packages",
                selector,
                "-f",
                "--show-versioncode",
                "--user",
                "0",
            ]
            .map(str::to_owned)
            .to_vec()
        };
        let (program, arguments, timeout_ms, max_output_bytes) = match primitive {
            PackageRootPrimitive::ListThirdParty => (
                "/system/bin/cmd",
                list("-3"),
                runtime::ANDROID_PACKAGE_LIST_TIMEOUT_MS,
                runtime::ANDROID_PACKAGE_LIST_MAX_STDOUT_BYTES as u64,
            ),
            PackageRootPrimitive::ListSystem => (
                "/system/bin/cmd",
                list("-s"),
                runtime::ANDROID_PACKAGE_LIST_TIMEOUT_MS,
                runtime::ANDROID_PACKAGE_LIST_MAX_STDOUT_BYTES as u64,
            ),
            PackageRootPrimitive::ForceStop(package_name) => (
                "/system/bin/am",
                vec![
                    "force-stop".to_owned(),
                    "--user".to_owned(),
                    "0".to_owned(),
                    package_name,
                ],
                runtime::ANDROID_FORCE_STOP_TIMEOUT_MS,
                1_048_576,
            ),
        };
        let settlement = self.run_with_stdout(
            execution_id,
            CommandProcessRequest {
                run_as: RunAs::Root,
                program: program.to_owned(),
                arguments,
                cwd: Some("/".to_owned()),
                stdin: None,
                timeout_ms,
                max_output_bytes,
            },
            claim,
            None,
        )?;
        match settlement.outcome.cause {
            CommandProcessCause::Timeout => Err(ExecutionFailure {
                error: DomainError::new(ErrorCode::Timeout, "package root primitive timed out"),
                cleanup_verified: settlement.cleanup_verified,
            }),
            CommandProcessCause::Cancelled | CommandProcessCause::OwnerLost => {
                Err(ExecutionFailure {
                    error: DomainError::new(ErrorCode::Cancelled, "package root primitive stopped"),
                    cleanup_verified: settlement.cleanup_verified,
                })
            }
            CommandProcessCause::Exited
                if settlement.outcome.exit_code == Some(0)
                    && !settlement.outcome.stdout_truncated =>
            {
                Ok(settlement.outcome.stdout)
            }
            CommandProcessCause::Exited => Err(ExecutionFailure {
                error: DomainError::new(ErrorCode::IoError, "package root primitive failed"),
                cleanup_verified: settlement.cleanup_verified,
            }),
        }
    }

    pub(crate) fn install_apk(
        &self,
        execution_id: &UuidV4,
        path: String,
        claim: &LocalExecutionClaim,
    ) -> Result<CommandProcessOutcome, ExecutionFailure> {
        let settlement = self.run_with_stdout(
            execution_id,
            CommandProcessRequest {
                run_as: RunAs::Root,
                program: "/system/bin/sh".to_owned(),
                arguments: vec![
                    "-c".to_owned(),
                    runtime::APK_INSTALL_SCRIPT.to_owned(),
                    "sh".to_owned(),
                    path,
                ],
                cwd: Some("/".to_owned()),
                stdin: None,
                timeout_ms: runtime::APK_INSTALL_TIMEOUT_MS,
                max_output_bytes: 65_536,
            },
            claim,
            None,
        )?;
        let (code, reason) = match settlement.outcome.cause {
            CommandProcessCause::Exited => return Ok(settlement.outcome),
            CommandProcessCause::Timeout => (ErrorCode::Timeout, "installation timed out"),
            CommandProcessCause::Cancelled | CommandProcessCause::OwnerLost => {
                (ErrorCode::Cancelled, "installation stopped")
            }
        };
        Err(ExecutionFailure {
            error: DomainError::new(code, reason),
            cleanup_verified: settlement.cleanup_verified,
        })
    }

    /// Runs the platform `content` command with one fixed argument array and returns its bounded
    /// streams. The command exits 0 even when the provider refuses, so the verdict is read from
    /// its standard error by the caller.
    pub(crate) fn run_content(
        &self,
        execution_id: &UuidV4,
        arguments: Vec<String>,
        output: Option<&fs::File>,
        max_output_bytes: u64,
        claim: &LocalExecutionClaim,
    ) -> Result<CommandProcessOutcome, ExecutionFailure> {
        let output = output
            .map(fs::File::try_clone)
            .transpose()
            .map_err(|error| {
                guard_setup_failure(DomainError::os(
                    ErrorCode::IoError,
                    "cannot duplicate content output file",
                    &error,
                ))
            })?;
        let settlement = self.run_with_stdout(
            execution_id,
            CommandProcessRequest {
                run_as: RunAs::Root,
                program: "/system/bin/content".to_owned(),
                arguments,
                cwd: Some("/".to_owned()),
                stdin: None,
                timeout_ms: CONTENT_TIMEOUT_MS,
                max_output_bytes,
            },
            claim,
            output,
        )?;
        match settlement.outcome.cause {
            CommandProcessCause::Timeout => Err(ExecutionFailure {
                error: DomainError::new(ErrorCode::Timeout, "content command timed out"),
                cleanup_verified: settlement.cleanup_verified,
            }),
            CommandProcessCause::Cancelled | CommandProcessCause::OwnerLost => {
                Err(ExecutionFailure {
                    error: DomainError::new(ErrorCode::Cancelled, "content command stopped"),
                    cleanup_verified: settlement.cleanup_verified,
                })
            }
            CommandProcessCause::Exited if settlement.outcome.exit_code == Some(0) => {
                Ok(settlement.outcome)
            }
            CommandProcessCause::Exited => Err(ExecutionFailure {
                error: DomainError::new(ErrorCode::IoError, "content command failed"),
                cleanup_verified: settlement.cleanup_verified,
            }),
        }
    }

    pub(crate) fn run_visual(
        &self,
        execution_id: &UuidV4,
        primitive: VisualRootPrimitive,
        output: Option<&fs::File>,
        claim: &LocalExecutionClaim,
    ) -> Result<(), ExecutionFailure> {
        let reads_controls = matches!(primitive, VisualRootPrimitive::HierarchyDump { .. });
        let (program, arguments, timeout_ms, max_output_bytes, requires_output) = match primitive {
            VisualRootPrimitive::ScreenshotPng => (
                "/system/bin/screencap",
                vec!["-p".to_owned()],
                5_000,
                8 * 1_024 * 1_024,
                true,
            ),
            VisualRootPrimitive::HierarchyDump { output, apk } => (
                "/system/bin/app_process",
                vec![
                    format!("-Djava.class.path={}", apk.to_string_lossy()),
                    "/system/bin".to_owned(),
                    "com.droidbridge.helper.DroidBridgeHierarchyChild".to_owned(),
                    output.to_string_lossy().into_owned(),
                ],
                15_000,
                1_048_576,
                false,
            ),
        };
        if requires_output != output.is_some() {
            return Err(pre_start(DomainError::new(
                ErrorCode::InternalError,
                "visual root output ownership is invalid",
            )));
        }
        let output = output
            .map(fs::File::try_clone)
            .transpose()
            .map_err(|error| {
                guard_setup_failure(DomainError::os(
                    ErrorCode::IoError,
                    "cannot duplicate visual output file",
                    &error,
                ))
            })?;
        let settlement = self.run_with_stdout(
            execution_id,
            CommandProcessRequest {
                run_as: RunAs::Root,
                program: program.to_owned(),
                arguments,
                cwd: Some("/".to_owned()),
                stdin: None,
                timeout_ms,
                max_output_bytes,
            },
            claim,
            output,
        )?;
        match settlement.outcome.cause {
            CommandProcessCause::Timeout => Err(ExecutionFailure {
                error: DomainError::new(ErrorCode::Timeout, "visual root primitive timed out"),
                cleanup_verified: settlement.cleanup_verified,
            }),
            CommandProcessCause::Cancelled | CommandProcessCause::OwnerLost => {
                Err(ExecutionFailure {
                    error: DomainError::new(ErrorCode::Cancelled, "visual root primitive stopped"),
                    cleanup_verified: settlement.cleanup_verified,
                })
            }
            CommandProcessCause::Exited
                if settlement.outcome.exit_code == Some(0)
                    && !settlement.outcome.stdout_truncated
                    && !settlement.outcome.stderr_truncated =>
            {
                Ok(())
            }
            CommandProcessCause::Exited => Err(ExecutionFailure {
                error: if reads_controls
                    && settlement.outcome.exit_code == Some(runtime::SCREEN_READER_BUSY_EXIT)
                {
                    runtime::screen_reader_busy()
                } else {
                    DomainError::new(ErrorCode::IoError, "visual root primitive failed")
                },
                cleanup_verified: settlement.cleanup_verified,
            }),
        }
    }

    fn run_with_stdout(
        &self,
        execution_id: &UuidV4,
        request: CommandProcessRequest,
        claim: &LocalExecutionClaim,
        stdout_file: Option<fs::File>,
    ) -> Result<CommandProcessSettlement, ExecutionFailure> {
        if !self.guard_path.is_absolute() || !self.guard_path.is_file() {
            return Err(pre_start(DomainError::new(
                ErrorCode::CapabilityUnavailable,
                "root execution guard is unavailable",
            )));
        }
        self.guard
            .run(&self.guard_path, execution_id, request, claim, stdout_file)
    }
}

/// The Magisk Command process port: the daemon's root runner behind the one shared Command
/// handler.
#[derive(Clone)]
pub(crate) struct MagiskCommandProcessPort {
    root: Arc<RootCommandGuard>,
}

impl MagiskCommandProcessPort {
    pub(crate) fn new(root: Arc<RootCommandGuard>) -> Self {
        Self { root }
    }
}

impl CommandProcessPort for MagiskCommandProcessPort {
    fn run(
        &self,
        execution: &AdmittedExecution,
        request: CommandProcessRequest,
        claim: &LocalExecutionClaim,
    ) -> Result<CommandProcessSettlement, ExecutionFailure> {
        validate_command_process_request(&request, RunAs::Root).map_err(pre_start)?;
        self.root.run(&execution.execution_id, request, claim)
    }
}

fn pre_start(error: DomainError) -> ExecutionFailure {
    ExecutionFailure {
        error,
        cleanup_verified: true,
    }
}

/// The root guard path the Magisk package installs, relative to the module root.
pub(crate) fn guard_path(module_root: &Path) -> PathBuf {
    module_root.join("bin/droidbridge-exec-guard")
}
