use crate::app_guard_recovery::{AppCleanupVerification, reconcile_app_recovery};
use crate::automation_wake::ApkAlarmWake;
use crate::{
    AndroidFrameworkFilesystemDispatcher, AndroidFrameworkFilesystemPort,
    AndroidShizukuFilesystemPort, ApkCommandProcessPort, ApkCore, ApkNetworkPort, ApkVisualPort,
    GetifaddrsInterfaces, NativeHost, StartResult, guard, host_slot, io_error, new_uuid,
};
use contract::{ErrorCode, RunAs, RuntimeHost, RuntimeReadiness, UuidV4};
use domain::{AdmissionFence, DomainError};
use persistence::{
    CanonicalState, FaultFileStore, FaultRecord, FaultRole, GuardProofDirectory,
    JsonPersistencePort, LifetimeLease, ProcFacts, RuntimeArtifactPort, RuntimeLive, RuntimeOwner,
    StateStore, await_guard_recovery_plan, read_boot_id, read_start_ticks,
};
use runtime::{
    AndroidNetworkDefaultEventSource, ApkCapabilityPort, ApkRuntimeVertical, AutomationScheduler,
    BoottimeClock, CapabilityPort, CompositeExecutionSurface, HostControlPort,
    NativeCommandExecutionSurface, NativeFilesystemExecutionSurface, NativeNetworkExecutionSurface,
    NativeVisualExecutionSurface, ProviderToken, RecoveryProof, RuntimeCore, VerticalEnvironment,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone)]
pub(super) struct AppHostControl {
    store: Arc<StateStore>,
    lease: Arc<LifetimeLease>,
    recovery_proof: RecoveryProof,
    capabilities: ApkCapabilityPort,
}

impl HostControlPort for AppHostControl {
    fn cleanup_unverified(
        &self,
        fence: &AdmissionFence,
        _execution_id: &UuidV4,
    ) -> Result<(), DomainError> {
        self.activate(fence)?;
        self.capabilities.withdraw_readiness()
    }

    fn prepare(&self) -> Result<(), DomainError> {
        self.store.validate_lease(&self.lease)
    }

    fn activate(&self, fence: &AdmissionFence) -> Result<(), DomainError> {
        self.store.validate_lease(&self.lease)?;
        let live = self.lease.live();
        if live.runtime_epoch != fence.runtime_epoch
            || live.host_generation != fence.host_generation
            || live.runtime_instance_id != fence.runtime_instance_id
        {
            return Err(DomainError::new(
                ErrorCode::StaleAuthority,
                "Runtime activation fence is stale",
            ));
        }
        Ok(())
    }

    fn recover(&self, _old_instance_id: &UuidV4) -> Result<RecoveryProof, DomainError> {
        self.store.validate_lease(&self.lease)?;
        if self.recovery_proof == RecoveryProof::CleanupUnverified {
            self.capabilities.withdraw_readiness()?;
        }
        Ok(self.recovery_proof)
    }

    fn store_write_failed(&self, error: &DomainError) {
        eprintln!(
            "DroidBridge canonical commit failed: {:?} {} errno={:?}",
            error.code, error.reason, error.os_error
        );
        if let Err(failed) = self.capabilities.withdraw_readiness_as("STORE_UNAVAILABLE") {
            eprintln!("DroidBridge cannot withdraw readiness: {:?}", failed.code);
        }
        if let Err(failed) = self.store.record_store_write_fault(&self.lease) {
            eprintln!(
                "DroidBridge cannot record the store fault: {:?}",
                failed.code
            );
        }
    }

    fn store_write_recovered(&self) {
        eprintln!("DroidBridge: canonical store takes writes again");
        if let Err(failed) = self
            .capabilities
            .restore_readiness_from("STORE_UNAVAILABLE")
        {
            eprintln!("DroidBridge: cannot restore readiness: {:?}", failed.code);
        }
    }

    fn task_activity_changed(&self, active_tasks: usize, canonical_revision: u64) {
        if let Err(error) =
            crate::publish_task_activity(active_tasks, canonical_revision, self.lease.live())
        {
            eprintln!(
                "DroidBridge task activity projection failed: {:?}",
                error.code
            );
        }
    }

