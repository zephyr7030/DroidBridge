//! The ChatGPT tunnel client (S-MCP-007): it polls the control plane and answers each call through
//! the same MCP facade as the loopback listener, so both Runtime hosts serve it alike.

use crate::{MCP_BODY_LIMIT_BYTES, McpFacade, McpHost, McpRequest};
use reqwest::{
    Url,
    header::{self, HeaderMap, HeaderName, HeaderValue},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque, hash_map::DefaultHasher},
    fmt,
    hash::{Hash, Hasher},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::{Semaphore, watch},
    task::JoinSet,
    time::Instant,
};
use uuid::Uuid;

#[cfg(not(test))]
const API_BASE_URL: &str = "https://api.openai.com/";
/// Tests never call the control plane.
#[cfg(test)]
const API_BASE_URL: &str = "https://127.0.0.1:9/";
const CLIENT_NAME: &str = "droidbridge-android";
const WIRE_PROTOCOL_VERSION: &str = "2026-08-25";
const POLL_LIMIT: usize = 8;
const POLL_TIMEOUT: Duration = Duration::from_secs(15);
const POLL_GUARDRAIL: Duration = Duration::from_secs(10);
const RESPONSE_ATTEMPTS: usize = 3;
const MAX_POLL_BODY_BYTES: usize = MCP_BODY_LIMIT_BYTES * 25 + 64 * 1024;
const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);
/// A response POST that has not finished by then is abandoned, so a connection the network dropped
/// without a reset never holds a command slot.
const RESPONSE_POST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a refused credential or a removed tunnel waits before the next poll: the operator's
/// fix, or a network that no longer intercepts the control plane, then takes effect by itself.
const OPERATOR_RETRY: Duration = Duration::from_secs(300);
/// How long an answer the wire protocol does not name waits before the next poll.
const UNEXPECTED_STATUS_RETRY: Duration = Duration::from_secs(60);
const SERVER_INFO: &str =
    r#"{"version":2,"channels":[{"name":"main","stateless":true,"proc_affinity":true}]}"#;

const HEADER_CLIENT_NAME: &str = "x-tunnel-client-name";
const HEADER_CLIENT_VERSION: &str = "x-tunnel-client-version";
const HEADER_WIRE_VERSION: &str = "x-tunnel-client-wire-protocol-version";
const HEADER_INSTANCE_ID: &str = "x-tunnel-client-instance-id";
const HEADER_SERVER_INFO: &str = "x-tunnel-mcp-server-info";
const HEADER_SHARD_TOKEN: &str = "x-tunnel-shard-token";
const DIAGNOSTICS_EVENT_LIMIT: usize = 64;

#[derive(Clone, Debug, Default)]
pub struct TunnelDiagnostics {
    inner: Arc<Mutex<TunnelDiagnosticsState>>,
}

#[derive(Debug, Default)]
struct TunnelDiagnosticsState {
    instance_id_prefix: Option<String>,
    started_at_ms: Option<i64>,
    last_poll_at_ms: Option<i64>,
    last_poll_status: Option<u16>,
    polls_ok: u64,
    polls_commands: u64,
    polls_error: u64,
    handle_tunnel_entered: u64,
    responses_ok: u64,
    responses_error: u64,
    commands_dropped: u64,
    events: VecDeque<TunnelDiagnosticEvent>,
}

#[derive(Clone, Debug, Serialize)]
struct TunnelDiagnosticEvent {
    at_ms: i64,
    kind: &'static str,
    instance_id_prefix: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rpc_method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    http_status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    command_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attempts: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    elapsed_ms: Option<u64>,
    /// From when the control plane made a command to its arrival, by the clocks of both: one that
    /// is off shifts every value alike, also below zero.
    #[serde(skip_serializing_if = "Option::is_none")]
    queued_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    backoff_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
}

impl TunnelDiagnostics {
    pub fn new() -> Self {
        Self::default()
    }

    fn push(
        &self,
        mut mutate: impl FnMut(&mut TunnelDiagnosticsState),
        event: Option<TunnelDiagnosticEvent>,
    ) {
        if let Ok(mut state) = self.inner.lock() {
            mutate(&mut state);
            if let Some(event) = event {
                if state.events.len() >= DIAGNOSTICS_EVENT_LIMIT {
                    state.events.pop_front();
                }
                state.events.push_back(event);
            }
        }
    }

    fn event(kind: &'static str, instance_id: Uuid) -> TunnelDiagnosticEvent {
        TunnelDiagnosticEvent {
            at_ms: now_epoch_ms(),
            kind,
            instance_id_prefix: instance_prefix(instance_id),
            request_ref: None,
            rpc_method: None,
            http_status: None,
            command_count: None,
            attempts: None,
            elapsed_ms: None,
            queued_ms: None,
            backoff_ms: None,
            error: None,
            reason: None,
        }
    }

    fn record_started(&self, instance_id: Uuid) {
        let event = Self::event("started", instance_id);
        let at = event.at_ms;
        let prefix = event.instance_id_prefix.clone();
        self.push(
            |state| {
                state.instance_id_prefix = Some(prefix.clone());
                state.started_at_ms = Some(at);
            },
            Some(event),
        );
    }

    fn record_stopped(&self, instance_id: Uuid) {
        let event = Self::event("stopped", instance_id);
        self.push(|_| {}, Some(event));
    }

    fn record_poll_ok(
        &self,
        instance_id: Uuid,
        status: u16,
        command_count: usize,
        elapsed: Duration,
        became_ready: bool,
    ) {
        let now = now_epoch_ms();
        let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        if became_ready {
            let mut ready_event = Self::event("poll_ready", instance_id);
            ready_event.at_ms = now;
            ready_event.http_status = Some(status);
            ready_event.elapsed_ms = Some(elapsed_ms);
            self.push(|_| {}, Some(ready_event));
        }
        let commands_event = if command_count > 0 {
            let mut event = Self::event("poll_commands", instance_id);
            event.at_ms = now;
            event.http_status = Some(status);
            event.command_count = Some(command_count);
            event.elapsed_ms = Some(elapsed_ms);
            Some(event)
        } else {
            None
        };
        self.push(
            |state| {
                state.polls_ok = state.polls_ok.saturating_add(1);
                state.polls_commands = state.polls_commands.saturating_add(command_count as u64);
                state.last_poll_at_ms = Some(now);
                state.last_poll_status = Some(status);
            },
            commands_event,
        );
    }

