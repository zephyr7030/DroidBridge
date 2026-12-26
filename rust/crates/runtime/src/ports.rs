use contract::{
    AutomationCompatibleCall, CommandCall, FilesystemCall, GrantFacts, NetworkCall,
    TaskTerminalResult, UuidV4,
};
use domain::{AdmissionFence, CapabilityContext, DomainError, ResolverFacts};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::Notify;

use crate::RuntimeState;

pub type PortFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait PersistencePort: Send + Sync {
    fn load(&self) -> Result<RuntimeState, DomainError>;
    /// The same state for a caller that changes nothing, shared where the store keeps one.
    fn read(&self) -> Result<Arc<RuntimeState>, DomainError> {
        self.load().map(Arc::new)
    }
    /// The bytes `state` would occupy if committed now. Admission measures a state it pruned,
    /// because a removed record's size is only known to its encoding.
    fn measure(&self, state: &RuntimeState) -> Result<u64, DomainError>;
    fn compare_and_commit(
        &self,
        expected_revision: u64,
        candidate: RuntimeState,
    ) -> Result<(), DomainError>;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArtifactMetadata {
    pub artifact_ref: String,
    pub byte_count: u64,
    pub sha256: String,
    pub mime: Option<String>,
}

pub trait ArtifactPort: Send + Sync {
    /// Publishes bytes as one `data` artifact (S-ART-001).
    fn publish(&self, bytes: &[u8]) -> Result<ArtifactMetadata, DomainError>;
    /// Publishes bytes as one artifact of the named S-ART-001 kind. The kind owns the
    /// S-ART-002 byte limit, so a producer whose bytes can exceed the `data` limit names
    /// its kind instead of publishing under a limit that does not describe it.
    fn publish_as(&self, kind: &str, bytes: &[u8]) -> Result<ArtifactMetadata, DomainError>;
    /// Publishes output owned by an already-admitted execution. The persistence adapter
    /// derives Task/request ownership from this identity rather than trusting caller-supplied
    /// owner fields (S-ART-002).
    fn publish_for_execution(
        &self,
        execution_id: &UuidV4,
        kind: &str,
        bytes: &[u8],
    ) -> Result<ArtifactMetadata, DomainError>;
    fn publish_image_for_execution(
        &self,
        execution_id: &UuidV4,
        mime: &str,
        bytes: &[u8],
    ) -> Result<ArtifactMetadata, DomainError>;
    fn open(&self, artifact_ref: &str) -> Result<Vec<u8>, DomainError>;
    fn metadata(&self, artifact_ref: &str) -> Result<ArtifactMetadata, DomainError>;
    fn delete(&self, artifact_ref: &str) -> Result<(), DomainError>;
}

impl<T: ArtifactPort + ?Sized> ArtifactPort for Arc<T> {
    fn publish(&self, bytes: &[u8]) -> Result<ArtifactMetadata, DomainError> {
        self.as_ref().publish(bytes)
    }

    fn publish_as(&self, kind: &str, bytes: &[u8]) -> Result<ArtifactMetadata, DomainError> {
        self.as_ref().publish_as(kind, bytes)
    }

    fn publish_for_execution(
        &self,
        execution_id: &UuidV4,
        kind: &str,
        bytes: &[u8],
    ) -> Result<ArtifactMetadata, DomainError> {
        self.as_ref()
            .publish_for_execution(execution_id, kind, bytes)
    }

    fn publish_image_for_execution(
        &self,
        execution_id: &UuidV4,
        mime: &str,
        bytes: &[u8],
    ) -> Result<ArtifactMetadata, DomainError> {
        self.as_ref()
            .publish_image_for_execution(execution_id, mime, bytes)
    }

    fn open(&self, artifact_ref: &str) -> Result<Vec<u8>, DomainError> {
        self.as_ref().open(artifact_ref)
    }

    fn metadata(&self, artifact_ref: &str) -> Result<ArtifactMetadata, DomainError> {
        self.as_ref().metadata(artifact_ref)
    }

    fn delete(&self, artifact_ref: &str) -> Result<(), DomainError> {
        self.as_ref().delete(artifact_ref)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, tag = "type", content = "value")]
pub enum ExecutionPayload {
    OpaqueOperation(String),
    AutomationCall(AutomationCompatibleCall),
    FilesystemCall(FilesystemCall),
    CommandCall(CommandCall),
    NetworkCall(NetworkCall),
    VisualCall(crate::VisualExecutionEnvelope),
    AndroidCall(crate::AndroidExecutionEnvelope),
}

const SUBJECT_CHARS: usize = 200;

impl ExecutionPayload {
    /// What a Task works on, short enough for a list. A download is named by its file, because an
    /// address can carry credentials.
    pub(crate) fn subject(&self) -> Option<String> {
        let subject = match self {
            Self::CommandCall(CommandCall::Run(input)) => &input.command,
            Self::FilesystemCall(FilesystemCall::Download(input)) => &input.destination.value,
            Self::FilesystemCall(FilesystemCall::Archive(input)) => match input {
                contract::FilesystemArchiveInput::Create { destination, .. } => &destination.value,
                contract::FilesystemArchiveInput::List { target, .. }
                | contract::FilesystemArchiveInput::Extract { target, .. } => &target.value,
            },
            Self::NetworkCall(NetworkCall::Capture(contract::NetworkCaptureInput::Start {
                interface,
                ..
            })) => interface,
            _ => return None,
        };
        let line = subject.split_whitespace().collect::<Vec<_>>().join(" ");
        Some(line.chars().take(SUBJECT_CHARS).collect())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AdmittedExecution {
    pub execution_id: UuidV4,
    pub task_id: Option<UuidV4>,
    pub executor: crate::ExecutorRecord,
    pub payload: ExecutionPayload,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExecutionOutcome {
    Completed {
        result: TaskTerminalResult,
        encoded_bytes: u64,
    },
    SynchronousCompleted {
        result: serde_json::Value,
        encoded_bytes: u64,
    },
    Failed {
        error: contract::PublicError,
        encoded_bytes: u64,
    },
    Cancelled {
        error: contract::PublicError,
        encoded_bytes: u64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExecutionCompletion {
    pub fence: AdmissionFence,
    pub capability_generation: u64,
    pub outcome: ExecutionOutcome,
    pub cleanup_verified: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutionFailure {
    pub error: DomainError,
    pub cleanup_verified: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutionCancelOutcome {
    Cancelled { cleanup_verified: bool },
    CompletionWon,
}

pub trait ExecutionPort: Send + Sync {
    /// Establishes the cancellation-visible execution claim before returning the future.
    /// `cancel` observes that claim, and the future cannot start an effect after clean cancellation.
    fn claim_and_start<'a>(
        &'a self,
        execution: AdmittedExecution,
    ) -> PortFuture<'a, Result<ExecutionCompletion, ExecutionFailure>>;
    fn cancel<'a>(
        &'a self,
        execution_id: &'a UuidV4,
    ) -> PortFuture<'a, Result<ExecutionCancelOutcome, DomainError>>;
    /// Whether a visual call is for the second screen. Only the surface that issued a reference
    /// knows which screen it was taken from, and the executor is chosen before the surface runs.
    /// `offered`: this phone can have one, so a call that names no screen goes there.
    fn is_for_second_screen(
        &self,
        _call: &contract::VisualCall,
        _offered: bool,
    ) -> Result<bool, DomainError> {
        Ok(false)
    }
    /// The user stopped the agent on the main screen: a sequence delivers no further step there.
    fn stop_main_screen(&self, _caller: &str) {}
}

#[derive(Clone, Default)]
pub struct LocalExecutionClaims {
    entries: Arc<Mutex<BTreeMap<String, Arc<LocalExecutionClaimInner>>>>,
}

struct LocalExecutionClaimInner {
    state: Mutex<LocalExecutionClaimState>,
    cleanup_unverified: AtomicBool,
    finished: Notify,
}

#[derive(Default)]
struct LocalExecutionClaimState {
    cancel_requested: bool,
    stopped_by_user: bool,
    publication_committed: bool,
    finished: bool,
    cleanup_verified: bool,
}

impl LocalExecutionClaimState {
    fn may_go_on(&self) -> Result<(), DomainError> {
        if self.stopped_by_user {
            Err(DomainError::new(
                contract::ErrorCode::PermissionDenied,
                crate::user_stop::STOPPED,
            ))
        } else if self.cancel_requested {
            Err(DomainError::new(
                contract::ErrorCode::Cancelled,
                "execution was cancelled",
            ))
        } else {
            Ok(())
        }
    }
}

#[derive(Clone)]
pub struct LocalExecutionClaim {
    execution_id: UuidV4,
    inner: Arc<LocalExecutionClaimInner>,
}

impl LocalExecutionClaims {
    pub fn claim(&self, execution_id: UuidV4) -> Result<LocalExecutionClaim, DomainError> {
        let inner = Arc::new(LocalExecutionClaimInner {
            state: Mutex::new(LocalExecutionClaimState::default()),
            cleanup_unverified: AtomicBool::new(false),
            finished: Notify::new(),
        });
        let mut entries = self.entries.lock().map_err(|_| {
            DomainError::new(contract::ErrorCode::InternalError, "claim lock failed")
        })?;
        match entries.entry(execution_id.as_str().to_owned()) {
            Entry::Vacant(entry) => {
                entry.insert(Arc::clone(&inner));
            }
            Entry::Occupied(_) => {
                return Err(DomainError::invalid(
                    "execution identity is already claimed",
                ));
            }
        }
        Ok(LocalExecutionClaim {
            execution_id,
            inner,
        })
    }

    pub async fn cancel(
        &self,
        execution_id: &UuidV4,
    ) -> Result<ExecutionCancelOutcome, DomainError> {
        let claim = self
            .entries
            .lock()
            .map_err(|_| DomainError::new(contract::ErrorCode::InternalError, "claim lock failed"))?
            .get(execution_id.as_str())
            .cloned();
        let Some(claim) = claim else {
            return Ok(ExecutionCancelOutcome::CompletionWon);
        };
        let completion_won = {
            let mut state = claim.state.lock().map_err(|_| {
                DomainError::new(
                    contract::ErrorCode::InternalError,
                    "claim state lock failed",
                )
            })?;
            if !state.publication_committed {
                state.cancel_requested = true;
            }
            state.publication_committed
        };
        loop {
            let notified = claim.finished.notified();
            if claim
                .state
                .lock()
                .map_err(|_| {
                    DomainError::new(
                        contract::ErrorCode::InternalError,
                        "claim state lock failed",
                    )
                })?
                .finished
            {
                break;
            }
            notified.await;
        }
        let cleanup_verified = claim
            .state
            .lock()
            .map_err(|_| {
                DomainError::new(
                    contract::ErrorCode::InternalError,
                    "claim state lock failed",
                )
            })?
            .cleanup_verified;
        Ok(if completion_won {
            ExecutionCancelOutcome::CompletionWon
        } else {
            ExecutionCancelOutcome::Cancelled { cleanup_verified }
        })
    }

    /// Records cancellation without awaiting the claim, for a caller that cannot
    /// yield: the process runner already polls the same claim, so this only has to
    /// make the request visible. `false` means there was nothing left to cancel,
    /// which is the same outcome `cancel` reports as `CompletionWon`.
    pub fn request_cancel(&self, execution_id: &UuidV4) -> bool {
        let claim = self
            .entries
            .lock()
            .ok()
            .and_then(|entries| entries.get(execution_id.as_str()).cloned());
        let Some(claim) = claim else {
            return false;
        };
        claim
            .state
            .lock()
            .map(|mut state| {
                if state.publication_committed {
                    false
                } else {
                    state.cancel_requested = true;
                    true
                }
            })
            .unwrap_or(false)
    }

    pub fn finish(&self, claim: &LocalExecutionClaim, cleanup_verified: bool) {
        claim.finish(cleanup_verified);
        if let Ok(mut entries) = self.entries.lock() {
            entries.remove(claim.execution_id.as_str());
        }
    }

    pub fn contains(&self, execution_id: &UuidV4) -> bool {
        self.entries
            .lock()
            .is_ok_and(|entries| entries.contains_key(execution_id.as_str()))
    }

    pub fn cancel_requested(&self, execution_id: &UuidV4) -> bool {
        self.entries
            .lock()
            .ok()
            .and_then(|entries| entries.get(execution_id.as_str()).cloned())
            .and_then(|claim| claim.state.lock().ok().map(|state| state.cancel_requested))
            .unwrap_or(false)
    }
}

impl LocalExecutionClaim {
    pub fn checkpoint(&self) -> Result<(), DomainError> {
        let state = self.inner.state.lock().map_err(|_| {
            DomainError::new(
                contract::ErrorCode::InternalError,
                "claim state lock failed",
            )
        })?;
        state.may_go_on()
    }

    /// Ends the execution at its next checkpoint, as the user's Stop rather than a cancellation.
    pub(crate) fn stop_by_user(&self) {
        if let Ok(mut state) = self.inner.state.lock() {
            state.stopped_by_user = true;
        }
    }

    pub fn publish<T>(
        &self,
        publication: impl FnOnce() -> Result<T, DomainError>,
    ) -> Result<T, DomainError> {
        let mut state = self.inner.state.lock().map_err(|_| {
            DomainError::new(
                contract::ErrorCode::InternalError,
                "claim state lock failed",
            )
        })?;
        state.may_go_on()?;
        let result = publication()?;
        state.publication_committed = true;
        Ok(result)
    }

    pub fn finish(&self, cleanup_verified: bool) {
        if let Ok(mut state) = self.inner.state.lock() {
            state.cleanup_verified = cleanup_verified && self.cleanup_is_verified();
            state.finished = true;
        }
        self.inner.finished.notify_waiters();
    }

    pub fn mark_cleanup_unverified(&self) {
        self.inner.cleanup_unverified.store(true, Ordering::Release);
    }

    pub fn cleanup_is_verified(&self) -> bool {
        !self.inner.cleanup_unverified.load(Ordering::Acquire)
    }

    pub fn execution_id(&self) -> &UuidV4 {
        &self.execution_id
    }
}

#[derive(Clone, Debug)]
pub struct CapabilitySnapshot {
    pub grants: GrantFacts,
    pub context: CapabilityContext,
    pub resolver_facts: ResolverFacts,
    pub fence: AdmissionFence,
}

pub trait CapabilityPort: Send + Sync {
    fn current(&self) -> Result<CapabilitySnapshot, DomainError>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryProof {
    Clean,
    CleanupUnverified,
}

pub trait HostControlPort: Send + Sync {
    fn cleanup_unverified(
        &self,
        fence: &AdmissionFence,
        execution_id: &UuidV4,
    ) -> Result<(), DomainError>;
    fn prepare(&self) -> Result<(), DomainError>;
    fn activate(&self, fence: &AdmissionFence) -> Result<(), DomainError>;
    fn recover(&self, old_instance_id: &UuidV4) -> Result<RecoveryProof, DomainError>;

    /// A canonical commit could not be written. This instance's work can no longer be trusted to
    /// persist, so the host withdraws readiness and records the fault where it outlives the
    /// instance; the caller still receives the commit's own error.
    fn store_write_failed(&self, error: &DomainError);

    /// A canonical write succeeded after one failed: the store takes writes again, so the host
    /// restores the readiness it withdrew for that failure, and only that.
    fn store_write_recovered(&self);

    /// Publishes the authoritative count of non-terminal Tasks after a canonical commit. This is
    /// a derived platform projection: it cannot recast an already committed mutation as failed,
    /// and an implementation must report its own delivery failure. Headless hosts do nothing.
    fn task_activity_changed(&self, _active_tasks: usize, _canonical_revision: u64) {}

    /// Gives the user the way to stop the agent on the main screen, or takes it back with None. It
    /// must not hold up the call that led to it, and a host that cannot do it reports that itself.
    fn agent_on_main_screen(&self, _notice: Option<MainScreenNotice>) {}
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct MainScreenNotice {
    pub agent: Option<String>,
    /// It only lives on: one the user has swiped away stays away.
    pub renewal: bool,
    /// How long it stands unless it is renewed.
    pub lifetime_ms: u64,
}
