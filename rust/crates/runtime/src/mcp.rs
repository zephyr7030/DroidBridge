//! The loopback MCP 2026-07-28 facade semantics (S-MCP-001..007), independent of the HTTP library
//! that frames them; initialization-based clients of the 2025 revisions are served alongside. The facade owns no Task, Automation, capability or host truth: every tool call
//! and resource query goes to the currently authoritative Runtime through [`McpHost`].

use crate::{
    PortFuture,
    activity_log::{self, ActivityLog, ActivityOutcome},
    command::new_uuid,
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use contract::{ErrorCode, PublicPayload, RequestId};
use domain::DomainError;
use serde_json::{Map, Value, json};
use std::{borrow::Cow, collections::BTreeSet, io::Read, sync::Arc};

pub const MCP_PROTOCOL_VERSION: &str = "2026-07-28";
/// The initialization-based revisions the same endpoint also serves, newest first (a dual-era
/// server). A request is in that era when it carries one of these in `MCP-Protocol-Version` or no
/// such header at all, which those revisions read as 2025-03-26.
pub const MCP_LEGACY_PROTOCOL_VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
pub const MCP_BODY_LIMIT_BYTES: usize = 262_144;
pub const MCP_RESPONSE_LIMIT_BYTES: usize = 12_000_000;
pub const MCP_STABLE_PORT: u16 = 8765;
pub const MCP_DEBUG_PORT: u16 = 18765;
/// The root edition listens on its own ports, so both editions can serve on one phone.
pub const MCP_ROOT_STABLE_PORT: u16 = 8766;
pub const MCP_ROOT_DEBUG_PORT: u16 = 18766;
/// The R-TOOL-001 mother tools in their fixed `tools/list` order.
pub const MCP_TOOL_NAMES: [&str; 8] = [
    "context",
    "filesystem",
    "command",
    "network",
    "visual",
    "android",
    "automation",
    "task_control",
];
const REF_FIELDS: [&str; 4] = ["stdout_ref", "stderr_ref", "data_ref", "image_ref"];

/// What each mother tool tells an AI client before it is called: display title, usage points and
/// the MCP behavior hints. A tool with any mutating action is not read-only; hints are advisory.
struct ToolPresentation {
    title: &'static str,
    description: &'static str,
    read_only: bool,
    destructive: bool,
    idempotent: bool,
    open_world: bool,
}

const fn presentation(name: &str) -> ToolPresentation {
    let (title, description, read_only, destructive, idempotent, open_world) = match name.as_bytes()
    {
        b"context" => (
            "Device context",
            concat!(
                "- Check device, Runtime readiness and capabilities with status. A task need not start with it: call the tool you need, and check status when a call fails.\n",
                "- status.product names the installed version, the newest signed release once checked, and DroidBridge's source and issue URLs.\n",
                "- Use detail=\"full\" for versions, grants and compatibility.\n",
                "- catalog with namespace=<tool> lists that tool's actions and every field their input takes. Read it before an action whose fields you cannot see.\n",
                "- diagnostics returns the fault records the App's diagnostics export holds."
            ),
            true,
            false,
            true,
            false,
        ),
        b"filesystem" => (
            "Files",
            concat!(
                "- Inspect, read, write, manage, archive and download files. Folders missing on the way to a new file are created.\n",
                "- Paged reads: advance offset by returned_bytes until truncated=false; encoding=\"base64\" for binary files.\n",
                "- Async operations return task_id."
            ),
            false,
            true,
            false,
            true,
        ),
        b"command" => (
            "Shell commands",
            concat!(
                "- Run commands with an explicit, supported run_as.\n",
                "- Use as_task=true for long-running commands.\n",
                "- To install an APK, use android package install. Android's own installer commands cannot read /sdcard.\n",
                "- Success: state=\"completed\" and exit_code=0, including the nested command result."
            ),
            false,
            true,
            false,
            true,
        ),
        b"network" => (
            "Network",
            concat!(
                "- Inspect networks, diagnose connections, capture or inject packets.\n",
                "- Capture: select an interface, filter and limits; retain capture_id and task_id.\n",
                "- Stop the capture, confirm Task completion, then read the retained capture."
            ),
            false,
            true,
            false,
            true,
        ),
        b"visual" => (
            "Screen",
            concat!(
                "- Observe, view images or interact. observe already includes any available image.\n",
                "- To read text or find a labelled control, observe with include_image=false. For what only a picture shows, include_nodes=false.\n",
                "- Coordinates: current observation_id and native display pixels. One observation_id serves any number of coordinate inputs for 5 minutes, as long as the same app is in front and the same control is at that spot.\n",
                "- When the user shares their screen with you live, you already see it: observe once with screen=\"main\", include_image=false and include_nodes=false, then send inputs with that observation_id. Take a screenshot only when the live picture is not clear enough.\n",
                "- Text without node_ref and keys need the observation_id they follow. Copy it whole: a node_ref shows only its beginning.\n",
                "- Text: focus the editor first. Verify the UI after interactions: with observe=true an interaction returns the new screen itself, so call observe only for a screenshot.\n",
                "- swipe scrolls; drag picks an item up and moves it. pinch zooms and rotate turns a map or picture with two fingers around x and y. A double tap is multi_tap with count=2.\n",
                "- When you know the next few inputs, send them together with action sequence instead of one call each. Give observation_id once beside steps, and a step label to name a control by its text, even one that only appears after an earlier step.\n",
                "- To reach a control further along a page, use a sequence step scroll_to with its label: it scrolls until the control is on the screen.\n",
                "- To read a list, chat or article that goes on below or above the screen, use read_list: it scrolls by itself and returns the whole text in one call.\n",
                "- To check only which app is in front, observe with include_image=false and include_nodes=false and read `foreground`.\n",
                "- You work on a second screen while the user keeps using the phone: open the app with android launch, which returns its screen, then interact. ",
                "To see what the user has on their own screen, observe with screen=\"main\"; leave it alone otherwise. `screen` in each result says which one it shows.\n",
                "- When the user has to do something midway, call second_screen hand_over with then=resume and a message; `handoff` says when they are done.\n",
                "- When you are finished: second_screen close, or hand_over with then=keep to leave the app open for the user."
            ),
            false,
            true,
            false,
            false,
        ),
        b"android" => (
            "Android apps",
            concat!(
                "- Find, inspect, install and close apps, launch apps/intents, access the clipboard, read notifications and send the user one.\n",
                "- package list with query finds an app by the name the phone shows, system apps included, and gives its package name.\n",
                "- launch package opens the app, by the name the phone shows or its package name, on the second screen and returns its screen, for you to work in with visual. screen=\"main\" puts it in front of the user and takes only the package name: look it up with package list and query first. Component launches and intents always open in front of the user.\n",
                "- What opens in front of the user reports `foreground`: only `confirmed` means it is on screen. `phone_locked`: ask the user to unlock. Otherwise observe before continuing."
            ),
            false,
            true,
            false,
            false,
        ),
        b"automation" => (
            "Automations",
            concat!(
                "- List, inspect, save, enable, delete and run automations.\n",
                "- Read current records; supply expected_revision where required.\n",
                "- save creates an automation, or updates the one named by automation_id. Each step that uses a tool is {\"type\":\"call\",\"tool\":...,\"action\":...,\"args\":...}; several go into a sequence.\n",
                "- Trigger manual runs only when asked to. element resolves targets by text at run time.\n",
                "- run only asks for a run. See how it went with get: the run appears in its history, with the step that failed."
            ),
            false,
            true,
            false,
            false,
        ),
        _ => (
            "Tasks",
            concat!(
                "- List, inspect or cancel Tasks by task_id.\n",
                "- Poll get until completed, failed, cancelled or interrupted; inspect result/error. While it runs, progress gives the newest output of a command or the bytes a download has received.\n",
                "- cancel_requested=true alone does not confirm cancellation; check the terminal state."
            ),
            false,
            true,
            false,
            false,
        ),
    };
    ToolPresentation {
        title,
        description,
        read_only,
        destructive,
        idempotent,
        open_world,
    }
}
fn tool_examples(name: &str, run_as: &str) -> Result<Value, DomainError> {
    Ok(match name {
        "context" => json!([
            {
                "action": "status",
                "input": {}
            },
            {
                "action": "status",
                "input": {
                    "detail": "full"
                }
            },
            {
                "action": "diagnostics",
                "input": {}
            }
        ]),
        "filesystem" => json!([
            {
                "action": "read",
                "input": {
                    "target": {
                        "type": "path",
                        "value": "/sdcard/Download/example.txt"
                    },
                    "offset": 0,
                    "max_bytes": 1024
                }
            }
        ]),
        "command" => json!([
            {
                "action": "run",
                "input": {
                    "command": "id",
                    "run_as": run_as
                }
            },
            {
                "action": "run",
                "input": {
                    "command": "id",
                    "run_as": run_as,
                    "as_task": true
                }
            }
        ]),
        "network" => json!([
            {
                "action": "inspect",
                "input": {
                    "scope": "interfaces",
                    "max_entries": 20
                }
            }
        ]),
        "visual" => json!([
            {
                "action": "observe",
                "input": {
                    "include_image": true,
                    "include_nodes": false
                }
            },
            {
                "action": "observe",
                "input": {
                    "screen": "main"
                }
            },
            {
                "action": "interact",
                "input": {
                    "operation": "tap",
                    "target": "coordinate",
                    "observation_id": "11111111-1111-4111-8111-111111111111",
                    "x": 320,
                    "y": 900
                }
            },
            {
                "action": "interact",
                "input": {
                    "operation": "text",
                    "text": "Test message",
                    "observation_id": "11111111-1111-4111-8111-111111111111"
                }
            },
            {
                "action": "interact",
                "input": {
                    "operation": "key",
                    "key": "back",
                    "observation_id": "11111111-1111-4111-8111-111111111111"
                }
            },
            {
                "action": "sequence",
                "input": {
                    "observation_id": "11111111-1111-4111-8111-111111111111",
                    "steps": [
                        {"operation": "scroll_to", "label": "About phone"},
                        {"operation": "tap", "label": "About phone"}
                    ]
                }
            }
        ]),
        "android" => json!([
            {
                "action": "package",
                "input": {
                    "operation": "list",
                    "query": "calculator"
                }
            },
            {
                "action": "launch",
                "input": {
                    "operation": "package",
                    "package_name": "com.android.settings"
                }
            },
            {
                "action": "clipboard",
                "input": {
                    "operation": "read"
                }
            }
        ]),
        "automation" => json!([
            {
                "action": "list",
                "input": {
                    "limit": 10
                }
            },
            {
                "action": "save",
                "input": {
                    "name": "Good morning",
                    "enabled": true,
                    "trigger": {
                        "type": "rrule",
                        "rrule": "DTSTART:20270101T073000\nRRULE:FREQ=DAILY",
                        "timezone": "Asia/Shanghai"
                    },
                    "action": {
                        "type": "sequence",
                        "children": [
                            {
                                "type": "call",
                                "tool": "command",
                                "action": "run",
                                "args": {
                                    "command": "date > /sdcard/Download/today.txt",
                                    "run_as": run_as
                                }
                            },
                            {
                                "type": "call",
                                "tool": "android",
                                "action": "intent",
                                "args": {
                                    "operation": "view",
                                    "data_uri": "https://example.com"
                                }
                            }
                        ]
                    }
                }
            }
        ]),
        "task_control" => json!([
            {
                "action": "get",
                "input": {
                    "task_id": "11111111-1111-4111-8111-111111111111"
                }
            },
            {
                "action": "list",
                "input": {
                    "states": [
                        "running"
                    ],
                    "limit": 20
                }
            }
        ]),
        _ => return Err(generated_contract_invalid()),
    })
}

const REF_EXPIRY_BATCH: usize = 32;
const META_PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const META_CLIENT_INFO: &str = "io.modelcontextprotocol/clientInfo";
const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";
const META_REQUEST_ID: &str = "io.droidbridge/requestId";
const META_REF_EXPIRIES: &str = "io.droidbridge/refExpiries";
const META_CALL_STAGE: &str = "io.droidbridge/stage";

/// Errors the phone may raise after the effect already happened, such as a start that timed out
/// once Android had begun it; the caller must observe before repeating the call.
const EFFECT_UNKNOWN_CODES: &[&str] = &[
    "TIMEOUT",
    "IO_ERROR",
    "EXECUTION_FAILED",
    "INTERNAL_ERROR",
    "CANCEL_FAILED",
];

/// How far a `tools/call` got, as its reply reports it.
#[derive(Clone, Copy)]
enum CallStage {
    /// The facade refused it before handing it to the Runtime; nothing ran.
    NotSent,
    /// The Runtime answered it with an error; the error says what was refused.
    Failed,
    /// The Runtime served it; any error is about returning the result.
    Completed,
    /// It may have run: the hand-over or the answer failed. The same request id names it on retry.
    Unknown,
}

/// The line a model reads beside every `tools/call` result: which request this was and how far it
/// got. `_meta` carries the same facts for clients that read it.
fn stage_note(request_id: &RequestId, stage: CallStage) -> Value {
    let text = match stage {
        CallStage::NotSent => "not sent: DroidBridge refused it before the phone ran anything",
        CallStage::Failed => "failed on the phone: the error above says what was refused",
        CallStage::Completed => "completed on the phone",
        CallStage::Unknown => {
            "outcome unknown: it may have run; observe the phone before repeating it"
        }
    };
    json!({
        "type": "text",
        "text": format!("DroidBridge request {}: {text}", json!(request_id).as_str().unwrap_or_default()),
    })
}

impl CallStage {
    const fn as_wire(self) -> &'static str {
        match self {
            Self::NotSent => "not_sent",
            Self::Failed => "failed",
            Self::Completed => "completed",
            Self::Unknown => "unknown",
        }
    }
}

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
const HEADER_MISMATCH: i64 = -32020;
const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;

