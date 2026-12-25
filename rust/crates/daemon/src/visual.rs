use crate::{
    android::HelperPort,
    command::{RootCommandGuard, VisualRootPrimitive},
    content::RootContentPort,
    screen_process::ScreenProcess,
};
use contract::{
    ErrorCode, FileTarget, FileTargetType, FilesystemCall, FilesystemInspectInput, ImageFormat,
    Region,
};
use domain::{DomainError, Preflight};
use runtime::{
    AdmittedExecution, CapabilityPort, ExecutionFailure, ExecutorRecord, FilesystemCandidate,
    FilesystemPreflightPort, LocalExecutionClaim, ProviderToken, ScreenInput, SecondScreenReply,
    SecondScreenStep, VisualDisplaySnapshot, VisualEncodedImage, VisualHierarchySnapshot,
    VisualInteractionRequest, VisualPrimitivePort, VisualTransformSource, checked_input,
    input_delivered, keyboard_types, parse_privileged_hierarchy, resolve_filesystem_executor,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Arc,
};

const PNG_LIMIT: usize = 8 * 1_024 * 1_024;

#[derive(Clone)]
pub(crate) struct MagiskVisualPort<C> {
    capabilities: C,
    root: Arc<RootCommandGuard>,
    content: RootContentPort,
    helper: HelperPort,
    /// The frontend APK the module carries, whose `DroidBridgeHierarchyChild` reads the screen.
    frontend_apk: PathBuf,
    second_screen: Arc<ScreenProcess>,
    main_screen_input: Arc<ScreenProcess>,
}

/// `KEYCODE_PASTE`: the focused editor inserts the primary clip.
const KEYCODE_PASTE: i32 = 279;

/// One paste at a time: two tasks sharing the clipboard would paste each other's text.
static CLIPBOARD_PASTE: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl<C> MagiskVisualPort<C> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        capabilities: C,
        root: Arc<RootCommandGuard>,
        content: RootContentPort,
        helper: HelperPort,
        frontend_apk: PathBuf,
        second_screen: ScreenProcess,
        main_screen_input: ScreenProcess,
    ) -> Self {
        Self {
            capabilities,
            helper,
            root,
            content,
            frontend_apk,
            second_screen: Arc::new(second_screen),
            main_screen_input: Arc::new(main_screen_input),
        }
    }
}

