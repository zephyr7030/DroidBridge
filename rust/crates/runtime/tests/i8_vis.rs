//! I8-VIS shared semantic and reference gates.

use contract::{
    Availability, CapabilityState, DisplayGeometry, ErrorCode, ForegroundFact, GrantFacts,
    ImageFormat, NodeBounds, RuntimeHost, RuntimeReadiness, UuidV4, VisualNode,
};
use domain::{
    AdmissionFence, CapabilityContext, DomainError, Preflight, ProviderGenerations, ResolverFacts,
};
use runtime::{
    AdmittedExecution, ArtifactPort, CompositeExecutionSurface, ExecutionCancelOutcome,
    ExecutionFailure, ExecutionPort, FilesystemCandidate, FilesystemPreflightPort,
    LocalExecutionClaim, NativeVisualExecutionSurface, PortFuture, RecoveryProof, RuntimeCore,
    VisualDisplaySnapshot, VisualEncodedImage, VisualHierarchySnapshot, VisualInteractionRequest,
    VisualPrimitivePort, VisualSceneProof, VisualTarget, VisualTransformSource,
    fakes::{FakeArtifacts, FakeCapabilities, FakeHostControl, FakePersistence},
    parse_privileged_hierarchy,
};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

const TIMESTAMP: &str = "2026-09-13T00:00:00.000Z";
const NOW_MS: u64 = 1_789_257_600_000;

fn uuid(value: u64) -> UuidV4 {
    UuidV4::parse(format!("88000000-0000-4000-8000-{value:012x}")).unwrap()
}

const fn availability(state: CapabilityState) -> Availability {
    Availability {
        state,
        reason: None,
    }
}

fn capability(shizuku: CapabilityState, accessibility: CapabilityState) -> CapabilitySnapshot {
    let available = CapabilityState::Available;
    CapabilitySnapshot {
        grants: GrantFacts {
            android_local_network: availability(available),
            android_notifications: availability(available),
            android_notification_listener: availability(available),
            automation_exact_alarm: availability(available),
            visual_accessibility: availability(accessibility),
            visual_media_projection_session: availability(available),
            shizuku_shell: availability(shizuku),
            magisk_module: availability(CapabilityState::Unavailable),
            magisk_root: availability(CapabilityState::Unavailable),
            magisk_framework: availability(CapabilityState::Unavailable),
            magisk_launch: availability(CapabilityState::Unavailable),
            magisk_clipboard: availability(CapabilityState::Unavailable),
            magisk_notifications: availability(CapabilityState::Unavailable),
            magisk_wake_alarm: availability(CapabilityState::Unavailable),
            execution_app_guard: availability(available),
            execution_shell_guard: availability(available),
            execution_root_guard: availability(CapabilityState::Unavailable),
        },
        context: CapabilityContext {
            sdk_int: 37,
            host: RuntimeHost::ApkRuntime,
            readiness: RuntimeReadiness::Ready,
            app_execution_surface: available,
        },
        resolver_facts: ResolverFacts {
            app_native: available,
            app_framework: available,
            shizuku,
            shizuku_root: CapabilityState::Unavailable,
            magisk_native: CapabilityState::Unavailable,
            magisk_framework: CapabilityState::Unavailable,
            magisk_launch: CapabilityState::Unavailable,
            magisk_clipboard: CapabilityState::Unavailable,
            magisk_notifications: CapabilityState::Unavailable,
            accessibility,
            media_projection: available,
            notification_listener: available,
            generations: ProviderGenerations {
                app_native: 4,
                app_framework: 4,
                shizuku: 9,
                shizuku_root: 9,
                magisk_native: 0,
                magisk_framework: 0,
                accessibility: 11,
                media_projection: 12,
                notification_listener: 13,
            },
        },
        fence: AdmissionFence {
            runtime_epoch: uuid(1),
            host_generation: 4,
            runtime_instance_id: uuid(2),
        },
    }
}

use runtime::CapabilitySnapshot;

#[derive(Clone, Default)]
struct NoFilesystem;

impl FilesystemPreflightPort for NoFilesystem {
    fn preflight(
        &self,
        candidate: FilesystemCandidate,
        _call: &contract::FilesystemCall,
    ) -> Result<Preflight, DomainError> {
        Ok(match candidate {
            FilesystemCandidate::App => Preflight::Positive,
            FilesystemCandidate::Shizuku => Preflight::Unknown,
        })
    }
}

impl ExecutionPort for NoFilesystem {
    fn claim_and_start<'a>(
        &'a self,
        _execution: AdmittedExecution,
    ) -> PortFuture<'a, Result<runtime::ExecutionCompletion, ExecutionFailure>> {
        Box::pin(async {
            Err(ExecutionFailure {
                error: DomainError::new(ErrorCode::Unsupported, "filesystem is not installed"),
                cleanup_verified: true,
            })
        })
    }

    fn cancel<'a>(
        &'a self,
        _execution_id: &'a UuidV4,
    ) -> PortFuture<'a, Result<ExecutionCancelOutcome, DomainError>> {
        Box::pin(async { Ok(ExecutionCancelOutcome::CompletionWon) })
    }
}

#[derive(Clone)]
struct FixtureVisualPort {
    state: Arc<Mutex<PortState>>,
}

struct PortState {
    display_generation: u64,
    part_display_generation: u64,
    providers: Vec<runtime::ProviderToken>,
    interactions: Vec<VisualInteractionRequest>,
    transform_sources: Vec<&'static str>,
    window_aside: bool,
    stale_interaction: bool,
    /// An interaction lasts until its claim ends it.
    endless_interaction: bool,
    fatal_hierarchy: bool,
    node_text: Option<String>,
    second_screen: Vec<runtime::SecondScreenRequest>,
    second_screen_app: &'static str,
    second_screen_openings: u64,
    second_screen_nodes: Option<Vec<VisualNode>>,
    second_screen_truncated: bool,
    /// What the second screen shows after each input, until they run out.
    second_screen_pages: std::collections::VecDeque<Vec<VisualNode>>,
    /// Reading the controls fails, because another program holds the reader or for another reason.
    controls_unread: Option<bool>,
    second_screen_refusal: Option<&'static str>,
    second_screen_lent: bool,
    second_screen_taken: bool,
    /// The user pressed Stop, and nobody has taken note yet.
    second_screen_stopped: bool,
    /// The user stops the agent while the controls are read, which is told with them.
    second_screen_stopped_reading: bool,
    /// The user has the app and cannot see the small window.
    second_screen_unseen: bool,
    /// Whether the user can see the small window and the notification.
    second_screen_sight: Option<(bool, bool)>,
}

impl Default for FixtureVisualPort {
    fn default() -> Self {
        Self {
            state: Arc::new(Mutex::new(PortState {
                display_generation: 7,
                part_display_generation: 7,
                providers: Vec::new(),
                interactions: Vec::new(),
                transform_sources: Vec::new(),
                window_aside: false,
                stale_interaction: false,
                endless_interaction: false,
                fatal_hierarchy: false,
                node_text: None,
                second_screen: Vec::new(),
                second_screen_app: "com.example.food",
                second_screen_openings: 1,
                second_screen_nodes: None,
                second_screen_truncated: false,
                second_screen_pages: Default::default(),
                controls_unread: None,
                second_screen_refusal: None,
                second_screen_lent: false,
                second_screen_taken: false,
                second_screen_stopped: false,
                second_screen_stopped_reading: false,
                second_screen_unseen: false,
                second_screen_sight: None,
            })),
        }
    }
}

impl FixtureVisualPort {
    fn providers(&self) -> Vec<runtime::ProviderToken> {
        self.state.lock().unwrap().providers.clone()
    }

    fn interactions(&self) -> Vec<VisualInteractionRequest> {
        self.state.lock().unwrap().interactions.clone()
    }

    fn change_part_display(&self) {
        self.state.lock().unwrap().part_display_generation = 8;
    }

    fn fail_scene_proof(&self) {
        self.state.lock().unwrap().stale_interaction = true;
    }

    fn change_scene(&self) {
        self.state.lock().unwrap().stale_interaction = true;
    }

    fn fail_hierarchy_without_cleanup_proof(&self) {
        self.state.lock().unwrap().fatal_hierarchy = true;
    }

    fn show_text(&self, text: Option<&str>) {
        self.state.lock().unwrap().node_text = text.map(str::to_owned);
    }
}

fn display(generation: u64) -> VisualDisplaySnapshot {
    VisualDisplaySnapshot {
        display: DisplayGeometry {
            width: 1080,
            height: 2400,
            rotation: 0,
            density_dpi: Some(420),
        },
        display_generation: generation,
    }
}

fn png() -> Vec<u8> {
    b"\x89PNG\r\n\x1a\nfixture".to_vec()
}

fn node(node_ref: Option<String>) -> VisualNode {
    VisualNode {
        node_ref,
        text: Some("Settings".to_owned()),
        content_description: None,
        resource_id: Some("android:id/title".to_owned()),
        class_name: Some("android.widget.TextView".to_owned()),
        package_name: Some("com.android.settings".to_owned()),
        bounds: NodeBounds {
            left: 10,
            top: 20,
            right: 300,
            bottom: 120,
        },
        checkable: Some(false),
        checked: Some(false),
        clickable: Some(true),
        enabled: Some(true),
        focusable: Some(true),
        focused: Some(false),
        scrollable: Some(false),
        long_clickable: Some(false),
        password: Some(false),
        selected: Some(false),
        editable: None,
    }
}

impl VisualPrimitivePort for FixtureVisualPort {
    fn display(
        &self,
        execution: &AdmittedExecution,
        _claim: &LocalExecutionClaim,
    ) -> Result<VisualDisplaySnapshot, ExecutionFailure> {
        let mut state = self.state.lock().unwrap();
        state.providers.push(execution.executor.provider);
        // Only the App itself can read the display.
        if execution.executor.provider != runtime::ProviderToken::AppFramework {
            return Err(ExecutionFailure {
                error: DomainError::new(ErrorCode::StaleAuthority, "not the App framework"),
                cleanup_verified: true,
            });
        }
        Ok(display(state.display_generation))
    }

    fn capture_image(
        &self,
        execution: &AdmittedExecution,
        _admitted: &VisualDisplaySnapshot,
        _claim: &LocalExecutionClaim,
    ) -> Result<VisualEncodedImage, ExecutionFailure> {
        let mut state = self.state.lock().unwrap();
        assert!(
            state.window_aside,
            "the host's own window is in the picture"
        );
        state.providers.push(execution.executor.provider);
        Ok(VisualEncodedImage {
            bytes: png(),
            format: ImageFormat::Png,
            width: 1080,
            height: 2400,
            captured_display: Some(display(state.part_display_generation)),
        })
    }

    fn observe_hierarchy(
        &self,
        execution: &AdmittedExecution,
        _admitted: &VisualDisplaySnapshot,
        observation_id: &UuidV4,
        _max_nodes: u32,
        _claim: &LocalExecutionClaim,
    ) -> Result<VisualHierarchySnapshot, ExecutionFailure> {
        let mut state = self.state.lock().unwrap();
        state.providers.push(execution.executor.provider);
        if state.fatal_hierarchy {
            return Err(ExecutionFailure {
                error: DomainError::new(ErrorCode::IoError, "hierarchy cleanup was not verified"),
                cleanup_verified: false,
            });
        }
        if let Some(busy) = state.controls_unread {
            return Err(ExecutionFailure {
                error: if busy {
                    runtime::screen_reader_busy()
                } else {
                    DomainError::new(ErrorCode::IoError, "hierarchy was not read")
                },
                cleanup_verified: true,
            });
        }
        let accessibility = execution.executor.provider == runtime::ProviderToken::Accessibility;
        Ok(VisualHierarchySnapshot {
            display: display(state.part_display_generation),
            foreground: Some(ForegroundFact {
                package: Some("com.android.settings".to_owned()),
                activity: None,
            }),
            nodes: vec![VisualNode {
                text: Some(
                    state
                        .node_text
                        .clone()
                        .unwrap_or_else(|| "Settings".to_owned()),
                ),
                ..node(accessibility.then(|| format!("dbnode:{}:1", observation_id.as_str())))
            }],
            truncated: false,
            proof: if accessibility {
                VisualSceneProof::Accessibility {
                    component_generation: 3,
                    window_id: 9,
                    scene_revision: 4,
                    hierarchy_sha256: "a".repeat(64),
                }
            } else {
                VisualSceneProof::Privileged {
                    hierarchy_sha256: "b".repeat(64),
                }
            },
        })
    }

    fn transform(
        &self,
        _execution: &AdmittedExecution,
        source: VisualTransformSource,
        region: Option<contract::Region>,
        _claim: &LocalExecutionClaim,
    ) -> Result<VisualEncodedImage, ExecutionFailure> {
        let mut state = self.state.lock().unwrap();
        state.transform_sources.push(match source {
            VisualTransformSource::ImmutableArtifact(_) => "artifact",
            VisualTransformSource::Path { .. } => "path",
            VisualTransformSource::ContentUri(_) => "content_uri",
        });
        Ok(VisualEncodedImage {
            bytes: png(),
            format: ImageFormat::Png,
            width: region.as_ref().map_or(1080, |value| value.width),
            height: region.as_ref().map_or(2400, |value| value.height),
            captured_display: None,
        })
    }

