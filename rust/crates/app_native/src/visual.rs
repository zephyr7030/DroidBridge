use crate::{
    AndroidFrameworkFilesystemDispatcher, AndroidShizukuFilesystemPort,
    dispatch_android_execution_for, dispatch_android_execution_for_with_descriptor,
};
use contract::{
    ErrorCode, FileTarget, FileTargetType, FilesystemCall, FilesystemInspectInput, ImageFormat,
    Region,
};
use domain::{DomainError, ExecutorRequest, Preflight, VisualRoute};
use runtime::{
    AdmittedExecution, AndroidFrameworkFilesystemPort, CapabilityPort, CommandProcessCause,
    ExecutionFailure, ExecutorRecord, FilesystemCandidate, FilesystemFrameworkPort,
    FilesystemPreflightPort, FilesystemPrimitivePort, LocalExecutionClaim, ProviderToken,
    ScreenInput, SecondScreenReply, SecondScreenStep, VisualDisplaySnapshot, VisualEncodedImage,
    VisualHierarchySnapshot, VisualInteractionRequest, VisualPrimitivePort, VisualTransformSource,
    decode_android_command_settlement, parse_privileged_hierarchy, resolve_filesystem_executor,
    shizuku_filesystem_preflight,
};
use std::{
    fs::File,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
};

const HIERARCHY_READ: &str = "hierarchy_read";

#[derive(Clone)]
pub(crate) struct ApkVisualPort<C> {
    capabilities: C,
    framework: AndroidFrameworkFilesystemPort<AndroidFrameworkFilesystemDispatcher>,
    shizuku: AndroidShizukuFilesystemPort,
    /// The second screen takes one step at a time.
    second_screen: std::sync::Arc<std::sync::Mutex<()>>,
}

impl<C> ApkVisualPort<C> {
    pub(crate) fn new(capabilities: C) -> Self {
        Self {
            capabilities,
            framework: AndroidFrameworkFilesystemPort::new(AndroidFrameworkFilesystemDispatcher),
            shizuku: AndroidShizukuFilesystemPort,
            second_screen: std::sync::Arc::default(),
        }
    }
}

