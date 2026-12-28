//! I10 MCP facade gates: method set, header/envelope validation, bearer authentication,
//! tool/resource mapping and routing without owned business truth.

use domain::DomainError;
use runtime::{
    McpArtifactReply, McpFacade, McpHost, McpRequest, McpResponse, PortFuture, mcp_resource_cursor,
    mcp_resource_cursor_ref,
};
use serde_json::{Value, json};
use std::{
    io::{Seek, SeekFrom, Write},
    sync::{Arc, Mutex},
};

const TOKEN: &str = "tXw1sO3n6b2WqQm9J0gKf8yVhZcR4dLpA7eNuTiYkMs";
const REQUEST_ID: &str = "99200000-0000-4000-8000-000000000001";

#[derive(Default)]
struct HostState {
    submitted: Vec<Value>,
    queries: Vec<Value>,
    submit_reply: Option<Result<Value, ()>>,
    submit_error: Option<DomainError>,
    query_replies: Vec<(Value, Option<Vec<u8>>)>,
}

#[derive(Clone, Default)]
struct RecordingHost(Arc<Mutex<HostState>>);

impl RecordingHost {
    fn reply_submit(&self, response: Value) {
        self.0.lock().unwrap().submit_reply = Some(Ok(response));
    }

    fn fail_submit(&self) {
        self.0.lock().unwrap().submit_reply = Some(Err(()));
    }

    fn fail_submit_with(&self, error: DomainError) {
        let mut state = self.0.lock().unwrap();
        state.submit_reply = Some(Err(()));
        state.submit_error = Some(error);
    }

    fn queue_query(&self, payload: Value, bytes: Option<&[u8]>) {
        self.0
            .lock()
            .unwrap()
            .query_replies
            .push((payload, bytes.map(<[u8]>::to_vec)));
    }

    fn submitted(&self) -> Vec<Value> {
        self.0.lock().unwrap().submitted.clone()
    }

    fn queries(&self) -> Vec<Value> {
        self.0.lock().unwrap().queries.clone()
    }
}

impl McpHost for RecordingHost {
    fn submit<'a>(&'a self, envelope: Vec<u8>) -> PortFuture<'a, Result<Vec<u8>, DomainError>> {
        Box::pin(async move {
            let mut state = self.0.lock().unwrap();
            state
                .submitted
                .push(serde_json::from_slice(&envelope).unwrap());
            match state.submit_reply.clone() {
                Some(Ok(response)) => Ok(serde_json::to_vec(&response).unwrap()),
                _ => Err(state.submit_error.clone().unwrap_or(DomainError::new(
                    contract::ErrorCode::CapabilityUnavailable,
                    "Runtime unavailable",
                ))),
            }
        })
    }

    fn artifact_query<'a>(
        &'a self,
        query: Value,
    ) -> PortFuture<'a, Result<McpArtifactReply, DomainError>> {
        Box::pin(async move {
            let mut state = self.0.lock().unwrap();
            state.queries.push(query);
            if state.query_replies.is_empty() {
                return Err(DomainError::new(
                    contract::ErrorCode::IoError,
                    "artifact store unavailable",
                ));
            }
            let (payload, bytes) = state.query_replies.remove(0);
            let descriptor = bytes.map(|bytes| {
                let mut file = tempfile();
                file.write_all(&bytes).unwrap();
                file.seek(SeekFrom::Start(0)).unwrap();
                file
            });
            Ok(McpArtifactReply {
                payload,
                descriptor,
            })
        })
    }
}

fn tempfile() -> std::fs::File {
    let path = std::env::temp_dir().join(format!(
        "droidbridge-i10-mcp-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    std::fs::remove_file(path).unwrap();
    file
}

fn facade() -> (McpFacade<RecordingHost>, RecordingHost) {
    let host = RecordingHost::default();
    (
        McpFacade::new(host.clone(), "0.1.0".to_owned()).unwrap(),
        host,
    )
}

fn meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
    })
}