    fn interact(
        &self,
        _execution: &AdmittedExecution,
        request: VisualInteractionRequest,
        claim: &LocalExecutionClaim,
    ) -> Result<(), ExecutionFailure> {
        if self.state.lock().unwrap().endless_interaction {
            for _ in 0..200 {
                claim.checkpoint().map_err(|error| ExecutionFailure {
                    error,
                    cleanup_verified: true,
                })?;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        let mut state = self.state.lock().unwrap();
        assert!(
            state.window_aside,
            "the host's own window can take the touch"
        );
        if state.stale_interaction {
            return Err(ExecutionFailure {
                error: DomainError::new(ErrorCode::StaleReference, "scene proof changed"),
                cleanup_verified: true,
            });
        }
        state.interactions.push(request);
        Ok(())
    }

    fn step_aside(&self, aside: bool) {
        let mut state = self.state.lock().unwrap();
        assert_ne!(state.window_aside, aside);
        state.window_aside = aside;
    }

    fn second_screen(
        &self,
        execution: &AdmittedExecution,
        step: &runtime::SecondScreenStep,
        _claim: &LocalExecutionClaim,
    ) -> Result<runtime::SecondScreenReply, ExecutionFailure> {
        let expected = match execution.executor.host {
            RuntimeHost::ApkRuntime => runtime::ProviderToken::Shizuku,
            RuntimeHost::MagiskBackend => runtime::ProviderToken::MagiskNative,
        };
        assert_eq!(execution.executor.provider, expected);
        let mut state = self.state.lock().unwrap();
        state.second_screen.push(step.request.clone());
        assert_eq!(step.agent.as_deref(), Some("Gemini"));
        let mut facts = serde_json::json!({
            "open": true,
            "app": "com.example.opened",
            "foreground": {"package": state.second_screen_app},
            "borrowed": false,
            "generation": 21,
            "openings": state.second_screen_openings,
            "task_id": 5,
            "display": {"width": 1080, "height": 2400, "rotation": 0, "density_dpi": 420},
        });
        let mut image = None;
        if let Some(token) = state.second_screen_refusal {
            facts["refused"] = token.into();
        }
        if state.second_screen_stopped {
            facts = serde_json::json!({"open": false, "stopped_by_user": true});
        }
        if state.second_screen_taken {
            facts = serde_json::json!({
                "open": false, "taken_by_user": true, "main_screen_app": state.second_screen_app,
            });
            if !matches!(
                step.request,
                runtime::SecondScreenRequest::Status | runtime::SecondScreenRequest::Close
            ) {
                facts["refused"] = "TAKEN_BY_USER".into();
            }
        }
        if let Some((window, notice)) = state.second_screen_sight {
            facts["window_shown"] = window.into();
            facts["notice_shown"] = notice.into();
        }
        match &step.request {
            runtime::SecondScreenRequest::TakeStop => state.second_screen_stopped = false,
            runtime::SecondScreenRequest::Observe { include_image, .. } => {
                let text = state
                    .node_text
                    .clone()
                    .unwrap_or_else(|| "Order".to_owned());
                let nodes = state
                    .second_screen_nodes
                    .clone()
                    .unwrap_or_else(|| vec![placed(&text, 100, 200, 300, 260)]);
                facts["nodes"] = serde_json::to_value(nodes).unwrap();
                facts["hierarchy_sha256"] = "c".repeat(64).into();
                if let Some(busy) = state.controls_unread {
                    facts.as_object_mut().unwrap().remove("nodes");
                    facts.as_object_mut().unwrap().remove("hierarchy_sha256");
                    if busy {
                        facts["nodes_refused"] = "READER_BUSY".into();
                    }
                }
                if state.second_screen_stopped_reading {
                    facts.as_object_mut().unwrap().remove("nodes");
                    facts.as_object_mut().unwrap().remove("hierarchy_sha256");
                    facts["nodes_refused"] = "STOPPED_BY_USER".into();
                }
                facts["truncated"] = state.second_screen_truncated.into();
                image = include_image.then(|| vec![0xff, 0xd8, 0xff, 0xd9]);
            }
            runtime::SecondScreenRequest::HandOver { then, .. } => {
                let stays = *then != contract::HandOverThen::Keep;
                facts["main_screen_app"] = state.second_screen_app.into();
                facts["open"] = stays.into();
                facts["waiting"] = stays.into();
                facts["closes"] = (*then == contract::HandOverThen::Close).into();
                facts["message_shown"] = (!state.second_screen_unseen).into();
                facts.as_object_mut().unwrap().remove("app");
                state.second_screen_lent = stays;
            }
            runtime::SecondScreenRequest::Status if state.second_screen_unseen => {
                facts["waiting"] = true.into();
                facts["message_shown"] = false.into();
                facts.as_object_mut().unwrap().remove("app");
            }
            runtime::SecondScreenRequest::Status if state.second_screen_lent => {
                state.second_screen_lent = false;
                facts["returned"] = true.into();
            }
            runtime::SecondScreenRequest::Open { .. }
            | runtime::SecondScreenRequest::Status
            | runtime::SecondScreenRequest::Close => {}
            _ => {
                facts["changed"] = true.into();
                if let Some(page) = state.second_screen_pages.pop_front() {
                    state.second_screen_nodes = Some(page);
                }
            }
        }
        Ok(runtime::SecondScreenReply {
            facts: serde_json::to_vec(&facts).unwrap(),
            image,
        })
    }
}

type VisualSurface =
    NativeVisualExecutionSurface<FakeArtifacts, FakeCapabilities, FixtureVisualPort>;
type TestSurface = CompositeExecutionSurface<
    NoFilesystem,
    runtime::UnavailableExecutionDelegate,
    runtime::UnavailableExecutionDelegate,
    VisualSurface,
>;
type TestCore =
    RuntimeCore<FakePersistence, FakeArtifacts, TestSurface, FakeCapabilities, FakeHostControl>;

fn core(shizuku: CapabilityState, accessibility: CapabilityState) -> (TestCore, FixtureVisualPort) {
    core_with(capability(shizuku, accessibility))
}

fn core_with(snapshot: CapabilitySnapshot) -> (TestCore, FixtureVisualPort) {
    core_on(FakeCapabilities::new(snapshot))
}

fn core_on(capabilities: FakeCapabilities) -> (TestCore, FixtureVisualPort) {
    let artifacts = FakeArtifacts::default();
    let primitive = FixtureVisualPort::default();
    let visual = NativeVisualExecutionSurface::new(artifacts.clone(), capabilities.clone())
        .with_primitives(primitive.clone());
    let core = RuntimeCore::new(
        FakePersistence::default(),
        artifacts,
        CompositeExecutionSurface::new(NoFilesystem).with_visual(visual),
        capabilities.clone(),
        FakeHostControl::new(RecoveryProof::Clean).with_capabilities(capabilities),
    );
    (core, primitive)
}

fn core_with_artifacts(
    shizuku: CapabilityState,
    accessibility: CapabilityState,
    artifacts: FakeArtifacts,
) -> (TestCore, FixtureVisualPort) {
    let capabilities = FakeCapabilities::new(capability(shizuku, accessibility));
    let primitive = FixtureVisualPort::default();
    let visual = NativeVisualExecutionSurface::new(artifacts.clone(), capabilities.clone())
        .with_primitives(primitive.clone());
    let core = RuntimeCore::new(
        FakePersistence::default(),
        artifacts,
        CompositeExecutionSurface::new(NoFilesystem).with_visual(visual),
        capabilities.clone(),
        FakeHostControl::new(RecoveryProof::Clean).with_capabilities(capabilities),
    );
    (core, primitive)
}

async fn submit(
    core: &TestCore,
    id: u64,
    input: serde_json::Value,
    now_ms: u64,
) -> serde_json::Value {
    submit_as(core, None, id, input, now_ms).await
}

async fn submit_as(
    core: &TestCore,
    caller: Option<&str>,
    id: u64,
    input: serde_json::Value,
    now_ms: u64,
) -> serde_json::Value {
    let mut request = serde_json::json!({
        "protocol_version": 1,
        "request_id": format!("10000000-0000-4000-8000-{id:012x}"),
        "agent": "Gemini",
        "payload": input,
    });
    if let Some(caller) = caller {
        request["caller"] = caller.into();
    }
    serde_json::from_slice(
        &runtime::submit_public(
            core,
            &serde_json::to_vec(&request).unwrap(),
            TIMESTAMP.to_owned(),
            now_ms,
            true,
            |_| async { panic!("visual escaped canonical ingress") },
        )
        .await,
    )
    .unwrap()
}

fn observe_payload() -> serde_json::Value {
    serde_json::json!({
        "tool": "visual",
        "action": "observe",
        "input": {"include_image": true, "include_nodes": true, "max_nodes": 500, "screen": "main"}
    })
}

#[tokio::test]
async fn i8_vis_g01_observe_freezes_display_and_each_selected_source_before_side_effects() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let response = submit(&core, 1, observe_payload(), NOW_MS).await;
    assert_eq!(response["outcome"], "success", "{response}");
    assert_eq!(response["result"]["display"]["width"], 1080);
    assert_eq!(response["result"]["image_format"], "png");
    assert!(response["result"]["nodes"][0].get("node_ref").is_some());
    assert_eq!(
        primitive.providers(),
        vec![
            runtime::ProviderToken::AppFramework,
            runtime::ProviderToken::Shizuku,
            runtime::ProviderToken::Accessibility,
        ],
    );
}

#[tokio::test]
async fn i8_vis_g06_changed_display_discards_parts_without_recapture_or_mixed_publication() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    primitive.change_part_display();
    let response = submit(&core, 2, observe_payload(), NOW_MS).await;
    assert_eq!(response["outcome"], "success", "{response}");
    assert_eq!(
        response["result"]["image_unavailable_reason"],
        "STALE_AUTHORITY"
    );
    assert_eq!(
        response["result"]["nodes_unavailable_reason"],
        "STALE_AUTHORITY"
    );
    assert!(response["result"].get("image_ref").is_none());
    assert!(response["result"].get("nodes").is_none());
    assert_eq!(primitive.providers().len(), 3);
}

#[tokio::test]
async fn i8_vis_g08_privileged_xml_reports_nodes_without_identity_and_validates_scene_proof() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Unavailable);
    let observed = submit(&core, 3, observe_payload(), NOW_MS).await;
    let observation_id = observed["result"]["observation_id"].as_str().unwrap();
    assert!(observed["result"]["nodes"][0].get("node_ref").is_none());
    let interacted = submit(
        &core,
        4,
        serde_json::json!({
            "tool": "visual",
            "action": "interact",
            "input": {"operation":"tap","target":"coordinate","observation_id":observation_id,"x":10,"y":20}
        }),
        NOW_MS + 1,
    )
    .await;
    assert_eq!(interacted["outcome"], "success", "{interacted}");
    assert_eq!(interacted["result"]["target"], "coordinate");
    assert_eq!(primitive.interactions().len(), 1);
    // The same call can bring back the screen the input led to, and its references work at once.
    let again = submit(
        &core,
        8,
        serde_json::json!({
            "tool": "visual",
            "action": "interact",
            "input": {"operation":"tap","target":"coordinate","observation_id":observation_id,"x":10,"y":20,"observe":true}
        }),
        NOW_MS + 2,
    )
    .await;
    let after = &again["result"]["observation"];
    assert_eq!(after["screen"], "main", "{again}");
    assert_ne!(after["observation_id"], observation_id, "{again}");
    let next = submit(
        &core,
        9,
        serde_json::json!({
            "tool": "visual",
            "action": "interact",
            "input": {"operation":"tap","target":"coordinate","observation_id":after["observation_id"],"x":10,"y":20}
        }),
        NOW_MS + 3,
    )
    .await;
    assert_eq!(next["outcome"], "success", "{next}");
}

#[tokio::test]
async fn i8_vis_an_observation_right_after_input_lets_the_screen_start_answering_it() {
    let (core, _) = core(CapabilityState::Available, CapabilityState::Unavailable);
    // With no input delivered, an observation starts at once.
    let started = std::time::Instant::now();
    let observed = submit(&core, 5, observe_payload(), NOW_MS).await;
    assert!(started.elapsed() < std::time::Duration::from_millis(200));
    let observation_id = observed["result"]["observation_id"].as_str().unwrap();
    let interacted = submit(
        &core,
        6,
        serde_json::json!({
            "tool": "visual",
            "action": "interact",
            "input": {"operation":"tap","target":"coordinate","observation_id":observation_id,"x":10,"y":20}
        }),
        NOW_MS + 1,
    )
    .await;
    assert_eq!(interacted["outcome"], "success", "{interacted}");
    // Immediately after it, the observation waits for the screen to begin its change.
    let tapped = std::time::Instant::now();
    let after = submit(&core, 7, observe_payload(), NOW_MS + 2).await;
    assert_eq!(after["outcome"], "success", "{after}");
    assert!(tapped.elapsed() >= std::time::Duration::from_millis(250));
}

#[tokio::test]
async fn i8_vis_g07_accessibility_node_ref_remains_bound_to_its_live_provider_and_scene() {
    let (core, primitive) = core(CapabilityState::Unavailable, CapabilityState::Available);
    let observed = submit(&core, 5, observe_payload(), NOW_MS).await;
    let node_ref = observed["result"]["nodes"][0]["node_ref"].as_str().unwrap();
    let interacted = submit(
        &core,
        6,
        serde_json::json!({
            "tool":"visual","action":"interact",
            "input":{"operation":"tap","target":"node","node_ref":node_ref}
        }),
        NOW_MS + 1,
    )
    .await;
    assert_eq!(interacted["outcome"], "success", "{interacted}");
    primitive.fail_scene_proof();
    let stale = submit(
        &core,
        7,
        serde_json::json!({
            "tool":"visual","action":"interact",
            "input":{"operation":"tap","target":"node","node_ref":node_ref}
        }),
        NOW_MS + 2,
    )
    .await;
    assert_eq!(stale["outcome"], "error");
    assert_eq!(stale["error"]["code"], "STALE_REFERENCE");
    // A fresh observation resolves it, and the caller is told so.
    assert_eq!(stale["error"]["retryable"], true, "{stale}");
    assert_eq!(primitive.interactions().len(), 1);
}

#[tokio::test]
async fn i8_vis_g07_coordinates_are_rejected_against_admitted_geometry_before_delivery() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let observed = submit(&core, 8, observe_payload(), NOW_MS).await;
    let observation_id = observed["result"]["observation_id"].as_str().unwrap();
    let rejected = submit(
        &core,
        9,
        serde_json::json!({
            "tool":"visual","action":"interact",
            "input":{"operation":"tap","target":"coordinate","observation_id":observation_id,"x":1080,"y":20}
        }),
        NOW_MS + 1,
    )
    .await;
    assert_eq!(rejected["outcome"], "error");
    assert_eq!(rejected["error"]["code"], "INVALID_ARGUMENT");
    assert!(primitive.interactions().is_empty());
}

