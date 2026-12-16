//! The root edition's MCP ingress: the loopback listener and the ChatGPT tunnel run in this daemon
//! from the settings it owns, and serve the Runtime host while one is active. The frontend changes
//! the settings only through the operations here, each of which commits before it applies and
//! answers with the committed state.

use crate::settings::{
    RemoteSettings, SettingsStore, TunnelSettings, valid_api_key, valid_tunnel_id,
};
use runtime::{
    McpFacade, McpHost, McpListener, OAuthServer, RemoteAccessConfig, TunnelClient,
    TunnelDiagnostics, TunnelRuntime,
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};

const LISTENER_FAILED: &str = "MCP_LISTENER_FAILED";
const RUNTIME_UNAVAILABLE: &str = "RUNTIME_UNAVAILABLE";
const TUNNEL_RUNTIME_FAILED: &str = "TUNNEL_RUNTIME_FAILED";

pub(crate) struct DaemonIngress<H> {
    settings: SettingsStore,
    port: u16,
    product_version: String,
    host: Option<H>,
    listener: Option<(McpListener, String)>,
    listener_failed: bool,
    tunnel: Option<(TunnelRuntime, TunnelSettings)>,
    tunnel_failed: bool,
    tunnel_diagnostics: TunnelDiagnostics,
    remote: Option<(Arc<OAuthServer>, RemoteAccessConfig)>,
    remote_failed: bool,
}

