use crate::{CanonicalState, LifetimeLease, StateStore};
use contract::ErrorCode;
use domain::DomainError;
use runtime::{PersistencePort, RuntimeState};
use std::sync::{Arc, Mutex, MutexGuard};

/// How many artifact publications a single Runtime commit rebases across before it reports the
/// conflict; each rebase needs another publication to land inside one commit.
const REBASE_ATTEMPTS: usize = 8;

#[derive(Clone)]
pub struct JsonPersistencePort {
    store: Arc<StateStore>,
    lease: Arc<LifetimeLease>,
    /// The state as last loaded, with the Runtime's view of it.
    loaded: Arc<Mutex<Option<Loaded>>>,
}

#[derive(Clone)]
struct Loaded {
    canonical: Arc<CanonicalState>,
    runtime: Arc<RuntimeState>,
}

impl JsonPersistencePort {
    pub fn new(store: Arc<StateStore>, lease: Arc<LifetimeLease>) -> Self {
        Self {
            store,
            lease,
            loaded: Arc::new(Mutex::new(None)),
        }
    }

    fn loaded(&self) -> Result<MutexGuard<'_, Option<Loaded>>, DomainError> {
        self.loaded
            .lock()
            .map_err(|_| DomainError::new(ErrorCode::InternalError, "store view lock failed"))
    }
}

/// Whether two states agree in everything the Runtime core owns: all but the artifact manifest,
/// which the artifact store commits under its own lock, and the revision those commits advance.
fn same_runtime_part(left: &CanonicalState, right: &CanonicalState) -> bool {
    let CanonicalState {
        schema_version,
        store_revision: _,
        request_records,
        tasks,
        automations,
        automation_executions,
        artifact_manifest: _,
        reservations,
    } = left;
    *schema_version == right.schema_version
        && *request_records == right.request_records
        && *tasks == right.tasks
        && *automations == right.automations
        && *automation_executions == right.automation_executions
        && *reservations == right.reservations
}

impl PersistencePort for JsonPersistencePort {
    fn load(&self) -> Result<RuntimeState, DomainError> {
        self.read().map(Arc::unwrap_or_clone)
    }

    fn read(&self) -> Result<Arc<RuntimeState>, DomainError> {
        let (canonical, encoded_len) = self.store.load_measured(&self.lease)?;
        let mut loaded = self.loaded()?;
        if let Some(loaded) = loaded.as_ref()
            && Arc::ptr_eq(&loaded.canonical, &canonical)
        {
            return Ok(Arc::clone(&loaded.runtime));
        }
        let mut state = RuntimeState::try_from(CanonicalState::clone(&canonical))?;
        state.used_bytes = encoded_len;
        let runtime = Arc::new(state);
        *loaded = Some(Loaded {
            canonical,
            runtime: Arc::clone(&runtime),
        });
        Ok(runtime)
    }

    fn measure(&self, state: &RuntimeState) -> Result<u64, DomainError> {
        let mut canonical = CanonicalState::try_from(state)?;
        if let Some(loaded) = self.loaded()?.as_ref() {
            canonical
                .artifact_manifest
                .clone_from(&loaded.canonical.artifact_manifest);
        }
        let encoded = serde_json::to_vec(&canonical).map_err(|_| {
            DomainError::new(ErrorCode::InternalError, "store serialization failed")
        })?;
        Ok(encoded.len() as u64)
    }

    fn compare_and_commit(
        &self,
        expected_revision: u64,
        mut candidate: RuntimeState,
    ) -> Result<(), DomainError> {
        if candidate.revision
            != expected_revision.checked_add(1).ok_or_else(|| {
                DomainError::new(ErrorCode::ResourceLimit, "store revision exhausted")
            })?
        {
            return Err(DomainError::new(
                ErrorCode::RevisionConflict,
                "candidate revision is not the next revision",
            ));
        }
        let mut replacement = Some(CanonicalState::try_from(&candidate)?);
        // The artifact store publishes and evicts under its own lock, so a capture that settles
        // while this commit is prepared advances the revision without touching anything this
        // commit owns. The commit rebases across such publications; any other change is a conflict.
        let loaded = self
            .loaded()?
            .as_ref()
            .map(|loaded| Arc::clone(&loaded.canonical))
            .filter(|view| view.store_revision == expected_revision);
        let mut revision = expected_revision;
        for _ in 0..REBASE_ATTEMPTS {
            let rebased = revision != expected_revision;
            let committed = self.store.replace(&self.lease, revision, |current| {
                if rebased
                    && !loaded
                        .as_ref()
                        .is_some_and(|view| same_runtime_part(view, current))
                {
                    return Err(DomainError::new(
                        ErrorCode::RevisionConflict,
                        "the Runtime-owned state changed since it was loaded",
                    ));
                }
                let mut next = replacement.take().ok_or_else(|| {
                    DomainError::new(ErrorCode::InternalError, "the candidate was already used")
                })?;
                next.store_revision = revision;
                next.artifact_manifest
                    .clone_from(&current.artifact_manifest);
                Ok(next)
            });
            match committed {
                Ok((canonical, encoded_len)) => {
                    candidate.revision = canonical.store_revision;
                    candidate.used_bytes = encoded_len;
                    // What was written is what the next read answers, without decoding it again.
                    debug_assert_eq!(
                        RuntimeState::try_from(CanonicalState::clone(&canonical)).map(|state| {
                            RuntimeState {
                                used_bytes: encoded_len,
                                ..state
                            }
                        }),
                        Ok(candidate.clone())
                    );
                    *self.loaded()? = Some(Loaded {
                        canonical,
                        runtime: Arc::new(candidate),
                    });
                    return Ok(());
                }
                Err(error)
                    if error.code == ErrorCode::RevisionConflict && replacement.is_some() =>
                {
                    let current = self.store.load(&self.lease)?;
                    if current.store_revision == revision
                        || !loaded
                            .as_ref()
                            .is_some_and(|view| same_runtime_part(view, &current))
                    {
                        return Err(error);
                    }
                    revision = current.store_revision;
                }
                Err(error) => return Err(error),
            }
        }
        Err(DomainError::new(
            ErrorCode::RevisionConflict,
            "artifact publications kept advancing the store revision",
        ))
    }
}