    fn agent_on_main_screen(&self, notice: Option<runtime::MainScreenNotice>) {
        if let Err(error) = crate::show_main_screen_notice(notice.as_ref()) {
            eprintln!(
                "DroidBridge: main screen notice failed: {:?} {}",
                error.code, error.reason
            );
        }
    }
}

pub(super) fn start_host(
    base: PathBuf,
    environment_json: &str,
) -> Result<StartResult, DomainError> {
    let mut slot = host_slot()
        .lock()
        .map_err(|_| DomainError::new(ErrorCode::InternalError, "native host lock failed"))?;
    if let Some(host) = slot.as_ref() {
        return existing_host_result(host);
    }
    let environment: VerticalEnvironment = serde_json::from_str(environment_json)
        .map_err(|_| DomainError::invalid("invalid platform environment"))?;
    fs::create_dir_all(&base).map_err(io_error)?;
    let store = Arc::new(StateStore::new(base.clone()));
    let owner_path = base.join("runtime-owner.json");
    if !owner_path.exists() {
        let owner = RuntimeOwner {
            schema_version: 1,
            runtime_epoch: new_uuid()?,
            host: RuntimeHost::ApkRuntime,
            host_generation: 1,
        };
        store.initialize(&owner, &CanonicalState::default())?;
    }
    FaultFileStore::initialize_all_by_apk(&base)?;
    let owner = store.read_owner()?;
    if owner.host != RuntimeHost::ApkRuntime {
        return Err(DomainError::new(
            ErrorCode::CapabilityUnavailable,
            "APK Runtime is not the authoritative host",
        ));
    }
    let boot_id = read_boot_id()?;
    let runtime_instance_id = new_uuid()?;
    let live = RuntimeLive {
        runtime_epoch: owner.runtime_epoch.clone(),
        host: owner.host,
        host_generation: owner.host_generation,
        runtime_instance_id: runtime_instance_id.clone(),
        boot_id: boot_id.clone(),
        pid: std::process::id(),
        start_ticks: read_start_ticks(Path::new("/proc/self/stat"))?,
    };
    let lease = Arc::new(store.acquire_lifetime(live)?);
    activate_app_host(
        &mut slot,
        base,
        environment,
        store,
        owner,
        lease,
        boot_id,
        runtime_instance_id,
    )
}