#[tokio::test]
async fn i8_vis_g07_expired_observation_never_retargets_coordinate_input() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let observed = submit(&core, 10, observe_payload(), NOW_MS).await;
    let observation_id = observed["result"]["observation_id"].as_str().unwrap();
    let stale = submit(
        &core,
        11,
        serde_json::json!({
            "tool":"visual","action":"interact",
            "input":{"operation":"tap","target":"coordinate","observation_id":observation_id,"x":1,"y":1}
        }),
        NOW_MS + 300_000,
    )
    .await;
    assert_eq!(stale["outcome"], "error");
    assert_eq!(stale["error"]["code"], "STALE_REFERENCE");
    assert!(primitive.interactions().is_empty());
}

#[tokio::test]
async fn i8_vis_g07_changed_scene_rejects_coordinate_and_node_targets() {
    let (core, primitive) = core(CapabilityState::Unavailable, CapabilityState::Available);
    let observed = submit(&core, 12, observe_payload(), NOW_MS).await;
    let observation_id = observed["result"]["observation_id"].as_str().unwrap();
    let node_ref = observed["result"]["nodes"][0]["node_ref"].as_str().unwrap();
    primitive.change_scene();
    let coordinate = submit(
        &core,
        13,
        serde_json::json!({
            "tool":"visual","action":"interact",
            "input":{"operation":"tap","target":"coordinate","observation_id":observation_id,"x":10,"y":20}
        }),
        NOW_MS + 1,
    )
    .await;
    assert_eq!(coordinate["outcome"], "error", "{coordinate}");
    assert_eq!(coordinate["error"]["code"], "STALE_REFERENCE");
    let node = submit(
        &core,
        14,
        serde_json::json!({
            "tool":"visual","action":"interact",
            "input":{"operation":"tap","target":"node","node_ref":node_ref}
        }),
        NOW_MS + 2,
    )
    .await;
    assert_eq!(node["outcome"], "error");
    assert_eq!(node["error"]["code"], "STALE_REFERENCE");
    assert!(primitive.interactions().is_empty());
}

#[tokio::test]
async fn i8_vis_g09_observe_states_what_its_observation_can_address() {
    let (accessibility_core, _primitive) =
        core(CapabilityState::Unavailable, CapabilityState::Available);
    let observed = submit(&accessibility_core, 15, observe_payload(), NOW_MS).await;
    assert_eq!(observed["result"]["interact"]["coordinate"], true);
    assert_eq!(observed["result"]["interact"]["ttl_ms"], 300_000);
    assert!(observed["result"]["nodes"][0].get("node_ref").is_some());
    assert!(
        observed["result"]["interact"]
            .get("node_unavailable_reason")
            .is_none()
    );

    let (privileged, _primitive) = core(CapabilityState::Available, CapabilityState::Unavailable);
    let privileged = submit(&privileged, 16, observe_payload(), NOW_MS).await;
    // The privileged XML carries no addressable identity, so node targets are refused up front.
    assert_eq!(
        privileged["result"]["interact"]["node_unavailable_reason"],
        "NODE_REFS_UNAVAILABLE"
    );
}

#[tokio::test]
async fn i8_vis_g09_image_only_observation_accepts_the_coordinate_it_announces() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let observed = submit(
        &core,
        17,
        serde_json::json!({
            "tool": "visual",
            "action": "observe",
            "input": {"include_image": true, "include_nodes": false, "screen": "main"}
        }),
        NOW_MS,
    )
    .await;
    assert_eq!(observed["result"]["interact"]["coordinate"], true);
    assert!(observed["result"].get("nodes").is_none());
    assert_eq!(
        observed["result"]["foreground"]["package"], "com.android.settings",
        "{observed}"
    );
    assert_eq!(
        observed["result"]["interact"]["node_unavailable_reason"],
        "NODES_NOT_REQUESTED"
    );
    let observation_id = observed["result"]["observation_id"].as_str().unwrap();
    let interacted = submit(
        &core,
        18,
        serde_json::json!({
            "tool":"visual","action":"interact",
            "input":{"operation":"tap","target":"coordinate","observation_id":observation_id,"x":10,"y":20}
        }),
        NOW_MS + 1,
    )
    .await;
    assert_eq!(interacted["outcome"], "success", "{interacted}");
    // The picture moves elsewhere all the time, so only what lies under the point is held.
    assert!(
        matches!(
            primitive.interactions().as_slice(),
            [VisualInteractionRequest::Coordinate { target: Some(target), .. }]
                if target.node.as_ref().and_then(|node| node.text.as_deref()) == Some("Settings")
        ),
        "{:?}",
        primitive.interactions()
    );
}

/// The same gestures reach both screens as the same input, aimed at what was observed.
#[tokio::test]
async fn i8_vis_gestures_reach_either_screen_as_the_same_input() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let mut request = 770;
    for observe in [observe_payload(), second_screen_observe()] {
        let second = observe == second_screen_observe();
        if second {
            primitive.state.lock().unwrap().second_screen_nodes =
                Some(vec![placed("Photo", 0, 0, 1000, 2000)]);
        }
        request += 1;
        let observed = submit(&core, request, observe, NOW_MS).await;
        let id = &observed["result"]["observation_id"];
        let node = &observed["result"]["nodes"][0]["node_ref"];
        let steps = serde_json::json!([
            {"operation": "multi_tap", "observation_id": id, "x": 10, "y": 20, "count": 2},
            {"operation": "multi_tap", "node_ref": node, "count": 3},
            {"operation": "drag", "observation_id": id, "from_x": 10, "from_y": 20, "to_x": 30, "to_y": 40},
            {"operation": "pinch", "observation_id": id, "x": 540, "y": 1000, "scale": 2.0},
            {"operation": "rotate", "observation_id": id, "x": 540, "y": 1000, "degrees": -90},
        ]);
        request += 1;
        let response = submit(&core, request, sequence(steps), NOW_MS + 1).await;
        assert_eq!(response["result"]["delivered"], 5, "{response}");
        let state = primitive.state.lock().unwrap();
        let inputs: Vec<_> = if second {
            state
                .second_screen
                .iter()
                .filter_map(|request| match request {
                    runtime::SecondScreenRequest::Input { input, .. } => Some(input.clone()),
                    _ => None,
                })
                .collect()
        } else {
            drop(state);
            primitive
                .interactions()
                .iter()
                .filter_map(|request| match request {
                    VisualInteractionRequest::Coordinate { input, .. } => Some(input.clone()),
                    _ => None,
                })
                .collect()
        };
        assert!(
            matches!(
                inputs.as_slice(),
                [
                    runtime::ScreenInput::MultiTap { x: 10, y: 20, count: 2 },
                    runtime::ScreenInput::MultiTap { count: 3, .. },
                    runtime::ScreenInput::Drag { from_x: 10, to_y: 40, duration_ms: 300, .. },
                    runtime::ScreenInput::TwoFingers { from_radius, to_radius, degrees: 0, duration_ms: 500, .. },
                    runtime::ScreenInput::TwoFingers { degrees: -90, .. },
                ] if to_radius == &(from_radius * 2)
            ),
            "{inputs:?}"
        );
    }

    for refused in [
        serde_json::json!({"count": 1, "operation": "multi_tap", "target": "coordinate", "x": 1, "y": 1}),
        serde_json::json!({"operation": "pinch", "x": 540, "y": 1000, "scale": 1.0}),
        serde_json::json!({"operation": "pinch", "x": 5, "y": 1000, "scale": 2.0}),
        serde_json::json!({"operation": "rotate", "x": 540, "y": 1000, "degrees": 0}),
    ] {
        request += 1;
        let observed = submit(&core, request, observe_payload(), NOW_MS + 2).await;
        let mut input = refused;
        input["observation_id"] = observed["result"]["observation_id"].clone();
        request += 1;
        let before = primitive.interactions().len();
        let response = submit(
            &core,
            request,
            serde_json::json!({"tool": "visual", "action": "interact", "input": input}),
            NOW_MS + 3,
        )
        .await;
        assert_eq!(response["error"]["code"], "INVALID_ARGUMENT", "{response}");
        assert_eq!(primitive.interactions().len(), before);
    }
}

#[tokio::test]
async fn i8_vis_g10_view_resolves_exactly_one_source_and_publishes_truthful_image_format() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let response = submit(
        &core,
        12,
        serde_json::json!({
            "tool":"visual","action":"view",
            "input":{"path":"/data/local/tmp/source.png","region":{"x":0,"y":0,"width":320,"height":240}}
        }),
        NOW_MS,
    )
    .await;
    assert_eq!(response["outcome"], "success", "{response}");
    assert_eq!(response["result"]["format"], "png");
    assert_eq!(response["result"]["width"], 320);
    assert_eq!(
        primitive.state.lock().unwrap().transform_sources,
        vec!["path"]
    );
}

#[tokio::test]
async fn i8_vis_g09_failed_observe_removes_an_image_published_before_the_failure() {
    let artifacts = FakeArtifacts::default();
    let (core, primitive) = core_with_artifacts(
        CapabilityState::Available,
        CapabilityState::Available,
        artifacts.clone(),
    );
    primitive.fail_hierarchy_without_cleanup_proof();

    let response = submit(&core, 13, observe_payload(), NOW_MS).await;

    assert_eq!(response["outcome"], "error", "{response}");
    assert_eq!(response["error"]["code"], "IO_ERROR");
    assert_eq!(
        artifacts
            .open("dbref:image:00000000-0000-4000-8000-000000000001")
            .unwrap_err()
            .code,
        ErrorCode::NotFound,
    );
}

#[tokio::test]
async fn i8_vis_g05_view_rejects_and_removes_a_mismatched_published_mime() {
    let artifacts = FakeArtifacts::default().with_image_publish_mime("image/heic");
    let (core, _) = core_with_artifacts(
        CapabilityState::Available,
        CapabilityState::Available,
        artifacts.clone(),
    );

    let response = submit(
        &core,
        14,
        serde_json::json!({
            "tool":"visual","action":"view",
            "input":{"path":"/data/local/tmp/source.png"}
        }),
        NOW_MS,
    )
    .await;

    assert_eq!(response["outcome"], "error", "{response}");
    assert_eq!(response["error"]["code"], "IO_ERROR");
    assert_eq!(
        artifacts
            .open("dbref:image:00000000-0000-4000-8000-000000000001")
            .unwrap_err()
            .code,
        ErrorCode::NotFound,
    );
}

#[test]
fn i8_vis_g08_privileged_xml_is_bounded_complete_and_never_mints_node_identity() {
    let xml = br#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
        <hierarchy rotation="0">
          <node index="0" text="A &amp; B" resource-id="pkg:id/title" class="android.widget.TextView" package="pkg" content-desc="Title" checkable="false" checked="false" clickable="true" enabled="true" focusable="true" focused="false" scrollable="false" long-clickable="false" password="false" selected="false" bounds="[1,2][30,40]" />
          <node index="1" text="Second" class="android.view.View" package="pkg" bounds="[0,0][1,1]" />
        </hierarchy>"#;
    let parsed = parse_privileged_hierarchy(xml, 1, display(19)).unwrap();

    assert_eq!(parsed.display, display(19));
    assert_eq!(parsed.nodes.len(), 1);
    assert!(parsed.truncated);
    assert_eq!(parsed.nodes[0].node_ref, None);
    assert_eq!(parsed.nodes[0].editable, None);
    assert_eq!(parsed.nodes[0].text.as_deref(), Some("A & B"));
    assert_eq!(parsed.nodes[0].bounds.left, 1);
    assert_eq!(parsed.nodes[0].bounds.bottom, 40);
    let expected_hash = Sha256::digest(xml)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        parsed.proof,
        VisualSceneProof::Privileged {
            hierarchy_sha256: expected_hash,
        }
    );
}

#[test]
fn i8_vis_g08_empty_node_rect_is_reported_verbatim_and_never_voids_the_page() {
    // uiautomator reports a clipped row of the device's Settings hierarchy as an empty rect
    // (bottom < top); the page around it must still be observed.
    let xml = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?><hierarchy rotation="0">
        <node index="0" text="设置" resource-id="com.android.settings:id/homepage_title" class="android.widget.TextView" package="com.android.settings" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="false" focused="false" scrollable="false" long-clickable="false" password="false" selected="false" bounds="[42,1209][189,1314]" drawing-order="1" hint="" />
        <node index="1" text="历史通知、对话" resource-id="android:id/summary" class="android.widget.TextView" package="com.android.settings" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="false" focused="false" scrollable="false" long-clickable="false" password="false" selected="false" bounds="[210,2706][469,2654]" drawing-order="2" hint="" />
      </hierarchy>"#;
    let parsed = parse_privileged_hierarchy(xml.as_bytes(), 5_000, display(19)).unwrap();

    assert_eq!(parsed.nodes.len(), 2);
    assert!(!parsed.truncated);
    let clipped = parsed
        .nodes
        .iter()
        .find(|node| node.text.as_deref() == Some("历史通知、对话"))
        .expect("the clipped node is reported");
    assert_eq!(
        clipped.bounds,
        NodeBounds {
            left: 210,
            top: 2_706,
            right: 469,
            bottom: 2_654,
        }
    );
}

#[test]
fn i8_vis_g08_privileged_xml_rejects_external_entities_and_malformed_attributes() {
    let external = br#"<!DOCTYPE hierarchy [<!ENTITY xxe SYSTEM 'file:///data/local/tmp/secret'>]><hierarchy><node bounds="[0,0][1,1]" /></hierarchy>"#;
    assert_eq!(
        parse_privileged_hierarchy(external, 1, display(1))
            .unwrap_err()
            .code,
        ErrorCode::IoError,
    );

    let duplicate = br#"<hierarchy><node bounds="[0,0][1,1]" bounds="[0,0][2,2]" /></hierarchy>"#;
    assert_eq!(
        parse_privileged_hierarchy(duplicate, 1, display(1))
            .unwrap_err()
            .code,
        ErrorCode::IoError,
    );

    let non_numeric = br#"<hierarchy><node bounds="[a,0][1,1]" /></hierarchy>"#;
    assert_eq!(
        parse_privileged_hierarchy(non_numeric, 1, display(1))
            .unwrap_err()
            .code,
        ErrorCode::IoError,
    );

    let unclosed = br#"<hierarchy><node bounds="[0,0][1,1]"></hierarchy>"#;
    assert_eq!(
        parse_privileged_hierarchy(unclosed, 1, display(1))
            .unwrap_err()
            .code,
        ErrorCode::IoError,
    );

    let raw_markup = br#"<hierarchy><node text="a<b" bounds="[0,0][1,1]" /></hierarchy>"#;
    assert_eq!(
        parse_privileged_hierarchy(raw_markup, 1, display(1))
            .unwrap_err()
            .code,
        ErrorCode::IoError,
    );

    let malformed_after_limit =
        br#"<hierarchy><node bounds="[0,0][1,1]" /><node text="missing bounds" /></hierarchy>"#;
    assert_eq!(
        parse_privileged_hierarchy(malformed_after_limit, 1, display(1))
            .unwrap_err()
            .code,
        ErrorCode::IoError,
    );

    let malformed_root =
        br#"<hierarchy rotation="0" rotation="1"><node bounds="[0,0][1,1]" /></hierarchy>"#;
    assert_eq!(
        parse_privileged_hierarchy(malformed_root, 1, display(1))
            .unwrap_err()
            .code,
        ErrorCode::IoError,
    );
}