fn body(id: Value, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn headers(method: &str, name: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![
        ("Host".to_owned(), "127.0.0.1:18765".to_owned()),
        ("Authorization".to_owned(), format!("Bearer {TOKEN}")),
        ("Content-Type".to_owned(), "application/json".to_owned()),
        (
            "Accept".to_owned(),
            "application/json, text/event-stream".to_owned(),
        ),
        ("MCP-Protocol-Version".to_owned(), "2026-07-28".to_owned()),
        ("Mcp-Method".to_owned(), method.to_owned()),
    ];
    if let Some(name) = name {
        headers.push(("Mcp-Name".to_owned(), name.to_owned()));
    }
    headers
}

fn request(method: &str, name: Option<&str>, body: &Value) -> McpRequest {
    McpRequest {
        method: "POST".to_owned(),
        headers: headers(method, name),
        body: serde_json::to_vec(body).unwrap(),
    }
}

fn with_header(mut request: McpRequest, name: &str, value: Option<&str>) -> McpRequest {
    request
        .headers
        .retain(|(header, _)| !header.eq_ignore_ascii_case(name));
    if let Some(value) = value {
        request.headers.push((name.to_owned(), value.to_owned()));
    }
    request
}

fn json_body(response: &McpResponse) -> Value {
    serde_json::from_slice(response.body.as_ref().expect("JSON body")).unwrap()
}

fn tool_call(name: &str, arguments: Value) -> McpRequest {
    let mut meta = meta();
    meta["io.droidbridge/requestId"] = json!(REQUEST_ID);
    request(
        "tools/call",
        Some(name),
        &body(
            json!(7),
            "tools/call",
            json!({"name": name, "arguments": arguments, "_meta": meta}),
        ),
    )
}

fn assert_schema_refs_resolve(schema: &Value, value: &Value) {
    match value {
        Value::Object(fields) => {
            if let Some(reference) = fields.get("$ref") {
                let pointer = reference.as_str().unwrap().strip_prefix('#').unwrap();
                assert!(
                    schema.pointer(pointer).is_some(),
                    "unresolved reference {pointer}"
                );
            }
            for field in fields.values() {
                assert_schema_refs_resolve(schema, field);
            }
        }
        Value::Array(values) => {
            for value in values {
                assert_schema_refs_resolve(schema, value);
            }
        }
        _ => {}
    }
}

#[tokio::test]
async fn i10_g04_supported_method_set_is_exactly_the_five_2026_methods() {
    let (facade, _) = facade();
    let discover = facade
        .handle(
            request(
                "server/discover",
                None,
                &body(json!(1), "server/discover", json!({"_meta": meta()})),
            ),
            TOKEN,
        )
        .await;
    assert_eq!(discover.status, 200);
    assert_eq!(
        json_body(&discover),
        json!({"jsonrpc": "2.0", "id": 1, "result": {
            "resultType": "complete",
            "supportedVersions": ["2026-07-28"],
            "capabilities": {"tools": {}, "resources": {}},
            "ttlMs": 0,
            "cacheScope": "private",
            "_meta": {"io.modelcontextprotocol/serverInfo": {"name": "DroidBridge", "version": "0.1.0"}},
        }})
    );

    let listed = facade
        .handle(
            request(
                "tools/list",
                None,
                &body(json!("list"), "tools/list", json!({"_meta": meta()})),
            ),
            TOKEN,
        )
        .await;
    let listed = json_body(&listed);
    let tools = listed["result"]["tools"].as_array().unwrap();
    assert_eq!(
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        runtime::MCP_TOOL_NAMES.to_vec()
    );
    let artifact = contract::generated_artifacts()
        .into_iter()
        .find(|artifact| artifact.relative_path == "contract-schema.v1.json")
        .unwrap();
    let contract_schema: Value = serde_json::from_slice(&artifact.bytes).unwrap();
    let definitions = &contract_schema["schemas"]["public_request"]["$defs"];
    for tool in tools {
        for schema in [&tool["inputSchema"], &tool["outputSchema"]] {
            assert_schema_refs_resolve(schema, schema);
        }
        for (name, definition) in tool["inputSchema"]["$defs"].as_object().unwrap() {
            assert_eq!(
                definition, &definitions[name],
                "retained definition {name} changed"
            );
        }
        assert!(tool["inputSchema"]["$defs"].get("PublicPayload").is_none());
        let examples = tool["inputSchema"]["examples"].as_array().unwrap();
        assert!(!examples.is_empty());
        for example in examples {
            let mut payload = example.as_object().unwrap().clone();
            payload.insert("tool".to_owned(), tool["name"].clone());
            serde_json::from_value::<contract::PublicPayload>(Value::Object(payload))
                .expect("advertised example must deserialize as the actual tool");
        }
        let mut keys = tool
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        keys.sort();
        assert_eq!(
            keys,
            vec![
                "annotations",
                "description",
                "inputSchema",
                "name",
                "outputSchema",
                "title"
            ]
        );
        let hints = tool["annotations"].as_object().unwrap();
        for hint in [
            "readOnlyHint",
            "destructiveHint",
            "idempotentHint",
            "openWorldHint",
        ] {
            assert!(hints[hint].is_boolean(), "{hint} is declared");
        }
        // Only the status/catalog tool is read-only; every tool with a mutating action says so.
        assert_eq!(hints["readOnlyHint"], tool["name"] == "context");
        assert_eq!(hints["destructiveHint"], tool["name"] != "context");
        // The caller never supplies `tool`; the root is the generated `{action,input}` union.
        assert!(tool["inputSchema"].pointer("/properties/tool").is_none());
        assert_eq!(
            tool["inputSchema"]["oneOf"].as_array().unwrap().len(),
            contract::ACTION_SPECS
                .iter()
                .filter(|spec| spec.tool == tool["name"])
                .count()
        );
        assert_eq!(tool["inputSchema"]["unevaluatedProperties"], false);
        assert_eq!(
            tool["outputSchema"]["anyOf"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["title"],
            "PublicError"
        );
    }
    assert!(listed["result"].get("nextCursor").is_none());
    println!(
        "MCP_SCHEMA_METRICS input_bytes={} tool_list_bytes={}",
        tools
            .iter()
            .map(|tool| serde_json::to_vec(&tool["inputSchema"]).unwrap().len())
            .sum::<usize>(),
        serde_json::to_vec(&listed).unwrap().len()
    );

    for (method, status, code) in [
        ("prompts/list", 404, -32601),
        ("initialize", 404, -32601),
        ("subscriptions/listen", 404, -32601),
    ] {
        let response = facade
            .handle(
                request(
                    method,
                    None,
                    &body(json!(2), method, json!({"_meta": meta()})),
                ),
                TOKEN,
            )
            .await;
        assert_eq!(response.status, status, "{method}");
        assert_eq!(json_body(&response)["error"]["code"], code, "{method}");
    }
}

#[tokio::test]
async fn i10_g05_header_and_envelope_validation_is_deterministic() {
    let (facade, host) = facade();
    let list = || {
        request(
            "tools/list",
            None,
            &body(json!(3), "tools/list", json!({"_meta": meta()})),
        )
    };

    let cases: Vec<(McpRequest, u16, Option<i64>)> = vec![
        (
            McpRequest {
                method: "GET".to_owned(),
                ..list()
            },
            405,
            None,
        ),
        (
            with_header(list(), "Host", Some("192.168.1.2:18765")),
            403,
            None,
        ),
        (
            with_header(list(), "Host", Some("localhost.evil.example:18765")),
            403,
            None,
        ),
        (with_header(list(), "Host", Some("127.0.0.1:")), 403, None),
        (
            with_header(list(), "Origin", Some("https://evil.example")),
            403,
            None,
        ),
        (
            with_header(list(), "Content-Type", Some("text/plain")),
            415,
            None,
        ),
        (
            with_header(list(), "Accept", Some("application/json")),
            406,
            None,
        ),
        (
            McpRequest {
                body: vec![b' '; runtime::MCP_BODY_LIMIT_BYTES + 1],
                ..list()
            },
            413,
            None,
        ),
        (
            McpRequest {
                body: b"{not json".to_vec(),
                ..list()
            },
            400,
            Some(-32700),
        ),
        (
            McpRequest {
                body: serde_json::to_vec(&json!([body(json!(1), "tools/list", json!({}))]))
                    .unwrap(),
                ..list()
            },
            400,
            Some(-32600),
        ),
        (
            with_header(list(), "MCP-Protocol-Version", Some("latest")),
            400,
            Some(-32020),
        ),
        (
            with_header(list(), "MCP-Protocol-Version", Some("2024-11-05")),
            400,
            Some(-32022),
        ),
        (
            with_header(list(), "Mcp-Method", Some("tools/call")),
            400,
            Some(-32020),
        ),
        (
            with_header(list(), "Mcp-Name", Some("context")),
            400,
            Some(-32020),
        ),
        (
            request(
                "tools/list",
                None,
                &body(
                    json!(4),
                    "tools/list",
                    json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}}),
                ),
            ),
            200,
            Some(-32602),
        ),
        (
            request(
                "tools/list",
                None,
                &body(
                    json!(5),
                    "tools/list",
                    json!({"_meta": {
                        "io.modelcontextprotocol/protocolVersion": "2026-07-01",
                        "io.modelcontextprotocol/clientCapabilities": {},
                    }}),
                ),
            ),
            400,
            Some(-32020),
        ),
        (
            request(
                "tools/list",
                None,
                &json!({"jsonrpc": "1.0", "id": 6, "method": "tools/list", "params": {"_meta": meta()}}),
            ),
            200,
            Some(-32600),
        ),
    ];
    for (index, (candidate, status, code)) in cases.into_iter().enumerate() {
        let response = facade.handle(candidate, TOKEN).await;
        assert_eq!(response.status, status, "case {index}");
        match code {
            Some(code) => assert_eq!(json_body(&response)["error"]["code"], code, "case {index}"),
            None => assert!(response.body.is_none(), "case {index}"),
        }
    }

    // `adb forward tcp:9000 tcp:<port>` delivers the port the client dialled; the name still
    // has to be loopback.
    for forwarded in ["127.0.0.1:9000", "localhost:9000", "localhost"] {
        let response = facade
            .handle(with_header(list(), "Host", Some(forwarded)), TOKEN)
            .await;
        assert_eq!(response.status, 200, "{forwarded}");
        assert!(
            json_body(&response)["result"]["tools"].is_array(),
            "{forwarded}"
        );
    }

    let unsupported = facade
        .handle(
            with_header(list(), "MCP-Protocol-Version", Some("2024-11-05")),
            TOKEN,
        )
        .await;
    assert_eq!(
        json_body(&unsupported)["error"]["data"],
        json!({
            "supported": ["2026-07-28", "2025-11-25", "2025-06-18", "2025-03-26"],
            "requested": "2024-11-05",
        })
    );

    // A notification is refused with no body and no business side effect.
    let notification = facade
        .handle(
            McpRequest {
                body: serde_json::to_vec(&json!({"jsonrpc": "2.0", "method": "tools/list"}))
                    .unwrap(),
                ..list()
            },
            TOKEN,
        )
        .await;
    assert_eq!(
        notification,
        McpResponse {
            status: 400,
            body: None
        }
    );

    // tools/call requires Mcp-Name equal to params.name before any business admission.
    let unnamed = with_header(
        tool_call("context", json!({"action": "status", "input": {}})),
        "Mcp-Name",
        None,
    );
    assert_eq!(
        json_body(&facade.handle(unnamed, TOKEN).await)["error"]["code"],
        -32020
    );
    let misnamed = with_header(
        tool_call("context", json!({"action": "status", "input": {}})),
        "Mcp-Name",
        Some("filesystem"),
    );
    assert_eq!(
        json_body(&facade.handle(misnamed, TOKEN).await)["error"]["code"],
        -32020
    );
    assert!(host.submitted().is_empty());
}

