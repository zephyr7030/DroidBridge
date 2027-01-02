//! The user's Stop, in the second screen's small window or in the notification that stands while an
//! agent works on the main screen. It ends the agent's turn rather than its approval: the agent is
//! told once, by whichever tool it calls next, and all tools work again a moment later.

use crate::{
    ArtifactPort, CapabilityPort, ExecutionPort, FilesystemPreflightPort, HostControlPort,
    MainScreenNotice, PersistencePort, RuntimeCore, ToolFailure, command::new_uuid,
    public_call::PublicCall,
};
use contract::{
    AndroidCall, AndroidLaunchInput, ErrorDetailValue, PublicPayload, PublicRequest, VisualCall,
    VisualSecondScreenInput,
};
use domain::DomainError;
use std::{collections::BTreeMap, sync::MutexGuard};

pub(crate) const STOPPED: &str = "stopped by the user on the phone";

/// A stop is for the turn it interrupts. An agent that first calls later than this has a new one. The
/// second screen keeps the same time for the stop pressed there (`SecondScreenPolicy`).
const STOP_MS: u64 = 30_000;
/// Agents send calls side by side, so those that follow the one that was told are refused with it.
const TOLD_MS: u64 = 3_000;
/// The notice is renewed at most this often while the agent works on: the root edition starts a process
/// for each.
const NOTICE_RENEWAL_MS: u64 = 3_000;
/// No agent says that it has finished, so this is how long the notice outlasts its work. An agent that
/// only thought for longer brings it back with its next step.
const NOTICE_LIFETIME_MS: u64 = 10_000;

#[derive(Default)]
pub(crate) struct UserStops {
    /// Who last used the second screen.
    worker: Option<String>,
    on_main: Option<MainWorker>,
    stopped: BTreeMap<String, Stop>,
}

/// Who last used the main screen.
struct MainWorker {
    caller: String,
    /// None when the user has changed since what they want to be told with.
    notified_ms: Option<u64>,
}

/// What the host has to do about the way to stop the agent on the main screen.
#[derive(Debug, PartialEq)]
enum MainNotice {
    /// A `renewal` is of one the user has, or has swiped away.
    Due { renewal: bool },
    /// The agent works there no longer.
    Over,
}

enum Stop {
    /// Pressed then, and the agent does not know yet.
    Pressed { at_ms: u64 },
    /// The agent was told then.
    Told { at_ms: u64 },
}

/// What a call needs before it may run.
#[derive(Debug, PartialEq)]
enum Admission {
    Admit,
    Refuse,
    /// Only the second screen knows whether the user has stopped its worker since.
    Ask,
}

/// Which screen a call uses, and how.
#[derive(Clone, Copy, PartialEq)]
enum Use {
    None,
    /// Only looks at the main screen.
    Look,
    /// Acts on the main screen, or opens something there.
    Main,
    /// Opens an app on it, which it would still do after a stop.
    Open,
    /// Asks about it or ends it, which it still answers after a stop.
    Manage,
    /// Looks or acts there, which it refuses itself after a stop.
    Act,
}

impl Use {
    fn reaches_second_screen(self) -> bool {
        !matches!(self, Self::None | Self::Look | Self::Main)
    }
}

/// Whether the two times are less than `span` apart. A call may have begun before another one ended,
/// and a clock that was set back must not hold an agent for longer.
fn within(then: u64, now: u64, span: u64) -> bool {
    now.abs_diff(then) < span
}

impl UserStops {
    fn admit(&mut self, caller: &str, touches: Use, now_ms: u64) -> Admission {
        if self.holds_back(caller, now_ms) {
            self.tell(caller, now_ms);
            return Admission::Refuse;
        }
        self.stopped.remove(caller);
        match &self.worker {
            Some(worker) if worker == caller => {
                if touches == Use::Act {
                    Admission::Admit
                } else {
                    Admission::Ask
                }
            }
            _ if !touches.reaches_second_screen() => Admission::Admit,
            _ => Admission::Ask,
        }
    }

    fn holds_back(&self, caller: &str, now_ms: u64) -> bool {
        match self.stopped.get(caller) {
            Some(Stop::Pressed { at_ms }) => within(*at_ms, now_ms, STOP_MS),
            Some(Stop::Told { at_ms }) => within(*at_ms, now_ms, TOLD_MS),
            None => false,
        }
    }

