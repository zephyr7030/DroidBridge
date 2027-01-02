use crate::automation_execution::AUTOMATION_ADMISSION_BYTES;
use crate::{
    AdmittedExecution, AdvisedReason, ArtifactPort, AutomationClock, CapabilityPort,
    CapabilitySnapshot, ExecutionOutcome, ExecutionPayload, ExecutionPort, ExecutorRecord,
    HostControlPort, NetworkDefaultChangedEvent, NetworkDefaultEventPlane,
    NetworkDefaultEventSource, NetworkDefaultSourceRegistration, NetworkDefaultSubscription,
    NetworkEventDelivery, NotificationEvents, PersistencePort, RESERVE_FLOOR_BYTES,
    RETAINED_MUTATION_RECORD_BYTES, RETAINED_RESULT_LIMIT_BYTES, RecoveryProof,
    RetainedMutationRecord, RuntimeState, STORE_LIMIT_BYTES, SYNCHRONOUS_RECORD_BYTES,
    SynchronousExecutionRecord, SynchronousExecutionState, TASK_RECORD_BYTES, TaskOrigin,
    TaskRecord,
};
use chrono::{DateTime, Utc};
use contract::{
    ErrorCode, ErrorDetailValue, MotherTool, PublicError, RequestId, RuntimeReadiness,
    TaskControlCall, TaskId, TaskListResult, TaskSnapshot, TaskState, TaskSummary, UuidV4,
};
use domain::{
    DedupDecision, DomainError, ExecutorRequest, MAX_QUEUED_TASKS, MAX_RUNNING_TASKS,
    REQUEST_RETENTION_MS, TaskEvent, TaskLifecycle,
};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{
        Arc, Mutex as StdMutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::{Mutex, Notify, Semaphore, watch};

/// The reasons of a canonical commit or read the store refused for I/O; the settlement retry keys
/// on them.
const STORE_WRITE_FAILED: &str = "canonical store write failed";
const STORE_READ_FAILED: &str = "canonical store read failed";
const STORE_RETRY_INITIAL: std::time::Duration = std::time::Duration::from_millis(500);
const STORE_RETRY_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

const MAX_TERMINAL_TASKS: usize = 500;
const TASK_HISTORY_RETENTION_MS: u64 = 7 * 86_400_000;

#[derive(Clone, Debug)]
pub struct TaskAdmission {
    pub request_id: RequestId,
    /// Who asked for it, by the name the user knows; the App itself has none.
    pub agent: Option<String>,
    pub payload_sha256: String,
    pub task_id: TaskId,
    pub execution_id: UuidV4,
    pub tool: MotherTool,
    pub action: String,
    pub route: ExecutorRequest,
    pub payload: ExecutionPayload,
    pub created_at: String,
    pub settlement_bound_bytes: u64,
    pub now_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TaskAdmissionResult {
    Admitted(TaskSnapshot),
    Replay(TaskSnapshot),
}

#[derive(Clone, Debug)]
pub struct SynchronousAdmission {
    pub request_id: RequestId,
    pub payload_sha256: String,
    pub execution_id: UuidV4,
    pub operation: String,
    pub route: ExecutorRequest,
    pub payload: ExecutionPayload,
    pub settlement_bound_bytes: u64,
    pub now_ms: u64,
}

pub struct RuntimeCore<P, A, E, C, H> {
    persistence: Arc<P>,
    artifacts: Arc<A>,
    executions: Arc<E>,
    capabilities: Arc<C>,
    host_control: Arc<H>,
    mutation: Arc<Mutex<()>>,
    leaf_permits: Arc<Semaphore>,
    synchronous_waiters: Arc<StdMutex<BTreeMap<String, watch::Sender<()>>>>,
    network_events: NetworkDefaultEventPlane,
    network_event_source: Arc<StdMutex<Option<Arc<dyn NetworkDefaultEventSource>>>>,
    notification_events: NotificationEvents,
    automation_cancellations: Arc<StdMutex<BTreeMap<String, Arc<crate::AutomationCancellation>>>>,
    canonical_changes: Arc<Notify>,
    /// The last committed revision, for those who wait for a Task to end.
    commits: watch::Sender<u64>,
    /// The last canonical write failed and none has succeeded since.
    store_failed: Arc<AtomicBool>,
    /// Changed and read under the mutation lock, so nothing is admitted once it is closed.
    admission_open: Arc<AtomicBool>,
    pause: Option<crate::Pause>,
    pub(crate) user_stops: Arc<StdMutex<crate::user_stop::UserStops>>,
}

impl<P, A, E, C, H> Clone for RuntimeCore<P, A, E, C, H> {
    fn clone(&self) -> Self {
        Self {
            persistence: Arc::clone(&self.persistence),
            artifacts: Arc::clone(&self.artifacts),
            executions: Arc::clone(&self.executions),
            capabilities: Arc::clone(&self.capabilities),
            host_control: Arc::clone(&self.host_control),
            mutation: Arc::clone(&self.mutation),
            leaf_permits: Arc::clone(&self.leaf_permits),
            synchronous_waiters: Arc::clone(&self.synchronous_waiters),
            network_events: self.network_events.clone(),
            network_event_source: Arc::clone(&self.network_event_source),
            notification_events: self.notification_events.clone(),
            automation_cancellations: Arc::clone(&self.automation_cancellations),
            canonical_changes: Arc::clone(&self.canonical_changes),
            commits: self.commits.clone(),
            store_failed: Arc::clone(&self.store_failed),
            admission_open: Arc::clone(&self.admission_open),
            pause: self.pause.clone(),
            user_stops: Arc::clone(&self.user_stops),
        }
    }
}

impl<P, A, E, C, H> RuntimeCore<P, A, E, C, H>
where
    P: PersistencePort + 'static,
    A: ArtifactPort + 'static,
    E: ExecutionPort + 'static,
    C: CapabilityPort + 'static,
    H: HostControlPort + 'static,
{
    pub fn new(
        persistence: P,
        artifacts: A,
        executions: E,
        capabilities: C,
        host_control: H,
    ) -> Self {
        Self {
            persistence: Arc::new(persistence),
            artifacts: Arc::new(artifacts),
            executions: Arc::new(executions),
            capabilities: Arc::new(capabilities),
            host_control: Arc::new(host_control),
            mutation: Arc::new(Mutex::new(())),
            leaf_permits: Arc::new(Semaphore::new(MAX_RUNNING_TASKS as usize)),
            synchronous_waiters: Arc::new(StdMutex::new(BTreeMap::new())),
            network_events: NetworkDefaultEventPlane::new(),
            network_event_source: Arc::new(StdMutex::new(None)),
            notification_events: NotificationEvents::new(""),
            automation_cancellations: Arc::new(StdMutex::new(BTreeMap::new())),
            canonical_changes: Arc::new(Notify::new()),
            commits: watch::Sender::new(0),
            store_failed: Arc::new(AtomicBool::new(false)),
            admission_open: Arc::new(AtomicBool::new(true)),
            pause: None,
            user_stops: Arc::default(),
        }
    }

    pub fn admission_open(&self) -> bool {
        self.admission_open.load(Ordering::SeqCst)
    }

    /// Closes admission for maintenance, to requests and Automations alike, once [idle] has shown
    /// that no work is left; nothing is admitted in between. A refusal leaves it open.
    pub async fn close_admission<T>(
        &self,
        idle: impl FnOnce() -> Result<T, DomainError>,
    ) -> Result<T, DomainError> {
        let _guard = self.mutation.lock().await;
        let proof = idle()?;
        self.admission_open.store(false, Ordering::SeqCst);
        Ok(proof)
    }

    pub fn reopen_admission(&self) {
        self.admission_open.store(true, Ordering::SeqCst);
        // The scheduler waits for this before it admits what came due meanwhile.
        self.canonical_changes.notify_one();
    }

    pub(crate) fn require_admission_open(&self) -> Result<(), DomainError> {
        if self.admission_open() {
            Ok(())
        } else {
            Err(DomainError::new(
                ErrorCode::HostTransitionPending,
                "Runtime maintenance is in progress",
            ))
        }
    }

    /// Writes the current canonical state unchanged once the last write failed, proving the store
    /// takes writes again; the successful commit lets the host restore readiness. A host loop
    /// calls it, and a failed probe is that loop's failed pass.
    pub async fn recover_store(&self) -> Result<(), DomainError> {
        if !self.store_failed.load(Ordering::Acquire) {
            return Ok(());
        }
        self.state_transition(|_, _| Ok(((), true))).await
    }

    /// Repeats a settlement whose outcome is known until the store takes it. Only a canonical read
    /// or write that failed is repeated; any other error is the settlement's own answer. It ends
    /// with this instance, whose successor's recovery then settles what is left.
    pub(crate) async fn until_stored<T, F, Fut>(&self, mut attempt: F) -> Result<T, DomainError>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<T, DomainError>>,
    {
        let mut delay = STORE_RETRY_INITIAL;
        loop {
            match attempt().await {
                Err(error) if store_failed(&error) => {
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(STORE_RETRY_LIMIT);
                }
                answer => return answer,
            }
        }
    }

    /// The coalescing signal raised after every committed canonical state change, and by a host
    /// whose readiness changed without a commit. Its single consumer, the Automation scheduler,
    /// re-reads due eligibility on it (S-LIFE-003), so no consumer polls the store.
    pub fn canonical_changes(&self) -> Arc<Notify> {
        Arc::clone(&self.canonical_changes)
    }

    /// Registers the in-memory wake-up of one running AutomationExecution. The durable Task
    /// cancel request remains the truth; the registration only lets the execution observe it.
    pub(crate) fn register_automation_cancellation(
        &self,
        execution_id: &UuidV4,
    ) -> Result<Arc<crate::AutomationCancellation>, DomainError> {
        let mut registry = self.automation_cancellations.lock().map_err(|_| {
            DomainError::new(
                ErrorCode::InternalError,
                "Automation cancellation registry lock failed",
            )
        })?;
        Ok(Arc::clone(
            registry
                .entry(execution_id.as_str().to_owned())
                .or_default(),
        ))
    }

    pub(crate) fn release_automation_cancellation(&self, execution_id: &UuidV4) {
        if let Ok(mut registry) = self.automation_cancellations.lock() {
            registry.remove(execution_id.as_str());
        }
    }

    fn request_automation_cancellation(&self, execution_id: &UuidV4) {
        if let Ok(registry) = self.automation_cancellations.lock()
            && let Some(cancellation) = registry.get(execution_id.as_str())
        {
            cancellation.request();
        }
    }

    pub fn with_pause(mut self, pause: crate::Pause) -> Self {
        self.pause = Some(pause);
        self
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.pause.as_ref().is_some_and(crate::Pause::keeps_out)
    }

    pub(crate) fn passes_over(&self, due: DateTime<Utc>, now: DateTime<Utc>) -> bool {
        self.pause
            .as_ref()
            .is_some_and(|pause| pause.passes_over(due, now))
    }

    /// Taken before the pause is stored and given to [`crate::end_all_work`].
    pub fn hold_for_pause(&self) -> Option<crate::PauseHold> {
        self.pause.as_ref().map(crate::Pause::hold)
    }

    /// Asked under the mutation lock, so work admitted before the pause is there for it to end.
    fn require_unpaused(&self, payload: &ExecutionPayload) -> Result<(), DomainError> {
        if self.is_paused() && !crate::pause::only_ends(payload) {
            return Err(crate::pause::paused());
        }
        Ok(())
    }

    pub fn with_notification_events(mut self, events: NotificationEvents) -> Self {
        self.notification_events = events;
        self
    }

    pub const fn notification_events(&self) -> &NotificationEvents {
        &self.notification_events
    }

    pub fn with_network_default_event_source(
        mut self,
        source: Arc<dyn NetworkDefaultEventSource>,
    ) -> Self {
        self.network_event_source = Arc::new(StdMutex::new(Some(source)));
        self
    }

    pub fn subscribe_network_default_events(
        &self,
    ) -> Result<NetworkDefaultSubscription, DomainError> {
        let fence = self.capabilities.current()?.fence;
        let source = self
            .network_event_source
            .lock()
            .map_err(|_| DomainError::new(ErrorCode::InternalError, "network source lock failed"))?
            .clone()
            .ok_or_else(|| {
                DomainError::new(
                    ErrorCode::CapabilityUnavailable,
                    "network event source is unavailable",
                )
            })?;
        self.network_events.subscribe(fence, source)
    }

    pub fn observe_network_default_event(
        &self,
        registration: NetworkDefaultSourceRegistration,
        event: NetworkDefaultChangedEvent,
    ) -> Result<NetworkEventDelivery, DomainError> {
        if self.capabilities.current()?.fence != registration.fence {
            return Ok(NetworkEventDelivery::IgnoredStale);
        }
        self.network_events.observe(registration, event)
    }

    pub fn network_default_event_plane(&self) -> &NetworkDefaultEventPlane {
        &self.network_events
    }

    pub fn artifact_port(&self) -> &A {
        self.artifacts.as_ref()
    }

    pub(crate) fn execution_port(&self) -> &E {
        self.executions.as_ref()
    }

    pub(crate) fn host_control(&self) -> &H {
        self.host_control.as_ref()
    }

    pub(crate) fn capability_snapshot(&self) -> Result<CapabilitySnapshot, DomainError> {
        self.capabilities.current()
    }

    pub async fn run_synchronous(
        &self,
        admission: SynchronousAdmission,
        called_at: String,
        called_at_ms: u64,
    ) -> Result<serde_json::Value, PublicError> {
        let clock = CallClock::start(called_at, called_at_ms);
        let (execution, permit) = loop {
            let wait_for_terminal;
            {
                let _guard = self.mutation.lock().await;
                let mut state = self
                    .persistence
                    .load()
                    .map_err(|error| domain_error(&error, &admission.operation))?;
                if prune_requests(&mut state, admission.now_ms) {
                    state.used_bytes = self
                        .persistence
                        .measure(&state)
                        .map_err(|error| domain_error(&error, &admission.operation))?;
                }
                match decide(
                    &mut state,
                    &admission.request_id,
                    admission.payload_sha256.clone(),
                    admission.now_ms,
                )
                .map_err(|error| domain_error(&error, &admission.operation))?
                {
                    DedupDecision::Replay => {
                        let existing = state
                            .synchronous_executions
                            .iter()
                            .find(|record| record.request_id == admission.request_id)
                            .ok_or_else(|| {
                                public_error(ErrorCode::InternalError, &admission.operation, false)
                            })?;
                        if existing.state.is_terminal() {
                            return synchronous_result(existing);
                        }
                        let receiver = self
                            .synchronous_waiters
                            .lock()
                            .expect("synchronous waiter lock")
                            .get(admission.request_id.as_str())
                            .ok_or_else(|| {
                                public_error(ErrorCode::InternalError, &admission.operation, false)
                            })?
                            .subscribe();
                        wait_for_terminal = receiver;
                    }
                    DedupDecision::Admit => {
                        self.require_admission_open()
                            .and_then(|()| self.require_unpaused(&admission.payload))
                            .map_err(|error| domain_error(&error, &admission.operation))?;
                        let permit = self
                            .leaf_permits
                            .try_acquire()
                            .map_err(|_| busy_error(&admission.operation))?;
                        let capability = self
                            .capabilities
                            .current()
                            .map_err(|error| domain_error(&error, &admission.operation))?;
                        require_ready(capability.context.readiness)
                            .map_err(|error| domain_error(&error, &admission.operation))?;
                        let executor = crate::resolve_execution(&capability, admission.route)
                            .map_err(|error| domain_error(&error, &admission.operation))?;
                        let reservation = admission.settlement_bound_bytes.max(RESERVE_FLOOR_BYTES);
                        let growth = payload_bytes(&admission.payload)
                            .map_err(|error| domain_error(&error, &admission.operation))?
                            .saturating_add(SYNCHRONOUS_RECORD_BYTES);
                        if !self
                            .make_room(&mut state, growth.saturating_add(reservation))
                            .map_err(|error| domain_error(&error, &admission.operation))?
                        {
                            return Err(busy_error(&admission.operation));
                        }
                        let execution = AdmittedExecution {
                            execution_id: admission.execution_id.clone(),
                            task_id: None,
                            executor: ExecutorRecord::from(&executor),
                            payload: admission.payload.clone(),
                        };
                        state.used_bytes =
                            state.used_bytes.checked_add(growth).ok_or_else(|| {
                                public_error(ErrorCode::ResourceLimit, &admission.operation, false)
                            })?;
                        state.reserved_bytes = state
                            .reserved_bytes
                            .checked_add(reservation)
                            .ok_or_else(|| {
                                public_error(ErrorCode::ResourceLimit, &admission.operation, false)
                            })?;
                        state
                            .synchronous_executions
                            .push(SynchronousExecutionRecord {
                                request_id: admission.request_id.clone(),
                                execution_id: admission.execution_id.clone(),
                                operation: admission.operation.clone(),
                                state: SynchronousExecutionState::Running,
                                ended_at: None,
                                executor: execution.executor.clone(),
                                route: admission.route,
                                payload: Arc::new(admission.payload.clone()),
                                result: None,
                                error: None,
                                reserved_bytes: reservation,
                                terminal_bytes: 0,
                            });
                        let (sender, _) = watch::channel(());
                        self.synchronous_waiters
                            .lock()
                            .expect("synchronous waiter lock")
                            .insert(admission.request_id.as_str().to_owned(), sender);
                        if let Err(error) = self.commit(state) {
                            self.synchronous_waiters
                                .lock()
                                .expect("synchronous waiter lock")
                                .remove(admission.request_id.as_str());
                            return Err(domain_error(&error, &admission.operation));
                        }
                        break (execution, permit);
                    }
                    DedupDecision::BypassForTaskCancel => {
                        return Err(public_error(
                            ErrorCode::InternalError,
                            &admission.operation,
                            false,
                        ));
                    }
                }
            }
            let mut receiver = wait_for_terminal;
            let _ = receiver.changed().await;
        };

        let current_executor = self.capabilities.current().and_then(|current| {
            require_ready(current.context.readiness)?;
            crate::resolve_execution(&current, admission.route)
        });
        let (ended_at, terminal_at_ms) = clock.now();
        match current_executor {
            Ok(current) if ExecutorRecord::from(&current) == execution.executor => {}
            Ok(_) => {
                drop(permit);
                return self
                    .settle_synchronous(
                        &admission.request_id,
                        ExecutionOutcome::Failed {
                            error: public_error(
                                ErrorCode::StaleAuthority,
                                &admission.operation,
                                false,
                            ),
                            encoded_bytes: RESERVE_FLOOR_BYTES,
                        },
                        true,
                        ended_at,
                        terminal_at_ms,
                    )
                    .await;
            }
            Err(error) => {
                drop(permit);
                return self
                    .settle_synchronous(
                        &admission.request_id,
                        ExecutionOutcome::Failed {
                            error: domain_error(&error, &admission.operation),
                            encoded_bytes: RESERVE_FLOOR_BYTES,
                        },
                        true,
                        ended_at,
                        terminal_at_ms,
                    )
                    .await;
            }
        }
        let completion = self.executions.claim_and_start(execution.clone()).await;
        drop(permit);
        let (ended_at, terminal_at_ms) = clock.now();
        match completion {
            Ok(completion)
                if completion.fence.runtime_epoch == execution.executor.fence.runtime_epoch
                    && completion.fence.host_generation
                        == execution.executor.fence.host_generation
                    && completion.fence.runtime_instance_id
                        == execution.executor.fence.runtime_instance_id
                    && completion.capability_generation
                        == execution.executor.capability_generation =>
            {
                self.settle_synchronous(
                    &admission.request_id,
                    completion.outcome,
                    completion.cleanup_verified,
                    ended_at,
                    terminal_at_ms,
                )
                .await
            }
            Ok(completion) => {
                self.settle_synchronous(
                    &admission.request_id,
                    completion.outcome,
                    false,
                    ended_at,
                    terminal_at_ms,
                )
                .await
            }
            Err(failure) => {
                log_failure(&admission.operation, &failure);
                self.settle_synchronous(
                    &admission.request_id,
                    ExecutionOutcome::Failed {
                        error: domain_error(&failure.error, &admission.operation),
                        encoded_bytes: RESERVE_FLOOR_BYTES,
                    },
                    failure.cleanup_verified,
                    ended_at,
                    terminal_at_ms,
                )
                .await
            }
        }
    }

    pub async fn admit_task(
        &self,
        admission: TaskAdmission,
    ) -> Result<TaskAdmissionResult, DomainError> {
        let _guard = self.mutation.lock().await;
        let mut state = self.persistence.load()?;
        let mut pruned = prune_requests(&mut state, admission.now_ms);
        match decide(
            &mut state,
            &admission.request_id,
            admission.payload_sha256,
            admission.now_ms,
        )? {
            DedupDecision::Replay => {
                let existing = state
                    .tasks
                    .iter()
                    .find(|task| task.request_id() == Some(&admission.request_id))
                    .ok_or_else(|| {
                        DomainError::new(
                            ErrorCode::InternalError,
                            "retained Task request has no canonical Task",
                        )
                    })?;
                return Ok(TaskAdmissionResult::Replay(existing.snapshot()));
            }
            DedupDecision::Admit => {
                self.require_admission_open()?;
                self.require_unpaused(&admission.payload)?;
            }
            DedupDecision::BypassForTaskCancel => {
                return Err(DomainError::new(
                    ErrorCode::InternalError,
                    "Task admission cannot bypass dedup",
                ));
            }
        }
        pruned |= prune_task_history(&mut state, admission.now_ms)?;
        if pruned {
            state.used_bytes = self.persistence.measure(&state)?;
        }
        let pinned_tasks = state
            .tasks
            .iter()
            .filter(|task| task_is_pinned(&state, task, admission.now_ms))
            .count();
        if pinned_tasks >= MAX_TERMINAL_TASKS {
            return Err(DomainError::new(
                ErrorCode::ResourceLimit,
                "Task replay retention capacity is full",
            ));
        }
        let capability = self.capabilities.current()?;
        require_ready(capability.context.readiness)?;
        let executor = crate::resolve_execution(&capability, admission.route)?;
        let queued = state
            .tasks
            .iter()
            .filter(|task| task.state() == TaskState::Queued)
            .count();
        if queued >= MAX_QUEUED_TASKS as usize {
            return Err(DomainError::new(
                ErrorCode::ResourceLimit,
                "Task queue is full",
            ));
        }
        let reservation = admission.settlement_bound_bytes.max(RESERVE_FLOOR_BYTES);
        let growth = payload_bytes(&admission.payload)?.saturating_add(TASK_RECORD_BYTES);
        if !self.make_room(&mut state, growth.saturating_add(reservation))? {
            return Err(DomainError::new(
                ErrorCode::ResourceLimit,
                STORE_BUSY.reason,
            ));
        }
        let mut lifecycle = TaskLifecycle::new();
        lifecycle.apply(TaskEvent::Queue)?;
        state.used_bytes += growth;
        state.reserved_bytes += reservation;
        state.tasks.push(TaskRecord {
            task_id: admission.task_id,
            execution_id: admission.execution_id,
            lifecycle,
            tool: admission.tool,
            action: admission.action,
            created_at: admission.created_at,
            started_at: None,
            ended_at: None,
            waiting_reason: None,
            origin: TaskOrigin::Request {
                request_id: admission.request_id,
                agent: admission.agent,
                executor: ExecutorRecord::from(&executor),
                route: admission.route,
                payload: Box::new(admission.payload),
            },
            result: None,
            error: None,
            reserved_bytes: reservation,
        });
        let snapshot = state.tasks.last().expect("Task was appended").snapshot();
        self.commit(state)?;
        Ok(TaskAdmissionResult::Admitted(snapshot))
    }

    pub async fn run_task(
        &self,
        task_id: &TaskId,
        called_at: String,
        called_at_ms: u64,
    ) -> Result<TaskSnapshot, DomainError> {
        let clock = CallClock::start(called_at, called_at_ms);
        let permit =
            self.leaf_permits.acquire().await.map_err(|_| {
                DomainError::new(ErrorCode::InternalError, "execution permits closed")
            })?;
        let (started_at, terminal_at_ms) = clock.now();
        let (execution, completion) = {
            let _guard = self.mutation.lock().await;
            let mut state = self.persistence.load()?;
            let task_index = state
                .tasks
                .iter()
                .position(|task| &task.task_id == task_id)
                .ok_or_else(|| DomainError::new(ErrorCode::NotFound, "Task not found"))?;
            if state.tasks[task_index].lifecycle.is_terminal() {
                return Ok(state.tasks[task_index].snapshot());
            }
            if self.is_paused() {
                drop(_guard);
                drop(permit);
                return self
                    .cancel_task(task_id, settlement_instant()?, terminal_at_ms)
                    .await;
            }
            let TaskOrigin::Request {
                executor: admitted_executor,
                route,
                payload,
                ..
            } = state.tasks[task_index].origin.clone()
            else {
                return Err(DomainError::new(
                    ErrorCode::Unsupported,
                    "an AutomationExecution drives its own container Task",
                ));
            };
            let current = self.capabilities.current().and_then(|current| {
                require_ready(current.context.readiness)?;
                crate::resolve_execution(&current, route)
            });
            let current_executor = match current {
                Ok(executor) => executor,
                Err(error) => {
                    drop(_guard);
                    drop(permit);
                    return self
                        .settle(
                            task_id,
                            ExecutionOutcome::Failed {
                                error: domain_error(&error, "runtime.execution"),
                                encoded_bytes: RESERVE_FLOOR_BYTES,
                            },
                            true,
                            settlement_instant()?,
                            terminal_at_ms,
                        )
                        .await;
                }
            };
            if ExecutorRecord::from(&current_executor) != admitted_executor {
                drop(_guard);
                drop(permit);
                return self
                    .interrupt_before_execution(task_id, settlement_instant()?, terminal_at_ms)
                    .await;
            }
            state.tasks[task_index].lifecycle.apply(TaskEvent::Start)?;
            state.tasks[task_index].started_at = Some(started_at);
            let execution = AdmittedExecution {
                execution_id: state.tasks[task_index].execution_id.clone(),
                task_id: Some(state.tasks[task_index].task_id.clone()),
                executor: admitted_executor,
                payload: *payload,
            };
            self.commit(state)?;
            let completion = self.executions.claim_and_start(execution.clone());
            (execution, completion)
        };
        let completion = completion.await;
        let (_, terminal_at_ms) = clock.now();
        let completion = match completion {
            Ok(completion) => completion,
            Err(failure) => {
                drop(permit);
                log_failure("runtime.execution", &failure);
                let outcome = if failure.error.code == ErrorCode::Cancelled {
                    ExecutionOutcome::Cancelled {
                        error: public_error(ErrorCode::Cancelled, "runtime.execution", false),
                        encoded_bytes: RESERVE_FLOOR_BYTES,
                    }
                } else {
                    ExecutionOutcome::Failed {
                        error: domain_error(&failure.error, "runtime.execution"),
                        encoded_bytes: RESERVE_FLOOR_BYTES,
                    }
                };
                return self
                    .settle(
                        task_id,
                        outcome,
                        failure.cleanup_verified,
                        settlement_instant()?,
                        terminal_at_ms,
                    )
                    .await;
            }
        };
        drop(permit);
        if completion.fence.runtime_epoch != execution.executor.fence.runtime_epoch
            || completion.fence.host_generation != execution.executor.fence.host_generation
            || completion.fence.runtime_instance_id != execution.executor.fence.runtime_instance_id
            || completion.capability_generation != execution.executor.capability_generation
        {
            return self
                .interrupt_after_stale_completion(task_id, settlement_instant()?, terminal_at_ms)
                .await;
        }
        self.settle(
            task_id,
            completion.outcome,
            completion.cleanup_verified,
            settlement_instant()?,
            terminal_at_ms,
        )
        .await
    }

    pub async fn cancel_task(
        &self,
        task_id: &TaskId,
        ended_at: String,
        terminal_at_ms: u64,
    ) -> Result<TaskSnapshot, DomainError> {
        let (execution_id, operation) = {
            let _guard = self.mutation.lock().await;
            let mut state = self.persistence.load()?;
            let pruned = prune_task_history(&mut state, terminal_at_ms)?;
            let task_index = match state.tasks.iter().position(|task| &task.task_id == task_id) {
                Some(index) => index,
                None => {
                    if pruned {
                        self.commit(state)?;
                    }
                    return Err(DomainError::new(ErrorCode::NotFound, "Task not found"));
                }
            };
            if state.tasks[task_index].lifecycle.is_terminal() {
                let snapshot = state.tasks[task_index].snapshot();
                if pruned {
                    self.commit(state)?;
                }
                return Ok(snapshot);
            }
            // One that was asked before is told again: what it runs may not have heard of it.
            if !state.tasks[task_index].lifecycle.cancel_requested() {
                state.tasks[task_index]
                    .lifecycle
                    .apply(TaskEvent::RequestCancel)?;
            }
            if matches!(
                state.tasks[task_index].origin,
                TaskOrigin::AutomationExecution { .. }
            ) {
                // A queued AutomationExecution settles with its container Task in this commit; a
                // running one observes the durable cancel request (S-AUTO-002).
                let execution_id = state.tasks[task_index].execution_id.clone();
                if matches!(
                    state.tasks[task_index].state(),
                    TaskState::Created | TaskState::Queued
                ) {
                    let operation = task_operation(&state.tasks[task_index]);
                    crate::settle_automation_in_state(
                        &mut state,
                        &execution_id,
                        crate::AutomationExecutionOutcome::Cancelled(public_error(
                            ErrorCode::Cancelled,
                            &operation,
                            false,
                        )),
                        None,
                        &ended_at,
                    )?;
                }
                let snapshot = state
                    .task(task_id)
                    .map(TaskRecord::snapshot)
                    .ok_or_else(|| DomainError::new(ErrorCode::NotFound, "Task not found"))?;
                prune_task_history(&mut state, terminal_at_ms)?;
                self.commit(state)?;
                // Wake the running execution only after its cancel request is durable.
                self.request_automation_cancellation(&execution_id);
                return Ok(snapshot);
            }
            if matches!(
                state.tasks[task_index].state(),
                TaskState::Created | TaskState::Queued
            ) {
                let operation = task_operation(&state.tasks[task_index]);
                let error = public_error(ErrorCode::Cancelled, &operation, false);
                let terminal_growth = encoded_cancel_terminal_bytes(&ended_at, &error)?;
                let reservation = state.tasks[task_index].reserved_bytes;
                if terminal_growth > reservation {
                    return Err(DomainError::new(
                        ErrorCode::ResourceLimit,
                        "Task cancellation exceeds its settlement reservation",
                    ));
                }
                state.tasks[task_index]
                    .lifecycle
                    .apply(TaskEvent::SettleCancellation {
                        cleanup_verified: true,
                    })?;
                state.tasks[task_index].ended_at = Some(ended_at);
                state.tasks[task_index].error = Some(error);
                let request_id = state.tasks[task_index].request_id().cloned();
                state.used_bytes =
                    state
                        .used_bytes
                        .checked_add(terminal_growth)
                        .ok_or_else(|| {
                            DomainError::new(ErrorCode::ResourceLimit, "store size overflow")
                        })?;
                state.reserved_bytes =
                    state
                        .reserved_bytes
                        .checked_sub(reservation)
                        .ok_or_else(|| {
                            DomainError::new(ErrorCode::InternalError, "reservation underflow")
                        })?;
                if let Some(request_id) = &request_id {
                    state.dedup.settle(request_id, terminal_at_ms)?;
                }
                let snapshot = state.tasks[task_index].snapshot();
                prune_task_history(&mut state, terminal_at_ms)?;
                self.commit(state)?;
                return Ok(snapshot);
            }
            let execution_id = state.tasks[task_index].execution_id.clone();
            let operation = task_operation(&state.tasks[task_index]);
            self.commit(state)?;
            (execution_id, operation)
        };
        let cancel_outcome = self.executions.cancel(&execution_id).await.map_err(|_| {
            DomainError::new(
                ErrorCode::CancelFailed,
                "owning executor could not complete cancellation",
            )
        })?;
        match cancel_outcome {
            crate::ExecutionCancelOutcome::Cancelled { cleanup_verified } => {
                let error = public_error(ErrorCode::Cancelled, &operation, false);
                let encoded_bytes = encoded_cancel_terminal_bytes(&ended_at, &error)?;
                self.settle(
                    task_id,
                    ExecutionOutcome::Cancelled {
                        error,
                        encoded_bytes,
                    },
                    cleanup_verified,
                    ended_at,
                    terminal_at_ms,
                )
                .await
            }
            crate::ExecutionCancelOutcome::CompletionWon => {
                self.await_task_end(task_id, terminal_at_ms, std::time::Duration::from_secs(5))
                    .await;
                let snapshot = self.get_task(task_id, terminal_at_ms).await?;
                if snapshot.ended_at.is_none() {
                    return Err(DomainError::new(
                        ErrorCode::IoError,
                        "completed execution did not settle its Task",
                    ));
                }
                Ok(snapshot)
            }
        }
    }

    pub async fn recover_old_instance(
        &self,
        old_instance_id: &UuidV4,
        ended_at: String,
        terminal_at_ms: u64,
    ) -> Result<usize, DomainError> {
        if self.host_control.recover(old_instance_id)? != RecoveryProof::Clean {
            return Err(DomainError::new(
                ErrorCode::IoError,
                "prior execution cleanup is unverified",
            ));
        }
        let _guard = self.mutation.lock().await;
        let mut state = self.persistence.load()?;
        // Old-instance AutomationExecutions settle with their container Tasks and tombstones first;
        // the generic Task pass then skips those terminal Tasks.
        let mut interrupted = crate::interrupt_old_instance_automation_executions(
            &mut state,
            old_instance_id,
            &ended_at,
        )?;
        for task in &mut state.tasks {
            if !task.lifecycle.is_terminal() && &task.fence().runtime_instance_id == old_instance_id
            {
                task.lifecycle.apply(TaskEvent::HostLost)?;
                task.ended_at = Some(ended_at.clone());
                task.error = Some(public_error(
                    ErrorCode::IoError,
                    &format!("{}.{}", tool_token(task.tool), task.action),
                    false,
                ));
                state.reserved_bytes = state
                    .reserved_bytes
                    .checked_sub(task.reserved_bytes)
                    .ok_or_else(|| {
                        DomainError::new(ErrorCode::InternalError, "reservation underflow")
                    })?;
                state.used_bytes = state
                    .used_bytes
                    .checked_add(RESERVE_FLOOR_BYTES.min(task.reserved_bytes))
                    .ok_or_else(|| {
                        DomainError::new(ErrorCode::ResourceLimit, "store size overflow")
                    })?;
                if let Some(request_id) = task.request_id() {
                    state.dedup.settle(request_id, terminal_at_ms)?;
                }
                interrupted += 1;
            }
        }
        for execution in &mut state.synchronous_executions {
            if !execution.state.is_terminal()
                && &execution.executor.fence.runtime_instance_id == old_instance_id
            {
                execution.state = SynchronousExecutionState::Interrupted;
                execution.ended_at = Some(ended_at.clone());
                execution.error = Some(public_error(
                    ErrorCode::IoError,
                    &execution.operation,
                    false,
                ));
                execution.terminal_bytes = RESERVE_FLOOR_BYTES.min(execution.reserved_bytes);
                execution.payload = Arc::new(answered_payload(&execution.operation));
                state.reserved_bytes = state
                    .reserved_bytes
                    .checked_sub(execution.reserved_bytes)
                    .ok_or_else(|| {
                    DomainError::new(ErrorCode::InternalError, "reservation underflow")
                })?;
                state.used_bytes = state
                    .used_bytes
                    .checked_add(execution.terminal_bytes)
                    .ok_or_else(|| {
                        DomainError::new(ErrorCode::ResourceLimit, "store size overflow")
                    })?;
                state.dedup.settle(&execution.request_id, terminal_at_ms)?;
                interrupted += 1;
            }
        }
        prune_task_history(&mut state, terminal_at_ms)?;
        prune_synchronous_history(&mut state, terminal_at_ms);
        self.commit(state)?;
        Ok(interrupted)
    }

    pub async fn handle_task_control(
        &self,
        call: TaskControlCall,
        ended_at: String,
        now_ms: u64,
    ) -> Result<serde_json::Value, DomainError> {
        let result = match call {
            TaskControlCall::List(input) => serde_json::to_value(TaskListResult {
                tasks: self
                    .list_tasks(input.states.as_deref(), input.limit as usize, now_ms)
                    .await?,
            }),
            TaskControlCall::Get(input) => {
                serde_json::to_value(self.get_task(&input.task_id, now_ms).await?)
            }
            TaskControlCall::Cancel(input) => {
                serde_json::to_value(self.cancel_task(&input.task_id, ended_at, now_ms).await?)
            }
        };
        result.map_err(|_| {
            DomainError::new(
                ErrorCode::InternalError,
                "Task-control result serialization failed",
            )
        })
    }

    /// Adds who asked for each Task in `answer` and what it works on, in one line for a list, and calls
    /// one failed whose command did. Only the App shows that: an agent is not told about the commands of
    /// another, and reads in the result how its own ended.
    pub(crate) fn describe_tasks(&self, answer: &mut serde_json::Value) -> Result<(), DomainError> {
        let state = self.persistence.read()?;
        let (rows, listed) = match answer.get_mut("tasks") {
            Some(serde_json::Value::Array(rows)) => (rows.iter_mut().collect(), true),
            _ => (vec![answer], false),
        };
        for row in rows {
            let Some(task) = state
                .tasks
                .iter()
                .find(|task| row["task_id"] == task.task_id.as_str())
            else {
                continue;
            };
            let (agent, subject) = match &task.origin {
                TaskOrigin::Request { agent, payload, .. } => (agent.clone(), payload.subject()),
                TaskOrigin::AutomationExecution { automation_id, .. } => (
                    None,
                    state
                        .automations
                        .iter()
                        .find(|record| record.automation.automation_id == *automation_id)
                        .map(|record| record.automation.name.clone()),
                ),
            };
            let subject = subject.map(|subject| {
                if listed {
                    crate::activity_log::line(&subject)
                } else {
                    subject
                }
            });
            if task.command_failed() {
                row["state"] = "failed".into();
            }
            for (field, value) in [("agent", agent), ("subject", subject)] {
                if let Some(value) = value {
                    row[field] = value.into();
                }
            }
        }
        Ok(())
    }

    /// Tells the App how a run it asked for goes: when it did, by which the run is known in the
    /// history, and whether one still waits to begin.
    pub(crate) fn describe_automation(
        &self,
        answer: &mut serde_json::Value,
        now: &str,
    ) -> Result<(), DomainError> {
        if answer.get("run_requested").is_some() {
            answer["requested_at"] = now.into();
        }
        if answer.get("history").is_some() {
            let state = self.persistence.read()?;
            answer["run_waiting"] = state
                .automations
                .iter()
                .any(|record| {
                    answer["automation"]["automation_id"]
                        == record.automation.automation_id.as_str()
                        && record.run_requested_at.is_some()
                })
                .into();
        }
        Ok(())
    }

    pub async fn get_task(
        &self,
        task_id: &TaskId,
        now_ms: u64,
    ) -> Result<TaskSnapshot, DomainError> {
        let _guard = self.mutation.lock().await;
        let mut state = self.persistence.load()?;
        let pruned = prune_task_history(&mut state, now_ms)?;
        let snapshot = state
            .task(task_id)
            .map(TaskRecord::snapshot)
            .ok_or_else(|| DomainError::new(ErrorCode::NotFound, "Task not found"));
        if pruned {
            self.commit(state)?;
        }
        snapshot
    }

    /// Waits until the Task has ended or cannot be read, and no longer than `limit`.
    pub(crate) async fn await_task_end(
        &self,
        task_id: &TaskId,
        now_ms: u64,
        limit: std::time::Duration,
    ) {
        let mut commits = self.commits.subscribe();
        let _ = tokio::time::timeout(limit, async {
            while matches!(self.get_task(task_id, now_ms).await, Ok(task) if task.ended_at.is_none())
                && commits.changed().await.is_ok()
            {}
        })
        .await;
    }

    pub async fn list_tasks(
        &self,
        states: Option<&[TaskState]>,
        limit: usize,
        now_ms: u64,
    ) -> Result<Vec<TaskSummary>, DomainError> {
        if !(1..=500).contains(&limit) || states.is_some_and(|states| states.len() > 7) {
            return Err(DomainError::invalid("Task list input is out of bounds"));
        }
        let _guard = self.mutation.lock().await;
        let mut state = self.persistence.load()?;
        let pruned = prune_task_history(&mut state, now_ms)?;
        let mut tasks = state
            .tasks
            .iter()
            .filter(|task| states.is_none_or(|states| states.contains(&task.state())))
            .map(TaskRecord::summary)
            .collect::<Vec<_>>();
        tasks.sort_by(|left, right| {
            right
                .created_at
                .cmp(&left.created_at)
                .then_with(|| right.task_id.as_str().cmp(left.task_id.as_str()))
        });
        tasks.truncate(limit.min(MAX_TERMINAL_TASKS));
        if pruned {
            self.commit(state)?;
        }
        Ok(tasks)
    }

    async fn interrupt_before_execution(
        &self,
        task_id: &TaskId,
        ended_at: String,
        terminal_at_ms: u64,
    ) -> Result<TaskSnapshot, DomainError> {
        self.until_stored(|| {
            self.interrupt_before_execution_once(task_id, ended_at.clone(), terminal_at_ms)
        })
        .await
    }

    async fn interrupt_before_execution_once(
        &self,
        task_id: &TaskId,
        ended_at: String,
        terminal_at_ms: u64,
    ) -> Result<TaskSnapshot, DomainError> {
        let _guard = self.mutation.lock().await;
        let mut state = self.load_state()?;
        let task_index = state
            .tasks
            .iter()
            .position(|task| &task.task_id == task_id)
            .ok_or_else(|| DomainError::new(ErrorCode::NotFound, "Task not found"))?;
        if state.tasks[task_index].lifecycle.is_terminal() {
            return Ok(state.tasks[task_index].snapshot());
        }
        let reservation = state.tasks[task_index].reserved_bytes;
        let request_id = state.tasks[task_index].request_id().cloned();
        let operation = task_operation(&state.tasks[task_index]);
        state.tasks[task_index]
            .lifecycle
            .apply(TaskEvent::HostLost)?;
        state.tasks[task_index].ended_at = Some(ended_at);
        state.tasks[task_index].error =
            Some(public_error(ErrorCode::StaleAuthority, &operation, false));
        state.reserved_bytes = state
            .reserved_bytes
            .checked_sub(reservation)
            .ok_or_else(|| DomainError::new(ErrorCode::InternalError, "reservation underflow"))?;
        state.used_bytes = state
            .used_bytes
            .checked_add(RESERVE_FLOOR_BYTES.min(reservation))
            .ok_or_else(|| DomainError::new(ErrorCode::ResourceLimit, "store size overflow"))?;
        if let Some(request_id) = &request_id {
            state.dedup.settle(request_id, terminal_at_ms)?;
        }
        let snapshot = state.tasks[task_index].snapshot();
        prune_task_history(&mut state, terminal_at_ms)?;
        self.commit(state)?;
        Ok(snapshot)
    }

    async fn interrupt_after_stale_completion(
        &self,
        task_id: &TaskId,
        ended_at: String,
        terminal_at_ms: u64,
    ) -> Result<TaskSnapshot, DomainError> {
        let error = public_error(ErrorCode::StaleAuthority, "runtime.execution", false);
        self.settle(
            task_id,
            ExecutionOutcome::Failed {
                error,
                encoded_bytes: RESERVE_FLOOR_BYTES,
            },
            false,
            ended_at,
            terminal_at_ms,
        )
        .await
    }

    async fn settle(
        &self,
        task_id: &TaskId,
        outcome: ExecutionOutcome,
        cleanup_verified: bool,
        ended_at: String,
        terminal_at_ms: u64,
    ) -> Result<TaskSnapshot, DomainError> {
        self.until_stored(|| {
            self.settle_once(
                task_id,
                outcome.clone(),
                cleanup_verified,
                ended_at.clone(),
                terminal_at_ms,
            )
        })
        .await
    }

    async fn settle_once(
        &self,
        task_id: &TaskId,
        outcome: ExecutionOutcome,
        cleanup_verified: bool,
        ended_at: String,
        terminal_at_ms: u64,
    ) -> Result<TaskSnapshot, DomainError> {
        let _guard = self.mutation.lock().await;
        let mut state = self.load_state()?;
        let task = state
            .tasks
            .iter_mut()
            .find(|task| &task.task_id == task_id)
            .ok_or_else(|| DomainError::new(ErrorCode::NotFound, "Task not found"))?;
        if !cleanup_verified {
            self.host_control.cleanup_unverified(
                &domain::AdmissionFence {
                    runtime_epoch: task.fence().runtime_epoch.clone(),
                    host_generation: task.fence().host_generation,
                    runtime_instance_id: task.fence().runtime_instance_id.clone(),
                },
                &task.execution_id,
            )?;
        }
        if task.lifecycle.is_terminal() {
            return Ok(task.snapshot());
        }
        let (encoded_bytes, mut event, result, error) = match outcome {
            ExecutionOutcome::Completed {
                result,
                encoded_bytes,
            } => (
                encoded_bytes,
                TaskEvent::Complete {
                    postcondition_verified: true,
                    cleanup_verified,
                },
                Some(result),
                None,
            ),
            ExecutionOutcome::Failed {
                error,
                encoded_bytes,
            } => (
                encoded_bytes,
                TaskEvent::Fail { cleanup_verified },
                None,
                Some(error),
            ),
            ExecutionOutcome::Cancelled {
                error,
                encoded_bytes,
            } => (
                encoded_bytes,
                TaskEvent::SettleCancellation { cleanup_verified },
                None,
                Some(error),
            ),
            ExecutionOutcome::SynchronousCompleted { encoded_bytes, .. } => (
                encoded_bytes,
                TaskEvent::Fail { cleanup_verified },
                None,
                Some(public_error(
                    ErrorCode::InternalError,
                    "runtime.execution",
                    false,
                )),
            ),
        };
        let terminal_growth = if encoded_bytes <= task.reserved_bytes && cleanup_verified {
            task.result = result;
            task.error = error;
            encoded_bytes
        } else {
            event = TaskEvent::Fail { cleanup_verified };
            task.result = None;
            task.error = Some(if cleanup_verified {
                public_error(ErrorCode::ResourceLimit, "runtime.execution", false)
            } else {
                cleanup_unverified_error("runtime.execution", error.and_then(|error| error.details))
            });
            RESERVE_FLOOR_BYTES.min(task.reserved_bytes)
        };
        if let Some(error) = &mut task.error
            && error.operation == "runtime.execution"
        {
            error.operation = format!("{}.{}", tool_token(task.tool), task.action);
        }
        task.lifecycle.apply(event)?;
        task.ended_at = Some(ended_at);
        state.used_bytes = state
            .used_bytes
            .checked_add(terminal_growth)
            .ok_or_else(|| DomainError::new(ErrorCode::ResourceLimit, "store size overflow"))?;
        state.reserved_bytes = state
            .reserved_bytes
            .checked_sub(task.reserved_bytes)
            .ok_or_else(|| DomainError::new(ErrorCode::InternalError, "reservation underflow"))?;
        if let Some(request_id) = task.request_id() {
            state.dedup.settle(request_id, terminal_at_ms)?;
        }
        let snapshot = task.snapshot();
        prune_task_history(&mut state, terminal_at_ms)?;
        self.commit(state)?;
        Ok(snapshot)
    }

    /// Settles a finished synchronous execution. While the store cannot take it, its caller is
    /// told so and the settlement goes on by itself; a repeated request waits for it.
    async fn settle_synchronous(
        &self,
        request_id: &RequestId,
        outcome: ExecutionOutcome,
        cleanup_verified: bool,
        ended_at: String,
        terminal_at_ms: u64,
    ) -> Result<serde_json::Value, PublicError> {
        let settled = self
            .settle_synchronous_once(
                request_id,
                outcome.clone(),
                cleanup_verified,
                ended_at.clone(),
                terminal_at_ms,
            )
            .await;
        match settled {
            Err(SettlementFailure::Store(error)) if store_failed(&error) => {
                let core = self.clone();
                let request_id = request_id.clone();
                tokio::spawn(async move {
                    let _ = core
                        .until_stored(|| async {
                            match core
                                .settle_synchronous_once(
                                    &request_id,
                                    outcome.clone(),
                                    cleanup_verified,
                                    ended_at.clone(),
                                    terminal_at_ms,
                                )
                                .await
                            {
                                Err(SettlementFailure::Store(error)) => Err(error),
                                _ => Ok(()),
                            }
                        })
                        .await;
                    core.release_synchronous_waiters(&request_id);
                });
                Err(domain_error(&error, "runtime.execution"))
            }
            settled => {
                self.release_synchronous_waiters(request_id);
                settled.map_err(|failure| match failure {
                    SettlementFailure::Store(error) => domain_error(&error, "runtime.execution"),
                    SettlementFailure::Answer(error) => error,
                })
            }
        }
    }

    /// Lets repeated requests read the record again; without a sender left, none waits for nobody.
    fn release_synchronous_waiters(&self, request_id: &RequestId) {
        if let Some(sender) = self
            .synchronous_waiters
            .lock()
            .expect("synchronous waiter lock")
            .remove(request_id.as_str())
        {
            let _ = sender.send(());
        }
    }

    async fn settle_synchronous_once(
        &self,
        request_id: &RequestId,
        outcome: ExecutionOutcome,
        cleanup_verified: bool,
        ended_at: String,
        terminal_at_ms: u64,
    ) -> Result<serde_json::Value, SettlementFailure> {
        let _guard = self.mutation.lock().await;
        let mut state = self.load_state().map_err(SettlementFailure::Store)?;
        let record_index = state
            .synchronous_executions
            .iter()
            .position(|record| &record.request_id == request_id)
            .ok_or_else(|| public_error(ErrorCode::NotFound, "runtime.execution", false))?;
        if state.synchronous_executions[record_index]
            .state
            .is_terminal()
        {
            return Ok(synchronous_result(
                &state.synchronous_executions[record_index],
            )?);
        }
        if !cleanup_verified {
            let record = &state.synchronous_executions[record_index];
            self.host_control
                .cleanup_unverified(
                    &domain::AdmissionFence {
                        runtime_epoch: record.executor.fence.runtime_epoch.clone(),
                        host_generation: record.executor.fence.host_generation,
                        runtime_instance_id: record.executor.fence.runtime_instance_id.clone(),
                    },
                    &record.execution_id,
                )
                .map_err(|error| domain_error(&error, &record.operation))?;
        }
        let operation = state.synchronous_executions[record_index].operation.clone();
        let reservation = state.synchronous_executions[record_index].reserved_bytes;
        let outcome = measured_execution_outcome(outcome, &operation)?;
        let cause = match &outcome {
            ExecutionOutcome::Failed { error, .. } | ExecutionOutcome::Cancelled { error, .. } => {
                error.details.clone()
            }
            _ => None,
        };
        let (encoded_bytes, record_state, result, mut error) = match outcome {
            ExecutionOutcome::SynchronousCompleted {
                result,
                encoded_bytes,
            } if cleanup_verified && encoded_bytes <= reservation => (
                encoded_bytes,
                SynchronousExecutionState::Completed,
                Some(result),
                None,
            ),
            ExecutionOutcome::Failed {
                error,
                encoded_bytes,
            }
            | ExecutionOutcome::Cancelled {
                error,
                encoded_bytes,
            } if cleanup_verified && encoded_bytes <= reservation => (
                encoded_bytes,
                SynchronousExecutionState::Failed,
                None,
                Some(error),
            ),
            _ if !cleanup_verified => (
                RESERVE_FLOOR_BYTES.min(reservation),
                SynchronousExecutionState::Interrupted,
                None,
                Some(cleanup_unverified_error(&operation, cause)),
            ),
            _ => (
                RESERVE_FLOOR_BYTES.min(reservation),
                SynchronousExecutionState::Failed,
                None,
                Some(public_error(ErrorCode::ResourceLimit, &operation, false)),
            ),
        };
        if let Some(error) = &mut error {
            error.operation = operation.clone();
        }
        // This call is answered with the whole result; a replay is answered only from what the
        // record keeps, and a result over the retention bound is not kept.
        let answer = match (&result, &error) {
            (Some(result), _) => Ok(result.clone()),
            (None, Some(error)) => Err(error.clone()),
            (None, None) => Err(public_error(ErrorCode::InternalError, &operation, false)),
        };
        let (result, retained_bytes) = match result {
            Some(_) if encoded_bytes > RETAINED_RESULT_LIMIT_BYTES => {
                // What the record still yields is the replay refusal, so that is what it costs.
                let refusal = serde_json::to_vec(&unretained_replay_error(&operation))
                    .map_err(|_| public_error(ErrorCode::InternalError, &operation, false))?;
                (None, refusal.len() as u64)
            }
            result => (result, encoded_bytes),
        };
        {
            let record = &mut state.synchronous_executions[record_index];
            record.state = record_state;
            record.ended_at = Some(ended_at);
            record.result = result.map(Arc::new);
            record.error = error;
            record.terminal_bytes = retained_bytes;
            record.payload = Arc::new(answered_payload(&operation));
        }
        state.used_bytes = state
            .used_bytes
            .checked_add(retained_bytes)
            .ok_or_else(|| public_error(ErrorCode::ResourceLimit, &operation, false))?;
        state.reserved_bytes = state
            .reserved_bytes
            .checked_sub(reservation)
            .ok_or_else(|| public_error(ErrorCode::InternalError, &operation, false))?;
        state
            .dedup
            .settle(request_id, terminal_at_ms)
            .map_err(|error| domain_error(&error, &operation))?;
        self.commit(state).map_err(SettlementFailure::Store)?;
        Ok(answer?)
    }

    /// The canonical state to change. A read that failed is named, so that [`Self::until_stored`]
    /// repeats it.
    fn load_state(&self) -> Result<RuntimeState, DomainError> {
        self.persistence.load().map_err(|error| match error.code {
            ErrorCode::IoError => DomainError {
                reason: STORE_READ_FAILED,
                ..error
            },
            _ => error,
        })
    }

    /// Applies one Core-owned state transition under the mutation lock. The transition reports
    /// whether it changed canonical state; only a change is committed, and a failed transition
    /// commits nothing.
    pub(crate) async fn state_transition<T>(
        &self,
        transition: impl FnOnce(
            &mut RuntimeState,
            &CapabilitySnapshot,
        ) -> Result<(T, bool), DomainError>,
    ) -> Result<T, DomainError> {
        let _guard = self.mutation.lock().await;
        let mut state = self.load_state()?;
        let capability = self.capabilities.current()?;
        // A transition that needs more than could be freed refuses that itself.
        self.make_room(&mut state, AUTOMATION_ADMISSION_BYTES)?;
        let (result, changed) = transition(&mut state, &capability)?;
        if changed {
            self.commit(state)?;
        }
        Ok(result)
    }

    /// Runs one read against the current canonical state under the mutation lock.
    pub(crate) async fn read_state<T>(
        &self,
        read: impl FnOnce(&RuntimeState) -> Result<T, DomainError>,
    ) -> Result<T, DomainError> {
        let _guard = self.mutation.lock().await;
        let state = self.persistence.read()?;
        read(&state)
    }

    /// Commits one Core-only mutation that has no executor and retains its public result for the
    /// request's dedup window (S-CONTRACT-005). A rejected mutation commits nothing, so its
    /// request_id is not retained and a corrected request may reuse it.
    pub(crate) async fn retained_mutation(
        &self,
        request_id: RequestId,
        payload_sha256: String,
        now_ms: u64,
        mutate: impl FnOnce(&mut RuntimeState) -> Result<serde_json::Value, DomainError>,
    ) -> Result<serde_json::Value, DomainError> {
        let _guard = self.mutation.lock().await;
        let mut state = self.persistence.load()?;
        if prune_requests(&mut state, now_ms) {
            state.used_bytes = self.persistence.measure(&state)?;
        }
        match decide(&mut state, &request_id, payload_sha256, now_ms)? {
            DedupDecision::Replay => {
                return state
                    .retained_mutations
                    .iter()
                    .find(|record| record.request_id == request_id)
                    .map(|record| record.result.clone())
                    .ok_or_else(|| {
                        DomainError::new(
                            ErrorCode::InternalError,
                            "retained request has no retained mutation result",
                        )
                    });
            }
            DedupDecision::Admit => self.require_admission_open()?,
            DedupDecision::BypassForTaskCancel => {
                return Err(DomainError::new(
                    ErrorCode::InternalError,
                    "a retained mutation cannot bypass dedup",
                ));
            }
        }
        require_ready(self.capabilities.current()?.context.readiness)?;
        let result = mutate(&mut state)?;
        let growth = retained_mutation_bytes(&result)?;
        if !self.make_room(&mut state, growth)? {
            return Err(DomainError::new(
                ErrorCode::ResourceLimit,
                STORE_BUSY.reason,
            ));
        }
        state.used_bytes = state
            .used_bytes
            .checked_add(growth)
            .ok_or_else(|| DomainError::new(ErrorCode::ResourceLimit, "store size overflow"))?;
        state.dedup.settle(&request_id, now_ms)?;
        state.retained_mutations.push(RetainedMutationRecord {
            request_id,
            result: result.clone(),
        });
        self.commit(state)?;
        Ok(result)
    }

    /// Frees `needed` bytes of the store where they are missing, by dropping what ended longest ago:
    /// answered requests and ended Tasks. What is kept of the past must not refuse a new call.
    /// Returns whether they fit now.
    fn make_room(&self, state: &mut RuntimeState, needed: u64) -> Result<bool, DomainError> {
        loop {
            if state
                .total_committed_and_reserved()
                .and_then(|value| value.checked_add(needed))
                .is_some_and(|total| total <= STORE_LIMIT_BYTES)
            {
                return Ok(true);
            }
            if !drop_oldest_ended(state)? {
                return Ok(false);
            }
            state.used_bytes = self.persistence.measure(state)?;
        }
    }

    fn commit(&self, mut state: RuntimeState) -> Result<(), DomainError> {
        let active_tasks = state
            .tasks
            .iter()
            .filter(|task| !task.lifecycle.is_terminal())
            .count();
        let expected = state.revision;
        state.revision = state.revision.checked_add(1).ok_or_else(|| {
            DomainError::new(ErrorCode::ResourceLimit, "store revision exhausted")
        })?;
        let canonical_revision = state.revision;
        if let Err(error) = self.persistence.compare_and_commit(expected, state) {
            // A conflict or a stale lease is another writer's turn; an I/O failure is this store's.
            if error.code == ErrorCode::IoError {
                self.store_failed.store(true, Ordering::Release);
                self.host_control.store_write_failed(&error);
                // The resident loop wakes to probe the store until it takes writes again.
                self.canonical_changes.notify_one();
                return Err(DomainError {
                    reason: STORE_WRITE_FAILED,
                    ..error
                });
            }
            return Err(error);
        }
        if self.store_failed.swap(false, Ordering::AcqRel) {
            self.host_control.store_write_recovered();
        }
        self.host_control
            .task_activity_changed(active_tasks, canonical_revision);
        self.canonical_changes.notify_one();
        self.commits.send_replace(canonical_revision);
        Ok(())
    }
}

fn store_failed(error: &DomainError) -> bool {
    error.code == ErrorCode::IoError
        && [STORE_READ_FAILED, STORE_WRITE_FAILED].contains(&error.reason)
}

/// Why a settlement ended without its result: the store did not take it, or this is its answer.
enum SettlementFailure {
    Store(DomainError),
    Answer(PublicError),
}

impl From<PublicError> for SettlementFailure {
    fn from(error: PublicError) -> Self {
        Self::Answer(error)
    }
}

/// A Task is kept for longer than its request is for replay, and no second record may bear its id.
fn decide(
    state: &mut RuntimeState,
    request_id: &RequestId,
    payload_sha256: String,
    now_ms: u64,
) -> Result<DedupDecision, DomainError> {
    let decision =
        state
            .dedup
            .decide_and_reserve(request_id.clone(), payload_sha256, now_ms, false)?;
    if decision == DedupDecision::Admit
        && state
            .tasks
            .iter()
            .any(|task| task.request_id() == Some(request_id))
    {
        return Err(DomainError::invalid(
            "request_id belongs to an earlier Task; use a new one",
        ));
    }
    Ok(decision)
}

fn require_ready(readiness: RuntimeReadiness) -> Result<(), DomainError> {
    if readiness == RuntimeReadiness::Ready {
        Ok(())
    } else {
        Err(DomainError::new(
            ErrorCode::CapabilityUnavailable,
            "Runtime is not ready for execution",
        ))
    }
}

fn prune_task_history(state: &mut RuntimeState, now_ms: u64) -> Result<bool, DomainError> {
    let pinned_requests = state
        .dedup
        .entries()
        .iter()
        .filter(|entry| entry.expires_at_ms.is_none_or(|expiry| expiry > now_ms))
        .map(|entry| entry.request_id.as_str().to_owned())
        .collect::<HashSet<_>>();
    let cutoff_ms = now_ms.saturating_sub(TASK_HISTORY_RETENTION_MS);
    let mut remove = vec![false; state.tasks.len()];

    for (index, task) in state.tasks.iter().enumerate() {
        if task.lifecycle.is_terminal()
            && !task
                .request_id()
                .is_some_and(|request_id| pinned_requests.contains(request_id.as_str()))
            && terminal_millis(task)? <= cutoff_ms
        {
            remove[index] = true;
        }
    }

    let retained_terminal = state
        .tasks
        .iter()
        .enumerate()
        .filter(|(index, task)| task.lifecycle.is_terminal() && !remove[*index])
        .count();
    if retained_terminal > MAX_TERMINAL_TASKS {
        let mut candidates = state
            .tasks
            .iter()
            .enumerate()
            .filter(|(index, task)| {
                task.lifecycle.is_terminal()
                    && !remove[*index]
                    && !task
                        .request_id()
                        .is_some_and(|request_id| pinned_requests.contains(request_id.as_str()))
            })
            .map(|(index, task)| (index, task.created_at.as_str(), task.task_id.as_str()))
            .collect::<Vec<_>>();
        candidates.sort_by(|left, right| left.1.cmp(right.1).then_with(|| left.2.cmp(right.2)));
        let excess = retained_terminal - MAX_TERMINAL_TASKS;
        if candidates.len() < excess {
            return Err(DomainError::new(
                ErrorCode::ResourceLimit,
                "Task history is pinned by replay retention",
            ));
        }
        for (index, _, _) in candidates.into_iter().take(excess) {
            remove[index] = true;
        }
    }

    let removed = remove.iter().filter(|value| **value).count();
    if removed == 0 {
        return Ok(false);
    }
    let mut index = 0_usize;
    state.tasks.retain(|_| {
        let keep = !remove[index];
        index += 1;
        keep
    });
    Ok(true)
}

fn task_is_pinned(state: &RuntimeState, task: &TaskRecord, now_ms: u64) -> bool {
    state.dedup.entries().iter().any(|entry| {
        task.request_id() == Some(&entry.request_id)
            && entry.expires_at_ms.is_none_or(|expiry| expiry > now_ms)
    })
}

/// Drops the requests no longer kept for replay and every record they own. A synchronous result or
/// retained mutation left without its request makes the store unwritable, so every admission path
/// runs this first. Whether anything was removed is returned: the state's size then has to be
/// measured again.
fn prune_requests(state: &mut RuntimeState, now_ms: u64) -> bool {
    state.dedup.forget_old(now_ms);
    let synchronous = prune_synchronous_history(state, now_ms);
    prune_retained_mutations(state, now_ms) || synchronous
}

fn prune_synchronous_history(state: &mut RuntimeState, now_ms: u64) -> bool {
    let retained_requests = state
        .dedup
        .entries()
        .iter()
        .filter(|entry| entry.expires_at_ms.is_none_or(|expiry| expiry > now_ms))
        .map(|entry| entry.request_id.as_str().to_owned())
        .collect::<HashSet<_>>();
    let before = state.synchronous_executions.len();
    state.synchronous_executions.retain(|execution| {
        !execution.state.is_terminal() || retained_requests.contains(execution.request_id.as_str())
    });
    state.synchronous_executions.len() != before
}

/// What stays of a request's input once it is answered. Only a call still running is recovered from
/// its input, and a command or a file can be larger than everything else kept of it.
fn answered_payload(operation: &str) -> ExecutionPayload {
    ExecutionPayload::OpaqueOperation(operation.to_owned())
}

fn payload_bytes(payload: &ExecutionPayload) -> Result<u64, DomainError> {
    serde_json::to_vec(payload)
        .map(|bytes| bytes.len() as u64)
        .map_err(|_| DomainError::new(ErrorCode::InternalError, "request input encoding failed"))
}

/// Drops the eighth of the answered requests and ended Tasks that ended longest ago, a Task with its
/// request; false when none is left.
fn drop_oldest_ended(state: &mut RuntimeState) -> Result<bool, DomainError> {
    let of_tasks = state
        .tasks
        .iter()
        .filter_map(|task| task.request_id().map(RequestId::as_str))
        .collect::<HashSet<_>>();
    let mut ended = state
        .dedup
        .entries()
        .iter()
        .filter(|entry| !of_tasks.contains(entry.request_id.as_str()))
        .filter_map(|entry| {
            let ended_at_ms = entry.expires_at_ms?.saturating_sub(REQUEST_RETENTION_MS);
            Some((ended_at_ms, None, Some(entry.request_id.clone())))
        })
        .collect::<Vec<_>>();
    for task in state
        .tasks
        .iter()
        .filter(|task| task.lifecycle.is_terminal())
    {
        ended.push((
            terminal_millis(task)?,
            Some(task.task_id.clone()),
            task.request_id().cloned(),
        ));
    }
    ended.sort_by_key(|(ended_at_ms, ..)| *ended_at_ms);
    ended.truncate(ended.len().div_ceil(8));
    for (_, task_id, request_id) in &ended {
        state
            .tasks
            .retain(|task| Some(&task.task_id) != task_id.as_ref());
        if let Some(request_id) = request_id {
            state.dedup.forget(request_id);
            state
                .synchronous_executions
                .retain(|record| &record.request_id != request_id);
            state
                .retained_mutations
                .retain(|record| &record.request_id != request_id);
        }
    }
    Ok(!ended.is_empty())
}

fn retained_mutation_bytes(result: &serde_json::Value) -> Result<u64, DomainError> {
    let encoded = serde_json::to_vec(result).map_err(|_| {
        DomainError::new(
            ErrorCode::InternalError,
            "retained mutation result encoding failed",
        )
    })?;
    u64::try_from(encoded.len())
        .ok()
        .and_then(|bytes| bytes.checked_add(RETAINED_MUTATION_RECORD_BYTES))
        .ok_or_else(|| DomainError::new(ErrorCode::ResourceLimit, "store size overflow"))
}

fn prune_retained_mutations(state: &mut RuntimeState, now_ms: u64) -> bool {
    let retained_requests = state
        .dedup
        .entries()
        .iter()
        .filter(|entry| entry.expires_at_ms.is_none_or(|expiry| expiry > now_ms))
        .map(|entry| entry.request_id.as_str().to_owned())
        .collect::<HashSet<_>>();
    let before = state.retained_mutations.len();
    state
        .retained_mutations
        .retain(|record| retained_requests.contains(record.request_id.as_str()));
    state.retained_mutations.len() != before
}

fn measured_execution_outcome(
    outcome: ExecutionOutcome,
    operation: &str,
) -> Result<ExecutionOutcome, PublicError> {
    match outcome {
        ExecutionOutcome::SynchronousCompleted {
            result,
            encoded_bytes: _,
        } => {
            let measured = serde_json::to_vec(&result)
                .map_err(|_| public_error(ErrorCode::InternalError, operation, false))?
                .len() as u64;
            Ok(ExecutionOutcome::SynchronousCompleted {
                result,
                encoded_bytes: measured,
            })
        }
        ExecutionOutcome::Failed {
            error,
            encoded_bytes: _,
        } => {
            let measured = serde_json::to_vec(&error)
                .map_err(|_| public_error(ErrorCode::InternalError, operation, false))?
                .len() as u64;
            Ok(ExecutionOutcome::Failed {
                error,
                encoded_bytes: measured,
            })
        }
        ExecutionOutcome::Cancelled {
            error,
            encoded_bytes: _,
        } => {
            let measured = serde_json::to_vec(&error)
                .map_err(|_| public_error(ErrorCode::InternalError, operation, false))?
                .len() as u64;
            Ok(ExecutionOutcome::Cancelled {
                error,
                encoded_bytes: measured,
            })
        }
        task => Ok(task),
    }
}

fn synchronous_result(
    record: &SynchronousExecutionRecord,
) -> Result<serde_json::Value, PublicError> {
    match record.state {
        // A result over the retention bound answered its own call only: a replay is told so and
        // must not run the operation a second time under the same request.
        SynchronousExecutionState::Completed => record
            .result
            .as_deref()
            .cloned()
            .ok_or_else(|| unretained_replay_error(&record.operation)),
        SynchronousExecutionState::Failed | SynchronousExecutionState::Interrupted => Err(record
            .error
            .clone()
            .unwrap_or_else(|| public_error(ErrorCode::InternalError, &record.operation, false))),
        SynchronousExecutionState::Running => Err(public_error(
            ErrorCode::InternalError,
            &record.operation,
            false,
        )),
    }
}

/// Tells the time since a call came in, by how long it took. What a call starts and what a repeated
/// request may still find count from when its work began and ended, not from when it was asked.
pub(crate) struct CallClock {
    called_at: String,
    called_at_ms: u64,
    since: std::time::Instant,
}

impl CallClock {
    pub(crate) fn start(called_at: String, called_at_ms: u64) -> Self {
        Self {
            called_at,
            called_at_ms,
            since: std::time::Instant::now(),
        }
    }

    pub(crate) fn now(&self) -> (String, u64) {
        let elapsed = self.since.elapsed();
        let timestamp = DateTime::parse_from_rfc3339(&self.called_at)
            .ok()
            .and_then(|called| called.checked_add_signed(chrono::Duration::from_std(elapsed).ok()?))
            .map(|now| {
                now.to_utc()
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
            });
        (
            timestamp.unwrap_or_else(|| self.called_at.clone()),
            self.called_at_ms
                .saturating_add(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)),
        )
    }
}

/// The wall-clock instant of a settlement, which only the settling path can observe.
fn settlement_instant() -> Result<String, DomainError> {
    crate::BoottimeClock.wall().map(|(timestamp, _)| timestamp)
}

fn terminal_millis(task: &TaskRecord) -> Result<u64, DomainError> {
    let ended_at = task.ended_at.as_deref().ok_or_else(|| {
        DomainError::new(ErrorCode::IoError, "terminal Task has no end timestamp")
    })?;
    DateTime::parse_from_rfc3339(ended_at)
        .map_err(|_| DomainError::new(ErrorCode::IoError, "terminal Task timestamp is invalid"))?
        .timestamp_millis()
        .try_into()
        .map_err(|_| DomainError::new(ErrorCode::IoError, "terminal Task timestamp is invalid"))
}

fn encoded_cancel_terminal_bytes(ended_at: &str, error: &PublicError) -> Result<u64, DomainError> {
    serde_json::to_vec(&serde_json::json!({
        "ended_at": ended_at,
        "cancel_requested": true,
        "error": error,
    }))
    .map(|bytes| bytes.len() as u64)
    .map_err(|_| {
        DomainError::new(
            ErrorCode::InternalError,
            "Task cancellation settlement encoding failed",
        )
    })
}

/// The error reason where the calls that still run leave no room in the store for another.
pub(crate) const STORE_BUSY: AdvisedReason = AdvisedReason {
    reason: "the running calls fill the store",
    guidance: concat!(
        "Too many calls are running at once, and this one did not run. Wait for one to finish, ",
        "then send it again."
    ),
};

/// Refuses a call for which the running ones leave no room. They end by themselves.
fn busy_error(operation: &str) -> PublicError {
    PublicError {
        message: Some(STORE_BUSY.guidance.to_owned()),
        ..public_error(ErrorCode::ResourceLimit, operation, true)
    }
}

/// What a replay of a request whose result was not retained answers with.
fn unretained_replay_error(operation: &str) -> PublicError {
    PublicError {
        message: Some(
            "This request already ran and its result was too large to keep for replay. Send the \
             call again as a new request."
                .to_owned(),
        ),
        ..public_error(ErrorCode::ResourceLimit, operation, false)
    }
}

fn public_error(code: ErrorCode, operation: &str, retryable: bool) -> PublicError {
    PublicError {
        code,
        operation: operation.to_owned(),
        retryable,
        message: None,
        capability: None,
        details: None,
    }
}

/// The settled error data of a Runtime failure: the step that failed and, when the operating
/// system refused it, the system's own description, so two failures sharing a code differ.
pub(crate) fn failure_details(error: &DomainError) -> BTreeMap<String, ErrorDetailValue> {
    let mut details = BTreeMap::from([(
        "reason".to_owned(),
        ErrorDetailValue::String(error.reason.to_owned()),
    )]);
    if let Some(peer_reason) = &error.peer_reason {
        details.insert(
            "peer_reason".to_owned(),
            ErrorDetailValue::String(peer_reason.clone()),
        );
    }
    if let Some(transfer) = error.transfer {
        details.insert(
            "received_bytes".to_owned(),
            ErrorDetailValue::Unsigned(transfer.received),
        );
        if let Some(total) = transfer.total {
            details.insert("total_bytes".to_owned(), ErrorDetailValue::Unsigned(total));
        }
    }
    if let Some(errno) = error.os_error {
        details.insert(
            "os_error".to_owned(),
            ErrorDetailValue::String(std::io::Error::from_raw_os_error(errno).to_string()),
        );
    }
    details
}

/// An execution that failed below the Runtime also goes to stderr, which the root supervisor
/// keeps, so its cause outlives the pruned execution record.
fn log_failure(operation: &str, failure: &crate::ExecutionFailure) {
    if failure.error.code == ErrorCode::Cancelled {
        return;
    }
    let peer_reason = failure
        .error
        .peer_reason
        .as_ref()
        .map(|reason| format!(": {reason}"))
        .unwrap_or_default();
    let os_error = failure
        .error
        .os_error
        .map(|errno| format!(" ({})", std::io::Error::from_raw_os_error(errno)))
        .unwrap_or_default();
    eprintln!(
        "droidbridge runtime: {operation} failed: {:?} {}{peer_reason}{os_error}; cleanup verified: {}",
        failure.error.code, failure.error.reason, failure.cleanup_verified,
    );
}

/// A stale reference is the one failure DroidBridge knows a fresh observation resolves.
fn domain_error(error: &DomainError, operation: &str) -> PublicError {
    PublicError {
        details: Some(failure_details(error)),
        ..public_error(
            error.code,
            operation,
            error.code == ErrorCode::StaleReference,
        )
    }
}

/// Unprovable cleanup keeps the details of the failure that led to it, when there was one.
fn cleanup_unverified_error(
    operation: &str,
    cause: Option<BTreeMap<String, ErrorDetailValue>>,
) -> PublicError {
    let mut details = cause.unwrap_or_default();
    details.insert(
        "cleanup_unverified".to_owned(),
        ErrorDetailValue::Boolean(true),
    );
    PublicError {
        details: Some(details),
        ..public_error(ErrorCode::IoError, operation, false)
    }
}

fn task_operation(task: &TaskRecord) -> String {
    format!("{}.{}", tool_token(task.tool), task.action)
}

fn tool_token(tool: MotherTool) -> &'static str {
    match tool {
        MotherTool::Context => "context",
        MotherTool::Filesystem => "filesystem",
        MotherTool::Command => "command",
        MotherTool::Network => "network",
        MotherTool::Visual => "visual",
        MotherTool::Android => "android",
        MotherTool::Automation => "automation",
        MotherTool::TaskControl => "task_control",
    }
}