fn scene(nodes: Vec<VisualNode>, hierarchy: &str) -> VisualHierarchySnapshot {
    VisualHierarchySnapshot {
        display: display(1),
        foreground: Some(ForegroundFact {
            package: Some("com.sankuai.meituan".to_owned()),
            activity: None,
        }),
        nodes,
        truncated: false,
        proof: VisualSceneProof::Privileged {
            hierarchy_sha256: hierarchy.to_owned(),
        },
    }
}

fn placed(text: &str, left: i32, top: i32, right: i32, bottom: i32) -> VisualNode {
    VisualNode {
        text: Some(text.to_owned()),
        package_name: Some("com.sankuai.meituan".to_owned()),
        bounds: NodeBounds {
            left,
            top,
            right,
            bottom,
        },
        ..node(None)
    }
}

#[test]
fn i8_vis_coordinate_input_holds_its_target_not_the_whole_scene() {
    let root = placed("", 0, 0, 1264, 2780);
    let search = placed("Search", 1080, 232, 1232, 319);
    let banner = placed("Lunch deals", 0, 400, 1264, 800);
    let observed = scene(vec![root.clone(), search.clone(), banner.clone()], "a");
    // The last node in the provider's order that contains the point is the one input reaches.
    assert_eq!(
        runtime::target_at(&observed.nodes, 1100, 300)
            .unwrap()
            .text
            .as_deref(),
        Some("Search")
    );
    let target = VisualTarget {
        max_nodes: 3,
        package: Some("com.sankuai.meituan".to_owned()),
        node: runtime::target_at(&observed.nodes, 1100, 300),
    };
    let tap = |fresh: &VisualHierarchySnapshot| {
        runtime::verify_coordinate_scene(fresh, &observed.proof, Some((1100, 300)), Some(&target))
    };

    // A rotating banner elsewhere changes the scene but not what the tap reaches.
    let rotated = scene(
        vec![
            root.clone(),
            search.clone(),
            placed("Dinner deals", 0, 400, 1264, 800),
        ],
        "b",
    );
    assert_eq!(tap(&rotated), Ok(()));

    // The target itself changing, or something now on top of it, is stale.
    let renamed = scene(
        vec![
            root.clone(),
            placed("Cancel", 1080, 232, 1232, 319),
            banner.clone(),
        ],
        "c",
    );
    assert_eq!(tap(&renamed).unwrap_err().reason, runtime::STALE_TARGET);
    let covered = scene(
        vec![
            root.clone(),
            search.clone(),
            banner.clone(),
            placed("Popup", 900, 200, 1264, 400),
        ],
        "d",
    );
    assert_eq!(tap(&covered).unwrap_err().reason, runtime::STALE_TARGET);
    let moved = scene(
        vec![root.clone(), placed("Search", 1080, 332, 1232, 419)],
        "e",
    );
    assert_eq!(tap(&moved).unwrap_err().code, ErrorCode::StaleReference);

    // Another App in front is a different window, whatever sits under the point.
    let mut other = rotated.clone();
    other.foreground = Some(ForegroundFact {
        package: Some("com.android.settings".to_owned()),
        activity: None,
    });
    assert_eq!(tap(&other).unwrap_err().reason, runtime::STALE_WINDOW);

    // A swipe aims at no single node, so only the window is held.
    let swipe = VisualTarget {
        node: None,
        ..target.clone()
    };
    assert_eq!(
        runtime::verify_coordinate_scene(&renamed, &observed.proof, None, Some(&swipe)),
        Ok(())
    );

    // An observation without nodes saw only the whole scene, so the whole scene is held.
    assert_eq!(
        runtime::verify_coordinate_scene(&observed, &observed.proof, Some((1100, 300)), None),
        Ok(())
    );
    assert_eq!(
        runtime::verify_coordinate_scene(&rotated, &observed.proof, Some((1100, 300)), None)
            .unwrap_err()
            .reason,
        runtime::STALE_SCENE
    );
}

#[tokio::test]
async fn i8_vis_focused_input_holds_the_app_its_observation_saw() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let observed = submit(&core, 40, observe_payload(), NOW_MS).await;
    let observation_id = observed["result"]["observation_id"].as_str().unwrap();
    let key = submit(
        &core,
        41,
        serde_json::json!({
            "tool":"visual","action":"interact",
            "input":{"operation":"key","key_code":4,"observation_id":observation_id}
        }),
        NOW_MS + 1,
    )
    .await;
    assert_eq!(key["outcome"], "success", "{key}");
    let text = submit(
        &core,
        42,
        serde_json::json!({
            "tool":"visual","action":"interact",
            "input":{"operation":"text","text":"hi","observation_id":observation_id}
        }),
        NOW_MS + 2,
    )
    .await;
    assert_eq!(text["outcome"], "success", "{text}");
    let expected = Some("com.android.settings".to_owned());
    assert_eq!(
        primitive.interactions(),
        vec![
            VisualInteractionRequest::Key {
                key_code: 4,
                meta_state: 0,
                expected_package: expected.clone(),
            },
            VisualInteractionRequest::FocusedText {
                text: "hi".to_owned(),
                expected_package: expected,
            },
        ]
    );
}

#[tokio::test]
async fn i8_vis_focused_input_without_an_observation_holds_nothing() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let key = submit(
        &core,
        43,
        serde_json::json!({
            "tool":"visual","action":"interact",
            "input":{"operation":"key","key_code":3}
        }),
        NOW_MS,
    )
    .await;
    assert_eq!(key["outcome"], "success", "{key}");
    assert_eq!(
        primitive.interactions(),
        vec![VisualInteractionRequest::Key {
            key_code: 3,
            meta_state: 0,
            expected_package: None,
        }]
    );
}

#[tokio::test]
async fn i8_vis_focused_input_rejects_an_unknown_observation() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let text = submit(
        &core,
        44,
        serde_json::json!({
            "tool":"visual","action":"interact",
            "input":{
                "operation":"text","text":"hi",
                "observation_id":"88000000-0000-4000-8000-0000000000ff"
            }
        }),
        NOW_MS,
    )
    .await;
    assert_eq!(text["outcome"], "error", "{text}");
    assert_eq!(text["error"]["code"], "STALE_REFERENCE");
    assert!(primitive.interactions().is_empty());
}

#[test]
fn i8_vis_foreground_package_must_be_the_observed_one() {
    let fresh = |package: Option<&str>| VisualHierarchySnapshot {
        display: display(7),
        foreground: Some(ForegroundFact {
            package: package.map(str::to_owned),
            activity: None,
        }),
        nodes: Vec::new(),
        truncated: false,
        proof: VisualSceneProof::Privileged {
            hierarchy_sha256: "b".repeat(64),
        },
    };
    assert!(runtime::verify_foreground_package(&fresh(Some("a.b")), "a.b").is_ok());
    for stale in [Some("c.d"), None] {
        let error = runtime::verify_foreground_package(&fresh(stale), "a.b").unwrap_err();
        assert_eq!(error.code, ErrorCode::StaleReference);
    }
}

fn key_back(lease_id: Option<&str>) -> serde_json::Value {
    let mut input = serde_json::json!({"operation":"key","key_code":4});
    if let Some(lease_id) = lease_id {
        input["lease_id"] = serde_json::json!(lease_id);
    }
    serde_json::json!({"tool":"visual","action":"interact","input":input})
}

#[tokio::test]
async fn i8_vis_lease_gives_screen_input_to_one_holder_until_released_or_lapsed() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let acquire = |ttl_ms: u64| {
        serde_json::json!({
            "tool":"visual","action":"lease",
            "input":{"operation":"acquire","ttl_ms":ttl_ms}
        })
    };

    let first = submit(&core, 50, acquire(5_000), NOW_MS).await;
    assert_eq!(first["outcome"], "success", "{first}");
    assert_eq!(first["result"]["expires_in_ms"], 5_000);
    let lease = first["result"]["lease_id"].as_str().unwrap().to_owned();

    let second = submit(&core, 51, acquire(5_000), NOW_MS + 1).await;
    assert_eq!(second["error"]["code"], "ALREADY_EXISTS", "{second}");

    let without = submit(&core, 52, key_back(None), NOW_MS + 2).await;
    assert_eq!(without["error"]["code"], "PERMISSION_DENIED", "{without}");
    let foreign = submit(
        &core,
        53,
        key_back(Some("88000000-0000-4000-8000-0000000000aa")),
        NOW_MS + 3,
    )
    .await;
    assert_eq!(foreign["error"]["code"], "PERMISSION_DENIED", "{foreign}");
    assert!(primitive.interactions().is_empty());

    let holder = submit(&core, 54, key_back(Some(&lease)), NOW_MS + 4).await;
    assert_eq!(holder["outcome"], "success", "{holder}");
    let observed = submit(&core, 55, observe_payload(), NOW_MS + 5).await;
    assert_eq!(observed["outcome"], "success", "{observed}");

    let stranger_release = submit(
        &core,
        56,
        serde_json::json!({
            "tool":"visual","action":"lease",
            "input":{"operation":"release","lease_id":"88000000-0000-4000-8000-0000000000aa"}
        }),
        NOW_MS + 6,
    )
    .await;
    assert_eq!(stranger_release["error"]["code"], "PERMISSION_DENIED");

    let release = submit(
        &core,
        57,
        serde_json::json!({
            "tool":"visual","action":"lease",
            "input":{"operation":"release","lease_id":lease}
        }),
        NOW_MS + 7,
    )
    .await;
    assert_eq!(release["outcome"], "success", "{release}");
    assert_eq!(release["result"]["expires_in_ms"], 0);

    let stale = submit(&core, 58, key_back(Some(&lease)), NOW_MS + 8).await;
    assert_eq!(stale["error"]["code"], "STALE_REFERENCE", "{stale}");
    let free = submit(&core, 59, key_back(None), NOW_MS + 9).await;
    assert_eq!(free["outcome"], "success", "{free}");
}

#[tokio::test]
async fn i8_vis_lease_lapses_without_use_and_is_renewed_by_use() {
    let (core, _primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let acquired = submit(
        &core,
        60,
        serde_json::json!({
            "tool":"visual","action":"lease",
            "input":{"operation":"acquire","ttl_ms":1_000}
        }),
        NOW_MS,
    )
    .await;
    let lease = acquired["result"]["lease_id"].as_str().unwrap().to_owned();

    let renewed = submit(&core, 61, key_back(Some(&lease)), NOW_MS + 900).await;
    assert_eq!(renewed["outcome"], "success", "{renewed}");
    let still_held = submit(&core, 62, key_back(None), NOW_MS + 1_800).await;
    assert_eq!(
        still_held["error"]["code"], "PERMISSION_DENIED",
        "{still_held}"
    );

    // Nobody took the screen after the lease lapsed, so its holder carries on and holds it again.
    let resumed = submit(&core, 65, key_back(Some(&lease)), NOW_MS + 2_500).await;
    assert_eq!(resumed["outcome"], "success", "{resumed}");
    let held_again = submit(&core, 66, key_back(None), NOW_MS + 3_000).await;
    assert_eq!(held_again["error"]["code"], "PERMISSION_DENIED");

    let lapsed = submit(&core, 63, key_back(None), NOW_MS + 4_000).await;
    assert_eq!(lapsed["outcome"], "success", "{lapsed}");
    let gone = submit(&core, 64, key_back(Some(&lease)), NOW_MS + 4_001).await;
    assert_eq!(gone["error"]["code"], "STALE_REFERENCE", "{gone}");
}

/// A boot clock whose sleeps wait until the test releases them.
struct HeldClock {
    boot_ms: std::sync::atomic::AtomicU64,
    sleeps: std::sync::atomic::AtomicU64,
    gate: tokio::sync::Semaphore,
}

impl runtime::AutomationClock for HeldClock {
    fn boot_millis(&self) -> Result<u64, DomainError> {
        Ok(self.boot_ms.load(std::sync::atomic::Ordering::SeqCst))
    }

    fn sleep<'a>(&'a self, duration_ms: u64) -> PortFuture<'a, Result<(), DomainError>> {
        Box::pin(async move {
            self.sleeps
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.gate.acquire().await.unwrap().forget();
            self.boot_ms
                .fetch_add(duration_ms, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        })
    }

    fn wall(&self) -> Result<(String, u64), DomainError> {
        Ok((TIMESTAMP.to_owned(), NOW_MS))
    }
}

