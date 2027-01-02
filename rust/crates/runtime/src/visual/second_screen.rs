//! The second screen: a separate display apps run on while the user keeps the main one. References
//! taken from it are only ever used on it, and nothing falls back to the main screen.

use super::*;
use contract::{HandOverThen, VisualSecondScreenInput, VisualSecondScreenResult};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum SecondScreenRequest {
    Open {
        package_name: String,
        borrow: bool,
    },
    Status,
    HandOver {
        then: HandOverThen,
        message: Option<String>,
    },
    Close,
    /// Forget the user's stop: from here on the Runtime holds it.
    TakeStop,
    Observe {
        include_image: bool,
        max_nodes: u32,
        /// Give the screen a moment to stop moving first. The check before input does not: it looks
        /// for one thing, and a page that never rests would hold up every step.
        settle: bool,
    },
    Text {
        #[serde(flatten)]
        place: SecondScreenPlace,
        text: String,
        target: Option<VisualTargetIdentity>,
    },
    #[serde(untagged)]
    Input {
        #[serde(flatten)]
        place: SecondScreenPlace,
        #[serde(flatten)]
        input: ScreenInput,
    },
}

/// A request and the agent it is made for, whose name the user sees beside the picture.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SecondScreenStep {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(flatten)]
    pub request: SecondScreenRequest,
}

/// Where an input was checked. The device refuses it anywhere else, so what another agent, the user
/// or the app itself put in front in between is never touched.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SecondScreenPlace {
    pub generation: u64,
    pub openings: u64,
    pub task_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
}

impl SecondScreenPlace {
    pub(super) fn opening(&self) -> SecondScreenOpening {
        SecondScreenOpening {
            generation: self.generation,
            openings: self.openings,
        }
    }
}

/// One use of the second screen: until an app is opened there again, by any agent, every page it
/// shows came from the same work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SecondScreenOpening {
    generation: u64,
    openings: u64,
}

/// Said once an observation that named no screen had to show the main one.
pub(super) const MISSING: &str = "This is the main screen, which the user is using: what you do here happens in front of them. With Shizuku running and DroidBridge authorized in it, DroidBridge works on a second screen instead and leaves this one alone. Suggest that to the user once, then go on here.";

/// Said once for each second screen, when the user cannot watch it.
const UNWATCHED: &str = "Nothing is wrong, but the user cannot see the small window now, because apps such as Settings hide it. Before your next call, tell them in one line that they can stop you with End (终止对话) in the DroidBridge notification. Then go on without waiting for an answer.";
const UNWATCHED_WITHOUT_NOTICE: &str = "The user cannot see the small window now, because apps such as Settings hide it, and DroidBridge's notifications are off, so they have no way to stop you on the phone. Before your next call, tell them in one line that turning on notifications for DroidBridge in Android settings gives them one. Then go on without waiting for an answer.";

/// What the device answered: JSON facts, and the JPEG picture when one was requested.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SecondScreenReply {
    pub facts: Vec<u8>,
    pub image: Option<Vec<u8>>,
}

#[derive(Debug, serde::Deserialize)]
struct Facts {
    open: bool,
    #[serde(default)]
    refused: Option<String>,
    #[serde(default)]
    stopped_by_user: bool,
    #[serde(default)]
    app: Option<String>,
    #[serde(default)]
    task_id: Option<i64>,
    #[serde(default)]
    borrowed: bool,
    #[serde(default)]
    main_screen_app: Option<String>,
    /// The user has the app.
    #[serde(default)]
    waiting: bool,
    /// Their Done closes the app instead of bringing it back.
    #[serde(default)]
    closes: bool,
    #[serde(default)]
    message_shown: Option<bool>,
    /// Whether the user can see the small window; absent when the phone cannot tell.
    #[serde(default)]
    window_shown: Option<bool>,
    /// Whether they can find the notification that also stops the agent.
    #[serde(default)]
    notice_shown: bool,
    /// The user pressed Done, and no agent has used the app since.
    #[serde(default)]
    returned: bool,
    /// The user pressed Done, and that closed the app.
    #[serde(default)]
    finished_by_user: bool,
    /// The user moved the app to the main screen themselves, which ended the second screen.
    #[serde(default)]
    taken_by_user: bool,
    #[serde(default)]
    generation: u64,
    /// How many times an agent has opened an app on this second screen.
    #[serde(default)]
    openings: u64,
    #[serde(default)]
    display: Option<DisplayGeometry>,
    #[serde(default)]
    foreground: Option<ForegroundFact>,
    #[serde(default)]
    nodes: Option<Vec<VisualNode>>,
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    hierarchy_sha256: Option<String>,
    /// Why there is no `hierarchy_sha256`, when the phone can tell.
    #[serde(default)]
    nodes_refused: Option<String>,
    #[serde(default)]
    changed: Option<bool>,
}

impl Facts {
    /// The page in front, as an input has to name it.
    fn place(&self) -> Result<SecondScreenPlace, ExecutionFailure> {
        Ok(SecondScreenPlace {
            generation: self.generation,
            openings: self.openings,
            task_id: self.task_id.ok_or_else(invalid_reply)?,
            activity: self
                .foreground
                .as_ref()
                .and_then(|foreground| foreground.activity.clone()),
        })
    }

    fn unread(&self) -> ExecutionFailure {
        match self.nodes_refused.as_deref() {
            Some(READER_BUSY) => refusal(READER_BUSY),
            _ => controls_unread(),
        }
    }
}

struct Refusal {
    token: &'static str,
    code: ErrorCode,
    reason: &'static str,
    /// What the agent should do about it.
    guidance: &'static str,
}