impl<C> VisualPrimitivePort for ApkVisualPort<C>
where
    C: CapabilityPort + Clone,
{
    fn display(
        &self,
        execution: &AdmittedExecution,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualDisplaySnapshot, ExecutionFailure> {
        claim.checkpoint().map_err(clean_failure)?;
        if execution.executor.provider != ProviderToken::AppFramework {
            return Err(stale("display primitive is not bound to the App framework"));
        }
        let result = dispatch_no_descriptors(
            "android.framework",
            "VisualDisplaySnapshot",
            &serde_json::json!({"operation":"display"}),
            execution,
        )
        .map_err(clean_failure)?;
        runtime::decode_display(&result.payload).map_err(clean_failure)
    }

    fn capture_image(
        &self,
        execution: &AdmittedExecution,
        display: &VisualDisplaySnapshot,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualEncodedImage, ExecutionFailure> {
        claim.checkpoint().map_err(clean_failure)?;
        match execution.executor.provider {
            ProviderToken::Shizuku => self.capture_shizuku(execution, display, claim),
            ProviderToken::Accessibility => dispatch_encoded_image(
                "visual.accessibility",
                "AccessibilityObserve",
                &serde_json::json!({
                    "operation":"screenshot",
                    "display":display.display,
                    "display_generation":display.display_generation,
                }),
                execution,
                None,
                true,
            )
            .map_err(clean_failure),
            ProviderToken::MediaProjection => dispatch_encoded_image(
                "visual.media_projection_session",
                "MediaProjectionCapture",
                &serde_json::json!({
                    "display":display.display,
                    "display_generation":display.display_generation,
                }),
                execution,
                None,
                true,
            )
            .map_err(clean_failure),
            _ => Err(stale("image primitive provider is invalid")),
        }
    }

    fn observe_hierarchy(
        &self,
        execution: &AdmittedExecution,
        display: &VisualDisplaySnapshot,
        observation_id: &contract::UuidV4,
        max_nodes: u32,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualHierarchySnapshot, ExecutionFailure> {
        claim.checkpoint().map_err(clean_failure)?;
        match execution.executor.provider {
            ProviderToken::Shizuku => {
                let xml = self.dump_shizuku_hierarchy(execution, claim)?;
                parse_privileged_hierarchy(&xml, max_nodes, display.clone()).map_err(clean_failure)
            }
            ProviderToken::Accessibility => {
                let result = dispatch_no_descriptors(
                    "visual.accessibility",
                    "AccessibilityObserve",
                    &serde_json::json!({
                        "operation":"hierarchy",
                        "observation_id":observation_id,
                        "max_nodes":max_nodes,
                        "display":display.display,
                        "display_generation":display.display_generation,
                    }),
                    execution,
                )
                .map_err(clean_failure)?;
                runtime::decode_accessibility_hierarchy(&result.payload).map_err(clean_failure)
            }
            _ => Err(stale("hierarchy primitive provider is invalid")),
        }
    }

    fn transform(
        &self,
        execution: &AdmittedExecution,
        source: VisualTransformSource,
        region: Option<Region>,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualEncodedImage, ExecutionFailure> {
        claim.checkpoint().map_err(clean_failure)?;
        if execution.executor.provider != ProviderToken::AppFramework {
            return Err(stale("visual transform is not bound to the App framework"));
        }
        let source_file = self
            .open_transform_source(execution, source, claim)
            .map_err(clean_failure)?;
        dispatch_encoded_image(
            "android.framework",
            "VisualImageTransform",
            &serde_json::json!({"region":region}),
            execution,
            Some(("visual_source_image", &source_file)),
            false,
        )
        .map_err(clean_failure)
    }

    fn interact(
        &self,
        execution: &AdmittedExecution,
        request: VisualInteractionRequest,
        claim: &LocalExecutionClaim,
    ) -> Result<(), ExecutionFailure> {
        claim.checkpoint().map_err(clean_failure)?;
        match (&execution.executor.provider, request) {
            (
                ProviderToken::Accessibility,
                VisualInteractionRequest::Node {
                    observation_id,
                    node_ref,
                    operation,
                    text,
                    display,
                    proof,
                },
            ) => {
                let proof = runtime::accessibility_proof(&proof)
                    .ok_or_else(|| stale("Accessibility interaction proof is invalid"))?;
                dispatch_completed(
                    "visual.accessibility",
                    if operation == "text" {
                        "AccessibilityText"
                    } else {
                        "AccessibilityNodeAction"
                    },
                    &serde_json::json!({
                        "observation_id":observation_id,
                        "node_ref":node_ref,
                        "operation":operation,
                        "text":text,
                        "display":display.display,
                        "display_generation":display.display_generation,
                        "proof":proof,
                    }),
                    execution,
                )
                .map_err(clean_failure)
            }
            (
                ProviderToken::Accessibility,
                VisualInteractionRequest::Coordinate {
                    observation_id,
                    input,
                    display,
                    proof,
                    target,
                },
            ) => {
                let proof = runtime::accessibility_proof(&proof)
                    .ok_or_else(|| stale("Accessibility interaction proof is invalid"))?;
                dispatch_completed(
                    "visual.accessibility",
                    "AccessibilityGesture",
                    &serde_json::json!({
                        "observation_id":observation_id,
                        "input":input,
                        "display":display.display,
                        "display_generation":display.display_generation,
                        "proof":proof,
                        "target":target,
                    }),
                    execution,
                )
                .map_err(clean_failure)
            }
            (
                ProviderToken::Accessibility,
                VisualInteractionRequest::FocusedText {
                    text,
                    expected_package,
                },
            ) => dispatch_completed(
                "visual.accessibility",
                "AccessibilityText",
                &serde_json::json!({
                    "operation":"focused",
                    "text":text,
                    "expected_package":expected_package,
                }),
                execution,
            )
            .map_err(clean_failure),
            (
                ProviderToken::Accessibility,
                VisualInteractionRequest::Key {
                    key_code,
                    meta_state,
                    expected_package,
                },
            ) => dispatch_completed(
                "visual.accessibility",
                "AccessibilityKey",
                &serde_json::json!({
                    "key_code":key_code,
                    "meta_state":meta_state,
                    "expected_package":expected_package,
                }),
                execution,
            )
            .map_err(clean_failure),
            (ProviderToken::Shizuku, request) => self.interact_shizuku(execution, request, claim),
            _ => Err(stale("visual interaction provider is invalid")),
        }
    }

    fn step_aside(&self, aside: bool) {
        if let Err(error) = crate::move_main_screen_notice(aside) {
            eprintln!(
                "DroidBridge: main screen notice did not move: {:?} {}",
                error.code, error.reason
            );
        }
    }

    fn second_screen(
        &self,
        execution: &AdmittedExecution,
        request: &SecondScreenStep,
        claim: &LocalExecutionClaim,
    ) -> Result<SecondScreenReply, ExecutionFailure> {
        claim.checkpoint().map_err(clean_failure)?;
        if execution.executor.provider != ProviderToken::Shizuku {
            return Err(stale("second screen is not bound to Shizuku"));
        }
        let payload = serde_json::to_vec(request).map_err(|_| {
            clean_failure(DomainError::new(
                ErrorCode::InternalError,
                "second screen request encoding failed",
            ))
        })?;
        let _step = self
            .second_screen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // It may have been cancelled while another step was under way.
        claim.checkpoint().map_err(clean_failure)?;
        let result = dispatch_android_execution_for(
            "shizuku.shell",
            "ShizukuSecondScreen",
            &payload,
            execution,
        )
        .map_err(clean_failure)?;
        let image = match <[_; 1]>::try_from(result.descriptors) {
            Ok([(role, mut file)]) if role == "visual_encoded_image" => {
                Some(read_bounded(&mut file, 8 * 1_024 * 1_024).map_err(clean_failure)?)
            }
            Err(descriptors) if descriptors.is_empty() => None,
            _ => {
                return Err(clean_failure(DomainError::new(
                    ErrorCode::IoError,
                    "second screen descriptor set is invalid",
                )));
            }
        };
        Ok(SecondScreenReply {
            facts: result.payload,
            image,
        })
    }
}

impl<C> ApkVisualPort<C>
where
    C: CapabilityPort + Clone,
{
    fn capture_shizuku(
        &self,
        execution: &AdmittedExecution,
        display: &VisualDisplaySnapshot,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualEncodedImage, ExecutionFailure> {
        self.capture_shizuku_png(execution, display, claim)
    }

    fn capture_shizuku_png(
        &self,
        execution: &AdmittedExecution,
        display: &VisualDisplaySnapshot,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualEncodedImage, ExecutionFailure> {
        let mut frame = runtime::image_memory_file().map_err(clean_failure)?;
        self.run_shizuku_output(
            execution,
            claim,
            "screen_capture",
            &serde_json::json!({}),
            &frame,
        )?;
        let bytes = read_from_start(&mut frame, 8 * 1_024 * 1_024).map_err(clean_failure)?;
        let (width, height) = runtime::png_dimensions(&bytes).map_err(clean_failure)?;
        if width != display.display.width || height != display.display.height {
            return Err(clean_failure(DomainError::new(
                ErrorCode::StaleAuthority,
                "PNG screen capture display changed",
            )));
        }
        frame
            .rewind()
            .map_err(|error| clean_failure(io_error(error)))?;
        let encoded = dispatch_encoded_image(
            "android.framework",
            "VisualImageTransform",
            &serde_json::json!({"region":null}),
            &self.codec_execution(execution).map_err(clean_failure)?,
            Some(("visual_source_image", &frame)),
            false,
        )
        .map_err(clean_failure)?;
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

    fn dump_shizuku_hierarchy(
        &self,
        execution: &AdmittedExecution,
        claim: &LocalExecutionClaim,
    ) -> Result<Vec<u8>, ExecutionFailure> {
        let path = PathBuf::from(format!(
            "/data/local/tmp/droidbridge-ui-{}.xml",
            execution.execution_id.as_str()
        ));
        let run = self.run_shizuku(
            execution,
            claim,
            HIERARCHY_READ,
            &serde_json::json!({"request_temp_path":path}),
            None,
        );
        if let Err(error) = run {
            return match self.cleanup_shizuku_temp(execution, &path) {
                Ok(()) => Err(error),
                Err(_) => Err(ExecutionFailure {
                    error: DomainError::new(
                        ErrorCode::IoError,
                        "privileged hierarchy cleanup failed",
                    ),
                    cleanup_verified: false,
                }),
            };
        }
        let read = self
            .shizuku
            .open_read(execution, &path)
            .map_err(clean_failure)
            .and_then(|mut file| read_bounded(&mut file, 8 * 1_024 * 1_024).map_err(clean_failure));
        let cleanup = self.cleanup_shizuku_temp(execution, &path);
        match (read, cleanup) {
            (Ok(bytes), Ok(())) => Ok(bytes),
            (Err(error), Ok(())) => Err(error),
            (_, Err(_)) => Err(ExecutionFailure {
                error: DomainError::new(ErrorCode::IoError, "privileged hierarchy cleanup failed"),
                cleanup_verified: false,
            }),
        }
    }

    fn cleanup_shizuku_temp(
        &self,
        execution: &AdmittedExecution,
        path: &Path,
    ) -> Result<(), DomainError> {
        match self.shizuku.unlink(execution, path) {
            Ok(()) => Ok(()),
            Err(error) if error.code == ErrorCode::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn interact_shizuku(
        &self,
        execution: &AdmittedExecution,
        request: VisualInteractionRequest,
        claim: &LocalExecutionClaim,
    ) -> Result<(), ExecutionFailure> {
        let input = runtime::checked_input(
            request,
            || {
                self.display(
                    &self.codec_execution(execution).map_err(clean_failure)?,
                    claim,
                )
            },
            |display, max_nodes| {
                let xml = self.dump_shizuku_hierarchy(execution, claim)?;
                parse_privileged_hierarchy(&xml, max_nodes, display).map_err(clean_failure)
            },
        )?;
        if matches!(&input, ScreenInput::Type { text } if !runtime::keyboard_types(text)) {
            return Err(clean_failure(DomainError::new(
                ErrorCode::Unsupported,
                runtime::SHIZUKU_ASCII_ONLY.reason,
            )));
        }
        claim.checkpoint().map_err(clean_failure)?;
        let payload = serde_json::to_vec(&input).map_err(|_| {
            clean_failure(DomainError::new(
                ErrorCode::InternalError,
                "input request encoding failed",
            ))
        })?;
        let reply = crate::command::run_shizuku_cancellable(
            &primitive_execution(execution).map_err(clean_failure)?,
            claim,
            "ShizukuMainScreenInput",
            &payload,
            None,
        )
        .map_err(clean_failure)?;
        runtime::input_delivered(&reply.payload, claim)
    }

    fn run_shizuku_output(
        &self,
        execution: &AdmittedExecution,
        claim: &LocalExecutionClaim,
        operation: &str,
        payload: &serde_json::Value,
        output: &File,
    ) -> Result<(), ExecutionFailure> {
        self.run_shizuku(
            execution,
            claim,
            operation,
            payload,
            Some(("visual_output", output)),
        )
        .map(|_| ())
    }

    fn run_shizuku(
        &self,
        execution: &AdmittedExecution,
        claim: &LocalExecutionClaim,
        operation: &str,
        payload: &serde_json::Value,
        descriptor: Option<(&str, &File)>,
    ) -> Result<runtime::CommandProcessSettlement, ExecutionFailure> {
        let mut object = payload.as_object().cloned().ok_or_else(|| {
            clean_failure(DomainError::new(
                ErrorCode::InternalError,
                "visual primitive payload is not an object",
            ))
        })?;
        object.insert(
            "operation".to_owned(),
            serde_json::Value::String(operation.to_owned()),
        );
        let payload = serde_json::to_vec(&object).map_err(|_| {
            clean_failure(DomainError::new(
                ErrorCode::InternalError,
                "visual primitive encoding failed",
            ))
        })?;
        let child = primitive_execution(execution).map_err(clean_failure)?;
        let descriptor = descriptor.map(|(role, file)| (role, raw_fd(file)));
        let result = crate::command::run_shizuku_cancellable(
            &child,
            claim,
            "ShizukuProcessStart",
            &payload,
            descriptor,
        )
        .map_err(clean_failure)?;
        if !result.descriptors.is_empty() {
            return Err(clean_failure(DomainError::new(
                ErrorCode::IoError,
                "Shizuku visual primitive returned unexpected descriptors",
            )));
        }
        let settlement = decode_android_command_settlement(&result.payload)?;
        if settlement.outcome.cause != CommandProcessCause::Exited
            || settlement.outcome.exit_code != Some(0)
            || settlement.outcome.stdout_truncated
            || settlement.outcome.stderr_truncated
        {
            let busy = operation == HIERARCHY_READ
                && settlement.outcome.exit_code == Some(runtime::SCREEN_READER_BUSY_EXIT);
            return Err(clean_failure(if busy {
                runtime::screen_reader_busy()
            } else {
                DomainError::new(ErrorCode::IoError, "Shizuku visual primitive failed")
            }));
        }
        Ok(settlement)
    }

    fn codec_execution(
        &self,
        execution: &AdmittedExecution,
    ) -> Result<AdmittedExecution, DomainError> {
        let capability = self.capabilities.current()?;
        let executor = domain::resolve_executor(
            capability.context.host,
            capability.fence,
            capability.resolver_facts,
            ExecutorRequest::Visual(VisualRoute::Transform),
        )?;
        Ok(AdmittedExecution {
            execution_id: execution.execution_id.clone(),
            task_id: execution.task_id.clone(),
            executor: ExecutorRecord::from(&executor),
            payload: execution.payload.clone(),
        })
    }

    fn open_transform_source(
        &self,
        execution: &AdmittedExecution,
        source: VisualTransformSource,
        claim: &LocalExecutionClaim,
    ) -> Result<File, DomainError> {
        match source {
            VisualTransformSource::ImmutableArtifact(bytes) => {
                let mut source = runtime::image_memory_file()?;
                source.write_all(&bytes).map_err(io_error)?;
                source.rewind().map_err(io_error)?;
                Ok(source)
            }
            VisualTransformSource::ContentUri(value) => self
                .framework
                .open_read(
                    execution,
                    &FileTarget {
                        target_type: FileTargetType::ContentUri,
                        value,
                    },
                    claim,
                )
                .map(|source| source.file),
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
                let capability = self.capabilities.current()?;
                let preflight = VisualPathPreflight {
                    shizuku: &self.shizuku,
                    capability: &capability,
                };
                let executor = resolve_filesystem_executor(&capability, &preflight, &call)?
                    .ok_or_else(|| {
                        DomainError::new(
                            ErrorCode::Unsupported,
                            "visual path source has no filesystem executor",
                        )
                    })?;
                if ExecutorRecord::from(&executor) != admitted_executor {
                    return Err(DomainError::new(
                        ErrorCode::StaleAuthority,
                        "visual path source executor changed after admission",
                    ));
                }
                let source_execution = AdmittedExecution {
                    execution_id: execution.execution_id.clone(),
                    task_id: execution.task_id.clone(),
                    executor: ExecutorRecord::from(&executor),
                    payload: runtime::ExecutionPayload::FilesystemCall(call),
                };
                claim.checkpoint()?;
                match source_execution.executor.provider {
                    ProviderToken::AppNative => open_no_follow(&target.value),
                    ProviderToken::Shizuku => self
                        .shizuku
                        .open_read(&source_execution, Path::new(&target.value)),
                    _ => Err(DomainError::new(
                        ErrorCode::StaleAuthority,
                        "visual path provider is invalid",
                    )),
                }
            }
        }
    }
}

#[cfg(unix)]
fn open_no_follow(path: impl AsRef<Path>) -> Result<File, DomainError> {
    use std::{fs::OpenOptions, os::unix::fs::OpenOptionsExt};

    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .map_err(io_error)
}

#[cfg(not(unix))]
fn open_no_follow(path: impl AsRef<Path>) -> Result<File, DomainError> {
    File::open(path).map_err(io_error)
}

struct VisualPathPreflight<'a> {
    shizuku: &'a AndroidShizukuFilesystemPort,
    capability: &'a runtime::CapabilitySnapshot,
}

impl FilesystemPreflightPort for VisualPathPreflight<'_> {
    fn preflight(
        &self,
        candidate: FilesystemCandidate,
        call: &FilesystemCall,
    ) -> Result<Preflight, DomainError> {
        match candidate {
            FilesystemCandidate::App => runtime::filesystem_preflight(call),
            FilesystemCandidate::Shizuku => {
                shizuku_filesystem_preflight(self.shizuku, self.capability, call)
            }
        }
    }
}

fn dispatch_encoded_image(
    key: &str,
    primitive: &str,
    payload: &serde_json::Value,
    execution: &AdmittedExecution,
    descriptor: Option<(&str, &File)>,
    captured: bool,
) -> Result<VisualEncodedImage, DomainError> {
    let payload = serde_json::to_vec(payload).map_err(|_| {
        DomainError::new(
            ErrorCode::InternalError,
            "visual image request encoding failed",
        )
    })?;
    let mut result = match descriptor {
        Some((role, file)) => dispatch_android_execution_for_with_descriptor(
            key,
            primitive,
            &payload,
            execution,
            Some((role, raw_fd(file))),
        ),
        None => dispatch_android_execution_for(key, primitive, &payload, execution),
    }?;
    if result.descriptors.len() != 1 || result.descriptors[0].0 != "visual_encoded_image" {
        return Err(DomainError::new(
            ErrorCode::IoError,
            "visual image result descriptor set is invalid",
        ));
    }
    let wire = runtime::decode_encoded_image(&result.payload)?;
    let mut file = result.descriptors.remove(0).1;
    let bytes = read_bounded(&mut file, 8 * 1_024 * 1_024)?;
    if bytes.len() as u64 != wire.size {
        return Err(DomainError::new(
            ErrorCode::IoError,
            "visual image size is invalid",
        ));
    }
    runtime::validate_encoded_bytes(wire.format, &bytes)?;
    if wire.format == ImageFormat::Png
        && runtime::png_dimensions(&bytes)? != (wire.width, wire.height)
    {
        return Err(DomainError::new(
            ErrorCode::IoError,
            "visual PNG dimensions do not match metadata",
        ));
    }
    let captured_display = if captured {
        Some(VisualDisplaySnapshot {
            display: wire.display.ok_or_else(|| {
                DomainError::new(ErrorCode::IoError, "captured display is missing")
            })?,
            display_generation: wire.display_generation.ok_or_else(|| {
                DomainError::new(ErrorCode::IoError, "captured display generation is missing")
            })?,
        })
    } else {
        if wire.display.is_some() || wire.display_generation.is_some() {
            return Err(DomainError::new(
                ErrorCode::IoError,
                "transform returned a captured display",
            ));
        }
        None
    };
    Ok(VisualEncodedImage {
        bytes,
        format: wire.format,
        width: wire.width,
        height: wire.height,
        captured_display,
    })
}

#[cfg(target_os = "android")]
fn raw_fd(file: &File) -> i32 {
    use std::os::fd::AsRawFd;
    file.as_raw_fd()
}

#[cfg(not(target_os = "android"))]
fn raw_fd(_file: &File) -> i32 {
    -1
}

fn dispatch_no_descriptors(
    key: &str,
    primitive: &str,
    payload: &serde_json::Value,
    execution: &AdmittedExecution,
) -> Result<runtime::AndroidPrimitiveResult, DomainError> {
    let payload = serde_json::to_vec(payload).map_err(|_| {
        DomainError::new(
            ErrorCode::InternalError,
            "Android visual request encoding failed",
        )
    })?;
    let result = dispatch_android_execution_for(key, primitive, &payload, execution)?;
    if !result.descriptors.is_empty() {
        return Err(DomainError::new(
            ErrorCode::IoError,
            "Android visual result returned unexpected descriptors",
        ));
    }
    Ok(result)
}

fn dispatch_completed(
    key: &str,
    primitive: &str,
    payload: &serde_json::Value,
    execution: &AdmittedExecution,
) -> Result<(), DomainError> {
    let result = dispatch_no_descriptors(key, primitive, payload, execution)?;
    if result.payload != br#"{"delivered":true}"# {
        return Err(DomainError::new(
            ErrorCode::IoError,
            "Android visual delivery result is invalid",
        ));
    }
    Ok(())
}

fn primitive_execution(execution: &AdmittedExecution) -> Result<AdmittedExecution, DomainError> {
    Ok(AdmittedExecution {
        execution_id: contract::UuidV4::parse(uuid::Uuid::new_v4().to_string())
            .map_err(|_| DomainError::new(ErrorCode::InternalError, "UUID generation failed"))?,
        task_id: execution.task_id.clone(),
        executor: execution.executor.clone(),
        payload: execution.payload.clone(),
    })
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

fn clean_failure(error: DomainError) -> ExecutionFailure {
    ExecutionFailure {
        error,
        cleanup_verified: true,
    }
}

fn stale(message: &'static str) -> ExecutionFailure {
    clean_failure(DomainError::new(ErrorCode::StaleAuthority, message))
}

fn io_error(error: std::io::Error) -> DomainError {
    DomainError::os(ErrorCode::IoError, "visual file operation failed", &error)
}