    fn record_poll_error(
        &self,
        instance_id: Uuid,
        error: &TunnelError,
        elapsed: Duration,
        backoff: Duration,
    ) {
        let now = now_epoch_ms();
        let status = match error {
            TunnelError::ControlPlaneStatus { status, .. } => Some(*status),
            _ => None,
        };
        let mut event = Self::event("poll_error", instance_id);
        event.at_ms = now;
        event.http_status = status;
        event.elapsed_ms = Some(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX));
        event.backoff_ms = Some(u64::try_from(backoff.as_millis()).unwrap_or(u64::MAX));
        event.error = Some(error.token());
        event.reason = error.holds_tunnel().then_some("holds_tunnel");
        self.push(
            |state| {
                state.polls_error = state.polls_error.saturating_add(1);
                state.last_poll_at_ms = Some(now);
                state.last_poll_status = status;
            },
            Some(event),
        );
    }

    fn record_command_received(
        &self,
        instance_id: Uuid,
        request_id: &str,
        rpc_method: Option<String>,
        created_at: &str,
    ) {
        let mut event = Self::event("command_received", instance_id);
        event.request_ref = Some(redacted_ref(request_id));
        event.queued_ms = chrono::DateTime::parse_from_rfc3339(created_at)
            .ok()
            .map(|created| event.at_ms.saturating_sub(created.timestamp_millis()));
        event.rpc_method = rpc_method;
        self.push(|_| {}, Some(event));
    }

    fn record_handle_enter(&self, instance_id: Uuid, request_id: &str, rpc_method: Option<String>) {
        let mut event = Self::event("handle_tunnel_enter", instance_id);
        event.request_ref = Some(redacted_ref(request_id));
        event.rpc_method = rpc_method;
        self.push(
            |state| {
                state.handle_tunnel_entered = state.handle_tunnel_entered.saturating_add(1);
            },
            Some(event),
        );
    }

    fn record_handle_exit(
        &self,
        instance_id: Uuid,
        request_id: &str,
        status: u16,
        elapsed: Duration,
    ) {
        let mut event = Self::event("handle_tunnel_exit", instance_id);
        event.request_ref = Some(redacted_ref(request_id));
        event.http_status = Some(status);
        event.elapsed_ms = Some(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX));
        self.push(|_| {}, Some(event));
    }

    fn record_response_posted(
        &self,
        instance_id: Uuid,
        request_id: &str,
        status: u16,
        attempts: usize,
        elapsed: Duration,
    ) {
        let mut event = Self::event("response_posted", instance_id);
        event.request_ref = Some(redacted_ref(request_id));
        event.http_status = Some(status);
        event.attempts = Some(attempts);
        event.elapsed_ms = Some(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX));
        self.push(
            |state| {
                state.responses_ok = state.responses_ok.saturating_add(1);
            },
            Some(event),
        );
    }

    fn record_response_failed(
        &self,
        instance_id: Uuid,
        request_id: &str,
        error: &TunnelError,
        attempts: usize,
        elapsed: Duration,
    ) {
        let mut event = Self::event("response_failed", instance_id);
        event.request_ref = Some(redacted_ref(request_id));
        event.http_status = match error {
            TunnelError::ControlPlaneStatus { status, .. } => Some(*status),
            _ => None,
        };
        event.attempts = Some(attempts);
        event.elapsed_ms = Some(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX));
        event.error = Some(error.token());
        self.push(
            |state| {
                state.responses_error = state.responses_error.saturating_add(1);
            },
            Some(event),
        );
    }

    fn record_command_dropped(
        &self,
        instance_id: Uuid,
        request_id: Option<&str>,
        reason: &'static str,
    ) {
        let mut event = Self::event("command_dropped", instance_id);
        event.request_ref = request_id.map(redacted_ref);
        event.reason = Some(reason);
        self.push(
            |state| {
                state.commands_dropped = state.commands_dropped.saturating_add(1);
            },
            Some(event),
        );
    }

    /// A secret-free snapshot suitable for diagnostic exports: never includes credentials, tunnel
    /// IDs, shard tokens, raw request IDs or MCP payloads.
    pub fn snapshot(
        &self,
        state_name: &str,
        last_call_epoch_ms: i64,
        last_error: Option<String>,
    ) -> Value {
        let Ok(state) = self.inner.lock() else {
            return json!({"schema_version": 1, "state": state_name, "events": []});
        };
        let mut object = serde_json::Map::new();
        object.insert("schema_version".to_owned(), Value::from(1));
        object.insert("state".to_owned(), Value::from(state_name));
        if let Some(prefix) = &state.instance_id_prefix {
            object.insert("instance_id_prefix".to_owned(), Value::from(prefix.clone()));
        }
        if let Some(started_at_ms) = state.started_at_ms {
            object.insert("started_at_ms".to_owned(), Value::from(started_at_ms));
        }
        if let Some(last_poll_at_ms) = state.last_poll_at_ms {
            object.insert("last_poll_at_ms".to_owned(), Value::from(last_poll_at_ms));
        }
        if let Some(last_poll_status) = state.last_poll_status {
            object.insert("last_poll_status".to_owned(), Value::from(last_poll_status));
        }
        if last_call_epoch_ms > 0 {
            object.insert(
                "last_call_epoch_ms".to_owned(),
                Value::from(last_call_epoch_ms),
            );
        }
        if let Some(last_error) = last_error {
            object.insert("last_error".to_owned(), Value::from(last_error));
        }
        object.insert(
            "counters".to_owned(),
            json!({
                "polls_ok": state.polls_ok,
                "polls_commands": state.polls_commands,
                "polls_error": state.polls_error,
                "handle_tunnel_entered": state.handle_tunnel_entered,
                "responses_ok": state.responses_ok,
                "responses_error": state.responses_error,
                "commands_dropped": state.commands_dropped,
            }),
        );
        object.insert(
            "events".to_owned(),
            serde_json::to_value(&state.events).unwrap_or_else(|_| Value::Array(Vec::new())),
        );
        Value::Object(object)
    }
}

/// The tunnel's HTTP transport carries the Runtime's one pinned Rustls configuration (S-NET-002)
/// instead of reqwest's default policy. The default is the Android platform verifier, whose
/// revocation pass reports genuine public chains without OCSP responders as revoked and refuses
/// to connect, which is why the tunnel must not fall back to it.
fn transport() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .tls_backend_preconfigured(crate::network_tls_client_config().as_ref().clone())
}

#[derive(Debug)]
pub enum TunnelError {
    InvalidConfig(&'static str),
    Transport(reqwest::Error),
    ControlPlaneStatus {
        status: u16,
        retry_after: Option<Duration>,
    },
    InvalidControlPlaneResponse(&'static str),
    RuntimeUnavailable,
}

impl TunnelError {
    fn poll_retryable(&self) -> bool {
        matches!(
            self,
            Self::Transport(_)
                | Self::InvalidControlPlaneResponse(_)
                | Self::ControlPlaneStatus {
                    status: 429 | 500..=599,
                    ..
                }
        )
    }

    fn needs_operator(&self) -> bool {
        matches!(
            self,
            Self::ControlPlaneStatus {
                status: 401 | 403,
                ..
            }
        )
    }

    /// The tunnel cannot serve until the operator or the network changes something.
    fn holds_tunnel(&self) -> bool {
        self.needs_operator() || matches!(self, Self::ControlPlaneStatus { status: 404, .. })
    }

    /// A short, secret-free token for the status page: which way the control plane last failed.
    fn token(&self) -> String {
        match self {
            Self::InvalidConfig(_) => "invalid_config".to_owned(),
            // A connect timeout is both a connect and a timeout error; name the phase first.
            Self::Transport(error) if error.is_connect() && error.is_timeout() => {
                "connect_timeout".to_owned()
            }
            Self::Transport(error) if error.is_connect() => "transport_connect".to_owned(),
            Self::Transport(error) if error.is_timeout() => "transport_timeout".to_owned(),
            Self::Transport(error) if error.is_body() || error.is_decode() => {
                "transport_body".to_owned()
            }
            Self::Transport(_) => "transport".to_owned(),
            Self::ControlPlaneStatus { status, .. } => format!("http_{status}"),
            Self::InvalidControlPlaneResponse(_) => "invalid_response".to_owned(),
            Self::RuntimeUnavailable => "runtime_unavailable".to_owned(),
        }
    }

    fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::ControlPlaneStatus { retry_after, .. } => *retry_after,
            _ => None,
        }
    }
}

impl fmt::Display for TunnelError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig(reason) => {
                write!(formatter, "invalid tunnel configuration: {reason}")
            }
            Self::Transport(error) => write!(formatter, "tunnel transport failed: {error}"),
            Self::ControlPlaneStatus { status, .. } => {
                write!(formatter, "tunnel control plane returned HTTP {status}")
            }
            Self::InvalidControlPlaneResponse(reason) => {
                write!(formatter, "invalid tunnel control-plane response: {reason}")
            }
            Self::RuntimeUnavailable => formatter.write_str("tunnel runtime is unavailable"),
        }
    }
}

pub struct TunnelRuntime {
    runtime: tokio::runtime::Runtime,
    shutdown: watch::Sender<bool>,
    ready: Arc<AtomicBool>,
    /// The control plane refused this tunnel; it keeps retrying on a long interval meanwhile.
    failed: Arc<AtomicBool>,
    last_call_epoch_ms: Arc<AtomicI64>,
    last_error: Arc<Mutex<Option<String>>>,
    instance_id: Uuid,
    diagnostics: TunnelDiagnostics,
}

impl TunnelRuntime {
    pub fn start<H: McpHost + 'static>(
        mut client: TunnelClient<H>,
        diagnostics: TunnelDiagnostics,
    ) -> Result<Self, TunnelError> {
        client.diagnostics = diagnostics.clone();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("droidbridge-tunnel")
            .enable_all()
            .build()
            .map_err(|_| TunnelError::RuntimeUnavailable)?;
        let (shutdown, receiver) = watch::channel(false);
        let ready = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let readiness = Arc::clone(&ready);
        let refused = Arc::clone(&failed);
        let last_call_epoch_ms = Arc::clone(&client.last_call_epoch_ms);
        let last_error = Arc::clone(&client.last_error);
        let instance_id = client.instance_id;
        diagnostics.record_started(instance_id);
        runtime.spawn(async move { client.run(receiver, readiness, refused).await });
        Ok(Self {
            runtime,
            shutdown,
            ready,
            failed,
            last_call_epoch_ms,
            last_error,
            instance_id,
            diagnostics,
        })
    }

    #[cfg(test)]
    pub(crate) fn record_call(&self, at_epoch_ms: i64) {
        self.last_call_epoch_ms.store(at_epoch_ms, Ordering::SeqCst);
    }

    pub fn diagnostics_snapshot(&self) -> Value {
        self.diagnostics
            .snapshot(self.state(), self.last_call_epoch_ms(), self.last_error())
    }

    pub fn state(&self) -> &'static str {
        if self.failed.load(Ordering::SeqCst) {
            "failed"
        } else if self.ready.load(Ordering::SeqCst) {
            "running"
        } else {
            "connecting"
        }
    }

    /// The token of the control plane's last failure, when there was one.
    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|error| error.clone())
    }

    /// When the tunnel last delivered a call, in epoch milliseconds; zero before the first.
    pub fn last_call_epoch_ms(&self) -> i64 {
        self.last_call_epoch_ms.load(Ordering::SeqCst)
    }

    pub fn stop(self) {
        self.diagnostics.record_stopped(self.instance_id);
        let _ = self.shutdown.send(true);
        self.runtime.shutdown_timeout(Duration::from_secs(2));
    }
}