#[tokio::test]
async fn i10_g06_bearer_authentication_admits_only_the_committed_token() {
    let (facade, host) = facade();
    host.reply_submit(json!({
        "protocol_version": 1, "request_id": REQUEST_ID, "outcome": "success",
        "result": {"current_namespace": "", "root_tools": [], "siblings": [], "actions": []},
    }));
    let call = || tool_call("context", json!({"action": "catalog", "input": {}}));

    for candidate in [
        with_header(call(), "Authorization", None),
        with_header(call(), "Authorization", Some("Bearer wrong")),
        with_header(call(), "Authorization", Some(&format!("bearer {TOKEN}"))),
        with_header(call(), "Authorization", Some(TOKEN)),
    ] {
        assert_eq!(
            facade.handle(candidate, TOKEN).await,
            McpResponse {
                status: 401,
                body: None
            }
        );
    }
    // After rotation the previously committed token is refused on the very next request.
    assert_eq!(
        facade
            .handle(call(), "Q2Vk5Yv0nLm8sX1rT4aZ7uB3cW6eH9jK2pF5gD8iM0o")
            .await
            .status,
        401
    );
    assert_eq!(facade.handle(call(), "").await.status, 401);
    assert!(host.submitted().is_empty());

    assert_eq!(facade.handle(call(), TOKEN).await.status, 200);
    assert_eq!(host.submitted().len(), 1);
}