const STOPPED_BY_USER: &str = "STOPPED_BY_USER";
const WAIT_OVER: &str = "WAIT_OVER";
const READER_BUSY: &str = "READER_BUSY";
const OTHER_APP: &str = "OTHER_APP";
pub(super) const TARGET_CHANGED: &str = "second screen target changed";
const NOT_SUPPORTED: &str = "this phone has no usable second screen";

const REFUSALS: &[Refusal] = &[
    Refusal {
        token: "PHONE_SCREEN_OFF",
        code: ErrorCode::CapabilityUnavailable,
        reason: "second screen is paused while the phone is asleep",
        guidance: "The phone's screen is off, so the second screen is paused and nothing was done. Its app is kept. Tell the user, and continue once they have turned the screen on; do not wake the phone for this yourself.",
    },
    Refusal {
        token: "NOT_OPEN",
        code: ErrorCode::NotFound,
        reason: "second screen is not open",
        guidance: "No app is open on the second screen, where you work by default; one left unused for 2 minutes closes by itself. Open one with android launch, or observe the user's own screen with screen=\"main\".",
    },
    Refusal {
        token: STOPPED_BY_USER,
        code: ErrorCode::PermissionDenied,
        reason: crate::user_stop::STOPPED,
        guidance: "The user has stopped you on the phone. End your turn and make no more tool calls. Nothing has to be changed on the phone: once they write to you again, you may continue.",
    },
    Refusal {
        token: "WITH_USER",
        code: ErrorCode::CapabilityUnavailable,
        reason: "the user has the second screen's app",
        guidance: "The user has the app on the main screen and is acting there. Wait for them with visual second_screen, operation wait; the app comes back here when they press Done.",
    },
    Refusal {
        token: "TAKEN_BY_USER",
        code: ErrorCode::CapabilityUnavailable,
        reason: "the user took the app to the main screen",
        guidance: TAKEN,
    },
    Refusal {
        token: WAIT_OVER,
        code: ErrorCode::CapabilityUnavailable,
        reason: "the user has not finished with the app",
        guidance: "The user still has the app and waiting is over, so do not call wait again now. If they have just written that they are done, take the app back with visual second_screen, operation open, its package_name and borrow=true. Otherwise end your turn: tell them what to do, to press Done (操作完成) in the small window, and then to write to you here.",
    },
    Refusal {
        token: "NO_APP",
        code: ErrorCode::NotFound,
        reason: "second screen shows no app",
        guidance: "The app is no longer on the second screen: it closed itself, or the user closed it. Open it again with android launch if the task still needs it, or use close if it is finished.",
    },
    Refusal {
        token: "APP_IN_USE",
        code: ErrorCode::PermissionDenied,
        reason: "app is in use on the main screen",
        guidance: "The user has this app in front on the main screen, and opening it on the second screen would take it away from them. If you only need to read it, observe with screen=\"main\"; otherwise ask them to leave it first.",
    },
    Refusal {
        token: "APP_NOT_FOUND",
        code: ErrorCode::NotFound,
        reason: "app is not installed or cannot be opened",
        guidance: "No app with that package name, or with that name under its icon, can be opened. Use the name the phone shows, in the phone's language, or find the package name with android package list.",
    },
    Refusal {
        token: "APP_NAME_SHARED",
        code: ErrorCode::InvalidArgument,
        reason: "several apps have that name",
        guidance: "Several apps on this phone have that name, so none was opened. Find the package name of the right one with android package list and inspect, and ask the user if it stays unclear.",
    },
    Refusal {
        token: "LAUNCH_FAILED",
        code: ErrorCode::ExecutionFailed,
        reason: "app did not open on the second screen",
        guidance: "The app did not appear on the second screen; some apps refuse to run there. Do not open it on the main screen yourself; tell the user and let them decide.",
    },
    Refusal {
        token: "MOVE_FAILED",
        code: ErrorCode::ExecutionFailed,
        reason: "app did not move between the screens",
        guidance: "Android did not move the app and it is where it was. Try once more; if that fails too, tell the user.",
    },
    Refusal {
        token: "NOT_SUPPORTED",
        code: ErrorCode::Unsupported,
        reason: NOT_SUPPORTED,
        guidance: "This phone's Android version cannot keep a second screen from taking the user's keyboard, so it has none. Repeat the call: from now on it uses the main screen. Tell the user you are working on the screen in front of them.",
    },
    Refusal {
        token: "WINDOW_NOT_ALLOWED",
        code: ErrorCode::PermissionDenied,
        reason: "second screen window is not allowed",
        guidance: "The user must be able to watch and stop the second screen in a floating window. Ask them to allow DroidBridge to display over other apps in Android settings, then open it again.",
    },
    Refusal {
        token: "SCREEN_REPLACED",
        code: ErrorCode::StaleReference,
        reason: "second screen was reopened",
        guidance: "The second screen was closed and opened again after that observation. Observe it again and use the new references.",
    },
    Refusal {
        token: OTHER_APP,
        code: ErrorCode::StaleReference,
        reason: "another app was opened on the second screen",
        guidance: "Since that observation an app was opened on the second screen, perhaps by another agent, so this label was not looked for. Observe again to see whose app it shows. Agents that share this phone take turns with visual lease.",
    },
    Refusal {
        token: "TARGET_CHANGED",
        code: ErrorCode::StaleReference,
        reason: TARGET_CHANGED,
        guidance: "The target changed after that observation. Observe again with the same screen and act on the new references.",
    },
    Refusal {
        token: "NO_EDITOR",
        code: ErrorCode::CapabilityUnavailable,
        reason: "second screen has no focused editor",
        guidance: "No editor has input focus on the second screen. Tap the input field there, or send the text with the field's node_ref.",
    },
    Refusal {
        token: "NOT_EDITABLE",
        code: ErrorCode::Unsupported,
        reason: "second screen control does not accept text",
        guidance: "That control does not accept text. Tap it to open its editor, observe the second screen again, then send the text.",
    },
    Refusal {
        token: "INPUT_REFUSED",
        code: ErrorCode::ExecutionFailed,
        reason: "second screen did not accept the input",
        guidance: "Android refused the input on the second screen and nothing was done. Observe the second screen again before retrying.",
    },
    Refusal {
        token: "SCREEN_LOST",
        code: ErrorCode::IoError,
        reason: "the second screen ended unexpectedly",
        guidance: "The second screen ended by itself. If the user already had its app open, it may have been closed instead of going back to them: tell them so, then open it again if the task still needs it.",
    },
];