#[tokio::test]
async fn i8_vis_cancelling_an_element_wait_never_acts_on_the_element_that_appears() {
    let (core, port) = core(CapabilityState::Unavailable, CapabilityState::Available);
    port.show_text(Some("Loading"));
    let saved = submit(
        &core,
        20,
        serde_json::json!({
            "tool": "automation",
            "action": "save",
            "input": {
                "name": "element",
                "enabled": true,
                "trigger": {"type": "interval", "every_ms": 60_000},
                "action": {"type": "call", "tool": "visual", "action": "element", "args": {
                    "operation": "tap", "by": "text", "value": "Settings", "wait_ms": 30_000,
                }},
            },
        }),
        NOW_MS,
    )
    .await;
    assert_eq!(saved["outcome"], "success", "{saved}");
    let automation_id = UuidV4::parse(
        saved["result"]["automation_id"]
            .as_str()
            .unwrap()
            .to_owned(),
    )
    .unwrap();
    let execution = match core
        .admit_due_automation(&automation_id, "2026-09-13T00:01:00.000Z".to_owned())
        .await
        .unwrap()
    {
        runtime::AutomationAdmission::Admitted(execution) => *execution,
        other => panic!("expected admission, got {other:?}"),
    };
    let task_id = execution.summary.task_id.clone();
    let clock = Arc::new(HeldClock {
        boot_ms: std::sync::atomic::AtomicU64::new(1_000),
        sleeps: std::sync::atomic::AtomicU64::new(0),
        gate: tokio::sync::Semaphore::new(0),
    });
    let run = {
        let core = core.clone();
        let clock = Arc::clone(&clock);
        tokio::spawn(async move { core.run_automation_execution(execution, &*clock).await })
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while clock.sleeps.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the element step waits for its element");

    // The element appears exactly as the owner cancels the wait.
    port.show_text(None);
    let cancelled = submit(
        &core,
        21,
        serde_json::json!({"tool": "task_control", "action": "cancel", "input": {"task_id": task_id}}),
        NOW_MS,
    )
    .await;
    assert_eq!(cancelled["result"]["cancel_requested"], true, "{cancelled}");
    let summary = tokio::time::timeout(std::time::Duration::from_secs(10), run)
        .await
        .expect("cancellation wakes the element wait")
        .unwrap()
        .unwrap();
    assert_eq!(summary.state, contract::AutomationExecutionState::Cancelled);
    assert!(port.interactions().is_empty(), "{:?}", port.interactions());
}

fn second_screen_observe() -> serde_json::Value {
    serde_json::json!({
        "tool": "visual",
        "action": "observe",
        "input": {"include_image": true, "include_nodes": true, "max_nodes": 500, "screen": "second"}
    })
}

fn interact(input: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"tool": "visual", "action": "interact", "input": input})
}

#[tokio::test]
async fn i8_vis_second_screen_references_are_only_used_on_the_second_screen() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let observed = submit(&core, 300, second_screen_observe(), NOW_MS).await;
    assert_eq!(observed["outcome"], "success", "{observed}");
    let result = &observed["result"];
    assert_eq!(result["screen"], "second");
    assert_eq!(result["image_format"], "jpeg");
    assert_eq!(result["foreground"]["package"], "com.example.food");
    let node_ref = result["nodes"][0]["node_ref"].as_str().unwrap();
    let observation_id = result["observation_id"].as_str().unwrap();

    for (id, input) in [
        (
            301,
            serde_json::json!({"operation":"tap","target":"node","node_ref":node_ref}),
        ),
        (
            302,
            serde_json::json!({"operation":"long_press","target":"coordinate","observation_id":observation_id,"x":110,"y":210}),
        ),
        (
            303,
            serde_json::json!({"operation":"key","key_code":4,"observation_id":observation_id}),
        ),
        (
            304,
            serde_json::json!({"operation":"text","text":"\u{5348}\u{996d}","node_ref":node_ref}),
        ),
    ] {
        let response = submit(&core, id, interact(input), NOW_MS + id).await;
        assert_eq!(response["outcome"], "success", "{response}");
        assert_eq!(response["result"]["screen_changed"], true, "{response}");
    }
    assert!(primitive.interactions().is_empty());
    assert!(primitive.providers().is_empty());
    let sent: Vec<_> = primitive
        .state
        .lock()
        .unwrap()
        .second_screen
        .iter()
        .filter(|request| {
            !matches!(
                request,
                runtime::SecondScreenRequest::Observe { .. } | runtime::SecondScreenRequest::Status
            )
        })
        .cloned()
        .collect();
    assert!(
        matches!(
            sent.as_slice(),
            [
                // The middle of the node's bounds.
                runtime::SecondScreenRequest::Input {
                    place: runtime::SecondScreenPlace {
                        generation: 21,
                        openings: 1,
                        task_id: 5,
                        activity: None,
                    },
                    input: runtime::ScreenInput::Tap { x: 200, y: 230 }
                },
                runtime::SecondScreenRequest::Input {
                    place: runtime::SecondScreenPlace {
                        generation: 21,
                        openings: 1,
                        task_id: 5,
                        activity: None,
                    },
                    input: runtime::ScreenInput::LongPress { x: 110, y: 210 }
                },
                runtime::SecondScreenRequest::Input {
                    place: runtime::SecondScreenPlace {
                        generation: 21,
                        openings: 1,
                        task_id: 5,
                        activity: None,
                    },
                    input: runtime::ScreenInput::Key { key_code: 4, .. }
                },
                runtime::SecondScreenRequest::Text {
                    place: runtime::SecondScreenPlace {
                        generation: 21,
                        openings: 1,
                        task_id: 5,
                        activity: None,
                    },
                    target: Some(_),
                    ..
                },
            ]
        ),
        "{sent:?}"
    );
}

#[tokio::test]
async fn i8_vis_controls_that_cannot_be_read_are_not_taken_for_a_changed_screen() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Unavailable);
    let mut id = 900;
    for screen in ["main", "second"] {
        let mut observe = second_screen_observe();
        observe["input"]["screen"] = screen.into();
        id += 1;
        let readable = submit(&core, id, observe.clone(), NOW_MS + id).await;
        for (busy, token, reason, advice) in [
            (
                true,
                "SCREEN_READER_BUSY",
                "another program uses Android's only screen reader",
                "Ask the user to close that program",
            ),
            (
                false,
                "IO_ERROR",
                "the controls of the screen could not be read",
                "Observe again",
            ),
        ] {
            primitive.state.lock().unwrap().controls_unread = Some(busy);
            id += 1;
            let unread = submit(&core, id, observe.clone(), NOW_MS + id).await;
            let result = &unread["result"];
            assert_eq!(result["nodes_unavailable_reason"], token, "{unread}");
            assert_eq!(result["interact"]["coordinate"], false, "{unread}");
            assert!(result["image_ref"].is_string(), "{unread}");
            let notice = result["notice"].as_str().unwrap();
            assert!(notice.contains(advice), "{notice}");

            let tap = |observed: &serde_json::Value| {
                interact(serde_json::json!({
                    "operation": "tap", "target": "coordinate", "x": 110, "y": 210,
                    "observation_id": observed["result"]["observation_id"]
                }))
            };
            id += 1;
            let refused = submit(&core, id, tap(&unread), NOW_MS + id).await;
            assert_eq!(
                refused["error"]["code"], "CAPABILITY_UNAVAILABLE",
                "{refused}"
            );
            assert_eq!(
                refused["error"]["details"]["reason"],
                "the controls of the screen could not be read",
                "{screen}: {refused}"
            );
            // The check before the tap cannot read the screen either.
            if screen == "second" {
                id += 1;
                let refused = submit(&core, id, tap(&readable), NOW_MS + id).await;
                assert_eq!(refused["error"]["details"]["reason"], reason, "{refused}");
            }
            primitive.state.lock().unwrap().controls_unread = None;
        }
    }
    assert!(primitive.interactions().is_empty());
    assert_eq!(second_screen_inputs(&primitive), 0);
}

/// Another program's screen reader disconnects the App's accessibility service while it is held.
#[tokio::test]
async fn i8_vis_a_suspended_accessibility_service_is_waited_for_and_then_named() {
    let mut suspended = capability(CapabilityState::Unavailable, CapabilityState::Unavailable);
    suspended.grants.visual_accessibility.reason = Some("SERVICE_SUSPENDED".to_owned());
    let capabilities = FakeCapabilities::new(suspended.clone());
    let (core, primitive) = core_on(capabilities.clone());
    let mut observe = second_screen_observe();
    observe["input"]["screen"] = "main".into();
    let busy = submit(&core, 950, observe.clone(), NOW_MS).await;
    let result = &busy["result"];
    assert_eq!(
        result["nodes_unavailable_reason"], "SCREEN_READER_BUSY",
        "{busy}"
    );
    assert_eq!(result["interact"]["coordinate"], false, "{busy}");
    let notice = result["notice"].as_str().unwrap();
    assert!(
        notice.contains("Ask the user to close that program"),
        "{notice}"
    );

    let tap = interact(serde_json::json!({
        "operation": "tap", "target": "coordinate", "x": 110, "y": 210,
        "observation_id": result["observation_id"]
    }));
    let refused = submit(&core, 951, tap, NOW_MS + 1).await;
    assert_eq!(
        refused["error"]["details"]["reason"], "another program uses Android's only screen reader",
        "{refused}"
    );
    assert!(primitive.interactions().is_empty());

    let release = async {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        capabilities.set(capability(
            CapabilityState::Unavailable,
            CapabilityState::Available,
        ));
    };
    let (seen, ()) = tokio::join!(submit(&core, 952, observe, NOW_MS + 2), release);
    assert!(seen["result"]["nodes"].is_array(), "{seen}");
    assert_eq!(seen["result"]["interact"]["coordinate"], true, "{seen}");
}

#[tokio::test]
async fn i8_vis_a_stop_reaches_a_call_that_still_waits_for_the_screen_reader() {
    let ready = capability(CapabilityState::Unavailable, CapabilityState::Available);
    let mut suspended = capability(CapabilityState::Unavailable, CapabilityState::Unavailable);
    suspended.grants.visual_accessibility.reason = Some("SERVICE_SUSPENDED".to_owned());
    let capabilities = FakeCapabilities::new(ready.clone());
    let (core, primitive) = core_on(capabilities.clone());
    let mut observe = second_screen_observe();
    observe["input"]["screen"] = "main".into();
    let observed = submit_as(&core, Some("a"), 953, observe, NOW_MS).await;
    let tap = interact(serde_json::json!({
        "operation": "tap", "target": "coordinate", "x": 110, "y": 210,
        "observation_id": observed["result"]["observation_id"]
    }));
    capabilities.set(suspended);
    let (stopped, ()) = tokio::join!(submit_as(&core, Some("a"), 954, tap, NOW_MS + 1), async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        runtime::stop_main_screen_agent(&core, NOW_MS + 2).unwrap();
        capabilities.set(ready);
    });
    assert_eq!(
        stopped["error"]["details"]["reason"], "stopped by the user on the phone",
        "{stopped}"
    );
    assert!(primitive.interactions().is_empty());
}

#[tokio::test]
async fn i8_vis_second_screen_input_is_refused_when_its_target_or_app_changed() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let observed = submit(&core, 310, second_screen_observe(), NOW_MS).await;
    let node_ref = observed["result"]["nodes"][0]["node_ref"].as_str().unwrap();
    let observation_id = observed["result"]["observation_id"].as_str().unwrap();
    primitive.show_text(Some("Pay"));
    let tap = interact(serde_json::json!({"operation":"tap","target":"node","node_ref":node_ref}));
    let response = submit(&core, 311, tap, NOW_MS + 1).await;
    assert_eq!(response["error"]["code"], "STALE_REFERENCE", "{response}");
    let tap = interact(serde_json::json!({
        "operation":"tap","target":"coordinate","observation_id":observation_id,"x":110,"y":210
    }));
    let response = submit(&core, 312, tap, NOW_MS + 2).await;
    assert_eq!(response["error"]["code"], "STALE_REFERENCE", "{response}");
    primitive.state.lock().unwrap().second_screen_app = "com.example.other";
    let key = interact(serde_json::json!({
        "operation":"key","key_code":4,"observation_id":observation_id
    }));
    let response = submit(&core, 313, key, NOW_MS + 3).await;
    assert_eq!(response["error"]["code"], "STALE_REFERENCE", "{response}");
    // The same app once more is another page, whose editor with input focus is not the one seen.
    {
        let mut state = primitive.state.lock().unwrap();
        state.second_screen_app = "com.example.food";
        state.second_screen_openings += 1;
    }
    let text = interact(serde_json::json!({
        "operation":"text","text":"note","observation_id":observation_id
    }));
    let response = submit(&core, 314, text, NOW_MS + 4).await;
    assert_eq!(response["error"]["code"], "STALE_REFERENCE", "{response}");
    assert!(
        primitive
            .state
            .lock()
            .unwrap()
            .second_screen
            .iter()
            .all(|request| matches!(
                request,
                runtime::SecondScreenRequest::Observe { .. } | runtime::SecondScreenRequest::Status
            ))
    );
}

#[tokio::test]
async fn i8_vis_a_refusal_because_the_screen_changed_brings_the_screen_as_it_is() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let observed = submit(&core, 320, second_screen_observe(), NOW_MS).await;
    let tap = |node_ref: &serde_json::Value, observe: bool| {
        interact(serde_json::json!({
            "operation":"tap","target":"node","node_ref":node_ref,"observe":observe
        }))
    };
    let seen = &observed["result"]["nodes"][0]["node_ref"];
    primitive.show_text(Some("Pay"));

    let refused = submit(&core, 321, tap(seen, true), NOW_MS + 1).await;
    assert_eq!(refused["error"]["code"], "STALE_REFERENCE", "{refused}");
    assert_eq!(refused["observation"]["screen"], "second", "{refused}");
    let now = &refused["observation"]["nodes"][0];
    assert_eq!(now["text"], "Pay", "{refused}");
    let went_on = submit(&core, 322, tap(&now["node_ref"], true), NOW_MS + 2).await;
    assert_eq!(went_on["outcome"], "success", "{went_on}");

    let steps = serde_json::json!({"tool":"visual","action":"sequence","input":{
        "steps":[{"operation":"tap","target":"node","node_ref":seen}],"observe":true}});
    let refused = submit(&core, 323, steps, NOW_MS + 3).await;
    assert_eq!(refused["error"]["code"], "STALE_REFERENCE", "{refused}");
    assert_eq!(refused["observation"]["screen"], "second", "{refused}");

    let not_asked = submit(&core, 324, tap(seen, false), NOW_MS + 4).await;
    assert_eq!(not_asked["error"]["code"], "STALE_REFERENCE", "{not_asked}");
    assert!(not_asked.get("observation").is_none(), "{not_asked}");
}