/// Checks the credentials against the control plane: `valid`, `invalid_key`, `invalid_tunnel` or
/// `unavailable`.
pub fn validate_tunnel_credentials(
    tunnel_id: &str,
    api_key: &str,
    product_version: &str,
) -> &'static str {
    if !valid_tunnel_id(tunnel_id)
        || api_key.is_empty()
        || api_key.len() > 512
        || !api_key.bytes().all(|byte| byte.is_ascii_graphic())
        || product_version.is_empty()
        || product_version.len() > 64
        || !product_version.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return "unavailable";
    }
    let _ = rustls::crypto::ring::default_provider().install_default();
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return "unavailable";
    };
    runtime.block_on(async {
        let Ok(url) =
            Url::parse(API_BASE_URL).and_then(|base| base.join(&format!("v1/tunnels/{tunnel_id}")))
        else {
            return "unavailable";
        };
        let Ok(mut authorization) = HeaderValue::from_str(&format!("Bearer {api_key}")) else {
            return "unavailable";
        };
        authorization.set_sensitive(true);
        let Ok(user_agent) = HeaderValue::from_str(&format!("{CLIENT_NAME}/{product_version}"))
        else {
            return "unavailable";
        };
        let Ok(client) = transport().build() else {
            return "unavailable";
        };
        let response = client
            .get(url)
            .header(header::AUTHORIZATION, authorization)
            .header(header::ACCEPT, "application/json")
            .header(header::USER_AGENT, user_agent)
            .timeout(Duration::from_secs(15))
            .send()
            .await;
        match response {
            Ok(value) => match value.status().as_u16() {
                200 => "valid",
                401 | 403 => "invalid_key",
                404 => "invalid_tunnel",
                _ => "unavailable",
            },
            Err(_) => "unavailable",
        }
    })
}

impl std::error::Error for TunnelError {}

impl From<reqwest::Error> for TunnelError {
    fn from(error: reqwest::Error) -> Self {
        Self::Transport(error)
    }
}

pub struct TunnelClient<H> {
    http: reqwest::Client,
    facade: Arc<McpFacade<H>>,
    poll_url: Url,
    response_url: Url,
    common_headers: HeaderMap,
    instance_id: Uuid,
    post_timeout: Duration,
    last_call_epoch_ms: Arc<AtomicI64>,
    last_error: Arc<Mutex<Option<String>>>,
    diagnostics: TunnelDiagnostics,
}

impl<H> Clone for TunnelClient<H> {
    fn clone(&self) -> Self {
        Self {
            http: self.http.clone(),
            facade: Arc::clone(&self.facade),
            poll_url: self.poll_url.clone(),
            response_url: self.response_url.clone(),
            common_headers: self.common_headers.clone(),
            instance_id: self.instance_id,
            post_timeout: self.post_timeout,
            last_call_epoch_ms: Arc::clone(&self.last_call_epoch_ms),
            last_error: Arc::clone(&self.last_error),
            diagnostics: self.diagnostics.clone(),
        }
    }
}