/// One HTTP request as framed by the loopback listener.
#[derive(Clone, Debug, Default)]
pub struct McpRequest {
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// Who a transport admitted: its connection, and the name the user approved it under.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct McpCaller {
    pub id: Cow<'static, str>,
    pub agent: Option<Cow<'static, str>>,
}

impl McpCaller {
    /// Whoever holds the token of the local endpoint.
    const LOCAL: Self = Self {
        id: Cow::Borrowed("local"),
        agent: None,
    };
    pub(crate) const CHATGPT_TUNNEL: Self = Self {
        id: Cow::Borrowed("chatgpt_tunnel"),
        agent: Some(Cow::Borrowed("ChatGPT")),
    };
}

/// One HTTP response; a present body is always `application/json`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct McpResponse {
    pub status: u16,
    pub body: Option<Vec<u8>>,
}

/// The authoritative host's answer to one S-MCP-006 internal artifact query.
#[derive(Debug)]
pub struct McpArtifactReply {
    pub payload: Value,
    /// Exactly one read-only descriptor for a successful `read`, and none otherwise.
    pub descriptor: Option<std::fs::File>,
}

/// At most this many resources are listed per `resources/list` page (S-MCP-006).
pub const MCP_RESOURCE_PAGE_SIZE: usize = 200;

/// One S-MCP-006 internal artifact query as the authoritative host decodes it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum McpArtifactQuery {
    List { cursor: Option<String> },
    Read { uri: String },
    Metadata { refs: Vec<String> },
}

impl McpArtifactQuery {
    /// Whether a RuntimeForward payload is an internal artifact query rather than a public
    /// Contract request; the two envelopes share no top-level key besides `protocol_version`.
    pub fn is_artifact_query(payload: &Value) -> bool {
        payload.get("artifact_query").is_some()
    }

    pub fn decode(payload: &Value) -> Result<Self, DomainError> {
        let invalid = || DomainError::new(ErrorCode::InvalidArgument, "artifact query is invalid");
        let envelope = payload
            .as_object()
            .filter(|envelope| {
                envelope.len() == 2 && envelope.get("protocol_version") == Some(&json!(1))
            })
            .ok_or_else(invalid)?;
        let query = envelope
            .get("artifact_query")
            .and_then(Value::as_object)
            .ok_or_else(invalid)?;
        match query.get("operation").and_then(Value::as_str) {
            Some("list") if only_keys(query, &["operation", "cursor"]) => {
                match query.get("cursor") {
                    None => Ok(Self::List { cursor: None }),
                    Some(Value::String(cursor)) => Ok(Self::List {
                        cursor: Some(cursor.clone()),
                    }),
                    Some(_) => Err(invalid()),
                }
            }
            Some("read") if query.len() == 2 => query
                .get("uri")
                .and_then(Value::as_str)
                .map(|uri| Self::Read {
                    uri: uri.to_owned(),
                })
                .ok_or_else(invalid),
            Some("metadata") if query.len() == 2 => {
                let refs = query
                    .get("refs")
                    .and_then(Value::as_array)
                    .ok_or_else(invalid)?
                    .iter()
                    .map(|artifact_ref| artifact_ref.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(invalid)?;
                let unique = refs.iter().collect::<BTreeSet<_>>();
                if refs.is_empty() || refs.len() > REF_EXPIRY_BATCH || unique.len() != refs.len() {
                    return Err(invalid());
                }
                Ok(Self::Metadata { refs })
            }
            _ => Err(invalid()),
        }
    }
}

/// The single host path shared by `tools/call` and resource queries: the APK Runtime while it is
/// authoritative, otherwise the live Magisk Core through RuntimeForward.
pub trait McpHost: Send + Sync {
    /// The identity its examples run commands as.
    const RUN_AS: &'static str = "shell";

    /// Submits one canonical S-CONTRACT-003 envelope and returns the canonical response bytes.
    fn submit<'a>(&'a self, envelope: Vec<u8>) -> PortFuture<'a, Result<Vec<u8>, DomainError>>;

    /// Answers one S-MCP-006 internal artifact query from the authoritative ArtifactStore.
    fn artifact_query<'a>(
        &'a self,
        query: Value,
    ) -> PortFuture<'a, Result<McpArtifactReply, DomainError>>;
}

pub struct McpFacade<H> {
    host: H,
    product_version: String,
    tools: Value,
    activity: Option<Arc<ActivityLog>>,
}

impl<H: McpHost> McpFacade<H> {
    /// Builds the facade for one build endpoint. Tool schemas are projected once from the
    /// generated Contract artifacts, never authored separately (S-CONTRACT-001).
    pub fn new(host: H, product_version: String) -> Result<Self, DomainError> {
        if product_version.is_empty() {
            return Err(DomainError::new(
                ErrorCode::InvalidArgument,
                "MCP product version is empty",
            ));
        }
        Ok(Self {
            host,
            product_version,
            tools: tool_definitions(H::RUN_AS)?,
            activity: None,
        })
    }

    /// Records every call that reaches the Runtime.
    #[must_use]
    pub fn with_activity(mut self, activity: Arc<ActivityLog>) -> Self {
        self.activity = Some(activity);
        self
    }

    /// Handles one HTTP request against the token currently committed by the settings owner.
    pub async fn handle(&self, request: McpRequest, accepted_token: &str) -> McpResponse {
        if request.method != "POST" {
            return McpResponse {
                status: 405,
                body: None,
            };
        }
        if !host_is_loopback(&request) || !origin_is_loopback(&request) {
            return McpResponse {
                status: 403,
                body: None,
            };
        }
        if !bearer_matches(&request, accepted_token) {
            return McpResponse {
                status: 401,
                body: None,
            };
        }
        self.handle_protocol(request, &McpCaller::LOCAL).await
    }

    /// Handles a request whose transport has already admitted it as coming from `caller`.
    pub async fn handle_tunnel(&self, request: McpRequest, caller: &McpCaller) -> McpResponse {
        if request.method != "POST" {
            return McpResponse {
                status: 405,
                body: None,
            };
        }
        self.handle_protocol(request, caller).await
    }

    async fn handle_protocol(&self, request: McpRequest, caller: &McpCaller) -> McpResponse {
        if !content_type_is_json(&request) {
            return McpResponse {
                status: 415,
                body: None,
            };
        }
        if !accept_is_acceptable(&request) {
            return McpResponse {
                status: 406,
                body: None,
            };
        }
        if request.body.len() > MCP_BODY_LIMIT_BYTES {
            return McpResponse {
                status: 413,
                body: None,
            };
        }
        let message: Value = match serde_json::from_slice(&request.body) {
            Ok(value) => value,
            Err(_) => return rpc_error(400, Value::Null, PARSE_ERROR, "Parse error", None),
        };
        let Some(object) = message.as_object() else {
            // Batches are not part of this revision.
            return rpc_error(400, Value::Null, INVALID_REQUEST, "Invalid Request", None);
        };
        if object.contains_key("result") || object.contains_key("error") {
            return rpc_error(400, Value::Null, INVALID_REQUEST, "Invalid Request", None);
        }
        let legacy = is_legacy_request(&request);
        if object.get("method").is_some_and(Value::is_string) && !object.contains_key("id") {
            // An initialization-based client sends `notifications/initialized` and may cancel, and
            // nothing is owed in reply; the stateless revision defines no client notification.
            return McpResponse {
                status: if legacy { 202 } else { 400 },
                body: None,
            };
        }
        let id = match object.get("id") {
            Some(Value::String(_)) => object["id"].clone(),
            Some(Value::Number(number)) if number.is_i64() || number.is_u64() => {
                object["id"].clone()
            }
            _ => return rpc_error(200, Value::Null, INVALID_REQUEST, "Invalid Request", None),
        };
        let (Some(Value::String(version)), Some(Value::String(method))) =
            (object.get("jsonrpc"), object.get("method"))
        else {
            return rpc_error(200, id, INVALID_REQUEST, "Invalid Request", None);
        };
        if version != "2.0" {
            return rpc_error(200, id, INVALID_REQUEST, "Invalid Request", None);
        }
        let params = match object.get("params") {
            Some(Value::Object(params)) => params.clone(),
            None => Map::new(),
            Some(_) => return rpc_error(200, id, INVALID_REQUEST, "Invalid Request", None),
        };
        if legacy {
            return self.handle_legacy(id, method, &params, caller).await;
        }
        if let Err(response) = validate_metadata_headers(&request, &id, method, &params) {
            return response;
        }
        match method.as_str() {
            "server/discover" => self.discover(id, &params),
            "tools/list" => self.list_tools(id, &params),
            "tools/call" => self.call_tool(id, &params, false, caller).await,
            "resources/list" => self.list_resources(id, &params).await,
            "resources/read" => self.read_resource(id, &params, false).await,
            _ => rpc_error(404, id, METHOD_NOT_FOUND, "Method not found", None),
        }
    }