#[tokio::test]
async fn i8_vis_a_refusal_stands_when_the_screen_cannot_be_shown_or_did_not_change() {
    let (core, primitive) = core(CapabilityState::Unavailable, CapabilityState::Available);
    let observed = submit(&core, 330, observe_payload(), NOW_MS).await;
    let tap = interact(serde_json::json!({
        "operation":"tap","target":"node","observe":true,
        "node_ref":observed["result"]["nodes"][0]["node_ref"]
    }));
    primitive.fail_scene_proof();
    let refused = submit(&core, 331, tap.clone(), NOW_MS + 1).await;
    assert_eq!(refused["error"]["code"], "STALE_REFERENCE", "{refused}");
    assert_eq!(refused["observation"]["screen"], "main", "{refused}");

    let ended = interact(serde_json::json!({
        "operation":"key","key_code":4,"observe":true,
        "lease_id":"88000000-0000-4000-8000-0000000000aa"
    }));
    let ended = submit(&core, 332, ended, NOW_MS + 2).await;
    assert_eq!(ended["error"]["code"], "STALE_REFERENCE", "{ended}");
    assert!(ended.get("observation").is_none(), "{ended}");

    // The display changes while it is read, so the look itself fails.
    primitive.state.lock().unwrap().part_display_generation += 1;
    let unseen = submit(&core, 333, tap, NOW_MS + 3).await;
    assert_eq!(unseen["error"]["code"], "STALE_REFERENCE", "{unseen}");
    assert!(unseen.get("observation").is_none(), "{unseen}");
}

#[tokio::test]
async fn i8_vis_an_app_the_user_took_is_left_to_them() {
    let (available, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let call = |input: serde_json::Value| serde_json::json!({"tool":"visual","action":"second_screen","input":input});
    primitive.state.lock().unwrap().second_screen_taken = true;
    let looked = submit(&available, 360, second_screen_observe(), NOW_MS).await;
    assert_eq!(
        looked["error"]["details"]["reason"], "the user took the app to the main screen",
        "{looked}"
    );
    // Asking about it answers at once: there is no Done to wait for.
    let waited = submit(
        &available,
        361,
        call(serde_json::json!({"operation":"wait"})),
        NOW_MS + 1,
    )
    .await;
    assert_eq!(waited["result"]["open"], false, "{waited}");
    assert_eq!(waited["result"]["handoff"], "kept", "{waited}");
    assert_eq!(waited["result"]["main_screen_app"], "com.example.food");
    let next = waited["result"]["next"].as_str().unwrap();
    assert!(next.contains("Leave that app to them"), "{waited}");
    let closed = submit(
        &available,
        362,
        call(serde_json::json!({"operation":"close"})),
        NOW_MS + 2,
    )
    .await;
    assert_eq!(closed["result"]["handoff"], "kept", "{closed}");
}

#[tokio::test]
async fn i8_vis_waiting_for_a_user_who_does_nothing_ends() {
    let (available, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let call = |input: serde_json::Value| serde_json::json!({"tool":"visual","action":"second_screen","input":input});
    primitive.state.lock().unwrap().second_screen_unseen = true;
    let handed = submit(
        &available,
        340,
        call(serde_json::json!({"operation":"hand_over","then":"resume","message":"请输入密码"})),
        NOW_MS,
    )
    .await;
    assert_eq!(handed["result"]["message_shown"], false, "{handed}");
    let next = handed["result"]["next"].as_str().unwrap();
    assert!(next.contains("End your turn now"), "{handed}");
    for step in 1..4 {
        let waited = submit(
            &available,
            340 + step,
            call(serde_json::json!({"operation":"wait"})),
            NOW_MS + step,
        )
        .await;
        assert_eq!(waited["result"]["handoff"], "with_user", "{waited}");
    }
    let over = submit(
        &available,
        350,
        call(serde_json::json!({"operation":"wait"})),
        NOW_MS + 5,
    )
    .await;
    assert_eq!(
        over["error"]["details"]["reason"], "the user has not finished with the app",
        "{over}"
    );
    // Once the app is back, the next hand-over may be waited for again.
    submit(&available, 351, second_screen_observe(), NOW_MS + 6).await;
    let again = submit(
        &available,
        352,
        call(serde_json::json!({"operation":"wait"})),
        NOW_MS + 7,
    )
    .await;
    assert_eq!(again["result"]["handoff"], "with_user", "{again}");
}

#[tokio::test]
async fn i8_vis_second_screen_tells_the_agent_how_to_finish_and_never_falls_back() {
    let (available, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let call = |input: serde_json::Value| serde_json::json!({"tool":"visual","action":"second_screen","input":input});
    let opened = submit(
        &available,
        320,
        call(serde_json::json!({"operation":"open","package_name":"com.example.food"})),
        NOW_MS,
    )
    .await;
    let next = opened["result"]["next"].as_str().unwrap();
    assert!(
        next.contains("hand_over") && next.contains("close"),
        "{opened}"
    );
    let handed = submit(
        &available,
        321,
        call(serde_json::json!({"operation":"hand_over","then":"keep"})),
        NOW_MS + 1,
    )
    .await;
    assert_eq!(handed["result"]["main_screen_app"], "com.example.food");
    assert_eq!(handed["result"]["open"], false, "{handed}");
    assert_eq!(handed["result"]["handoff"], "kept", "{handed}");
    assert_eq!(handed["result"]["message_shown"], false, "{handed}");
    let closing = submit(
        &available,
        330,
        call(serde_json::json!({"operation":"hand_over","then":"close","message":"请付款"})),
        NOW_MS + 1,
    )
    .await;
    assert_eq!(closing["result"]["handoff"], "with_user", "{closing}");
    assert_eq!(closing["result"]["message_shown"], true, "{closing}");
    assert_eq!(closing["result"]["input_lease"], "not_held", "{closing}");
    primitive.state.lock().unwrap().second_screen_lent = false;
    let leased = submit(
        &available,
        329,
        serde_json::json!({"tool":"visual","action":"lease","input":{"operation":"acquire"}}),
        NOW_MS + 1,
    )
    .await;
    // Asked to act, the user presses Done and the same call returns with the app back.
    let acted = submit(
        &available,
        327,
        call(serde_json::json!({"operation":"hand_over","then":"resume","message":"请输入密码"})),
        NOW_MS + 2,
    )
    .await;
    assert_eq!(acted["result"]["app"], "com.example.opened", "{acted}");
    assert_eq!(acted["result"]["handoff"], "returned", "{acted}");
    assert_eq!(acted["result"]["input_lease"], "resumed", "{acted}");
    assert_ne!(acted["result"]["next"], opened["result"]["next"]);
    // The same lease works on, long after it would have lapsed while the user had the app.
    let seen = submit(&available, 331, second_screen_observe(), NOW_MS + 3).await;
    let tapped = submit(
        &available,
        332,
        interact(serde_json::json!({
            "operation": "tap", "target": "node",
            "node_ref": seen["result"]["nodes"][0]["node_ref"],
            "lease_id": leased["result"]["lease_id"],
            "observe": true,
        })),
        NOW_MS + 4,
    )
    .await;
    assert_eq!(tapped["result"]["delivered"], true, "{tapped}");
    let after = &tapped["result"]["observation"];
    assert_eq!(after["screen"], "second", "{tapped}");
    assert_ne!(
        after["nodes"][0]["node_ref"], seen["result"]["nodes"][0]["node_ref"],
        "{tapped}"
    );
    let blank = submit(
        &available,
        328,
        call(serde_json::json!({"operation":"hand_over","then":"resume","message":" "})),
        NOW_MS + 3,
    )
    .await;
    assert_eq!(blank["error"]["code"], "INVALID_ARGUMENT", "{blank}");
    for (id, token, code) in [
        (322, "APP_IN_USE", "PERMISSION_DENIED"),
        (323, "PHONE_SCREEN_OFF", "CAPABILITY_UNAVAILABLE"),
        (324, "STOPPED_BY_USER", "PERMISSION_DENIED"),
        (325, "NOT_A_KNOWN_TOKEN", "IO_ERROR"),
    ] {
        primitive.state.lock().unwrap().second_screen_refusal = Some(token);
        let refused = submit(&available, id, second_screen_observe(), NOW_MS + id).await;
        assert_eq!(refused["error"]["code"], code, "{refused}");
    }
    assert!(primitive.interactions().is_empty());

    let (missing, primitive) = core(CapabilityState::Unavailable, CapabilityState::Available);
    let refused = submit(&missing, 326, second_screen_observe(), NOW_MS).await;
    assert_eq!(
        refused["error"]["code"], "CAPABILITY_UNAVAILABLE",
        "{refused}"
    );
    assert!(primitive.providers().is_empty());
}

#[tokio::test]
async fn i8_vis_the_users_stop_ends_the_agents_turn_and_nothing_else() {
    const STOPPED: &str = "stopped by the user on the phone";
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let open = || {
        serde_json::json!({"tool":"visual","action":"second_screen",
            "input":{"operation":"open","package_name":"com.example.food"}})
    };
    let tasks = || serde_json::json!({"tool":"task_control","action":"list","input":{}});
    let reason = |answer: &serde_json::Value| answer["error"]["details"]["reason"].clone();
    let stop = || primitive.state.lock().unwrap().second_screen_stopped = true;

    let opened = submit_as(&core, Some("a"), 500, open(), NOW_MS).await;
    assert_eq!(opened["outcome"], "success", "{opened}");
    let listed = submit_as(&core, Some("a"), 501, tasks(), NOW_MS + 1).await;
    assert_eq!(listed["outcome"], "success", "{listed}");

    // Every tool is refused, not only the ones for the second screen.
    stop();
    for (id, call) in [
        (502, tasks()),
        (503, second_screen_observe()),
        (504, observe_payload()),
        (505, open()),
    ] {
        let refused = submit_as(&core, Some("a"), id, call, NOW_MS + id).await;
        assert_eq!(reason(&refused), STOPPED, "{refused}");
        assert_eq!(refused["error"]["code"], "PERMISSION_DENIED", "{refused}");
    }
    // Another agent and the App itself go on.
    let other = submit_as(&core, Some("b"), 506, tasks(), NOW_MS + 506).await;
    assert_eq!(other["outcome"], "success", "{other}");
    let app = submit(&core, 507, tasks(), NOW_MS + 507).await;
    assert_eq!(app["outcome"], "success", "{app}");
    // It has been told: the same agent works again without anything done on the phone.
    let later = NOW_MS + 4_000;
    let again = submit_as(&core, Some("a"), 508, open(), later).await;
    assert_eq!(again["outcome"], "success", "{again}");

    // The second screen may tell it first; that is the same stop.
    stop();
    let seen = submit_as(&core, Some("a"), 509, second_screen_observe(), later + 1).await;
    assert_eq!(reason(&seen), STOPPED, "{seen}");
    let next = submit_as(&core, Some("a"), 510, tasks(), later + 2).await;
    assert_eq!(reason(&next), STOPPED, "{next}");

    // So is one that comes while the screen is read after a step that was done.
    let later = later + 4_000;
    primitive
        .state
        .lock()
        .unwrap()
        .second_screen_stopped_reading = true;
    let opened = submit_as(&core, Some("a"), 511, open(), later).await;
    assert_eq!(reason(&opened), STOPPED, "{opened}");
    let next = submit_as(&core, Some("a"), 512, tasks(), later + 1).await;
    assert_eq!(reason(&next), STOPPED, "{next}");
}

#[tokio::test]
async fn i8_vis_an_agent_on_the_main_screen_can_be_stopped_there() {
    let capabilities = FakeCapabilities::new(capability(
        CapabilityState::Unavailable,
        CapabilityState::Available,
    ));
    let artifacts = FakeArtifacts::default();
    let primitives = FixtureVisualPort::default();
    let visual = NativeVisualExecutionSurface::new(artifacts.clone(), capabilities.clone())
        .with_primitives(primitives.clone());
    let host = FakeHostControl::new(RecoveryProof::Clean);
    let core = RuntimeCore::new(
        FakePersistence::default(),
        artifacts,
        CompositeExecutionSurface::new(NoFilesystem).with_visual(visual),
        capabilities,
        host.clone(),
    );
    let tasks = || serde_json::json!({"tool":"task_control","action":"list","input":{}});
    let reason = |answer: &serde_json::Value| answer["error"]["details"]["reason"].clone();

    // The App's own requests, work elsewhere and a mere look put up nothing.
    submit(&core, 520, observe_payload(), NOW_MS).await;
    submit_as(&core, Some("a"), 521, tasks(), NOW_MS).await;
    let observed = submit_as(&core, Some("a"), 522, observe_payload(), NOW_MS + 1).await;
    assert_eq!(observed["outcome"], "success", "{observed}");
    assert!(!primitives.state.lock().unwrap().window_aside);
    assert!(host.main_screen_notices().is_empty());

    // It reaches a sequence under way, and every tool after that.
    let tap = serde_json::json!({
        "operation": "tap", "target": "node",
        "node_ref": observed["result"]["nodes"][0]["node_ref"],
    });
    let steps = sequence(serde_json::json!([tap, tap, tap]));
    // The notice names one agent, so the other one's work goes on.
    let (stopped, spared, ()) = tokio::join!(
        submit_as(&core, Some("a"), 523, steps.clone(), NOW_MS + 2),
        submit(&core, 527, steps, NOW_MS + 2),
        async {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            // It is there while the first step is still under way.
            let notices = host.main_screen_notices();
            assert_eq!(notices.len(), 1);
            let notice = notices[0].as_ref().expect("a way to stop it");
            assert_eq!(notice.agent.as_deref(), Some("Gemini"));
            assert!(!notice.renewal);
            runtime::stop_main_screen_agent(&core, NOW_MS + 2).unwrap();
        }
    );
    assert_eq!(spared["result"]["delivered"], 3, "{spared}");
    assert_eq!(
        reason(&stopped),
        "stopped by the user on the phone",
        "{stopped}"
    );
    let next = submit_as(&core, Some("a"), 524, tasks(), NOW_MS + 3).await;
    assert_eq!(reason(&next), "stopped by the user on the phone", "{next}");
    let other = submit_as(&core, Some("b"), 525, tasks(), NOW_MS + 4).await;
    assert_eq!(other["outcome"], "success", "{other}");
    let later = submit_as(&core, Some("a"), 526, observe_payload(), NOW_MS + 60_000).await;
    assert_eq!(later["outcome"], "success", "{later}");
    assert_eq!(host.main_screen_notices().len(), 1);
}

#[test]
fn i8_vis_stop_ends_a_gesture_that_is_under_way() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let swipe = runtime.block_on(async {
        let observed = submit_as(&core, Some("a"), 527, observe_payload(), NOW_MS).await;
        interact(serde_json::json!({
            "operation": "swipe", "observation_id": observed["result"]["observation_id"],
            "from_x": 10, "from_y": 20, "to_x": 10, "to_y": 40, "duration_ms": 9000,
        }))
    });
    primitive.state.lock().unwrap().endless_interaction = true;
    let stopped = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(200));
            runtime::stop_main_screen_agent(&core, NOW_MS + 2).unwrap();
        });
        runtime.block_on(submit_as(&core, Some("a"), 528, swipe, NOW_MS + 1))
    });
    assert_eq!(stopped["error"]["code"], "PERMISSION_DENIED", "{stopped}");
    assert_eq!(
        stopped["error"]["details"]["reason"],
        "stopped by the user on the phone"
    );
    assert!(primitive.interactions().is_empty());
}