#[tokio::test]
async fn i10_g07_tool_and_resource_references_map_deterministically() {
    let (facade, host) = facade();
    host.reply_submit(json!({
        "protocol_version": 1, "request_id": REQUEST_ID, "outcome": "success",
        "result": {"exit_code": 0, "stdout_ref": "dbref:stdout:99300000-0000-4000-8000-000000000001",
                   "nested": {"image_ref": "dbref:image:99300000-0000-4000-8000-000000000002"}},
    }));
    host.queue_query(
        json!({"artifacts": [
            {"ref": "dbref:image:99300000-0000-4000-8000-000000000002", "expires_at": "2026-09-16T08:00:00.000Z"},
            {"ref": "dbref:stdout:99300000-0000-4000-8000-000000000001", "expires_at": "2026-09-16T08:00:01.000Z"},
        ]}),
        None,
    );
    let called = json_body(
        &facade
            .handle(
                tool_call(
                    "command",
                    json!({"action": "run", "input": {"command": "id", "run_as": "app"}}),
                ),
                TOKEN,
            )
            .await,
    );
    assert_eq!(
        host.submitted(),
        vec![json!({
            "protocol_version": 1,
            "request_id": REQUEST_ID,
            "caller": "local",
            "payload": {"tool": "command", "action": "run", "input": {"command": "id", "run_as": "app"}},
        })]
    );
    let result = &called["result"];
    assert_eq!(result["resultType"], "complete");
    assert_eq!(result["isError"], false);
    assert_eq!(
        result["content"][0]["text"],
        serde_json::to_string(&result["structuredContent"]).unwrap()
    );
    assert_eq!(
        result["_meta"]["io.droidbridge/refExpiries"],
        json!({
            "dbref:image:99300000-0000-4000-8000-000000000002": "2026-09-16T08:00:00.000Z",
            "dbref:stdout:99300000-0000-4000-8000-000000000001": "2026-09-16T08:00:01.000Z",
        })
    );
    assert_eq!(
        host.queries(),
        vec![
            json!({"protocol_version": 1, "artifact_query": {"operation": "metadata", "refs": [
                "dbref:image:99300000-0000-4000-8000-000000000002",
                "dbref:stdout:99300000-0000-4000-8000-000000000001",
            ]}})
        ]
    );

    // A business failure is the exact R-CONTRACT-002 error with isError=true, never a JSON-RPC code.
    let error =
        json!({"code": "CAPABILITY_UNAVAILABLE", "operation": "command.run", "retryable": false});
    host.reply_submit(json!({"protocol_version": 1, "request_id": REQUEST_ID, "outcome": "error", "error": error}));
    let failed = json_body(
        &facade
            .handle(
                tool_call(
                    "command",
                    json!({"action": "run", "input": {"command": "id", "run_as": "root"}}),
                ),
                TOKEN,
            )
            .await,
    );
    // The failure also says what to do next, so a client acts instead of guessing from the code.
    let mut expected = error.clone();
    expected["message"] = json!(
        "That capability is not available right now. Call context status to see which \
         capabilities are available and why."
    );
    assert_eq!(failed["result"]["structuredContent"], expected);
    assert_eq!(failed["result"]["isError"], true);
    assert!(
        failed["result"]["_meta"]
            .get("io.droidbridge/refExpiries")
            .is_none()
    );

    // Typing names its own next step: the target is not an editor, or no editor has focus.
    for (input, code, starts) in [
        (
            json!({"operation": "text", "text": "hi", "node_ref": "n/1"}),
            "UNSUPPORTED",
            "That node does not accept text.",
        ),
        (
            json!({"operation": "text", "text": "hi", "observation_id": "99300000-0000-4000-8000-000000000098"}),
            "CAPABILITY_UNAVAILABLE",
            "No editor has input focus.",
        ),
    ] {
        let error = json!({"code": code, "operation": "visual.interact", "retryable": false});
        host.reply_submit(json!({"protocol_version": 1, "request_id": REQUEST_ID, "outcome": "error", "error": error}));
        let failed = json_body(
            &facade
                .handle(
                    tool_call("visual", json!({"action": "interact", "input": input})),
                    TOKEN,
                )
                .await,
        );
        let message = failed["result"]["structuredContent"]["message"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        assert!(message.starts_with(starts), "{message}");
    }

    // A reason the Runtime wrote itself is kept, and a code with no next step is left alone.
    for error in [
        json!({"code": "RESOURCE_LIMIT", "operation": "command.run", "retryable": false,
               "message": "the Runtime's own reason"}),
        json!({"code": "IO_ERROR", "operation": "command.run", "retryable": false}),
    ] {
        host.reply_submit(json!({"protocol_version": 1, "request_id": REQUEST_ID, "outcome": "error", "error": error}));
        let failed = json_body(
            &facade
                .handle(
                    tool_call(
                        "command",
                        json!({"action": "run", "input": {"command": "id", "run_as": "root"}}),
                    ),
                    TOKEN,
                )
                .await,
        );
        assert_eq!(failed["result"]["structuredContent"], error);
    }

    // Arguments outside the tool's generated union are -32602, and the rejection names the field
    // that has to change.
    for (tool, arguments, field, reason) in [
        (
            "command",
            json!({"action": "run"}),
            "params.arguments.input.command",
            concat!(
                "required; takes command (string), run_as (app|shell|root), ",
                "optional as_task (boolean, default false), optional cwd (string), ",
                "optional max_output_bytes (integer 1024..1048576, default 65536), optional stdin (string), ",
                "optional timeout_ms (integer 1000..3600000, default 30000)"
            ),
        ),
        (
            "command",
            json!({"action": "run", "input": {"command": "id", "run_as": "app"}, "extra": true}),
            "params.arguments.extra",
            concat!(
                "unknown field; only action and input go here, and an action's fields go inside input: ",
                r#"{"action":"run","input":{"extra":"..."}}"#
            ),
        ),
        (
            "context",
            json!({"action": "catalog", "namespace": "command"}),
            "params.arguments.namespace",
            concat!(
                "unknown field; only action and input go here, and an action's fields go inside input: ",
                r#"{"action":"catalog","input":{"namespace":"..."}}"#
            ),
        ),
        (
            "command",
            json!({"action": "catalog", "input": {"namespace": "command"}}),
            "params.name",
            concat!(
                "only the tool context has catalog; call context with ",
                r#"{"action":"catalog","input":{"namespace":"command"}}"#
            ),
        ),
        (
            "android",
            json!({"input": {}}),
            "params.arguments.action",
            "required, one of: package, launch, intent, clipboard, notification",
        ),
        (
            "android",
            json!({"action": "start", "input": {}}),
            "params.arguments.action",
            "required, one of: package, launch, intent, clipboard, notification",
        ),
        (
            "android",
            json!({"action": "launch", "input": {"package_name": "a.b"}}),
            "params.arguments.input.operation",
            concat!(
                "required, one of: package, component; takes operation=package, ",
                "package_name (string), optional screen (main|second); or class_name (string), operation=component, ",
                "package_name (string)"
            ),
        ),
        (
            "android",
            json!({"action": "launch", "input": {"operation": "package", "package": "a.b"}}),
            "params.arguments.input.package_name",
            "required; takes operation=package, package_name (string), optional screen (main|second)",
        ),
        (
            "android",
            json!({"action": "clipboard", "input": {"operation": "read", "text": "x"}}),
            "params.arguments.input.text",
            "unknown field; takes operation=read",
        ),
        (
            "visual",
            json!({"action": "interact", "input": {"operation": "tap", "x": 1, "y": 2}}),
            "params.arguments.input.target",
            concat!(
                "required, one of: node, coordinate; takes node_ref (string), ",
                "operation (tap|long_press), target=node, optional lease_id (string), optional observe (boolean); or ",
                "observation_id (string), operation (tap|long_press), target=coordinate, ",
                "x (integer 0..), y (integer 0..), optional lease_id (string), optional observe (boolean)"
            ),
        ),
        (
            "visual",
            json!({"action": "observe", "input": {"max_nodes": "secret-value"}}),
            "params.arguments.input.max_nodes",
            "expected integer 1..5000",
        ),
        (
            "task_control",
            json!({"action": "get", "input": {"task_id": "not-a-task"}}),
            "params.arguments.input.task_id",
            "expected a whole UUIDv4 as an earlier answer gave it",
        ),
        (
            "filesystem",
            json!({"action": "read", "input": {"target": {"type": "path"}}}),
            "params.arguments.input.target.value",
            "required; takes type (path|content_uri), value (string)",
        ),
    ] {
        let response = json_body(&facade.handle(tool_call(tool, arguments), TOKEN).await);
        assert_eq!(response["error"]["code"], -32602);
        assert_eq!(response["error"]["data"]["field"], field, "{response}");
        assert_eq!(response["error"]["data"]["reason"], reason);
        assert_eq!(
            response["error"]["message"],
            format!("Invalid params: {field}: {reason}")
        );
    }
    // A refused step of a sequence says which one it is and what is wrong with it.
    for (step, message) in [
        (
            json!({"operation": "tap", "lable": "OK"}),
            "input.steps[1].lable: unknown field",
        ),
        (
            json!({"operation": "tap", "label": "OK", "node_ref": "1"}),
            "step 2: give label or node_ref, not both",
        ),
        (
            json!({"operation": "swipe", "label": "OK"}),
            "step 2: unknown variant `swipe`",
        ),
        (
            json!({"operation": "tap", "observation_id": REQUEST_ID, "x": 5}),
            "step 2: missing field `y`",
        ),
    ] {
        let steps = json!([{"operation": "tap", "label": "More"}, step]);
        let response = json_body(
            &facade
                .handle(
                    tool_call(
                        "visual",
                        json!({"action": "sequence", "input": {"steps": steps}}),
                    ),
                    TOKEN,
                )
                .await,
        );
        let refused = response["error"]["message"].as_str().unwrap_or_default();
        assert!(refused.contains(message), "{response}");
    }
    // Focused text and keys must name the observation they are meant for; Wake Up has no screen
    // to observe and is the one key that need not.
    for (action, input) in [
        ("interact", json!({"operation": "text", "text": "hi"})),
        ("interact", json!({"operation": "key", "key_code": 4})),
        (
            "sequence",
            json!({"steps": [
                {"operation": "tap", "node_ref": "n/1"},
                {"operation": "text", "text": "hi"}
            ]}),
        ),
    ] {
        let response = json_body(
            &facade
                .handle(
                    tool_call("visual", json!({"action": action, "input": input})),
                    TOKEN,
                )
                .await,
        );
        assert_eq!(response["error"]["code"], -32602);
        assert_eq!(
            response["error"]["data"]["field"],
            "params.arguments.input.observation_id"
        );
    }
    let wake_error = json!({"code": "CAPABILITY_UNAVAILABLE", "operation": "visual.interact", "retryable": false});
    host.reply_submit(json!({"protocol_version": 1, "request_id": REQUEST_ID, "outcome": "error", "error": wake_error}));
    let wake = json_body(
        &facade
            .handle(
                tool_call(
                    "visual",
                    json!({"action": "interact", "input": {"operation": "key", "key_code": 224}}),
                ),
                TOKEN,
            )
            .await,
    );
    assert!(wake.get("error").is_none(), "{wake}");
    let unknown_tool = tool_call(
        "automation.execution",
        json!({"action": "run", "input": {}}),
    );
    let unknown = json_body(&facade.handle(unknown_tool, TOKEN).await);
    assert_eq!(unknown["error"]["code"], -32602);
    assert_eq!(unknown["error"]["data"]["field"], "params.name");

    // resources/list projects `{uri,name,mimeType?,size}` and passes the server-issued cursor.
    let cursor = mcp_resource_cursor("dbref:data:99300000-0000-4000-8000-000000000003");
    assert_eq!(
        mcp_resource_cursor_ref(&cursor).as_deref(),
        Some("dbref:data:99300000-0000-4000-8000-000000000003")
    );
    assert_eq!(mcp_resource_cursor_ref("not a cursor!"), None);
    host.queue_query(
        json!({"resources": [
            {"uri": "dbref:image:99300000-0000-4000-8000-000000000002", "mime": "image/png", "size": 4},
            {"uri": "dbref:data:99300000-0000-4000-8000-000000000003", "size": 3},
        ], "next_cursor": cursor}),
        None,
    );
    let listed = json_body(
        &facade
            .handle(
                request(
                    "resources/list",
                    None,
                    &body(json!(8), "resources/list", json!({"_meta": meta()})),
                ),
                TOKEN,
            )
            .await,
    );
    assert_eq!(
        listed["result"]["resources"],
        json!([
            {"uri": "dbref:image:99300000-0000-4000-8000-000000000002", "name": "dbref:image:99300000-0000-4000-8000-000000000002", "mimeType": "image/png", "size": 4},
            {"uri": "dbref:data:99300000-0000-4000-8000-000000000003", "name": "dbref:data:99300000-0000-4000-8000-000000000003", "size": 3},
        ])
    );
    assert_eq!(listed["result"]["nextCursor"], cursor);
    host.queue_query(json!({"error": "invalid_cursor"}), None);
    let invalid = facade
        .handle(
            request(
                "resources/list",
                None,
                &body(
                    json!(9),
                    "resources/list",
                    json!({"cursor": "stale", "_meta": meta()}),
                ),
            ),
            TOKEN,
        )
        .await;
    assert_eq!(json_body(&invalid)["error"]["code"], -32602);

    // resources/read: UTF-8 text, arbitrary bytes and images use their exact content shapes.
    let read = |uri: &str| {
        request(
            "resources/read",
            Some(uri),
            &body(
                json!(10),
                "resources/read",
                json!({"uri": uri, "_meta": meta()}),
            ),
        )
    };
    let text_uri = "dbref:stdout:99300000-0000-4000-8000-000000000001";
    host.queue_query(
        json!({"uri": text_uri, "kind": "stdout", "size": 6}),
        Some(b"uid=0\n"),
    );
    assert_eq!(
        json_body(&facade.handle(read(text_uri), TOKEN).await)["result"]["contents"],
        json!([{"uri": text_uri, "text": "uid=0\n"}])
    );
    let data_uri = "dbref:data:99300000-0000-4000-8000-000000000003";
    host.queue_query(
        json!({"uri": data_uri, "kind": "data", "size": 3}),
        Some(&[0xff, 0x00, 0xfe]),
    );
    assert_eq!(
        json_body(&facade.handle(read(data_uri), TOKEN).await)["result"]["contents"],
        json!([{"uri": data_uri, "mimeType": "application/octet-stream", "blob": "/wD+"}])
    );
    let image_uri = "dbref:image:99300000-0000-4000-8000-000000000002";
    host.queue_query(
        json!({"uri": image_uri, "kind": "image", "mime": "image/png", "size": 4}),
        Some(b"\x89PNG"),
    );
    assert_eq!(
        json_body(&facade.handle(read(image_uri), TOKEN).await)["result"]["contents"],
        json!([{"uri": image_uri, "mimeType": "image/png", "blob": "iVBORw=="}])
    );
    // A capture is not a resource; the caller is told which reader serves it.
    let capture_uri = "dbref:capture:99300000-0000-4000-8000-000000000003";
    let capture = json_body(&facade.handle(read(capture_uri), TOKEN).await);
    assert_eq!(capture["error"]["code"], -32602, "{capture}");
    assert!(
        capture["error"]["data"]["reason"]
            .as_str()
            .unwrap()
            .contains("network action capture")
    );
    host.queue_query(json!({"error": "not_found"}), None);
    let missing = json_body(&facade.handle(read("dbref:stdout:gone"), TOKEN).await);
    assert_eq!(missing["error"]["code"], -32602);
    assert_eq!(missing["error"]["data"]["field"], "params.uri");

    // A short descriptor never yields a partial result.
    host.queue_query(
        json!({"uri": text_uri, "kind": "stdout", "size": 99}),
        Some(b"uid=0\n"),
    );
    assert_eq!(
        json_body(&facade.handle(read(text_uri), TOKEN).await)["error"]["code"],
        -32603
    );
}

#[tokio::test]
async fn i10_g07_visual_image_is_returned_inline_with_its_structured_reference() {
    let (facade, host) = facade();
    let image_uri = "dbref:image:99300000-0000-4000-8000-000000000099";
    host.reply_submit(json!({
        "protocol_version": 1,
        "request_id": REQUEST_ID,
        "outcome": "success",
        "result": {
            "observation_id": "99300000-0000-4000-8000-000000000098",
            "observed_at": "2026-09-15T08:00:00.000Z",
            "screen": "main",
            "display": {"width": 1080, "height": 2400, "rotation": 0},
            "interact": {"coordinate": true, "ttl_ms": 30000},
            "image_ref": image_uri,
            "image_format": "jpeg"
        }
    }));
    host.queue_query(
        json!({"artifacts": [{
            "ref": image_uri,
            "expires_at": "2026-09-16T08:00:00.000Z"
        }]}),
        None,
    );
    host.queue_query(
        json!({"uri": image_uri, "kind": "image", "mime": "image/jpeg", "size": 4}),
        Some(&[0xff, 0xd8, 0xff, 0xd9]),
    );

    let called = json_body(
        &facade
            .handle(
                tool_call(
                    "visual",
                    json!({
                        "action": "observe",
                        "input": {"include_image": true, "include_nodes": false}
                    }),
                ),
                TOKEN,
            )
            .await,
    );

    assert_eq!(
        called["result"]["content"][0]["text"],
        format!(
            "observation_id: 99300000-0000-4000-8000-000000000098\n\
             screen: main\n\
             display: 1080x2400, rotation 0\n\
             interact: coordinate targets and node targets; valid 30000 ms\n\
             image: {image_uri} (jpeg)\n"
        )
    );
    assert_eq!(called["result"]["content"][1]["type"], "image");
    assert_eq!(called["result"]["content"][1]["mimeType"], "image/jpeg");
    assert_eq!(called["result"]["content"][1]["data"], "/9j/2Q==");
    assert_eq!(
        called["result"]["structuredContent"]["image_ref"],
        image_uri
    );
}

#[tokio::test]
async fn i10_mcp_a_refusal_shows_the_model_the_screen_that_came_with_it() {
    let (facade, host) = facade();
    let id = "018f47f2-26a8-4f26-8a65-728feb0e8461";
    host.reply_submit(json!({
        "protocol_version": 1, "request_id": REQUEST_ID, "outcome": "error",
        "error": {"code": "STALE_REFERENCE", "operation": "visual.interact", "retryable": true,
            "details": {"reason": "second screen target changed"}},
        "observation": {
            "observation_id": id, "observed_at": "2026-12-26T00:00:00.000Z", "screen": "second",
            "display": {"width": 1080, "height": 2400, "rotation": 0, "density_dpi": 420},
            "nodes": [{"node_ref": "018f47f2:0", "text": "Pay",
                "bounds": {"left": 0, "top": 0, "right": 10, "bottom": 10}}],
            "interact": {"coordinate": true, "ttl_ms": 300_000},
        },
    }));
    let call = tool_call(
        "visual",
        json!({"action": "interact", "input": {
            "operation": "tap", "target": "node", "node_ref": "018f47f2:3", "observe": true}}),
    );
    let refused = json_body(&facade.handle(call, TOKEN).await);
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    let error = &refused["result"]["structuredContent"];
    // The screen stands in the message, so the error keeps the shape its schema promises.
    assert_eq!(
        error.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["code", "details", "message", "operation", "retryable"]
    );
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("without observing again"), "{message}");
    assert!(
        message.contains(&format!("observation_id: {id}")),
        "{message}"
    );
    assert!(message.contains("018f47f2:0 View \"Pay\""), "{message}");
}