    /// The call answered with the stop is the one that counts, not those that follow it closely.
    fn tell(&mut self, caller: &str, now_ms: u64) {
        let told = matches!(self.stopped.get(caller), Some(Stop::Told { .. }));
        if !(told && self.holds_back(caller, now_ms)) {
            self.stopped
                .insert(caller.to_owned(), Stop::Told { at_ms: now_ms });
        }
    }

    /// The second screen answered that the user stopped it: that was for whoever worked there.
    fn stop_worker(&mut self, now_ms: u64) -> Option<MainNotice> {
        let worker = self.worker.take()?;
        let notice = self.leave_main(&worker);
        self.stopped.insert(worker, Stop::Pressed { at_ms: now_ms });
        notice
    }

    fn leave_main(&mut self, caller: &str) -> Option<MainNotice> {
        self.on_main
            .take_if(|worker| worker.caller == caller)
            .map(|_| MainNotice::Over)
    }

    /// The user pressed Stop in the notification. Returns the agent that was at work there.
    fn stop_main_worker(&mut self, now_ms: u64) -> Option<String> {
        let worker = self.on_main.take()?;
        self.stopped
            .insert(worker.caller.clone(), Stop::Pressed { at_ms: now_ms });
        Some(worker.caller)
    }

    /// Follows the agent on the main screen.
    fn worked_on_main(&mut self, caller: &str, now_ms: u64) -> Option<MainNotice> {
        // Stopped while this call ran.
        if self.stopped.contains_key(caller) {
            return None;
        }
        let known = self
            .on_main
            .as_ref()
            .filter(|worker| worker.caller == caller)
            .and_then(|worker| worker.notified_ms);
        let due = match known {
            Some(notified) if within(notified, now_ms, NOTICE_RENEWAL_MS) => None,
            Some(notified) => Some(within(notified, now_ms, NOTICE_LIFETIME_MS)),
            None => Some(false),
        };
        self.on_main = Some(MainWorker {
            caller: caller.to_owned(),
            notified_ms: if due.is_some() { Some(now_ms) } else { known },
        });
        due.map(|renewal| MainNotice::Due { renewal })
    }

    /// A look is no work of its own, so it only keeps the notice that stands.
    fn looked_at_main(&mut self, caller: &str, now_ms: u64) -> Option<MainNotice> {
        let notified = self
            .on_main
            .as_ref()
            .filter(|worker| worker.caller == caller)?
            .notified_ms?;
        within(notified, now_ms, NOTICE_LIFETIME_MS)
            .then(|| self.worked_on_main(caller, now_ms))
            .flatten()
    }

