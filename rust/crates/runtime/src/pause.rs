//! The user's pause: no agent reaches the phone, no Automation starts and what runs is ended, until
//! they go on. It outlives a restart, and leaves every connection's and Automation's own switch alone.

use crate::{
    ArtifactPort, CapabilityPort, ExecutionPayload, ExecutionPort, FilesystemPreflightPort,
    HostControlPort, PersistencePort, RuntimeCore, RuntimeState, SynchronousExecutionState,
    TaskOrigin, new_uuid,
    public_call::PublicCall,
    remote_store::{read_bounded, write_owner_only},
};
use chrono::{DateTime, SecondsFormat, Utc};
use contract::{ErrorCode, PublicPayload, TaskId, UuidV4, VisualCall, VisualSecondScreenInput};
use domain::{DomainError, ExecutorRequest, VisualRoute};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

const FILE: &str = "pause.json";
const MAX_BYTES: u64 = 1_024;
/// Longer than the slowest step an executor finishes before it looks whether it was cancelled.
const END_LIMIT: Duration = Duration::from_secs(60);
/// How soon work that was admitted but had not begun yet is asked to end again.
const ASK_AGAIN: Duration = Duration::from_millis(200);

#[derive(Serialize, Deserialize)]
struct Stored {
    paused: bool,
    /// When the user last went on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    went_on_at_ms: Option<i64>,
}

/// The stored choice is the only copy, so whoever asks sees the same one.
#[derive(Clone)]
pub struct Pause {
    base: PathBuf,
    /// How many pauses still end what ran before them.
    ending: Arc<AtomicUsize>,
}

/// Admits nothing new until what ran before a pause has ended, also when the user goes on before that,
/// so that ending it cannot reach what was started since.
pub struct PauseHold(Arc<AtomicUsize>);

impl Drop for PauseHold {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Pause {
    pub fn new(base: &Path) -> Self {
        Self {
            base: base.to_owned(),
            ending: Arc::default(),
        }
    }

    /// A choice that cannot be read keeps agents out; going on again writes it anew.
    pub(crate) fn is_on(&self) -> bool {
        match read_bounded::<Stored>(&self.base.join(FILE), MAX_BYTES) {
            Ok(stored) => stored.is_some_and(|stored| stored.paused),
            Err(error) => {
                eprintln!("droidbridge: pause: {}", error.reason);
                true
            }
        }
    }

    pub(crate) fn write(&self, paused: bool) -> Result<(), DomainError> {
        let went_on_at_ms = (!paused).then(|| Utc::now().timestamp_millis());
        write_owner_only(
            &self.base,
            FILE,
            &Stored {
                paused,
                went_on_at_ms,
            },
        )
    }

    pub(crate) fn hold(&self) -> PauseHold {
        self.ending.fetch_add(1, Ordering::AcqRel);
        PauseHold(Arc::clone(&self.ending))
    }

    pub(crate) fn keeps_out(&self) -> bool {
        self.ending.load(Ordering::Acquire) > 0 || self.is_on()
    }

    /// Whether what was to start at `due` fell into a pause, which is not made up for.
    pub(crate) fn passes_over(&self, due: DateTime<Utc>, now: DateTime<Utc>) -> bool {
        self.keeps_out()
            || read_bounded::<Stored>(&self.base.join(FILE), MAX_BYTES)
                .ok()
                .flatten()
                .and_then(|stored| DateTime::from_timestamp_millis(stored.went_on_at_ms?))
                // One in the future is of a clock that was set back since.
                .is_some_and(|went_on| due <= went_on && went_on <= now)
    }
}

pub(crate) fn paused() -> DomainError {
    DomainError::new(
        ErrorCode::PermissionDenied,
        "DroidBridge is paused by the user on the phone",
    )
}

/// Whether the payload only ends what an agent left open.
pub(crate) fn only_ends(payload: &ExecutionPayload) -> bool {
    matches!(
        payload,
        ExecutionPayload::VisualCall(envelope)
            if matches!(envelope.call, VisualCall::SecondScreen(VisualSecondScreenInput::Close {}))
    )
}

/// What runs now.
#[derive(Default)]
struct AtWork {
    /// Before their own steps, so that the end of a step leads to no other.
    automations: Vec<TaskId>,
    tasks: Vec<TaskId>,
    calls: Vec<UuidV4>,
    second_screen: bool,
}

impl AtWork {
    fn of(state: &RuntimeState) -> Self {
        let mut at_work = Self::default();
        for task in &state.tasks {
            if task.lifecycle.is_terminal() {
                continue;
            }
            if matches!(task.origin, TaskOrigin::AutomationExecution { .. }) {
                at_work.automations.push(task.task_id.clone());
            } else {
                at_work.tasks.push(task.task_id.clone());
            }
        }
        for call in &state.synchronous_executions {
            if call.state == SynchronousExecutionState::Running && !only_ends(&call.payload) {
                at_work.calls.push(call.execution_id.clone());
                at_work.second_screen |=
                    call.route == ExecutorRequest::Visual(VisualRoute::SecondScreen);
            }
        }
        at_work
    }

