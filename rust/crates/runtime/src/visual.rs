//! Shared Visual semantics and observation/reference ownership (S-VIS-001..003).

use crate::{
    AdmittedExecution, ArtifactPort, CapabilityPort, CapabilitySnapshot, ExecutionCancelOutcome,
    ExecutionCompletion, ExecutionFailure, ExecutionOutcome, ExecutionPayload, ExecutionPort,
    ExecutorRecord, FilesystemPreflightPort, HostControlPort, LocalExecutionClaim,
    LocalExecutionClaims, PersistencePort, PortFuture, RuntimeCore, UI_ENVELOPE_LIMIT_BYTES,
    command::{execution_failure, execution_fence, new_uuid},
    core::CallClock,
    next_step::{AdvisedReason, advice},
    public_call::PublicCall,
    resolve_filesystem_executor,
};
use crate::{
    ScreenInput,
    visual_input::{TouchPlace, touch_place},
};
use contract::{
    CapabilityState, DisplayGeometry, ErrorCode, ErrorDetailValue, FileTarget, FileTargetType,
    FilesystemCall, FilesystemInspectInput, ForegroundFact, HandOverLease, HandOverState,
    ImageFormat, InteractionTarget, NodeBounds, PointTarget, PublicError, PublicPayload, Region,
    RuntimeHost, True, UuidV4, VisualCall, VisualInteractFact, VisualInteractInput,
    VisualInteractResult, VisualLabelOperation, VisualLabelStep, VisualLeaseInput,
    VisualLeaseResult, VisualNode, VisualObserveInput, VisualObserveResult, VisualScreen,
    VisualSequenceInput, VisualSequenceResult, VisualSequenceStep, VisualSequenceStop,
    VisualSource, VisualViewInput, VisualViewResult,
};
use domain::{DomainError, ExecutorRequest, VisualRoute};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

mod read_list;
mod second_screen;
pub(crate) use second_screen::refusal_guidance as second_screen_guidance;
pub use second_screen::{
    SecondScreenPlace, SecondScreenReply, SecondScreenRequest, SecondScreenStep,
};