#[tokio::test]
async fn i10_g08_facade_routes_every_call_without_owning_business_truth() {
    let (facade, host) = facade();
    let call = || tool_call("task_control", json!({"action": "list", "input": {}}));

    // No facade-side replay: both identical calls reach the authoritative host, whose retained
    // request_id owns duplicate safety.
    host.reply_submit(json!({
        "protocol_version": 1, "request_id": REQUEST_ID, "outcome": "success", "result": {"tasks": []},
    }));
    facade.handle(call(), TOKEN).await;
    facade.handle(call(), TOKEN).await;
    assert_eq!(host.submitted().len(), 2);
    assert_eq!(host.submitted()[0], host.submitted()[1]);

    // An unavailable host is reported as the structured failure of the call that asked for it, so a
    // client reads a code and a reason instead of an opaque internal JSON-RPC error.
    host.fail_submit();
    let unavailable = json_body(&facade.handle(call(), TOKEN).await);
    assert_eq!(unavailable["result"]["isError"], true);
    assert_eq!(
        unavailable["result"]["structuredContent"],
        json!({
            "code": "CAPABILITY_UNAVAILABLE",
            "operation": "task_control.list",
            "retryable": false,
            "message": "Runtime unavailable",
        })
    );
    assert_eq!(
        unavailable["result"]["content"][0]["text"],
        unavailable["result"]["structuredContent"].to_string()
    );
    assert!(unavailable.get("error").is_none());

    // Resource listings are requeried from the host every time; nothing is cached.
    for _ in 0..2 {
        host.queue_query(json!({"resources": []}), None);
        let listed = facade
            .handle(
                request(
                    "resources/list",
                    None,
                    &body(json!(11), "resources/list", json!({"_meta": meta()})),
                ),
                TOKEN,
            )
            .await;
        assert_eq!(json_body(&listed)["result"]["resources"], json!([]));
    }
    assert_eq!(host.queries().len(), 2);
    let lost = facade
        .handle(
            request(
                "resources/list",
                None,
                &body(json!(12), "resources/list", json!({"_meta": meta()})),
            ),
            TOKEN,
        )
        .await;
    assert_eq!(json_body(&lost)["error"]["code"], -32603);
}