/// What the agent should do about a second screen refusal, found by the reason its error carries.
pub(crate) fn refusal_guidance(reason: &str) -> Option<&'static str> {
    REFUSALS
        .iter()
        .find(|refusal| refusal.reason == reason)
        .map(|refusal| refusal.guidance)
}

const FINISH: &str = "Work there with visual interact, on the references of the observation that came with this, or observe first if there is none. When the user has to do something midway, call visual second_screen, operation hand_over, with then=resume and a message saying what. When you are finished or cannot go on, call visual second_screen, operation close, or operation hand_over with then=keep to leave the app open for them.";
const BORROWED: &str = " The user already had this app open, so this is their own page: change only what the task needs. It goes back to the main screen when you close.";
const WAITING: &str = "Handed over: the user has the app on the main screen and has not pressed Done yet. Call visual second_screen, operation wait, to go on waiting.";
const WAITED: &str = "The user still has the app and has not pressed Done, and waiting is over: do not call wait again now. End your turn: tell them what to do, to press Done (操作完成) in the small window, and then to write to you here, because nothing can wake you by itself. Start with wait when they do.";
const UNSEEN: &str = "Handed over, but the app in front hides floating windows, so the user sees neither your message nor the Done button, and waiting is no use. End your turn now: tell them what to do, that the Done button (操作完成) appears once they leave the app, for example by going to the home screen, and to write to you here after pressing it. Start with wait when they do.";
const LAST_STEP: &str = "Handed over: the user does the last step on the main screen, and their Done ends the second screen: an app you opened closes, one they had open before stays with them. Nothing is left for you there; tell them what to do and end your turn.";
const LAST_STEP_UNSEEN: &str = " The app in front hides floating windows, so the user sees neither your message nor the Done button: tell them here what to do, and that the Done button appears once they leave the app, for example by going to the home screen.";
const KEPT: &str = "Handed over for good: the app is in front of the user and stays open, and the second screen has ended. Nothing was shown to them, so tell them.";
const TAKEN: &str = "The user moved the app to the main screen themselves and has it now, and the second screen has ended. Leave that app to them: do not open it again or act in it on the main screen unless they ask you to. Tell them how far you got; go on only with what needs another app.";
const RETURNED: &str = "The user pressed Done and the app is back on the second screen, yours again. Its page has changed since you last saw it, so observe it before you go on.";
const RETURNED_EMPTY: &str = "The user pressed Done, but the app is no longer open. Open it again if the task still needs it, or use close.";
const LEFT_THERE: &str = "The second screen has ended. This app is still open on the main screen, where the user has it; tell them if they can close it.";
const LEFT: &str = "The user closed the app without pressing Done, so it is unknown whether they did their part. Ask them, or open it again and look.";
const CLOSED: &str = "The user pressed Done and the second screen has ended: an app you opened was closed, one they had open before is with them again. Nothing is left to do.";

const USER_WAIT: Duration = crate::ingress::CALL_WAIT;
/// All calls together wait no longer for one hand-over. The user may be away, and an agent that
/// goes on asking spends its turn on nothing.
const USER_PATIENCE: Duration = Duration::from_secs(180);
const USER_POLL: Duration = Duration::from_millis(500);
const EMPTY: &str =
    "No app is open on the second screen. Open one, or use close if the task is finished.";

/// Whether a call belongs to the second screen: it says so, its reference was taken there, or it
/// observes without naming a screen on a phone that has one. A reference that is not known, because
/// it expired or never was one, tells no screen, so the call is refused.
pub(super) fn addressed_by(
    call: &VisualCall,
    offered: bool,
    cache: &VisualObservationCache,
) -> Result<bool, DomainError> {
    let named = |place: TouchPlace<'_>| match place {
        TouchPlace::Node(node_ref) => cache.node_record(node_ref).map(on_second_screen),
        TouchPlace::Observation(id) => cache.record(id).map(on_second_screen),
    };
    Ok(match call {
        VisualCall::SecondScreen(_) => true,
        VisualCall::Observe(input) => match input.screen {
            Some(screen) => screen == VisualScreen::Second,
            None => offered && !cache.second_screen_unsupported,
        },
        VisualCall::View(_) | VisualCall::Lease(_) => false,
        VisualCall::Interact(input) => named_place(input).map_or(Ok(false), named)?,
        VisualCall::ReadList(input) => named(TouchPlace::Observation(&input.observation_id))?,
        VisualCall::Sequence(input) => {
            let screens = input
                .steps
                .iter()
                .filter_map(step_place)
                .map(named)
                .collect::<Result<Vec<_>, _>>()?;
            if screens.is_empty()
                && matches!(input.steps.first(), Some(VisualSequenceStep::Label(_)))
            {
                return Err(DomainError::invalid(LABEL_NEEDS_APP));
            }
            screens.contains(&true)
        }
    })
}

