//! The user's Stop in the second screen's small window. It ends the agent's turn rather than its
//! approval: every tool answers that agent the same way until it falls quiet, then all work again.

use crate::{
    ArtifactPort, CapabilityPort, ExecutionPort, FilesystemPreflightPort, HostControlPort,
    PersistencePort, RuntimeCore, ToolFailure, command::new_uuid,
};
use contract::{
    AndroidCall, AndroidLaunchInput, ErrorDetailValue, PublicPayload, PublicRequest, VisualCall,
    VisualSecondScreenInput,
};
use domain::DomainError;
use std::{collections::BTreeMap, sync::MutexGuard};

pub(crate) const STOPPED: &str = "stopped by the user on the phone";

/// An agent that was told and has made no call for this long has ended its turn.
const QUIET_MS: u64 = 30_000;
/// A stop is for the turn it interrupts. An agent silent for longer comes back with a new one.
const TURN_MS: u64 = 120_000;

#[derive(Default)]
pub(crate) struct UserStops {
    /// Who last used the second screen, and when their latest call ended.
    worker: Option<(String, u64)>,
    stopped: BTreeMap<String, Stop>,
}

struct Stop {
    told: bool,
    last_call_ms: u64,
}

/// What a call needs before it may run.
#[derive(Debug, PartialEq)]
enum Admission {
    Admit,
    Refuse,
    /// Only the second screen knows whether the user has stopped its worker since.
    Ask,
}

/// How a call touches the second screen.
#[derive(Clone, Copy, PartialEq)]
enum Use {
    None,
    /// Opens an app on it, which it would still do after a stop.
    Open,
    /// Asks about it or ends it, which it still answers after a stop.
    Manage,
    /// Looks or acts there, which it refuses itself after a stop.
    Act,
}

/// Whether the two times are less than `span` apart. A call may have begun before another one ended,
/// and a clock that was set back must not hold an agent for longer.
fn within(then: u64, now: u64, span: u64) -> bool {
    now.abs_diff(then) < span
}

impl UserStops {
    fn admit(&mut self, caller: &str, touches: Use, now_ms: u64) -> Admission {
        if let Some(stop) = self.stopped.get_mut(caller) {
            let span = if stop.told { QUIET_MS } else { TURN_MS };
            if within(stop.last_call_ms, now_ms, span) {
                *stop = Stop {
                    told: true,
                    last_call_ms: now_ms,
                };
                return Admission::Refuse;
            }
            self.stopped.remove(caller);
        }
        match &self.worker {
            Some((worker, last)) if worker == caller => {
                if touches == Use::Act && within(*last, now_ms, TURN_MS) {
                    Admission::Admit
                } else {
                    Admission::Ask
                }
            }
            _ if touches == Use::None => Admission::Admit,
            _ => Admission::Ask,
        }
    }

    /// The second screen answered that the user stopped it: that was for whoever worked there.
    fn stop_worker(&mut self) {
        if let Some((worker, last_call_ms)) = self.worker.take() {
            self.stopped.insert(
                worker,
                Stop {
                    told: false,
                    last_call_ms,
                },
            );
        }
    }