#[tokio::test]
async fn i10_g09_tool_calls_are_admitted_without_the_private_request_id_key() {
    let (facade, host) = facade();
    host.reply_submit(json!({
        "protocol_version": 1, "request_id": REQUEST_ID, "outcome": "success",
        "result": {"operation": "read"},
    }));
    let arguments = json!({"action": "clipboard", "input": {"operation": "read"}});

    // The private key is not part of 2026-07-28 `_meta` and `tools/list` never advertises it, so a
    // spec-conformant client cannot supply it: the call is admitted with an id minted here.
    let conformant = || {
        request(
            "tools/call",
            Some("android"),
            &body(
                json!(7),
                "tools/call",
                json!({"name": "android", "arguments": arguments, "_meta": meta()}),
            ),
        )
    };
    let admitted = json_body(&facade.handle(conformant(), TOKEN).await);
    assert_eq!(admitted["result"]["isError"], false);
    facade.handle(conformant(), TOKEN).await;
    let submitted = host.submitted();
    assert_eq!(submitted.len(), 2);
    for envelope in &submitted {
        assert_eq!(envelope["payload"]["tool"], "android");
        let request_id = envelope["request_id"].as_str().expect("request_id");
        assert_eq!(
            uuid::Uuid::parse_str(request_id).unwrap().get_version_num(),
            4
        );
    }
    assert_ne!(submitted[0]["request_id"], submitted[1]["request_id"]);

    // A caller that does know the key keeps owning its id, and the host its duplicate safety.
    facade
        .handle(tool_call("android", arguments.clone()), TOKEN)
        .await;
    assert_eq!(host.submitted()[2]["request_id"], REQUEST_ID);

    // A malformed id stays the caller's error instead of being silently replaced.
    let mut malformed_meta = meta();
    malformed_meta["io.droidbridge/requestId"] = json!("not-a-uuid");
    let malformed = json_body(
        &facade
            .handle(
                request(
                    "tools/call",
                    Some("android"),
                    &body(
                        json!(8),
                        "tools/call",
                        json!({"name": "android", "arguments": arguments, "_meta": malformed_meta}),
                    ),
                ),
                TOKEN,
            )
            .await,
    );
    assert_eq!(malformed["error"]["code"], -32602);
    assert_eq!(
        malformed["error"]["data"]["field"],
        "params._meta.io.droidbridge/requestId"
    );
    assert_eq!(host.submitted().len(), 3);
}