impl<H: McpHost + Clone + 'static> DaemonIngress<H> {
    pub(crate) fn new(settings: SettingsStore, port: u16) -> Self {
        Self {
            settings,
            port,
            product_version: env!("CARGO_PKG_VERSION").to_owned(),
            host: None,
            listener: None,
            listener_failed: false,
            tunnel: None,
            tunnel_failed: false,
            tunnel_diagnostics: TunnelDiagnostics::new(),
            remote: None,
            remote_failed: false,
        }
    }

    /// Serves [host], or nothing while it is none; both stop what served the previous host.
    pub(crate) fn attach(&mut self, host: Option<H>) {
        self.stop_listener();
        self.stop_tunnel();
        self.host = host;
        self.reconcile();
    }

    /// Brings the listener and the tunnel to the committed settings.
    pub(crate) fn reconcile(&mut self) {
        self.reconcile_remote();
        let mcp = self.settings.mcp().ok().filter(|settings| settings.enabled);
        self.reconcile_listener(mcp.map(|settings| settings.token));
        let tunnel = self.settings.tunnel().ok().flatten();
        self.reconcile_tunnel(tunnel.filter(|settings| settings.enabled));
    }

    pub(crate) fn mcp_settings(&mut self) -> Value {
        match self.settings.mcp() {
            Ok(settings) => self.mcp_status(settings.enabled),
            Err(_) => failure("IO_ERROR"),
        }
    }

    pub(crate) fn mcp_set_enabled(&mut self, enabled: bool) -> Value {
        let Ok(mut settings) = self.settings.mcp() else {
            return failure("IO_ERROR");
        };
        if settings.enabled != enabled {
            settings.enabled = enabled;
            if self.settings.commit_mcp(&settings).is_err() {
                return failure("IO_ERROR");
            }
        }
        self.reconcile_listener(enabled.then(|| settings.token.clone()));
        self.mcp_status(enabled)
    }

    pub(crate) fn mcp_rotate(&mut self) -> Value {
        let Ok(mut settings) = self.settings.mcp() else {
            return failure("IO_ERROR");
        };
        let Ok(token) = crate::settings::new_token() else {
            return failure("IO_ERROR");
        };
        settings.token = token;
        if self.settings.commit_mcp(&settings).is_err() {
            return failure("IO_ERROR");
        }
        self.reconcile_listener(settings.enabled.then(|| settings.token.clone()));
        self.mcp_status(settings.enabled)
    }

    pub(crate) fn mcp_reveal(&self) -> Value {
        match self.settings.mcp() {
            Ok(settings) => json!({"schema_version": 1, "token": settings.token}),
            Err(_) => failure("IO_ERROR"),
        }
    }

    pub(crate) fn tunnel_settings(&mut self) -> Value {
        match self.settings.tunnel() {
            Ok(settings) => self.tunnel_status(settings),
            Err(_) => failure("IO_ERROR"),
        }
    }

    /// Checks the credentials against the control plane before anything is committed.
    pub(crate) fn tunnel_configure(&mut self, tunnel_id: &str, api_key: &str) -> Value {
        if !valid_tunnel_id(tunnel_id) || !valid_api_key(api_key) {
            return failure("INVALID_CONFIG");
        }
        match runtime::validate_tunnel_credentials(tunnel_id, api_key, &self.product_version) {
            "valid" => {}
            "invalid_tunnel" => return failure("TUNNEL_NOT_FOUND"),
            "invalid_key" => return failure("API_KEY_INVALID"),
            _ => return failure("OPENAI_UNAVAILABLE"),
        }
        let enabled = match self.settings.tunnel() {
            Ok(current) => current.is_some_and(|settings| settings.enabled),
            Err(_) => return failure("IO_ERROR"),
        };
        let settings = TunnelSettings::new(tunnel_id.to_owned(), api_key.to_owned(), enabled);
        if self.settings.commit_tunnel(&settings).is_err() {
            return failure("IO_ERROR");
        }
        self.reconcile_tunnel(enabled.then(|| settings.clone()));
        self.tunnel_status(Some(settings))
    }

    pub(crate) fn tunnel_set_enabled(&mut self, enabled: bool) -> Value {
        let mut settings = match self.settings.tunnel() {
            Ok(Some(settings)) => settings,
            Ok(None) => return failure("NOT_CONFIGURED"),
            Err(_) => return failure("IO_ERROR"),
        };
        if settings.enabled != enabled {
            settings.enabled = enabled;
            if self.settings.commit_tunnel(&settings).is_err() {
                return failure("IO_ERROR");
            }
        }
        self.reconcile_tunnel(enabled.then(|| settings.clone()));
        self.tunnel_status(Some(settings))
    }

    pub(crate) fn tunnel_clear(&mut self) -> Value {
        self.stop_tunnel();
        if self.settings.clear_tunnel().is_err() {
            return failure("IO_ERROR");
        }
        self.tunnel_status(None)
    }

    fn mcp_status(&self, enabled: bool) -> Value {
        let running = self
            .listener
            .as_ref()
            .is_some_and(|(listener, _)| listener.state() == "running");
        let reason = if !enabled || running {
            None
        } else if self.host.is_none() {
            Some(RUNTIME_UNAVAILABLE)
        } else if self.listener_failed || self.listener.is_some() {
            Some(LISTENER_FAILED)
        } else {
            None
        };
        let state = match (reason, running) {
            (Some(_), _) => "failed",
            (None, true) => "running",
            (None, false) => "stopped",
        };
        let mut status = json!({
            "schema_version": 1,
            "enabled": enabled,
            "listener": state,
            "endpoint": format!("http://127.0.0.1:{}/mcp", self.port),
            "protocol_version": runtime::MCP_PROTOCOL_VERSION,
        });
        if let Some(reason) = reason {
            status["reason"] = Value::from(reason);
        }
        status
    }

    fn tunnel_status(&mut self, settings: Option<TunnelSettings>) -> Value {
        let observed_call = self
            .tunnel
            .as_ref()
            .map(|(tunnel, _)| tunnel.last_call_epoch_ms())
            .filter(|value| *value > 0);
        // The running tunnel knows only calls since it started, so the first one is kept.
        let settings = match (settings, observed_call) {
            (Some(mut current), Some(call)) if current.first_call_epoch_ms.is_none() => {
                current.first_call_epoch_ms = Some(call);
                if self.settings.commit_tunnel(&current).is_err() {
                    current.first_call_epoch_ms = None;
                }
                Some(current)
            }
            (settings, _) => settings,
        };
        let enabled = settings.as_ref().is_some_and(|settings| settings.enabled);
        let native = self.tunnel.as_ref().map(|(tunnel, _)| tunnel.state());
        let reason = if !enabled {
            None
        } else if self.host.is_none() {
            Some(RUNTIME_UNAVAILABLE)
        } else if self.tunnel_failed || native == Some("failed") {
            Some(TUNNEL_RUNTIME_FAILED)
        } else {
            None
        };
        let state = match (enabled, reason, native) {
            (false, _, _) => "stopped",
            (true, Some(_), _) => "failed",
            (true, None, Some("running")) => "running",
            (true, None, _) => "connecting",
        };
        let mut status = json!({
            "schema_version": 1,
            "configured": settings.is_some(),
            "enabled": enabled,
            "state": state,
            "protocol_version": runtime::MCP_PROTOCOL_VERSION,
        });
        if let Some(settings) = &settings {
            status["tunnel_id"] = Value::from(settings.tunnel_id.clone());
        }
        if let Some(reason) = reason {
            status["reason"] = Value::from(reason);
        }
        if let Some(call) = observed_call.or(settings.and_then(|value| value.first_call_epoch_ms)) {
            status["last_call_epoch_ms"] = Value::from(call);
        }
        // Only a tunnel that is enabled but not running has a failure worth naming.
        if matches!(state, "connecting" | "failed")
            && let Some(error) = self
                .tunnel
                .as_ref()
                .and_then(|(tunnel, _)| tunnel.last_error())
        {
            status["last_error"] = Value::from(error);
        }
        status
    }

    fn reconcile_listener(&mut self, token: Option<String>) {
        let (Some(token), Some(host)) = (token, self.host.clone()) else {
            self.stop_listener();
            return;
        };
        if let Some((listener, current)) = &mut self.listener {
            if listener.state() == "running" {
                if *current != token {
                    if listener.set_token(token.clone()).is_ok() {
                        *current = token;
                    } else {
                        // A listener still holding the replaced token must not keep serving.
                        self.stop_listener();
                        self.listener_failed = true;
                    }
                }
                return;
            }
            self.stop_listener();
        }
        let started = McpFacade::new(host, self.product_version.clone())
            .and_then(|facade| McpListener::start(self.port, token.clone(), facade));
        match started {
            Ok(listener) => {
                self.listener = Some((listener, token));
                self.listener_failed = false;
                self.apply_remote();
            }
            Err(_) => self.listener_failed = true,
        }
    }

    /// Builds the authorization server of the committed remote access settings, keeping the
    /// running one while its address and PIN are unchanged.
    fn reconcile_remote(&mut self) {
        let settings = match self.settings.remote() {
            Ok(settings) => settings.filter(|settings| settings.enabled),
            Err(_) => {
                self.remote = None;
                self.remote_failed = true;
                self.apply_remote();
                return;
            }
        };
        self.remote_failed = false;
        match settings {
            None => self.remote = None,
            Some(settings) => {
                let config = settings.config();
                if self
                    .remote
                    .as_ref()
                    .is_none_or(|(_, running)| *running != config)
                {
                    let records = self.settings.remote_records(config.clone());
                    match OAuthServer::new(config.clone(), settings.records, Arc::new(records)) {
                        Ok(server) => self.remote = Some((Arc::new(server), config)),
                        Err(_) => {
                            self.remote = None;
                            self.remote_failed = true;
                        }
                    }
                }
            }
        }
        self.apply_remote();
    }

    fn apply_remote(&mut self) {
        let remote = self.remote.as_ref().map(|(server, _)| Arc::clone(server));
        if let Some((listener, _)) = &self.listener
            && listener.set_remote(remote).is_err()
        {
            // A listener that cannot drop a replaced configuration must not keep serving it.
            self.stop_listener();
            self.listener_failed = true;
        }
    }

    pub(crate) fn remote_settings(&mut self) -> Value {
        match self.settings.remote() {
            Ok(settings) => self.remote_status(settings),
            Err(_) => failure("IO_ERROR"),
        }
    }

    /// Commits the address, and the PIN when one is given; a first configuration needs both and
    /// turns remote access on. A new address revokes every approval, whose tokens named the old one.
    pub(crate) fn remote_configure(&mut self, public_url: &str, pin: Option<&str>) -> Value {
        let Some(origin) = runtime::normalize_public_origin(public_url) else {
            return failure("INVALID_URL");
        };
        if pin.is_some_and(|pin| !runtime::valid_pin(pin)) {
            return failure("INVALID_PIN");
        }
        let current = match self.settings.remote() {
            Ok(current) => current,
            Err(_) => return failure("IO_ERROR"),
        };
        let settings = match (current, pin) {
            (Some(mut current), pin) => {
                if current.public_origin != origin {
                    current.public_origin = origin;
                    current.records = runtime::OAuthRecords::default();
                }
                if let Some(pin) = pin {
                    current.pin_salt = runtime::random_token();
                    current.pin_hash = runtime::hash_pin(current.pin_salt.as_bytes(), pin);
                }
                current
            }
            (None, Some(pin)) => {
                let salt = runtime::random_token();
                let hash = runtime::hash_pin(salt.as_bytes(), pin);
                let mut created = RemoteSettings::new(origin, salt, hash);
                created.enabled = true;
                created
            }
            (None, None) => return failure("PIN_REQUIRED"),
        };
        if self.settings.commit_remote(&settings).is_err() {
            return failure("IO_ERROR");
        }
        self.reconcile_remote();
        self.remote_status(Some(settings))
    }

    pub(crate) fn remote_set_enabled(&mut self, enabled: bool) -> Value {
        let mut settings = match self.settings.remote() {
            Ok(Some(settings)) => settings,
            Ok(None) => return failure("NOT_CONFIGURED"),
            Err(_) => return failure("IO_ERROR"),
        };
        if settings.enabled != enabled {
            settings.enabled = enabled;
            if self.settings.commit_remote(&settings).is_err() {
                return failure("IO_ERROR");
            }
        }
        self.reconcile_remote();
        self.remote_status(Some(settings))
    }

    /// Revokes one approved client and every token it holds.
    pub(crate) fn remote_revoke(&mut self, client_id: &str) -> Value {
        if let Some((server, _)) = &self.remote {
            if server.revoke_client(client_id).is_err() {
                return failure("IO_ERROR");
            }
        } else {
            let mut settings = match self.settings.remote() {
                Ok(Some(settings)) => settings,
                Ok(None) => return failure("NOT_CONFIGURED"),
                Err(_) => return failure("IO_ERROR"),
            };
            if runtime::remove_client(&mut settings.records, client_id)
                && self.settings.commit_remote(&settings).is_err()
            {
                return failure("IO_ERROR");
            }
        }
        self.remote_settings()
    }

    pub(crate) fn remote_clear(&mut self) -> Value {
        if self.settings.clear_remote().is_err() {
            return failure("IO_ERROR");
        }
        self.reconcile_remote();
        self.remote_status(None)
    }

    fn remote_status(&self, settings: Option<RemoteSettings>) -> Value {
        let Some(settings) = settings else {
            return json!({"schema_version": 1, "configured": false, "enabled": false, "state": "off", "clients": []});
        };
        let listener_running = self
            .listener
            .as_ref()
            .is_some_and(|(listener, _)| listener.state() == "running");
        let local_mcp_enabled = self.settings.mcp().is_ok_and(|mcp| mcp.enabled);
        let running = self
            .remote
            .as_ref()
            .filter(|(_, config)| *config == settings.config());
        let state = if !settings.enabled {
            "off"
        } else if self.remote_failed {
            "failed"
        } else if !local_mcp_enabled {
            "local_mcp_off"
        } else if !listener_running || running.is_none() {
            "failed"
        } else {
            "running"
        };
        let clients = match running {
            Some((server, _)) => server.clients(),
            None => runtime::client_summaries(&settings.records, &HashMap::new()),
        };
        json!({
            "schema_version": 1,
            "configured": true,
            "enabled": settings.enabled,
            "state": state,
            "public_origin": settings.public_origin,
            "endpoint": format!("{}/mcp", settings.public_origin),
            "tunnel_target": format!("http://127.0.0.1:{}", self.port),
            "clients": clients,
        })
    }

    fn reconcile_tunnel(&mut self, settings: Option<TunnelSettings>) {
        let (Some(settings), Some(host)) = (settings, self.host.clone()) else {
            self.stop_tunnel();
            return;
        };
        if self.tunnel.as_ref().is_some_and(|(tunnel, running)| {
            running.tunnel_id == settings.tunnel_id
                && running.api_key == settings.api_key
                && tunnel.state() != "failed"
        }) {
            return;
        }
        self.stop_tunnel();
        let started = McpFacade::new(host, self.product_version.clone())
            .map_err(|_| ())
            .and_then(|facade| {
                TunnelClient::new(
                    facade,
                    &settings.tunnel_id,
                    &settings.api_key,
                    &self.product_version,
                )
                .map_err(|_| ())
            })
            .and_then(|client| {
                TunnelRuntime::start_with_diagnostics(client, self.tunnel_diagnostics.clone())
                    .map_err(|_| ())
            });
        match started {
            Ok(tunnel) => self.tunnel = Some((tunnel, settings)),
            Err(()) => self.tunnel_failed = true,
        }
    }

    fn stop_listener(&mut self) {
        if let Some((listener, _)) = self.listener.take() {
            listener.stop();
        }
        self.listener_failed = false;
    }

    pub(crate) fn tunnel_diagnostics(&self) -> Value {
        match &self.tunnel {
            Some((tunnel, _)) => tunnel.diagnostics_snapshot(),
            None => self.tunnel_diagnostics.snapshot(
                if self.tunnel_failed { "failed" } else { "stopped" },
                0,
                None,
            ),
        }
    }

    fn stop_tunnel(&mut self) {
        if let Some((tunnel, _)) = self.tunnel.take() {
            tunnel.stop();
        }
        self.tunnel_failed = false;
    }
}