    /// Serves an initialization-based client through the same tools and resources. No session is
    /// minted, so every request stands alone; results drop the stateless revision's own fields, and
    /// tools carry no `outputSchema`, which those revisions require to be an object schema.
    async fn handle_legacy(
        &self,
        id: Value,
        method: &str,
        params: &Map<String, Value>,
        caller: &McpCaller,
    ) -> McpResponse {
        let response = match method {
            "initialize" => return self.initialize(id, params),
            "ping" => return rpc_result(id, json!({})),
            "tools/list" => self.list_tools(id, params),
            "tools/call" => self.call_tool(id, params, true, caller).await,
            "resources/list" => self.list_resources(id, params).await,
            "resources/read" => self.read_resource(id, params, true).await,
            _ => return rpc_error(200, id, METHOD_NOT_FOUND, "Method not found", None),
        };
        legacy_projection(response, method == "tools/list")
    }

    fn initialize(&self, id: Value, params: &Map<String, Value>) -> McpResponse {
        let (Some(Value::String(requested)), Some(Value::Object(_)), Some(Value::Object(_))) = (
            params.get("protocolVersion"),
            params.get("capabilities"),
            params.get("clientInfo"),
        ) else {
            return invalid_params(
                id,
                field_detail(
                    "params",
                    "expected protocolVersion, capabilities and clientInfo",
                ),
            );
        };
        // A served revision is echoed; any other is answered with the newest one, which the client
        // then accepts or disconnects from.
        let version = MCP_LEGACY_PROTOCOL_VERSIONS
            .into_iter()
            .find(|version| version == requested)
            .unwrap_or(MCP_LEGACY_PROTOCOL_VERSIONS[0]);
        rpc_result(
            id,
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}, "resources": {}},
                "serverInfo": {"name": "DroidBridge", "version": self.product_version},
            }),
        )
    }

    fn server_meta(&self) -> Value {
        json!({META_SERVER_INFO: {"name": "DroidBridge", "version": self.product_version}})
    }

    fn discover(&self, id: Value, params: &Map<String, Value>) -> McpResponse {
        if !only_keys(params, &["_meta"]) {
            return invalid_params(id, field_detail("params", "expected only _meta"));
        }
        rpc_result(
            id,
            json!({
                "resultType": "complete",
                "supportedVersions": [MCP_PROTOCOL_VERSION],
                "capabilities": {"tools": {}, "resources": {}},
                "ttlMs": 0,
                "cacheScope": "private",
                "_meta": self.server_meta(),
            }),
        )
    }

    fn list_tools(&self, id: Value, params: &Map<String, Value>) -> McpResponse {
        if !only_keys(params, &["_meta", "cursor"]) {
            return invalid_params(id, field_detail("params", "expected only _meta and cursor"));
        }
        match params.get("cursor") {
            None => {}
            Some(Value::String(cursor)) if cursor.is_empty() => {}
            // tools/list always fits one page, so no cursor was ever issued.
            Some(_) => {
                return invalid_params(id, field_detail("params.cursor", "no such page"));
            }
        }
        rpc_result(
            id,
            json!({
                "resultType": "complete",
                "tools": self.tools,
                "ttlMs": 0,
                "cacheScope": "private",
                "_meta": self.server_meta(),
            }),
        )
    }

    /// Names the first argument that does not fit the tool's advertised schema and what it takes.
    /// When each of them fits by itself, `reason` is what the decoder found missing between them.
    /// The Runtime refuses a value outside its bounds by a fixed reason; the published schema says
    /// which field that is and what it takes.
    fn with_refused_field(
        &self,
        mut error: Value,
        name: &str,
        arguments: &Map<String, Value>,
    ) -> Value {
        if error["code"] == "INVALID_ARGUMENT"
            && error["message"].is_null()
            && let Some((field, reason)) = self.schema_mismatch(name, arguments)
        {
            let field = field.trim_start_matches("params.arguments.");
            error["message"] = Value::from(format!("{field}: {reason}"));
        }
        error
    }

    fn refused_arguments(
        &self,
        name: &str,
        arguments: &Map<String, Value>,
        reason: String,
    ) -> (String, String) {
        self.schema_mismatch(name, arguments)
            .unwrap_or_else(|| ("params.arguments".to_owned(), reason))
    }

    fn schema_mismatch(
        &self,
        name: &str,
        arguments: &Map<String, Value>,
    ) -> Option<(String, String)> {
        let schema = self
            .tools
            .as_array()
            .into_iter()
            .flatten()
            .find(|tool| tool["name"] == name)
            .map_or(&Value::Null, |tool| &tool["inputSchema"]);
        SchemaMismatch {
            definitions: &schema["$defs"],
        }
        .find(
            schema,
            &Value::Object(arguments.clone()),
            "params.arguments",
        )
    }

    async fn call_tool(
        &self,
        id: Value,
        params: &Map<String, Value>,
        legacy: bool,
        caller: &McpCaller,
    ) -> McpResponse {
        // Only the stateless revision carries `_meta` on every request.
        let (shaped, expected) = if legacy {
            (
                params.contains_key("name") && params.contains_key("arguments"),
                "expected name, arguments and an optional _meta",
            )
        } else {
            (
                params.len() == 3,
                "expected exactly name, arguments and _meta",
            )
        };
        if !shaped || !only_keys(params, &["name", "arguments", "_meta"]) {
            return invalid_params(id, field_detail("params", expected));
        }
        let Some(name) = params["name"]
            .as_str()
            .filter(|name| MCP_TOOL_NAMES.contains(name))
        else {
            return invalid_params(id, field_detail("params.name", "not an advertised tool"));
        };
        let Some(arguments) = params["arguments"]
            .as_object()
            .filter(|arguments| only_keys(arguments, &["action", "input"]))
        else {
            return invalid_params(
                id,
                field_detail(
                    "params.arguments",
                    "expected an object with only action and input",
                ),
            );
        };
        // A failure this facade answers itself is named the way the Runtime names one, so a caller
        // reads `<tool>.<action>` from either.
        let operation = match arguments.get("action").and_then(Value::as_str) {
            Some(action) => format!("{name}.{action}"),
            None => name.to_owned(),
        };
        // The requested id belongs to the caller when it supplies the private key, so the host
        // keeps its duplicate safety across redeliveries. A spec-conformant MCP client cannot know
        // that key, so an absent one is minted here rather than rejected; a malformed one is still
        // the caller's error and never silently replaced.
        let request_id = match params
            .get("_meta")
            .and_then(|meta| meta.get(META_REQUEST_ID))
        {
            Some(value) => {
                match value
                    .as_str()
                    .and_then(|value| RequestId::parse(value.to_owned()).ok())
                {
                    Some(request_id) => request_id,
                    None => {
                        return invalid_params(
                            id,
                            field_detail(
                                &format!("params._meta.{META_REQUEST_ID}"),
                                "expected a UUIDv4",
                            ),
                        );
                    }
                }
            }
            None => match new_uuid() {
                Ok(request_id) => request_id,
                Err(_) => {
                    return self.tool_failure(
                        id,
                        &operation,
                        ErrorCode::InternalError,
                        "a request id could not be minted",
                    );
                }
            },
        };
        let mut payload = arguments.clone();
        payload.insert("tool".to_owned(), Value::String(name.to_owned()));
        // The arguments must be exactly this tool's generated `{action,input}` union; decoding
        // through the Contract type applies the same schema the tool definition advertises.
        if let Err(error) = serde_json::from_value::<PublicPayload>(Value::Object(payload.clone()))
        {
            let (field, reason) = self.refused_arguments(name, arguments, error.to_string());
            return invalid_params(id, field_detail(&field, &reason));
        }
        if !focused_input_names_observation(name, arguments) {
            return invalid_params(
                id,
                field_detail(
                    "params.arguments.input.observation_id",
                    "required: the observation the focused text or key is meant for",
                ),
            );
        }
        let mut envelope = json!({
            "protocol_version": 1,
            "request_id": request_id,
            "caller": caller.id,
            "payload": Value::Object(payload),
        });
        if let Some(agent) = &caller.agent {
            envelope["agent"] = Value::from(agent.as_ref());
        }
        let Ok(encoded) = serde_json::to_vec(&envelope) else {
            return self.call_failure(
                id,
                &operation,
                ErrorCode::InternalError,
                "the request envelope could not be encoded",
                false,
                &request_id,
                CallStage::NotSent,
            );
        };
        let mut activity = activity_log::begin(self.activity.as_deref(), caller, &operation);
        let response = match self.host.submit(encoded).await {
            Ok(response) => response,
            // A request this facade could not hand over may still have been served, so the answer
            // names what went wrong instead of claiming the call did not happen.
            Err(error) => {
                // Capacity that is only held by earlier calls frees itself, so asking again is fine.
                let retryable = error.code == ErrorCode::ResourceLimit;
                return self.call_failure(
                    id,
                    &operation,
                    error.code,
                    error.reason,
                    retryable,
                    &request_id,
                    CallStage::Unknown,
                );
            }
        };
        let Ok(response) = serde_json::from_slice::<Value>(&response) else {
            return self.call_failure(
                id,
                &operation,
                ErrorCode::InternalError,
                "the Runtime host answered a reply this facade could not read",
                false,
                &request_id,
                CallStage::Unknown,
            );
        };
        let (structured, is_error) = match response.get("outcome").and_then(Value::as_str) {
            Some("success") => match response.get("result") {
                Some(result) => (result.clone(), false),
                None => {
                    return self.call_failure(
                        id,
                        &operation,
                        ErrorCode::InternalError,
                        "the Runtime host answered a success without a result",
                        false,
                        &request_id,
                        CallStage::Unknown,
                    );
                }
            },
            Some("error") => match response.get("error") {
                Some(error) => (
                    with_next_step(
                        self.with_refused_field(error.clone(), name, arguments),
                        arguments,
                    ),
                    true,
                ),
                None => {
                    return self.call_failure(
                        id,
                        &operation,
                        ErrorCode::InternalError,
                        "the Runtime host answered an error without a reason",
                        false,
                        &request_id,
                        CallStage::Unknown,
                    );
                }
            },
            _ => {
                return self.call_failure(
                    id,
                    &operation,
                    ErrorCode::InternalError,
                    "the Runtime host answered an envelope with no outcome",
                    false,
                    &request_id,
                    CallStage::Unknown,
                );
            }
        };
        let stage = if !is_error {
            CallStage::Completed
        } else if structured
            .get("code")
            .and_then(Value::as_str)
            .is_some_and(|code| EFFECT_UNKNOWN_CODES.contains(&code))
        {
            CallStage::Unknown
        } else {
            CallStage::Failed
        };
        activity.ended(match stage {
            CallStage::Completed => ActivityOutcome::Completed,
            CallStage::Unknown => ActivityOutcome::Unknown,
            CallStage::Failed | CallStage::NotSent => ActivityOutcome::Failed,
        });
        drop(activity);
        let mut meta = self.call_meta(&request_id, stage);
        if !is_error {
            match self.ref_expiries(&structured).await {
                Ok(Some(expiries)) => {
                    meta[META_REF_EXPIRIES] = expiries;
                }
                Ok(None) => {}
                // The call itself was served and its result is retained under this requestId, so a
                // repeat of it returns that result rather than serving it twice.
                Err(_) => {
                    return self.call_failure(
                        id,
                        &operation,
                        ErrorCode::InternalError,
                        "the call was served and its result is retained under this requestId, but its artifact expiries could not be read",
                        false,
                        &request_id,
                        CallStage::Completed,
                    );
                }
            }
        }
        // A model reads an observation as one line per control; the structured result stays whole.
        let text = if !is_error && operation == "visual.observe" {
            serde_json::from_value::<contract::VisualObserveResult>(structured.clone())
                .ok()
                .map(|result| crate::visual_text::observation_text(&result))
        } else if !is_error && operation == "visual.interact" {
            serde_json::from_value::<contract::VisualInteractResult>(structured.clone())
                .ok()
                .and_then(crate::visual_text::interaction_text)
        } else if !is_error && operation == "visual.sequence" {
            serde_json::from_value::<contract::VisualSequenceResult>(structured.clone())
                .ok()
                .and_then(crate::visual_text::sequence_text)
        } else if !is_error
            && matches!(
                operation.as_str(),
                "visual.second_screen" | "android.launch"
            )
            && structured.get("observation").is_some()
        {
            serde_json::from_value::<contract::VisualSecondScreenResult>(structured.clone())
                .ok()
                .and_then(crate::visual_text::second_screen_text)
        } else {
            serde_json::to_string(&structured).ok()
        };
        let Some(text) = text else {
            return self.call_failure(
                id,
                &operation,
                ErrorCode::InternalError,
                "the Runtime result could not be encoded",
                false,
                &request_id,
                CallStage::Completed,
            );
        };
        let mut content = vec![json!({"type": "text", "text": text})];
        if !is_error {
            match self.inline_image(&structured).await {
                Ok(Some(image)) => content.push(image),
                Ok(None) => {}
                Err(_) => {
                    return self.call_failure(
                        id,
                        &operation,
                        ErrorCode::InternalError,
                        "the call completed, but its image artifact could not be returned",
                        false,
                        &request_id,
                        CallStage::Completed,
                    );
                }
            }
        }
        content.push(stage_note(&request_id, stage));
        let response_id = id.clone();
        let response = rpc_result(
            id,
            json!({
                "resultType": "complete",
                "content": content,
                "structuredContent": structured,
                "isError": is_error,
                "_meta": meta,
            }),
        );
        if response
            .body
            .as_ref()
            .is_some_and(|body| body.len() > MCP_RESPONSE_LIMIT_BYTES)
        {
            return self.call_failure(
                response_id,
                &operation,
                ErrorCode::ResourceLimit,
                "the call was served, but its result exceeds the MCP response limit; ask for less, for example no image or fewer nodes",
                false,
                &request_id,
                CallStage::Completed,
            );
        }
        response
    }

    /// Answers a call this facade could not serve to a Runtime result, in the shape every other
    /// failure already travels in, so a caller reads the code, the operation and the reason instead
    /// of an opaque JSON-RPC `-32603`.
    fn tool_failure(
        &self,
        id: Value,
        operation: &str,
        code: ErrorCode,
        message: &str,
    ) -> McpResponse {
        self.tool_failure_with(id, operation, code, message, false)
    }

    fn tool_failure_with(
        &self,
        id: Value,
        operation: &str,
        code: ErrorCode,
        message: &str,
        retryable: bool,
    ) -> McpResponse {
        self.failure_reply(
            id,
            operation,
            code,
            message,
            retryable,
            None,
            self.server_meta(),
        )
    }

    /// A failure of a call that has a request id: its reply names that id and how far the call got.
    #[allow(clippy::too_many_arguments)]
    fn call_failure(
        &self,
        id: Value,
        operation: &str,
        code: ErrorCode,
        message: &str,
        retryable: bool,
        request_id: &RequestId,
        stage: CallStage,
    ) -> McpResponse {
        self.failure_reply(
            id,
            operation,
            code,
            message,
            retryable,
            Some((request_id, stage)),
            self.call_meta(request_id, stage),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn failure_reply(
        &self,
        id: Value,
        operation: &str,
        code: ErrorCode,
        message: &str,
        retryable: bool,
        call: Option<(&RequestId, CallStage)>,
        meta: Value,
    ) -> McpResponse {
        let structured = json!({
            "code": code,
            "operation": operation,
            "retryable": retryable,
            "message": message,
        });
        let mut content = vec![json!({"type": "text", "text": structured.to_string()})];
        if let Some((request_id, stage)) = call {
            content.push(stage_note(request_id, stage));
        }
        rpc_result(
            id,
            json!({
                "resultType": "complete",
                "content": content,
                "structuredContent": structured,
                "isError": true,
                "_meta": meta,
            }),
        )
    }

    /// The server metadata plus the call's request id and the stage it reached, so a caller can
    /// tell a call that never reached the Runtime from one that ran, failed, or has no known outcome.
    fn call_meta(&self, request_id: &RequestId, stage: CallStage) -> Value {
        let mut meta = self.server_meta();
        meta[META_REQUEST_ID] = json!(request_id);
        meta[META_CALL_STAGE] = json!(stage.as_wire());
        meta
    }

    async fn ref_expiries(&self, result: &Value) -> Result<Option<Value>, DomainError> {
        let mut refs = BTreeSet::new();
        collect_refs(result, &mut refs);
        if refs.is_empty() {
            return Ok(None);
        }
        let refs = refs.into_iter().collect::<Vec<_>>();
        let mut expiries = Map::new();
        for batch in refs.chunks(REF_EXPIRY_BATCH) {
            let reply = self
                .host
                .artifact_query(json!({
                    "protocol_version": 1,
                    "artifact_query": {"operation": "metadata", "refs": batch},
                }))
                .await?;
            let artifacts = reply
                .payload
                .get("artifacts")
                .and_then(Value::as_array)
                .ok_or_else(invalid_host_reply)?;
            for artifact in artifacts {
                let (Some(artifact_ref), Some(expires_at)) = (
                    artifact.get("ref").and_then(Value::as_str),
                    artifact.get("expires_at").and_then(Value::as_str),
                ) else {
                    return Err(invalid_host_reply());
                };
                if !batch.iter().any(|requested| requested == artifact_ref) {
                    return Err(invalid_host_reply());
                }
                expiries.insert(
                    artifact_ref.to_owned(),
                    Value::String(expires_at.to_owned()),
                );
            }
        }
        Ok((!expiries.is_empty()).then_some(Value::Object(expiries)))
    }

    async fn inline_image(&self, result: &Value) -> Result<Option<Value>, DomainError> {
        let Some(uri) = result.get("image_ref").and_then(Value::as_str) else {
            return Ok(None);
        };
        let reply = self
            .host
            .artifact_query(json!({
                "protocol_version": 1,
                "artifact_query": {"operation": "read", "uri": uri},
            }))
            .await?;
        let (Some("image"), Some(size), Some(mime), Some(mut descriptor)) = (
            reply.payload.get("kind").and_then(Value::as_str),
            reply.payload.get("size").and_then(Value::as_u64),
            reply.payload.get("mime").and_then(Value::as_str),
            reply.descriptor,
        ) else {
            return Err(invalid_host_reply());
        };
        if reply.payload.get("uri").and_then(Value::as_str) != Some(uri)
            || !matches!(mime, "image/heic" | "image/jpeg" | "image/png")
            || size == 0
            || size > 8 * 1_024 * 1_024
        {
            return Err(invalid_host_reply());
        }
        // Up to 8 MiB of file reads stay off the async workers that serve other exchanges.
        let bytes = tokio::task::spawn_blocking(move || {
            let mut bytes = Vec::new();
            descriptor
                .by_ref()
                .take(size.saturating_add(1))
                .read_to_end(&mut bytes)
                .map(|_| bytes)
        })
        .await
        .map_err(|_| invalid_host_reply())?
        .map_err(|_| invalid_host_reply())?;
        if bytes.len() as u64 != size {
            return Err(invalid_host_reply());
        }
        Ok(Some(json!({
            "type": "image",
            "data": STANDARD.encode(bytes),
            "mimeType": mime,
        })))
    }

    async fn list_resources(&self, id: Value, params: &Map<String, Value>) -> McpResponse {
        if !only_keys(params, &["_meta", "cursor"]) {
            return invalid_params(id, field_detail("params", "expected only _meta and cursor"));
        }
        let mut query = Map::new();
        query.insert("operation".to_owned(), Value::String("list".to_owned()));
        match params.get("cursor") {
            None => {}
            Some(Value::String(cursor)) => {
                query.insert("cursor".to_owned(), Value::String(cursor.clone()));
            }
            Some(_) => {
                return invalid_params(id, field_detail("params.cursor", "expected a string"));
            }
        }
        let reply = match self
            .host
            .artifact_query(json!({"protocol_version": 1, "artifact_query": query}))
            .await
        {
            Ok(reply) => reply,
            Err(_) => return internal_error(id),
        };
        if reply.payload.get("error").and_then(Value::as_str) == Some("invalid_cursor") {
            return invalid_params(id, field_detail("params.cursor", "no such page"));
        }
        let Some(listed) = reply.payload.get("resources").and_then(Value::as_array) else {
            return internal_error(id);
        };
        let mut resources = Vec::with_capacity(listed.len());
        for resource in listed {
            let (Some(uri), Some(size)) = (
                resource.get("uri").and_then(Value::as_str),
                resource.get("size").and_then(Value::as_u64),
            ) else {
                return internal_error(id);
            };
            let mut projected = json!({"uri": uri, "name": uri, "size": size});
            if let Some(mime) = resource.get("mime").and_then(Value::as_str) {
                projected["mimeType"] = Value::String(mime.to_owned());
            }
            resources.push(projected);
        }
        let mut result = json!({
            "resultType": "complete",
            "resources": resources,
            "ttlMs": 0,
            "cacheScope": "private",
            "_meta": self.server_meta(),
        });
        if let Some(next) = reply.payload.get("next_cursor").and_then(Value::as_str) {
            result["nextCursor"] = Value::String(next.to_owned());
        }
        rpc_result(id, result)
    }

    async fn read_resource(
        &self,
        id: Value,
        params: &Map<String, Value>,
        legacy: bool,
    ) -> McpResponse {
        let (shaped, expected) = if legacy {
            (
                params.contains_key("uri"),
                "expected uri and an optional _meta",
            )
        } else {
            (params.len() == 2, "expected exactly uri and _meta")
        };
        if !shaped || !only_keys(params, &["uri", "_meta"]) {
            return invalid_params(id, field_detail("params", expected));
        }
        let Some(uri) = params["uri"].as_str() else {
            return invalid_params(id, field_detail("params.uri", "expected a string"));
        };
        // A capture can be far larger than one response, so it is no resource; its own reader
        // pages through it.
        if uri.starts_with("dbref:capture:") || uri.starts_with("dbref:packet:") {
            return invalid_params(
                id,
                field_detail(
                    "params.uri",
                    "a capture or packet reference is read with network action capture, operation read",
                ),
            );
        }
        let reply = match self
            .host
            .artifact_query(json!({
                "protocol_version": 1,
                "artifact_query": {"operation": "read", "uri": uri},
            }))
            .await
        {
            Ok(reply) => reply,
            Err(_) => return internal_error(id),
        };
        if reply.payload.get("error").and_then(Value::as_str) == Some("not_found") {
            return invalid_params(id, field_detail("params.uri", "no such resource"));
        }
        let (Some(kind), Some(size), Some(mut descriptor)) = (
            reply.payload.get("kind").and_then(Value::as_str),
            reply.payload.get("size").and_then(Value::as_u64),
            reply.descriptor,
        ) else {
            return internal_error(id);
        };
        if reply.payload.get("uri").and_then(Value::as_str) != Some(uri) {
            return internal_error(id);
        }
        let mut bytes = Vec::new();
        if descriptor
            .by_ref()
            .take(size.saturating_add(1))
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() as u64 != size
        {
            return internal_error(id);
        }
        drop(descriptor);
        let mime = reply.payload.get("mime").and_then(Value::as_str);
        let contents = match kind {
            "stdout" | "stderr" | "data" => match String::from_utf8(bytes) {
                Ok(text) => {
                    let mut item = json!({"uri": uri, "text": text});
                    if let Some(mime) = mime {
                        item["mimeType"] = Value::String(mime.to_owned());
                    }
                    item
                }
                Err(error) => json!({
                    "uri": uri,
                    "mimeType": "application/octet-stream",
                    "blob": STANDARD.encode(error.into_bytes()),
                }),
            },
            "image" => match mime {
                Some(mime @ ("image/heic" | "image/jpeg" | "image/png")) => {
                    json!({"uri": uri, "mimeType": mime, "blob": STANDARD.encode(bytes)})
                }
                _ => return internal_error(id),
            },
            _ => return internal_error(id),
        };
        let response = rpc_result(
            id.clone(),
            json!({
                "resultType": "complete",
                "contents": [contents],
                "ttlMs": 0,
                "cacheScope": "private",
                "_meta": self.server_meta(),
            }),
        );
        if response
            .body
            .as_ref()
            .is_some_and(|body| body.len() > MCP_RESPONSE_LIMIT_BYTES)
        {
            return internal_error(id);
        }
        response
    }
}

/// Encodes an S-MCP-006 resource cursor for the last returned ref.
pub fn mcp_resource_cursor(last_ref: &str) -> String {
    URL_SAFE_NO_PAD.encode(last_ref.as_bytes())
}

/// Decodes a server-issued resource cursor back to its ref, rejecting any other string.
pub fn mcp_resource_cursor_ref(cursor: &str) -> Option<String> {
    let bytes = URL_SAFE_NO_PAD.decode(cursor).ok()?;
    let artifact_ref = String::from_utf8(bytes).ok()?;
    (mcp_resource_cursor(&artifact_ref) == cursor).then_some(artifact_ref)
}

fn validate_metadata_headers(
    request: &McpRequest,
    id: &Value,
    method: &str,
    params: &Map<String, Value>,
) -> Result<(), McpResponse> {
    let mismatch = || rpc_error(400, id.clone(), HEADER_MISMATCH, "Header mismatch", None);
    let Some(version) = single_header(request, "mcp-protocol-version") else {
        return Err(mismatch());
    };
    if version != MCP_PROTOCOL_VERSION {
        if is_protocol_date(version) {
            let mut supported = vec![MCP_PROTOCOL_VERSION];
            supported.extend(MCP_LEGACY_PROTOCOL_VERSIONS);
            return Err(rpc_error(
                400,
                id.clone(),
                UNSUPPORTED_PROTOCOL_VERSION,
                "Unsupported protocol version",
                Some(json!({"supported": supported, "requested": version})),
            ));
        }
        return Err(mismatch());
    }
    if single_header(request, "mcp-method") != Some(method) {
        return Err(mismatch());
    }
    let name_header = match header_values(request, "mcp-name").as_slice() {
        [] => None,
        [value] => Some(decode_name_header(value).ok_or_else(mismatch)?),
        _ => return Err(mismatch()),
    };
    match method {
        "tools/call" | "resources/read" => {
            let field = if method == "tools/call" {
                "name"
            } else {
                "uri"
            };
            let Some(expected) = params.get(field).and_then(Value::as_str) else {
                return Err(invalid_params(
                    id.clone(),
                    field_detail(&format!("params.{field}"), "expected a string"),
                ));
            };
            if name_header.as_deref() != Some(expected) {
                return Err(mismatch());
            }
        }
        "server/discover" | "tools/list" | "resources/list" => {
            if name_header.is_some() {
                return Err(mismatch());
            }
        }
        _ => return Ok(()),
    }
    let Some(meta) = params.get("_meta").and_then(Value::as_object) else {
        return Err(invalid_params(
            id.clone(),
            field_detail("params._meta", "expected an object"),
        ));
    };
    match meta.get(META_PROTOCOL_VERSION) {
        Some(Value::String(body_version)) if body_version == version => {}
        Some(Value::String(_)) => return Err(mismatch()),
        _ => {
            return Err(invalid_params(
                id.clone(),
                field_detail(
                    &format!("params._meta.{META_PROTOCOL_VERSION}"),
                    "expected the negotiated protocol version",
                ),
            ));
        }
    }
    if !meta
        .get(META_CLIENT_CAPABILITIES)
        .is_some_and(Value::is_object)
    {
        return Err(invalid_params(
            id.clone(),
            field_detail(
                &format!("params._meta.{META_CLIENT_CAPABILITIES}"),
                "expected an object",
            ),
        ));
    }
    if let Some(info) = meta.get(META_CLIENT_INFO) {
        let valid = info.as_object().is_some_and(|info| {
            info.get("name").is_some_and(Value::is_string)
                && info.get("version").is_some_and(Value::is_string)
        });
        if !valid {
            return Err(invalid_params(
                id.clone(),
                field_detail(
                    &format!("params._meta.{META_CLIENT_INFO}"),
                    "expected name and version strings",
                ),
            ));
        }
    }
    Ok(())
}

/// Adds what an AI client should do next to a Runtime failure that does not already say it. A
/// client that only sees a code guesses; one told the next step takes it. Only codes with a
/// concrete next step get one, and a message the Runtime wrote itself is never replaced.
fn with_next_step(mut error: Value, arguments: &Map<String, Value>) -> Value {
    let Some(object) = error.as_object_mut() else {
        return error;
    };
    if object.contains_key("message") {
        return error;
    }
    let code = object
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let named = object
        .get("details")
        .and_then(|details| details.get("reason"))
        .and_then(Value::as_str)
        .and_then(|reason| {
            crate::visual::second_screen_guidance(reason)
                .or_else(|| crate::visual::lease_guidance(reason))
                .or_else(|| crate::visual::unread_guidance(reason))
                .or_else(|| crate::visual::label_guidance(reason))
                .or_else(|| crate::visual_input::typing_guidance(reason))
                .or_else(|| crate::android::android_guidance(reason))
                .or_else(|| (reason == crate::filesystem::NO_EXCHANGE).then_some(KEEP_OR_REPLACE))
        })
        .or_else(|| second_screen_step(code, arguments))
        .or_else(|| clipboard_step(code, arguments))
        .or_else(|| notification_step(code, arguments))
        .or_else(|| launch_step(code, arguments))
        .or_else(|| package_step(code, arguments))
        .or_else(|| path_step(code, arguments))
        .or_else(|| occupied_step(code, arguments));
    if let Some(step) = named
        .or_else(|| text_step(code, arguments))
        .or_else(|| next_step(code))
    {
        object.insert("message".to_owned(), Value::from(step));
    }
    error
}

/// Focused text and keys name no node, so the observation they were chosen from is what holds them
/// to the app the caller saw. Wake Up is the one key sent when there is no screen to observe.
fn focused_input_names_observation(tool: &str, arguments: &Map<String, Value>) -> bool {
    const KEYCODE_WAKEUP: i64 = 224;
    let names = |input: &Value| {
        let needs_observation = match input.get("operation").and_then(Value::as_str) {
            Some("text") => input.get("node_ref").is_none(),
            Some("key") => input.get("key_code").and_then(Value::as_i64) != Some(KEYCODE_WAKEUP),
            _ => false,
        };
        !needs_observation || input.get("observation_id").is_some()
    };
    let Some(input) = arguments.get("input").filter(|_| tool == "visual") else {
        return true;
    };
    match arguments.get("action").and_then(Value::as_str) {
        Some("interact") => names(input),
        Some("sequence") if input.get("observation_id").is_some() => true,
        Some("sequence") => input
            .get("steps")
            .and_then(Value::as_array)
            .is_none_or(|steps| steps.iter().all(names)),
        _ => true,
    }
}

/// Typing fails for reasons the code alone does not name: the target is not an editor, or no editor
/// has input focus. Focusing one is left to the caller, because nothing an unfocused input exposes
/// tells it apart from a control that acts when tapped.
fn text_step(code: &str, arguments: &Map<String, Value>) -> Option<&'static str> {
    let input = arguments.get("input")?;
    if arguments.get("action")?.as_str()? != "interact"
        || input.get("operation")?.as_str()? != "text"
    {
        return None;
    }
    match (code, input.get("node_ref").is_some()) {
        ("UNSUPPORTED", true) => Some(concat!(
            "That node does not accept text. If it is an input's placeholder, tap it to focus ",
            "the editor, observe again, then send text without node_ref to type into the focused ",
            "editor."
        )),
        ("CAPABILITY_UNAVAILABLE", false) => Some(concat!(
            "No editor has input focus. Observe, tap the input field, then send the text again ",
            "without node_ref. If that still fails, call context status to check text input."
        )),
        _ => None,
    }
}