impl<C> VisualPrimitivePort for MagiskVisualPort<C>
where
    C: CapabilityPort + Clone,
{
    fn display(
        &self,
        execution: &AdmittedExecution,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualDisplaySnapshot, ExecutionFailure> {
        claim.checkpoint().map_err(clean_failure)?;
        if execution.executor.provider != ProviderToken::MagiskNative {
            return Err(stale("Magisk display admission has a different provider"));
        }
        let display: contract::DisplayGeometry =
            serde_json::from_value(self.helper.display_snapshot().map_err(clean_failure)?)
                .map_err(|_| {
                    clean_failure(DomainError::new(
                        ErrorCode::IoError,
                        "framework display snapshot is invalid",
                    ))
                })?;
        Ok(VisualDisplaySnapshot {
            display_generation: geometry_generation(&display),
            display,
        })
    }

    fn capture_image(
        &self,
        execution: &AdmittedExecution,
        display: &VisualDisplaySnapshot,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualEncodedImage, ExecutionFailure> {
        claim.checkpoint().map_err(clean_failure)?;
        if execution.executor.provider != ProviderToken::MagiskNative {
            return Err(stale("Magisk image admission has a different provider"));
        }
        self.capture_root(execution, display, claim)
    }

    fn observe_hierarchy(
        &self,
        execution: &AdmittedExecution,
        display: &VisualDisplaySnapshot,
        _observation_id: &contract::UuidV4,
        max_nodes: u32,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualHierarchySnapshot, ExecutionFailure> {
        claim.checkpoint().map_err(clean_failure)?;
        if execution.executor.provider != ProviderToken::MagiskNative {
            return Err(stale("Magisk hierarchy admission has a different provider"));
        }
        let xml = self.dump_hierarchy(execution, claim)?;
        parse_privileged_hierarchy(&xml, max_nodes, display.clone()).map_err(clean_failure)
    }

    fn transform(
        &self,
        execution: &AdmittedExecution,
        source: VisualTransformSource,
        region: Option<Region>,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualEncodedImage, ExecutionFailure> {
        claim.checkpoint().map_err(clean_failure)?;
        if execution.executor.provider != ProviderToken::MagiskNative {
            return Err(stale("Magisk visual transform has a different provider"));
        }
        let source = self.open_transform_source(execution, source, claim)?;
        self.helper_image(&source, region)
    }

    fn interact(
        &self,
        execution: &AdmittedExecution,
        request: VisualInteractionRequest,
        claim: &LocalExecutionClaim,
    ) -> Result<(), ExecutionFailure> {
        claim.checkpoint().map_err(clean_failure)?;
        if execution.executor.provider != ProviderToken::MagiskNative {
            return Err(stale("Magisk visual interaction provider is invalid"));
        }
        self.interact_root(execution, request, claim)
    }

    fn step_aside(&self, aside: bool) {
        crate::frontend::MAIN_SCREEN_WINDOW.step_aside(aside);
    }

    fn second_screen(
        &self,
        execution: &AdmittedExecution,
        request: &SecondScreenStep,
        claim: &LocalExecutionClaim,
    ) -> Result<SecondScreenReply, ExecutionFailure> {
        claim.checkpoint().map_err(clean_failure)?;
        if execution.executor.provider != ProviderToken::MagiskNative {
            return Err(stale(
                "Magisk second screen admission has a different provider",
            ));
        }
        self.second_screen
            .call(request, None)
            .map_err(clean_failure)
    }
}

impl<C> MagiskVisualPort<C>
where
    C: CapabilityPort + Clone,
{
    fn capture_root(
        &self,
        execution: &AdmittedExecution,
        display: &VisualDisplaySnapshot,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualEncodedImage, ExecutionFailure> {
        self.capture_png(execution, display, claim)
    }

    fn capture_png(
        &self,
        execution: &AdmittedExecution,
        display: &VisualDisplaySnapshot,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualEncodedImage, ExecutionFailure> {
        let mut frame = runtime::image_memory_file().map_err(clean_failure)?;
        self.root.run_visual(
            &execution.execution_id,
            VisualRootPrimitive::ScreenshotPng,
            Some(&frame),
            claim,
        )?;
        let bytes = read_from_start(&mut frame, PNG_LIMIT).map_err(clean_failure)?;
        let (width, height) = runtime::png_dimensions(&bytes).map_err(clean_failure)?;
        if width != display.display.width || height != display.display.height {
            return Err(clean_failure(DomainError::new(
                ErrorCode::StaleAuthority,
                "PNG screen capture display changed",
            )));
        }
        let encoded = self.helper_image(&frame, None)?;
        if encoded.width != width || encoded.height != height {
            return Err(clean_failure(DomainError::new(
                ErrorCode::IoError,
                "compressed screen capture changed image dimensions",
            )));
        }
        Ok(VisualEncodedImage {
            captured_display: Some(display.clone()),
            ..encoded
        })
    }

    fn dump_hierarchy(
        &self,
        execution: &AdmittedExecution,
        claim: &LocalExecutionClaim,
    ) -> Result<Vec<u8>, ExecutionFailure> {
        let path = PathBuf::from(format!(
            "/data/local/tmp/droidbridge-ui-{}.xml",
            execution.execution_id.as_str()
        ));
        remove_if_present(&path).map_err(clean_failure)?;
        let run = self.root.run_visual(
            &execution.execution_id,
            VisualRootPrimitive::HierarchyDump {
                output: path.clone(),
                apk: self.frontend_apk.clone(),
            },
            None,
            claim,
        );
        let read = match run {
            Ok(()) => open_no_follow(&path)
                .and_then(|mut file| read_bounded(&mut file, 8 * 1_024 * 1_024))
                .map_err(clean_failure),
            Err(failure) => Err(failure),
        };
        let cleanup = remove_if_present(&path);
        match (read, cleanup) {
            (Ok(bytes), Ok(())) => Ok(bytes),
            (Err(failure), Ok(())) => Err(failure),
            (_, Err(_)) => Err(ExecutionFailure {
                error: DomainError::new(ErrorCode::IoError, "privileged hierarchy cleanup failed"),
                cleanup_verified: false,
            }),
        }
    }

    fn interact_root(
        &self,
        execution: &AdmittedExecution,
        request: VisualInteractionRequest,
        claim: &LocalExecutionClaim,
    ) -> Result<(), ExecutionFailure> {
        let input = checked_input(
            request,
            || self.display(execution, claim),
            |display, max_nodes| {
                let xml = self.dump_hierarchy(execution, claim)?;
                parse_privileged_hierarchy(&xml, max_nodes, display).map_err(clean_failure)
            },
        )?;
        match input {
            ScreenInput::Type { text } if !keyboard_types(&text) => self.paste_text(text, claim),
            input => self.inject(&input, claim),
        }
    }

    fn inject(
        &self,
        input: &ScreenInput,
        claim: &LocalExecutionClaim,
    ) -> Result<(), ExecutionFailure> {
        let reply = self
            .main_screen_input
            .call(input, Some(claim))
            .map_err(clean_failure)?;
        input_delivered(&reply.facts, claim)
    }

    /// Delivers text no key types (anything beyond printable ASCII) by pasting it:
    /// the previous text clip is saved, the text is written marked sensitive so keyboards keep it
    /// out of clipboard previews and history, `KEYCODE_PASTE` is injected and waited for, and
    /// the previous clip is put back (or the clipboard cleared when it held no text).
    fn paste_text(
        &self,
        text: String,
        claim: &LocalExecutionClaim,
    ) -> Result<(), ExecutionFailure> {
        let _serialized = CLIPBOARD_PASTE.lock().map_err(|_| {
            clean_failure(DomainError::new(
                ErrorCode::InternalError,
                "clipboard paste lock failed",
            ))
        })?;
        let previous = self
            .helper
            .clipboard("read", &serde_json::json!({}), Some(claim))
            .and_then(|value| {
                runtime::decode_clipboard_read(&serde_json::to_vec(&value).map_err(|_| {
                    DomainError::new(ErrorCode::InternalError, "clipboard read encoding failed")
                })?)
            })
            .map_err(clean_failure)?;
        let paste = ScreenInput::Key {
            key_code: KEYCODE_PASTE,
            meta_state: 0,
        };
        let pasted = self
            .helper
            .clipboard(
                "write",
                &serde_json::json!({"text": text, "sensitive": true}),
                Some(claim),
            )
            .map_err(clean_failure)
            .and_then(|_| self.inject(&paste, claim));
        // Whatever ended the paste, a stop included, the text must not stay behind.
        let restored = match previous {
            Some(previous) => {
                self.helper
                    .clipboard("write", &serde_json::json!({"text": previous}), None)
            }
            None => self.helper.clipboard("clear", &serde_json::json!({}), None),
        };
        match (pasted, restored) {
            (Err(failure), _) => Err(failure),
            (Ok(()), Ok(_)) => Ok(()),
            // The text reached the editor; the caller must not retry it, but must learn the
            // clipboard still holds it.
            (Ok(()), Err(_)) => Err(clean_failure(DomainError::new(
                ErrorCode::ExecutionFailed,
                "text was pasted but the previous clipboard could not be restored",
            ))),
        }
    }

    /// Encodes the open image [source] as the bounded JPEG the visual result carries, in the root
    /// framework helper.
    fn helper_image(
        &self,
        source: &File,
        region: Option<Region>,
    ) -> Result<VisualEncodedImage, ExecutionFailure> {
        let mut output = runtime::image_memory_file().map_err(clean_failure)?;
        let wire = self
            .helper
            .image_transform(
                &descriptor_path(source),
                &descriptor_path(&output),
                region.as_ref(),
            )
            .map_err(clean_failure)?;
        let field = |name: &str| {
            wire.get(name)
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| {
                    clean_failure(DomainError::new(
                        ErrorCode::IoError,
                        "framework image result is invalid",
                    ))
                })
        };
        let (width, height, size) = (field("width")?, field("height")?, field("size")?);
        let bytes = read_from_start(&mut output, PNG_LIMIT).map_err(clean_failure)?;
        if bytes.len() as u64 != size {
            return Err(clean_failure(DomainError::new(
                ErrorCode::IoError,
                "visual image size is invalid",
            )));
        }
        runtime::validate_encoded_bytes(ImageFormat::Jpeg, &bytes).map_err(clean_failure)?;
        Ok(VisualEncodedImage {
            bytes,
            format: ImageFormat::Jpeg,
            width: u32::try_from(width).map_err(|_| {
                clean_failure(DomainError::new(
                    ErrorCode::IoError,
                    "framework image width is invalid",
                ))
            })?,
            height: u32::try_from(height).map_err(|_| {
                clean_failure(DomainError::new(
                    ErrorCode::IoError,
                    "framework image height is invalid",
                ))
            })?,
            captured_display: None,
        })
    }

    fn open_transform_source(
        &self,
        execution: &AdmittedExecution,
        source: VisualTransformSource,
        claim: &LocalExecutionClaim,
    ) -> Result<File, ExecutionFailure> {
        let file = match source {
            VisualTransformSource::ImmutableArtifact(bytes) => {
                let mut source = runtime::image_memory_file().map_err(clean_failure)?;
                source.write_all(&bytes).map_err(io_failure)?;
                source
            }
            VisualTransformSource::ContentUri(value) => {
                crate::content::open_content_image(&self.content, execution, value, claim)
                    .map_err(clean_failure)?
            }
            VisualTransformSource::Path {
                path: value,
                executor: admitted_executor,
            } => {
                let target = FileTarget {
                    target_type: FileTargetType::Path,
                    value,
                };
                let call = FilesystemCall::Inspect(FilesystemInspectInput {
                    target: target.clone(),
                    recursive: false,
                    max_depth: 1,
                    max_entries: 200,
                });
                let capability = self.capabilities.current().map_err(clean_failure)?;
                let executor =
                    resolve_filesystem_executor(&capability, &MagiskVisualPathPreflight, &call)
                        .map_err(clean_failure)?
                        .ok_or_else(|| {
                            clean_failure(DomainError::new(
                                ErrorCode::Unsupported,
                                "visual path source has no filesystem executor",
                            ))
                        })?;
                if ExecutorRecord::from(&executor) != admitted_executor {
                    return Err(stale("visual path source executor changed after admission"));
                }
                open_no_follow(Path::new(&target.value)).map_err(clean_failure)?
            }
        };
        claim.checkpoint().map_err(clean_failure)?;
        Ok(file)
    }
}

struct MagiskVisualPathPreflight;

impl FilesystemPreflightPort for MagiskVisualPathPreflight {
    fn preflight(
        &self,
        _candidate: FilesystemCandidate,
        _call: &FilesystemCall,
    ) -> Result<Preflight, DomainError> {
        Ok(Preflight::Unknown)
    }
}

/// The root path has no display-change callback. Its geometry names the display state instead, so
/// an observation and an interaction agree exactly when the display they saw is the same.
fn geometry_generation(display: &contract::DisplayGeometry) -> u64 {
    (u64::from(display.width) << 31)
        | (u64::from(display.height) << 16)
        | (u64::from((display.rotation / 90) & 3) << 14)
        | u64::from(display.density_dpi.unwrap_or(0).min(0x3FFF))
}

fn open_no_follow(path: &Path) -> Result<File, DomainError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(path)
        .map_err(io_error)?;
    if !file.metadata().map_err(io_error)?.is_file() {
        return Err(io_domain("visual source is not a regular file"));
    }
    Ok(file)
}

/// The path by which the root helper opens [file], which stays open here meanwhile.
fn descriptor_path(file: &File) -> PathBuf {
    PathBuf::from(format!(
        "/proc/{}/fd/{}",
        std::process::id(),
        file.as_raw_fd()
    ))
}

fn read_from_start(file: &mut File, limit: usize) -> Result<Vec<u8>, DomainError> {
    file.rewind().map_err(io_error)?;
    read_bounded(file, limit)
}

fn read_bounded(file: &mut File, limit: usize) -> Result<Vec<u8>, DomainError> {
    let mut bytes = Vec::new();
    file.take((limit as u64) + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() > limit {
        return Err(DomainError::new(
            ErrorCode::ResourceLimit,
            "visual stream exceeds its bound",
        ));
    }
    Ok(bytes)
}

fn remove_if_present(path: &Path) -> Result<(), DomainError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(error)),
    }
}

fn clean_failure(error: DomainError) -> ExecutionFailure {
    ExecutionFailure {
        error,
        cleanup_verified: true,
    }
}

fn io_failure(error: std::io::Error) -> ExecutionFailure {
    clean_failure(io_error(error))
}

fn stale(reason: &'static str) -> ExecutionFailure {
    clean_failure(DomainError::new(ErrorCode::StaleAuthority, reason))
}

fn io_domain(reason: &'static str) -> DomainError {
    DomainError::new(ErrorCode::IoError, reason)
}

fn io_error(error: std::io::Error) -> DomainError {
    DomainError::os(ErrorCode::IoError, "visual file operation failed", &error)
}