/// The reference that ties an input to what its caller saw.
fn named_place(input: &VisualInteractInput) -> Option<TouchPlace<'_>> {
    touch_place(input).or(match input {
        VisualInteractInput::Text {
            node_ref: Some(node_ref),
            ..
        } => Some(TouchPlace::Node(node_ref)),
        VisualInteractInput::Text { observation_id, .. }
        | VisualInteractInput::Key { observation_id, .. } => {
            observation_id.as_ref().map(TouchPlace::Observation)
        }
        _ => None,
    })
}

fn step_place(step: &VisualSequenceStep) -> Option<TouchPlace<'_>> {
    match step {
        VisualSequenceStep::Interact(input) => named_place(input),
        VisualSequenceStep::Label(step) => {
            step.observation_id.as_ref().map(TouchPlace::Observation)
        }
    }
}

fn on_second_screen(record: &VisualObservationRecord) -> bool {
    record.second_screen.is_some()
}

/// The app each label of a sequence is meant for: that of its own observation, or of the first
/// reference in the sequence, which all act on one screen.
pub(super) fn label_opening(
    observations: &Arc<Mutex<VisualObservationCache>>,
    now_ms: u64,
    input: &VisualSequenceInput,
    step: &VisualLabelStep,
) -> Result<SecondScreenOpening, ExecutionFailure> {
    let place = match &step.observation_id {
        Some(id) => Some(TouchPlace::Observation(id)),
        None => input.steps.iter().find_map(step_place),
    }
    .ok_or_else(|| verified_failure(DomainError::invalid(LABEL_NEEDS_APP)))?;
    seen_opening(observations, now_ms, place)
}

/// The app that a caller saw, by a reference that is still good.
pub(super) fn seen_opening(
    observations: &Arc<Mutex<VisualObservationCache>>,
    now_ms: u64,
    place: TouchPlace<'_>,
) -> Result<SecondScreenOpening, ExecutionFailure> {
    let cache = observations.lock().map_err(|_| internal_visual_lock())?;
    match place {
        TouchPlace::Node(node_ref) => cache.node_record(node_ref),
        TouchPlace::Observation(id) => cache.record(id),
    }
    .and_then(|record| {
        if record.expired(now_ms) {
            return Err(stale_reference());
        }
        record
            .second_screen
            .ok_or_else(|| DomainError::invalid(OTHER_SCREEN))
    })
    .map_err(verified_failure)
}

/// The app is back, even when the agent did not ask about the hand-over first.
pub(super) fn agent_has_the_app(
    observations: &Arc<Mutex<VisualObservationCache>>,
    now_ms: u64,
) -> Result<(), ExecutionFailure> {
    let mut cache = observations.lock().map_err(|_| internal_visual_lock())?;
    cache.waited_for_user = Duration::ZERO;
    cache.lease_after_hand_over(HandOverState::Returned, now_ms);
    Ok(())
}

fn ask<P: VisualPrimitivePort>(
    primitives: &P,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    request: &SecondScreenRequest,
) -> Result<(Facts, Option<Vec<u8>>), ExecutionFailure> {
    claim.checkpoint().map_err(verified_failure)?;
    let send = |request: &SecondScreenRequest| {
        let step = SecondScreenStep {
            agent: match &execution.payload {
                ExecutionPayload::VisualCall(envelope) => envelope.agent.clone(),
                _ => None,
            },
            request: request.clone(),
        };
        primitives.second_screen(execution, &step, claim)
    };
    let reply = send(request)?;
    let facts: Facts = serde_json::from_slice(&reply.facts).map_err(|_| invalid_reply())?;
    let told = [&facts.refused, &facts.nodes_refused];
    if facts.stopped_by_user
        || told
            .iter()
            .any(|token| token.as_deref() == Some(STOPPED_BY_USER))
    {
        // Kept there, it would stop whoever comes next as well. When it cannot be taken, the
        // next call is told once more.
        let _ = send(&SecondScreenRequest::TakeStop);
        return Err(refusal(STOPPED_BY_USER));
    }
    if let Some(token) = &facts.refused {
        return Err(refusal(token));
    }
    Ok((facts, reply.image))
}

fn refusal(token: &str) -> ExecutionFailure {
    if token == READER_BUSY {
        return verified_failure(screen_reader_busy());
    }
    verified_failure(
        REFUSALS
            .iter()
            .find(|refusal| refusal.token == token)
            .map(|refusal| DomainError::new(refusal.code, refusal.reason))
            .unwrap_or_else(|| DomainError::new(ErrorCode::IoError, "second screen failed")),
    )
}

pub(super) fn other_app() -> ExecutionFailure {
    refusal(OTHER_APP)
}

fn invalid_reply() -> ExecutionFailure {
    verified_failure(DomainError::new(
        ErrorCode::IoError,
        "second screen reply is invalid",
    ))
}

