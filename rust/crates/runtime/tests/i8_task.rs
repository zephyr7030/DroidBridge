use chrono::{DateTime, Duration, SecondsFormat, Utc};
use contract::{
    Availability, CapabilityState, ErrorCode, GrantFacts, MotherTool, RunAs, RuntimeHost,
    RuntimeReadiness, TaskControlCall, TaskGetInput, TaskListInput, TaskState, UuidV4,
};
use domain::{
    AdmissionFence, CapabilityContext, DomainError, ExecutorRequest, ProviderGenerations,
    ResolverFacts, TaskEvent,
};
use runtime::{
    AdmittedExecution, CapabilityPort, CapabilitySnapshot, ExecutionCancelOutcome,
    ExecutionCompletion, ExecutionFailure, ExecutionPayload, ExecutionPort, PersistencePort,
    PortFuture, RecoveryProof, RuntimeCore, RuntimeState, TaskAdmission, TaskAdmissionResult,
    fakes::{FakeArtifacts, FakeCapabilities, FakeExecutions, FakeHostControl, FakePersistence},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration as StdDuration,
};

const DAY_MS: u64 = 86_400_000;

type TestCore =
    RuntimeCore<FakePersistence, FakeArtifacts, FakeExecutions, FakeCapabilities, FakeHostControl>;

fn uuid(prefix: u32, value: u64) -> UuidV4 {
    UuidV4::parse(format!("{prefix:08x}-0000-4000-8000-{value:012x}")).unwrap()
}

fn availability(state: CapabilityState) -> Availability {
    Availability {
        state,
        reason: None,
    }
}

fn grants(state: CapabilityState) -> GrantFacts {
    GrantFacts {
        android_local_network: availability(state),
        android_notifications: availability(state),
        android_notification_listener: availability(state),
        automation_exact_alarm: availability(state),
        visual_accessibility: availability(state),
        visual_media_projection_session: availability(state),
        shizuku_shell: availability(state),
        magisk_module: availability(state),
        magisk_root: availability(state),
        magisk_framework: availability(state),
        magisk_launch: availability(state),
        magisk_clipboard: availability(state),
        magisk_notifications: availability(state),
        magisk_wake_alarm: availability(state),
        execution_app_guard: availability(state),
        execution_shell_guard: availability(state),
        execution_root_guard: availability(state),
    }
}

fn fence(instance: u64) -> AdmissionFence {
    AdmissionFence {
        runtime_epoch: uuid(0x8100_0000, 1),
        host_generation: 1,
        runtime_instance_id: uuid(0x8100_0000, instance),
    }
}

fn capability(instance: u64) -> CapabilitySnapshot {
    let state = CapabilityState::Available;
    CapabilitySnapshot {
        grants: grants(state),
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
                app_native: instance,
                app_framework: instance,
                shizuku: instance,
                shizuku_root: instance,
                magisk_native: instance,
                magisk_framework: instance,
                accessibility: instance,
                media_projection: instance,
                notification_listener: instance,
            },
        },
        fence: fence(instance),
    }
}

fn make_core() -> (
    TestCore,
    FakePersistence,
    FakeExecutions,
    FakeCapabilities,
    FakeHostControl,
) {
    let persistence = FakePersistence::default();
    let executions = FakeExecutions::default();
    let capabilities = FakeCapabilities::new(capability(2));
    let host = FakeHostControl::new(RecoveryProof::Clean).with_capabilities(capabilities.clone());
    let core = RuntimeCore::new(
        persistence.clone(),
        FakeArtifacts::default(),
        executions.clone(),
        capabilities.clone(),
        host.clone(),
    );
    (core, persistence, executions, capabilities, host)
}

async fn public_task_call(
    core: &TestCore,
    request_id: UuidV4,
    action: &str,
    input: serde_json::Value,
    now_ms: u64,
) -> serde_json::Value {
    let request = serde_json::json!({
        "protocol_version": 1,
        "request_id": request_id,
        "payload": {
            "tool": "task_control",
            "action": action,
            "input": input,
        },
    });
    serde_json::from_slice(
        &runtime::submit_public(
            core,
            &serde_json::to_vec(&request).unwrap(),
            "2026-09-08T00:00:01.000Z".to_owned(),
            now_ms,
            true,
            |_| async { panic!("Task control escaped the shared Runtime ingress") },
        )
        .await,
    )
    .unwrap()
}