impl<H: McpHost + 'static> TunnelClient<H> {
    pub fn new(
        facade: McpFacade<H>,
        tunnel_id: &str,
        api_key: &str,
        product_version: &str,
    ) -> Result<Self, TunnelError> {
        Self::new_with_base_url(
            facade,
            tunnel_id,
            api_key,
            product_version,
            API_BASE_URL,
            false,
        )
    }

    fn new_with_base_url(
        facade: McpFacade<H>,
        tunnel_id: &str,
        api_key: &str,
        product_version: &str,
        base_url: &str,
        allow_loopback_http: bool,
    ) -> Result<Self, TunnelError> {
        if !valid_tunnel_id(tunnel_id) {
            return Err(TunnelError::InvalidConfig("tunnel ID is invalid"));
        }
        if api_key.is_empty() || !api_key.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(TunnelError::InvalidConfig("API key is invalid"));
        }
        if product_version.is_empty()
            || product_version.len() > 64
            || !product_version.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err(TunnelError::InvalidConfig("product version is invalid"));
        }
        let base = Url::parse(base_url)
            .map_err(|_| TunnelError::InvalidConfig("control-plane URL is invalid"))?;
        let secure = base.scheme() == "https";
        let loopback_http = allow_loopback_http
            && base.scheme() == "http"
            && base
                .host_str()
                .is_some_and(|host| host == "127.0.0.1" || host == "localhost");
        if !secure && !loopback_http {
            return Err(TunnelError::InvalidConfig(
                "control-plane URL must use HTTPS",
            ));
        }
        let poll_url = base
            .join(&format!("v1/tunnels/{tunnel_id}/poll"))
            .map_err(|_| TunnelError::InvalidConfig("poll URL is invalid"))?;
        let response_url = base
            .join(&format!("v1/tunnels/{tunnel_id}/response"))
            .map_err(|_| TunnelError::InvalidConfig("response URL is invalid"))?;

        let instance_id = Uuid::new_v4();
        let mut common_headers = HeaderMap::new();
        let mut authorization = HeaderValue::from_str(&format!("Bearer {api_key}"))
            .map_err(|_| TunnelError::InvalidConfig("API key is invalid"))?;
        authorization.set_sensitive(true);
        common_headers.insert(header::AUTHORIZATION, authorization);
        common_headers.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        common_headers.insert(
            header::USER_AGENT,
            HeaderValue::from_str(&format!("{CLIENT_NAME}/{product_version}"))
                .map_err(|_| TunnelError::InvalidConfig("product version is invalid"))?,
        );
        insert_static_header(&mut common_headers, HEADER_CLIENT_NAME, CLIENT_NAME)?;
        insert_header(&mut common_headers, HEADER_CLIENT_VERSION, product_version)?;
        insert_static_header(
            &mut common_headers,
            HEADER_WIRE_VERSION,
            WIRE_PROTOCOL_VERSION,
        )?;
        insert_header(
            &mut common_headers,
            HEADER_INSTANCE_ID,
            &instance_id.to_string(),
        )?;
        insert_static_header(&mut common_headers, HEADER_SERVER_INFO, SERVER_INFO)?;

        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = transport().build()?;
        Ok(Self {
            http,
            facade: Arc::new(facade),
            poll_url,
            response_url,
            common_headers,
            instance_id,
            post_timeout: RESPONSE_POST_TIMEOUT,
            last_call_epoch_ms: Arc::new(AtomicI64::new(0)),
            last_error: Arc::new(Mutex::new(None)),
            diagnostics: TunnelDiagnostics::new(),
        })
    }

    /// Polls until shutdown. No answer ends the loop: a transient failure is retried with
    /// backoff, and a refusal holds the tunnel as failed while it is retried on a long interval.
    pub(crate) async fn run(
        &self,
        mut shutdown: watch::Receiver<bool>,
        ready: Arc<AtomicBool>,
        refused: Arc<AtomicBool>,
    ) {
        let mut failure_count = 0_u32;
        let mut commands = JoinSet::new();
        let permits = Arc::new(Semaphore::new(POLL_LIMIT));
        loop {
            if *shutdown.borrow() {
                stop_commands(&mut commands).await;
                return;
            }
            // A refused credential ends every command at once instead of repeating per command.
            if let Some(error) = reap_commands(&mut commands) {
                stop_commands(&mut commands).await;
                if !self
                    .hold(&error, &ready, &refused, &mut failure_count, &mut shutdown)
                    .await
                {
                    return;
                }
                continue;
            }
            // The poll loop owns the control plane. One poll loop submits its commands to workers
            // and keeps polling, so a command in flight never delays the next poll; only a full
            // worker pool closes the gate.
            if commands.len() >= POLL_LIMIT {
                let finished = tokio::select! {
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            stop_commands(&mut commands).await;
                            return;
                        }
                        continue;
                    }
                    joined = commands.join_next() => joined,
                };
                if let Some(Ok(Err(error))) = finished
                    && error.needs_operator()
                {
                    stop_commands(&mut commands).await;
                    if !self
                        .hold(&error, &ready, &refused, &mut failure_count, &mut shutdown)
                        .await
                    {
                        return;
                    }
                }
                continue;
            }
            let poll_started = Instant::now();
            let poll = tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        stop_commands(&mut commands).await;
                        return;
                    }
                    continue;
                }
                result = self.poll_once() => result,
            };
            let (received_at, status, batch) = match poll {
                Ok(result) => {
                    failure_count = 0;
                    refused.store(false, Ordering::SeqCst);
                    let became_ready = !ready.swap(true, Ordering::SeqCst);
                    self.record_error(None, poll_started.elapsed());
                    self.diagnostics.record_poll_ok(
                        self.instance_id,
                        result.1,
                        result.2.len(),
                        poll_started.elapsed(),
                        became_ready,
                    );
                    result
                }
                Err(error) => {
                    let elapsed = poll_started.elapsed();
                    self.record_error(Some(&error), elapsed);
                    if error.holds_tunnel() {
                        stop_commands(&mut commands).await;
                    }
                    let delay = self.next_delay(&error, failure_count.saturating_add(1));
                    self.diagnostics
                        .record_poll_error(self.instance_id, &error, elapsed, delay);
                    if !self
                        .hold(&error, &ready, &refused, &mut failure_count, &mut shutdown)
                        .await
                    {
                        stop_commands(&mut commands).await;
                        return;
                    }
                    continue;
                }
            };
            let _ = status;
            for command in batch {
                let client = self.clone();
                let permits = Arc::clone(&permits);
                commands.spawn(async move {
                    let Ok(_permit) = permits.acquire_owned().await else {
                        return Ok(());
                    };
                    client.process_command(command, received_at).await
                });
            }
        }
    }

    fn next_delay(&self, error: &TunnelError, next_failure_count: u32) -> Duration {
        let backoff = retry_delay(next_failure_count, self.instance_id, error.retry_after());
        if error.holds_tunnel() {
            OPERATOR_RETRY
        } else if error.poll_retryable() {
            backoff
        } else {
            UNEXPECTED_STATUS_RETRY.max(backoff)
        }
    }

    /// Waits out one failure before the next poll; false when shutdown came first. A transient
    /// failure leaves the tunnel connecting; any other answer reports it failed meanwhile.
    async fn hold(
        &self,
        error: &TunnelError,
        ready: &AtomicBool,
        refused: &AtomicBool,
        failure_count: &mut u32,
        shutdown: &mut watch::Receiver<bool>,
    ) -> bool {
        ready.store(false, Ordering::SeqCst);
        *failure_count = failure_count.saturating_add(1);
        let delay = self.next_delay(error, *failure_count);
        refused.store(!error.poll_retryable(), Ordering::SeqCst);
        tokio::select! {
            changed = shutdown.changed() => !(changed.is_err() || *shutdown.borrow()),
            _ = tokio::time::sleep(delay) => true,
        }
    }

    /// Records the last poll failure with how long the attempt took, e.g. `transport_timeout_45s`.
    fn record_error(&self, error: Option<&TunnelError>, elapsed: Duration) {
        if let Ok(mut last) = self.last_error.lock() {
            *last = error.map(|error| format!("{}_{}s", error.token(), elapsed.as_secs()));
        }
    }

    async fn poll_once(&self) -> Result<(Instant, u16, Vec<Value>), TunnelError> {
        let mut poll_url = self.poll_url.clone();
        poll_url
            .query_pairs_mut()
            .append_pair("limit", &POLL_LIMIT.to_string())
            .append_pair("timeout_ms", &POLL_TIMEOUT.as_millis().to_string());
        let mut response = self
            .http
            .get(poll_url)
            .headers(self.common_headers.clone())
            .timeout(POLL_TIMEOUT + POLL_GUARDRAIL)
            .send()
            .await?;
        let received_at = Instant::now();
        let status = response.status().as_u16();
        if status == 204 {
            return Ok((received_at, status, Vec::new()));
        }
        if status != 200 {
            return Err(status_error(&response));
        }
        let bytes = read_bounded(&mut response, MAX_POLL_BODY_BYTES).await?;
        let envelope: PollEnvelope = serde_json::from_slice(&bytes).map_err(|_| {
            TunnelError::InvalidControlPlaneResponse("poll body is not a command envelope")
        })?;
        Ok((received_at, status, envelope.commands))
    }

    async fn process_command(&self, raw: Value, received_at: Instant) -> Result<(), TunnelError> {
        let raw_request_id = raw
            .get("request_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        let Some(command_type) = raw.get("command_type").and_then(Value::as_str) else {
            self.diagnostics.record_command_dropped(
                self.instance_id,
                raw_request_id.as_deref(),
                "missing_command_type",
            );
            return Ok(());
        };
        match command_type {
            "jsonrpc" => {
                let Ok(command) = serde_json::from_value::<JsonRpcCommand>(raw) else {
                    self.diagnostics.record_command_dropped(
                        self.instance_id,
                        raw_request_id.as_deref(),
                        "invalid_jsonrpc_command",
                    );
                    return Ok(());
                };
                self.process_jsonrpc(command, received_at).await
            }
            "session_termination" => {
                let Ok(command) = serde_json::from_value::<SessionTerminationCommand>(raw) else {
                    self.diagnostics.record_command_dropped(
                        self.instance_id,
                        raw_request_id.as_deref(),
                        "invalid_session_termination",
                    );
                    return Ok(());
                };
                self.process_session_termination(command, received_at).await
            }
            _ => {
                self.diagnostics.record_command_dropped(
                    self.instance_id,
                    raw_request_id.as_deref(),
                    "unknown_command_type",
                );
                Ok(())
            }
        }
    }

    async fn process_jsonrpc(
        &self,
        command: JsonRpcCommand,
        received_at: Instant,
    ) -> Result<(), TunnelError> {
        let Some(base) = command.base(received_at) else {
            self.diagnostics.record_command_dropped(
                self.instance_id,
                (!command.request_id.is_empty()).then_some(command.request_id.as_str()),
                "invalid_command_base",
            );
            return Ok(());
        };
        let Some(message) = command.jsonrpc.as_object() else {
            self.diagnostics.record_command_dropped(
                self.instance_id,
                Some(&base.request_id),
                "invalid_jsonrpc_body",
            );
            return Ok(());
        };
        if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
            || !message.get("method").is_some_and(Value::is_string)
            || message
                .get("id")
                .is_some_and(|id| !id.is_string() && !id.is_i64() && !id.is_u64())
        {
            self.diagnostics.record_command_dropped(
                self.instance_id,
                Some(&base.request_id),
                "invalid_jsonrpc_envelope",
            );
            return Ok(());
        }
        let rpc_method = message
            .get("method")
            .and_then(Value::as_str)
            .and_then(safe_rpc_method);
        self.diagnostics.record_command_received(
            self.instance_id,
            &base.request_id,
            rpc_method.clone(),
            &command.created_at,
        );
        let received_epoch_ms = now_epoch_ms();
        self.last_call_epoch_ms
            .store(received_epoch_ms, Ordering::SeqCst);
        let rpc_id = message.get("id").cloned();
        let notification = rpc_id.is_none();
        let deadline = base.deadline;
        let request_id_for_deadline = base.request_id.clone();
        let client = self.clone();
        let execute = async move {
            if base.channel != "main" {
                client.diagnostics.record_command_dropped(
                    client.instance_id,
                    Some(&base.request_id),
                    "unsupported_channel",
                );
                let response = if notification {
                    TunnelResponse::ack(&base, 400, "notify_ack")
                } else {
                    TunnelResponse::jsonrpc(
                        &base,
                        400,
                        jsonrpc_failure(
                            rpc_id.clone().unwrap_or(Value::Null),
                            "Unsupported tunnel channel",
                            false,
                        ),
                    )
                };
                return client.post_response(&base, response, notification).await;
            }

            let mut headers = flatten_headers(command.headers);
            set_default_header(&mut headers, "Content-Type", "application/json");
            set_default_header(
                &mut headers,
                "Accept",
                "application/json, text/event-stream",
            );
            client.diagnostics.record_handle_enter(
                client.instance_id,
                &base.request_id,
                rpc_method,
            );
            let started = Instant::now();
            let response = client
                .facade
                .handle_tunnel(
                    McpRequest {
                        method: "POST".to_owned(),
                        headers,
                        body: serde_json::to_vec(&command.jsonrpc).map_err(|_| {
                            TunnelError::InvalidControlPlaneResponse(
                                "JSON-RPC command cannot be encoded",
                            )
                        })?,
                    },
                    &crate::mcp::McpCaller::CHATGPT_TUNNEL,
                )
                .await;
            client.diagnostics.record_handle_exit(
                client.instance_id,
                &base.request_id,
                response.status,
                started.elapsed(),
            );
            let payload = if notification {
                TunnelResponse::ack(&base, response.status, "notify_ack")
            } else {
                let body = response
                    .body
                    .and_then(|body| serde_json::from_slice(&body).ok())
                    .unwrap_or_else(|| {
                        jsonrpc_failure(rpc_id.unwrap_or(Value::Null), "MCP request failed", true)
                    });
                TunnelResponse::jsonrpc(&base, response.status, body)
            };
            client.post_response(&base, payload, notification).await
        };
        if !run_before_deadline(deadline, execute).await? {
            self.diagnostics.record_command_dropped(
                self.instance_id,
                Some(&request_id_for_deadline),
                "deadline_expired",
            );
        }
        Ok(())
    }

    async fn process_session_termination(
        &self,
        command: SessionTerminationCommand,
        received_at: Instant,
    ) -> Result<(), TunnelError> {
        let Some(base) = command.base(received_at) else {
            self.diagnostics.record_command_dropped(
                self.instance_id,
                (!command.request_id.is_empty()).then_some(command.request_id.as_str()),
                "invalid_command_base",
            );
            return Ok(());
        };
        if !has_nonempty_header(&command.headers, "Mcp-Session-Id") {
            self.diagnostics.record_command_dropped(
                self.instance_id,
                Some(&base.request_id),
                "missing_session_id",
            );
            return Ok(());
        }
        self.diagnostics.record_command_received(
            self.instance_id,
            &base.request_id,
            Some("session_termination".to_owned()),
            &command.created_at,
        );
        let status = if base.channel == "main" { 405 } else { 400 };
        let response = TunnelResponse::ack(&base, status, "session_termination_response");
        let deadline = base.deadline;
        let request_id_for_deadline = base.request_id.clone();
        let client = self.clone();
        if !run_before_deadline(deadline, async move {
            client.post_response(&base, response, false).await
        })
        .await?
        {
            self.diagnostics.record_command_dropped(
                self.instance_id,
                Some(&request_id_for_deadline),
                "deadline_expired",
            );
        }
        Ok(())
    }

    async fn post_response(
        &self,
        base: &CommandBase,
        payload: TunnelResponse,
        notification: bool,
    ) -> Result<(), TunnelError> {
        let started = Instant::now();
        let body = serde_json::to_vec(&payload).map_err(|_| {
            TunnelError::InvalidControlPlaneResponse("tunnel response cannot be encoded")
        })?;
        let shard_token = HeaderValue::from_str(&base.shard_token).map_err(|_| {
            TunnelError::InvalidControlPlaneResponse("shard token is not a valid header value")
        })?;
        let mut failure_count = 0_u32;
        for attempt in 1..=RESPONSE_ATTEMPTS {
            let sent = self
                .http
                .post(self.response_url.clone())
                .headers(self.common_headers.clone())
                .header(header::CONTENT_TYPE, "application/json")
                .header(HEADER_SHARD_TOKEN, shard_token.clone())
                .body(body.clone())
                .timeout(self.post_timeout)
                .send()
                .await;
            let response = match sent {
                Ok(response) => response,
                Err(error) => {
                    if attempt == RESPONSE_ATTEMPTS || notification {
                        let error = TunnelError::Transport(error);
                        self.diagnostics.record_response_failed(
                            self.instance_id,
                            &base.request_id,
                            &error,
                            attempt,
                            started.elapsed(),
                        );
                        return Err(error);
                    }
                    failure_count += 1;
                    tokio::time::sleep(retry_delay(failure_count, self.instance_id, None)).await;
                    continue;
                }
            };
            let status = response.status().as_u16();
            if status == 200 || status == 404 {
                self.diagnostics.record_response_posted(
                    self.instance_id,
                    &base.request_id,
                    status,
                    attempt,
                    started.elapsed(),
                );
                return Ok(());
            }
            let error = status_error(&response);
            let retryable = if notification {
                status == 429
            } else {
                matches!(status, 408 | 429 | 502 | 503 | 504)
            };
            if !retryable || attempt == RESPONSE_ATTEMPTS {
                self.diagnostics.record_response_failed(
                    self.instance_id,
                    &base.request_id,
                    &error,
                    attempt,
                    started.elapsed(),
                );
                return Err(error);
            }
            failure_count += 1;
            tokio::time::sleep(retry_delay(
                failure_count,
                self.instance_id,
                error.retry_after(),
            ))
            .await;
        }
        let error = TunnelError::InvalidControlPlaneResponse("response retries were exhausted");
        self.diagnostics.record_response_failed(
            self.instance_id,
            &base.request_id,
            &error,
            RESPONSE_ATTEMPTS,
            started.elapsed(),
        );
        Err(error)
    }
}