/// The second screen has one backend, so a missing one is named instead of the general advice.
fn second_screen_step(code: &str, arguments: &Map<String, Value>) -> Option<&'static str> {
    let field = |name: &str| arguments.get("input")?.get(name)?.as_str();
    let asked = match arguments.get("action").and_then(Value::as_str)? {
        "second_screen" => true,
        "observe" => field("screen") != Some("main"),
        "launch" => field("operation") == Some("package") && field("screen") != Some("main"),
        _ => false,
    };
    (asked && code == "CAPABILITY_UNAVAILABLE").then_some(concat!(
        "The second screen is not available: DroidBridge's backend for it, Shizuku in the App ",
        "edition, has to be running and authorized. Tell the user. To go on meanwhile on the ",
        "screen in front of them, use screen=\"main\" with android launch and visual observe."
    ))
}

const UUID_EXPECTED: &str = "expected a whole UUIDv4 as an earlier answer gave it";

const KEEP_OR_REPLACE: &str = concat!(
    "Nothing was changed. Shared storage (/sdcard) only takes new files here: create the new ",
    "version under another name, or, when the old one is no longer needed, delete it first and ",
    "then create it again."
);

/// A path is no reference that could have expired.
fn path_step(code: &str, arguments: &Map<String, Value>) -> Option<&'static str> {
    let input = arguments.get("input")?;
    if code != "NOT_FOUND" {
        return None;
    }
    match input.get("operation").and_then(Value::as_str) {
        Some("mkdir") => Some(
            "The folder it should go into does not exist. Set parents=true to create that one too.",
        ),
        Some("copy" | "move") => Some("Nothing exists at source."),
        _ => (input.get("target")?.get("type")?.as_str()? == "path")
            .then_some("Nothing exists at this path."),
    }
}