impl<H> Drop for DaemonIngress<H> {
    fn drop(&mut self) {
        if let Some((listener, _)) = self.listener.take() {
            listener.stop();
        }
        if let Some((tunnel, _)) = self.tunnel.take() {
            tunnel.stop();
        }
    }
}

fn failure(code: &str) -> Value {
    json!({"schema_version": 1, "error": code})
}

#[cfg(test)]
mod tests {
    use super::DaemonIngress;
    use crate::settings::SettingsStore;
    use domain::DomainError;
    use runtime::{McpArtifactReply, McpHost, PortFuture};
    use serde_json::{Value, json};
    use std::{
        collections::HashMap,
        io::{Read, Write},
        net::TcpStream,
    };

    #[derive(Clone)]
    struct Host;

    impl McpHost for Host {
        fn submit<'a>(&'a self, envelope: Vec<u8>) -> PortFuture<'a, Result<Vec<u8>, DomainError>> {
            Box::pin(async move {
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
            Box::pin(async { Err(DomainError::invalid("no artifacts")) })
        }
    }

    const HOST: &str = "pad.example.xyz";
    const REDIRECT: &str = "https://client.example.com/cb";
    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    struct Response {
        status: u16,
        headers: HashMap<String, String>,
        body: String,
    }

    fn send(
        port: u16,
        method: &str,
        target: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Response {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let mut head =
            format!("{method} {target} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n");
        for (name, value) in headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body.as_bytes()).unwrap();
        let mut raw = String::new();
        stream.read_to_string(&mut raw).unwrap();
        let (head, body) = raw.split_once("\r\n\r\n").unwrap();
        let mut lines = head.lines();
        let status = lines
            .next()
            .unwrap()
            .split(' ')
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let headers = lines
            .filter_map(|line| line.split_once(": "))
            .map(|(name, value)| (name.to_ascii_lowercase(), value.to_owned()))
            .collect();
        Response {
            status,
            headers,
            body: body.to_owned(),
        }
    }

