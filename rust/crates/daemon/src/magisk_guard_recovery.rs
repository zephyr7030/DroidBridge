use contract::{ErrorCode, UuidV4};
use domain::DomainError;
use persistence::{
    CleanGuardRecord, GuardCleanCause, GuardFinalizationDisposition, GuardIdentity,
    GuardProofDirectory, GuardProofReader, GuardRecovery, GuardRecoveryPlan, LifetimeLease,
    ProcFacts, ProcessFacts, RuntimeLive, StateStore, classify_guard_proof, create_guard_directory,
    encode_guard_frame, guard_command, guard_pipe, guard_proof_capacity_available, sync_directory,
};
use std::{
    fs, io,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

pub(crate) struct MagiskCleanupVerification {
    _private: (),
}

pub(crate) trait MagiskGuardRecoveryMechanics {
    fn finalize(&mut self, record: &CleanGuardRecord) -> Result<(), DomainError>;
    fn finish(&mut self, had_records: bool) -> Result<(), DomainError>;
}

pub(crate) fn execute_guard_recovery(
    plan: &GuardRecoveryPlan,
    mechanics: &mut impl MagiskGuardRecoveryMechanics,
) -> Result<MagiskCleanupVerification, DomainError> {
    if !plan.guards_are_clean() {
        return Err(io_error("root guard recovery is not proven clean"));
    }
    let mut failed = false;
    for record in plan.records() {
        if record.finalization == GuardFinalizationDisposition::Blocked
            || mechanics.finalize(record).is_err()
        {
            failed = true;
        }
    }
    if mechanics.finish(!plan.records().is_empty()).is_err() {
        failed = true;
    }
    if failed {
        Err(io_error("root guard finalization is unverified"))
    } else {
        Ok(MagiskCleanupVerification { _private: () })
    }
}

pub(crate) struct FilesystemMagiskGuardRecovery<'a> {
    base: &'a Path,
    store: &'a StateStore,
    lease: &'a LifetimeLease,
    touched_directories: Vec<PathBuf>,
}

impl<'a> FilesystemMagiskGuardRecovery<'a> {
    pub(crate) fn new(base: &'a Path, store: &'a StateStore, lease: &'a LifetimeLease) -> Self {
        Self {
            base,
            store,
            lease,
            touched_directories: Vec::new(),
        }
    }
}

impl MagiskGuardRecoveryMechanics for FilesystemMagiskGuardRecovery<'_> {
    fn finalize(&mut self, record: &CleanGuardRecord) -> Result<(), DomainError> {
        match record.finalization {
            GuardFinalizationDisposition::Blocked => {
                return Err(io_error("blocked root guard record cannot be finalized"));
            }
            GuardFinalizationDisposition::CleanupTaskTemporaryAndRemoveProof => {
                let task_id = record
                    .task_id
                    .as_ref()
                    .ok_or_else(|| io_error("root guard cleanup task identity is missing"))?;
                self.store
                    .cleanup_task_temporary(self.lease, task_id, &record.recovery)?;
            }
            GuardFinalizationDisposition::RemoveProof => {}
        }
        let boot_id = record
            .containing_boot_id
            .as_ref()
            .ok_or_else(|| io_error("root guard boot identity is missing"))?;
        let root = self.base.join("execution-guards");
        let directory = root.join(boot_id.as_str());
        let proof = directory.join(format!("{}.proof", record.execution_id.as_str()));
        match fs::remove_file(proof) {
            Ok(()) => {}
            // The proof was read clean; its owning Runtime may already have retired it.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(DomainError::os(
                    ErrorCode::IoError,
                    "cannot remove clean root guard proof",
                    &error,
                ));
            }
        }
        sync_directory(&directory)?;
        if !self.touched_directories.contains(&directory) {
            self.touched_directories.push(directory);
        }
        Ok(())
    }

    fn finish(&mut self, had_records: bool) -> Result<(), DomainError> {
        let root = self.base.join("execution-guards");
        let mut failed = false;
        for directory in self.touched_directories.drain(..) {
            match fs::read_dir(&directory) {
                Ok(mut entries) => {
                    if entries.next().is_none() && fs::remove_dir(&directory).is_err() {
                        failed = true;
                    }
                }
                Err(_) => failed = true,
            }
        }
        if had_records && sync_directory(&root).is_err() {
            failed = true;
        }
        if failed {
            Err(io_error("cannot durably finalize root guard records"))
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy)]
enum GuardProbe {
    ChildExit,
    OwnerLost,
}