/// Names the field that goes on where something is in the way.
fn occupied_step(code: &str, arguments: &Map<String, Value>) -> Option<&'static str> {
    let input = arguments.get("input")?;
    let field = |name: &str| input.get(name).and_then(Value::as_str);
    let operation = field("operation");
    match (code, arguments.get("action")?.as_str()?, operation) {
        ("NOT_EMPTY", "manage", Some("delete")) => Some(concat!(
            "This folder is not empty and nothing was deleted. Set recursive=true to delete it ",
            "with everything in it."
        )),
        ("NOT_EMPTY", "manage", Some("copy" | "move")) => {
            Some("source is a folder. Set recursive=true to take everything in it along.")
        }
        ("ALREADY_EXISTS", "manage", Some("mkdir")) => {
            Some("Something with this name exists already, so nothing was created.")
        }
        ("ALREADY_EXISTS", "manage" | "archive" | "download", _) => Some(concat!(
            "Something exists at the destination and nothing was changed. Set overwrite=true to ",
            "replace it, or choose another name."
        )),
        _ => None,
    }
}

/// Neither a package nor an activity is a reference that could have expired.
fn launch_step(code: &str, arguments: &Map<String, Value>) -> Option<&'static str> {
    if code != "NOT_FOUND" || arguments.get("action")?.as_str()? != "launch" {
        return None;
    }
    match arguments.get("input")?.get("operation")?.as_str()? {
        "package" => Some(concat!(
            "No app with that package name can be opened. The main screen takes only a package ",
            "name, not the name under the icon: find it with android package list."
        )),
        "component" => Some("No activity with that package_name and class_name can be opened."),
        _ => None,
    }
}