    fn query(location: &str, name: &str) -> String {
        location
            .split_once('?')
            .unwrap()
            .1
            .split('&')
            .find_map(|pair| pair.strip_prefix(&format!("{name}=")))
            .unwrap()
            .to_owned()
    }

    fn mcp_call(port: u16, token: &str) -> Response {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "task_control", "arguments": {"action": "list", "input": {}},
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {},
            },
        }})
        .to_string();
        send(
            port,
            "POST",
            "/mcp",
            &[
                ("Authorization", &format!("Bearer {token}")),
                ("Content-Type", "application/json"),
                ("Accept", "application/json, text/event-stream"),
                ("MCP-Protocol-Version", "2026-07-28"),
                ("Mcp-Method", "tools/call"),
                ("Mcp-Name", "task_control"),
            ],
            &body,
        )
    }

    #[test]
    fn an_agent_approved_with_the_pin_reaches_mcp_through_the_public_origin() {
        let base = std::env::temp_dir().join(format!("droidbridge-remote-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut ingress = DaemonIngress::new(SettingsStore::new(base.clone()), port);
        ingress.attach(Some(Host));
        assert_eq!(ingress.mcp_set_enabled(true)["listener"], "running");

        assert_eq!(
            ingress.remote_configure("https://pad.example.xyz/", None)["error"],
            "PIN_REQUIRED"
        );
        assert_eq!(
            ingress.remote_configure("http://pad.example.xyz", Some("246813"))["error"],
            "INVALID_URL"
        );
        let configured = ingress.remote_configure("https://pad.example.xyz/", Some("246813"));
        assert_eq!(configured["state"], "running", "{configured}");
        assert_eq!(configured["endpoint"], "https://pad.example.xyz/mcp");

        let registered = send(
            port,
            "POST",
            "/oauth/register",
            &[("Content-Type", "application/json")],
            &json!({"redirect_uris": [REDIRECT], "client_name": "Gemini"}).to_string(),
        );
        assert_eq!(registered.status, 201, "{}", registered.body);
        let client_id = serde_json::from_str::<Value>(&registered.body).unwrap()["client_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let page = send(
            port,
            "GET",
            &format!(
                "/oauth/authorize?response_type=code&client_id={client_id}&redirect_uri=https%3A%2F%2Fclient.example.com%2Fcb&state=xyz&code_challenge={CHALLENGE}&code_challenge_method=S256"
            ),
            &[],
            "",
        );
        assert_eq!(page.status, 200);
        let marker = "name=request value=\"";
        let start = page.body.find(marker).unwrap() + marker.len();
        let request = &page.body[start..start + page.body[start..].find('"').unwrap()];
        let approved = send(
            port,
            "POST",
            "/oauth/authorize",
            &[("Content-Type", "application/x-www-form-urlencoded")],
            &format!("request={request}&pin=246813&decision=allow"),
        );
        assert_eq!(approved.status, 302, "{}", approved.body);
        let code = query(&approved.headers["location"], "code");
        let issued = send(
            port,
            "POST",
            "/oauth/token",
            &[("Content-Type", "application/x-www-form-urlencoded")],
            &format!(
                "grant_type=authorization_code&code={code}&client_id={client_id}&redirect_uri=https%3A%2F%2Fclient.example.com%2Fcb&code_verifier={VERIFIER}"
            ),
        );
        assert_eq!(issued.status, 200, "{}", issued.body);
        let access = serde_json::from_str::<Value>(&issued.body).unwrap()["access_token"]
            .as_str()
            .unwrap()
            .to_owned();
        let served = mcp_call(port, &access);
        assert_eq!(served.status, 200, "{}", served.body);
        assert!(served.body.contains("\"tasks\":[]"));

        let settings = ingress.remote_settings();
        assert_eq!(settings["clients"][0]["client_name"], "Gemini");
        assert!(settings["clients"][0]["last_used_ms"].is_u64());
        // A restart keeps the approval: a fresh ingress reads it back.
        drop(ingress);
        let mut ingress = DaemonIngress::new(SettingsStore::new(base.clone()), port);
        ingress.attach(Some(Host));
        assert_eq!(mcp_call(port, &access).status, 200);

        let revoked = ingress.remote_revoke(&client_id);
        assert_eq!(revoked["clients"], json!([]), "{revoked}");
        assert_eq!(mcp_call(port, &access).status, 401);

        assert_eq!(ingress.remote_set_enabled(false)["state"], "off");
        assert_eq!(mcp_call(port, &access).status, 403);
        assert_eq!(ingress.remote_clear()["configured"], false);
        drop(ingress);
        std::fs::remove_dir_all(base).unwrap();
    }
}
