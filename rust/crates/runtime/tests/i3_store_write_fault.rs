//! A canonical commit that cannot be written withdraws readiness instead of leaving the Runtime
//! reporting `ready` while every request fails (issue #2).

use contract::{
    Availability, CapabilityState, ErrorCode, GrantFacts, RunAs, RuntimeHost, RuntimeReadiness,
    UuidV4,
};
use domain::{
    AdmissionFence, CapabilityContext, DomainError, ExecutorRequest, ProviderGenerations,
    ResolverFacts,
};
use runtime::{
    CapabilityPort, CapabilitySnapshot, ExecutionPayload, PersistencePort, RecoveryProof,
    RuntimeCore, RuntimeState, SynchronousAdmission,
    fakes::{FakeArtifacts, FakeCapabilities, FakeExecutions, FakeHostControl, FakePersistence},
};

fn uuid(value: u64) -> UuidV4 {
    UuidV4::parse(format!("00000000-0000-4000-8000-{value:012x}")).unwrap()
}

fn available() -> Availability {
    Availability {
        state: CapabilityState::Available,
        reason: None,
    }
}

fn ready() -> CapabilitySnapshot {
    let state = CapabilityState::Available;
    CapabilitySnapshot {
        grants: GrantFacts {
            android_local_network: available(),
            android_notifications: available(),
            android_notification_listener: available(),
            automation_exact_alarm: available(),
            visual_accessibility: available(),
            visual_media_projection_session: available(),
            shizuku_shell: available(),
            magisk_module: available(),
            magisk_root: available(),
            magisk_framework: available(),
            magisk_launch: available(),
            magisk_clipboard: available(),
            magisk_notifications: available(),
            magisk_wake_alarm: available(),
            execution_app_guard: available(),
            execution_shell_guard: available(),
            execution_root_guard: available(),
        },
        context: CapabilityContext {
            sdk_int: 37,
            host: RuntimeHost::ApkRuntime,
            readiness: RuntimeReadiness::Ready,
            app_execution_surface: state,
        },
        resolver_facts: ResolverFacts {
            app_native: state,
            app_framework: state,
            shizuku: state,
            shizuku_root: CapabilityState::Unavailable,
            magisk_native: state,
            magisk_framework: state,
            magisk_launch: state,
            magisk_clipboard: state,
            magisk_notifications: state,
            accessibility: state,
            media_projection: state,
            notification_listener: state,
            generations: ProviderGenerations {
                app_native: 1,
                app_framework: 1,
                shizuku: 1,
                shizuku_root: 1,
                magisk_native: 1,
                magisk_framework: 1,
                accessibility: 1,
                media_projection: 1,
                notification_listener: 1,
            },
        },
        fence: AdmissionFence {
            runtime_epoch: uuid(1),
            host_generation: 1,
            runtime_instance_id: uuid(2),
        },
    }
}

/// A store that reads but can no longer be written.
#[derive(Clone)]
struct UnwritableStore;

impl PersistencePort for UnwritableStore {
    fn load(&self) -> Result<RuntimeState, DomainError> {
        Ok(RuntimeState::default())
    }

    fn measure(&self, state: &RuntimeState) -> Result<u64, DomainError> {
        Ok(state.used_bytes)
    }

    fn compare_and_commit(&self, _: u64, _: RuntimeState) -> Result<(), DomainError> {
        Err(DomainError::new(
            ErrorCode::IoError,
            "canonical write failed",
        ))
    }
}

#[tokio::test]
async fn i3_an_unwritable_store_withdraws_readiness_and_reports_the_fault() {
    let capabilities = FakeCapabilities::new(ready());
    let host = FakeHostControl::new(RecoveryProof::Clean).with_capabilities(capabilities.clone());
    let core = RuntimeCore::new(
        UnwritableStore,
        FakeArtifacts::default(),
        FakeExecutions::default(),
        capabilities.clone(),
        host.clone(),
    );
    let failed = core
        .run_synchronous(
            SynchronousAdmission {
                request_id: uuid(10),
                payload_sha256: "10".repeat(32),
                execution_id: uuid(11),
                operation: "command.run".to_owned(),
                route: ExecutorRequest::Command(RunAs::App),
                payload: ExecutionPayload::OpaqueOperation("command.run".to_owned()),
                settlement_bound_bytes: runtime::RESERVE_FLOOR_BYTES,
                now_ms: 1_788_825_600_000,
            },
            "2026-09-08T00:00:01.000Z".to_owned(),
            1_788_825_601_000,
        )
        .await
        .unwrap_err();
    assert_eq!(failed.code, ErrorCode::IoError);
    assert_eq!(host.store_write_failures().len(), 1);
    assert_eq!(
        capabilities.current().unwrap().context.readiness,
        RuntimeReadiness::Unavailable
    );
}