/// Android shows an App only some of the others, and lets it list or stop none.
fn package_step(code: &str, arguments: &Map<String, Value>) -> Option<&'static str> {
    (code == "CAPABILITY_UNAVAILABLE" && arguments.get("action")?.as_str()? == "package").then_some(
        concat!(
            "Listing or stopping apps, and looking up one that Android hides from DroidBridge, needs ",
            "Shizuku. Ask the user to start Shizuku and authorize DroidBridge in it. Without it, ",
            "android launch with screen=\"main\" still opens an app by its package name."
        ),
    )
}

fn notification_step(code: &str, arguments: &Map<String, Value>) -> Option<&'static str> {
    (code == "STALE_REFERENCE" && arguments.get("action")?.as_str()? == "notification").then_some(
        concat!(
            "That notification is gone or has changed, as many do once they are answered. List the ",
            "notifications again and use the new reference."
        ),
    )
}

/// An App in the background is shown an empty clipboard, which says nothing about what it holds.
fn clipboard_step(code: &str, arguments: &Map<String, Value>) -> Option<&'static str> {
    let reading = arguments.get("action")?.as_str()? == "clipboard"
        && arguments.get("input")?.get("operation")?.as_str()? == "read";
    (reading && code == "CAPABILITY_UNAVAILABLE").then_some(concat!(
        "Android showed DroidBridge nothing, which it does to every app in the background: the ",
        "clipboard may well hold text. With Shizuku running and DroidBridge authorized in it, it ",
        "can be read. Tell the user, or ask them for the text."
    ))
}

fn next_step(code: &str) -> Option<&'static str> {
    Some(match code {
        "STALE_REFERENCE" => concat!(
            "The screen changed after that observation, or that observation could not address the ",
            "screen (see its interact facts). Call visual observe again and act on the new ",
            "observation's references. If the control only hid by itself, as a player's buttons do, ",
            "send one visual sequence instead: the tap that brings it back, then the control by label."
        ),
        "STALE_AUTHORITY" => concat!(
            "The display or execution backend changed while this call was handled. Observe or ",
            "query again, then retry with fresh values."
        ),
        "CAPABILITY_UNAVAILABLE" => concat!(
            "That capability is not available right now. Call context status to see which ",
            "capabilities are available and why."
        ),
        "UNSUPPORTED" => concat!(
            "The current backend does not support this. Call context status to see what this ",
            "device supports, or choose another action."
        ),
        "RUN_AS_UNAVAILABLE" => concat!(
            "That run_as identity is not available. Call context status and use an identity it ",
            "lists as available."
        ),
        "PERMISSION_DENIED" => concat!(
            "The device refused this operation. Call context status to see which permission or ",
            "backend it needs."
        ),
        "NOT_FOUND" => {
            "The referenced item does not exist or has expired. Obtain a fresh reference first."
        }
        "TIMEOUT" => concat!(
            "It did not finish in time. For a long command, set a larger timeout_ms (root allows ",
            "up to 3600000) and run it with as_task, following the task with task_control."
        ),
        "RESOURCE_LIMIT" => concat!(
            "A size or count limit was reached. Ask for less, for example fewer nodes, no image ",
            "or a smaller file."
        ),
        "HOST_TRANSITION_PENDING" => {
            "DroidBridge is switching its execution backend. Retry in a few seconds."
        }
        _ => return None,
    })
}

fn collect_schema_definitions(
    value: &Value,
    names: &mut BTreeSet<String>,
) -> Result<(), DomainError> {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                if key == "$ref" {
                    let name = value
                        .as_str()
                        .and_then(|reference| reference.strip_prefix("#/$defs/"))
                        .filter(|name| !name.is_empty() && !name.contains('/'))
                        .ok_or_else(generated_contract_invalid)?;
                    names.insert(name.replace("~1", "/").replace("~0", "~"));
                } else {
                    collect_schema_definitions(value, names)?;
                }
            }
        }
        Value::Array(values) => {
            for value in values {
                collect_schema_definitions(value, names)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn reachable_schema_definitions(
    schema: &Map<String, Value>,
    definitions: &Map<String, Value>,
) -> Result<Map<String, Value>, DomainError> {
    let mut pending = BTreeSet::new();
    collect_schema_definitions(&Value::Object(schema.clone()), &mut pending)?;
    let mut reachable = Map::new();
    while let Some(name) = pending.pop_first() {
        if reachable.contains_key(&name) {
            continue;
        }
        let definition = definitions
            .get(&name)
            .ok_or_else(generated_contract_invalid)?;
        collect_schema_definitions(definition, &mut pending)?;
        reachable.insert(name, definition.clone());
    }
    Ok(reachable)
}

fn tool_definitions(run_as: &str) -> Result<Value, DomainError> {
    let bundle: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tools/fixtures/contract/contract-schema.v1.json"
    )))
    .map_err(|_| generated_contract_invalid())?;
    let metadata: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tools/fixtures/contract/contract-metadata.v1.json"
    )))
    .map_err(|_| generated_contract_invalid())?;
    let schemas = bundle
        .get("schemas")
        .and_then(Value::as_object)
        .ok_or_else(generated_contract_invalid)?;
    let request = schemas
        .get("public_request")
        .and_then(Value::as_object)
        .ok_or_else(generated_contract_invalid)?;
    let dialect = request
        .get("$schema")
        .cloned()
        .ok_or_else(generated_contract_invalid)?;
    let request_defs = request
        .get("$defs")
        .and_then(Value::as_object)
        .ok_or_else(generated_contract_invalid)?;
    let variants = request_defs
        .get("PublicPayload")
        .and_then(|payload| payload.get("oneOf"))
        .and_then(Value::as_array)
        .ok_or_else(generated_contract_invalid)?;
    let bindings = metadata
        .get("result_schema_bindings")
        .and_then(Value::as_object)
        .ok_or_else(generated_contract_invalid)?;
    let mut tools = Vec::with_capacity(MCP_TOOL_NAMES.len());
    for name in MCP_TOOL_NAMES {
        let mut input = variants
            .iter()
            .find(|variant| variant.pointer("/properties/tool/const") == Some(&json!(name)))
            .and_then(Value::as_object)
            .cloned()
            .ok_or_else(generated_contract_invalid)?;
        // The caller's arguments are the payload with `tool` fixed by the Tool name.
        if let Some(Value::Object(properties)) = input.get_mut("properties") {
            properties.remove("tool");
            if properties.is_empty() {
                input.remove("properties");
            }
        }
        if let Some(Value::Array(required)) = input.get_mut("required") {
            required.retain(|field| field != "tool");
            if required.is_empty() {
                input.remove("required");
            }
        }
        input.insert("$schema".to_owned(), dialect.clone());
        let mut definitions = reachable_schema_definitions(&input, request_defs)?;
        // The root host has no other identity to run a command as.
        if run_as == "root"
            && let Some(identities) = definitions.get_mut("RunAs")
        {
            identities["enum"] = json!([run_as]);
        }
        input.insert("$defs".to_owned(), Value::Object(definitions));
        input.insert("examples".to_owned(), tool_examples(name, run_as)?);

        let mut output_defs = Map::new();
        let mut branches = Vec::new();
        let mut schema_names = Vec::new();
        for spec in contract::ACTION_SPECS
            .iter()
            .filter(|spec| spec.tool == name)
        {
            let names = bindings
                .get(&format!("{}.{}", spec.tool, spec.action))
                .and_then(Value::as_array)
                .ok_or_else(generated_contract_invalid)?;
            for schema_name in names {
                let schema_name = schema_name
                    .as_str()
                    .ok_or_else(generated_contract_invalid)?;
                if !schema_names.contains(&schema_name) {
                    schema_names.push(schema_name);
                }
            }
        }
        schema_names.push("public_error");
        for schema_name in schema_names {
            let mut schema = schemas
                .get(schema_name)
                .and_then(Value::as_object)
                .cloned()
                .ok_or_else(generated_contract_invalid)?;
            schema.remove("$schema");
            if let Some(Value::Object(defs)) = schema.remove("$defs") {
                for (def_name, def) in defs {
                    match output_defs.get(&def_name) {
                        Some(existing) if existing != &def => {
                            return Err(generated_contract_invalid());
                        }
                        _ => {
                            output_defs.insert(def_name, def);
                        }
                    }
                }
            }
            branches.push(Value::Object(schema));
        }
        let mut output = Map::new();
        output.insert("$schema".to_owned(), dialect.clone());
        output.insert("anyOf".to_owned(), Value::Array(branches));
        if !output_defs.is_empty() {
            output.insert("$defs".to_owned(), Value::Object(output_defs));
        }
        let shown = presentation(name);
        tools.push(json!({
            "name": name,
            "title": shown.title,
            "description": shown.description,
            "inputSchema": Value::Object(input),
            "outputSchema": Value::Object(output),
            "annotations": {
                "title": shown.title,
                "readOnlyHint": shown.read_only,
                "destructiveHint": shown.destructive,
                "idempotentHint": shown.idempotent,
                "openWorldHint": shown.open_world,
            },
        }));
    }
    Ok(Value::Array(tools))
}