/// Reaps the commands that finished without waiting for one, and reports the first failure that
/// needs an operator: a refused credential ends the tunnel instead of repeating per command.
fn reap_commands(commands: &mut JoinSet<Result<(), TunnelError>>) -> Option<TunnelError> {
    while let Some(finished) = commands.try_join_next() {
        if let Ok(Err(error)) = finished
            && error.needs_operator()
        {
            return Some(error);
        }
    }
    None
}

/// Ends every command still in flight, so no command outlives the tunnel that owned it.
async fn stop_commands(commands: &mut JoinSet<Result<(), TunnelError>>) {
    commands.abort_all();
    while commands.join_next().await.is_some() {}
}

#[derive(Deserialize)]
struct PollEnvelope {
    commands: Vec<Value>,
}

#[derive(Deserialize)]
struct JsonRpcCommand {
    request_id: String,
    shard_token: String,
    #[serde(default)]
    channel: Option<String>,
    created_at: String,
    #[serde(default)]
    response_timeout: Option<Value>,
    #[serde(default)]
    headers: BTreeMap<String, Vec<String>>,
    jsonrpc: Value,
}

impl JsonRpcCommand {
    fn base(&self, received_at: Instant) -> Option<CommandBase> {
        CommandBase::new(
            &self.request_id,
            &self.shard_token,
            self.channel.as_deref(),
            &self.created_at,
            self.response_timeout.as_ref(),
            received_at,
        )
    }
}

#[derive(Deserialize)]
struct SessionTerminationCommand {
    request_id: String,
    shard_token: String,
    #[serde(default)]
    channel: Option<String>,
    created_at: String,
    #[serde(default)]
    response_timeout: Option<Value>,
    #[serde(default)]
    headers: BTreeMap<String, Vec<String>>,
}

impl SessionTerminationCommand {
    fn base(&self, received_at: Instant) -> Option<CommandBase> {
        CommandBase::new(
            &self.request_id,
            &self.shard_token,
            self.channel.as_deref(),
            &self.created_at,
            self.response_timeout.as_ref(),
            received_at,
        )
    }
}

struct CommandBase {
    request_id: String,
    shard_token: String,
    channel: String,
    deadline: Option<Instant>,
}

impl CommandBase {
    fn new(
        request_id: &str,
        shard_token: &str,
        channel: Option<&str>,
        created_at: &str,
        response_timeout: Option<&Value>,
        received_at: Instant,
    ) -> Option<Self> {
        let channel = channel.unwrap_or("main");
        if request_id.is_empty()
            || shard_token.is_empty()
            || !valid_channel(channel)
            || chrono::DateTime::parse_from_rfc3339(created_at).is_err()
        {
            return None;
        }
        let deadline = response_timeout
            .and_then(parse_response_timeout)
            .and_then(|duration| received_at.checked_add(duration));
        Some(Self {
            request_id: request_id.to_owned(),
            shard_token: shard_token.to_owned(),
            channel: channel.to_owned(),
            deadline,
        })
    }
}

#[derive(Serialize)]
struct TunnelResponse {
    request_id: String,
    channel: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    resp_json: Option<Value>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    resp_headers: BTreeMap<String, Vec<String>>,
    resp_code: u16,
    resp_type: &'static str,
}

impl TunnelResponse {
    fn jsonrpc(base: &CommandBase, status: u16, body: Value) -> Self {
        Self {
            request_id: base.request_id.clone(),
            channel: base.channel.clone(),
            resp_json: Some(body),
            resp_headers: BTreeMap::from([(
                "Content-Type".to_owned(),
                vec!["application/json".to_owned()],
            )]),
            resp_code: status,
            resp_type: "jsonrpc_response",
        }
    }

    fn ack(base: &CommandBase, status: u16, response_type: &'static str) -> Self {
        Self {
            request_id: base.request_id.clone(),
            channel: base.channel.clone(),
            resp_json: None,
            resp_headers: BTreeMap::new(),
            resp_code: status,
            resp_type: response_type,
        }
    }
}

fn valid_tunnel_id(value: &str) -> bool {
    value.len() == 39
        && value.starts_with("tunnel_")
        && value[7..]
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

fn valid_channel(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_-".contains(&byte))
}

/// A Go-style duration such as `30s`, `4500ms`, `1.5s` or `1m30s`: one or more unsigned decimal
/// numbers, each followed by a unit (`ns`, `us`, `µs`, `ms`, `s`, `m`, `h`).
fn parse_response_timeout(value: &Value) -> Option<Duration> {
    let mut rest = value.as_str()?;
    if rest.is_empty() {
        return None;
    }
    let mut total = Duration::ZERO;
    while !rest.is_empty() {
        let number_end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        let (number, tail) = rest.split_at(number_end);
        let unit_end = tail
            .find(|c: char| c.is_ascii_digit() || c == '.')
            .unwrap_or(tail.len());
        let (unit, next) = tail.split_at(unit_end);
        let nanos_per_unit: u128 = match unit {
            "ns" => 1,
            "us" | "µs" => 1_000,
            "ms" => 1_000_000,
            "s" => 1_000_000_000,
            "m" => 60_000_000_000,
            "h" => 3_600_000_000_000,
            _ => return None,
        };
        let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
        if (whole.is_empty() && fraction.is_empty()) || fraction.contains('.') {
            return None;
        }
        let whole: u128 = if whole.is_empty() {
            0
        } else {
            whole.parse().ok()?
        };
        let mut nanos = whole.checked_mul(nanos_per_unit)?;
        if !fraction.is_empty() {
            let digits = &fraction[..fraction.len().min(18)];
            let scale = 10_u128.pow(u32::try_from(digits.len()).ok()?);
            nanos = nanos.checked_add(digits.parse::<u128>().ok()? * nanos_per_unit / scale)?;
        }
        total = total.checked_add(Duration::from_nanos(u64::try_from(nanos).ok()?))?;
        rest = next;
    }
    Some(total)
}

fn flatten_headers(headers: BTreeMap<String, Vec<String>>) -> Vec<(String, String)> {
    headers
        .into_iter()
        .flat_map(|(name, values)| values.into_iter().map(move |value| (name.clone(), value)))
        .collect()
}

fn set_default_header(headers: &mut Vec<(String, String)>, name: &str, value: &str) {
    if !headers
        .iter()
        .any(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
    {
        headers.push((name.to_owned(), value.to_owned()));
    }
}

fn has_nonempty_header(headers: &BTreeMap<String, Vec<String>>, name: &str) -> bool {
    headers.iter().any(|(candidate, values)| {
        candidate.eq_ignore_ascii_case(name) && values.iter().any(|value| !value.is_empty())
    })
}

fn jsonrpc_failure(id: Value, message: &str, with_provenance: bool) -> Value {
    let mut error = json!({"code": -32603, "message": message});
    if with_provenance {
        error["data"] = json!({
            "tunnel_failure": {
                "version": 1,
                "source": "client_internal",
                "upstream_response_received": false,
            }
        });
    }
    json!({"jsonrpc": "2.0", "id": id, "error": error})
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}

fn instance_prefix(instance_id: Uuid) -> String {
    let hex = instance_id.simple().to_string();
    hex[..8].to_owned()
}

fn redacted_ref(value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    )
}

fn safe_rpc_method(value: &str) -> Option<String> {
    if value.is_empty() || value.len() > 48 || !value.bytes().all(|byte| byte.is_ascii_graphic()) {
        return None;
    }
    Some(value.to_owned())
}

async fn run_before_deadline(
    deadline: Option<Instant>,
    future: impl Future<Output = Result<(), TunnelError>>,
) -> Result<bool, TunnelError> {
    match deadline {
        Some(deadline) if deadline <= Instant::now() => Ok(false),
        Some(deadline) => match tokio::time::timeout_at(deadline, future).await {
            Ok(result) => result.map(|()| true),
            Err(_) => Ok(false),
        },
        None => future.await.map(|()| true),
    }
}

fn status_error(response: &reqwest::Response) -> TunnelError {
    TunnelError::ControlPlaneStatus {
        status: response.status().as_u16(),
        retry_after: response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(parse_retry_after),
    }
}

fn parse_retry_after(value: &str) -> Option<Duration> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        let seconds = value.parse::<u64>().ok()?;
        return Some(Duration::from_secs(seconds).min(MAX_RETRY_AFTER));
    }
    let retry_at = chrono::DateTime::parse_from_rfc2822(value)
        .ok()?
        .with_timezone(&chrono::Utc);
    let delay = (retry_at - chrono::Utc::now()).to_std().ok()?;
    (!delay.is_zero()).then_some(delay.min(MAX_RETRY_AFTER))
}