fn instant(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .unwrap()
        .with_timezone(&Utc)
}

fn timestamp(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn millis(value: DateTime<Utc>) -> u64 {
    value.timestamp_millis().try_into().unwrap()
}

fn admission(index: u64, created_at: DateTime<Utc>, now_ms: u64) -> TaskAdmission {
    TaskAdmission {
        agent: None,
        request_id: uuid(0x8200_0000, index),
        payload_sha256: format!("{index:064x}"),
        task_id: uuid(0x8300_0000, index),
        execution_id: uuid(0x8400_0000, index),
        tool: MotherTool::Command,
        action: "run".to_owned(),
        route: ExecutorRequest::Command(RunAs::App),
        payload: ExecutionPayload::OpaqueOperation("command.run".to_owned()),
        created_at: timestamp(created_at),
        settlement_bound_bytes: 16_384,
        now_ms,
    }
}

#[tokio::test]
async fn i8_task_active_count_holds_the_host_until_every_task_is_terminal() {
    let (core, _, _, _, host) = make_core();
    let base = instant("2026-09-08T00:00:00.000Z");
    let first = admission(90, base, millis(base));
    let second = admission(91, base + Duration::milliseconds(1), millis(base) + 1);
    core.admit_task(first.clone()).await.unwrap();
    core.admit_task(second.clone()).await.unwrap();
    assert_eq!(host.task_activity(), vec![1, 2]);

    core.cancel_task(
        &first.task_id,
        timestamp(base + Duration::milliseconds(2)),
        millis(base) + 2,
    )
    .await
    .unwrap();
    core.cancel_task(
        &second.task_id,
        timestamp(base + Duration::milliseconds(3)),
        millis(base) + 3,
    )
    .await
    .unwrap();
    assert_eq!(host.task_activity().last(), Some(&0));
}

#[tokio::test]
async fn i8_task_g01_encoded_public_list_get_cancel_share_one_registry_and_exact_projections() {
    let (core, persistence, executions, _, _) = make_core();
    let base = instant("2026-09-08T00:00:00.000Z");
    let older = admission(1, base, millis(base));
    let newer = admission(2, base + Duration::milliseconds(2), millis(base) + 2);
    core.admit_task(newer.clone()).await.unwrap();
    core.admit_task(older.clone()).await.unwrap();

    let listed = public_task_call(
        &core,
        uuid(0x8200_0010, 1),
        "list",
        serde_json::json!({"states": ["queued"], "limit": 1}),
        millis(base) + 1_000,
    )
    .await;
    assert_eq!(listed["outcome"], "success");
    let listed = &listed["result"];
    assert_eq!(listed["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(listed["tasks"][0]["task_id"], newer.task_id.as_str());
    assert_eq!(
        listed["tasks"][0]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        vec!["action", "created_at", "state", "task_id", "tool"]
    );

    let fetched = public_task_call(
        &core,
        uuid(0x8200_0010, 2),
        "get",
        serde_json::json!({"task_id": older.task_id}),
        millis(base) + 1_000,
    )
    .await;
    assert_eq!(fetched["outcome"], "success");
    let fetched = &fetched["result"];
    assert_eq!(fetched["task_id"], older.task_id.as_str());
    assert_eq!(fetched["state"], "queued");
    assert_eq!(fetched["cancel_requested"], false);
    assert!(fetched.get("result").is_none());
    assert!(fetched.get("error").is_none());

    let cancelled = public_task_call(
        &core,
        uuid(0x8200_0010, 3),
        "cancel",
        serde_json::json!({"task_id": older.task_id}),
        millis(base) + 1_000,
    )
    .await;
    assert_eq!(cancelled["outcome"], "success");
    assert_eq!(cancelled["result"]["state"], "cancelled");
    assert_eq!(cancelled["result"]["cancel_requested"], true);
    assert!(executions.cancelled().is_empty());
    assert_eq!(
        persistence
            .snapshot()
            .task(&older.task_id)
            .unwrap()
            .snapshot(),
        serde_json::from_value(cancelled["result"].clone()).unwrap()
    );

    let missing = public_task_call(
        &core,
        uuid(0x8200_0010, 4),
        "get",
        serde_json::json!({"task_id": uuid(0x8300_0000, 99)}),
        millis(base) + 1_000,
    )
    .await;
    assert_eq!(missing["outcome"], "error");
    assert_eq!(missing["error"]["code"], "NOT_FOUND");
    assert_eq!(missing["error"]["operation"], "task_control.get");
}

#[tokio::test]
async fn i8_task_g04_history_makes_way_for_new_tasks_then_ends_by_age() {
    let (core, persistence, executions, _, _) = make_core();
    executions.set_cancel_cleanup_verified(true);
    let base = instant("2026-09-08T00:00:00.000Z");
    let base_ms = millis(base);

    for index in 1..=500 {
        let request = admission(
            index,
            base + Duration::milliseconds(index as i64),
            base_ms + index,
        );
        assert!(matches!(
            core.admit_task(request.clone()).await.unwrap(),
            TaskAdmissionResult::Admitted(_)
        ));
        core.cancel_task(
            &request.task_id,
            timestamp(base + Duration::seconds(1)),
            base_ms + 1_000,
        )
        .await
        .unwrap();
    }
    assert_eq!(persistence.snapshot().tasks.len(), 500);
    // A full history of Tasks from the last minutes refuses nothing: the oldest makes way.
    let next = admission(501, base + Duration::seconds(2), base_ms + 2_000);
    core.admit_task(next.clone()).await.unwrap();
    core.cancel_task(
        &next.task_id,
        timestamp(base + Duration::seconds(3)),
        base_ms + 3_000,
    )
    .await
    .unwrap();
    let kept = persistence.snapshot();
    assert_eq!(kept.tasks.len(), 500);
    assert!(kept.task(&uuid(0x8300_0000, 1)).is_none());
    assert!(kept.task(&next.task_id).is_some());

    let after_replay_window = base_ms + DAY_MS + 2_000;
    let newest = admission(
        502,
        base + Duration::days(1) + Duration::milliseconds(1),
        after_replay_window,
    );
    core.admit_task(newest.clone()).await.unwrap();
    core.cancel_task(
        &newest.task_id,
        timestamp(base + Duration::days(1) + Duration::seconds(1)),
        after_replay_window + 1_000,
    )
    .await
    .unwrap();
    let retained = persistence.snapshot();
    assert_eq!(retained.tasks.len(), 500);
    assert!(retained.task(&uuid(0x8300_0000, 2)).is_none());
    assert!(retained.task(&newest.task_id).is_some());

    let after_history_window = base + Duration::days(9);
    let listed = core
        .handle_task_control(
            TaskControlCall::List(TaskListInput {
                states: None,
                limit: 500,
            }),
            timestamp(after_history_window),
            millis(after_history_window),
        )
        .await
        .unwrap();
    assert!(listed["tasks"].as_array().unwrap().is_empty());
    assert!(persistence.snapshot().tasks.is_empty());

    let expired = admission(700, after_history_window, millis(after_history_window));
    core.admit_task(expired.clone()).await.unwrap();
    core.cancel_task(
        &expired.task_id,
        timestamp(after_history_window + Duration::seconds(1)),
        millis(after_history_window) + 1_000,
    )
    .await
    .unwrap();
    let past_terminal_retention = after_history_window + Duration::days(8);
    assert_eq!(
        core.cancel_task(
            &expired.task_id,
            timestamp(past_terminal_retention),
            millis(past_terminal_retention),
        )
        .await
        .unwrap_err()
        .code,
        ErrorCode::NotFound
    );
    assert!(persistence.snapshot().tasks.is_empty());
}

#[tokio::test(start_paused = true)]
async fn i8_task_an_agent_waits_for_the_end_of_the_task_it_asks_about() {
    let (core, _, _, _, _) = make_core();
    let base = instant("2026-09-08T00:00:00.000Z");
    let task = admission(1, base, millis(base));
    core.admit_task(task.clone()).await.unwrap();
    let ask = async |caller: Option<&str>, task_id: &UuidV4| -> serde_json::Value {
        let mut request = serde_json::json!({
            "protocol_version": 1,
            "request_id": uuid(0x8500_0000, 1),
            "payload": {"tool": "task_control", "action": "get", "input": {"task_id": task_id}},
        });
        if let Some(caller) = caller {
            request["caller"] = caller.into();
        }
        let response = runtime::submit_public(
            &core,
            &serde_json::to_vec(&request).unwrap(),
            timestamp(base),
            millis(base),
            true,
            |_| async { panic!("task control escaped canonical ingress") },
        )
        .await;
        serde_json::from_slice(&response).unwrap()
    };

    let asked = tokio::time::Instant::now();
    assert_eq!(ask(None, &task.task_id).await["result"]["state"], "queued");
    let unknown = ask(Some("agent"), &uuid(0x8300_0000, 9)).await;
    assert_eq!(unknown["error"]["code"], "NOT_FOUND", "{unknown}");
    assert_eq!(asked.elapsed(), StdDuration::ZERO);

    assert_eq!(
        ask(Some("agent"), &task.task_id).await["result"]["state"],
        "queued"
    );
    assert_eq!(asked.elapsed().as_secs(), 45);

    let asked = tokio::time::Instant::now();
    let (answer, ()) = tokio::join!(ask(Some("agent"), &task.task_id), async {
        tokio::time::sleep(StdDuration::from_secs(3)).await;
        // Another change is not the end of this Task.
        core.admit_task(admission(2, base, millis(base)))
            .await
            .unwrap();
        tokio::time::sleep(StdDuration::from_secs(4)).await;
        core.cancel_task(&task.task_id, timestamp(base), millis(base))
            .await
            .unwrap();
    });
    assert_eq!(answer["result"]["state"], "cancelled", "{answer}");
    assert_eq!(asked.elapsed().as_secs(), 7);
}

#[tokio::test(start_paused = true)]
async fn i8_task_only_the_app_reads_who_asked_and_for_what() {
    let (core, _, _, _, _) = make_core();
    let base = instant("2026-09-08T00:00:00.000Z");
    let mut task = admission(1, base, millis(base));
    task.agent = Some("Gemini".to_owned());
    task.payload = ExecutionPayload::CommandCall(
        serde_json::from_value(serde_json::json!({
            "action": "run",
            "input": {"command": "sleep 60\n echo done", "run_as": "app"},
        }))
        .unwrap(),
    );
    core.admit_task(task.clone()).await.unwrap();
    for (caller, agent, subject) in [
        (
            None,
            serde_json::json!("Gemini"),
            serde_json::json!("sleep 60 echo done"),
        ),
        (
            Some("other"),
            serde_json::Value::Null,
            serde_json::Value::Null,
        ),
    ] {
        for (id, action, input) in [
            (1, "list", serde_json::json!({})),
            (2, "get", serde_json::json!({"task_id": task.task_id})),
        ] {
            let mut request = serde_json::json!({
                "protocol_version": 1,
                "request_id": uuid(0x8500_0000, id),
                "payload": {"tool": "task_control", "action": action, "input": input},
            });
            if let Some(caller) = caller {
                request["caller"] = caller.into();
            }
            let response: serde_json::Value = serde_json::from_slice(
                &runtime::submit_public(
                    &core,
                    &serde_json::to_vec(&request).unwrap(),
                    timestamp(base),
                    millis(base),
                    true,
                    |_| async { panic!("task control escaped canonical ingress") },
                )
                .await,
            )
            .unwrap();
            let result = &response["result"];
            let row = if action == "list" {
                &result["tasks"][0]
            } else {
                result
            };
            assert_eq!(row["agent"], agent, "{response}");
            // Only a list puts a command in one line.
            let subject = match subject.as_str() {
                Some(_) if action == "get" => serde_json::json!("sleep 60\n echo done"),
                _ => subject.clone(),
            };
            assert_eq!(row["subject"], subject, "{response}");
        }
    }
}

#[tokio::test]
async fn i8_task_g02_cancellation_has_one_owner_and_durable_truth() {
    let (core, persistence, executions, _, _) = make_core();
    executions.set_cancel_cleanup_verified(true);
    let base = instant("2026-09-08T00:00:00.000Z");
    let queued = admission(1, base, millis(base));
    core.admit_task(queued.clone()).await.unwrap();

    let cancelled = core
        .handle_task_control(
            TaskControlCall::Cancel(TaskGetInput {
                task_id: queued.task_id.clone(),
            }),
            timestamp(base + Duration::seconds(1)),
            millis(base) + 1_000,
        )
        .await
        .unwrap();
    assert_eq!(cancelled["state"], "cancelled");
    assert_eq!(cancelled["cancel_requested"], true);
    assert_eq!(cancelled["error"]["operation"], "command.run");
    assert_eq!(executions.cancelled().len(), 0);
    assert_eq!(persistence.snapshot().dedup.entries().len(), 1);
    let revision = persistence.snapshot().revision;

    let repeated = core
        .handle_task_control(
            TaskControlCall::Cancel(TaskGetInput {
                task_id: queued.task_id,
            }),
            timestamp(base + Duration::seconds(2)),
            millis(base) + 2_000,
        )
        .await
        .unwrap();
    assert_eq!(repeated, cancelled);
    assert_eq!(persistence.snapshot().revision, revision);
    assert_eq!(executions.cancelled().len(), 0);

    let running = admission(2, base + Duration::seconds(3), millis(base) + 3_000);
    core.admit_task(running.clone()).await.unwrap();
    let mut state = persistence.load().unwrap();
    let expected = state.revision;
    let record = state
        .tasks
        .iter_mut()
        .find(|task| task.task_id == running.task_id)
        .unwrap();
    record.lifecycle.apply(TaskEvent::Start).unwrap();
    record.started_at = Some(timestamp(base + Duration::seconds(4)));
    state.revision += 1;
    persistence.compare_and_commit(expected, state).unwrap();

    executions.set_cancel_error(Some(DomainError::new(
        ErrorCode::IoError,
        "executor rejected cancellation",
    )));
    let failed = core
        .cancel_task(
            &running.task_id,
            timestamp(base + Duration::seconds(5)),
            millis(base) + 5_000,
        )
        .await
        .unwrap_err();
    assert_eq!(failed.code, ErrorCode::CancelFailed);
    let durable = persistence
        .snapshot()
        .task(&running.task_id)
        .unwrap()
        .snapshot();
    assert_eq!(durable.state, TaskState::Running);
    assert!(durable.cancel_requested);
    assert_eq!(executions.cancelled(), vec![running.execution_id]);

    // What runs may not have heard of it, so it is asked again.
    let asked_again = core
        .cancel_task(
            &running.task_id,
            timestamp(base + Duration::seconds(6)),
            millis(base) + 6_000,
        )
        .await
        .unwrap_err();
    assert_eq!(asked_again.code, ErrorCode::CancelFailed);
    let current = persistence
        .snapshot()
        .task(&running.task_id)
        .unwrap()
        .snapshot();
    assert_eq!(current, durable);
    assert_eq!(executions.cancelled().len(), 2);

    let (
        uncertain_core,
        uncertain_store,
        uncertain_executions,
        uncertain_capabilities,
        uncertain_host,
    ) = make_core();
    let uncertain = admission(3, base + Duration::seconds(7), millis(base) + 7_000);
    uncertain_core.admit_task(uncertain.clone()).await.unwrap();
    let mut state = uncertain_store.load().unwrap();
    let expected = state.revision;
    let record = state
        .tasks
        .iter_mut()
        .find(|task| task.task_id == uncertain.task_id)
        .unwrap();
    record.lifecycle.apply(TaskEvent::Start).unwrap();
    record.started_at = Some(timestamp(base + Duration::seconds(8)));
    state.revision += 1;
    uncertain_store.compare_and_commit(expected, state).unwrap();
    uncertain_executions.set_cancel_cleanup_verified(false);
    let interrupted = uncertain_core
        .cancel_task(
            &uncertain.task_id,
            timestamp(base + Duration::seconds(9)),
            millis(base) + 9_000,
        )
        .await
        .unwrap();
    assert_eq!(interrupted.state, TaskState::Interrupted);
    assert!(interrupted.cancel_requested);
    assert_eq!(interrupted.error.unwrap().code, ErrorCode::IoError);
    assert_eq!(
        uncertain_host.cleanup_reports(),
        vec![(fence(2), uncertain.execution_id)]
    );
    assert_eq!(
        uncertain_capabilities.current().unwrap().context.readiness,
        RuntimeReadiness::Unavailable
    );

    let (clean_core, clean_store, clean_executions, _, clean_host) = make_core();
    let clean = admission(4, base + Duration::seconds(10), millis(base) + 10_000);
    clean_core.admit_task(clean.clone()).await.unwrap();
    let mut state = clean_store.load().unwrap();
    let expected = state.revision;
    let record = state
        .tasks
        .iter_mut()
        .find(|task| task.task_id == clean.task_id)
        .unwrap();
    record.lifecycle.apply(TaskEvent::Start).unwrap();
    record.started_at = Some(timestamp(base + Duration::seconds(11)));
    state.revision += 1;
    clean_store.compare_and_commit(expected, state).unwrap();
    clean_executions.set_cancel_cleanup_verified(true);
    let stopped = clean_core
        .cancel_task(
            &clean.task_id,
            timestamp(base + Duration::seconds(12)),
            millis(base) + 12_000,
        )
        .await
        .unwrap();
    assert_eq!(stopped.state, TaskState::Cancelled);
    assert!(stopped.cancel_requested);
    assert_eq!(stopped.error.unwrap().operation, "command.run");
    assert_eq!(clean_executions.cancelled(), vec![clean.execution_id]);
    assert!(clean_host.cleanup_reports().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn i8_task_g02_cancel_after_running_commit_cannot_start_effect_after_clean_cancellation() {
    let (core, persistence, executions, _, _) = make_core();
    let core = Arc::new(core);
    executions.set_cancel_cleanup_verified(true);
    let release_effect = executions.pause_before_effect();
    let base = instant("2026-09-08T01:00:00.000Z");
    let request = admission(50, base, millis(base));
    core.admit_task(request.clone()).await.unwrap();
    let runner = {
        let core = Arc::clone(&core);
        let task_id = request.task_id.clone();
        tokio::spawn(async move {
            core.run_task(
                &task_id,
                "2026-09-08T01:00:01.000Z".to_owned(),
                millis(base) + 3_000,
            )
            .await
        })
    };
    tokio::time::timeout(StdDuration::from_secs(1), async {
        while executions.started().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("execution claim was established");
    assert_eq!(
        persistence
            .snapshot()
            .task(&request.task_id)
            .unwrap()
            .state(),
        TaskState::Running
    );

    let canceller = {
        let core = Arc::clone(&core);
        let task_id = request.task_id.clone();
        tokio::spawn(async move {
            core.cancel_task(
                &task_id,
                "2026-09-08T01:00:02.000Z".to_owned(),
                millis(base) + 2_000,
            )
            .await
        })
    };
    tokio::time::timeout(StdDuration::from_secs(1), async {
        while !executions.cancellation_reached_claim(&request.execution_id) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cancellation reached the shared execution claim");
    assert!(
        !canceller.is_finished(),
        "cancelled must wait for the claimed executor to verify cleanup"
    );
    release_effect.add_permits(1);
    let cancelled = canceller
        .await
        .expect("cancellation task completed")
        .unwrap();
    assert_eq!(cancelled.state, TaskState::Cancelled);
    assert!(cancelled.cancel_requested);
    assert!(executions.effects().is_empty());
    let runner_result = tokio::time::timeout(StdDuration::from_secs(1), runner)
        .await
        .expect("claimed execution observed cancellation")
        .unwrap()
        .unwrap();
    assert_eq!(runner_result, cancelled);
    assert!(executions.effects().is_empty());
}

/// Its work is always past the point where it could still be cancelled.
struct PastCancelling(FakeExecutions);

impl ExecutionPort for PastCancelling {
    fn claim_and_start<'a>(
        &'a self,
        execution: AdmittedExecution,
    ) -> PortFuture<'a, Result<ExecutionCompletion, ExecutionFailure>> {
        self.0.claim_and_start(execution)
    }

    fn cancel<'a>(
        &'a self,
        _execution_id: &'a UuidV4,
    ) -> PortFuture<'a, Result<ExecutionCancelOutcome, DomainError>> {
        Box::pin(async { Ok(ExecutionCancelOutcome::CompletionWon) })
    }
}

struct CountedReads(FakePersistence, Arc<AtomicUsize>);

impl PersistencePort for CountedReads {
    fn load(&self) -> Result<RuntimeState, DomainError> {
        self.1.fetch_add(1, Ordering::SeqCst);
        self.0.load()
    }

    fn measure(&self, state: &RuntimeState) -> Result<u64, DomainError> {
        self.0.measure(state)
    }

    fn compare_and_commit(
        &self,
        expected_revision: u64,
        candidate: RuntimeState,
    ) -> Result<(), DomainError> {
        self.0.compare_and_commit(expected_revision, candidate)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn i8_task_cancelling_work_that_is_done_waits_for_its_result_without_reading_over_and_over() {
    let executions = FakeExecutions::default();
    let settle = executions.pause_before_effect();
    let reads = Arc::new(AtomicUsize::new(0));
    let capabilities = FakeCapabilities::new(capability(2));
    let core = Arc::new(RuntimeCore::new(
        CountedReads(FakePersistence::default(), Arc::clone(&reads)),
        FakeArtifacts::default(),
        PastCancelling(executions.clone()),
        capabilities.clone(),
        FakeHostControl::new(RecoveryProof::Clean).with_capabilities(capabilities),
    ));
    let base = instant("2026-09-08T01:00:00.000Z");
    let request = admission(51, base, millis(base));
    core.admit_task(request.clone()).await.unwrap();
    let runner = {
        let (core, task_id) = (Arc::clone(&core), request.task_id.clone());
        tokio::spawn(async move {
            core.run_task(
                &task_id,
                "2026-09-08T01:00:01.000Z".to_owned(),
                millis(base) + 3_000,
            )
            .await
        })
    };
    tokio::time::timeout(StdDuration::from_secs(1), async {
        while executions.started().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the Task runs");
    let canceller = {
        let (core, task_id) = (Arc::clone(&core), request.task_id.clone());
        tokio::spawn(async move {
            core.cancel_task(
                &task_id,
                "2026-09-08T01:00:02.000Z".to_owned(),
                millis(base) + 2_000,
            )
            .await
        })
    };
    tokio::time::sleep(StdDuration::from_millis(100)).await;
    assert!(!canceller.is_finished());
    let read = reads.load(Ordering::SeqCst);
    assert!(read < 20, "read {read} times");
    settle.add_permits(1);
    let ended = tokio::time::timeout(StdDuration::from_secs(1), canceller)
        .await
        .expect("the result ends the wait")
        .unwrap()
        .unwrap();
    assert!(ended.ended_at.is_some());
    assert_eq!(ended, runner.await.unwrap().unwrap());
}

#[tokio::test]
async fn i8_task_g03_admitted_executor_and_host_generation_never_change() {
    let (core, persistence, executions, capabilities, host) = make_core();
    executions.set_cancel_cleanup_verified(true);
    let base = instant("2026-09-08T00:00:00.000Z");
    let request = admission(1, base, millis(base));
    let admitted = match core.admit_task(request.clone()).await.unwrap() {
        TaskAdmissionResult::Admitted(snapshot) => snapshot,
        TaskAdmissionResult::Replay(_) => panic!("unexpected replay"),
    };
    let admitted_executor = persistence
        .snapshot()
        .task(&request.task_id)
        .unwrap()
        .executor()
        .cloned()
        .expect("a request Task keeps its admitted executor");

    let mut replacement = capability(99);
    replacement.fence.host_generation = 2;
    capabilities.set(replacement);
    let fetched = core
        .handle_task_control(
            TaskControlCall::Get(TaskGetInput {
                task_id: request.task_id.clone(),
            }),
            timestamp(base + Duration::seconds(1)),
            millis(base) + 1_000,
        )
        .await
        .unwrap();
    assert_eq!(fetched["execution_class"], "app");
    assert_eq!(
        admitted.execution_class.unwrap(),
        admitted_executor.execution_class
    );

    let interrupted = core
        .run_task(
            &request.task_id,
            timestamp(base + Duration::seconds(2)),
            millis(base) + 3_000,
        )
        .await
        .unwrap();
    assert_eq!(interrupted.state, TaskState::Interrupted);
    assert_eq!(
        interrupted.error.as_ref().unwrap().code,
        ErrorCode::StaleAuthority
    );
    assert!(executions.started().is_empty());
    assert!(host.cleanup_reports().is_empty());
    assert_eq!(
        capabilities.current().unwrap().context.readiness,
        RuntimeReadiness::Ready
    );

    core.cancel_task(
        &request.task_id,
        timestamp(base + Duration::seconds(4)),
        millis(base) + 4_000,
    )
    .await
    .unwrap();
    let settled_executor = persistence
        .snapshot()
        .task(&request.task_id)
        .unwrap()
        .executor()
        .cloned()
        .expect("a request Task keeps its admitted executor");
    assert_eq!(settled_executor, admitted_executor);
    assert_eq!(settled_executor.fence.host_generation, 1);
    assert_eq!(settled_executor.capability_generation, 2);
}

/// A settlement the store refuses is repeated until the store takes writes again; the Task then
/// ends instead of staying running, and readiness withdrawn for the fault is restored (issue #1).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn i8_task_a_settlement_refused_by_the_store_lands_once_the_store_recovers() {
    let (core, persistence, executions, capabilities, host) = make_core();
    let core = Arc::new(core);
    let release_effect = executions.pause_before_effect();
    let base = instant("2026-09-08T02:00:00.000Z");
    let request = admission(60, base, millis(base));
    core.admit_task(request.clone()).await.unwrap();
    let runner = {
        let core = Arc::clone(&core);
        let task_id = request.task_id.clone();
        tokio::spawn(async move {
            core.run_task(
                &task_id,
                "2026-09-08T02:00:01.000Z".to_owned(),
                millis(base) + 1_000,
            )
            .await
        })
    };
    tokio::time::timeout(StdDuration::from_secs(1), async {
        while executions.started().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("execution claim was established");

    persistence.set_unwritable(true);
    release_effect.add_permits(1);
    tokio::time::timeout(StdDuration::from_secs(5), async {
        while host.store_write_failures().is_empty() {
            tokio::time::sleep(StdDuration::from_millis(5)).await;
        }
    })
    .await
    .expect("the settlement met the unwritable store");
    assert_eq!(
        capabilities.current().unwrap().context.readiness,
        RuntimeReadiness::Unavailable
    );
    assert!(!runner.is_finished(), "the settlement waits for the store");
    assert_eq!(
        persistence
            .snapshot()
            .task(&request.task_id)
            .unwrap()
            .state(),
        TaskState::Running
    );

    persistence.set_unwritable(false);
    let settled = tokio::time::timeout(StdDuration::from_secs(10), runner)
        .await
        .expect("the settlement landed once the store took writes")
        .unwrap()
        .unwrap();
    assert_eq!(settled.state, TaskState::Failed);
    assert_eq!(
        persistence
            .snapshot()
            .task(&request.task_id)
            .unwrap()
            .state(),
        settled.state
    );
    assert_eq!(
        capabilities.current().unwrap().context.readiness,
        RuntimeReadiness::Ready
    );
}

#[tokio::test]
async fn nothing_starts_until_what_ran_before_a_pause_has_ended() {
    let folder = std::env::temp_dir().join(format!("droidbridge-hold-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let (core, persistence, executions, _, _) = make_core();
    let core = core.with_pause(runtime::Pause::new(&folder));
    let base = Utc::now();
    let queued = admission(1, base, millis(base));
    core.admit_task(queued.clone()).await.unwrap();
    let waiting = admission(2, base, millis(base));
    core.admit_task(waiting.clone()).await.unwrap();

    // The user has gone on already, yet the work of before is not done.
    let hold = core.hold_for_pause().unwrap();
    let ended = core
        .run_task(&queued.task_id, timestamp(base), millis(base))
        .await
        .unwrap();
    assert_eq!(ended.state, TaskState::Cancelled);
    let refused = core
        .admit_task(admission(3, base, millis(base)))
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::PermissionDenied);
    runtime::end_all_work(core.clone(), hold).await.unwrap();
    let state = persistence.snapshot();
    assert_eq!(
        state.task(&waiting.task_id).unwrap().state(),
        TaskState::Cancelled
    );
    assert!(executions.started().is_empty());
    core.admit_task(admission(3, base, millis(base)))
        .await
        .unwrap();
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn a_request_id_is_not_taken_twice_while_its_task_is_kept() {
    let (core, persistence, _, _, _) = make_core();
    let base = Utc::now();
    let task = admission(1, base, millis(base));
    core.admit_task(task.clone()).await.unwrap();
    core.cancel_task(&task.task_id, timestamp(base), millis(base))
        .await
        .unwrap();
    let mut state = persistence.load().unwrap();
    let expected = state.revision;
    state.dedup.forget(&task.request_id);
    state.revision += 1;
    persistence.compare_and_commit(expected, state).unwrap();

    let refused = core.admit_task(task).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidArgument);
    assert_eq!(persistence.snapshot().tasks.len(), 1);
}