#[allow(clippy::too_many_arguments)]
fn activate_app_host(
    slot: &mut Option<Arc<NativeHost>>,
    base: PathBuf,
    mut environment: VerticalEnvironment,
    store: Arc<StateStore>,
    owner: RuntimeOwner,
    lease: Arc<LifetimeLease>,
    boot_id: UuidV4,
    runtime_instance_id: UuidV4,
) -> Result<StartResult, DomainError> {
    let state = store.load(&lease)?;
    let recovery = await_guard_recovery_plan(
        &state,
        &runtime_instance_id,
        &boot_id,
        &GuardProofDirectory::new(&base),
        &ProcFacts,
    )?;
    environment.runtime_epoch = owner.runtime_epoch.clone();
    environment.host_generation = owner.host_generation;
    let product_version = environment.version_name.clone();
    let runtime = ApkRuntimeVertical::new(environment)?;
    runtime.set_fault_source(Arc::new(persistence::PersistedFaultSource::new(&base)))?;
    runtime.enable_release_checks();
    guard::publish_scope(guard::GuardScope::new(
        base.clone(),
        owner.runtime_epoch.clone(),
        runtime_instance_id.clone(),
    )?)?;
    let capabilities = runtime.capability_port(runtime_instance_id.clone());
    let battery_port = capabilities.clone();
    runtime.set_battery_source(Arc::new(move || {
        crate::automation_wake::battery(&AndroidFrameworkFilesystemDispatcher, &battery_port)
    }))?;
    let host_control = AppHostControl {
        store: Arc::clone(&store),
        lease: Arc::clone(&lease),
        capabilities: capabilities.clone(),
        recovery_proof: RecoveryProof::Clean,
    };
    host_control.prepare()?;
    host_control.activate(&capabilities.current()?.fence)?;
    let artifacts = RuntimeArtifactPort::new(Arc::clone(&store), Arc::clone(&lease));
    // A file that cannot be removed now only takes space until the next start tries again.
    let _ = artifacts.remove_unlisted();
    let own_package = crate::android::running_package()?;
    let executions = CompositeExecutionSurface::new(
        NativeFilesystemExecutionSurface::new(
            base.clone(),
            artifacts.clone(),
            capabilities.clone(),
            ProviderToken::AppNative,
        )
        .with_framework(AndroidFrameworkFilesystemPort::new(
            AndroidFrameworkFilesystemDispatcher,
        ))
        .with_primitives(AndroidShizukuFilesystemPort),
    )
    .with_command(NativeCommandExecutionSurface::new(
        artifacts.clone(),
        capabilities.clone(),
        &[RunAs::App, RunAs::Shell, RunAs::Root],
        ApkCommandProcessPort,
    ))
    .with_network(NativeNetworkExecutionSurface::new(
        artifacts.clone(),
        capabilities.clone(),
        ApkNetworkPort::new(
            AndroidFrameworkFilesystemDispatcher,
            GetifaddrsInterfaces,
            AndroidShizukuFilesystemPort,
        ),
    ))
    .with_visual(
        NativeVisualExecutionSurface::new(artifacts.clone(), capabilities.clone())
            .with_primitives(ApkVisualPort::new(capabilities.clone())),
    )
    .with_android(
        runtime::NativeAndroidExecutionSurface::new(capabilities.clone(), own_package.clone())
            .with_primitives(crate::android::ApkAndroidPort),
    );
    let network_event_source = Arc::new(AndroidNetworkDefaultEventSource::new(
        AndroidFrameworkFilesystemDispatcher,
        capabilities.clone(),
    ));
    let core = RuntimeCore::new(
        JsonPersistencePort::new(Arc::clone(&store), Arc::clone(&lease)),
        artifacts.clone(),
        executions,
        capabilities,
        host_control,
    )
    .with_network_default_event_source(network_event_source)
    .with_pause(runtime::Pause::new(&base))
    .with_notification_events(runtime::NotificationEvents::new(&own_package));
    let async_runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .map_err(|_| DomainError::new(ErrorCode::InternalError, "Runtime executor failed"))?;
    let verification = reconcile_app_recovery(
        &base,
        &store,
        &lease,
        &runtime,
        &core,
        &async_runtime,
        &recovery,
    )?;
    let committed = store.load(&lease)?;
    let active_tasks = committed
        .tasks
        .iter()
        .filter(|task| {
            matches!(
                task.state,
                contract::TaskState::Created
                    | contract::TaskState::Queued
                    | contract::TaskState::Running
            )
        })
        .count();
    crate::publish_task_activity(active_tasks, committed.store_revision, lease.live())?;
    publish_ready_host(
        slot,
        base,
        store,
        lease,
        runtime,
        core,
        artifacts,
        async_runtime,
        boot_id,
        runtime_instance_id,
        product_version,
        owner,
        verification,
    )
}

#[allow(clippy::too_many_arguments)]
fn publish_ready_host(
    slot: &mut Option<Arc<NativeHost>>,
    base: PathBuf,
    store: Arc<StateStore>,
    lease: Arc<LifetimeLease>,
    runtime: ApkRuntimeVertical,
    core: ApkCore,
    artifacts: RuntimeArtifactPort,
    async_runtime: tokio::runtime::Runtime,
    boot_id: UuidV4,
    runtime_instance_id: UuidV4,
    product_version: String,
    owner: RuntimeOwner,
    _cleanup: AppCleanupVerification,
) -> Result<StartResult, DomainError> {
    store.validate_lease(&lease)?;
    let automation_wake = Arc::new(ApkAlarmWake::new(
        AndroidFrameworkFilesystemDispatcher,
        runtime.capability_port(runtime_instance_id.clone()),
    ));
    // A durable S-UPD-002 maintenance record keeps business admission closed across restarts.
    if base.join(crate::UPDATE_MAINTENANCE_RECORD).exists() {
        async_runtime.block_on(core.close_admission(|| Ok(())))?;
    }
    spawn_automation_scheduler(
        &async_runtime,
        core.clone(),
        Arc::clone(&automation_wake),
        AutomationFaultContext {
            base: base.clone(),
            product_version: product_version.clone(),
            boot_id: boot_id.clone(),
            runtime_instance_id: runtime_instance_id.clone(),
        },
    );
    *slot = Some(Arc::new(NativeHost {
        base,
        store,
        _lease: lease,
        runtime,
        core,
        artifacts,
        async_runtime,
        boot_id,
        runtime_instance_id: runtime_instance_id.clone(),
        product_version,
        automation_wake,
    }));
    Ok(StartResult {
        ready: true,
        runtime_epoch: owner.runtime_epoch,
        host_generation: owner.host_generation,
        runtime_instance_id,
    })
}