fn command(request: u64, execution: u64) -> SynchronousAdmission {
    SynchronousAdmission {
        request_id: uuid(request),
        payload_sha256: "10".repeat(32),
        execution_id: uuid(execution),
        operation: "command.run".to_owned(),
        route: ExecutorRequest::Command(RunAs::App),
        payload: ExecutionPayload::OpaqueOperation("command.run".to_owned()),
        settlement_bound_bytes: runtime::RESERVE_FLOOR_BYTES,
        now_ms: 1_788_825_600_000,
    }
}

/// The admission is stored and the outcome is not: the request must not stay running for good, and
/// repeating it must end instead of waiting for an execution that is already over.
#[tokio::test]
async fn i3_a_finished_request_is_settled_once_the_store_takes_writes_again() {
    let store = FakePersistence::default();
    store.unwritable_after(1);
    let capabilities = FakeCapabilities::new(ready());
    let core = RuntimeCore::new(
        store.clone(),
        FakeArtifacts::default(),
        FakeExecutions::default(),
        capabilities.clone(),
        FakeHostControl::new(RecoveryProof::Clean).with_capabilities(capabilities),
    );
    let at = || "2026-09-08T00:00:01.000Z".to_owned();
    let failed = core
        .run_synchronous(command(20, 21), at(), 1_788_825_601_000)
        .await
        .unwrap_err();
    assert_eq!(failed.code, ErrorCode::IoError);
    assert!(store.snapshot().reserved_bytes > 0);

    let repeated = {
        let core = core.clone();
        tokio::spawn(async move {
            core.run_synchronous(command(20, 22), at(), 1_788_825_602_000)
                .await
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!repeated.is_finished());
    store.set_unwritable(false);
    let _answer = tokio::time::timeout(std::time::Duration::from_secs(10), repeated)
        .await
        .expect("the repeated request ends")
        .unwrap();
    let state = store.snapshot();
    assert_eq!(state.reserved_bytes, 0);
    assert_eq!(state.synchronous_executions.len(), 1);
    assert_ne!(
        state.synchronous_executions[0].state,
        runtime::SynchronousExecutionState::Running
    );
}

/// The outcome is known but the store cannot be read when it is to be settled.
#[tokio::test]
async fn i3_a_finished_request_is_settled_once_the_store_can_be_read_again() {
    let store = FakePersistence::default();
    let executions = FakeExecutions::default();
    let effect = executions.pause_before_effect();
    let core = RuntimeCore::new(
        store.clone(),
        FakeArtifacts::default(),
        executions.clone(),
        FakeCapabilities::new(ready()),
        FakeHostControl::new(RecoveryProof::Clean),
    );
    let at = || "2026-09-08T00:00:01.000Z".to_owned();
    let first = {
        let core = core.clone();
        tokio::spawn(async move {
            core.run_synchronous(command(40, 41), at(), 1_788_825_601_000)
                .await
        })
    };
    while executions.started().is_empty() {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    store.set_unreadable(true);
    effect.add_permits(1);
    let failed = first.await.unwrap().unwrap_err();
    assert_eq!(failed.code, ErrorCode::IoError);
    store.set_unreadable(false);

    let _answer = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        core.run_synchronous(command(40, 42), at(), 1_788_825_602_000),
    )
    .await
    .expect("the repeated request ends");
    let state = store.snapshot();
    assert_eq!(state.reserved_bytes, 0);
    assert_ne!(
        state.synchronous_executions[0].state,
        runtime::SynchronousExecutionState::Running
    );
}

#[tokio::test]
async fn i3_maintenance_admits_nothing_and_is_refused_while_work_is_left() {
    let core = RuntimeCore::new(
        FakePersistence::default(),
        FakeArtifacts::default(),
        FakeExecutions::default(),
        FakeCapabilities::new(ready()),
        FakeHostControl::new(RecoveryProof::Clean),
    );
    let busy = core
        .close_admission(|| {
            Err::<(), _>(DomainError::new(ErrorCode::HostTransitionPending, "busy"))
        })
        .await;
    assert!(busy.is_err());
    assert!(core.admission_open());

    core.close_admission(|| Ok(())).await.unwrap();
    let at = || "2026-09-08T00:00:01.000Z".to_owned();
    let refused = core
        .run_synchronous(command(30, 31), at(), 1_788_825_601_000)
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::HostTransitionPending);
    core.reopen_admission();
    // The refused request left no record behind, so it may be sent again.
    let answered = core
        .run_synchronous(command(30, 31), at(), 1_788_825_601_000)
        .await;
    assert!(
        !matches!(&answered, Err(error) if error.code == ErrorCode::HostTransitionPending),
        "{answered:?}"
    );
}