pub(super) async fn execute_second_screen<A: ArtifactPort, P: VisualPrimitivePort>(
    artifacts: &A,
    primitives: &P,
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    envelope: &VisualExecutionEnvelope,
) -> Result<serde_json::Value, ExecutionFailure> {
    let result = match &envelope.call {
        VisualCall::SecondScreen(input) => {
            manage(
                primitives,
                observations,
                execution,
                claim,
                envelope.admitted_at_ms,
                input,
            )
            .await
        }
        VisualCall::Observe(input) => observe(
            artifacts,
            primitives,
            observations,
            execution,
            claim,
            envelope,
            input,
        ),
        VisualCall::Interact(input) => {
            interact(primitives, observations, execution, claim, envelope, input)
        }
        VisualCall::View(_)
        | VisualCall::Lease(_)
        | VisualCall::Sequence(_)
        | VisualCall::ReadList(_) => Err(verified_failure(stale_reference())),
    };
    let works_there = match &envelope.call {
        VisualCall::SecondScreen(input) => matches!(input, VisualSecondScreenInput::Open { .. }),
        _ => true,
    };
    if result.is_ok() && works_there {
        agent_has_the_app(observations, envelope.admitted_at_ms)?;
    }
    if matches!(&result, Err(failure) if failure.error.reason == NOT_SUPPORTED) {
        observations
            .lock()
            .map_err(|_| internal_visual_lock())?
            .second_screen_unsupported = true;
    }
    result
}