fn existing_host_result(host: &NativeHost) -> Result<StartResult, DomainError> {
    host.store.validate_lease(&host._lease)?;
    let capability = host
        .runtime
        .capability_port(host.runtime_instance_id.clone())
        .current()?;
    if crate::guard::is_quarantined()
        || !host.core.admission_open()
        || capability.context.readiness != RuntimeReadiness::Ready
    {
        return Err(DomainError::new(
            ErrorCode::CapabilityUnavailable,
            "APK Runtime is not ready",
        ));
    }
    Ok(start_result(host._lease.live()))
}

fn start_result(live: &RuntimeLive) -> StartResult {
    StartResult {
        ready: true,
        runtime_epoch: live.runtime_epoch.clone(),
        host_generation: live.host_generation,
        runtime_instance_id: live.runtime_instance_id.clone(),
    }
}

/// The host identity a scheduler fault is recorded under.
pub(super) struct AutomationFaultContext {
    pub(super) base: PathBuf,
    pub(super) product_version: String,
    pub(super) boot_id: UuidV4,
    pub(super) runtime_instance_id: UuidV4,
}

/// Starts this APK Runtime instance's resident Automation scheduler on its reactor (S-LIFE-003,
/// S-AUTO-001): it publishes `runtime.ready` once, then projects persisted dues onto the single
/// exact alarm. The task ends with the reactor when the host stops; a fault that ends it earlier
/// is appended to the host fault file rather than dropped.
fn spawn_automation_scheduler(
    async_runtime: &tokio::runtime::Runtime,
    core: ApkCore,
    wake: Arc<crate::ApkAutomationWake>,
    fault: AutomationFaultContext,
) {
    let fault = Arc::new(fault);
    let pass_fault = Arc::clone(&fault);
    // A failed pass is retried by the loop itself; the fault file keeps the record of it.
    let scheduler = AutomationScheduler::new(core, Arc::new(BoottimeClock)).reporting_faults(
        Arc::new(move |error: &DomainError| {
            let _recorded = record_scheduler_fault(&pass_fault, error, "automation_scheduler_pass");
        }),
    );
    async_runtime.spawn(async move {
        let ended = scheduler.run(wake.as_ref()).await;
        if let Err(error) = ended {
            // The fault file is the last channel a detached scheduler has; if it cannot be
            // written either, the stopped scheduler still leaves persisted dues unchanged.
            let _recorded = record_scheduler_fault(&fault, &error, "automation_scheduler_run");
        }
    });
}

fn record_scheduler_fault(
    fault: &AutomationFaultContext,
    error: &DomainError,
    phase: &str,
) -> Result<(), DomainError> {
    let now = chrono::Utc::now();
    let now_ms = u64::try_from(now.timestamp_millis())
        .map_err(|_| DomainError::new(ErrorCode::InternalError, "clock is before epoch"))?;
    FaultFileStore::new(&fault.base, FaultRole::Host).append(
        FaultRecord {
            record_id: new_uuid()?,
            at: now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            component: "automation_scheduler".to_owned(),
            code: crate::error_code_token(error.code).to_owned(),
            phase: phase.to_owned(),
            product_version: fault.product_version.clone(),
            boot_id: fault.boot_id.clone(),
            runtime_instance_id: Some(fault.runtime_instance_id.clone()),
            execution_id: None,
            exit_code: None,
            signal: None,
            repeat_count: 1,
        },
        now_ms,
    )?;
    Ok(())
}