/// An initialization-based client, as most MCP SDKs still are, sends `initialize` without a
/// version header, then names its negotiated revision and carries no 2026 `_meta`.
fn legacy(version: Option<&str>, message: &Value) -> McpRequest {
    let mut request = McpRequest {
        method: "POST".to_owned(),
        headers: headers("unused", None),
        body: serde_json::to_vec(message).unwrap(),
    };
    request = with_header(request, "Mcp-Method", None);
    with_header(request, "MCP-Protocol-Version", version)
}

#[tokio::test]
async fn i10_g10_initialization_based_clients_are_served_on_the_same_endpoint() {
    let (facade, host) = facade();
    let initialize = |requested: &str| {
        body(
            json!(0),
            "initialize",
            json!({
                "protocolVersion": requested,
                "capabilities": {},
                "clientInfo": {"name": "codex-mcp-client", "version": "0.166.0"},
            }),
        )
    };

    let accepted = facade
        .handle(legacy(None, &initialize("2025-06-18")), TOKEN)
        .await;
    assert_eq!(accepted.status, 200);
    assert_eq!(
        json_body(&accepted)["result"],
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {"tools": {}, "resources": {}},
            "serverInfo": {"name": "DroidBridge", "version": "0.1.0"},
        })
    );
    // A revision this endpoint does not serve is answered with the newest one it does.
    let newer = json_body(
        &facade
            .handle(legacy(None, &initialize("2024-11-05")), TOKEN)
            .await,
    );
    assert_eq!(newer["result"]["protocolVersion"], "2025-11-25");
    let incomplete = json_body(
        &facade
            .handle(
                legacy(
                    None,
                    &body(
                        json!(0),
                        "initialize",
                        json!({"protocolVersion": "2025-06-18"}),
                    ),
                ),
                TOKEN,
            )
            .await,
    );
    assert_eq!(incomplete["error"]["code"], -32602);

    let initialized = facade
        .handle(
            legacy(
                Some("2025-06-18"),
                &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            ),
            TOKEN,
        )
        .await;
    assert_eq!(
        initialized,
        McpResponse {
            status: 202,
            body: None
        }
    );
    let ping = json_body(
        &facade
            .handle(
                legacy(Some("2025-11-25"), &body(json!(1), "ping", json!({}))),
                TOKEN,
            )
            .await,
    );
    assert_eq!(ping["result"], json!({}));
    // The stateless discovery method is not part of these revisions.
    let discover = facade
        .handle(
            legacy(
                Some("2025-06-18"),
                &body(json!(2), "server/discover", json!({})),
            ),
            TOKEN,
        )
        .await;
    assert_eq!(discover.status, 200);
    assert_eq!(json_body(&discover)["error"]["code"], -32601);

    // The same tools, with the input schemas the stateless revision advertises and no output
    // schema, since these revisions require an object-typed one.
    let modern = json_body(
        &facade
            .handle(
                request(
                    "tools/list",
                    None,
                    &body(json!(3), "tools/list", json!({"_meta": meta()})),
                ),
                TOKEN,
            )
            .await,
    );
    let listed = json_body(
        &facade
            .handle(
                legacy(Some("2025-06-18"), &body(json!(3), "tools/list", json!({}))),
                TOKEN,
            )
            .await,
    );
    let result = listed["result"].as_object().unwrap();
    for field in ["resultType", "ttlMs", "cacheScope"] {
        assert!(!result.contains_key(field), "{field}");
    }
    let tools = result["tools"].as_array().unwrap();
    assert_eq!(
        tools.len(),
        modern["result"]["tools"].as_array().unwrap().len()
    );
    for (tool, modern_tool) in tools
        .iter()
        .zip(modern["result"]["tools"].as_array().unwrap())
    {
        assert_eq!(tool["name"], modern_tool["name"]);
        assert_eq!(tool["inputSchema"], modern_tool["inputSchema"]);
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert!(tool.get("outputSchema").is_none());
    }

    // A call without `_meta`, under a negotiated revision and under none (read as 2025-03-26),
    // reaches the Runtime once each with a minted request id.
    host.reply_submit(json!({
        "protocol_version": 1, "request_id": REQUEST_ID, "outcome": "success",
        "result": {"tasks": []},
    }));
    let call = body(
        json!(4),
        "tools/call",
        json!({"name": "task_control", "arguments": {"action": "list", "input": {}}}),
    );
    for version in [Some("2025-06-18"), None] {
        let called = json_body(&facade.handle(legacy(version, &call), TOKEN).await);
        let result = called["result"].as_object().unwrap();
        assert_eq!(result["isError"], false, "{called}");
        assert_eq!(result["structuredContent"], json!({"tasks": []}));
        assert!(!result.contains_key("resultType"));
    }
    let submitted = host.submitted();
    assert_eq!(submitted.len(), 2);
    assert_ne!(submitted[0]["request_id"], submitted[1]["request_id"]);

    // Authentication and origin checks come before any protocol era.
    assert_eq!(
        facade
            .handle(legacy(None, &initialize("2025-06-18")), "wrong-token")
            .await
            .status,
        401
    );
    assert_eq!(
        facade
            .handle(
                with_header(
                    legacy(None, &initialize("2025-06-18")),
                    "Origin",
                    Some("https://evil.example"),
                ),
                TOKEN,
            )
            .await
            .status,
        403
    );
    assert_eq!(host.submitted().len(), 2);
}

