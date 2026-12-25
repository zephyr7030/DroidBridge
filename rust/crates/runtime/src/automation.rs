use crate::PortFuture;
use contract::{
    AutomationAction, AutomationCompatibleCall, AutomationFailedStep, ConditionSource, ErrorCode,
    ScalarValue,
};
use domain::{DomainError, evaluate_condition};
use std::collections::BTreeMap;

/// Effects an AutomationExecution performs while the interpreter walks its immutable action tree
/// (S-AUTO-002). The interpreter owns only traversal and condition evaluation; every call, state
/// commit, wait and budget or cancellation check belongs to the effects owner.
pub trait AutomationEffects: Send {
    /// Rechecks the elapsed-time budget and cancellation before a visit and after an awaited
    /// operation.
    fn checkpoint(&mut self) -> Result<(), DomainError>;

    /// Invokes one Automation-compatible public action through the ordinary Contract path and
    /// awaits its terminal outcome. An error is the failure of this Call.
    fn call<'a>(
        &'a mut self,
        call: &'a AutomationCompatibleCall,
    ) -> PortFuture<'a, Result<CallOutcome, DomainError>>;

    /// Learns of every Call that failed, in the order they ran.
    fn step_failed(&mut self, step: AutomationFailedStep, ends_run: bool);

    /// Atomically creates or replaces one persistent state key of the owning Automation.
    fn set_state<'a>(
        &'a mut self,
        key: &'a str,
        value: &'a ScalarValue,
    ) -> PortFuture<'a, Result<(), DomainError>>;

    /// Waits `duration_ms`, bounded by the remaining budget and cancellable.
    fn delay<'a>(&'a mut self, duration_ms: u64) -> PortFuture<'a, Result<(), DomainError>>;
}

/// What a Call that answered leaves for a later `result` condition.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CallOutcome {
    /// Set when the Call answered but did not succeed, such as a command that exited non-zero.
    pub failure: Option<ErrorCode>,
    pub exit_code: Option<i32>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AutomationInterpreter;

impl AutomationInterpreter {
    /// Executes an already-validated action tree. `state` mirrors the owning Automation's
    /// persistent state and is updated only after each `set_state` commit succeeds.
    pub async fn execute<F: AutomationEffects>(
        &self,
        action: &AutomationAction,
        state: &mut BTreeMap<String, ScalarValue>,
        trigger: &BTreeMap<String, ScalarValue>,
        effects: &mut F,
    ) -> Result<(), DomainError> {
        let mut result = BTreeMap::new();
        visit(action, String::new(), state, trigger, &mut result, effects).await
    }
}

/// The place of a child under the action at `path`, as the action tree is written.
fn below(path: &str, child: &str) -> String {
    if path.is_empty() {
        child.to_owned()
    } else {
        format!("{path}.{child}")
    }
}

const STEP_REASON_BYTES: usize = 120;

fn failed_step(
    path: String,
    call: &AutomationCompatibleCall,
    error: &DomainError,
    exit_code: Option<i32>,
) -> AutomationFailedStep {
    let call = serde_json::to_value(call).unwrap_or_default();
    let name = |key: &str| call[key].as_str().unwrap_or_default().to_owned();
    let mut reason = error
        .peer_reason
        .clone()
        .unwrap_or_else(|| error.reason.to_owned());
    let end = (0..=STEP_REASON_BYTES.min(reason.len()))
        .rev()
        .find(|end| reason.is_char_boundary(*end))
        .unwrap_or(0);
    reason.truncate(end);
    AutomationFailedStep {
        path,
        call: format!("{}.{}", name("tool"), name("action")),
        error_code: code_token(error.code),
        reason: (exit_code.is_none() && !reason.is_empty()).then_some(reason),
        exit_code,
    }
}

fn code_token(code: ErrorCode) -> String {
    serde_json::to_value(code)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn visit<'a, F: AutomationEffects>(
    action: &'a AutomationAction,
    path: String,
    state: &'a mut BTreeMap<String, ScalarValue>,
    trigger: &'a BTreeMap<String, ScalarValue>,
    result: &'a mut BTreeMap<String, ScalarValue>,
    effects: &'a mut F,
) -> PortFuture<'a, Result<(), DomainError>> {
    Box::pin(async move {
        effects.checkpoint()?;
        match action {
            AutomationAction::Call { call, on_failure } => {
                let (failure, exit_code) = match effects.call(call).await {
                    Ok(outcome) => (
                        outcome
                            .failure
                            .map(|code| DomainError::new(code, "Automation Call did not succeed")),
                        outcome.exit_code,
                    ),
                    Err(error) => (Some(error), None),
                };
                // Cancellation and the execution budget end the run whatever the step allows.
                effects.checkpoint()?;
                *result = result_facts(failure.as_ref(), exit_code);
                if let Some(error) = &failure {
                    let step = failed_step(path, call, error, exit_code);
                    effects.step_failed(step, on_failure.is_stop());
                }
                match failure {
                    Some(error) if on_failure.is_stop() => Err(error),
                    _ => Ok(()),
                }
            }
            AutomationAction::Sequence { children } => {
                for (index, child) in children.iter().enumerate() {
                    let path = below(&path, &format!("children[{index}]"));
                    visit(child, path, state, trigger, result, effects).await?;
                }
                Ok(())
            }
            AutomationAction::Conditional {
                condition,
                then,
                else_action,
            } => {
                let matched = match condition.source {
                    ConditionSource::State => evaluate_condition(condition, state),
                    ConditionSource::Trigger => evaluate_condition(condition, trigger),
                    ConditionSource::Result => evaluate_condition(condition, result),
                };
                if matched {
                    let path = below(&path, "then");
                    visit(then, path, state, trigger, result, effects).await
                } else if let Some(else_action) = else_action {
                    let path = below(&path, "else");
                    visit(else_action, path, state, trigger, result, effects).await
                } else {
                    Ok(())
                }
            }
            AutomationAction::Repeat {
                count,
                action,
                delay_ms,
            } => {
                let path = below(&path, "action");
                for index in 0..*count {
                    visit(action, path.clone(), state, trigger, result, effects).await?;
                    if index + 1 < *count && *delay_ms > 0 {
                        effects.delay(*delay_ms).await?;
                        effects.checkpoint()?;
                    }
                }
                Ok(())
            }
            AutomationAction::Delay { duration_ms } => {
                effects.delay(*duration_ms).await?;
                effects.checkpoint()
            }
            AutomationAction::SetState { key, value } => {
                effects.set_state(key, value).await?;
                state.insert(key.clone(), value.clone());
                Ok(())
            }
        }
    })
}

fn result_facts(
    failure: Option<&DomainError>,
    exit_code: Option<i32>,
) -> BTreeMap<String, ScalarValue> {
    let mut facts = BTreeMap::from([(
        "succeeded".to_owned(),
        ScalarValue::Boolean(failure.is_none()),
    )]);
    if let Some(error) = failure {
        facts.insert(
            "error_code".to_owned(),
            ScalarValue::String(code_token(error.code)),
        );
    }
    if let Some(exit_code) = exit_code {
        facts.insert(
            "exit_code".to_owned(),
            ScalarValue::Integer(i64::from(exit_code)),
        );
    }
    facts
}