#[tokio::test]
async fn i8_vis_an_agent_nobody_can_watch_is_told_once_how_the_user_stops_it() {
    for (notice_shown, expected) in [(true, "终止对话"), (false, "notifications are off")] {
        let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
        let show = |sight| primitive.state.lock().unwrap().second_screen_sight = Some(sight);
        let notice = |answer: &serde_json::Value| answer["result"]["notice"].clone();

        show((true, notice_shown));
        let watched = submit(&core, 350, second_screen_observe(), NOW_MS).await;
        assert_eq!(watched["outcome"], "success", "{watched}");
        assert!(notice(&watched).is_null(), "{watched}");

        show((false, notice_shown));
        let told = submit(&core, 351, second_screen_observe(), NOW_MS + 1).await;
        assert!(notice(&told).as_str().unwrap().contains(expected), "{told}");
        let again = submit(&core, 352, second_screen_observe(), NOW_MS + 2).await;
        assert!(notice(&again).is_null(), "{again}");
    }
}

#[tokio::test]
async fn i8_vis_the_root_edition_works_on_its_own_second_screen() {
    let mut root = capability(CapabilityState::Unavailable, CapabilityState::Unavailable);
    root.context.host = RuntimeHost::MagiskBackend;
    root.resolver_facts.magisk_native = CapabilityState::Available;
    let (core, primitive) = core_with(root);
    let observe =
        serde_json::json!({"tool":"visual","action":"observe","input":{"include_image":false}});
    let observed = submit(&core, 340, observe, NOW_MS).await;
    assert_eq!(observed["result"]["screen"], "second", "{observed}");
    assert_eq!(primitive.state.lock().unwrap().second_screen.len(), 1);
}

#[tokio::test]
async fn i8_vis_a_call_that_names_no_screen_works_on_the_second_one_where_there_is_one() {
    let observe =
        serde_json::json!({"tool":"visual","action":"observe","input":{"include_image":false}});
    let launch = serde_json::json!({
        "tool":"android","action":"launch",
        "input":{"operation":"package","package_name":"com.example.food"}
    });
    let (offered, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let opened = submit(&offered, 330, launch, NOW_MS).await;
    assert_eq!(opened["result"]["app"], "com.example.opened", "{opened}");
    let first = &opened["result"]["observation"];
    assert_eq!(first["screen"], "second", "{opened}");
    assert!(first.get("image_ref").is_none());
    let tap = serde_json::json!({
        "tool":"visual","action":"interact",
        "input":{"operation":"tap","target":"node","node_ref":first["nodes"][0]["node_ref"]}
    });
    let tapped = submit(&offered, 329, tap, NOW_MS + 1).await;
    assert_eq!(tapped["result"]["delivered"], true, "{tapped}");
    primitive.state.lock().unwrap().second_screen.truncate(2);
    let observed = submit(&offered, 331, observe.clone(), NOW_MS + 1).await;
    assert_eq!(observed["result"]["screen"], "second", "{observed}");
    assert!(observed["result"].get("notice").is_none());
    assert!(matches!(
        primitive.state.lock().unwrap().second_screen.as_slice(),
        [
            runtime::SecondScreenRequest::Open { borrow: false, .. },
            runtime::SecondScreenRequest::Observe { .. },
            runtime::SecondScreenRequest::Observe { .. }
        ]
    ));
    let main = submit(&offered, 332, observe_payload(), NOW_MS + 2).await;
    assert_eq!(main["result"]["screen"], "main", "{main}");
    assert!(main["result"].get("notice").is_none());

    // A failure there is reported, and only a phone that cannot have one goes on without it.
    primitive.state.lock().unwrap().second_screen_refusal = Some("NOT_OPEN");
    let closed = submit(&offered, 333, observe.clone(), NOW_MS + 3).await;
    assert_eq!(closed["error"]["code"], "NOT_FOUND", "{closed}");
    primitive.state.lock().unwrap().second_screen_refusal = Some("NOT_SUPPORTED");
    let refused = submit(&offered, 334, observe.clone(), NOW_MS + 4).await;
    assert_eq!(refused["error"]["code"], "UNSUPPORTED", "{refused}");
    let instead = submit(&offered, 335, observe.clone(), NOW_MS + 5).await;
    assert_eq!(instead["result"]["screen"], "main", "{instead}");
    assert!(instead["result"].get("notice").is_none());

    let (missing, _) = core(CapabilityState::Unavailable, CapabilityState::Available);
    let observed = submit(&missing, 336, observe.clone(), NOW_MS).await;
    assert_eq!(observed["result"]["screen"], "main", "{observed}");
    let notice = observed["result"]["notice"].as_str().unwrap();
    assert!(notice.contains("Shizuku"), "{notice}");

    let (connecting, _) = core(CapabilityState::Unknown, CapabilityState::Available);
    let observed = submit(&connecting, 337, observe, NOW_MS).await;
    assert_eq!(observed["outcome"], "error", "{observed}");
}

#[tokio::test]
async fn i8_vis_observe_lists_what_can_be_read_or_used_and_everything_on_request() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let mut container = placed("", 0, 0, 1080, 2400);
    container.text = None;
    container.clickable = Some(false);
    container.resource_id = Some("com.example:id/root".to_owned());
    let label = VisualNode {
        clickable: Some(false),
        ..placed("Total", 0, 300, 200, 340)
    };
    let off_screen = placed("Below", 0, 2400, 200, 2500);
    primitive.state.lock().unwrap().second_screen_nodes = Some(vec![
        container,
        placed("Pay", 100, 200, 300, 260),
        label,
        off_screen,
    ]);
    let observe = |extra: serde_json::Value| {
        let mut input = serde_json::json!({"include_image": false});
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::json!({"tool":"visual","action":"observe","input":input})
    };
    let texts = |observed: &serde_json::Value| -> Vec<String> {
        observed["result"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|node| node["text"].as_str().unwrap_or("-").to_owned())
            .collect()
    };
    let listed = submit(&core, 340, observe(serde_json::json!({})), NOW_MS).await;
    assert_eq!(texts(&listed), ["Pay", "Total"]);
    assert_eq!(listed["result"]["nodes_truncated"], false);
    let first = submit(
        &core,
        341,
        observe(serde_json::json!({"max_nodes": 1})),
        NOW_MS,
    )
    .await;
    assert_eq!(texts(&first), ["Pay"]);
    assert_eq!(first["result"]["nodes_truncated"], true);
    let all = submit(
        &core,
        342,
        observe(serde_json::json!({"include_layout": true})),
        NOW_MS,
    )
    .await;
    assert_eq!(texts(&all), ["-", "Pay", "Total", "Below"]);
}

#[tokio::test]
async fn i8_vis_second_screen_follows_a_node_that_moved_but_not_one_that_became_ambiguous() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let show = |nodes: Vec<VisualNode>| {
        primitive.state.lock().unwrap().second_screen_nodes = Some(nodes);
    };
    show(vec![placed("Share", 100, 200, 300, 260)]);
    let observed = submit(&core, 350, second_screen_observe(), NOW_MS).await;
    let node_ref = observed["result"]["nodes"][0]["node_ref"].as_str().unwrap();
    let tap = interact(serde_json::json!({"operation":"tap","target":"node","node_ref":node_ref}));

    show(vec![
        placed("Share", 100, 800, 300, 860),
        placed("Share", 100, 900, 300, 960),
    ]);
    let ambiguous = submit(&core, 351, tap.clone(), NOW_MS + 1).await;
    assert_eq!(ambiguous["error"]["code"], "STALE_REFERENCE", "{ambiguous}");
    show(vec![
        placed("00:59", 0, 0, 80, 40),
        placed("Share", 100, 800, 300, 860),
    ]);
    let moved = submit(&core, 352, tap, NOW_MS + 2).await;
    assert_eq!(moved["outcome"], "success", "{moved}");
    assert!(matches!(
        primitive.state.lock().unwrap().second_screen.last(),
        Some(runtime::SecondScreenRequest::Input {
            input: runtime::ScreenInput::Tap { x: 200, y: 830 },
            ..
        })
    ));
}

fn sequence(steps: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"tool": "visual", "action": "sequence", "input": {"steps": steps}})
}

fn second_screen_inputs(primitive: &FixtureVisualPort) -> usize {
    primitive
        .state
        .lock()
        .unwrap()
        .second_screen
        .iter()
        .filter(|request| {
            !matches!(
                request,
                runtime::SecondScreenRequest::Observe { .. } | runtime::SecondScreenRequest::Status
            )
        })
        .count()
}

#[tokio::test]
async fn i8_vis_a_sequence_stops_at_the_first_step_whose_target_is_gone() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let keys = || {
        vec![
            placed("1", 0, 0, 100, 100),
            placed("2", 100, 0, 200, 100),
            placed("3", 200, 0, 300, 100),
        ]
    };
    primitive.state.lock().unwrap().second_screen_nodes = Some(keys());
    let observed = submit(&core, 700, second_screen_observe(), NOW_MS).await;
    let tap = |index: usize| {
        serde_json::json!({
            "operation": "tap", "node_ref": observed["result"]["nodes"][index]["node_ref"]
        })
    };

    let all = submit(
        &core,
        701,
        sequence(serde_json::json!([tap(0), tap(1), tap(2)])),
        NOW_MS + 1,
    )
    .await;
    assert_eq!(all["outcome"], "success", "{all}");
    assert_eq!(all["result"]["delivered"], 3);
    assert!(all["result"].get("stopped").is_none(), "{all}");
    assert_eq!(all["result"]["observation"]["screen"], "second", "{all}");
    assert_eq!(second_screen_inputs(&primitive), 3);

    // The second tap leads to a page without the third key.
    primitive.state.lock().unwrap().second_screen_pages =
        [keys(), vec![placed("Done", 0, 0, 300, 100)]].into();
    let stopped = submit(
        &core,
        702,
        sequence(serde_json::json!([tap(0), tap(1), tap(2), tap(0)])),
        NOW_MS + 2,
    )
    .await;
    assert_eq!(stopped["outcome"], "success", "{stopped}");
    assert_eq!(stopped["result"]["delivered"], 2);
    assert_eq!(stopped["result"]["stopped"]["step"], 3);
    assert_eq!(stopped["result"]["stopped"]["code"], "STALE_REFERENCE");
    assert_eq!(stopped["result"]["observation"]["nodes"][0]["text"], "Done");
    assert_eq!(second_screen_inputs(&primitive), 5);

    // Nothing was delivered, so the call itself fails as a single interaction would.
    let refused = submit(
        &core,
        703,
        sequence(serde_json::json!([tap(0), tap(1)])),
        NOW_MS + 3,
    )
    .await;
    assert_eq!(refused["error"]["code"], "STALE_REFERENCE", "{refused}");
    assert_eq!(second_screen_inputs(&primitive), 5);
}

#[tokio::test]
async fn i8_vis_a_list_is_read_to_its_end_in_one_call() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    // Rows of 200 px in a list of 1000 px, scrolled by `first` rows.
    let page = |first: i32| {
        let mut nodes = vec![
            placed("Title", 0, 0, 300, 100),
            VisualNode {
                scrollable: Some(true),
                ..placed("", 0, 100, 1080, 1100)
            },
        ];
        nodes.extend((0..5).map(|row| {
            let top = 100 + row * 200;
            placed(&format!("Row {}", first + row), 0, top, 1080, top + 150)
        }));
        nodes
    };
    primitive.state.lock().unwrap().second_screen_nodes = Some(page(0));
    let observed = submit(&core, 760, second_screen_observe(), NOW_MS).await;
    let read = |pages: u32| {
        serde_json::json!({"tool": "visual", "action": "read_list", "input": {
            "observation_id": observed["result"]["observation_id"], "max_pages": pages
        }})
    };
    let rows = |rows: std::ops::Range<u32>| -> Vec<String> {
        rows.map(|row| format!("Row {row}")).collect()
    };

    primitive.state.lock().unwrap().second_screen_pages = [page(2)].into();
    let limited = submit(&core, 761, read(2), NOW_MS + 1).await;
    assert_eq!(limited["result"]["ended"], "page_limit", "{limited}");
    assert_eq!(limited["result"]["lines"], serde_json::json!(rows(0..7)));
    assert!(matches!(
        primitive
            .state
            .lock()
            .unwrap()
            .second_screen
            .iter()
            .rev()
            .find(|request| {
                matches!(
                    request,
                    runtime::SecondScreenRequest::Input {
                        input: runtime::ScreenInput::Swipe { .. },
                        ..
                    }
                )
            }),
        Some(runtime::SecondScreenRequest::Input {
            input: runtime::ScreenInput::Swipe {
                from_x: 540,
                from_y: 850,
                to_y: 350,
                ..
            },
            ..
        })
    ));

    primitive.state.lock().unwrap().second_screen_pages = [page(5), page(6)].into();
    let whole = submit(&core, 762, read(10), NOW_MS + 2).await;
    assert_eq!(whole["result"]["ended"], "end", "{whole}");
    assert_eq!(whole["result"]["lines"], serde_json::json!(rows(2..11)));
    assert_eq!(whole["result"]["pages"], 3);

    // A page that scrolls nowhere is answered with what to do instead.
    primitive.state.lock().unwrap().second_screen_nodes = Some(vec![placed("A", 0, 0, 9, 9)]);
    let before = second_screen_inputs(&primitive);
    let refused = submit(&core, 763, read(10), NOW_MS + 3).await;
    assert_eq!(refused["error"]["code"], "NOT_FOUND", "{refused}");
    assert_eq!(second_screen_inputs(&primitive), before);
}