#[tokio::test]
async fn i10_a_host_that_is_busy_answers_retryable_with_its_reason() {
    let (facade, host) = facade();
    host.fail_submit_with(DomainError::new(
        contract::ErrorCode::ResourceLimit,
        "MCP host is busy: every call slot is held by a call that is still running; retry shortly",
    ));
    let busy = json_body(
        &facade
            .handle(
                tool_call("task_control", json!({"action": "list", "input": {}})),
                TOKEN,
            )
            .await,
    );
    assert_eq!(busy["result"]["isError"], true);
    assert_eq!(
        busy["result"]["structuredContent"]["code"],
        "RESOURCE_LIMIT"
    );
    assert_eq!(busy["result"]["structuredContent"]["retryable"], true);
    assert!(
        busy["result"]["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains("busy")
    );
}

/// Every `tools/call` reply names its request id and how far the call got, in `_meta` for clients
/// and as a text line for the model, without changing the structured result.
#[tokio::test]
async fn i10_tool_call_replies_name_their_request_and_stage() {
    let stage_of = |reply: &Value| {
        let result = &reply["result"];
        assert_eq!(result["_meta"]["io.droidbridge/requestId"], REQUEST_ID);
        let note = result["content"].as_array().unwrap().last().unwrap()["text"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            note.starts_with(&format!("DroidBridge request {REQUEST_ID}: ")),
            "{note}"
        );
        result["_meta"]["io.droidbridge/stage"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let call = || tool_call("task_control", json!({"action": "list", "input": {}}));

    let (facade, host) = facade();
    host.reply_submit(json!({
        "protocol_version": 1, "request_id": REQUEST_ID, "outcome": "success",
        "result": {"tasks": []},
    }));
    let completed = json_body(&facade.handle(call(), TOKEN).await);
    assert_eq!(stage_of(&completed), "completed");
    assert_eq!(
        completed["result"]["structuredContent"],
        json!({"tasks": []})
    );

    host.reply_submit(json!({
        "protocol_version": 1, "request_id": REQUEST_ID, "outcome": "error",
        "error": {"code": "PERMISSION_DENIED", "operation": "task_control.list", "retryable": false},
    }));
    let failed = json_body(&facade.handle(call(), TOKEN).await);
    assert_eq!(stage_of(&failed), "failed");
    assert_eq!(failed["result"]["isError"], true);

    host.reply_submit(json!({
        "protocol_version": 1, "request_id": REQUEST_ID, "outcome": "error",
        "error": {"code": "TIMEOUT", "operation": "task_control.list", "retryable": true},
    }));
    let timed_out = json_body(&facade.handle(call(), TOKEN).await);
    assert_eq!(
        stage_of(&timed_out),
        "unknown",
        "a timeout may follow the effect"
    );

    host.fail_submit();
    let unknown = json_body(&facade.handle(call(), TOKEN).await);
    assert_eq!(stage_of(&unknown), "unknown");
    let structured = &unknown["result"]["structuredContent"];
    assert_eq!(
        structured.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["code", "message", "operation", "retryable"]
    );
}

#[tokio::test]
async fn i10_a_value_the_runtime_refuses_is_answered_with_what_the_field_takes() {
    let (facade, host) = facade();
    host.0.lock().unwrap().submit_reply = Some(Ok(json!({
        "outcome": "error",
        "error": {"code": "INVALID_ARGUMENT", "operation": "visual.read_list", "retryable": false}
    })));
    let refused = json_body(
        &facade
            .handle(
                tool_call(
                    "visual",
                    json!({"action": "read_list", "input": {
                        "observation_id": "11111111-1111-4111-8111-111111111111", "max_pages": 900}}),
                ),
                TOKEN,
            )
            .await,
    );
    let message = refused["result"]["structuredContent"]["message"]
        .as_str()
        .unwrap();
    assert!(
        message.starts_with("input.max_pages: expected integer 1.."),
        "{message}"
    );
}

#[tokio::test]
async fn i10_what_stands_in_the_way_is_answered_with_the_field_that_goes_on() {
    let (facade, host) = facade();
    for (code, input, field) in [
        (
            "NOT_EMPTY",
            json!({"operation": "delete", "target": {"type": "path", "value": "/a"}}),
            "recursive=true",
        ),
        (
            "NOT_FOUND",
            json!({"operation": "mkdir", "target": {"type": "path", "value": "/a/b"}}),
            "parents=true",
        ),
        (
            "ALREADY_EXISTS",
            json!({"operation": "move",
            "source": {"type": "path", "value": "/a"}, "destination": {"type": "path", "value": "/b"}}),
            "overwrite=true",
        ),
    ] {
        host.0.lock().unwrap().submit_reply = Some(Ok(json!({
            "outcome": "error",
            "error": {"code": code, "operation": "filesystem.manage", "retryable": false}
        })));
        let refused = json_body(
            &facade
                .handle(
                    tool_call("filesystem", json!({"action": "manage", "input": input})),
                    TOKEN,
                )
                .await,
        );
        assert!(refused.to_string().contains(field), "{refused}");
    }
}