pub(crate) fn probe_root_guard(
    canonical_base: &Path,
    guard_path: &Path,
    live: &RuntimeLive,
) -> Result<bool, DomainError> {
    if !guard_path.is_absolute() || !guard_path.is_file() {
        return Ok(false);
    }
    let exited = run_guard_probe(canonical_base, guard_path, live, GuardProbe::ChildExit)?;
    let owner_lost = run_guard_probe(canonical_base, guard_path, live, GuardProbe::OwnerLost)?;
    Ok(exited && owner_lost)
}

fn run_guard_probe(
    canonical_base: &Path,
    guard_path: &Path,
    live: &RuntimeLive,
    mode: GuardProbe,
) -> Result<bool, DomainError> {
    if !guard_proof_capacity_available(canonical_base) {
        return Ok(false);
    }
    let execution_id = new_uuid()?;
    let directory = canonical_base
        .join("execution-guards")
        .join(live.boot_id.as_str());
    create_guard_directory(canonical_base, &directory)?;
    let proof_path = directory.join(format!("{}.proof", execution_id.as_str()));
    let marker_path = directory.join(format!("{}.ready", execution_id.as_str()));
    let mut proof_options = fs::OpenOptions::new();
    proof_options
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600);
    let mut proof = proof_options.open(&proof_path).map_err(|error| {
        DomainError::os(ErrorCode::IoError, "cannot create root guard proof", &error)
    })?;
    let identity = GuardIdentity {
        runtime_epoch: live.runtime_epoch.clone(),
        runtime_instance_id: live.runtime_instance_id.clone(),
        execution_id: execution_id.clone(),
        boot_id: live.boot_id.clone(),
    };
    proof
        .write_all(&encode_guard_frame(&identity)?)
        .map_err(|error| {
            DomainError::os(ErrorCode::IoError, "cannot write root guard proof", &error)
        })?;
    proof.sync_all().map_err(|error| {
        DomainError::os(ErrorCode::IoError, "cannot sync root guard proof", &error)
    })?;

    let (lifetime_read, lifetime_write) = guard_pipe()?;
    let mut command = guard_command(guard_path, &proof, &lifetime_read, guard_path);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match mode {
        GuardProbe::ChildExit => {
            command.arg("--probe-child");
        }
        GuardProbe::OwnerLost => {
            command.arg("--probe-owner-death-child").arg(&marker_path);
        }
    }
    let mut child = command.spawn().map_err(|error| {
        DomainError::os(ErrorCode::IoError, "cannot launch root guard probe", &error)
    })?;
    drop(proof);
    drop(lifetime_read);
    let mut lifetime_write = Some(lifetime_write);
    if matches!(mode, GuardProbe::OwnerLost) {
        let marker_deadline = Instant::now() + Duration::from_secs(2);
        while !marker_path.exists() && Instant::now() < marker_deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if !marker_path.exists() {
            drop(lifetime_write.take());
            return Ok(false);
        }
        drop(lifetime_write.take());
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    let exited = loop {
        if let Some(status) = child.try_wait().map_err(|error| {
            DomainError::os(
                ErrorCode::IoError,
                "cannot observe root guard probe",
                &error,
            )
        })? {
            break status.success();
        }
        if Instant::now() >= deadline {
            drop(lifetime_write.take());
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    drop(lifetime_write.take());
    let bytes = GuardProofDirectory::new(canonical_base)
        .read_proof(&live.boot_id, &execution_id)?
        .unwrap_or_default();
    let recovery = classify_guard_proof(
        live.boot_id.as_str(),
        &live.boot_id,
        &identity,
        &bytes,
        &ProcFacts,
    )?;
    let expected = match mode {
        GuardProbe::ChildExit => GuardCleanCause::Exited,
        GuardProbe::OwnerLost => GuardCleanCause::OwnerLost,
    };
    let clean = matches!(
        recovery,
        GuardRecovery::Clean { clean: Some(ref value) } if value.cause == expected
    ) && exited;
    if clean {
        fs::remove_file(&proof_path).map_err(|error| {
            DomainError::os(
                ErrorCode::IoError,
                "cannot remove clean root guard proof",
                &error,
            )
        })?;
        if marker_path.exists() {
            fs::remove_file(&marker_path).map_err(|error| {
                DomainError::os(
                    ErrorCode::IoError,
                    "cannot remove root guard marker",
                    &error,
                )
            })?;
        }
        sync_directory(&directory)?;
    }
    Ok(clean)
}

/// Ends the process groups that guards which died without their verdict left running. The
/// recorded leader cannot leave its group, so while it is still that process the group is the one
/// its guard created. A group whose leader is gone may since have been numbered anew and is left
/// to empty by itself.
pub(crate) fn terminate_orphaned_groups(plan: &GuardRecoveryPlan) {
    for record in plan.records() {
        let GuardRecovery::Orphaned {
            group,
            leader_start_ticks,
        } = record.recovery
        else {
            continue;
        };
        let Some(signalled) = i32::try_from(group).ok().filter(|group| *group > 1) else {
            continue;
        };
        if ProcFacts
            .is_same_process(group, leader_start_ticks)
            .unwrap_or(false)
        {
            unsafe { libc::kill(-signalled, libc::SIGKILL) };
        }
    }
}

pub(crate) fn new_uuid() -> Result<UuidV4, DomainError> {
    UuidV4::parse(uuid::Uuid::new_v4().hyphenated().to_string())
        .map_err(|_| DomainError::new(ErrorCode::InternalError, "UUID generation failed"))
}

pub(crate) const fn io_error(reason: &'static str) -> DomainError {
    DomainError::new(ErrorCode::IoError, reason)
}

#[cfg(test)]
mod tests {
    use super::{MagiskGuardRecoveryMechanics, execute_guard_recovery};
    use contract::UuidV4;
    use domain::DomainError;
    use persistence::{
        CanonicalState, CleanGuardRecord, GuardProofReader, GuardProofRecord, ProcessFacts,
        await_guard_recovery_plan,
    };

    struct FailingMechanics;

    impl MagiskGuardRecoveryMechanics for FailingMechanics {
        fn finalize(&mut self, _record: &CleanGuardRecord) -> Result<(), DomainError> {
            Err(DomainError::invalid("metadata failure"))
        }

        fn finish(&mut self, _had_records: bool) -> Result<(), DomainError> {
            Err(DomainError::invalid("metadata failure"))
        }
    }

    struct EmptyProofs;

    impl GuardProofReader for EmptyProofs {
        fn read_proof(
            &self,
            _boot_id: &UuidV4,
            _execution_id: &UuidV4,
        ) -> Result<Option<Vec<u8>>, DomainError> {
            Ok(None)
        }

        fn list_proofs(&self) -> Result<Vec<GuardProofRecord>, DomainError> {
            Ok(Vec::new())
        }
    }

    struct NeverLive;

    impl ProcessFacts for NeverLive {
        fn is_same_process(&self, _pid: u32, _start_ticks: u64) -> Result<bool, DomainError> {
            Ok(false)
        }

        fn process_group_exists(&self, _group: u32) -> Result<bool, DomainError> {
            Ok(false)
        }
    }

    fn id(value: u8) -> UuidV4 {
        UuidV4::parse(format!("00000000-0000-4000-8000-{value:012x}")).unwrap()
    }

    #[test]
    fn i7_g11_mechanics_failure_cannot_construct_cleanup_verification() {
        let plan = await_guard_recovery_plan(
            &CanonicalState::default(),
            &id(1),
            &id(2),
            &EmptyProofs,
            &NeverLive,
        )
        .unwrap();
        assert!(execute_guard_recovery(&plan, &mut FailingMechanics).is_err());
    }
}
