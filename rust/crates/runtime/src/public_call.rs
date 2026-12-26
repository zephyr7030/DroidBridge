//! What every public tool call goes through once its tool has chosen an executor.

use crate::{
    AdmittedExecution, ArtifactPort, CapabilityPort, ExecutionCompletion, ExecutionFailure,
    ExecutionPayload, ExecutionPort, HostControlPort, LocalExecutionClaim, LocalExecutionClaims,
    PersistencePort, PortFuture, RuntimeCore, SynchronousAdmission, TaskAdmission,
    TaskAdmissionResult, ToolFailure, UI_ENVELOPE_LIMIT_BYTES, new_uuid,
};
use contract::{ErrorCode, MotherTool, RequestId, TaskAccepted, TaskId};
use domain::{DomainError, ExecutorRequest};
use serde_json::Value;
use std::future::Future;

/// S-CONTRACT-002 bounds the frame an answer travels in, so no execution settles more than that.
pub const SETTLEMENT_BOUND_BYTES: u64 = UI_ENVELOPE_LIMIT_BYTES as u64;

/// One public call: who sent it, what identifies it, and when.
pub(crate) struct PublicCall {
    pub request_id: RequestId,
    /// Which agent it is; the App and an Automation have none.
    pub caller: Option<String>,
    /// The agent by the name the user knows; the App itself has none.
    pub agent: Option<String>,
    pub payload_sha256: String,
    pub timestamp: String,
    pub now_ms: u64,
}

impl PublicCall {
    /// Executes the call and answers with its result.
    pub async fn run<P, A, E, C, H>(
        self,
        core: &RuntimeCore<P, A, E, C, H>,
        operation: String,
        route: ExecutorRequest,
        payload: ExecutionPayload,
    ) -> Result<Value, ToolFailure>
    where
        P: PersistencePort + 'static,
        A: ArtifactPort + 'static,
        E: ExecutionPort + 'static,
        C: CapabilityPort + 'static,
        H: HostControlPort + 'static,
    {
        core.run_synchronous(
            SynchronousAdmission {
                request_id: self.request_id,
                payload_sha256: self.payload_sha256,
                execution_id: new_uuid()?,
                operation,
                route,
                payload,
                settlement_bound_bytes: SETTLEMENT_BOUND_BYTES,
                now_ms: self.now_ms,
            },
            self.timestamp,
            self.now_ms,
        )
        .await
        .map_err(ToolFailure::Settled)
    }

    /// Has the call go on as a Task and answers with its identity, the first one's when the
    /// request is repeated.
    pub async fn start_task<P, A, E, C, H>(
        self,
        core: &RuntimeCore<P, A, E, C, H>,
        tool: MotherTool,
        action: &str,
        route: ExecutorRequest,
        payload: ExecutionPayload,
    ) -> Result<TaskId, DomainError>
    where
        P: PersistencePort + 'static,
        A: ArtifactPort + 'static,
        E: ExecutionPort + 'static,
        C: CapabilityPort + 'static,
        H: HostControlPort + 'static,
    {
        let admission = core
            .admit_task(TaskAdmission {
                request_id: self.request_id,
                agent: self.agent,
                payload_sha256: self.payload_sha256,
                task_id: new_uuid()?,
                execution_id: new_uuid()?,
                tool,
                action: action.to_owned(),
                route,
                payload,
                created_at: self.timestamp.clone(),
                settlement_bound_bytes: SETTLEMENT_BOUND_BYTES,
                now_ms: self.now_ms,
            })
            .await?;
        Ok(match admission {
            TaskAdmissionResult::Admitted(snapshot) => {
                let core = core.clone();
                let running_id = snapshot.task_id.clone();
                tokio::spawn(async move {
                    let _ = core
                        .run_task(&running_id, self.timestamp, self.now_ms)
                        .await;
                });
                snapshot.task_id
            }
            TaskAdmissionResult::Replay(snapshot) => snapshot.task_id,
        })
    }
}

pub(crate) fn task_accepted(task_id: TaskId) -> Result<Value, ToolFailure> {
    serde_json::to_value(TaskAccepted { task_id }).map_err(|_| {
        DomainError::new(ErrorCode::InternalError, "Task result encoding failed").into()
    })
}

impl LocalExecutionClaims {
    /// Claims the execution before the future is returned, as [`ExecutionPort::claim_and_start`]
    /// asks, and settles the claim with what `work` proved about its cleanup.
    pub(crate) fn run<'a, W, F>(
        &self,
        execution: AdmittedExecution,
        work: W,
    ) -> PortFuture<'a, Result<ExecutionCompletion, ExecutionFailure>>
    where
        W: FnOnce(AdmittedExecution, LocalExecutionClaim) -> F,
        F: Future<Output = Result<ExecutionCompletion, ExecutionFailure>> + Send + 'a,
    {
        let claim = match self.claim(execution.execution_id.clone()) {
            Ok(claim) => claim,
            Err(error) => {
                return Box::pin(std::future::ready(Err(ExecutionFailure {
                    error,
                    cleanup_verified: true,
                })));
            }
        };
        let claims = self.clone();
        let work = work(execution, claim.clone());
        Box::pin(async move {
            let result = work.await;
            let cleanup_verified = match &result {
                Ok(completion) => completion.cleanup_verified,
                Err(failure) => failure.cleanup_verified,
            };
            claims.finish(&claim, cleanup_verified);
            result
        })
    }
}