#[tokio::test]
async fn i8_vis_a_sequence_waits_for_a_control_that_is_about_to_appear() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let shown = vec![placed("Full screen", 0, 0, 100, 100)];
    let video = || vec![placed("Video", 0, 0, 900, 900)];
    primitive.state.lock().unwrap().second_screen_nodes = Some(shown.clone());
    let controls = submit(&core, 710, second_screen_observe(), NOW_MS).await;
    primitive.state.lock().unwrap().second_screen_nodes = Some(video());
    let hidden = submit(&core, 711, second_screen_observe(), NOW_MS + 1).await;
    let steps = serde_json::json!([
        {"operation": "tap", "observation_id": hidden["result"]["observation_id"], "x": 400, "y": 400},
        {"operation": "tap", "node_ref": controls["result"]["nodes"][0]["node_ref"]},
    ]);
    let (response, ()) = tokio::join!(submit(&core, 712, sequence(steps), NOW_MS + 2), async {
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        primitive.state.lock().unwrap().second_screen_nodes = Some(shown);
    });
    assert_eq!(response["result"]["delivered"], 2, "{response}");
}

#[tokio::test]
async fn i8_vis_a_sequence_gives_way_to_a_user_who_takes_over() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let observed = submit(&core, 720, second_screen_observe(), NOW_MS).await;
    let tap = serde_json::json!({
        "operation": "tap", "node_ref": observed["result"]["nodes"][0]["node_ref"]
    });
    let (response, ()) = tokio::join!(
        submit(
            &core,
            721,
            sequence(serde_json::json!([tap, tap])),
            NOW_MS + 1
        ),
        async {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            primitive.state.lock().unwrap().second_screen_refusal = Some("WITH_USER");
        }
    );
    assert_eq!(response["result"]["delivered"], 1, "{response}");
    assert_eq!(response["result"]["stopped"]["step"], 2);
    assert!(
        response["result"]["stopped"]["reason"]
            .as_str()
            .unwrap()
            .starts_with("The user has the app"),
        "{response}"
    );
    assert!(response["result"]["observation_unavailable_reason"].is_string());
    assert_eq!(second_screen_inputs(&primitive), 1);
}

#[tokio::test]
async fn i8_vis_a_sequence_on_the_main_screen_uses_the_executor_of_each_step() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let observed = submit(&core, 730, observe_payload(), NOW_MS).await;
    let observation_id = &observed["result"]["observation_id"];
    let response = submit(
        &core,
        731,
        sequence(serde_json::json!([
            {"operation": "tap", "node_ref": observed["result"]["nodes"][0]["node_ref"]},
            {"operation": "key", "key_code": 4, "observation_id": observation_id},
        ])),
        NOW_MS + 1,
    )
    .await;
    assert_eq!(response["result"]["delivered"], 2, "{response}");
    assert!(matches!(
        primitive.interactions().as_slice(),
        [
            VisualInteractionRequest::Node { .. },
            VisualInteractionRequest::Key { .. }
        ]
    ));
}

#[tokio::test]
async fn i8_vis_a_step_names_a_control_by_its_label_even_one_that_appears_later() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let observed = submit(&core, 739, second_screen_observe(), NOW_MS).await;
    let observation_id = &observed["result"]["observation_id"];
    let menu = || vec![placed("More", 0, 0, 100, 100)];
    let opened = || {
        let mut row = placed("", 0, 200, 900, 300);
        row.content_description = Some("History\nTab 1 of 2".to_owned());
        let mut note = placed("History", 0, 800, 900, 900);
        note.clickable = Some(false);
        vec![row, placed("Licences", 0, 400, 900, 500), note]
    };
    {
        let mut state = primitive.state.lock().unwrap();
        state.second_screen_nodes = Some(menu());
        state.second_screen_pages = [opened()].into();
    }
    let chosen = submit(
        &core,
        740,
        sequence(serde_json::json!([
            {"operation": "tap", "label": "More", "observation_id": observation_id},
            {"operation": "long_press", "label": " History "},
        ])),
        NOW_MS,
    )
    .await;
    assert_eq!(chosen["result"]["delivered"], 2, "{chosen}");
    assert!(
        primitive
            .state
            .lock()
            .unwrap()
            .second_screen
            .iter()
            .any(|request| matches!(
                request,
                runtime::SecondScreenRequest::Input {
                    input: runtime::ScreenInput::LongPress { x: 450, y: 250 },
                    ..
                }
            ))
    );

    // Two controls that read the same are not guessed between.
    primitive.state.lock().unwrap().second_screen_nodes = Some(vec![
        placed("Delete", 0, 0, 100, 100),
        placed("Delete", 0, 200, 100, 300),
    ]);
    let before = second_screen_inputs(&primitive);
    let unclear = submit(
        &core,
        741,
        sequence(serde_json::json!([
            {"operation": "tap", "label": "Delete", "observation_id": observation_id}
        ])),
        NOW_MS + 1,
    )
    .await;
    assert_eq!(unclear["error"]["code"], "INVALID_ARGUMENT", "{unclear}");
    assert_eq!(second_screen_inputs(&primitive), before);

    // Nor is one taken for the only one on a page that was read in part.
    primitive.state.lock().unwrap().second_screen_nodes =
        Some(vec![placed("Delete", 0, 0, 100, 100)]);
    primitive.state.lock().unwrap().second_screen_truncated = true;
    let partial = submit(
        &core,
        742,
        sequence(serde_json::json!([
            {"operation": "tap", "label": "Delete", "observation_id": observation_id}
        ])),
        NOW_MS + 2,
    )
    .await;
    assert_eq!(partial["error"]["code"], "INVALID_ARGUMENT", "{partial}");
    assert_eq!(second_screen_inputs(&primitive), before);
}

#[tokio::test]
async fn i8_vis_a_label_on_the_main_screen_is_held_to_the_observed_app() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let observed = submit(&core, 750, observe_payload(), NOW_MS).await;
    let step = serde_json::json!({
        "operation": "tap", "label": "Settings",
        "observation_id": observed["result"]["observation_id"],
    });
    let response = submit(&core, 751, sequence(serde_json::json!([&step])), NOW_MS + 1).await;
    assert_eq!(response["result"]["delivered"], 1, "{response}");
    assert!(matches!(
        primitive.interactions().as_slice(),
        [VisualInteractionRequest::Coordinate {
            target: Some(_),
            ..
        }]
    ));

    let back = serde_json::json!({
        "operation": "key", "key_code": 4,
        "observation_id": observed["result"]["observation_id"],
    });
    // One call works on one screen: a label observed here is not looked for on the second one.
    let second = submit(&core, 753, second_screen_observe(), NOW_MS + 1).await;
    let there = serde_json::json!({
        "operation": "tap", "label": "Order",
        "observation_id": second["result"]["observation_id"],
    });
    let mixed = submit(
        &core,
        754,
        sequence(serde_json::json!([there, step])),
        NOW_MS + 2,
    )
    .await;
    assert_eq!(mixed["error"]["code"], "INVALID_ARGUMENT", "{mixed}");
    assert_eq!(second_screen_inputs(&primitive), 0);

    let unheld = serde_json::json!({"operation": "tap", "label": "Settings"});
    let refused = submit(
        &core,
        752,
        sequence(serde_json::json!([back, unheld])),
        NOW_MS + 2,
    )
    .await;
    assert_eq!(refused["error"]["code"], "INVALID_ARGUMENT", "{refused}");
    assert_eq!(primitive.interactions().len(), 1);
}

#[tokio::test]
async fn i8_vis_a_label_is_not_pressed_in_an_app_another_agent_opened() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    primitive.state.lock().unwrap().second_screen_nodes = Some(vec![placed("OK", 0, 0, 100, 100)]);
    let observed = submit(&core, 770, second_screen_observe(), NOW_MS).await;
    let press = sequence(serde_json::json!([
        {"operation": "tap", "label": "OK", "observation_id": observed["result"]["observation_id"]}
    ]));
    // A page of another app that the agent's own steps led to is still its work.
    primitive.state.lock().unwrap().second_screen_app = "com.example.share";
    let own = submit(&core, 771, press.clone(), NOW_MS + 1).await;
    assert_eq!(own["result"]["delivered"], 1, "{own}");

    let before = second_screen_inputs(&primitive);
    let expired = submit(&core, 774, press.clone(), NOW_MS + 300_000).await;
    assert_eq!(expired["error"]["code"], "STALE_REFERENCE", "{expired}");
    primitive.state.lock().unwrap().second_screen_openings += 1;
    let taken = submit(&core, 772, press, NOW_MS + 2).await;
    assert_eq!(taken["error"]["code"], "STALE_REFERENCE", "{taken}");
    let read = serde_json::json!({"tool": "visual", "action": "read_list", "input": {
        "observation_id": observed["result"]["observation_id"]}});
    let read = submit(&core, 775, read, NOW_MS + 3).await;
    assert_eq!(read["error"]["code"], "STALE_REFERENCE", "{read}");

    let unheld = sequence(serde_json::json!([{"operation": "tap", "label": "OK"}]));
    let refused = submit(&core, 773, unheld, NOW_MS + 3).await;
    assert_eq!(refused["error"]["code"], "INVALID_ARGUMENT", "{refused}");
    assert_eq!(second_screen_inputs(&primitive), before);
}

#[tokio::test]
async fn i8_vis_an_unknown_reference_is_named_as_such_whatever_can_be_used() {
    let (core, _) = core(CapabilityState::Unavailable, CapabilityState::Unavailable);
    let tap = |node_ref: &str| {
        interact(serde_json::json!({"operation": "tap", "target": "node", "node_ref": node_ref}))
    };
    for (id, node_ref) in [(780, ""), (781, "12"), (782, "Settings")] {
        let refused = submit(&core, id, tap(node_ref), NOW_MS).await;
        assert_eq!(refused["error"]["code"], "INVALID_ARGUMENT", "{refused}");
    }
    let gone = format!("{}:3", &uuid(98).as_str()[..8]);
    let expired = submit(&core, 783, tap(&gone), NOW_MS).await;
    assert_eq!(expired["error"]["code"], "STALE_REFERENCE", "{expired}");
}

#[tokio::test]
async fn i8_vis_an_observation_id_filled_up_from_a_node_ref_is_not_called_expired() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let observed = submit(&core, 785, second_screen_observe(), NOW_MS).await;
    let id = observed["result"]["observation_id"].as_str().unwrap();
    let back = interact(serde_json::json!({"operation": "key", "key": "back",
        "observation_id": format!("{}-0000-4000-8000-000000000000", &id[..8])}));
    let refused = submit(&core, 786, back, NOW_MS + 1).await;
    assert_eq!(refused["error"]["code"], "INVALID_ARGUMENT", "{refused}");
    assert!(refused.to_string().contains("copy it whole"), "{refused}");
    assert_eq!(second_screen_inputs(&primitive), 0);
}

#[tokio::test]
async fn i8_vis_a_web_page_that_lists_nothing_yet_is_asked_again() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let page = VisualNode {
        class_name: Some("android.webkit.WebView".to_owned()),
        ..placed("", 0, 200, 1080, 2300)
    };
    let bar = placed("example.com", 0, 0, 1080, 200);
    // Browsers lay an empty container over the page.
    let mut over = page.clone();
    over.class_name = Some("android.widget.FrameLayout".to_owned());
    over.clickable = Some(false);
    let empty = vec![bar.clone(), page.clone(), over];
    let read = vec![bar, page, placed("Story", 0, 400, 1080, 500)];
    primitive.state.lock().unwrap().second_screen_nodes = Some(empty);
    let shown = primitive.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        shown.state.lock().unwrap().second_screen_nodes = Some(read);
    });
    let observed = submit(&core, 790, second_screen_observe(), NOW_MS).await;
    assert!(observed.to_string().contains("Story"), "{observed}");
    assert!(observed["result"].get("notice").is_none(), "{observed}");

    let nodes = primitive.state.lock().unwrap().second_screen_nodes.clone();
    primitive.state.lock().unwrap().second_screen_nodes =
        nodes.map(|nodes| nodes.into_iter().take(2).collect());
    let unread = submit(&core, 791, second_screen_observe(), NOW_MS + 1).await;
    assert!(
        unread["result"]["notice"]
            .as_str()
            .unwrap()
            .contains("web page"),
        "{unread}"
    );
}

#[tokio::test]
async fn i8_vis_a_screen_nothing_can_read_says_what_the_user_has_to_enable() {
    let (core, _) = core(CapabilityState::Unavailable, CapabilityState::Unavailable);
    let observed = submit(&core, 795, observe_payload(), NOW_MS).await;
    let notice = observed["result"]["notice"].as_str().unwrap();
    assert!(notice.contains("accessibility service"), "{notice}");
    assert!(notice.contains("Shizuku"), "{notice}");
}

#[tokio::test]
async fn i8_vis_a_sequence_scrolls_until_a_control_is_on_the_screen() {
    let (core, primitive) = core(CapabilityState::Available, CapabilityState::Available);
    let page = |first: i32| {
        let mut nodes = vec![VisualNode {
            scrollable: Some(true),
            ..placed("", 0, 100, 1080, 1100)
        }];
        nodes.extend((0..5).map(|row| {
            let top = 100 + row * 200;
            placed(&format!("Row {}", first + row), 0, top, 1080, top + 150)
        }));
        nodes
    };
    primitive.state.lock().unwrap().second_screen_nodes = Some(page(0));
    let observed = submit(&core, 800, second_screen_observe(), NOW_MS).await;
    let press = |label: &str| {
        serde_json::json!({"tool": "visual", "action": "sequence", "input": {
            "observation_id": observed["result"]["observation_id"],
            "steps": [
                {"operation": "scroll_to", "label": label},
                {"operation": "tap", "label": label},
            ]
        }})
    };
    primitive.state.lock().unwrap().second_screen_pages = [page(2), page(4)].into();
    let pressed = submit(&core, 801, press("Row 8"), NOW_MS + 1).await;
    assert_eq!(pressed["result"]["delivered"], 2, "{pressed}");
    assert!(pressed["result"].get("stopped").is_none(), "{pressed}");
    // Two swipes and the tap.
    assert_eq!(second_screen_inputs(&primitive), 3);

    let absent = submit(&core, 802, press("Row 90"), NOW_MS + 2).await;
    assert_eq!(absent["error"]["code"], "NOT_FOUND", "{absent}");
    assert!(absent.to_string().contains("the page ends"), "{absent}");
}