fn collect_refs(value: &Value, refs: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) => {
            for (key, field) in fields {
                match field {
                    Value::String(artifact_ref) if REF_FIELDS.contains(&key.as_str()) => {
                        refs.insert(artifact_ref.clone());
                    }
                    _ => collect_refs(field, refs),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| collect_refs(item, refs)),
        _ => {}
    }
}

fn header_values<'a>(request: &'a McpRequest, name: &str) -> Vec<&'a str> {
    request
        .headers
        .iter()
        .filter(|(header, _)| header.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
        .collect()
}

fn single_header<'a>(request: &'a McpRequest, name: &str) -> Option<&'a str> {
    match header_values(request, name).as_slice() {
        [value] => Some(value),
        _ => None,
    }
}

/// The Host must name loopback, which defeats DNS rebinding. Its port is whatever the client
/// dialled, which differs from the listening port behind `adb forward tcp:<other> tcp:<port>`.
fn host_is_loopback(request: &McpRequest) -> bool {
    let Some(host) = single_header(request, "host") else {
        return false;
    };
    let name = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        Some(_) => return false,
        None => host,
    };
    name.eq_ignore_ascii_case("127.0.0.1") || name.eq_ignore_ascii_case("localhost")
}

fn origin_is_loopback(request: &McpRequest) -> bool {
    match header_values(request, "origin").as_slice() {
        [] => true,
        [origin] => origin
            .split_once("://")
            .and_then(|(_, authority)| {
                let host = authority.split(':').next()?;
                (!authority.contains('/')).then_some(host)
            })
            .is_some_and(|host| {
                host.eq_ignore_ascii_case("127.0.0.1") || host.eq_ignore_ascii_case("localhost")
            }),
        _ => false,
    }
}

fn bearer_matches(request: &McpRequest, accepted_token: &str) -> bool {
    let Some(token) =
        single_header(request, "authorization").and_then(|value| value.strip_prefix("Bearer "))
    else {
        return false;
    };
    if accepted_token.is_empty() || token.len() != accepted_token.len() {
        return false;
    }
    token
        .bytes()
        .zip(accepted_token.bytes())
        .fold(0_u8, |difference, (left, right)| {
            difference | (left ^ right)
        })
        == 0
}

fn content_type_is_json(request: &McpRequest) -> bool {
    single_header(request, "content-type").is_some_and(|value| {
        value
            .split(';')
            .next()
            .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
    })
}

fn accept_is_acceptable(request: &McpRequest) -> bool {
    let ranges = header_values(request, "accept")
        .into_iter()
        .flat_map(|value| value.split(','))
        .filter_map(|range| range.split(';').next())
        .map(|media| media.trim().to_ascii_lowercase())
        .collect::<Vec<_>>();
    let accepts = |media: &str| ranges.iter().any(|range| range == media || range == "*/*");
    accepts("application/json") && accepts("text/event-stream")
}

fn decode_name_header(value: &str) -> Option<String> {
    match value
        .strip_prefix("=?base64?")
        .and_then(|rest| rest.strip_suffix("?="))
    {
        Some(encoded) => String::from_utf8(STANDARD.decode(encoded).ok()?).ok(),
        None => Some(value.to_owned()),
    }
}

fn is_protocol_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

fn is_legacy_request(request: &McpRequest) -> bool {
    match header_values(request, "mcp-protocol-version").as_slice() {
        [] => true,
        [version] => MCP_LEGACY_PROTOCOL_VERSIONS.contains(version),
        _ => false,
    }
}

/// Removes the stateless revision's own result fields, and for `tools/list` each tool's
/// `outputSchema`, from a response the shared handlers built.
fn legacy_projection(response: McpResponse, tool_list: bool) -> McpResponse {
    let Some(mut message) = response
        .body
        .as_deref()
        .and_then(|body| serde_json::from_slice::<Value>(body).ok())
    else {
        return response;
    };
    let Some(result) = message.get_mut("result").and_then(Value::as_object_mut) else {
        return response;
    };
    for field in ["resultType", "ttlMs", "cacheScope"] {
        result.remove(field);
    }
    if tool_list && let Some(Value::Array(tools)) = result.get_mut("tools") {
        for tool in tools.iter_mut().filter_map(Value::as_object_mut) {
            tool.remove("outputSchema");
        }
    }
    json_response(response.status, &message)
}

fn only_keys(params: &Map<String, Value>, allowed: &[&str]) -> bool {
    params.keys().all(|key| allowed.contains(&key.as_str()))
}

fn rpc_result(id: Value, result: Value) -> McpResponse {
    json_response(200, &json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn rpc_error(status: u16, id: Value, code: i64, message: &str, data: Option<Value>) -> McpResponse {
    let mut error = json!({"code": code, "message": message});
    if let Some(data) = data {
        error["data"] = data;
    }
    json_response(status, &json!({"jsonrpc": "2.0", "id": id, "error": error}))
}

/// The message repeats the detail because many clients show a model the message and drop `data`.
fn invalid_params(id: Value, data: Option<Value>) -> McpResponse {
    let detail = data
        .as_ref()
        .and_then(|data| Some((data["field"].as_str()?, data["reason"].as_str()?)));
    let message = match detail {
        Some((field, reason)) => format!("Invalid params: {field}: {reason}"),
        None => "Invalid params".to_owned(),
    };
    rpc_error(200, id, INVALID_PARAMS, &message, data)
}

/// Explains a refused value against the generated schema. The contract decoder alone decides what
/// is refused; this only words the refusal, and never repeats a value the caller sent.
struct SchemaMismatch<'a> {
    definitions: &'a Value,
}

impl SchemaMismatch<'_> {
    fn find(&self, schema: &Value, value: &Value, path: &str) -> Option<(String, String)> {
        let schema = self.resolve(schema);
        let mut alternatives = self.alternatives(&schema);
        let is_object = schema["type"] == "object"
            || alternatives
                .iter()
                .all(|alternative| alternative["type"] == "object");
        if !is_object {
            return self
                .scalar_reason(&schema, value)
                .map(|reason| (path.to_owned(), reason))
                .or_else(|| {
                    let items = value.as_array().filter(|_| schema["items"].is_object())?;
                    items.iter().enumerate().find_map(|(index, item)| {
                        self.find(&schema["items"], item, &format!("{path}[{index}]"))
                    })
                });
        }
        let Some(fields) = value.as_object() else {
            return Some((
                path.to_owned(),
                format!("expected an object; {}", self.takes(&alternatives)),
            ));
        };
        let mut settled = Vec::new();
        while alternatives.len() > 1 {
            let Some(tag) = shared_tag(&alternatives, &settled) else {
                break;
            };
            let given = fields.get(&tag).and_then(Value::as_str);
            let matching = alternatives
                .iter()
                .filter(|alternative| {
                    given.is_some_and(|given| {
                        tag_values(&alternative["properties"][&tag]).contains(&given)
                    })
                })
                .cloned()
                .collect::<Vec<_>>();
            if matching.is_empty() {
                let mut names = Vec::new();
                for alternative in &alternatives {
                    for name in tag_values(&alternative["properties"][&tag]) {
                        if !names.contains(&name) {
                            names.push(name);
                        }
                    }
                }
                let names = names.join(", ");
                return Some((
                    format!("{path}.{tag}"),
                    // Every action carries one `input`, so listing them all would say nothing.
                    if tag == "action" {
                        format!("required, one of: {names}")
                    } else {
                        format!("required, one of: {names}; {}", self.takes(&alternatives))
                    },
                ));
            }
            alternatives = matching;
            settled.push(tag);
        }
        if alternatives.len() > 1 {
            let complete = alternatives
                .iter()
                .filter(|alternative| {
                    required(alternative)
                        .iter()
                        .all(|name| fields.contains_key(*name))
                })
                .cloned()
                .collect::<Vec<_>>();
            if complete.len() != 1 {
                return Some((path.to_owned(), self.takes(&alternatives)));
            }
            alternatives = complete;
        }
        let shape = alternatives.first()?;
        if let Some(missing) = required(shape)
            .into_iter()
            .find(|name| !fields.contains_key(*name))
        {
            let path = format!("{path}.{missing}");
            return self
                .find(&shape["properties"][missing], &json!({}), &path)
                .filter(|(inner, _)| *inner != path)
                .or_else(|| Some((path, format!("required; {}", self.takes(&alternatives)))));
        }
        for (name, value) in fields {
            let Some(property) = shape["properties"].get(name) else {
                let named = name.len() <= 64
                    && name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
                return Some((
                    if named {
                        format!("{path}.{name}")
                    } else {
                        path.to_owned()
                    },
                    format!("unknown field; {}", self.takes(&alternatives)),
                ));
            };
            if let Some(found) = self.find(property, value, &format!("{path}.{name}")) {
                return Some(found);
            }
        }
        None
    }

    /// The schema behind a `$ref`, kept with the keywords written beside the reference.
    fn resolve(&self, schema: &Value) -> Value {
        let mut schema = schema.clone();
        while let Some(name) = schema["$ref"]
            .as_str()
            .and_then(|reference| reference.strip_prefix("#/$defs/"))
            .map(str::to_owned)
        {
            schema = self.definitions[name.as_str()].clone();
        }
        schema
    }

    /// The object shapes a schema allows, each with the fields its parent shares between them.
    fn alternatives(&self, schema: &Value) -> Vec<Value> {
        let Some(branches) = schema["oneOf"].as_array().or(schema["anyOf"].as_array()) else {
            return vec![schema.clone()];
        };
        branches
            .iter()
            .flat_map(|branch| {
                let mut branch = self.resolve(branch);
                if let (Some(shared), Some(own)) = (
                    schema["properties"].as_object(),
                    branch.get_mut("properties").and_then(Value::as_object_mut),
                ) {
                    for (name, property) in shared {
                        own.entry(name.clone()).or_insert_with(|| property.clone());
                    }
                }
                if let (Some(shared), Some(branch)) =
                    (schema["required"].as_array(), branch.as_object_mut())
                {
                    let names = branch
                        .entry("required")
                        .or_insert_with(|| Value::Array(Vec::new()));
                    if let Some(names) = names.as_array_mut() {
                        names.extend(shared.iter().cloned());
                    }
                }
                self.alternatives(&branch)
            })
            .collect()
    }

    fn scalar_reason(&self, schema: &Value, value: &Value) -> Option<String> {
        let names = tag_values(schema);
        if !names.is_empty() {
            return (!value.as_str().is_some_and(|value| names.contains(&value)))
                .then(|| format!("expected one of: {}", names.join(", ")));
        }
        // Every `pattern` the contract publishes is the UUIDv4 one.
        if schema["pattern"].is_string() {
            let parsed = value.as_str().map(str::to_owned).map(RequestId::parse);
            return (!matches!(parsed, Some(Ok(_)))).then(|| UUID_EXPECTED.to_owned());
        }
        let fits = match schema["type"].as_str()? {
            "string" => value.is_string(),
            "boolean" => value.is_boolean(),
            "integer" => value.is_i64() || value.is_u64(),
            "array" => value.is_array(),
            _ => return None,
        };
        let number = value.as_f64();
        let below = number
            .zip(schema["minimum"].as_f64())
            .is_some_and(|(number, minimum)| number < minimum);
        let above = number
            .zip(schema["maximum"].as_f64())
            .is_some_and(|(number, maximum)| number > maximum);
        (!fits || below || above).then(|| format!("expected {}", self.kind(schema)))
    }

    fn kind(&self, schema: &Value) -> String {
        let schema = self.resolve(schema);
        let names = tag_values(&schema);
        if !names.is_empty() {
            return names.join("|");
        }
        match (
            schema["type"].as_str(),
            schema["minimum"].as_f64(),
            schema["maximum"].as_f64(),
        ) {
            (Some("integer"), Some(minimum), Some(maximum)) => {
                format!("integer {minimum}..{maximum}")
            }
            (Some("integer"), Some(minimum), None) => format!("integer {minimum}.."),
            (Some("integer"), None, Some(maximum)) => format!("integer up to {maximum}"),
            (Some(kind), _, _) => kind.to_owned(),
            (None, _, _) => "object".to_owned(),
        }
    }

    /// The fields each shape takes, such as `takes operation=read, or operation=write, text (string)`.
    fn takes(&self, alternatives: &[Value]) -> String {
        let shapes = alternatives
            .iter()
            .map(|shape| self.fields(shape, 0))
            .collect::<Vec<_>>();
        format!("takes {}", shapes.join("; or "))
    }

    /// One shape's fields, the required ones first. Objects inside it are spelled out `depth` deep.
    fn fields(&self, shape: &Value, depth: u8) -> String {
        let needed = required(shape);
        let describe = |name: &str, property: &Value| match tag_values(property).as_slice() {
            [only] => format!("{name}={only}"),
            _ => format!("{name} ({})", self.nested_kind(property, depth)),
        };
        let mut parts = Vec::new();
        for wanted in [true, false] {
            for (name, property) in shape["properties"].as_object().into_iter().flatten() {
                if needed.contains(&name.as_str()) == wanted {
                    let described = describe(name, property);
                    parts.push(if wanted {
                        described
                    } else {
                        format!("optional {described}")
                    });
                }
            }
        }
        if parts.is_empty() {
            "no fields".to_owned()
        } else {
            parts.join(", ")
        }
    }

    fn nested_kind(&self, property: &Value, depth: u8) -> String {
        let kind = self.kind(property);
        if depth == 0 {
            return kind;
        }
        let schema = self.resolve(property);
        match kind.as_str() {
            "array" if schema["items"].is_object() => {
                format!("array of {}", self.nested_kind(&schema["items"], depth))
            }
            "object" => self
                .alternatives(&schema)
                .iter()
                .map(|shape| match shape["properties"].as_object() {
                    Some(_) => format!("{{{}}}", self.fields(shape, depth - 1)),
                    None => self.kind(shape),
                })
                .collect::<Vec<_>>()
                .join(" or "),
            _ => kind,
        }
    }
}