    fn settle(&mut self, caller: &str, touches: Use, outcome: Outcome, now_ms: u64) {
        match outcome {
            Outcome::Stopped => {
                self.worker = None;
                self.stopped.insert(
                    caller.to_owned(),
                    Stop {
                        told: true,
                        last_call_ms: now_ms,
                    },
                );
            }
            Outcome::Served if matches!(touches, Use::Open | Use::Act) => {
                self.worker = Some((caller.to_owned(), now_ms));
            }
            _ => {
                if let Some((worker, last)) = &mut self.worker
                    && worker == caller
                {
                    *last = now_ms;
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Outcome {
    Served,
    Failed,
    Stopped,
}

fn is_stop(failure: &ToolFailure) -> bool {
    match failure {
        ToolFailure::Refused(error) => error.reason == STOPPED,
        ToolFailure::Settled(error) => {
            error
                .details
                .as_ref()
                .and_then(|details| details.get("reason"))
                == Some(&ErrorDetailValue::String(STOPPED.to_owned()))
        }
    }
}

fn refused() -> ToolFailure {
    DomainError::new(contract::ErrorCode::PermissionDenied, STOPPED).into()
}

/// One agent's call, from admission until [`Guarded::settle`]. The App's own requests have none.
pub(crate) struct Guarded {
    caller: String,
    touches: Use,
    started: std::time::Instant,
    now_ms: u64,
}

fn stops<P, A, E, C, H>(
    core: &RuntimeCore<P, A, E, C, H>,
) -> Result<MutexGuard<'_, UserStops>, DomainError> {
    core.user_stops.lock().map_err(|_| {
        DomainError::new(
            contract::ErrorCode::InternalError,
            "user stop lock is poisoned",
        )
    })
}

fn touches<P, A, E, C, H>(
    core: &RuntimeCore<P, A, E, C, H>,
    payload: &PublicPayload,
) -> Result<Use, DomainError>
where
    P: PersistencePort + 'static,
    A: ArtifactPort + Clone + 'static,
    E: ExecutionPort + FilesystemPreflightPort + 'static,
    C: CapabilityPort + 'static,
    H: HostControlPort + 'static,
{
    Ok(match payload {
        PublicPayload::Visual {
            call: VisualCall::SecondScreen(VisualSecondScreenInput::Open { .. }),
        } => Use::Open,
        PublicPayload::Visual {
            call: VisualCall::SecondScreen(_),
        } => Use::Manage,
        PublicPayload::Visual { call }
            if crate::visual::is_for_second_screen(core, &core.capability_snapshot()?, call) =>
        {
            Use::Act
        }
        PublicPayload::Android {
            call: AndroidCall::Launch(AndroidLaunchInput::Package { screen, .. }),
        } if crate::visual::works_on_second_screen(core, &core.capability_snapshot()?, *screen) => {
            Use::Open
        }
        _ => Use::None,
    })
}

/// Refuses the call of an agent the user has stopped.
pub(crate) async fn admit<P, A, E, C, H>(
    core: &RuntimeCore<P, A, E, C, H>,
    request: &PublicRequest,
    business_admission_open: bool,
    operation: &str,
    timestamp: &str,
    now_ms: u64,
) -> Result<Option<Guarded>, ToolFailure>
where
    P: PersistencePort + 'static,
    A: ArtifactPort + Clone + 'static,
    E: ExecutionPort + FilesystemPreflightPort + 'static,
    C: CapabilityPort + 'static,
    H: HostControlPort + 'static,
{
    let Some(caller) = &request.caller else {
        return Ok(None);
    };
    let guarded = Guarded {
        caller: caller.clone(),
        touches: touches(core, &request.payload)?,
        started: std::time::Instant::now(),
        now_ms,
    };
    let admission = stops(core)?.admit(caller, guarded.touches, now_ms);
    match admission {
        Admission::Admit => return Ok(Some(guarded)),
        Admission::Refuse => return Err(refused()),
        // Nothing is asked of the device behind the barrier, where only reading goes on.
        Admission::Ask if !business_admission_open => return Ok(Some(guarded)),
        Admission::Ask => {}
    }
    let asked = PublicPayload::Visual {
        call: VisualCall::SecondScreen(VisualSecondScreenInput::Status {}),
    };
    let sha256 = contract::canonical_payload_sha256(&asked);
    let PublicPayload::Visual { call } = asked else {
        unreachable!("built as a visual call above");
    };
    let answer = crate::handle_visual_public(
        core,
        new_uuid()?,
        request.agent.clone(),
        sha256,
        call,
        timestamp.to_owned(),
        now_ms,
    )
    .await;
    match answer {
        Err(failure) if is_stop(&failure) => {
            let mut stops = stops(core)?;
            stops.stop_worker();
            if stops.admit(caller, guarded.touches, now_ms) == Admission::Refuse {
                return Err(refused());
            }
            Ok(Some(guarded))
        }
        // What keeps the second screen from answering is the answer to a call meant for it.
        Err(failure) if guarded.touches != Use::None => Err(match failure {
            ToolFailure::Settled(error) => ToolFailure::Settled(contract::PublicError {
                operation: operation.to_owned(),
                ..error
            }),
            refused => refused,
        }),
        Err(_) => Ok(Some(guarded)),
        Ok(status) => {
            if status["open"] == false {
                stops(core)?.worker = None;
            }
            Ok(Some(guarded))
        }
    }
}

impl Guarded {
    pub(crate) fn settle<T, P, A, E, C, H>(
        self,
        core: &RuntimeCore<P, A, E, C, H>,
        result: &Result<T, ToolFailure>,
    ) {
        let outcome = match result {
            Ok(_) => Outcome::Served,
            Err(failure) if is_stop(failure) => Outcome::Stopped,
            Err(_) => Outcome::Failed,
        };
        let elapsed = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        if let Ok(mut stops) = core.user_stops.lock() {
            stops.settle(
                &self.caller,
                self.touches,
                outcome,
                self.now_ms.saturating_add(elapsed),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn working(now_ms: u64) -> UserStops {
        let mut stops = UserStops::default();
        stops.settle("gemini", Use::Open, Outcome::Served, now_ms);
        stops
    }

    #[test]
    fn a_stopped_agent_is_refused_until_it_falls_quiet() {
        let mut stops = working(1_000);
        assert_eq!(stops.admit("gemini", Use::Act, 2_000), Admission::Admit);
        // A command does not reach the second screen, so the screen is asked first.
        assert_eq!(stops.admit("gemini", Use::None, 2_000), Admission::Ask);
        stops.stop_worker();
        assert_eq!(stops.admit("gemini", Use::None, 2_000), Admission::Refuse);
        // Each further call starts the wait again.
        assert_eq!(stops.admit("gemini", Use::None, 31_000), Admission::Refuse);
        assert_eq!(stops.admit("gemini", Use::Open, 60_000), Admission::Refuse);
        assert_eq!(stops.admit("gemini", Use::None, 90_000), Admission::Admit);
        assert_eq!(stops.admit("gemini", Use::Act, 90_000), Admission::Ask);
    }

    #[test]
    fn a_stop_the_second_screen_tells_itself_counts_as_told() {
        let mut stops = working(1_000);
        stops.settle("gemini", Use::Act, Outcome::Stopped, 2_000);
        assert_eq!(stops.admit("gemini", Use::None, 3_000), Admission::Refuse);
        assert_eq!(stops.admit("gemini", Use::None, 33_000), Admission::Admit);
    }

    #[test]
    fn only_the_agent_that_worked_there_is_stopped() {
        let mut stops = working(1_000);
        assert_eq!(stops.admit("chatgpt", Use::None, 2_000), Admission::Admit);
        // Asking about the screen does not make it another agent's.
        stops.settle("chatgpt", Use::Manage, Outcome::Served, 2_000);
        assert_eq!(stops.admit("chatgpt", Use::Act, 2_000), Admission::Ask);
        stops.stop_worker();
        assert_eq!(stops.admit("chatgpt", Use::None, 3_000), Admission::Admit);
        assert_eq!(stops.admit("gemini", Use::None, 3_000), Admission::Refuse);
    }

    #[test]
    fn a_stop_does_not_reach_a_later_turn() {
        let mut stops = working(1_000);
        assert_eq!(
            stops.admit("gemini", Use::Act, 1_000 + TURN_MS),
            Admission::Ask
        );
        stops.stop_worker();
        assert_eq!(
            stops.admit("gemini", Use::None, 1_000 + TURN_MS),
            Admission::Admit
        );
        // Neither does one from before the clock was set back.
        let mut stops = working(1_000_000);
        stops.settle("gemini", Use::Act, Outcome::Stopped, 1_000_000);
        assert_eq!(stops.admit("gemini", Use::None, 5_000), Admission::Admit);
    }
}