    fn settle(
        &mut self,
        caller: &str,
        touches: Use,
        outcome: Outcome,
        now_ms: u64,
    ) -> Option<MainNotice> {
        match outcome {
            Outcome::Stopped => {
                self.worker = None;
                self.tell(caller, now_ms);
                self.leave_main(caller)
            }
            Outcome::Served if matches!(touches, Use::Open | Use::Act) => {
                self.worker = Some(caller.to_owned());
                self.leave_main(caller)
            }
            Outcome::Served if touches == Use::Main => self.worked_on_main(caller, now_ms),
            Outcome::Served if touches == Use::Look => self.looked_at_main(caller, now_ms),
            _ => None,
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
        ToolFailure::Settled(error) | ToolFailure::ScreenMovedOn { error, .. } => {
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
    agent: Option<String>,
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
            if crate::visual::is_for_second_screen(core, &core.capability_snapshot()?, call)? =>
        {
            Use::Act
        }
        PublicPayload::Visual {
            call: VisualCall::Observe(_),
        } => Use::Look,
        PublicPayload::Visual {
            call: VisualCall::Interact(_) | VisualCall::Sequence(_) | VisualCall::ReadList(_),
        } => Use::Main,
        PublicPayload::Android {
            call: AndroidCall::Launch(AndroidLaunchInput::Package { screen, .. }),
        } if crate::visual::works_on_second_screen(
            core,
            &core.capability_snapshot()?,
            *screen,
        )? =>
        {
            Use::Open
        }
        PublicPayload::Android {
            call: AndroidCall::Launch(_) | AndroidCall::Intent(_),
        } => Use::Main,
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
        agent: request.agent.clone(),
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
        PublicCall {
            request_id: new_uuid()?,
            caller: request.caller.clone(),
            agent: request.agent.clone(),
            payload_sha256: sha256,
            timestamp: timestamp.to_owned(),
            now_ms,
        },
        call,
    )
    .await;
    match answer {
        Err(failure) if is_stop(&failure) => {
            let (notice, admission) = {
                let mut stops = stops(core)?;
                let notice = stops.stop_worker(now_ms);
                (notice, stops.admit(caller, guarded.touches, now_ms))
            };
            if notice.is_some() {
                core.host_control().agent_on_main_screen(None);
            }
            if admission == Admission::Refuse {
                return Err(refused());
            }
            Ok(Some(guarded))
        }
        // What keeps the second screen from answering is the answer to a call meant for it.
        Err(failure) if guarded.touches.reaches_second_screen() => Err(match failure {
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

/// Stops the agent that works on the main screen, as the user asked at `now_ms`, on the clock of the
/// calls.
pub fn stop_main_screen_agent<P, A, E, C, H>(
    core: &RuntimeCore<P, A, E, C, H>,
    now_ms: u64,
) -> Result<(), DomainError>
where
    P: PersistencePort + 'static,
    A: ArtifactPort + 'static,
    E: ExecutionPort + 'static,
    C: CapabilityPort + 'static,
    H: HostControlPort + 'static,
{
    let stopped = stops(core)?.stop_main_worker(now_ms);
    if let Some(caller) = stopped {
        core.execution_port().stop_main_screen(&caller);
    }
    Ok(())
}

/// Refuses a call that was admitted but has not reached the screen yet, once the user has stopped its
/// agent: only what runs there can be told by [`stop_main_screen_agent`].
pub(crate) fn still_wanted<P, A, E, C, H>(
    core: &RuntimeCore<P, A, E, C, H>,
    caller: Option<&str>,
) -> Result<(), ToolFailure> {
    let stops = stops(core)?;
    // Admission forgets an older stop, so one that is here came later, whichever call was told of it.
    if caller.is_some_and(|caller| stops.stopped.contains_key(caller)) {
        return Err(refused());
    }
    Ok(())
}

/// Where agents were at work.
pub(crate) struct LeftScreens {
    pub second_screen: bool,
    pub main_screen: bool,
}

impl<P, A, E, C, H> RuntimeCore<P, A, E, C, H> {
    /// Forgets who works on the screens, because nobody does any more.
    pub(crate) fn leave_screens(&self) -> Result<LeftScreens, DomainError> {
        let mut stops = stops(self)?;
        Ok(LeftScreens {
            second_screen: stops.worker.take().is_some(),
            main_screen: stops.on_main.take().is_some(),
        })
    }
}

/// Has the agent's next step on the main screen follow what the user now wants to stop it with.
pub fn stop_choice_changed<P, A, E, C, H>(
    core: &RuntimeCore<P, A, E, C, H>,
) -> Result<(), DomainError> {
    if let Some(worker) = &mut stops(core)?.on_main {
        worker.notified_ms = None;
    }
    Ok(())
}

impl Guarded {
    /// The notice stands from the beginning of work on the main screen, so that the user can stop the
    /// first step too, and until its end, however long it takes.
    pub(crate) async fn accompany<P, A, E, C, H, T>(
        &self,
        core: &RuntimeCore<P, A, E, C, H>,
        work: impl Future<Output = T>,
    ) -> T
    where
        P: PersistencePort + 'static,
        A: ArtifactPort + 'static,
        E: ExecutionPort + 'static,
        C: CapabilityPort + 'static,
        H: HostControlPort + 'static,
    {
        if self.touches != Use::Main {
            return work.await;
        }
        let mut work = std::pin::pin!(work);
        loop {
            let notice = core
                .user_stops
                .lock()
                .ok()
                .and_then(|mut stops| stops.worked_on_main(&self.caller, self.now_ms()));
            self.tell_user(core.host_control(), notice);
            tokio::select! {
                biased;
                done = &mut work => return done,
                () = tokio::time::sleep(std::time::Duration::from_millis(NOTICE_RENEWAL_MS)) => {}
            }
        }
    }

    /// On the clock of the calls.
    fn now_ms(&self) -> u64 {
        let elapsed = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.now_ms.saturating_add(elapsed)
    }

    fn tell_user(&self, host: &impl HostControlPort, notice: Option<MainNotice>) {
        match notice {
            Some(MainNotice::Due { renewal }) => {
                host.agent_on_main_screen(Some(MainScreenNotice {
                    agent: self.agent.clone(),
                    renewal,
                    lifetime_ms: NOTICE_LIFETIME_MS,
                }));
            }
            Some(MainNotice::Over) => host.agent_on_main_screen(None),
            None => {}
        }
    }

    pub(crate) fn settle<P, A, E, C, H>(
        self,
        core: &RuntimeCore<P, A, E, C, H>,
        result: &Result<serde_json::Value, ToolFailure>,
    ) where
        P: PersistencePort + 'static,
        A: ArtifactPort + 'static,
        E: ExecutionPort + 'static,
        C: CapabilityPort + 'static,
        H: HostControlPort + 'static,
    {
        let outcome = match result {
            Ok(_) => Outcome::Served,
            Err(failure) if is_stop(failure) => Outcome::Stopped,
            Err(_) => Outcome::Failed,
        };
        // Only an observation answers with a screen. One that named none may have waited, and found the
        // other one by then.
        let screen = result.as_ref().ok().and_then(|result| {
            serde_json::from_value::<contract::VisualScreen>(result.get("screen")?.clone()).ok()
        });
        let touches = match screen {
            Some(contract::VisualScreen::Main) => Use::Look,
            Some(contract::VisualScreen::Second) => Use::Act,
            None => self.touches,
        };
        let notice = core
            .user_stops
            .lock()
            .ok()
            .and_then(|mut stops| stops.settle(&self.caller, touches, outcome, self.now_ms()));
        self.tell_user(core.host_control(), notice);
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
    fn a_stopped_agent_is_told_once_with_the_calls_beside_it() {
        let mut stops = working(1_000);
        assert_eq!(stops.admit("gemini", Use::Act, 2_000), Admission::Admit);
        // A command does not reach the second screen, so the screen is asked first.
        assert_eq!(stops.admit("gemini", Use::None, 2_000), Admission::Ask);
        stops.stop_worker(2_000);
        assert_eq!(stops.admit("gemini", Use::None, 2_000), Admission::Refuse);
        // Further calls do not make it last longer.
        assert_eq!(stops.admit("gemini", Use::None, 3_000), Admission::Refuse);
        assert_eq!(stops.admit("gemini", Use::Open, 4_999), Admission::Refuse);
        assert_eq!(stops.admit("gemini", Use::None, 5_000), Admission::Admit);
        assert_eq!(stops.admit("gemini", Use::Act, 5_000), Admission::Ask);

        // It may first call a while after the stop, and is told then.
        let mut stops = working(1_000);
        stops.stop_worker(2_000);
        assert_eq!(stops.admit("gemini", Use::None, 31_999), Admission::Refuse);
        assert_eq!(stops.admit("gemini", Use::None, 34_998), Admission::Refuse);
        assert_eq!(stops.admit("gemini", Use::None, 34_999), Admission::Admit);
    }

    #[test]
    fn a_stop_the_second_screen_tells_itself_counts_as_told() {
        let mut stops = working(1_000);
        stops.settle("gemini", Use::Act, Outcome::Stopped, 2_000);
        // A second call that it interrupted ends a little later.
        stops.settle("gemini", Use::Act, Outcome::Stopped, 4_000);
        assert_eq!(stops.admit("gemini", Use::None, 4_999), Admission::Refuse);
        assert_eq!(stops.admit("gemini", Use::None, 5_000), Admission::Admit);
    }

    #[test]
    fn only_the_agent_that_worked_there_is_stopped() {
        let mut stops = working(1_000);
        assert_eq!(stops.admit("chatgpt", Use::None, 2_000), Admission::Admit);
        // Asking about the screen does not make it another agent's.
        stops.settle("chatgpt", Use::Manage, Outcome::Served, 2_000);
        assert_eq!(stops.admit("chatgpt", Use::Act, 2_000), Admission::Ask);
        stops.stop_worker(3_000);
        assert_eq!(stops.admit("chatgpt", Use::None, 3_000), Admission::Admit);
        assert_eq!(stops.admit("gemini", Use::None, 3_000), Admission::Refuse);
    }

    #[test]
    fn the_main_screen_has_a_stop_of_its_own() {
        let mut stops = UserStops::default();
        let act = |stops: &mut UserStops, now_ms| {
            assert_eq!(stops.admit("gemini", Use::Main, now_ms), Admission::Admit);
            stops.settle("gemini", Use::Main, Outcome::Served, now_ms)
        };
        // Told at once, renewed while the work goes on, and new once the last one has run out.
        assert_eq!(
            act(&mut stops, 1_000),
            Some(MainNotice::Due { renewal: false })
        );
        assert_eq!(act(&mut stops, 2_000), None);
        assert_eq!(
            act(&mut stops, 6_000),
            Some(MainNotice::Due { renewal: true })
        );
        // The user chose another way to stop it.
        stops.on_main.as_mut().unwrap().notified_ms = None;
        assert_eq!(
            act(&mut stops, 31_000),
            Some(MainNotice::Due { renewal: false })
        );
        assert_eq!(act(&mut stops, 31_000), None);
        assert_eq!(
            act(&mut stops, 31_000 + NOTICE_LIFETIME_MS),
            Some(MainNotice::Due { renewal: false })
        );

        // Pressed while a call runs, it holds although that call still succeeds.
        let now = 152_000;
        assert_eq!(stops.stop_main_worker(now).as_deref(), Some("gemini"));
        assert_eq!(
            stops.settle("gemini", Use::Main, Outcome::Served, now),
            None
        );
        assert_eq!(stops.stop_main_worker(now), None);
        assert_eq!(stops.admit("gemini", Use::None, now + 1), Admission::Refuse);
        assert_eq!(stops.admit("chatgpt", Use::Main, now), Admission::Admit);
        assert_eq!(
            stops.admit("gemini", Use::Main, now + 1 + TOLD_MS),
            Admission::Admit
        );
    }

    #[test]
    fn looking_at_the_main_screen_is_no_work_there() {
        let mut stops = UserStops::default();
        let look = |stops: &mut UserStops, now_ms| {
            stops.settle("gemini", Use::Look, Outcome::Served, now_ms)
        };
        assert_eq!(look(&mut stops, 1_000), None);
        assert_eq!(stops.stop_main_worker(1_000), None);

        // Between two steps it belongs to the work.
        stops.settle("gemini", Use::Main, Outcome::Served, 2_000);
        assert_eq!(look(&mut stops, 3_000), None);
        assert_eq!(
            look(&mut stops, 2_000 + NOTICE_RENEWAL_MS),
            Some(MainNotice::Due { renewal: true })
        );
        // Once the notice has gone, it does not bring it back.
        let gone = 2_000 + NOTICE_RENEWAL_MS + NOTICE_LIFETIME_MS;
        assert_eq!(look(&mut stops, gone), None);
        assert_eq!(
            stops.settle("chatgpt", Use::Look, Outcome::Served, gone),
            None
        );
    }

    #[test]
    fn the_stop_on_the_main_screen_goes_once_the_agent_works_elsewhere() {
        let on_main = || {
            let mut stops = UserStops::default();
            stops.settle("gemini", Use::Main, Outcome::Served, 1_000);
            stops
        };
        let mut stops = on_main();
        assert_eq!(
            stops.settle("chatgpt", Use::Open, Outcome::Served, 2_000),
            None
        );
        assert_eq!(
            stops.settle("gemini", Use::Open, Outcome::Failed, 2_000),
            None
        );
        assert_eq!(
            stops.settle("gemini", Use::Open, Outcome::Served, 3_000),
            Some(MainNotice::Over)
        );
        assert_eq!(stops.stop_main_worker(4_000), None);

        // Stopping one agent on the second screen leaves the other one's.
        let mut stops = on_main();
        assert_eq!(
            stops.settle("chatgpt", Use::Act, Outcome::Stopped, 2_000),
            None
        );
        assert_eq!(
            stops.settle("gemini", Use::Act, Outcome::Stopped, 2_000),
            Some(MainNotice::Over)
        );
        let mut stops = working(500);
        stops.settle("gemini", Use::Main, Outcome::Served, 1_000);
        assert_eq!(stops.stop_worker(1_000), Some(MainNotice::Over));
    }

    #[test]
    fn a_stop_does_not_reach_a_later_turn() {
        let mut stops = working(1_000);
        stops.stop_worker(2_000);
        assert_eq!(
            stops.admit("gemini", Use::None, 2_000 + STOP_MS),
            Admission::Admit
        );
        // Neither does one from before the clock was set back.
        let mut stops = working(1_000_000);
        stops.settle("gemini", Use::Act, Outcome::Stopped, 1_000_000);
        assert_eq!(stops.admit("gemini", Use::None, 5_000), Admission::Admit);
    }
}