/// The fields one action's `input` takes, one entry per shape, for a client that is not shown the
/// tool schemas.
pub(crate) fn action_input(tool: &str, action: &str) -> Result<Vec<String>, DomainError> {
    let tools = tool_definitions("shell")?;
    let schema = tools
        .as_array()
        .into_iter()
        .flatten()
        .find(|definition| definition["name"] == tool)
        .map(|definition| &definition["inputSchema"])
        .ok_or_else(generated_contract_invalid)?;
    let reader = SchemaMismatch {
        definitions: &schema["$defs"],
    };
    let call = reader
        .alternatives(schema)
        .into_iter()
        .find(|call| tag_values(&call["properties"]["action"]) == [action])
        .ok_or_else(generated_contract_invalid)?;
    Ok(reader
        .alternatives(&reader.resolve(&call["properties"]["input"]))
        .iter()
        .map(|shape| reader.fields(shape, 2))
        .collect())
}

fn required(schema: &Value) -> Vec<&str> {
    schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// The fixed strings a schema allows, empty when it allows any value.
fn tag_values(schema: &Value) -> Vec<&str> {
    match (schema["const"].as_str(), schema["enum"].as_array()) {
        (Some(only), _) => vec![only],
        (None, Some(names)) => names.iter().filter_map(Value::as_str).collect(),
        (None, None) => Vec::new(),
    }
}

/// A required field whose fixed values tell the remaining shapes apart.
fn shared_tag(alternatives: &[Value], settled: &[String]) -> Option<String> {
    required(alternatives.first()?)
        .into_iter()
        .find(|name| {
            !settled.iter().any(|done| done == name)
                && alternatives.iter().all(|alternative| {
                    required(alternative).contains(name)
                        && !tag_values(&alternative["properties"][*name]).is_empty()
                })
        })
        .map(str::to_owned)
}

/// Names the field a rejected request got wrong, so a caller can repair the call from the response
/// alone. The refused value itself is never echoed: it can be arbitrarily large or sensitive.
fn field_detail(field: &str, reason: &str) -> Option<Value> {
    Some(json!({"field": field, "reason": reason}))
}

fn internal_error(id: Value) -> McpResponse {
    rpc_error(200, id, INTERNAL_ERROR, "Internal error", None)
}

fn json_response(status: u16, value: &Value) -> McpResponse {
    McpResponse {
        status,
        body: Some(serde_json::to_vec(value).expect("MCP responses contain only JSON values")),
    }
}

fn generated_contract_invalid() -> DomainError {
    DomainError::new(
        ErrorCode::InternalError,
        "generated Contract artifacts cannot project MCP tool schemas",
    )
}

fn invalid_host_reply() -> DomainError {
    DomainError::new(ErrorCode::IoError, "artifact query reply is invalid")
}

#[cfg(test)]
mod schema_tests {
    use super::*;

    #[test]
    fn keeps_transitive_and_recursive_definitions_without_unused_ones() {
        let schema = json!({"$ref": "#/$defs/Tree"});
        let definitions = json!({
            "Tree": {"type": "object", "properties": {
                "leaf": {"$ref": "#/$defs/Leaf"},
                "version": {"$ref": "#/$defs/Version"}
            }},
            "Leaf": {"type": "object", "properties": {"parent": {"$ref": "#/$defs/Tree"}}},
            "Version": {"type": "integer", "minimum": 1},
            "Unused": {"$ref": "#/$defs/Missing"}
        });
        let actual = reachable_schema_definitions(
            schema.as_object().unwrap(),
            definitions.as_object().unwrap(),
        )
        .unwrap();
        assert_eq!(
            actual.keys().map(String::as_str).collect::<Vec<_>>(),
            ["Leaf", "Tree", "Version"]
        );
        for (name, value) in actual {
            assert_eq!(value, definitions[&name]);
        }
    }

    #[test]
    fn refuses_missing_or_unsupported_references() {
        for reference in [
            json!("#/$defs/Missing"),
            json!("https://example.com/schema"),
            json!("#/$defs/"),
            json!("#/$defs/Type/properties/value"),
            json!(1),
        ] {
            let schema = json!({"$ref": reference});
            let error =
                reachable_schema_definitions(schema.as_object().unwrap(), &Map::new()).unwrap_err();
            assert_eq!(error.code, ErrorCode::InternalError);
        }
    }
}

#[cfg(test)]
mod next_step_tests {
    use super::*;

    #[test]
    fn a_stale_reference_names_what_to_read_again() {
        let message = |action: &str| {
            let arguments = json!({"action": action, "input": {"operation": "get"}});
            let error = with_next_step(
                json!({"code": "STALE_REFERENCE"}),
                arguments.as_object().unwrap(),
            );
            error["message"].as_str().unwrap().to_owned()
        };
        assert!(message("notification").contains("List the notifications again"));
        assert!(message("interact").contains("Call visual observe again"));
    }

    #[test]
    fn text_shizuku_cannot_type_names_what_can() {
        let arguments =
            json!({"action": "interact", "input": {"operation": "text", "text": "中文"}});
        let error = with_next_step(
            json!({"code": "UNSUPPORTED", "details": {"reason": crate::SHIZUKU_ASCII_ONLY}}),
            arguments.as_object().unwrap(),
        );
        let message = error["message"].as_str().unwrap();
        assert!(message.contains("accessibility service") && message.contains("second screen"));
    }

    #[test]
    fn a_text_no_control_has_is_not_called_an_expired_reference() {
        let arguments = json!({"action": "sequence", "input": {"steps": []}});
        let error = with_next_step(
            json!({"code": "NOT_FOUND",
                "details": {"reason": "no control on the screen has exactly this text or description"}}),
            arguments.as_object().unwrap(),
        );
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .starts_with("No control has")
        );
    }

    #[test]
    fn an_app_that_was_not_found_is_not_called_an_expired_reference() {
        let message = |action: &str, operation: &str| {
            let arguments = json!({"action": action, "input": {"operation": operation}});
            let error =
                with_next_step(json!({"code": "NOT_FOUND"}), arguments.as_object().unwrap());
            error["message"].as_str().unwrap().to_owned()
        };
        assert!(message("launch", "package").contains("android package list"));
        assert!(message("launch", "component").contains("class_name"));
        assert!(message("notification", "get").contains("has expired"));
    }

    #[test]
    fn a_screen_that_could_not_be_read_is_not_called_changed() {
        let arguments = json!({"action": "interact", "input": {"operation": "tap"}});
        let error = with_next_step(
            json!({
                "code": "CAPABILITY_UNAVAILABLE",
                "details": {"reason": crate::screen_reader_busy().reason}
            }),
            arguments.as_object().unwrap(),
        );
        let message = error["message"].as_str().unwrap();
        assert!(message.contains("close that program"), "{message}");
    }
}