pub const VISUAL_OBSERVATION_LIMIT: usize = 32;
const HAND_OVER_MESSAGE_CHARS: usize = 120;
const INTERACT_OBSERVE_NODES: u32 = 500;
/// How long after delivered input an observation waits before it starts. The screen answers a tap
/// or a key a few frames later (a keyboard begins to slide, a page begins to open), so an
/// observation taken at once would describe the screen before the change and be stale when used.
/// The device side then waits for the change it can see to settle.
const INPUT_SETTLE: Duration = Duration::from_millis(300);
/// How long a step of a sequence waits for what it was aimed at, longer when only its label is known
/// because its page may still have to load, and how long a sequence goes on starting steps: a client
/// gives up on a call that takes much longer.
const STEP_PATIENCE: Duration = Duration::from_secs(2);
const LABEL_PATIENCE: Duration = Duration::from_secs(5);
const STEP_RETRY: Duration = Duration::from_millis(200);
const SEQUENCE_BUDGET: Duration = Duration::from_secs(40);
/// A browser begins to list what a page holds only once something asks for it, so a first answer
/// can be the empty frame of a page that is on screen. From then on it is asked for this long.
const PAGE_PATIENCE: Duration = Duration::from_millis(1_500);
const PAGE_RETRY: Duration = Duration::from_millis(250);
const PAGE_UNREAD: &str = "The web page in front has not listed its text and controls, so `nodes` lacks them. If it is still loading, observe again shortly; if it stays so, use a screenshot.";
pub const VISUAL_OBSERVATION_TTL_MS: u64 = 300_000;
/// No node refs were wanted; no node refs exist although nodes were wanted.
const NODE_REFS_NOT_REQUESTED: &str = "NODES_NOT_REQUESTED";
const NODE_REFS_UNAVAILABLE: &str = "NODE_REFS_UNAVAILABLE";
pub const VISUAL_MAX_NODES: u32 = 5_000;
pub const VISUAL_MAX_IMAGE_BYTES: usize = 8 * 1_024 * 1_024;
pub const VISUAL_MAX_TEXT_BYTES: usize = 65_536;
pub const VISUAL_MAX_NODE_TEXT_BYTES: usize = 4_096;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualSourceAdmission {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executor: Option<ExecutorRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

impl VisualSourceAdmission {
    fn resolve(capability: &CapabilitySnapshot, route: VisualRoute) -> Self {
        match crate::resolve_execution(capability, ExecutorRequest::Visual(route)) {
            Ok(executor) => Self {
                executor: Some(ExecutorRecord::from(&executor)),
                unavailable_reason: None,
            },
            Err(error) => Self {
                executor: None,
                unavailable_reason: Some(if accessibility_suspended(capability) {
                    SCREEN_READER_BUSY_TOKEN.to_owned()
                } else {
                    error_code_token(error.code)
                }),
            },
        }
    }

    fn validate(&self) -> Result<(), DomainError> {
        if self.executor.is_some() == self.unavailable_reason.is_some() {
            return Err(DomainError::new(
                ErrorCode::IoError,
                "visual source admission is invalid",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualExecutionEnvelope {
    pub call: VisualCall,
    pub admitted_at: String,
    pub admitted_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_source: Option<VisualSourceAdmission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hierarchy_source: Option<VisualSourceAdmission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_source_executor: Option<ExecutorRecord>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub second_screen: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// Which agent asked, so that a stop meant for another one leaves this alone.
    #[serde(skip)]
    pub caller: Option<String>,
}

impl VisualExecutionEnvelope {
    fn route(&self) -> VisualRoute {
        visual_executor_request(&self.call, self.second_screen)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VisualDisplaySnapshot {
    pub display: DisplayGeometry,
    pub display_generation: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum VisualSceneProof {
    Privileged {
        hierarchy_sha256: String,
    },
    Accessibility {
        component_generation: u64,
        window_id: i32,
        scene_revision: u64,
        hierarchy_sha256: String,
    },
}

/// The identity of the node a coordinate input reaches: the last node, in the provider's own
/// reported order, whose bounds contain the point. Each provider reports in one fixed order, so
/// the observation and the check before input use the same rule.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VisualTargetIdentity {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package_name: Option<String>,
    pub bounds: NodeBounds,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clickable: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

impl VisualTargetIdentity {
    pub fn of(node: &VisualNode) -> Self {
        Self {
            text: node.text.clone(),
            content_description: node.content_description.clone(),
            resource_id: node.resource_id.clone(),
            class_name: node.class_name.clone(),
            package_name: node.package_name.clone(),
            bounds: node.bounds.clone(),
            clickable: node.clickable,
            enabled: node.enabled,
        }
    }
}

/// What a coordinate input was aimed at in the observation the caller used. `max_nodes` is how
/// many leading nodes that observation kept, so the check before input looks at the same ones.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VisualTarget {
    pub max_nodes: u32,
    pub package: Option<String>,
    /// The node under the point; absent for a swipe, which aims at no single node.
    pub node: Option<VisualTargetIdentity>,
}

pub const STALE_DISPLAY: &str = "visual display changed";
pub const STALE_WINDOW: &str = "visual window changed";
pub const STALE_TARGET: &str = "visual target changed";
pub const STALE_SCENE: &str = "visual scene changed";
pub const STALE_EXPIRED: &str = "visual reference expired";
pub const STALE_NO_WINDOW: &str = "visual observation has no foreground app";
const STALE_LEASE: AdvisedReason = AdvisedReason {
    reason: "visual lease ended or was not issued",
    guidance: concat!(
        "That lease has ended and no longer holds the screen. Send the same interaction again ",
        "without lease_id; the observation is still good. Take a new lease only if several ",
        "agents share this phone."
    ),
};
const LEASED: AdvisedReason = AdvisedReason {
    reason: "screen input is leased to another caller",
    guidance: concat!(
        "A lease holds screen input. If you took it, send its lease_id with every interaction, ",
        "or end it with visual lease, operation release. If another agent took it, wait: it ",
        "ends once that agent stops using it."
    ),
};
const SCREEN_READER_BUSY: AdvisedReason = AdvisedReason {
    reason: "another program uses Android's only screen reader",
    guidance: concat!(
        "Another program on the phone, such as a UI automation or remote control tool, is using ",
        "Android's only screen reader, so controls cannot be read and taps, swipes and other ",
        "gestures are refused. Ask the user to close that program, then observe again."
    ),
};
const CONTROLS_UNREAD: AdvisedReason = AdvisedReason {
    reason: "the controls of the screen could not be read",
    guidance: concat!(
        "The controls of this screen could not be read, so taps, swipes and other gestures on it ",
        "are refused; a screenshot still shows it. Observe again. If it stays so, tell the user."
    ),
};

/// Every reason of this module that comes with advice.
pub(crate) const ADVISED: &[AdvisedReason] = &[
    STALE_LEASE,
    LEASED,
    SCREEN_READER_BUSY,
    CONTROLS_UNREAD,
    LABEL_ABSENT,
    read_list::PAGE_ENDS,
    read_list::NOTHING_SCROLLS,
];

const SCREEN_READER_BUSY_TOKEN: &str = "SCREEN_READER_BUSY";
/// The App registers this reason for an accessibility service that Android keeps disconnected
/// while another program reads the screen.
const ACCESSIBILITY_SUSPENDED: &str = "SERVICE_SUSPENDED";
const READER_PATIENCE: Duration = Duration::from_secs(2);
const READER_RETRY: Duration = Duration::from_millis(200);

fn accessibility_suspended(capability: &CapabilitySnapshot) -> bool {
    capability.grants.visual_accessibility.reason.as_deref() == Some(ACCESSIBILITY_SUSPENDED)
}

/// Whether the call finds no backend only because the accessibility service is suspended.
fn waits_for_reader(capability: &CapabilitySnapshot, call: &VisualCall) -> bool {
    let route = match call {
        VisualCall::Observe(_) => VisualRoute::Hierarchy,
        _ => visual_executor_request(call, false),
    };
    accessibility_suspended(capability)
        && crate::resolve_execution(capability, ExecutorRequest::Visual(route)).is_err()
}

/// `DroidBridgeHierarchyChild` ends with it when another program kept the screen reader.
pub const SCREEN_READER_BUSY_EXIT: i32 = 3;

/// Android lets one program at a time read the screen this way, and another one kept it.
pub fn screen_reader_busy() -> DomainError {
    DomainError::new(ErrorCode::CapabilityUnavailable, SCREEN_READER_BUSY.reason)
}

/// Refuses input before any is sent, so its code is not one that leaves the outcome unknown.
fn controls_unread() -> ExecutionFailure {
    verified_failure(DomainError::new(
        ErrorCode::CapabilityUnavailable,
        CONTROLS_UNREAD.reason,
    ))
}

/// Only the App edition can lack every way to read the screen.
const NO_READER_GUIDANCE: &str = concat!(
    "DroidBridge has no permission to read this screen, so its controls are missing and taps, ",
    "swipes and other gestures are refused. Ask the user to turn on DroidBridge's accessibility ",
    "service in Android settings, or to start Shizuku and authorize DroidBridge in it. Then ",
    "observe again."
);

/// What to do where something begun was ended early by the second screen or by a lease.
fn interruption_advice(reason: &str) -> Option<&'static str> {
    second_screen_guidance(reason).or_else(|| advice(&[STALE_LEASE, LEASED], reason))
}

fn unread_advice(reason: &str) -> Option<&'static str> {
    advice(&[SCREEN_READER_BUSY, CONTROLS_UNREAD], reason)
}

fn unread_token(error: &DomainError) -> String {
    if error.reason == SCREEN_READER_BUSY.reason {
        SCREEN_READER_BUSY_TOKEN.to_owned()
    } else if error.reason == CONTROLS_UNREAD.reason {
        error_code_token(ErrorCode::IoError)
    } else {
        error_code_token(error.code)
    }
}

pub fn visual_stale(reason: &'static str) -> DomainError {
    DomainError::new(ErrorCode::StaleReference, reason)
}

/// Checks, immediately before focused text or a key is dispatched, that the app in front is still
/// the one the caller observed. Neither input names a node, so the app is all there is to hold.
pub fn verify_foreground_package(
    fresh: &VisualHierarchySnapshot,
    expected_package: &str,
) -> Result<(), DomainError> {
    let package = fresh
        .foreground
        .as_ref()
        .and_then(|foreground| foreground.package.as_deref());
    if package == Some(expected_package) {
        Ok(())
    } else {
        Err(visual_stale(STALE_WINDOW))
    }
}

pub fn target_at(nodes: &[VisualNode], x: u32, y: u32) -> Option<VisualTargetIdentity> {
    let (x, y) = (i64::from(x), i64::from(y));
    nodes
        .iter()
        .rev()
        .find(|node| {
            i64::from(node.bounds.left) <= x
                && x < i64::from(node.bounds.right)
                && i64::from(node.bounds.top) <= y
                && y < i64::from(node.bounds.bottom)
        })
        .map(VisualTargetIdentity::of)
}

/// Checks, immediately before input is dispatched, that the fresh scene still holds what the
/// caller aimed at. An observation with nodes holds the window's package and the node under the
/// point, so changes elsewhere on the screen leave it usable; one without nodes saw nothing
/// narrower than the whole scene, so the whole scene is held.
pub fn verify_coordinate_scene(
    fresh: &VisualHierarchySnapshot,
    observed: &VisualSceneProof,
    aim: Option<(u32, u32)>,
    target: Option<&VisualTarget>,
) -> Result<(), DomainError> {
    let Some(target) = target else {
        return if &fresh.proof == observed {
            Ok(())
        } else {
            Err(visual_stale(STALE_SCENE))
        };
    };
    let package = fresh
        .foreground
        .as_ref()
        .and_then(|foreground| foreground.package.clone());
    if package != target.package {
        return Err(visual_stale(STALE_WINDOW));
    }
    if aim.is_some_and(|(x, y)| target_at(&fresh.nodes, x, y) != target.node) {
        return Err(visual_stale(STALE_TARGET));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub struct VisualHierarchySnapshot {
    pub display: VisualDisplaySnapshot,
    pub foreground: Option<ForegroundFact>,
    pub nodes: Vec<VisualNode>,
    pub truncated: bool,
    pub proof: VisualSceneProof,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VisualEncodedImage {
    pub bytes: Vec<u8>,
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
    pub captured_display: Option<VisualDisplaySnapshot>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum VisualTransformSource {
    ImmutableArtifact(Vec<u8>),
    Path {
        path: String,
        executor: ExecutorRecord,
    },
    ContentUri(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum VisualInteractionRequest {
    Node {
        observation_id: UuidV4,
        node_ref: String,
        operation: String,
        text: Option<String>,
        display: VisualDisplaySnapshot,
        proof: VisualSceneProof,
    },
    /// A place on the scene and display the caller observed. Both identities are revalidated by
    /// the provider immediately before it dispatches input.
    Coordinate {
        observation_id: UuidV4,
        input: ScreenInput,
        display: VisualDisplaySnapshot,
        proof: VisualSceneProof,
        target: Option<VisualTarget>,
    },
    /// `expected_package` is the foreground app of the observation the caller used; the provider
    /// refuses the input when another app is in front. Absent when the caller used no observation.
    FocusedText {
        text: String,
        expected_package: Option<String>,
    },
    Key {
        key_code: i32,
        meta_state: i32,
        expected_package: Option<String>,
    },
}

pub trait VisualPrimitivePort: Send + Sync {
    fn display(
        &self,
        execution: &AdmittedExecution,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualDisplaySnapshot, ExecutionFailure>;

    fn capture_image(
        &self,
        execution: &AdmittedExecution,
        display: &VisualDisplaySnapshot,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualEncodedImage, ExecutionFailure>;

    fn observe_hierarchy(
        &self,
        execution: &AdmittedExecution,
        display: &VisualDisplaySnapshot,
        observation_id: &UuidV4,
        max_nodes: u32,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualHierarchySnapshot, ExecutionFailure>;

    fn transform(
        &self,
        execution: &AdmittedExecution,
        source: VisualTransformSource,
        region: Option<Region>,
        claim: &LocalExecutionClaim,
    ) -> Result<VisualEncodedImage, ExecutionFailure>;

    fn interact(
        &self,
        execution: &AdmittedExecution,
        request: VisualInteractionRequest,
        claim: &LocalExecutionClaim,
    ) -> Result<(), ExecutionFailure>;

    /// One step on the second screen. A host without one refuses.
    fn second_screen(
        &self,
        _execution: &AdmittedExecution,
        _step: &SecondScreenStep,
        _claim: &LocalExecutionClaim,
    ) -> Result<SecondScreenReply, ExecutionFailure> {
        Err(unavailable_visual())
    }

    /// Takes what this host shows on the main screen for the user out of the way, or lets it come
    /// back. It returns once that window is neither in a picture nor under a touch.
    fn step_aside(&self, _aside: bool) {}
}

/// The main screen without this host's own window, for as long as it is held.
struct ClearMainScreen<'a, P: VisualPrimitivePort> {
    primitives: &'a P,
    users: Arc<Mutex<usize>>,
}

impl<'a, P: VisualPrimitivePort> ClearMainScreen<'a, P> {
    fn new(
        primitives: &'a P,
        observations: &Arc<Mutex<VisualObservationCache>>,
    ) -> Result<Self, ExecutionFailure> {
        let users = observations
            .lock()
            .map(|cache| Arc::clone(&cache.clear_main_screen))
            .map_err(|_| internal_visual_lock())?;
        {
            let mut count = users.lock().map_err(|_| internal_visual_lock())?;
            if *count == 0 {
                primitives.step_aside(true);
            }
            *count += 1;
        }
        Ok(Self { primitives, users })
    }
}

impl<P: VisualPrimitivePort> Drop for ClearMainScreen<'_, P> {
    fn drop(&mut self) {
        let mut count = self.users.lock().unwrap_or_else(PoisonError::into_inner);
        *count -= 1;
        if *count == 0 {
            self.primitives.step_aside(false);
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct UnavailableVisualPrimitivePort;

impl VisualPrimitivePort for UnavailableVisualPrimitivePort {
    fn display(
        &self,
        _execution: &AdmittedExecution,
        _claim: &LocalExecutionClaim,
    ) -> Result<VisualDisplaySnapshot, ExecutionFailure> {
        Err(unavailable_visual())
    }

    fn capture_image(
        &self,
        _execution: &AdmittedExecution,
        _display: &VisualDisplaySnapshot,
        _claim: &LocalExecutionClaim,
    ) -> Result<VisualEncodedImage, ExecutionFailure> {
        Err(unavailable_visual())
    }

    fn observe_hierarchy(
        &self,
        _execution: &AdmittedExecution,
        _display: &VisualDisplaySnapshot,
        _observation_id: &UuidV4,
        _max_nodes: u32,
        _claim: &LocalExecutionClaim,
    ) -> Result<VisualHierarchySnapshot, ExecutionFailure> {
        Err(unavailable_visual())
    }

    fn transform(
        &self,
        _execution: &AdmittedExecution,
        _source: VisualTransformSource,
        _region: Option<Region>,
        _claim: &LocalExecutionClaim,
    ) -> Result<VisualEncodedImage, ExecutionFailure> {
        Err(unavailable_visual())
    }

    fn interact(
        &self,
        _execution: &AdmittedExecution,
        _request: VisualInteractionRequest,
        _claim: &LocalExecutionClaim,
    ) -> Result<(), ExecutionFailure> {
        Err(unavailable_visual())
    }
}

fn unavailable_visual() -> ExecutionFailure {
    execution_failure(
        ErrorCode::CapabilityUnavailable,
        "visual primitive adapter is unavailable",
        true,
    )
}

#[derive(Clone)]
pub struct NativeVisualExecutionSurface<A, C, P = UnavailableVisualPrimitivePort> {
    artifacts: A,
    capabilities: C,
    primitives: P,
    observations: Arc<Mutex<VisualObservationCache>>,
    claims: LocalExecutionClaims,
}

impl<A, C> NativeVisualExecutionSurface<A, C, UnavailableVisualPrimitivePort> {
    pub fn new(artifacts: A, capabilities: C) -> Self {
        Self {
            artifacts,
            capabilities,
            primitives: UnavailableVisualPrimitivePort,
            observations: Arc::new(Mutex::new(VisualObservationCache::default())),
            claims: LocalExecutionClaims::default(),
        }
    }
}

impl<A, C, P> NativeVisualExecutionSurface<A, C, P> {
    pub fn with_primitives<N>(self, primitives: N) -> NativeVisualExecutionSurface<A, C, N> {
        NativeVisualExecutionSurface {
            artifacts: self.artifacts,
            capabilities: self.capabilities,
            primitives,
            observations: self.observations,
            claims: self.claims,
        }
    }
}

impl<A, C, P> ExecutionPort for NativeVisualExecutionSurface<A, C, P>
where
    A: ArtifactPort + Clone + 'static,
    C: CapabilityPort + Clone + 'static,
    P: VisualPrimitivePort + Clone + 'static,
{
    fn claim_and_start<'a>(
        &'a self,
        execution: AdmittedExecution,
    ) -> PortFuture<'a, Result<ExecutionCompletion, ExecutionFailure>> {
        let artifacts = self.artifacts.clone();
        let capabilities = self.capabilities.clone();
        let primitives = self.primitives.clone();
        let observations = Arc::clone(&self.observations);
        self.claims.run(execution, |execution, claim| {
            let agent_on_main_screen = match &execution.payload {
                ExecutionPayload::VisualCall(envelope) if !envelope.second_screen => {
                    envelope.caller.clone()
                }
                _ => None,
            };
            let on_main_screen = agent_on_main_screen.is_some();
            if let Some(caller) = agent_on_main_screen
                && let Ok(mut cache) = observations.lock()
            {
                cache.on_main_screen.push((caller, claim.clone()));
            }
            async move {
                let result = execute_visual(
                    artifacts,
                    capabilities,
                    primitives,
                    Arc::clone(&observations),
                    &execution,
                    &claim,
                )
                .await;
                if on_main_screen && let Ok(mut cache) = observations.lock() {
                    cache
                        .on_main_screen
                        .retain(|(_, other)| other.execution_id() != claim.execution_id());
                }
                result
            }
        })
    }

    fn cancel<'a>(
        &'a self,
        execution_id: &'a UuidV4,
    ) -> PortFuture<'a, Result<ExecutionCancelOutcome, DomainError>> {
        Box::pin(self.claims.cancel(execution_id))
    }

    fn is_for_second_screen(&self, call: &VisualCall, offered: bool) -> Result<bool, DomainError> {
        let cache = self
            .observations
            .lock()
            .map_err(|_| internal_visual_lock().error)?;
        second_screen::addressed_by(call, offered, &cache)
    }

    fn stop_main_screen(&self, caller: &str) {
        if let Ok(cache) = self.observations.lock() {
            cache
                .on_main_screen
                .iter()
                .filter(|(worker, _)| worker == caller)
                .for_each(|(_, claim)| claim.stop_by_user());
        }
    }
}

#[derive(Clone, Debug)]
struct VisualObservationRecord {
    observation_id: UuidV4,
    created_at_ms: u64,
    display: Option<VisualDisplaySnapshot>,
    hierarchy_executor: Option<ExecutorRecord>,
    proof: Option<VisualSceneProof>,
    /// The nodes the caller was shown, kept so a coordinate input knows what it aims at.
    observed: Option<ObservedNodes>,
    /// The app in front when the hierarchy was read, kept even when no nodes were requested.
    foreground_package: Option<String>,
    node_refs: BTreeSet<String>,
    image_ref: Option<String>,
    pins: usize,
    /// Taken on the second screen, in this use of it.
    second_screen: Option<second_screen::SecondScreenOpening>,
}

#[derive(Clone, Debug)]
struct ObservedNodes {
    max_nodes: u32,
    package: Option<String>,
    nodes: Vec<VisualNode>,
}

impl VisualObservationRecord {
    fn expired(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.created_at_ms) >= VISUAL_OBSERVATION_TTL_MS
    }

    fn node(&self, node_ref: &str) -> Option<&VisualNode> {
        self.observed
            .as_ref()?
            .nodes
            .iter()
            .find(|node| node.node_ref.as_deref() == Some(node_ref))
    }
}

impl ObservedNodes {
    fn target(&self, node: Option<VisualTargetIdentity>) -> VisualTarget {
        VisualTarget {
            max_nodes: self.max_nodes,
            package: self.package.clone(),
            node,
        }
    }
}

/// Exclusive use of screen input, held by whoever presents `id`. It lives only in this cache, so a
/// restart of the Runtime that owns the surface ends it. Past its expiry anyone may take the
/// screen, and until somebody does its holder simply carries on.
struct VisualLease {
    id: UuidV4,
    ttl_ms: u64,
    expires_at_ms: u64,
}

#[derive(Default)]
struct VisualObservationCache {
    lease: Option<VisualLease>,
    /// The lease that was held when the user was given the second screen's app.
    paused_lease: Option<UuidV4>,
    /// How long calls have waited for the user since they were given the app.
    waited_for_user: Duration,
    records: BTreeMap<String, VisualObservationRecord>,
    node_owners: BTreeMap<String, String>,
    image_owners: BTreeMap<String, String>,
    last_input_at: Option<Instant>,
    /// This phone answered that it cannot have a second screen, so calls that name none use the
    /// main one.
    second_screen_unsupported: bool,
    /// The second screen, by generation, whose agent was told that the user cannot see the window.
    told_unwatched: Option<u64>,
    /// The calls that are at work on the main screen, which the user can stop.
    on_main_screen: Vec<(String, LocalExecutionClaim)>,
    /// How many steps need the main screen without this host's own window.
    clear_main_screen: Arc<Mutex<usize>>,
}

impl VisualObservationCache {
    fn leased_to_another(&self, presented: Option<&UuidV4>, now_ms: u64) -> bool {
        self.lease
            .as_ref()
            .is_some_and(|lease| lease.expires_at_ms > now_ms && Some(&lease.id) != presented)
    }

    /// Admits an interaction against the lease: while one is held only its holder may interact, and
    /// each admitted interaction renews it.
    fn admit_interaction(
        &mut self,
        presented: Option<&UuidV4>,
        now_ms: u64,
    ) -> Result<(), DomainError> {
        if self.leased_to_another(presented, now_ms) {
            return Err(DomainError::new(ErrorCode::PermissionDenied, LEASED.reason));
        }
        match (&mut self.lease, presented) {
            (Some(lease), Some(presented)) if lease.id == *presented => {
                lease.expires_at_ms = now_ms.saturating_add(lease.ttl_ms);
                Ok(())
            }
            (_, Some(_)) => Err(visual_stale(STALE_LEASE.reason)),
            (lease, None) => {
                *lease = None;
                Ok(())
            }
        }
    }

    fn acquire_lease(
        &mut self,
        ttl_ms: u64,
        now_ms: u64,
    ) -> Result<VisualLeaseResult, DomainError> {
        if self.leased_to_another(None, now_ms) {
            return Err(DomainError::new(
                ErrorCode::AlreadyExists,
                "screen input is already leased",
            ));
        }
        let id = new_uuid()?;
        self.lease = Some(VisualLease {
            id: id.clone(),
            ttl_ms,
            expires_at_ms: now_ms.saturating_add(ttl_ms),
        });
        Ok(VisualLeaseResult {
            lease_id: id,
            expires_in_ms: ttl_ms,
        })
    }

    fn release_lease(
        &mut self,
        presented: &UuidV4,
        now_ms: u64,
    ) -> Result<VisualLeaseResult, DomainError> {
        if self.leased_to_another(Some(presented), now_ms) {
            return Err(DomainError::new(ErrorCode::PermissionDenied, LEASED.reason));
        }
        self.lease
            .take_if(|lease| lease.id == *presented)
            .map(|lease| VisualLeaseResult {
                lease_id: lease.id,
                expires_in_ms: 0,
            })
            .ok_or_else(|| visual_stale(STALE_LEASE.reason))
    }

    /// A lease never holds back the user, so while they have the app it is only remembered, and its
    /// holder gets its full time again once the app is back.
    fn lease_after_hand_over(&mut self, state: HandOverState, now_ms: u64) -> HandOverLease {
        match state {
            HandOverState::WithUser => {
                if self.paused_lease.is_none() {
                    self.paused_lease = self.lease.as_ref().map(|lease| lease.id.clone());
                }
                match self.paused_lease {
                    Some(_) => HandOverLease::Paused,
                    None => HandOverLease::NotHeld,
                }
            }
            HandOverState::Returned => {
                let paused = self.paused_lease.take();
                match (&mut self.lease, paused) {
                    (Some(lease), Some(paused)) if lease.id == paused => {
                        lease.expires_at_ms = now_ms.saturating_add(lease.ttl_ms);
                        HandOverLease::Resumed
                    }
                    (_, Some(_)) => HandOverLease::Ended,
                    (Some(_), None) => HandOverLease::Resumed,
                    (None, None) => HandOverLease::NotHeld,
                }
            }
            HandOverState::Closed | HandOverState::Kept => {
                let paused = self.paused_lease.take().is_some();
                if self.lease.take().is_some() || paused {
                    HandOverLease::Ended
                } else {
                    HandOverLease::NotHeld
                }
            }
        }
    }

    fn reserve(&mut self, observation_id: UuidV4, now_ms: u64) -> Result<(), DomainError> {
        self.remove_expired(now_ms);
        if self.records.len() >= VISUAL_OBSERVATION_LIMIT {
            let oldest = self
                .records
                .values()
                .filter(|record| record.pins == 0)
                .min_by(|left, right| {
                    (left.created_at_ms, left.observation_id.as_str())
                        .cmp(&(right.created_at_ms, right.observation_id.as_str()))
                })
                .map(|record| record.observation_id.as_str().to_owned())
                .ok_or_else(|| {
                    DomainError::new(
                        ErrorCode::ResourceLimit,
                        "all visual observations are pinned",
                    )
                })?;
            self.remove(&oldest);
        }
        let key = observation_id.as_str().to_owned();
        if self.records.contains_key(&key) {
            return Err(DomainError::new(
                ErrorCode::InternalError,
                "visual observation identity is duplicated",
            ));
        }
        self.records.insert(
            key,
            VisualObservationRecord {
                observation_id,
                created_at_ms: now_ms,
                display: None,
                hierarchy_executor: None,
                proof: None,
                observed: None,
                foreground_package: None,
                node_refs: BTreeSet::new(),
                image_ref: None,
                pins: 1,
                second_screen: None,
            },
        );
        Ok(())
    }

    fn complete(&mut self, record: VisualObservationRecord) {
        let key = record.observation_id.as_str().to_owned();
        if let Some(previous) = self.records.get(&key) {
            for node_ref in &previous.node_refs {
                self.node_owners.remove(node_ref);
            }
            if let Some(image_ref) = &previous.image_ref {
                self.image_owners.remove(image_ref);
            }
        }
        for node_ref in &record.node_refs {
            self.node_owners.insert(node_ref.clone(), key.clone());
        }
        if let Some(image_ref) = &record.image_ref {
            self.image_owners.insert(image_ref.clone(), key.clone());
        }
        self.records.insert(key, record);
    }

    fn fail_reservation(&mut self, observation_id: &UuidV4) {
        self.remove(observation_id.as_str());
    }

    fn pin_observation(
        &mut self,
        observation_id: &UuidV4,
        now_ms: u64,
    ) -> Result<VisualObservationRecord, DomainError> {
        self.record(observation_id)?;
        self.pin_key(observation_id.as_str(), now_ms)
    }

    fn record(&self, observation_id: &UuidV4) -> Result<&VisualObservationRecord, DomainError> {
        self.records.get(observation_id.as_str()).ok_or_else(|| {
            let start = &observation_id.as_str()[..NODE_OWNER_CHARS];
            if self.records.keys().any(|known| known.starts_with(start)) {
                DomainError::invalid(OBSERVATION_ID_MADE_UP)
            } else {
                stale_reference()
            }
        })
    }

    fn node_record(&self, node_ref: &str) -> Result<&VisualObservationRecord, DomainError> {
        if let Some(record) = self
            .node_owners
            .get(node_ref)
            .and_then(|key| self.records.get(key))
        {
            return Ok(record);
        }
        let issued = node_ref.split_once(':').is_some_and(|(owner, index)| {
            owner.len() == NODE_OWNER_CHARS
                && owner.bytes().all(|byte| byte.is_ascii_hexdigit())
                && index.parse::<u32>().is_ok()
        });
        Err(if issued {
            stale_reference()
        } else {
            DomainError::invalid(NOT_A_NODE_REF)
        })
    }

    fn pin_node(
        &mut self,
        node_ref: &str,
        now_ms: u64,
    ) -> Result<VisualObservationRecord, DomainError> {
        let key = self
            .node_owners
            .get(node_ref)
            .cloned()
            .ok_or_else(stale_reference)?;
        self.pin_key(&key, now_ms)
    }

    fn pin_image(&mut self, image_ref: &str, now_ms: u64) -> Option<VisualObservationRecord> {
        let key = self.image_owners.get(image_ref)?.clone();
        self.pin_key(&key, now_ms).ok()
    }

    fn pin_key(&mut self, key: &str, now_ms: u64) -> Result<VisualObservationRecord, DomainError> {
        let expired = self
            .records
            .get(key)
            .is_none_or(|record| record.expired(now_ms));
        if expired {
            self.remove(key);
            return Err(stale_reference());
        }
        let record = self.records.get_mut(key).ok_or_else(stale_reference)?;
        record.pins = record.pins.checked_add(1).ok_or_else(|| {
            DomainError::new(ErrorCode::ResourceLimit, "visual observation pin overflow")
        })?;
        Ok(record.clone())
    }

    fn unpin(&mut self, observation_id: &UuidV4) {
        if let Some(record) = self.records.get_mut(observation_id.as_str()) {
            record.pins = record.pins.saturating_sub(1);
        }
    }

    fn remove_expired(&mut self, now_ms: u64) {
        let expired: Vec<_> = self
            .records
            .values()
            .filter(|record| {
                record.pins == 0
                    && now_ms.saturating_sub(record.created_at_ms) >= VISUAL_OBSERVATION_TTL_MS
            })
            .map(|record| record.observation_id.as_str().to_owned())
            .collect();
        for key in expired {
            self.remove(&key);
        }
    }

    fn remove(&mut self, key: &str) {
        if let Some(record) = self.records.remove(key) {
            for node_ref in record.node_refs {
                self.node_owners.remove(&node_ref);
            }
            if let Some(image_ref) = record.image_ref {
                self.image_owners.remove(&image_ref);
            }
        }
    }
}

async fn execute_visual<A, C, P>(
    artifacts: A,
    capabilities: C,
    primitives: P,
    observations: Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
) -> Result<ExecutionCompletion, ExecutionFailure>
where
    A: ArtifactPort,
    C: CapabilityPort,
    P: VisualPrimitivePort,
{
    let envelope = match &execution.payload {
        ExecutionPayload::VisualCall(envelope) => envelope.clone(),
        _ => {
            return Err(execution_failure(
                ErrorCode::Unsupported,
                "visual surface received a non-visual request",
                true,
            ));
        }
    };
    validate_visual_input(&envelope.call).map_err(verified_failure)?;
    let current = capabilities.current().map_err(verified_failure)?;
    if !executor_is_current(&current, execution, envelope.route()) {
        return Err(execution_failure(
            ErrorCode::StaleAuthority,
            "visual executor fence or generation is stale",
            true,
        ));
    }
    claim.checkpoint().map_err(verified_failure)?;
    if matches!(envelope.call, VisualCall::Observe(_)) {
        let since_input = observations
            .lock()
            .map_err(|_| internal_visual_lock())?
            .last_input_at
            .map(|at| at.elapsed());
        if let Some(remaining) = since_input.and_then(|since| INPUT_SETTLE.checked_sub(since)) {
            tokio::time::sleep(remaining).await;
            claim.checkpoint().map_err(verified_failure)?;
        }
    }
    if let VisualCall::Interact(input) = &envelope.call {
        observations
            .lock()
            .map_err(|_| internal_visual_lock())?
            .admit_interaction(input.lease_id(), envelope.admitted_at_ms)
            .map_err(verified_failure)?;
    }
    let mut result = match &envelope.call {
        VisualCall::Sequence(input) => {
            execute_sequence(
                &capabilities,
                &primitives,
                &observations,
                execution,
                claim,
                &envelope,
                input,
            )
            .await?
        }
        VisualCall::ReadList(input) => {
            read_list::execute(
                &capabilities,
                &primitives,
                &observations,
                execution,
                claim,
                &envelope,
                input,
            )
            .await?
        }
        _ if envelope.second_screen => {
            second_screen::execute_second_screen(
                &artifacts,
                &primitives,
                &observations,
                execution,
                claim,
                &envelope,
            )
            .await?
        }
        VisualCall::SecondScreen(_) => return Err(verified_failure(stale_reference())),
        VisualCall::Observe(input) => execute_observe(
            &artifacts,
            &primitives,
            &observations,
            execution,
            claim,
            &current,
            &envelope,
            input,
        )?,
        VisualCall::View(input) => execute_view(
            &artifacts,
            &primitives,
            &observations,
            execution,
            claim,
            &envelope,
            input,
        )?,
        VisualCall::Interact(input) => execute_interact(
            &primitives,
            &observations,
            execution,
            claim,
            &envelope,
            input,
        )?,
        VisualCall::Lease(input) => {
            let mut cache = observations.lock().map_err(|_| internal_visual_lock())?;
            let leased = match input {
                VisualLeaseInput::Acquire { ttl_ms } => {
                    cache.acquire_lease(*ttl_ms, envelope.admitted_at_ms)
                }
                VisualLeaseInput::Release { lease_id } => {
                    cache.release_lease(lease_id, envelope.admitted_at_ms)
                }
            }
            .map_err(verified_failure)?;
            serde_json::to_value(leased).map_err(|_| {
                verified_failure(DomainError::new(
                    ErrorCode::InternalError,
                    "visual lease encoding failed",
                ))
            })?
        }
    };
    if wants_screen_back(&envelope.call) {
        tokio::time::sleep(INPUT_SETTLE).await;
        let wanted = screen_back(envelope.second_screen);
        let seen = if envelope.second_screen {
            second_screen::observe(
                &artifacts,
                &primitives,
                &observations,
                execution,
                claim,
                &envelope,
                &wanted,
            )
        } else {
            execute_observe(
                &artifacts,
                &primitives,
                &observations,
                execution,
                claim,
                &current,
                &envelope,
                &wanted,
            )
        };
        // The step happened whatever became of the look at it, so it is never reported as failed, except
        // for a stop, which the second screen tells only once.
        match seen {
            Ok(observation) => result["observation"] = observation,
            Err(failure)
                if failure.cleanup_verified
                    && failure.error.reason != crate::user_stop::STOPPED =>
            {
                result["observation_unavailable_reason"] =
                    error_code_token(failure.error.code).into();
            }
            Err(failure) => return Err(failure),
        }
    }
    let encoded_bytes = serde_json::to_vec(&result)
        .map_err(|_| {
            verified_failure(DomainError::new(
                ErrorCode::InternalError,
                "visual result encoding failed",
            ))
        })?
        .len() as u64;
    if encoded_bytes > UI_ENVELOPE_LIMIT_BYTES as u64 {
        return Err(execution_failure(
            ErrorCode::ResourceLimit,
            "visual result exceeds the protocol frame limit",
            true,
        ));
    }
    Ok(ExecutionCompletion {
        fence: execution_fence(execution),
        capability_generation: execution.executor.capability_generation,
        outcome: ExecutionOutcome::SynchronousCompleted {
            result,
            encoded_bytes,
        },
        cleanup_verified: claim.cleanup_is_verified(),
    })
}

/// Only the App itself can read the display, whatever backend the call runs on.
fn main_display<P: VisualPrimitivePort>(
    primitives: &P,
    current: &CapabilitySnapshot,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
) -> Result<VisualDisplaySnapshot, ExecutionFailure> {
    let reader = crate::resolve_execution(current, ExecutorRequest::Visual(VisualRoute::Display))
        .map_err(verified_failure)?;
    let reader = execution_for_source(execution, &ExecutorRecord::from(&reader));
    let display = primitives.display(&reader, claim)?;
    validate_display(&display).map_err(verified_failure)?;
    Ok(display)
}

#[allow(clippy::too_many_arguments)]
fn execute_observe<A, P>(
    artifacts: &A,
    primitives: &P,
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    current: &CapabilitySnapshot,
    envelope: &VisualExecutionEnvelope,
    input: &VisualObserveInput,
) -> Result<serde_json::Value, ExecutionFailure>
where
    A: ArtifactPort,
    P: VisualPrimitivePort,
{
    let observation_id = execution.execution_id.clone();
    observations
        .lock()
        .map_err(|_| internal_visual_lock())?
        .reserve(observation_id.clone(), envelope.admitted_at_ms)
        .map_err(verified_failure)?;
    let mut published_image_ref = None;
    let mut unread = None;
    let result = (|| {
        let display = main_display(primitives, current, execution, claim)?;
        let mut record = VisualObservationRecord {
            observation_id: observation_id.clone(),
            created_at_ms: envelope.admitted_at_ms,
            display: Some(display.clone()),
            hierarchy_executor: None,
            proof: None,
            observed: None,
            foreground_package: None,
            node_refs: BTreeSet::new(),
            image_ref: None,
            pins: 0,
            second_screen: None,
        };
        let mut result = VisualObserveResult {
            observation_id: observation_id.clone(),
            observed_at: envelope.admitted_at.clone(),
            screen: VisualScreen::Main,
            notice: None,
            display: display.display.clone(),
            // Complete once the hierarchy is known: a node-less observation keeps this value, an
            // observation that requested nodes has it replaced below with what its node list resolved to.
            interact: VisualInteractFact {
                coordinate: false,
                node_unavailable_reason: Some(NODE_REFS_NOT_REQUESTED.to_owned()),
                ttl_ms: VISUAL_OBSERVATION_TTL_MS,
            },
            foreground: None,
            image_ref: None,
            image_format: None,
            image_unavailable_reason: None,
            nodes: None,
            nodes_unavailable_reason: None,
            nodes_truncated: None,
        };
        if input.include_image {
            let source = envelope.image_source.as_ref().ok_or_else(|| {
                verified_failure(DomainError::new(
                    ErrorCode::IoError,
                    "visual image source is missing",
                ))
            })?;
            source.validate().map_err(verified_failure)?;
            if let Some(reason) = &source.unavailable_reason {
                result.image_unavailable_reason = Some(reason.clone());
            } else if let Some(source_executor) = &source.executor {
                if !source_is_current(current, source_executor, VisualRoute::Image) {
                    result.image_unavailable_reason = Some("STALE_AUTHORITY".to_owned());
                } else {
                    let source_execution = execution_for_source(execution, source_executor);
                    let clear = ClearMainScreen::new(primitives, observations)?;
                    let captured = primitives.capture_image(&source_execution, &display, claim);
                    drop(clear);
                    match captured {
                        Ok(image) => {
                            if let Err(error) = validate_captured_image(&image, &display) {
                                result.image_unavailable_reason =
                                    Some(error_code_token(error.code));
                            } else {
                                let mime = image_mime(image.format);
                                match claim.publish(|| {
                                    artifacts.publish_image_for_execution(
                                        &execution.execution_id,
                                        mime,
                                        &image.bytes,
                                    )
                                }) {
                                    Ok(metadata)
                                        if metadata
                                            .mime
                                            .as_deref()
                                            .is_none_or(|actual| actual == mime) =>
                                    {
                                        record.image_ref = Some(metadata.artifact_ref.clone());
                                        published_image_ref = Some(metadata.artifact_ref.clone());
                                        result.image_ref = Some(metadata.artifact_ref);
                                        result.image_format = Some(image.format);
                                    }
                                    Ok(metadata) => {
                                        let _ = artifacts.delete(&metadata.artifact_ref);
                                        result.image_unavailable_reason =
                                            Some("IO_ERROR".to_owned());
                                    }
                                    Err(error) if error.code == ErrorCode::Cancelled => {
                                        return Err(verified_failure(error));
                                    }
                                    Err(error) => {
                                        result.image_unavailable_reason =
                                            Some(error_code_token(error.code));
                                    }
                                }
                            }
                        }
                        Err(failure) if failure.cleanup_verified => {
                            result.image_unavailable_reason =
                                Some(error_code_token(failure.error.code));
                        }
                        Err(failure) => return Err(failure),
                    }
                }
            }
        }
        claim.checkpoint().map_err(verified_failure)?;
        // Every coordinate is scene-bound, even when the caller only requested an image. A
        // hierarchy source is therefore admitted for every observation; node facts remain hidden
        // when they were not requested.
        {
            let source = envelope.hierarchy_source.as_ref().ok_or_else(|| {
                verified_failure(DomainError::new(
                    ErrorCode::IoError,
                    "visual hierarchy source is missing",
                ))
            })?;
            source.validate().map_err(verified_failure)?;
            if let Some(reason) = &source.unavailable_reason {
                unread = Some(if reason == SCREEN_READER_BUSY_TOKEN {
                    SCREEN_READER_BUSY.guidance
                } else {
                    NO_READER_GUIDANCE
                });
                if input.include_nodes {
                    result.nodes_unavailable_reason = Some(reason.clone());
                }
            } else if let Some(source_executor) = &source.executor {
                if !source_is_current(current, source_executor, VisualRoute::Hierarchy) {
                    if input.include_nodes {
                        result.nodes_unavailable_reason = Some("STALE_AUTHORITY".to_owned());
                    }
                } else {
                    let source_execution = execution_for_source(execution, source_executor);
                    let read = || {
                        primitives.observe_hierarchy(
                            &source_execution,
                            &display,
                            &observation_id,
                            VISUAL_MAX_NODES,
                            claim,
                        )
                    };
                    match read_with_page(claim, read, |hierarchy| {
                        page_unread(&hierarchy.nodes, &display.display)
                    }) {
                        Ok((hierarchy, page_unread)) => {
                            if page_unread && input.include_nodes {
                                unread = Some(PAGE_UNREAD);
                            }
                            if let Err(error) =
                                validate_hierarchy(&hierarchy, &display, source_executor.provider)
                            {
                                if input.include_nodes {
                                    result.nodes_unavailable_reason =
                                        Some(error_code_token(error.code));
                                }
                            } else {
                                record.hierarchy_executor = Some(source_executor.clone());
                                record.proof = Some(hierarchy.proof.clone());
                                record.foreground_package = hierarchy
                                    .foreground
                                    .as_ref()
                                    .and_then(|foreground| foreground.package.clone());
                                result.foreground = hierarchy.foreground;
                                if input.include_nodes {
                                    let (nodes, left_out) =
                                        listed_nodes(&hierarchy.nodes, input, &display.display);
                                    record.node_refs = nodes
                                        .iter()
                                        .filter_map(|node| node.node_ref.clone())
                                        .collect();
                                    result.nodes = Some(nodes);
                                    result.nodes_truncated = Some(hierarchy.truncated || left_out);
                                }
                                record.observed = Some(ObservedNodes {
                                    max_nodes: VISUAL_MAX_NODES,
                                    package: record.foreground_package.clone(),
                                    nodes: hierarchy.nodes,
                                });
                            }
                        }
                        Err(failure) if failure.cleanup_verified => {
                            unread = unread_advice(failure.error.reason)
                                .or(Some(CONTROLS_UNREAD.guidance));
                            if input.include_nodes {
                                result.nodes_unavailable_reason =
                                    Some(unread_token(&failure.error));
                            }
                        }
                        Err(failure) => return Err(failure),
                    }
                }
            }
        }
        result.interact = interact_fact(input, &record, &result);
        let mut cache = observations.lock().map_err(|_| internal_visual_lock())?;
        if input.screen.is_none()
            && execution.executor.host == RuntimeHost::ApkRuntime
            && !cache.second_screen_unsupported
        {
            result.notice = Some(second_screen::MISSING.to_owned());
        }
        if let Some(unread) = unread {
            result.notice = Some(unread.to_owned());
        }
        cache.complete(record);
        drop(cache);
        serde_json::to_value(result).map_err(|_| {
            verified_failure(DomainError::new(
                ErrorCode::InternalError,
                "visual observe encoding failed",
            ))
        })
    })();
    if result.is_err() {
        let artifact_cleanup = published_image_ref
            .as_deref()
            .map_or(Ok(()), |artifact_ref| artifacts.delete(artifact_ref));
        let reservation_cleanup = observations
            .lock()
            .map(|mut cache| cache.fail_reservation(&observation_id))
            .map_err(|_| internal_visual_lock());
        if let Err(error) = artifact_cleanup {
            return Err(ExecutionFailure {
                error,
                cleanup_verified: false,
            });
        }
        if reservation_cleanup.is_err() {
            return Err(ExecutionFailure {
                error: DomainError::new(
                    ErrorCode::InternalError,
                    "visual observation reservation cleanup failed",
                ),
                cleanup_verified: false,
            });
        }
    }
    result
}

fn execute_view<A, P>(
    artifacts: &A,
    primitives: &P,
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    envelope: &VisualExecutionEnvelope,
    input: &VisualViewInput,
) -> Result<serde_json::Value, ExecutionFailure>
where
    A: ArtifactPort,
    P: VisualPrimitivePort,
{
    let mut pinned = None;
    let source = match &input.source {
        VisualSource::ImageRef { image_ref } => {
            pinned = observations
                .lock()
                .map_err(|_| internal_visual_lock())?
                .pin_image(image_ref, envelope.admitted_at_ms);
            artifacts
                .metadata(image_ref)
                .map_err(verified_failure)
                .and_then(|metadata| {
                    if metadata.mime.as_deref().is_none_or(|mime| {
                        !matches!(mime, "image/heic" | "image/jpeg" | "image/png")
                    }) {
                        return Err(verified_failure(DomainError::invalid(
                            "visual image_ref is not an image artifact",
                        )));
                    }
                    artifacts
                        .open(image_ref)
                        .map(VisualTransformSource::ImmutableArtifact)
                        .map_err(verified_failure)
                })
        }
        VisualSource::Path { path } => envelope
            .path_source_executor
            .clone()
            .map(|executor| VisualTransformSource::Path {
                path: path.clone(),
                executor,
            })
            .ok_or_else(|| {
                verified_failure(DomainError::new(
                    ErrorCode::IoError,
                    "visual path source admission is missing",
                ))
            }),
        VisualSource::ContentUri { content_uri } => {
            Ok(VisualTransformSource::ContentUri(content_uri.clone()))
        }
    };
    let source = match source {
        Ok(source) => source,
        Err(error) => {
            if let Some(record) = pinned {
                unpin_record(observations, &record)?;
            }
            return Err(error);
        }
    };
    let transformed = primitives.transform(execution, source, input.region.clone(), claim);
    if let Some(record) = pinned {
        observations
            .lock()
            .map_err(|_| internal_visual_lock())?
            .unpin(&record.observation_id);
    }
    let transformed = transformed?;
    validate_transformed_image(&transformed).map_err(verified_failure)?;
    let mime = image_mime(transformed.format);
    let metadata = claim
        .publish(|| {
            artifacts.publish_image_for_execution(&execution.execution_id, mime, &transformed.bytes)
        })
        .map_err(verified_failure)?;
    if metadata.mime.as_deref() != Some(mime) {
        return match artifacts.delete(&metadata.artifact_ref) {
            Ok(()) => Err(verified_failure(DomainError::new(
                ErrorCode::IoError,
                "visual image artifact MIME is invalid",
            ))),
            Err(error) => Err(ExecutionFailure {
                error,
                cleanup_verified: false,
            }),
        };
    }
    serde_json::to_value(VisualViewResult {
        image_ref: metadata.artifact_ref,
        width: transformed.width,
        height: transformed.height,
        format: transformed.format,
    })
    .map_err(|_| {
        verified_failure(DomainError::new(
            ErrorCode::InternalError,
            "visual view encoding failed",
        ))
    })
}

/// Delivers the steps one after another, each with the checks a single interaction gets, and stops
/// at the first one that cannot be delivered. A first step that fails fails the call.
async fn execute_sequence<C, P>(
    capabilities: &C,
    primitives: &P,
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    envelope: &VisualExecutionEnvelope,
    input: &VisualSequenceInput,
) -> Result<serde_json::Value, ExecutionFailure>
where
    C: CapabilityPort,
    P: VisualPrimitivePort,
{
    let current = capabilities.current().map_err(verified_failure)?;
    let mut steps = Vec::with_capacity(input.steps.len());
    for step in &input.steps {
        // The user or another agent may have another app in front by now, with the same label on it.
        let meant_for = match step {
            VisualSequenceStep::Label(step) if envelope.second_screen => Some(LabelApp::Second(
                second_screen::label_opening(observations, envelope.admitted_at_ms, input, step)?,
            )),
            VisualSequenceStep::Label(step) => Some(LabelApp::Main(
                expected_package(
                    observations,
                    envelope.admitted_at_ms,
                    step.observation_id.as_ref(),
                    false,
                )?
                .ok_or_else(|| verified_failure(DomainError::invalid(LABEL_NEEDS_APP)))?,
            )),
            VisualSequenceStep::Interact(_) => None,
        };
        let route = step_route(step, envelope.second_screen);
        let executor = crate::resolve_execution(&current, ExecutorRequest::Visual(route))
            .map_err(verified_failure)?;
        let executor = ExecutorRecord::from(&executor);
        steps.push((
            step,
            meant_for,
            route,
            execution_for_source(execution, &executor),
        ));
    }
    let started = Instant::now();
    let mut result = VisualSequenceResult {
        delivered: 0,
        stopped: None,
        unchanged_steps: Vec::new(),
        observation: None,
        observation_unavailable_reason: None,
    };
    for (number, (step, meant_for, route, execution)) in (1..).zip(&steps) {
        let reached = Instant::now();
        let patience = match step {
            VisualSequenceStep::Label(_) => LABEL_PATIENCE,
            VisualSequenceStep::Interact(_) if number > 1 => STEP_PATIENCE,
            VisualSequenceStep::Interact(_) => Duration::ZERO,
        };
        let outcome = loop {
            claim.checkpoint().map_err(verified_failure)?;
            let outcome = if started.elapsed() > SEQUENCE_BUDGET {
                Err(verified_failure(DomainError::new(
                    ErrorCode::Timeout,
                    SEQUENCE_OVER,
                )))
            } else if source_is_current(
                &capabilities.current().map_err(verified_failure)?,
                &execution.executor,
                *route,
            ) {
                let now_ms = envelope
                    .admitted_at_ms
                    .saturating_add(started.elapsed().as_millis() as u64);
                // Bound first: a step takes the same lock again.
                let admitted = observations
                    .lock()
                    .map_err(|_| internal_visual_lock())?
                    .admit_interaction(input.lease_id.as_ref(), now_ms);
                match (admitted, step) {
                    (Err(error), _) => Err(verified_failure(error)),
                    (Ok(()), VisualSequenceStep::Label(step))
                        if step.operation == VisualLabelOperation::ScrollTo =>
                    {
                        let meant_for = meant_for.as_ref().ok_or_else(|| {
                            verified_failure(DomainError::invalid(LABEL_NEEDS_APP))
                        })?;
                        read_list::scroll_to(
                            capabilities,
                            primitives,
                            observations,
                            execution,
                            claim,
                            envelope,
                            read_list::LabelSearch {
                                step,
                                meant_for,
                                route: *route,
                                lease_id: input.lease_id.as_ref(),
                                started,
                            },
                        )
                        .await
                    }
                    (Ok(()), VisualSequenceStep::Label(step)) => match meant_for {
                        Some(LabelApp::Second(opening)) => second_screen::press_label(
                            primitives,
                            observations,
                            execution,
                            claim,
                            *opening,
                            step,
                        ),
                        Some(LabelApp::Main(package)) => press_label(
                            primitives,
                            observations,
                            execution,
                            claim,
                            &current,
                            envelope,
                            package,
                            step,
                        ),
                        None => Err(verified_failure(DomainError::invalid(LABEL_NEEDS_APP))),
                    },
                    (Ok(()), VisualSequenceStep::Interact(step)) if envelope.second_screen => {
                        second_screen::interact(
                            primitives,
                            observations,
                            execution,
                            claim,
                            envelope,
                            step,
                        )
                    }
                    (Ok(()), VisualSequenceStep::Interact(step)) => {
                        execute_interact(primitives, observations, execution, claim, envelope, step)
                    }
                }
            } else {
                Err(verified_failure(DomainError::new(
                    ErrorCode::StaleAuthority,
                    "visual executor changed between two steps",
                )))
            };
            match outcome {
                Err(failure)
                    if failure.cleanup_verified
                        && may_still_appear(&failure.error)
                        && reached.elapsed() < patience =>
                {
                    tokio::time::sleep(STEP_RETRY).await;
                }
                outcome => break outcome,
            }
        };
        match outcome {
            Ok(step) => {
                if envelope.second_screen {
                    second_screen::agent_has_the_app(observations, envelope.admitted_at_ms)?;
                }
                result.delivered = number;
                if step["screen_changed"] == false {
                    result.unchanged_steps.push(number);
                }
                if (number as usize) < steps.len() {
                    tokio::time::sleep(INPUT_SETTLE).await;
                }
            }
            Err(failure)
                if number == 1
                    || !failure.cleanup_verified
                    || failure.error.reason == crate::user_stop::STOPPED =>
            {
                return Err(failure);
            }
            Err(failure) => {
                claim.checkpoint().map_err(verified_failure)?;
                result.stopped = Some(VisualSequenceStop {
                    step: number,
                    code: failure.error.code,
                    reason: interruption_advice(failure.error.reason)
                        .unwrap_or(if failure.error.code == ErrorCode::StaleReference {
                            STEP_TARGET_GONE
                        } else {
                            failure.error.reason
                        })
                        .to_owned(),
                });
                break;
            }
        }
    }
    serde_json::to_value(result).map_err(|_| {
        verified_failure(DomainError::new(
            ErrorCode::InternalError,
            "visual sequence encoding failed",
        ))
    })
}

const SEQUENCE_OVER: &str =
    "the sequence took longer than 40 seconds; send the remaining steps in another call";
const STEP_TARGET_GONE: &str = "what this step was aimed at is not on the screen as it was observed, so neither it nor any later step was sent. Go on from how the screen is now; a control that comes and goes by itself is best named by its label";
const LABEL_ABSENT: AdvisedReason = AdvisedReason {
    reason: "no control on the screen has exactly this text or description",
    guidance: LABEL_ADVICE,
};
const LABEL_ADVICE: &str = concat!(
    "No control has exactly this text or description. Observe to read what the screen shows ",
    "now, then use the text of a control as it stands there, scroll_to with the other ",
    "direction, or another page."
);
const LABEL_AMBIGUOUS: &str =
    "several controls have this text or description; use the node_ref of the one you mean";
const LABEL_UNSURE: &str = "the page has more controls than could be read, so this label may name another one as well; use the node_ref of the one you mean";
const OTHER_SCREEN: &str = "the steps of one sequence must all be meant for the same screen";
const LABEL_NEEDS_APP: &str = "a step with label needs the observation_id of the app it is meant for: observe that app first, unless android launch has just returned its observation";
const NODE_OWNER_CHARS: usize = 8;

/// The reference of one node. An agent reads one per control, so it names its observation only by
/// the start of that id, which is random; the App's accessibility service writes it the same way.
fn node_ref(observation_id: &UuidV4, index: usize) -> String {
    format!("{}:{index}", &observation_id.as_str()[..NODE_OWNER_CHARS])
}

const OBSERVATION_ID_MADE_UP: &str = "a node_ref shows only the beginning of the observation_id; copy it whole from the answer that gave it";
const NOT_A_NODE_REF: &str =
    "node_ref is not one that an observation returned; copy it whole from its nodes";

/// The app a label is looked for in.
enum LabelApp {
    Main(String),
    Second(second_screen::SecondScreenOpening),
}

/// A page that is still opening shows the control of the next step a moment later.
fn may_still_appear(error: &DomainError) -> bool {
    [
        STALE_TARGET,
        STALE_WINDOW,
        STALE_SCENE,
        LABEL_ABSENT.reason,
        LABEL_AMBIGUOUS,
        second_screen::TARGET_CHANGED,
    ]
    .contains(&error.reason)
}

fn label_operation(step: &VisualLabelStep) -> &'static str {
    match step.operation {
        VisualLabelOperation::LongPress => "long_press",
        VisualLabelOperation::Tap | VisualLabelOperation::ScrollTo => "tap",
    }
}

fn label_input(step: &VisualLabelStep, x: u32, y: u32) -> ScreenInput {
    match step.operation {
        VisualLabelOperation::LongPress => ScreenInput::LongPress { x, y },
        VisualLabelOperation::Tap | VisualLabelOperation::ScrollTo => ScreenInput::Tap { x, y },
    }
}

/// Where to press the one control that `label` names. Some toolkits report a control's parts as the
/// lines of one description, so a whole line names it too. A button and the text on it are one
/// control; two that lie apart are not, unless only one of them can be clicked.
fn labelled_point(
    scene: &VisualHierarchySnapshot,
    expected_package: Option<&str>,
    label: &str,
) -> Result<(u32, u32), DomainError> {
    if let Some(expected) = expected_package {
        verify_foreground_package(scene, expected)?;
    }
    let display = &scene.display.display;
    let label = label.trim();
    let reads = |text: &Option<String>| {
        text.as_ref().is_some_and(|text| {
            text.trim() == label || text.lines().any(|line| line.trim() == label)
        })
    };
    let named: Vec<_> = scene
        .nodes
        .iter()
        .filter(|node| {
            node.enabled != Some(false)
                && visible(&node.bounds, display.width, display.height)
                && (reads(&node.text) || reads(&node.content_description))
        })
        .collect();
    let clickable: Vec<_> = named
        .iter()
        .copied()
        .filter(|node| node.clickable == Some(true))
        .collect();
    let named = if clickable.is_empty() {
        named
    } else {
        clickable
    };
    let area = |node: &&VisualNode| {
        i64::from(node.bounds.right - node.bounds.left)
            * i64::from(node.bounds.bottom - node.bounds.top)
    };
    let absent = || DomainError::new(ErrorCode::NotFound, LABEL_ABSENT.reason);
    let inner = named.iter().copied().min_by_key(area).ok_or_else(absent)?;
    let around = |node: &&VisualNode| {
        node.bounds.left <= inner.bounds.left
            && node.bounds.top <= inner.bounds.top
            && node.bounds.right >= inner.bounds.right
            && node.bounds.bottom >= inner.bounds.bottom
    };
    if !named.iter().all(around) {
        return Err(DomainError::invalid(LABEL_AMBIGUOUS));
    }
    if scene.truncated {
        return Err(DomainError::invalid(LABEL_UNSURE));
    }
    second_screen::centre(&inner.bounds, display).ok_or_else(absent)
}

#[allow(clippy::too_many_arguments)]
fn press_label<P: VisualPrimitivePort>(
    primitives: &P,
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    current: &CapabilitySnapshot,
    envelope: &VisualExecutionEnvelope,
    expected_package: &str,
    step: &VisualLabelStep,
) -> Result<serde_json::Value, ExecutionFailure> {
    let observation_id = new_uuid().map_err(verified_failure)?;
    let scene = main_scene(
        primitives,
        execution,
        claim,
        current,
        envelope,
        &observation_id,
    )?;
    let (x, y) =
        labelled_point(&scene, Some(expected_package), &step.label).map_err(verified_failure)?;
    let target = VisualTarget {
        max_nodes: VISUAL_MAX_NODES,
        package: scene
            .foreground
            .as_ref()
            .and_then(|foreground| foreground.package.clone()),
        node: target_at(&scene.nodes, x, y),
    };
    let clear = ClearMainScreen::new(primitives, observations)?;
    primitives.interact(
        execution,
        VisualInteractionRequest::Coordinate {
            observation_id,
            input: label_input(step, x, y),
            display: scene.display,
            proof: scene.proof,
            target: Some(target),
        },
        claim,
    )?;
    drop(clear);
    delivered(
        observations,
        execution,
        label_operation(step),
        InteractionTarget::Node,
        None,
    )
}

/// What the main screen shows now. Input is checked against the scene it was found in, which only
/// the backend that sends it can do.
fn main_scene<P: VisualPrimitivePort>(
    primitives: &P,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    current: &CapabilitySnapshot,
    envelope: &VisualExecutionEnvelope,
    observation_id: &UuidV4,
) -> Result<VisualHierarchySnapshot, ExecutionFailure> {
    let source = envelope
        .hierarchy_source
        .as_ref()
        .and_then(|source| source.executor.as_ref())
        .filter(|source| {
            **source == execution.executor
                && source_is_current(current, source, VisualRoute::Hierarchy)
        })
        .ok_or_else(|| {
            verified_failure(DomainError::new(
                ErrorCode::CapabilityUnavailable,
                "screen nodes are unavailable",
            ))
        })?;
    let display = main_display(primitives, current, execution, claim)?;
    let scene = primitives.observe_hierarchy(
        &execution_for_source(execution, source),
        &display,
        observation_id,
        VISUAL_MAX_NODES,
        claim,
    )?;
    validate_hierarchy(&scene, &display, source.provider).map_err(verified_failure)?;
    Ok(scene)
}

/// The result of an input that has just been delivered; the next observation waits for its effect.
fn delivered(
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    operation: &str,
    target: InteractionTarget,
    screen_changed: Option<bool>,
) -> Result<serde_json::Value, ExecutionFailure> {
    observations
        .lock()
        .map_err(|_| internal_visual_lock())?
        .last_input_at = Some(Instant::now());
    serde_json::to_value(VisualInteractResult {
        delivered: True,
        operation: operation.to_owned(),
        target,
        execution_class: Some(execution.executor.execution_class),
        screen_changed,
        observation: None,
        observation_unavailable_reason: None,
    })
    .map_err(|_| {
        verified_failure(DomainError::new(
            ErrorCode::InternalError,
            "visual interaction encoding failed",
        ))
    })
}

fn execute_interact<P>(
    primitives: &P,
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    envelope: &VisualExecutionEnvelope,
    input: &VisualInteractInput,
) -> Result<serde_json::Value, ExecutionFailure>
where
    P: VisualPrimitivePort,
{
    let (request, target, pinned) = match input {
        VisualInteractInput::Tap {
            target: PointTarget::Node { node_ref },
            ..
        }
        | VisualInteractInput::LongPress {
            target: PointTarget::Node { node_ref },
            ..
        } => node_request(
            observations,
            execution,
            envelope.admitted_at_ms,
            node_ref,
            visual_interaction_operation(input),
            None,
        )?,
        VisualInteractInput::Tap { .. }
        | VisualInteractInput::LongPress { .. }
        | VisualInteractInput::MultiTap { .. }
        | VisualInteractInput::Swipe { .. }
        | VisualInteractInput::Drag { .. }
        | VisualInteractInput::Pinch { .. }
        | VisualInteractInput::Rotate { .. } => {
            touch_request(observations, execution, envelope.admitted_at_ms, input)?
        }
        VisualInteractInput::Text {
            text,
            node_ref: Some(node_ref),
            ..
        } => node_request(
            observations,
            execution,
            envelope.admitted_at_ms,
            node_ref,
            "text",
            Some(text.clone()),
        )?,
        VisualInteractInput::Text {
            text,
            node_ref: None,
            observation_id,
            ..
        } => (
            VisualInteractionRequest::FocusedText {
                text: text.clone(),
                expected_package: expected_package(
                    observations,
                    envelope.admitted_at_ms,
                    observation_id.as_ref(),
                    false,
                )?,
            },
            InteractionTarget::Focused,
            None,
        ),
        VisualInteractInput::Key {
            key_code,
            meta_state,
            observation_id,
            ..
        } => (
            VisualInteractionRequest::Key {
                key_code: *key_code,
                meta_state: *meta_state,
                expected_package: expected_package(
                    observations,
                    envelope.admitted_at_ms,
                    observation_id.as_ref(),
                    false,
                )?,
            },
            InteractionTarget::Focused,
            None,
        ),
    };
    let clear = ClearMainScreen::new(primitives, observations)?;
    let sent = primitives.interact(execution, request, claim);
    drop(clear);
    if let Some(record) = pinned {
        unpin_record(observations, &record)?;
    }
    sent?;
    delivered(
        observations,
        execution,
        visual_interaction_operation(input),
        target,
        None,
    )
}

type PinnedRequest = (
    VisualInteractionRequest,
    InteractionTarget,
    Option<VisualObservationRecord>,
);

fn node_request(
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    now_ms: u64,
    node_ref: &str,
    operation: &str,
    text: Option<String>,
) -> Result<PinnedRequest, ExecutionFailure> {
    let record = pin_node(observations, node_ref, now_ms)?;
    match observed_scene(&record, execution) {
        Ok((display, proof)) => Ok((
            VisualInteractionRequest::Node {
                observation_id: record.observation_id.clone(),
                node_ref: node_ref.to_owned(),
                operation: operation.to_owned(),
                text,
                display,
                proof,
            },
            InteractionTarget::Node,
            Some(record),
        )),
        Err(error) => {
            unpin_record(observations, &record)?;
            Err(error)
        }
    }
}

/// A touch at a place of the observed screen, which a node stands for by its middle.
fn touch_request(
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    now_ms: u64,
    input: &VisualInteractInput,
) -> Result<PinnedRequest, ExecutionFailure> {
    let (record, node_ref) =
        match touch_place(input).ok_or_else(|| verified_failure(stale_reference()))? {
            TouchPlace::Node(node_ref) => (
                pin_node(observations, node_ref, now_ms)?,
                Some(node_ref.to_owned()),
            ),
            TouchPlace::Observation(id) => (pin_observation(observations, id, now_ms)?, None),
        };
    let built = observed_scene(&record, execution).and_then(|(display, proof)| {
        let middle = node_ref.as_deref().and_then(|node_ref| {
            second_screen::centre(&record.node(node_ref)?.bounds, &display.display)
        });
        let input =
            ScreenInput::touch(input, &display.display, middle).map_err(verified_failure)?;
        let target = record.observed.as_ref().map(|observed| {
            observed.target(
                input
                    .aim()
                    .and_then(|(x, y)| target_at(&observed.nodes, x, y)),
            )
        });
        Ok(VisualInteractionRequest::Coordinate {
            observation_id: record.observation_id.clone(),
            input,
            display,
            proof,
            target,
        })
    });
    match built {
        Ok(request) => {
            let target = match node_ref {
                Some(_) => InteractionTarget::Node,
                None => InteractionTarget::Coordinate,
            };
            Ok((request, target, Some(record)))
        }
        Err(error) => {
            unpin_record(observations, &record)?;
            Err(error)
        }
    }
}

fn observed_scene(
    record: &VisualObservationRecord,
    execution: &AdmittedExecution,
) -> Result<(VisualDisplaySnapshot, VisualSceneProof), ExecutionFailure> {
    require_observation_executor(record, execution)?;
    record
        .display
        .clone()
        .zip(record.proof.clone())
        .ok_or_else(|| verified_failure(stale_reference()))
}

fn pin_node(
    observations: &Arc<Mutex<VisualObservationCache>>,
    node_ref: &str,
    now_ms: u64,
) -> Result<VisualObservationRecord, ExecutionFailure> {
    observations
        .lock()
        .map_err(|_| internal_visual_lock())?
        .pin_node(node_ref, now_ms)
        .map_err(verified_failure)
}

fn pin_observation(
    observations: &Arc<Mutex<VisualObservationCache>>,
    observation_id: &UuidV4,
    now_ms: u64,
) -> Result<VisualObservationRecord, ExecutionFailure> {
    observations
        .lock()
        .map_err(|_| internal_visual_lock())?
        .pin_observation(observation_id, now_ms)
        .map_err(verified_failure)
}

fn unpin_record(
    observations: &Arc<Mutex<VisualObservationCache>>,
    record: &VisualObservationRecord,
) -> Result<(), ExecutionFailure> {
    observations
        .lock()
        .map_err(|_| internal_visual_lock())?
        .unpin(&record.observation_id);
    Ok(())
}

/// What the caller can address in an observation, stated at the observation itself so a caller does not
/// discover the precondition through a rejected interaction.
/// Whether some of the node lies on the display. A node with no area, or one scrolled off the
/// display, shows nothing a model could read or tap.
fn visible(bounds: &NodeBounds, width: u32, height: u32) -> bool {
    let width = i32::try_from(width).unwrap_or(i32::MAX);
    let height = i32::try_from(height).unwrap_or(i32::MAX);
    let left = bounds.left.max(0);
    let top = bounds.top.max(0);
    let right = bounds.right.min(width);
    let bottom = bounds.bottom.min(height);
    left < right && top < bottom
}

/// Unlike a layout container, which shows nothing and takes no input.
fn says_or_does(node: &VisualNode) -> bool {
    let shown = |text: &Option<String>| text.as_ref().is_some_and(|text| !text.trim().is_empty());
    let acts = [
        node.clickable,
        node.long_clickable,
        node.checkable,
        node.scrollable,
        node.editable,
        node.focused,
    ];
    shown(&node.text) || shown(&node.content_description) || acts.contains(&Some(true))
}

/// Whether a web page takes up most of the display and nothing of it is listed.
fn page_unread(nodes: &[VisualNode], display: &DisplayGeometry) -> bool {
    let is_page = |node: &VisualNode| {
        node.class_name
            .as_deref()
            .is_some_and(|name| name.ends_with(".WebView"))
    };
    let area = |bounds: &NodeBounds| {
        i64::from(bounds.right - bounds.left) * i64::from(bounds.bottom - bounds.top)
    };
    let inside = |inner: &NodeBounds, outer: &NodeBounds| {
        inner.left >= outer.left
            && inner.top >= outer.top
            && inner.right <= outer.right
            && inner.bottom <= outer.bottom
    };
    nodes.iter().enumerate().any(|(index, page)| {
        is_page(page)
            && visible(&page.bounds, display.width, display.height)
            && area(&page.bounds) * 2 > i64::from(display.width) * i64::from(display.height)
            && !nodes[index + 1..].iter().any(|node| {
                !is_page(node) && says_or_does(node) && inside(&node.bounds, &page.bounds)
            })
    })
}

/// Reads the screen, and again while it shows a page that is `unread`; tells whether it stayed so.
fn read_with_page<T>(
    claim: &LocalExecutionClaim,
    mut read: impl FnMut() -> Result<T, ExecutionFailure>,
    unread: impl Fn(&T) -> bool,
) -> Result<(T, bool), ExecutionFailure> {
    let mut answered = None;
    loop {
        let screen = read()?;
        let unread = unread(&screen);
        // One reading of the main screen can take longer than the wait for the page.
        if !unread || answered.get_or_insert_with(Instant::now).elapsed() >= PAGE_PATIENCE {
            return Ok((screen, unread));
        }
        std::thread::sleep(PAGE_RETRY);
        claim.checkpoint().map_err(verified_failure)?;
    }
}

/// The nodes an observation returns, and whether `max_nodes` left any out. Layout containers show
/// nothing and take no input, so they are only returned on request; the record keeps them, because
/// the check before input looks at everything under a point.
fn listed_nodes(
    nodes: &[VisualNode],
    input: &VisualObserveInput,
    display: &DisplayGeometry,
) -> (Vec<VisualNode>, bool) {
    let useful = |node: &&VisualNode| {
        input.include_layout
            || visible(&node.bounds, display.width, display.height) && says_or_does(node)
    };
    let mut listed: Vec<_> = nodes.iter().filter(useful).cloned().collect();
    let left_out = listed.len() > input.max_nodes as usize;
    listed.truncate(input.max_nodes as usize);
    (listed, left_out)
}

fn interact_fact(
    input: &VisualObserveInput,
    record: &VisualObservationRecord,
    result: &VisualObserveResult,
) -> VisualInteractFact {
    let node_unavailable_reason = if !record.node_refs.is_empty() {
        None
    } else if let Some(reason) = &result.nodes_unavailable_reason {
        Some(reason.clone())
    } else if input.include_nodes {
        Some(NODE_REFS_UNAVAILABLE.to_owned())
    } else {
        Some(NODE_REFS_NOT_REQUESTED.to_owned())
    };
    VisualInteractFact {
        coordinate: record.proof.is_some() && record.hierarchy_executor.is_some(),
        node_unavailable_reason,
        ttl_ms: VISUAL_OBSERVATION_TTL_MS,
    }
}

/// The app in front when the caller observed, for input that names no node. The observation need not
/// come from the executor that delivers the input: a package name means the same to every backend.
fn expected_package(
    observations: &Arc<Mutex<VisualObservationCache>>,
    now_ms: u64,
    observation_id: Option<&UuidV4>,
    second_screen: bool,
) -> Result<Option<String>, ExecutionFailure> {
    let Some(observation_id) = observation_id else {
        return Ok(None);
    };
    let record = pin_observation(observations, observation_id, now_ms)?;
    unpin_record(observations, &record)?;
    if record.second_screen.is_some() != second_screen {
        return Err(verified_failure(DomainError::invalid(OTHER_SCREEN)));
    }
    if record.foreground_package.is_none() && record.hierarchy_executor.is_none() {
        return Err(controls_unread());
    }
    record
        .foreground_package
        .map(Some)
        .ok_or_else(|| verified_failure(visual_stale(STALE_NO_WINDOW)))
}

fn require_observation_executor(
    record: &VisualObservationRecord,
    execution: &AdmittedExecution,
) -> Result<(), ExecutionFailure> {
    if record.hierarchy_executor.is_none() {
        return Err(controls_unread());
    }
    if record.hierarchy_executor.as_ref() != Some(&execution.executor) {
        return Err(verified_failure(stale_reference()));
    }
    Ok(())
}

/// The App edition hosts the second screen through Shizuku, the root edition by itself. One that is
/// still connecting is answered with an error, because using the main screen meanwhile would
/// surprise the user.
fn second_screen_offered(capability: &CapabilitySnapshot) -> bool {
    let backend = match capability.context.host {
        RuntimeHost::ApkRuntime => capability.resolver_facts.shizuku,
        RuntimeHost::MagiskBackend => capability.resolver_facts.magisk_native,
    };
    backend != CapabilityState::Unavailable
}

pub(crate) fn is_for_second_screen<P, A, E, C, H>(
    core: &RuntimeCore<P, A, E, C, H>,
    capability: &CapabilitySnapshot,
    call: &VisualCall,
) -> Result<bool, DomainError>
where
    P: PersistencePort + 'static,
    A: ArtifactPort + Clone + 'static,
    E: ExecutionPort + FilesystemPreflightPort + 'static,
    C: CapabilityPort + 'static,
    H: HostControlPort + 'static,
{
    core.execution_port()
        .is_for_second_screen(call, second_screen_offered(capability))
}

/// Whether an app that `screen` asks for opens on the second screen.
pub(crate) fn works_on_second_screen<P, A, E, C, H>(
    core: &RuntimeCore<P, A, E, C, H>,
    capability: &CapabilitySnapshot,
    screen: Option<VisualScreen>,
) -> Result<bool, DomainError>
where
    P: PersistencePort + 'static,
    A: ArtifactPort + Clone + 'static,
    E: ExecutionPort + FilesystemPreflightPort + 'static,
    C: CapabilityPort + 'static,
    H: HostControlPort + 'static,
{
    is_for_second_screen(
        core,
        capability,
        &VisualCall::Observe(VisualObserveInput {
            include_image: false,
            include_nodes: false,
            max_nodes: 1,
            include_layout: false,
            screen,
        }),
    )
}

/// Serves a visual call. One that wants the screen back gets it with a refusal too when the screen
/// had changed, so its caller need not spend another call on looking.
pub(crate) async fn handle_visual_public<P, A, E, C, H>(
    core: &RuntimeCore<P, A, E, C, H>,
    request: PublicCall,
    call: VisualCall,
) -> Result<serde_json::Value, crate::ToolFailure>
where
    P: PersistencePort + 'static,
    A: ArtifactPort + Clone + 'static,
    E: ExecutionPort + FilesystemPreflightPort + 'static,
    C: CapabilityPort + 'static,
    H: HostControlPort + 'static,
{
    if !wants_screen_back(&call) {
        return serve_visual(core, request, call).await;
    }
    // Asked while the references are still known; the call itself reports what keeps it from being told.
    let second_screen = core
        .capability_snapshot()
        .and_then(|capability| is_for_second_screen(core, &capability, &call));
    let clock = CallClock::start(request.timestamp.clone(), request.now_ms);
    let caller = request.caller.clone();
    let agent = request.agent.clone();
    let error = match serve_visual(core, request, call).await {
        Err(crate::ToolFailure::Settled(error)) if screen_moved_on(&error) => error,
        outcome => return outcome,
    };
    let Ok(second_screen) = second_screen else {
        return Err(crate::ToolFailure::Settled(error));
    };
    let look = PublicPayload::Visual {
        call: VisualCall::Observe(screen_back(second_screen)),
    };
    let payload_sha256 = contract::canonical_payload_sha256(&look);
    let PublicPayload::Visual { call: look } = look else {
        unreachable!("built as a visual call above");
    };
    let (timestamp, now_ms) = clock.now();
    let seen = serve_visual(
        core,
        PublicCall {
            request_id: new_uuid()?,
            caller,
            agent,
            payload_sha256,
            timestamp,
            now_ms,
        },
        look,
    )
    .await;
    // The refusal stands whatever became of the look, and a look that shows no control is no help.
    Err(
        match seen.map(serde_json::from_value::<VisualObserveResult>) {
            Ok(Ok(observation))
                if observation
                    .nodes
                    .as_ref()
                    .is_some_and(|nodes| !nodes.is_empty()) =>
            {
                crate::ToolFailure::ScreenMovedOn {
                    error,
                    observation: Box::new(observation),
                }
            }
            _ => crate::ToolFailure::Settled(error),
        },
    )
}

async fn serve_visual<P, A, E, C, H>(
    core: &RuntimeCore<P, A, E, C, H>,
    request: PublicCall,
    call: VisualCall,
) -> Result<serde_json::Value, crate::ToolFailure>
where
    P: PersistencePort + 'static,
    A: ArtifactPort + Clone + 'static,
    E: ExecutionPort + FilesystemPreflightPort + 'static,
    C: CapabilityPort + 'static,
    H: HostControlPort + 'static,
{
    validate_visual_input(&call)?;
    let mut capability = core.capability_snapshot()?;
    let mut second_screen = is_for_second_screen(core, &capability, &call)?;
    let asked = Instant::now();
    while !second_screen && waits_for_reader(&capability, &call) {
        if asked.elapsed() >= READER_PATIENCE {
            if matches!(call, VisualCall::Observe(_)) {
                break;
            }
            return Err(screen_reader_busy().into());
        }
        tokio::time::sleep(READER_RETRY).await;
        crate::user_stop::still_wanted(core, request.caller.as_deref())?;
        capability = core.capability_snapshot()?;
        second_screen = is_for_second_screen(core, &capability, &call)?;
    }
    let (image_source, hierarchy_source) = match &call {
        VisualCall::Observe(input) if !second_screen => (
            input
                .include_image
                .then(|| VisualSourceAdmission::resolve(&capability, VisualRoute::Image)),
            Some(VisualSourceAdmission::resolve(
                &capability,
                VisualRoute::Hierarchy,
            )),
        ),
        _ if !second_screen && (wants_screen_back(&call) || reads_the_screen(&call)) => (
            None,
            Some(VisualSourceAdmission::resolve(
                &capability,
                VisualRoute::Hierarchy,
            )),
        ),
        _ => (None, None),
    };
    let path_source_executor = match &call {
        VisualCall::View(VisualViewInput {
            source: VisualSource::Path { path },
            ..
        }) => {
            let source_call = FilesystemCall::Inspect(FilesystemInspectInput {
                target: FileTarget {
                    target_type: FileTargetType::Path,
                    value: path.clone(),
                },
                recursive: false,
                max_depth: 1,
                max_entries: 200,
            });
            Some(
                resolve_filesystem_executor(&capability, core.execution_port(), &source_call)?
                    .map(|executor| ExecutorRecord::from(&executor))
                    .ok_or_else(|| {
                        DomainError::new(
                            ErrorCode::Unsupported,
                            "visual path source has no filesystem executor",
                        )
                    })?,
            )
        }
        _ => None,
    };
    let operation = format!("visual.{}", visual_action(&call));
    let route = ExecutorRequest::Visual(visual_executor_request(&call, second_screen));
    let payload = ExecutionPayload::VisualCall(VisualExecutionEnvelope {
        call,
        admitted_at: request.timestamp.clone(),
        admitted_at_ms: request.now_ms,
        image_source,
        hierarchy_source,
        path_source_executor,
        second_screen,
        agent: request.agent.clone(),
        caller: request.caller.clone(),
    });
    request.run(core, operation, route, payload).await
}

fn visual_executor_request(call: &VisualCall, second_screen: bool) -> VisualRoute {
    if second_screen {
        return VisualRoute::SecondScreen;
    }
    match call {
        VisualCall::SecondScreen(_) => VisualRoute::SecondScreen,
        VisualCall::Observe(_) | VisualCall::Lease(_) => VisualRoute::Display,
        VisualCall::View(_) => VisualRoute::Transform,
        VisualCall::Interact(input) => interaction_route(input, false),
        VisualCall::ReadList(_) => VisualRoute::CoordinateInput,
        VisualCall::Sequence(input) => input
            .steps
            .first()
            .map_or(VisualRoute::Display, |step| step_route(step, false)),
    }
}

/// A label is found on the screen first and then pressed where it is.
fn step_route(step: &VisualSequenceStep, second_screen: bool) -> VisualRoute {
    match step {
        VisualSequenceStep::Interact(input) => interaction_route(input, second_screen),
        VisualSequenceStep::Label(_) if second_screen => VisualRoute::SecondScreen,
        VisualSequenceStep::Label(_) => VisualRoute::CoordinateInput,
    }
}

fn interaction_route(input: &VisualInteractInput, second_screen: bool) -> VisualRoute {
    if second_screen {
        return VisualRoute::SecondScreen;
    }
    match (touch_place(input), input) {
        (Some(TouchPlace::Node(_)), _)
        | (
            None,
            VisualInteractInput::Text {
                node_ref: Some(_), ..
            },
        ) => VisualRoute::AccessibilityNode,
        (Some(TouchPlace::Observation(_)), _) => VisualRoute::CoordinateInput,
        (None, VisualInteractInput::Key { .. }) => VisualRoute::KeyInput,
        (None, _) => VisualRoute::FocusedText,
    }
}

/// Whether a call returns the screen it leads to.
fn wants_screen_back(call: &VisualCall) -> bool {
    match call {
        VisualCall::Interact(input) => input.observe(),
        VisualCall::Sequence(input) => input.observe,
        VisualCall::SecondScreen(input) => {
            matches!(input, contract::VisualSecondScreenInput::Open { .. })
        }
        _ => false,
    }
}

/// The observation such a call returns.
fn screen_back(second_screen: bool) -> VisualObserveInput {
    VisualObserveInput {
        include_image: false,
        include_nodes: true,
        include_layout: false,
        max_nodes: INTERACT_OBSERVE_NODES,
        screen: Some(if second_screen {
            VisualScreen::Second
        } else {
            VisualScreen::Main
        }),
    }
}

/// Whether the call was refused because the screen is no longer the one its references are from. A
/// lease that ended says nothing about the screen.
fn screen_moved_on(error: &PublicError) -> bool {
    error.code == ErrorCode::StaleReference
        && error
            .details
            .as_ref()
            .and_then(|details| details.get("reason"))
            != Some(&ErrorDetailValue::String(STALE_LEASE.reason.to_owned()))
}

/// Whether a call finds its own way on the screen, so it reads the screen as it goes.
fn reads_the_screen(call: &VisualCall) -> bool {
    match call {
        VisualCall::Sequence(input) => input
            .steps
            .iter()
            .any(|step| matches!(step, VisualSequenceStep::Label(_))),
        VisualCall::ReadList(_) => true,
        _ => false,
    }
}

fn visual_action(call: &VisualCall) -> &'static str {
    match call {
        VisualCall::Observe(_) => "observe",
        VisualCall::View(_) => "view",
        VisualCall::Interact(_) => "interact",
        VisualCall::Sequence(_) => "sequence",
        VisualCall::ReadList(_) => "read_list",
        VisualCall::Lease(_) => "lease",
        VisualCall::SecondScreen(_) => "second_screen",
    }
}

fn visual_interaction_operation(input: &VisualInteractInput) -> &'static str {
    match input {
        VisualInteractInput::Tap { .. } => "tap",
        VisualInteractInput::LongPress { .. } => "long_press",
        VisualInteractInput::MultiTap { .. } => "multi_tap",
        VisualInteractInput::Swipe { .. } => "swipe",
        VisualInteractInput::Drag { .. } => "drag",
        VisualInteractInput::Pinch { .. } => "pinch",
        VisualInteractInput::Rotate { .. } => "rotate",
        VisualInteractInput::Text { .. } => "text",
        VisualInteractInput::Key { .. } => "key",
    }
}

fn executor_is_current(
    current: &CapabilitySnapshot,
    execution: &AdmittedExecution,
    route: VisualRoute,
) -> bool {
    crate::resolve_execution(current, ExecutorRequest::Visual(route))
        .map(|executor| ExecutorRecord::from(&executor) == execution.executor)
        .unwrap_or(false)
}

fn source_is_current(
    current: &CapabilitySnapshot,
    executor: &ExecutorRecord,
    route: VisualRoute,
) -> bool {
    crate::resolve_execution(current, ExecutorRequest::Visual(route))
        .map(|value| ExecutorRecord::from(&value) == *executor)
        .unwrap_or(false)
}

fn execution_for_source(
    execution: &AdmittedExecution,
    executor: &ExecutorRecord,
) -> AdmittedExecution {
    AdmittedExecution {
        execution_id: execution.execution_id.clone(),
        task_id: execution.task_id.clone(),
        executor: executor.clone(),
        payload: execution.payload.clone(),
    }
}

fn validate_visual_input(call: &VisualCall) -> Result<(), DomainError> {
    match call {
        VisualCall::Observe(input)
            if input.include_nodes && !(1..=VISUAL_MAX_NODES).contains(&input.max_nodes) =>
        {
            Err(DomainError::invalid("visual max_nodes is out of bounds"))
        }
        VisualCall::View(VisualViewInput {
            region: Some(region),
            ..
        }) if region.width == 0 || region.height == 0 => Err(DomainError::invalid(
            "visual region dimensions must be positive",
        )),
        VisualCall::Interact(input) => validate_interaction(input),
        VisualCall::ReadList(input) if !(1..=30).contains(&input.max_pages) => Err(
            DomainError::invalid("visual read_list max_pages is out of bounds"),
        ),
        VisualCall::Sequence(input) => input.steps.iter().try_for_each(|step| match step {
            VisualSequenceStep::Interact(input) => validate_interaction(input),
            VisualSequenceStep::Label(_) => Ok(()),
        }),
        VisualCall::SecondScreen(contract::VisualSecondScreenInput::HandOver {
            message: Some(message),
            ..
        }) if message.trim().is_empty() || message.chars().count() > HAND_OVER_MESSAGE_CHARS => {
            Err(DomainError::invalid(
                "hand_over message must have 1 to 120 characters",
            ))
        }
        _ => Ok(()),
    }
}

fn validate_interaction(input: &VisualInteractInput) -> Result<(), DomainError> {
    match input {
        VisualInteractInput::Text { text, .. } if text.len() > VISUAL_MAX_TEXT_BYTES => {
            Err(DomainError::invalid("visual text is out of bounds"))
        }
        _ => domain::validate_gesture(input),
    }
}

fn validate_display(snapshot: &VisualDisplaySnapshot) -> Result<(), DomainError> {
    if snapshot.display_generation == 0
        || snapshot.display.width == 0
        || snapshot.display.height == 0
        || snapshot.display.width > 16_384
        || snapshot.display.height > 16_384
        || !matches!(snapshot.display.rotation, 0 | 90 | 180 | 270)
        || snapshot.display.density_dpi == Some(0)
    {
        return Err(DomainError::new(
            ErrorCode::IoError,
            "visual display snapshot is invalid",
        ));
    }
    Ok(())
}

fn validate_hierarchy(
    hierarchy: &VisualHierarchySnapshot,
    admitted: &VisualDisplaySnapshot,
    provider: crate::ProviderToken,
) -> Result<(), DomainError> {
    validate_display(&hierarchy.display)?;
    if hierarchy.display != *admitted {
        return Err(DomainError::new(
            ErrorCode::StaleAuthority,
            "visual hierarchy display changed",
        ));
    }
    if hierarchy.nodes.len() > VISUAL_MAX_NODES as usize {
        return Err(DomainError::new(
            ErrorCode::ResourceLimit,
            "visual hierarchy exceeds its bound",
        ));
    }
    if let Some(foreground) = &hierarchy.foreground {
        for value in [&foreground.package, &foreground.activity]
            .into_iter()
            .flatten()
        {
            if value.len() > 512 {
                return Err(DomainError::new(
                    ErrorCode::IoError,
                    "visual foreground fact is invalid",
                ));
            }
        }
    }
    let mut refs = BTreeSet::new();
    for node in &hierarchy.nodes {
        validate_node(node)?;
        if let Some(node_ref) = &node.node_ref
            && (provider != crate::ProviderToken::Accessibility
                || node_ref.is_empty()
                || node_ref.len() > 4_096
                || !refs.insert(node_ref))
        {
            return Err(DomainError::new(
                ErrorCode::IoError,
                "visual node reference is invalid",
            ));
        }
    }
    match (&hierarchy.proof, provider) {
        (
            VisualSceneProof::Accessibility {
                component_generation,
                scene_revision,
                hierarchy_sha256,
                ..
            },
            crate::ProviderToken::Accessibility,
        ) if *component_generation > 0 && *scene_revision > 0 && valid_sha256(hierarchy_sha256) => {
        }
        (
            VisualSceneProof::Privileged { hierarchy_sha256 },
            crate::ProviderToken::Shizuku | crate::ProviderToken::MagiskNative,
        ) if valid_sha256(hierarchy_sha256) && refs.is_empty() => {}
        _ => {
            return Err(DomainError::new(
                ErrorCode::IoError,
                "visual hierarchy proof is invalid",
            ));
        }
    }
    Ok(())
}

fn validate_node(node: &VisualNode) -> Result<(), DomainError> {
    for value in [
        &node.text,
        &node.content_description,
        &node.resource_id,
        &node.class_name,
        &node.package_name,
    ]
    .into_iter()
    .flatten()
    {
        if value.len() > VISUAL_MAX_NODE_TEXT_BYTES {
            return Err(DomainError::new(
                ErrorCode::IoError,
                "visual node text is invalid",
            ));
        }
    }
    Ok(())
}

fn validate_captured_image(
    image: &VisualEncodedImage,
    admitted: &VisualDisplaySnapshot,
) -> Result<(), DomainError> {
    if image.captured_display.as_ref() != Some(admitted)
        || image.width != admitted.display.width
        || image.height != admitted.display.height
    {
        return Err(DomainError::new(
            ErrorCode::StaleAuthority,
            "visual image display changed",
        ));
    }
    validate_encoded_image(image)
}

fn validate_transformed_image(image: &VisualEncodedImage) -> Result<(), DomainError> {
    if image.captured_display.is_some()
        || image.width == 0
        || image.height == 0
        || image.width > 16_384
        || image.height > 16_384
    {
        return Err(DomainError::new(
            ErrorCode::IoError,
            "visual transform result is invalid",
        ));
    }
    validate_encoded_image(image)
}

fn validate_encoded_image(image: &VisualEncodedImage) -> Result<(), DomainError> {
    if image.bytes.is_empty() || image.bytes.len() > VISUAL_MAX_IMAGE_BYTES {
        return Err(DomainError::new(
            ErrorCode::ResourceLimit,
            "visual image exceeds its bound",
        ));
    }
    let valid = match image.format {
        ImageFormat::Png => image.bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        ImageFormat::Heic => image.bytes.len() >= 12 && &image.bytes[4..8] == b"ftyp",
        ImageFormat::Jpeg => {
            image.bytes.starts_with(&[0xff, 0xd8]) && image.bytes.ends_with(&[0xff, 0xd9])
        }
    };
    if !valid {
        return Err(DomainError::new(
            ErrorCode::IoError,
            "visual image bytes do not match their format",
        ));
    }
    Ok(())
}

pub(crate) fn validate_point(display: &DisplayGeometry, x: u32, y: u32) -> Result<(), DomainError> {
    if x >= display.width || y >= display.height {
        return Err(DomainError::invalid(
            "visual coordinate lies outside the observation",
        ));
    }
    Ok(())
}

const fn image_mime(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Heic => "image/heic",
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::Png => "image/png",
    }
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn error_code_token(code: ErrorCode) -> String {
    serde_json::to_value(code)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| "INTERNAL_ERROR".to_owned())
}

fn stale_reference() -> DomainError {
    visual_stale(STALE_EXPIRED)
}

fn verified_failure(error: DomainError) -> ExecutionFailure {
    ExecutionFailure {
        error,
        cleanup_verified: true,
    }
}

fn internal_visual_lock() -> ExecutionFailure {
    verified_failure(DomainError::new(
        ErrorCode::InternalError,
        "visual observation lock failed",
    ))
}

/// Parses the bounded `uiautomator dump` vocabulary without turning XML attributes into
/// actionable identity. Unknown attributes are ignored; malformed XML/attributes fail the
/// entire hierarchy part so a partial tree is never published as complete truth.
pub fn parse_privileged_hierarchy(
    xml: &[u8],
    max_nodes: u32,
    display: VisualDisplaySnapshot,
) -> Result<VisualHierarchySnapshot, DomainError> {
    if xml.is_empty() || xml.len() > 8 * 1_024 * 1_024 {
        return Err(DomainError::new(
            ErrorCode::ResourceLimit,
            "privileged hierarchy exceeds its bound",
        ));
    }
    if !(1..=VISUAL_MAX_NODES).contains(&max_nodes) {
        return Err(DomainError::invalid("visual max_nodes is out of bounds"));
    }
    let text = std::str::from_utf8(xml)
        .map_err(|_| DomainError::new(ErrorCode::IoError, "privileged hierarchy is not UTF-8"))?;
    if text.contains("<!DOCTYPE")
        || text.contains("<!ENTITY")
        || !text.contains("<hierarchy")
        || !text.contains("</hierarchy>")
    {
        return Err(DomainError::new(
            ErrorCode::IoError,
            "privileged hierarchy document is invalid",
        ));
    }
    validate_privileged_xml_structure(text)?;
    let mut cursor = 0;
    let mut nodes = Vec::new();
    let mut node_count = 0usize;
    while let Some(relative) = text[cursor..].find("<node") {
        let start = cursor + relative;
        let boundary = text.as_bytes().get(start + 5).copied();
        if !boundary.is_some_and(|byte| byte.is_ascii_whitespace() || byte == b'/' || byte == b'>')
        {
            cursor = start + 5;
            continue;
        }
        let end = xml_tag_end(text, start + 5)?;
        let attributes = parse_xml_attributes(&text[start + 5..end])?;
        let node = privileged_node(&attributes)?;
        node_count = node_count.checked_add(1).ok_or_else(|| {
            DomainError::new(
                ErrorCode::ResourceLimit,
                "privileged hierarchy node overflow",
            )
        })?;
        if nodes.len() < max_nodes as usize {
            nodes.push(node);
        }
        cursor = end + 1;
    }
    if node_count == 0 || text.matches("</node>").count() > node_count {
        return Err(DomainError::new(
            ErrorCode::IoError,
            "privileged hierarchy has invalid node structure",
        ));
    }
    let foreground = nodes
        .iter()
        .find_map(|node| node.package_name.clone())
        .map(|package| ForegroundFact {
            package: Some(package),
            activity: None,
        });
    Ok(VisualHierarchySnapshot {
        display,
        foreground,
        nodes,
        truncated: node_count > max_nodes as usize,
        proof: VisualSceneProof::Privileged {
            hierarchy_sha256: Sha256::digest(xml)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        },
    })
}

fn validate_privileged_xml_structure(text: &str) -> Result<(), DomainError> {
    let mut cursor = 0usize;
    let mut stack: Vec<&str> = Vec::new();
    let mut root_seen = false;
    let mut declaration_seen = false;
    while cursor < text.len() {
        let Some(relative) = text[cursor..].find('<') else {
            if !text[cursor..].trim().is_empty() {
                return Err(invalid_xml_structure());
            }
            break;
        };
        let start = cursor + relative;
        if !text[cursor..start].trim().is_empty() {
            return Err(invalid_xml_structure());
        }
        if text[start..].starts_with("<?xml") {
            if declaration_seen || root_seen || !stack.is_empty() {
                return Err(invalid_xml_structure());
            }
            let end = text[start + 5..]
                .find("?>")
                .map(|relative| start + 5 + relative + 2)
                .ok_or_else(invalid_xml_structure)?;
            declaration_seen = true;
            cursor = end;
            continue;
        }
        if text[start..].starts_with("<!") || text[start..].starts_with("<?") {
            return Err(invalid_xml_structure());
        }
        let end = xml_tag_end(text, start + 1)?;
        let raw = text[start + 1..end].trim();
        if let Some(closing) = raw.strip_prefix('/') {
            let name = closing.trim();
            if name.contains(char::is_whitespace) || stack.pop() != Some(name) {
                return Err(invalid_xml_structure());
            }
        } else {
            let self_closing = raw.ends_with('/');
            let body = raw.strip_suffix('/').unwrap_or(raw).trim_end();
            let name_end = body.find(char::is_whitespace).unwrap_or(body.len());
            let name = &body[..name_end];
            parse_xml_attributes(&body[name_end..])?;
            match name {
                "hierarchy" if !root_seen && stack.is_empty() => root_seen = true,
                "node" if stack.first() == Some(&"hierarchy") => {}
                _ => return Err(invalid_xml_structure()),
            }
            if !self_closing {
                stack.push(name);
            } else if name == "hierarchy" {
                return Err(invalid_xml_structure());
            }
        }
        cursor = end + 1;
    }
    if !root_seen || !stack.is_empty() {
        return Err(invalid_xml_structure());
    }
    Ok(())
}

fn invalid_xml_structure() -> DomainError {
    DomainError::new(
        ErrorCode::IoError,
        "privileged hierarchy has invalid XML structure",
    )
}

fn xml_tag_end(text: &str, mut cursor: usize) -> Result<usize, DomainError> {
    let bytes = text.as_bytes();
    let mut quote = None;
    while let Some(&byte) = bytes.get(cursor) {
        match (quote, byte) {
            (None, b'\'' | b'"') => quote = Some(byte),
            (Some(open), close) if open == close => quote = None,
            (None, b'>') => return Ok(cursor),
            _ => {}
        }
        cursor += 1;
    }
    Err(DomainError::new(
        ErrorCode::IoError,
        "privileged hierarchy has an unterminated node",
    ))
}

fn parse_xml_attributes(value: &str) -> Result<BTreeMap<String, String>, DomainError> {
    let bytes = value.as_bytes();
    let mut cursor = 0;
    let mut attributes = BTreeMap::new();
    while cursor < bytes.len() {
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] == b'/' {
            break;
        }
        let key_start = cursor;
        while bytes
            .get(cursor)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':'))
        {
            cursor += 1;
        }
        if cursor == key_start {
            return Err(invalid_xml_attribute());
        }
        let key = &value[key_start..cursor];
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'=') {
            return Err(invalid_xml_attribute());
        }
        cursor += 1;
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        let quote = *bytes.get(cursor).ok_or_else(invalid_xml_attribute)?;
        if !matches!(quote, b'\'' | b'"') {
            return Err(invalid_xml_attribute());
        }
        cursor += 1;
        let value_start = cursor;
        while bytes.get(cursor).is_some_and(|byte| *byte != quote) {
            if bytes[cursor] == b'<' {
                return Err(invalid_xml_attribute());
            }
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&quote) {
            return Err(invalid_xml_attribute());
        }
        let decoded = decode_xml_attribute(&value[value_start..cursor])?;
        if attributes.insert(key.to_owned(), decoded).is_some() {
            return Err(invalid_xml_attribute());
        }
        cursor += 1;
    }
    Ok(attributes)
}

fn decode_xml_attribute(value: &str) -> Result<String, DomainError> {
    let mut decoded = String::with_capacity(value.len());
    let mut cursor = 0;
    while let Some(relative) = value[cursor..].find('&') {
        let start = cursor + relative;
        decoded.push_str(&value[cursor..start]);
        let end = value[start..]
            .find(';')
            .map(|relative| start + relative)
            .ok_or_else(invalid_xml_attribute)?;
        let entity = &value[start + 1..end];
        let character = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            numeric if numeric.starts_with("#x") => u32::from_str_radix(&numeric[2..], 16)
                .ok()
                .and_then(char::from_u32)
                .ok_or_else(invalid_xml_attribute)?,
            numeric if numeric.starts_with('#') => numeric[1..]
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .ok_or_else(invalid_xml_attribute)?,
            _ => return Err(invalid_xml_attribute()),
        };
        decoded.push(character);
        cursor = end + 1;
    }
    decoded.push_str(&value[cursor..]);
    Ok(decoded)
}

fn privileged_node(attributes: &BTreeMap<String, String>) -> Result<VisualNode, DomainError> {
    let bounds = attributes
        .get("bounds")
        .ok_or_else(invalid_xml_attribute)
        .and_then(|value| parse_bounds(value))?;
    Ok(VisualNode {
        node_ref: None,
        text: optional_nonempty(attributes, "text"),
        content_description: optional_nonempty(attributes, "content-desc"),
        resource_id: optional_nonempty(attributes, "resource-id"),
        class_name: optional_nonempty(attributes, "class"),
        package_name: optional_nonempty(attributes, "package"),
        bounds,
        checkable: optional_bool(attributes, "checkable")?,
        checked: optional_bool(attributes, "checked")?,
        clickable: optional_bool(attributes, "clickable")?,
        enabled: optional_bool(attributes, "enabled")?,
        focusable: optional_bool(attributes, "focusable")?,
        focused: optional_bool(attributes, "focused")?,
        scrollable: optional_bool(attributes, "scrollable")?,
        long_clickable: optional_bool(attributes, "long-clickable")?,
        password: optional_bool(attributes, "password")?,
        selected: optional_bool(attributes, "selected")?,
        editable: None,
    })
}

fn optional_nonempty(attributes: &BTreeMap<String, String>, key: &str) -> Option<String> {
    attributes
        .get(key)
        .filter(|value| !value.is_empty())
        .cloned()
}

fn optional_bool(
    attributes: &BTreeMap<String, String>,
    key: &str,
) -> Result<Option<bool>, DomainError> {
    attributes
        .get(key)
        .map(|value| match value.as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(invalid_xml_attribute()),
        })
        .transpose()
}

fn parse_bounds(value: &str) -> Result<contract::NodeBounds, DomainError> {
    let normalized = value
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .ok_or_else(invalid_xml_attribute)?;
    let (first, second) = normalized
        .split_once("][")
        .ok_or_else(invalid_xml_attribute)?;
    let (left, top) = parse_coordinate_pair(first)?;
    let (right, bottom) = parse_coordinate_pair(second)?;
    // An empty rect (right < left or bottom < top) is how Android reports a node with no visible
    // area; it is observed device data, not a malformed attribute.
    Ok(contract::NodeBounds {
        left,
        top,
        right,
        bottom,
    })
}

fn parse_coordinate_pair(value: &str) -> Result<(i32, i32), DomainError> {
    let (first, second) = value.split_once(',').ok_or_else(invalid_xml_attribute)?;
    let first = first.parse().map_err(|_| invalid_xml_attribute())?;
    let second = second.parse().map_err(|_| invalid_xml_attribute())?;
    Ok((first, second))
}

fn invalid_xml_attribute() -> DomainError {
    DomainError::new(
        ErrorCode::IoError,
        "privileged hierarchy attribute is invalid",
    )
}