    fn is_empty(&self) -> bool {
        self.automations.is_empty() && self.tasks.is_empty() && self.calls.is_empty()
    }
}

/// Ends what runs, closes the second screen and takes back the sign of an agent at work. `hold` was
/// taken before the pause was stored, and nothing else is admitted until this is done.
pub async fn end_all_work<P, A, E, C, H>(
    core: RuntimeCore<P, A, E, C, H>,
    hold: PauseHold,
) -> Result<(), DomainError>
where
    P: PersistencePort + 'static,
    A: ArtifactPort + Clone + 'static,
    E: ExecutionPort + FilesystemPreflightPort + 'static,
    C: CapabilityPort + 'static,
    H: HostControlPort + 'static,
{
    let mut second_screen = false;
    let ended = tokio::time::timeout(END_LIMIT, async {
        loop {
            let at_work = core.read_state(|state| Ok(AtWork::of(state))).await?;
            second_screen |= at_work.second_screen;
            if at_work.is_empty() {
                return Ok(());
            }
            end(&core, at_work).await;
            tokio::time::sleep(ASK_AGAIN).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        Err(DomainError::new(
            ErrorCode::Timeout,
            "work did not end after the pause",
        ))
    });
    let left = core.leave_screens()?;
    if left.main_screen {
        core.host_control().agent_on_main_screen(None);
    }
    if left.second_screen || second_screen {
        close_second_screen(&core).await?;
    }
    drop(hold);
    ended
}

async fn end<P, A, E, C, H>(core: &RuntimeCore<P, A, E, C, H>, at_work: AtWork)
where
    P: PersistencePort + 'static,
    A: ArtifactPort + 'static,
    E: ExecutionPort + 'static,
    C: CapabilityPort + 'static,
    H: HostControlPort + 'static,
{
    for automation in &at_work.automations {
        report(cancel(core, automation).await);
    }
    let mut ending = tokio::task::JoinSet::new();
    for task in at_work.tasks {
        let core = core.clone();
        ending.spawn(async move { report(cancel(&core, &task).await) });
    }
    for call in at_work.calls {
        let core = core.clone();
        ending.spawn(async move {
            report(core.execution_port().cancel(&call).await.map(drop));
        });
    }
    while ending.join_next().await.is_some() {}
}

async fn cancel<P, A, E, C, H>(
    core: &RuntimeCore<P, A, E, C, H>,
    task: &TaskId,
) -> Result<(), DomainError>
where
    P: PersistencePort + 'static,
    A: ArtifactPort + 'static,
    E: ExecutionPort + 'static,
    C: CapabilityPort + 'static,
    H: HostControlPort + 'static,
{
    let (timestamp, now_ms) = now()?;
    core.cancel_task(task, timestamp, now_ms).await.map(drop)
}

/// One that cannot be ended must not keep the others running; the next look finds it again.
fn report(ended: Result<(), DomainError>) {
    if let Err(error) = ended {
        eprintln!(
            "droidbridge: not ended by the pause: {:?} {}",
            error.code, error.reason
        );
    }
}

async fn close_second_screen<P, A, E, C, H>(
    core: &RuntimeCore<P, A, E, C, H>,
) -> Result<(), DomainError>
where
    P: PersistencePort + 'static,
    A: ArtifactPort + Clone + 'static,
    E: ExecutionPort + FilesystemPreflightPort + 'static,
    C: CapabilityPort + 'static,
    H: HostControlPort + 'static,
{
    let call = VisualCall::SecondScreen(VisualSecondScreenInput::Close {});
    let (timestamp, now_ms) = now()?;
    let request = PublicCall {
        request_id: new_uuid()?,
        caller: None,
        agent: None,
        payload_sha256: contract::canonical_payload_sha256(&PublicPayload::Visual {
            call: call.clone(),
        }),
        timestamp,
        now_ms,
    };
    crate::handle_visual_public(core, request, call)
        .await
        .map(drop)
        .map_err(|_| DomainError::new(ErrorCode::ExecutionFailed, "second screen was not closed"))
}

fn now() -> Result<(String, u64), DomainError> {
    let now = Utc::now();
    let now_ms = u64::try_from(now.timestamp_millis())
        .map_err(|_| DomainError::new(ErrorCode::InternalError, "system time is invalid"))?;
    Ok((now.to_rfc3339_opts(SecondsFormat::Millis, true), now_ms))
}