async fn manage<P: VisualPrimitivePort>(
    primitives: &P,
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    admitted_at_ms: u64,
    input: &VisualSecondScreenInput,
) -> Result<serde_json::Value, ExecutionFailure> {
    let started = Instant::now();
    let request = match input {
        VisualSecondScreenInput::Open {
            package_name,
            borrow,
        } => SecondScreenRequest::Open {
            package_name: package_name.clone(),
            borrow: *borrow,
        },
        VisualSecondScreenInput::Status {} | VisualSecondScreenInput::Wait {} => {
            SecondScreenRequest::Status
        }
        VisualSecondScreenInput::HandOver { then, message } => SecondScreenRequest::HandOver {
            then: *then,
            message: message.clone(),
        },
        VisualSecondScreenInput::Close {} => SecondScreenRequest::Close,
    };
    let (mut facts, _) = ask(primitives, execution, claim, &request)?;
    let lease_after = |state: HandOverState| {
        let now_ms = admitted_at_ms
            .saturating_add(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
        Ok::<_, ExecutionFailure>(
            observations
                .lock()
                .map_err(|_| internal_visual_lock())?
                .lease_after_hand_over(state, now_ms),
        )
    };
    let asked = facts.waiting;
    if asked {
        lease_after(HandOverState::WithUser)?;
    }
    let mut waited = observations
        .lock()
        .map_err(|_| internal_visual_lock())?
        .waited_for_user;
    if asked && waited >= USER_PATIENCE && matches!(input, VisualSecondScreenInput::Wait {}) {
        return Err(refusal(WAIT_OVER));
    }
    if matches!(
        input,
        VisualSecondScreenInput::HandOver {
            then: HandOverThen::Resume,
            ..
        } | VisualSecondScreenInput::Wait {}
    ) {
        let limit = USER_WAIT.min(USER_PATIENCE.saturating_sub(waited));
        facts = until_done(facts, limit, || {
            ask(primitives, execution, claim, &SecondScreenRequest::Status).map(|(facts, _)| facts)
        })
        .await?;
        // A call that found no use in waiting counts in full, so repeating it ends as well.
        waited += limit;
    }
    if !facts.waiting {
        waited = Duration::ZERO;
    }
    observations
        .lock()
        .map_err(|_| internal_visual_lock())?
        .waited_for_user = waited;
    let handoff = match &facts {
        facts if facts.waiting => Some(HandOverState::WithUser),
        facts if facts.returned => Some(HandOverState::Returned),
        facts if facts.finished_by_user => Some(HandOverState::Closed),
        facts if !facts.open && facts.main_screen_app.is_some() => Some(HandOverState::Kept),
        _ => None,
    };
    let next = match (handoff, facts.open, facts.app.is_some()) {
        (Some(HandOverState::WithUser), ..) if facts.closes => Some(LAST_STEP),
        (Some(HandOverState::WithUser), ..) if facts.message_shown == Some(false) => Some(UNSEEN),
        (Some(HandOverState::WithUser), ..) if waited >= USER_PATIENCE => Some(WAITED),
        (Some(HandOverState::WithUser), ..) => Some(WAITING),
        (Some(HandOverState::Returned), _, true) => Some(RETURNED),
        (Some(HandOverState::Returned), ..) => Some(RETURNED_EMPTY),
        (Some(HandOverState::Closed), ..) => Some(CLOSED),
        (Some(HandOverState::Kept), ..) if matches!(input, VisualSecondScreenInput::Close {}) => {
            Some(LEFT_THERE)
        }
        (Some(HandOverState::Kept), ..) if facts.taken_by_user => Some(TAKEN),
        (Some(HandOverState::Kept), ..) => Some(KEPT),
        (None, true, _) if asked => Some(LEFT),
        (None, true, true) => Some(FINISH),
        (None, true, false) => Some(EMPTY),
        (None, false, _) => None,
    };
    let input_lease = match handoff {
        Some(state) => Some(lease_after(state)?),
        None => None,
    };
    encode(&VisualSecondScreenResult {
        open: facts.open,
        borrowed: facts.app.is_some().then_some(facts.borrowed),
        app: facts.app,
        display: facts.display,
        handoff,
        message_shown: match handoff {
            Some(HandOverState::Kept) => Some(false),
            _ => facts.message_shown.filter(|_| asked || handoff.is_some()),
        },
        input_lease,
        main_screen_app: facts.main_screen_app,
        next: next.map(|next| {
            let more = match next {
                LAST_STEP if facts.message_shown == Some(false) => LAST_STEP_UNSEEN,
                FINISH if facts.borrowed => BORROWED,
                _ => "",
            };
            format!("{next}{more}")
        }),
        observation: None,
        observation_unavailable_reason: None,
    })
}

/// Asks again until the user is done with the app, ended it, or the limit is reached. It does not
/// wait for a user who cannot see what they were asked to do.
async fn until_done(
    mut facts: Facts,
    limit: Duration,
    mut ask: impl FnMut() -> Result<Facts, ExecutionFailure>,
) -> Result<Facts, ExecutionFailure> {
    let started = Instant::now();
    while facts.waiting && facts.message_shown != Some(false) && started.elapsed() < limit {
        tokio::time::sleep(USER_POLL).await;
        facts = ask()?;
    }
    Ok(facts)
}

fn snapshot(facts: &Facts) -> Result<VisualDisplaySnapshot, ExecutionFailure> {
    let snapshot = VisualDisplaySnapshot {
        display: facts.display.clone().ok_or_else(invalid_reply)?,
        display_generation: facts.generation,
    };
    validate_display(&snapshot).map_err(verified_failure)?;
    Ok(snapshot)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn observe<A: ArtifactPort, P: VisualPrimitivePort>(
    artifacts: &A,
    primitives: &P,
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    envelope: &VisualExecutionEnvelope,
    input: &VisualObserveInput,
) -> Result<serde_json::Value, ExecutionFailure> {
    let observation_id = execution.execution_id.clone();
    let request = SecondScreenRequest::Observe {
        include_image: input.include_image,
        max_nodes: VISUAL_MAX_NODES,
        settle: true,
    };
    let ((facts, image), page_unread) = read_with_page(
        claim,
        || ask(primitives, execution, claim, &request),
        |(facts, _)| {
            let screen = facts.nodes.as_deref().zip(facts.display.as_ref());
            screen.is_some_and(|(nodes, display)| page_unread(nodes, display))
        },
    )?;
    let display = snapshot(&facts)?;
    let unread = facts
        .hierarchy_sha256
        .is_none()
        .then(|| facts.unread().error);
    let mut nodes = facts.nodes.unwrap_or_default();
    for (index, node) in nodes.iter_mut().enumerate() {
        validate_node(node).map_err(verified_failure)?;
        node.node_ref = Some(super::node_ref(&observation_id, index));
    }
    let readable = facts
        .hierarchy_sha256
        .filter(|digest| valid_sha256(digest))
        .map(|hierarchy_sha256| VisualSceneProof::Privileged { hierarchy_sha256 });
    let package = facts
        .foreground
        .as_ref()
        .and_then(|value| value.package.clone());
    let observed = readable.is_some().then(|| ObservedNodes {
        max_nodes: VISUAL_MAX_NODES,
        package: package.clone(),
        nodes,
    });
    let listed = observed
        .as_ref()
        .filter(|_| input.include_nodes)
        .map(|observed| listed_nodes(&observed.nodes, input, &display.display));
    let mut record = VisualObservationRecord {
        observation_id: observation_id.clone(),
        created_at_ms: envelope.admitted_at_ms,
        display: Some(display.clone()),
        hierarchy_executor: readable.is_some().then(|| execution.executor.clone()),
        proof: readable,
        observed,
        foreground_package: package,
        node_refs: listed
            .iter()
            .flat_map(|(nodes, _)| nodes)
            .filter_map(|node| node.node_ref.clone())
            .collect(),
        image_ref: None,
        pins: 0,
        second_screen: Some(SecondScreenOpening {
            generation: display.display_generation,
            openings: facts.openings,
        }),
    };
    let mut result = VisualObserveResult {
        observation_id: observation_id.clone(),
        observed_at: envelope.admitted_at.clone(),
        screen: VisualScreen::Second,
        notice: None,
        display: display.display.clone(),
        interact: VisualInteractFact {
            coordinate: false,
            node_unavailable_reason: None,
            ttl_ms: VISUAL_OBSERVATION_TTL_MS,
        },
        foreground: facts.foreground,
        image_ref: None,
        image_format: None,
        image_unavailable_reason: None,
        nodes_truncated: listed
            .as_ref()
            .map(|(_, left_out)| facts.truncated || *left_out),
        nodes_unavailable_reason: (input.include_nodes && listed.is_none()).then(|| {
            unread
                .as_ref()
                .map_or_else(|| "IO_ERROR".to_owned(), unread_token)
        }),
        nodes: listed.map(|(nodes, _)| nodes),
    };
    if input.include_image {
        match publish(artifacts, execution, claim, &display, image) {
            Ok(image_ref) => {
                record.image_ref = Some(image_ref.clone());
                result.image_ref = Some(image_ref);
                result.image_format = Some(ImageFormat::Jpeg);
            }
            Err(error) if error.code == ErrorCode::Cancelled => {
                return Err(verified_failure(error));
            }
            Err(error) => result.image_unavailable_reason = Some(error_code_token(error.code)),
        }
    }
    result.interact = interact_fact(input, &record, &result);
    let mut cache = observations.lock().map_err(|_| internal_visual_lock())?;
    if facts.window_shown == Some(false)
        && cache.told_unwatched.replace(facts.generation) != Some(facts.generation)
    {
        let notice = if facts.notice_shown {
            UNWATCHED
        } else {
            UNWATCHED_WITHOUT_NOTICE
        };
        result.notice = Some(notice.to_owned());
    }
    let unread = unread
        .and_then(|error| unread_advice(error.reason))
        .or((page_unread && input.include_nodes).then_some(PAGE_UNREAD));
    if let Some(unread) = unread {
        result.notice = Some(match result.notice.take() {
            Some(notice) => format!("{unread} {notice}"),
            None => unread.to_owned(),
        });
    }
    cache
        .reserve(observation_id, envelope.admitted_at_ms)
        .map_err(verified_failure)?;
    cache.complete(record);
    drop(cache);
    encode(&result)
}

fn publish<A: ArtifactPort>(
    artifacts: &A,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    display: &VisualDisplaySnapshot,
    image: Option<Vec<u8>>,
) -> Result<String, DomainError> {
    let image = VisualEncodedImage {
        bytes: image.ok_or_else(|| {
            DomainError::new(ErrorCode::CaptureFailed, "second screen has no picture yet")
        })?,
        format: ImageFormat::Jpeg,
        width: display.display.width,
        height: display.display.height,
        captured_display: Some(display.clone()),
    };
    validate_captured_image(&image, display)?;
    claim
        .publish(|| {
            artifacts.publish_image_for_execution(
                &execution.execution_id,
                image_mime(image.format),
                &image.bytes,
            )
        })
        .map(|metadata| metadata.artifact_ref)
}

/// What the second screen shows now, read without waiting for it to come to rest.
pub(super) fn scene<P: VisualPrimitivePort>(
    primitives: &P,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    max_nodes: u32,
) -> Result<(VisualHierarchySnapshot, SecondScreenPlace), ExecutionFailure> {
    let (facts, _) = ask(
        primitives,
        execution,
        claim,
        &SecondScreenRequest::Observe {
            include_image: false,
            max_nodes,
            settle: false,
        },
    )?;
    let place = facts.place()?;
    let display = snapshot(&facts)?;
    let Some(hierarchy_sha256) = facts.hierarchy_sha256 else {
        return Err(facts.unread());
    };
    let scene = VisualHierarchySnapshot {
        display,
        proof: VisualSceneProof::Privileged { hierarchy_sha256 },
        foreground: facts.foreground,
        nodes: facts.nodes.unwrap_or_default(),
        truncated: facts.truncated,
    };
    Ok((scene, place))
}

/// Swipes up or down on the page that `place` names.
pub(super) fn swipe<P: VisualPrimitivePort>(
    primitives: &P,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    place: SecondScreenPlace,
    (x, from_y, to_y): (u32, u32, u32),
    duration_ms: u64,
) -> Result<(), ExecutionFailure> {
    let request = SecondScreenRequest::Input {
        place,
        input: ScreenInput::Swipe {
            from_x: x,
            from_y,
            to_x: x,
            to_y,
            duration_ms,
        },
    };
    ask(primitives, execution, claim, &request).map(|_| ())
}

pub(super) fn press_label<P: VisualPrimitivePort>(
    primitives: &P,
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    meant_for: SecondScreenOpening,
    step: &VisualLabelStep,
) -> Result<serde_json::Value, ExecutionFailure> {
    let (scene, place) = scene(primitives, execution, claim, VISUAL_MAX_NODES)?;
    if place.opening() != meant_for {
        return Err(refusal(OTHER_APP));
    }
    let (x, y) = labelled_point(&scene, None, &step.label).map_err(verified_failure)?;
    let input = label_input(step, x, y);
    let request = SecondScreenRequest::Input { place, input };
    let (facts, _) = ask(primitives, execution, claim, &request)?;
    delivered(
        observations,
        execution,
        label_operation(step),
        InteractionTarget::Node,
        facts.changed,
    )
}

pub(super) fn interact<P: VisualPrimitivePort>(
    primitives: &P,
    observations: &Arc<Mutex<VisualObservationCache>>,
    execution: &AdmittedExecution,
    claim: &LocalExecutionClaim,
    envelope: &VisualExecutionEnvelope,
    input: &VisualInteractInput,
) -> Result<serde_json::Value, ExecutionFailure> {
    let now_ms = envelope.admitted_at_ms;
    let held = |pin: &dyn Fn(
        &mut VisualObservationCache,
    ) -> Result<VisualObservationRecord, DomainError>| {
        let mut cache = observations.lock().map_err(|_| internal_visual_lock())?;
        let record = pin(&mut cache).map_err(verified_failure)?;
        cache.unpin(&record.observation_id);
        let display = record
            .display
            .clone()
            .filter(|_| record.second_screen.is_some())
            .ok_or_else(|| verified_failure(stale_reference()))?;
        Ok::<_, ExecutionFailure>((record, display))
    };
    // The observation's own screen, so that one opened again since is refused.
    let place = |display: &VisualDisplaySnapshot, now: SecondScreenPlace| SecondScreenPlace {
        generation: display.display_generation,
        ..now
    };
    let by_observation = |id: &UuidV4| held(&|cache| cache.pin_observation(id, now_ms));
    let scene = |max_nodes: u32| scene(primitives, execution, claim, max_nodes);
    let by_node = |node_ref: &str| {
        let (record, display) = held(&|cache| cache.pin_node(node_ref, now_ms))?;
        let node = record
            .node(node_ref)
            .map(VisualTargetIdentity::of)
            .ok_or_else(|| verified_failure(stale_reference()))?;
        let (fresh, now) = scene(VISUAL_MAX_NODES)?;
        let node = still_there(&fresh.nodes, node)
            .ok_or_else(|| verified_failure(visual_stale(STALE_TARGET)))?;
        Ok::<_, ExecutionFailure>((display.clone(), place(&display, now), node))
    };
    // A touch where the agent aimed it, after checking that what it aimed at is still there.
    let touch = |place_of: TouchPlace<'_>| {
        let (place, input, target) = match place_of {
            TouchPlace::Node(node_ref) => {
                let (display, place, node) = by_node(node_ref)?;
                let middle = centre(&node.bounds, &display.display);
                let input = ScreenInput::touch(input, &display.display, middle);
                (
                    place,
                    input.map_err(verified_failure)?,
                    InteractionTarget::Node,
                )
            }
            TouchPlace::Observation(id) => {
                let (record, display) = by_observation(id)?;
                let input = ScreenInput::touch(input, &display.display, None);
                let input = input.map_err(verified_failure)?;
                let proof = record.proof.as_ref().ok_or_else(controls_unread)?;
                let aim = input.aim();
                let target = record.observed.as_ref().map(|observed| {
                    observed.target(aim.and_then(|(x, y)| target_at(&observed.nodes, x, y)))
                });
                let (fresh, now) = scene(target.as_ref().map_or(0, |target| target.max_nodes))?;
                verify_coordinate_scene(&fresh, proof, aim, target.as_ref())
                    .map_err(verified_failure)?;
                (place(&display, now), input, InteractionTarget::Coordinate)
            }
        };
        Ok::<_, ExecutionFailure>((SecondScreenRequest::Input { place, input }, target))
    };
    // Focused input names no place, so the observed app must still be the one in front.
    let same_app = |id: &UuidV4| {
        let (record, display) = by_observation(id)?;
        let (facts, _) = ask(primitives, execution, claim, &SecondScreenRequest::Status)?;
        let front = facts
            .foreground
            .as_ref()
            .and_then(|foreground| foreground.package.clone());
        let opening = SecondScreenOpening {
            generation: facts.generation,
            openings: facts.openings,
        };
        if !facts.open
            || front != record.foreground_package
            || record.second_screen != Some(opening)
        {
            return Err(verified_failure(visual_stale(STALE_WINDOW)));
        }
        Ok::<_, ExecutionFailure>(place(&display, facts.place()?))
    };
    let (request, target) = match (touch_place(input), input) {
        (Some(place), _) => touch(place)?,
        (
            _,
            VisualInteractInput::Text {
                text,
                node_ref: Some(node_ref),
                ..
            },
        ) => {
            let (_, place, node) = by_node(node_ref)?;
            (
                SecondScreenRequest::Text {
                    place,
                    text: text.clone(),
                    target: Some(node),
                },
                InteractionTarget::Node,
            )
        }
        (
            _,
            VisualInteractInput::Text {
                text,
                observation_id: Some(observation_id),
                ..
            },
        ) => (
            SecondScreenRequest::Text {
                place: same_app(observation_id)?,
                text: text.clone(),
                target: None,
            },
            InteractionTarget::Focused,
        ),
        (
            _,
            VisualInteractInput::Key {
                key_code,
                meta_state,
                observation_id: Some(observation_id),
                ..
            },
        ) => (
            SecondScreenRequest::Input {
                place: same_app(observation_id)?,
                input: ScreenInput::Key {
                    key_code: *key_code,
                    meta_state: *meta_state,
                },
            },
            InteractionTarget::Focused,
        ),
        _ => {
            return Err(verified_failure(stale_reference()));
        }
    };
    let (facts, _) = ask(primitives, execution, claim, &request)?;
    delivered(
        observations,
        execution,
        visual_interaction_operation(input),
        target,
        facts.changed,
    )
}

/// The observed node as it is on the screen now. One that only moved, because the page scrolled or
/// is still animating, is followed while its name points to it alone; a changed one is not it.
fn still_there(
    fresh: &[VisualNode],
    observed: VisualTargetIdentity,
) -> Option<VisualTargetIdentity> {
    let fresh: Vec<_> = fresh.iter().map(VisualTargetIdentity::of).collect();
    if fresh.contains(&observed) {
        return Some(observed);
    }
    if observed.text.is_none()
        && observed.content_description.is_none()
        && observed.resource_id.is_none()
    {
        return None;
    }
    let mut moved = fresh.into_iter().filter(|node| {
        *node
            == VisualTargetIdentity {
                bounds: node.bounds.clone(),
                ..observed.clone()
            }
    });
    moved.next().filter(|_| moved.next().is_none())
}

/// The middle of the part of a node that lies on the display.
pub(super) fn centre(bounds: &NodeBounds, display: &DisplayGeometry) -> Option<(u32, u32)> {
    let middle = |from: i32, to: i32, limit: u32| {
        let from = from.max(0);
        let to = to.min(i32::try_from(limit).ok()?);
        (from < to).then(|| u32::try_from(from + (to - from) / 2).ok())?
    };
    Some((
        middle(bounds.left, bounds.right, display.width)?,
        middle(bounds.top, bounds.bottom, display.height)?,
    ))
}

fn encode<T: Serialize>(value: &T) -> Result<serde_json::Value, ExecutionFailure> {
    serde_json::to_value(value).map_err(|_| {
        verified_failure(DomainError::new(
            ErrorCode::InternalError,
            "second screen result encoding failed",
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(value: serde_json::Value) -> Facts {
        serde_json::from_value(value).unwrap()
    }

    #[tokio::test]
    async fn waiting_ends_when_the_user_is_done_or_the_limit_is_reached() {
        let waiting = || facts(serde_json::json!({"open": true, "waiting": true}));
        let mut asked = 0;
        let done = until_done(waiting(), USER_WAIT, || {
            asked += 1;
            Ok(facts(
                serde_json::json!({"open": true, "waiting": asked < 2, "app": "com.example.food"}),
            ))
        })
        .await
        .unwrap();
        assert_eq!((asked, done.waiting), (2, false));
        let limited = until_done(waiting(), Duration::from_millis(1), || Ok(waiting()))
            .await
            .unwrap();
        assert!(limited.waiting);
        let unseen =
            facts(serde_json::json!({"open": true, "waiting": true, "message_shown": false}));
        until_done(unseen, USER_WAIT, || unreachable!())
            .await
            .unwrap();
    }
}