fn retry_delay(failure_count: u32, instance_id: Uuid, retry_after: Option<Duration>) -> Duration {
    let exponent = failure_count.saturating_sub(1).min(6);
    let base_ms = 250_u64.saturating_mul(1_u64 << exponent).min(10_000);
    let mut hasher = DefaultHasher::new();
    instance_id.hash(&mut hasher);
    failure_count.hash(&mut hasher);
    let jitter_percent = 75 + hasher.finish() % 51;
    let local = Duration::from_millis(base_ms * jitter_percent / 100);
    retry_after.map_or(local, |server| server.max(local))
}

fn insert_static_header(
    headers: &mut HeaderMap,
    name: &'static str,
    value: &'static str,
) -> Result<(), TunnelError> {
    headers.insert(
        HeaderName::from_static(name),
        HeaderValue::from_static(value),
    );
    Ok(())
}

fn insert_header(
    headers: &mut HeaderMap,
    name: &'static str,
    value: &str,
) -> Result<(), TunnelError> {
    headers.insert(
        HeaderName::from_static(name),
        HeaderValue::from_str(value)
            .map_err(|_| TunnelError::InvalidConfig("header value is invalid"))?,
    );
    Ok(())
}

async fn read_bounded(
    response: &mut reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, TunnelError> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(TunnelError::InvalidControlPlaneResponse(
            "poll body exceeds size limit",
        ));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len().saturating_add(chunk.len()) > limit {
            return Err(TunnelError::InvalidControlPlaneResponse(
                "poll body exceeds size limit",
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{McpArtifactReply, PortFuture};
    use contract::ErrorCode;
    use domain::DomainError;
    use std::{
        io::{Read, Write},
        net::{SocketAddr, TcpListener, TcpStream},
        sync::{Arc, Mutex, atomic::AtomicUsize},
        thread,
        time::Duration,
    };
    use tokio::sync::Notify;

    const TUNNEL_ID: &str = "tunnel_0123456789abcdefghijklmnopqrstuv";

    #[derive(Clone, Default)]
    struct NoopHost;

    impl McpHost for NoopHost {
        fn submit<'a>(
            &'a self,
            _envelope: Vec<u8>,
        ) -> PortFuture<'a, Result<Vec<u8>, DomainError>> {
            unreachable!()
        }

        fn artifact_query<'a>(
            &'a self,
            _query: Value,
        ) -> PortFuture<'a, Result<McpArtifactReply, DomainError>> {
            unreachable!()
        }
    }

    #[derive(Clone, Debug)]
    struct CapturedRequest {
        path: String,
        headers: String,
        body: Vec<u8>,
    }

    fn client(base_url: &str) -> TunnelClient<NoopHost> {
        TunnelClient::new_with_base_url(
            McpFacade::new(NoopHost, "0.1.0".to_owned()).unwrap(),
            TUNNEL_ID,
            "test-api-key",
            "0.1.0",
            base_url,
            true,
        )
        .unwrap()
    }

    fn command(jsonrpc: Value) -> Value {
        json!({
            "request_id": "req_1",
            "shard_token": "shard-secret",
            "command_type": "jsonrpc",
            "channel": "main",
            "created_at": "2026-09-15T00:00:00Z",
            "headers": {
                "MCP-Protocol-Version": ["2026-07-28"],
                "Mcp-Method": [jsonrpc["method"].as_str().unwrap()],
            },
            "jsonrpc": jsonrpc,
        })
    }

    fn tools_list() -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": "rpc_1",
            "method": "tools/list",
            "params": {"_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {},
            }}
        })
    }

    fn spawn_server(
        statuses: Vec<u16>,
    ) -> (
        String,
        Arc<Mutex<Vec<CapturedRequest>>>,
        thread::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let output = Arc::clone(&captured);
        let handle = thread::spawn(move || {
            for status in statuses {
                let (mut stream, _) = listener.accept().unwrap();
                output.lock().unwrap().push(read_request(&mut stream));
                let reason = if status == 200 {
                    "OK"
                } else {
                    "Service Unavailable"
                };
                let extra = if status == 503 {
                    "Retry-After: 0\r\n"
                } else {
                    ""
                };
                let response_body = if status == 200 {
                    "{\"status\":\"ok\"}"
                } else {
                    ""
                };
                write!(
                    stream,
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nContent-Type: application/json\r\n{extra}Connection: close\r\n\r\n{response_body}",
                    response_body.len(),
                )
                .unwrap();
            }
        });
        (format!("http://{address}/"), captured, handle)
    }

    #[tokio::test]
    async fn tools_list_is_dispatched_directly_and_correlated() {
        let (base_url, captured, server) = spawn_server(vec![200]);
        let client = client(&base_url);
        client
            .process_command(command(tools_list()), Instant::now())
            .await
            .unwrap();
        assert!(client.last_call_epoch_ms.load(Ordering::SeqCst) > 0);
        server.join().unwrap();

        let requests = captured.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert!(request.headers.contains("POST /v1/tunnels/"));
        assert!(
            request
                .headers
                .contains("authorization: Bearer test-api-key")
        );
        assert!(
            request
                .headers
                .contains("x-tunnel-shard-token: shard-secret")
        );
        assert!(request.headers.contains(WIRE_PROTOCOL_VERSION));
        assert!(request.headers.contains(SERVER_INFO));
        let payload: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(payload["request_id"], "req_1");
        assert_eq!(payload["channel"], "main");
        assert_eq!(payload["resp_code"], 200);
        assert_eq!(payload["resp_type"], "jsonrpc_response");
        assert_eq!(payload["resp_json"]["id"], "rpc_1");
        assert_eq!(
            payload["resp_json"]["result"]["tools"]
                .as_array()
                .unwrap()
                .len(),
            8
        );
        assert!(payload.get("shard_token").is_none());
    }

    #[tokio::test]
    async fn terminal_response_retry_reuses_the_exact_body_and_correlation() {
        let (base_url, captured, server) = spawn_server(vec![503, 200]);
        let client = client(&base_url);
        client
            .process_command(
                json!({
                    "request_id": "req_terminate",
                    "shard_token": "route-1",
                    "command_type": "session_termination",
                    "created_at": "2026-09-15T00:00:00Z",
                    "headers": {"Mcp-Session-Id": ["session_1"]},
                }),
                Instant::now(),
            )
            .await
            .unwrap();
        server.join().unwrap();

        let requests = captured.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].body, requests[1].body);
        assert!(
            requests
                .iter()
                .all(|request| request.headers.contains("x-tunnel-shard-token: route-1"))
        );
        let payload: Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert_eq!(payload["resp_code"], 405);
        assert_eq!(payload["resp_type"], "session_termination_response");
        assert!(payload.get("resp_json").is_none());
    }

    #[tokio::test]
    async fn notification_is_forwarded_then_acknowledged_without_a_json_body() {
        let (base_url, captured, server) = spawn_server(vec![200]);
        let client = client(&base_url);
        client
            .process_command(
                command(json!({
                    "jsonrpc": "2.0",
                    "method": "notifications/cancelled",
                    "params": {},
                })),
                Instant::now(),
            )
            .await
            .unwrap();
        server.join().unwrap();

        let requests = captured.lock().unwrap();
        let payload: Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert_eq!(payload["resp_code"], 400);
        assert_eq!(payload["resp_type"], "notify_ack");
        assert!(payload.get("resp_json").is_none());
    }

    #[tokio::test]
    async fn expired_command_never_contacts_the_control_plane() {
        let client = client("http://127.0.0.1:9/");
        let mut expired = command(tools_list());
        expired["response_timeout"] = json!("0s");
        client
            .process_command(expired, Instant::now())
            .await
            .unwrap();
    }

    #[test]
    fn timeout_and_identifier_validation_match_the_wire_contract() {
        assert_eq!(
            parse_response_timeout(&json!("4500ms")),
            Some(Duration::from_millis(4500))
        );
        assert_eq!(parse_response_timeout(&json!("0s")), Some(Duration::ZERO));
        assert_eq!(
            parse_response_timeout(&json!("1.5s")),
            Some(Duration::from_millis(1500))
        );
        assert_eq!(
            parse_response_timeout(&json!("1m30s")),
            Some(Duration::from_secs(90))
        );
        assert_eq!(
            parse_response_timeout(&json!("1h0m.25s")),
            Some(Duration::from_millis(3_600_250))
        );
        assert_eq!(
            parse_response_timeout(&json!("250µs")),
            Some(Duration::from_micros(250))
        );
        for invalid in [
            json!(30),
            json!(""),
            json!(" 1s"),
            json!("-1s"),
            json!("1d"),
            json!("1m30"),
            json!("1..5s"),
            json!("s"),
        ] {
            assert_eq!(parse_response_timeout(&invalid), None);
        }
        assert!(valid_tunnel_id(TUNNEL_ID));
        assert!(!valid_tunnel_id("tunnel_ABC"));
        assert!(valid_channel("main_2"));
        assert!(!valid_channel("Main"));
        assert_eq!(parse_retry_after("5"), Some(Duration::from_secs(5)));
        assert_eq!(parse_retry_after("invalid"), None);
        assert!(TunnelError::InvalidControlPlaneResponse("malformed poll body").poll_retryable());
    }

    /// Reads one HTTP request frame, head and body, as the tunnel's transport writes it.
    fn read_request(stream: &mut TcpStream) -> CapturedRequest {
        read_request_unless_closed(stream).expect("connection closed before its request")
    }

    /// `None` when the connection ended before a single request byte: a client shutting down
    /// abandons the poll connection it had opened but not yet written to.
    fn read_request_unless_closed(stream: &mut TcpStream) -> Option<CapturedRequest> {
        let mut raw = Vec::new();
        let mut block = [0_u8; 4096];
        let header_end = loop {
            let read = match stream.read(&mut block) {
                Ok(0) | Err(_) if raw.is_empty() => return None,
                read => read.unwrap(),
            };
            assert!(read > 0);
            raw.extend_from_slice(&block[..read]);
            if let Some(index) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                break index + 4;
            }
        };
        let headers = String::from_utf8(raw[..header_end].to_vec()).unwrap();
        let content_length = headers
            .lines()
            .find_map(|line| {
                line.split_once(':').and_then(|(name, value)| {
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
            })
            .unwrap_or(0);
        while raw.len() - header_end < content_length {
            let read = stream.read(&mut block).unwrap();
            assert!(read > 0);
            raw.extend_from_slice(&block[..read]);
        }
        let path = headers
            .lines()
            .next()
            .and_then(|line| line.split(' ').nth(1))
            .unwrap_or_default()
            .to_owned();
        Some(CapturedRequest {
            path,
            headers,
            body: raw[header_end..header_end + content_length].to_vec(),
        })
    }

    /// The script's answer. A client that shut itself down while this answer was in flight has
    /// closed the connection its own shutdown ended, so a refused write is where this script's
    /// part in that connection ends; every assertion in this module is on the requests it
    /// captured, never on an answer a gone client refused.
    fn write_response(stream: &mut TcpStream, status: u16, body: &str) -> std::io::Result<()> {
        let reason = match status {
            200 => "OK",
            204 => "No Content",
            401 => "Unauthorized",
            403 => "Forbidden",
            _ => "Service Unavailable",
        };
        write!(
            stream,
            "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}",
            body.len(),
        )
    }

    /// A host whose submissions wait for the test, so a command can be held in flight.
    #[derive(Clone, Default)]
    struct GateHost {
        started: Arc<AtomicUsize>,
        gate: Arc<Notify>,
    }

    impl GateHost {
        fn started(&self) -> usize {
            self.started.load(Ordering::SeqCst)
        }

        fn release_one(&self) {
            self.gate.notify_one();
        }
    }

    impl McpHost for GateHost {
        fn submit<'a>(&'a self, envelope: Vec<u8>) -> PortFuture<'a, Result<Vec<u8>, DomainError>> {
            Box::pin(async move {
                self.started.fetch_add(1, Ordering::SeqCst);
                let gate = Arc::clone(&self.gate);
                gate.notified().await;
                let request: Value = serde_json::from_slice(&envelope).unwrap();
                Ok(serde_json::to_vec(&json!({
                    "protocol_version": 1,
                    "request_id": request["request_id"],
                    "outcome": "success",
                    "result": {"tasks": []},
                }))
                .unwrap())
            })
        }

        fn artifact_query<'a>(
            &'a self,
            _query: Value,
        ) -> PortFuture<'a, Result<McpArtifactReply, DomainError>> {
            Box::pin(async { Err(DomainError::new(ErrorCode::IoError, "no artifacts here")) })
        }
    }

    /// Serves the tunnel's control plane from one script: the first poll answers with `commands`,
    /// every later poll waits briefly and answers 204 like a real long poll, and each response POST
    /// answers with the next status from `response_statuses` (the last one repeats).
    struct ScriptedControlPlane {
        base_url: String,
        address: SocketAddr,
        captured: Arc<Mutex<Vec<CapturedRequest>>>,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl ScriptedControlPlane {
        fn new(commands: Vec<Value>, response_statuses: Vec<u16>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let captured = Arc::new(Mutex::new(Vec::new()));
            let output = Arc::clone(&captured);
            let stop = Arc::new(AtomicBool::new(false));
            let halted = Arc::clone(&stop);
            let handle = thread::spawn(move || {
                let mut polls = 0_usize;
                let mut responses = 0_usize;
                loop {
                    let (mut stream, _) = listener.accept().unwrap();
                    if halted.load(Ordering::SeqCst) {
                        return;
                    }
                    let Some(request) = read_request_unless_closed(&mut stream) else {
                        continue;
                    };
                    let poll = request.path.contains("/poll");
                    output.lock().unwrap().push(request);
                    let answered = if poll {
                        let answered = if polls == 0 {
                            write_response(
                                &mut stream,
                                200,
                                &json!({"commands": commands}).to_string(),
                            )
                        } else {
                            thread::sleep(Duration::from_millis(10));
                            write_response(&mut stream, 204, "")
                        };
                        polls += 1;
                        answered
                    } else {
                        let status = response_statuses
                            .get(responses)
                            .or_else(|| response_statuses.last())
                            .copied()
                            .unwrap_or(200);
                        responses += 1;
                        write_response(&mut stream, status, "{}")
                    };
                    if answered.is_err() {
                        continue;
                    }
                }
            });
            Self {
                base_url: format!("http://{address}/"),
                address,
                captured,
                stop,
                handle: Some(handle),
            }
        }

        fn request_count(&self, fragment: &str) -> usize {
            self.captured
                .lock()
                .unwrap()
                .iter()
                .filter(|request| request.path.contains(fragment))
                .count()
        }

        fn stop(mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = TcpStream::connect(self.address);
            if let Some(handle) = self.handle.take() {
                handle.join().unwrap();
            }
        }
    }

    fn gated_client(base_url: &str, host: GateHost) -> TunnelClient<GateHost> {
        TunnelClient::new_with_base_url(
            McpFacade::new(host, "0.1.0".to_owned()).unwrap(),
            TUNNEL_ID,
            "test-api-key",
            "0.1.0",
            base_url,
            true,
        )
        .unwrap()
    }

    fn tools_call(request_id: &str, rpc_id: &str) -> Value {
        let mut built = command(json!({
            "jsonrpc": "2.0",
            "id": rpc_id,
            "method": "tools/call",
            "params": {
                "name": "task_control",
                "arguments": {"action": "list", "input": {}},
                "_meta": {
                    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                    "io.modelcontextprotocol/clientCapabilities": {},
                },
            },
        }));
        built["request_id"] = json!(request_id);
        built["headers"]["Mcp-Name"] = json!(["task_control"]);
        built
    }

    async fn wait_for(condition: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !condition() {
            assert!(
                Instant::now() < deadline,
                "the expected state was never reached"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[tokio::test]
    async fn polling_continues_while_a_command_is_running() {
        let host = GateHost::default();
        let control_plane =
            ScriptedControlPlane::new(vec![tools_call("req_gate", "rpc_gate")], vec![200]);
        let client = gated_client(&control_plane.base_url, host.clone());
        let (shutdown, receiver) = watch::channel(false);
        let running =
            tokio::spawn(async move { client.run(receiver, Arc::default(), Arc::default()).await });

        wait_for(|| host.started() == 1).await;
        wait_for(|| control_plane.request_count("/poll") >= 2).await;
        assert_eq!(control_plane.request_count("/response"), 0);

        host.release_one();
        wait_for(|| control_plane.request_count("/response") == 1).await;
        let _ = shutdown.send(true);
        running.await.unwrap();
        control_plane.stop();
    }

    #[tokio::test]
    async fn shutdown_ends_a_command_still_in_flight() {
        let host = GateHost::default();
        let control_plane =
            ScriptedControlPlane::new(vec![tools_call("req_gate", "rpc_gate")], vec![200]);
        let client = gated_client(&control_plane.base_url, host.clone());
        let (shutdown, receiver) = watch::channel(false);
        let running =
            tokio::spawn(async move { client.run(receiver, Arc::default(), Arc::default()).await });

        wait_for(|| host.started() == 1).await;
        let _ = shutdown.send(true);
        tokio::time::timeout(Duration::from_secs(5), running)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(control_plane.request_count("/response"), 0);
        control_plane.stop();
    }

    #[tokio::test]
    async fn a_refused_credential_ends_its_commands_and_holds_the_tunnel_as_failed() {
        let host = GateHost::default();
        let control_plane = ScriptedControlPlane::new(
            vec![
                tools_call("req_one", "rpc_one"),
                tools_call("req_two", "rpc_two"),
            ],
            vec![401],
        );
        let client = gated_client(&control_plane.base_url, host.clone());
        let (shutdown, receiver) = watch::channel(false);
        let ready = Arc::new(AtomicBool::new(false));
        let refused = Arc::new(AtomicBool::new(false));
        let running = {
            let (ready, refused) = (Arc::clone(&ready), Arc::clone(&refused));
            tokio::spawn(async move { client.run(receiver, ready, refused).await })
        };

        wait_for(|| host.started() == 2).await;
        host.release_one();
        wait_for(|| refused.load(Ordering::SeqCst)).await;
        assert!(!ready.load(Ordering::SeqCst));
        // The second command was ended with the first refusal instead of answering again.
        assert_eq!(control_plane.request_count("/response"), 1);
        assert!(
            !running.is_finished(),
            "a refusal is retried later, not the end"
        );
        let _ = shutdown.send(true);
        tokio::time::timeout(Duration::from_secs(5), running)
            .await
            .unwrap()
            .unwrap();
        control_plane.stop();
    }

    #[tokio::test]
    async fn an_unexpected_poll_status_reports_failed_and_keeps_the_tunnel_alive() {
        let (base_url, captured, server) = spawn_server(vec![400]);
        let client = client(&base_url);
        let (shutdown, receiver) = watch::channel(false);
        let ready = Arc::new(AtomicBool::new(true));
        let refused = Arc::new(AtomicBool::new(false));
        let running = {
            let (ready, refused) = (Arc::clone(&ready), Arc::clone(&refused));
            tokio::spawn(async move { client.run(receiver, ready, refused).await })
        };

        wait_for(|| refused.load(Ordering::SeqCst)).await;
        assert!(!ready.load(Ordering::SeqCst));
        assert!(!running.is_finished());
        let _ = shutdown.send(true);
        tokio::time::timeout(Duration::from_secs(5), running)
            .await
            .unwrap()
            .unwrap();
        server.join().unwrap();
        assert!(captured.lock().unwrap()[0].path.contains("/poll"));
    }

    #[tokio::test]
    async fn a_response_post_that_never_answers_is_abandoned() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}/", listener.local_addr().unwrap());
        // Accepts every connection and reads the request, but never answers it.
        let held = thread::spawn(move || {
            let mut streams = Vec::new();
            for _ in 0..RESPONSE_ATTEMPTS {
                let (mut stream, _) = listener.accept().unwrap();
                read_request(&mut stream);
                streams.push(stream);
            }
            streams
        });
        let mut client = client(&base_url);
        client.post_timeout = Duration::from_millis(200);
        let outcome = tokio::time::timeout(
            Duration::from_secs(10),
            client.process_command(command(tools_list()), Instant::now()),
        )
        .await
        .expect("an unanswered response POST must not hold the command forever");
        assert!(matches!(outcome, Err(TunnelError::Transport(error)) if error.is_timeout()));
        drop(held.join().unwrap());
    }

    #[tokio::test]
    async fn diagnostics_record_poll_handle_and_response_without_leaking_secrets() {
        let mut cmd = command(json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {"name": "context", "arguments": {"action": "status", "secret_payload": "TOP_SECRET_VALUE"}}
        }));
        cmd["request_id"] = Value::from("req_sensitive_correlation_id_12345");
        cmd["shard_token"] = Value::from("shard_secret_token_98765");
        let cmd_body = json!({"commands": [cmd]}).to_string();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}/", listener.local_addr().unwrap());
        let response_posted = Arc::new(AtomicBool::new(false));
        let posted_flag = Arc::clone(&response_posted);
        let server = thread::spawn(move || {
            let mut polls = 0usize;
            for _ in 0..8 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let req = read_request(&mut stream);
                if req.path.contains("/response") {
                    posted_flag.store(true, Ordering::SeqCst);
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{{}}"
                    )
                    .unwrap();
                    break;
                }
                polls += 1;
                if polls == 1 {
                    write!(
                        stream,
                        "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                } else if polls == 2 {
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{cmd_body}",
                        cmd_body.len()
                    )
                    .unwrap();
                } else {
                    thread::sleep(Duration::from_millis(50));
                    write!(
                        stream,
                        "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                }
            }
        });
        let client = client(&base_url);
        let diagnostics = client.diagnostics.clone();
        diagnostics.record_started(client.instance_id);
        let (shutdown, receiver) = watch::channel(false);
        let ready = Arc::new(AtomicBool::new(false));
        let refused = Arc::new(AtomicBool::new(false));
        let running = {
            let (ready, refused) = (Arc::clone(&ready), Arc::clone(&refused));
            tokio::spawn(async move { client.run(receiver, ready, refused).await })
        };

        wait_for(|| response_posted.load(Ordering::SeqCst)).await;
        wait_for(|| {
            diagnostics.snapshot("running", 1234, None)["counters"]["responses_ok"]
                .as_u64()
                .unwrap_or(0)
                >= 1
        })
        .await;
        let _ = shutdown.send(true);
        tokio::time::timeout(Duration::from_secs(5), running)
            .await
            .unwrap()
            .unwrap();
        let _ = server.join();

        let snap = diagnostics.snapshot("running", 1234, None);
        let rendered = snap.to_string();
        assert!(!rendered.contains("test-api-key"));
        assert!(!rendered.contains("tunnel_0123456789abcdefghijklmnopqrstuv"));
        assert!(!rendered.contains("shard_secret_token_98765"));
        assert!(!rendered.contains("req_sensitive_correlation_id_12345"));
        assert!(!rendered.contains("TOP_SECRET_VALUE"));

        let counters = snap["counters"].as_object().unwrap();
        assert!(counters["polls_ok"].as_u64().unwrap() >= 2);
        assert_eq!(counters["polls_commands"].as_u64().unwrap(), 1);
        assert_eq!(counters["handle_tunnel_entered"].as_u64().unwrap(), 1);
        assert_eq!(counters["responses_ok"].as_u64().unwrap(), 1);

        let kinds: Vec<&str> = snap["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| event["kind"].as_str().unwrap())
            .collect();
        assert!(kinds.contains(&"started"));
        assert!(kinds.contains(&"poll_ready"));
        assert!(kinds.contains(&"poll_commands"));
        assert!(kinds.contains(&"command_received"));
        assert!(kinds.contains(&"handle_tunnel_enter"));
        assert!(kinds.contains(&"handle_tunnel_exit"));
        assert!(kinds.contains(&"response_posted"));
        let expected_ref = redacted_ref("req_sensitive_correlation_id_12345");
        assert!(
            snap["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|event| event["kind"] == "handle_tunnel_enter"
                    && event["request_ref"] == expected_ref
                    && event["rpc_method"] == "tools/call")
        );
    }

    #[test]
    fn diagnostics_ring_is_bounded_and_idle_polls_do_not_evict_events() {
        let diagnostics = TunnelDiagnostics::new();
        let id = Uuid::new_v4();
        diagnostics.record_started(id);
        let created_at = chrono::Utc::now() - chrono::TimeDelta::milliseconds(1_500);
        let created_at = created_at.to_rfc3339();
        let tool = || Some("tools/call".to_owned());
        diagnostics.record_command_received(id, "req-first", tool(), &created_at);
        for _ in 0..200 {
            diagnostics.record_poll_ok(id, 204, 0, Duration::from_millis(5), false);
        }
        let snap = diagnostics.snapshot("running", 0, None);
        assert_eq!(snap["counters"]["polls_ok"].as_u64().unwrap(), 200);
        assert_eq!(snap["events"].as_array().unwrap().len(), 2);
        let queued = snap["events"][1]["queued_ms"].as_i64().unwrap();
        assert!((1_500..10_000).contains(&queued), "{queued}");

        for i in 0..100 {
            diagnostics.record_command_received(id, &format!("req-{i}"), tool(), &created_at);
        }
        let bounded = diagnostics.snapshot("running", 0, None);
        assert_eq!(
            bounded["events"].as_array().unwrap().len(),
            DIAGNOSTICS_EVENT_LIMIT
        );
    }
}
