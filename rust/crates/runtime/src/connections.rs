//! The three ways an agent reaches this phone: Local MCP, the ChatGPT tunnel and remote access. Both
//! editions run them from here: the settings, the loopback listener Local MCP and remote access
//! share, and the tunnel. An interface changes them only through [AgentConnections::handle], where
//! each operation commits before it applies and answers with the committed state.

use crate::{
    ActivityLog, CloudflaredHost, McpFacade, McpHost, McpListener, Pause, RemoteAccessManager,
    RemoteStore, RemoteTransport, StopChoice, StopControls, TunnelKeySeal,
    activity_log::ActivityPage,
    connection_settings::{
        ConnectionSettings, McpSettings, TunnelSettings, valid_api_key, valid_tunnel_id,
    },
    tunnel::{TunnelClient, TunnelDiagnostics, TunnelRuntime, validate_tunnel_credentials},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    net::{Ipv4Addr, TcpListener},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
};

const LISTENER_FAILED: &str = "MCP_LISTENER_FAILED";
/// Turned off, although the setting that says so could not be written.
const SETTING_NOT_SAVED: &str = "SETTING_NOT_SAVED";
const RUNTIME_UNAVAILABLE: &str = "RUNTIME_UNAVAILABLE";
const TUNNEL_RUNTIME_FAILED: &str = "TUNNEL_RUNTIME_FAILED";
const CREDENTIALS_UNAVAILABLE: &str = "CREDENTIALS_UNAVAILABLE";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentConnection {
    Local,
    Tunnel,
    Remote,
}

impl AgentConnection {
    pub const ALL: [Self; 3] = [Self::Local, Self::Tunnel, Self::Remote];
}

/// What one edition gives its connections.
pub struct ConnectionsConfig {
    pub base: PathBuf,
    /// The one the listener takes until the user chooses another.
    pub port: u16,
    pub product_version: String,
    pub tunnel_key_seal: Option<Arc<dyn TunnelKeySeal>>,
    pub tsnet_binary: Option<PathBuf>,
    pub cloudflared: Option<CloudflaredHost>,
}

pub struct AgentConnections<H> {
    activity: Arc<ActivityLog>,
    stop_controls: StopControls,
    state: Arc<Mutex<State<H>>>,
}

/// The operation after which the Runtime's host calls [crate::stop_choice_changed].
pub const STOP_CONTROLS_SET: &str = "stop_controls_set";

/// The operation after which the Runtime's host calls [crate::end_all_work], if the answer says
/// `paused`.
pub const PAUSE_SET: &str = "pause_set";

/// What an enabled connection reports while the user has paused all of them.
const PAUSED: &str = "paused";

/// The host that serves a connection, or why none does when the reason is worth telling.
enum Service<H> {
    Served(H),
    Withheld(Option<&'static str>),
}

/// The default network as the platform last named it.
#[derive(Clone, Debug, Eq, PartialEq)]
enum DefaultNetwork {
    /// Nothing watches it here, so a connection is tried regardless.
    Unwatched,
    Lost,
    Is(String),
}

struct State<H> {
    activity: Arc<ActivityLog>,
    settings: ConnectionSettings,
    default_port: u16,
    product_version: String,
    service: [Service<H>; 3],
    /// Turned off by the user although the setting could not be written, until they turn it on again.
    off: [bool; 3],
    pause: Pause,
    network: DefaultNetwork,
    listener: Option<(McpListener, Option<String>)>,
    tunnel: Option<(TunnelRuntime, TunnelSettings)>,
    tunnel_failure: Option<&'static str>,
    /// Counts the credentials committed or cleared, so an answer about earlier ones is known.
    tunnel_revision: u64,
    tunnel_diagnostics: TunnelDiagnostics,
    remote: RemoteAccessManager,
}

impl<H: McpHost + Clone + 'static> AgentConnections<H> {
    /// Serves nothing yet.
    pub fn new(config: ConnectionsConfig) -> Self {
        let mut remote = RemoteAccessManager::new(RemoteStore::new(config.base.clone()));
        remote.set_tsnet_binary(config.tsnet_binary);
        remote.set_cloudflared(config.cloudflared);
        let activity = Arc::new(ActivityLog::new(&config.base));
        Self {
            stop_controls: StopControls::new(&config.base),
            activity: Arc::clone(&activity),
            state: Arc::new(Mutex::new(State {
                activity,
                pause: Pause::new(&config.base),
                settings: ConnectionSettings::new(config.base, config.tunnel_key_seal),
                default_port: config.port,
                product_version: config.product_version,
                service: [const { Service::Withheld(None) }; 3],
                off: [false; 3],
                network: DefaultNetwork::Unwatched,
                listener: None,
                tunnel: None,
                tunnel_failure: None,
                tunnel_revision: 0,
                tunnel_diagnostics: TunnelDiagnostics::new(),
                remote,
            })),
        }
    }

    /// Serves every enabled connection from [host], or none while there is no host; both stop what
    /// served the previous one.
    pub fn attach(&self, host: Option<H>) {
        let mut state = self.state();
        state.service = [const { Service::Withheld(Some(RUNTIME_UNAVAILABLE)) }; 3];
        state.stop_listener();
        state.stop_tunnel();
        state.remote.suspend();
        if let Some(host) = host {
            state.service = std::array::from_fn(|_| Service::Served(host.clone()));
            state.reconcile(&self.state);
        }
    }

    /// Serves one connection from [host] while it is enabled, now or later.
    pub fn serve(&self, connection: AgentConnection, host: H) {
        let mut state = self.state();
        state.service[connection as usize] = Service::Served(host);
        state.reconcile(&self.state);
    }

    /// Stops one connection and leaves its setting; an enabled one then reports [reason].
    pub fn withhold(&self, connection: AgentConnection, reason: Option<&'static str>) {
        self.state().withhold(connection, reason);
    }

    /// Whether the user has the connection on and has not paused.
    pub fn is_wanted(&self, connection: AgentConnection) -> bool {
        let state = self.state();
        state.is_enabled(connection) && !state.off[connection as usize] && !state.pause.is_on()
    }

    /// Whether the connection runs, or waits for something it will run on.
    pub fn is_held(&self, connection: AgentConnection) -> bool {
        self.state().is_held(connection)
    }

    /// A new default network gets a new tunnel: connections pooled on the previous one would wait
    /// out a poll timeout before the tunnel moved over. [name] is none while there is no network.
    pub fn default_network(&self, name: Option<String>) {
        let mut state = self.state();
        let next = name.map_or(DefaultNetwork::Lost, DefaultNetwork::Is);
        if state.network == next {
            return;
        }
        let known = state.network != DefaultNetwork::Unwatched;
        state.network = next;
        if known || state.network == DefaultNetwork::Lost {
            state.stop_tunnel();
        }
        state.reconcile_tunnel();
    }

    /// The DNS servers of the default network, for the Tailscale helper, which cannot ask Android.
    pub fn update_dns(&self, servers: Vec<String>) {
        self.state().remote.update_tsnet_dns(servers);
    }

    pub fn tunnel_diagnostics(&self) -> Value {
        self.state().tunnel_diagnostics()
    }

    /// Removes what a reset of the Runtime data takes from here: remote access with everything it
    /// stored, and what agents did.
    pub fn clear_for_reset(&self) -> Value {
        // Neither failure keeps the other from being removed.
        let remote = self.state().remote_clear();
        let activity = self.activity_clear();
        if activity.get("error").is_some() {
            return activity;
        }
        remote
    }

    /// Stops every connection, or serves the enabled ones again.
    fn pause_set(&self, paused: bool) -> Value {
        let mut state = self.state();
        if state.pause.write(paused).is_err() {
            return failure("IO_ERROR");
        }
        if paused {
            state.stop_listener();
            state.stop_tunnel();
            state.remote.suspend();
        } else {
            state.reconcile(&self.state);
        }
        pause_reply(paused)
    }

    /// What the user stops an agent on the main screen with.
    pub fn stop_choice(&self) -> StopChoice {
        self.stop_controls.choice()
    }

    fn stop_controls(&self) -> Value {
        stop_reply(self.stop_choice())
    }

    fn stop_controls_set(&self, choice: StopChoice) -> Value {
        self.stop_controls
            .write(choice)
            .map_or_else(|_| failure("IO_ERROR"), |()| stop_reply(choice))
    }

    fn activity(&self, asked: &ActivityPage) -> Value {
        match self.activity.page(asked) {
            Ok(recorded) => {
                let mut reply = json!(recorded);
                reply["schema_version"] = 1.into();
                reply
            }
            Err(_) => failure("IO_ERROR"),
        }
    }

    fn activity_entry(&self, id: &str) -> Value {
        match self.activity.entry(id) {
            Ok(Some(entry)) => json!({ "schema_version": 1, "entry": entry }),
            Ok(None) => failure("NOT_FOUND"),
            Err(_) => failure("IO_ERROR"),
        }
    }

    fn activity_clear(&self) -> Value {
        match self.activity.clear() {
            Ok(()) => self.activity(&ActivityPage::default()),
            Err(_) => failure("IO_ERROR"),
        }
    }

    /// Runs one operation of the interface, or answers none for a name that is not one of these.
    pub fn handle(&self, operation: &str, payload: &Value) -> Option<Value> {
        let flag = |name: &str| payload.get(name).and_then(Value::as_bool);
        let text = |name: &str| payload.get(name).and_then(Value::as_str);
        let answered = match operation {
            "mcp_settings" => Some(self.state().mcp_settings()),
            "mcp_set_enabled" => {
                flag("enabled").map(|enabled| self.state().mcp_set_enabled(enabled))
            }
            "mcp_set_port" => payload
                .get("port")
                .and_then(Value::as_u64)
                .map(|port| self.state().mcp_set_port(&self.state, port)),
            "mcp_rotate_token" => Some(self.state().mcp_rotate()),
            "mcp_reveal_token" => Some(self.state().mcp_reveal()),
            "tunnel_settings" => Some(self.state().tunnel_settings()),
            "tunnel_configure" => text("tunnel_id")
                .zip(text("api_key"))
                .map(|(tunnel_id, api_key)| self.tunnel_configure(tunnel_id, api_key)),
            "tunnel_set_enabled" => {
                flag("enabled").map(|enabled| self.state().tunnel_set_enabled(enabled))
            }
            "tunnel_clear" => Some(self.state().tunnel_clear()),
            "remote_settings" => Some(self.state().remote_settings()),
            "remote_log" => {
                Some(json!({"schema_version": 1, "lines": self.state().remote.start_log()}))
            }
            "remote_configure" => Some(self.state().remote_configure(&self.state, payload)),
            "remote_pair" => Some(self.state().remote_pair()),
            "remote_set_enabled" => {
                flag("enabled").map(|enabled| self.state().remote_set_enabled(&self.state, enabled))
            }
            "remote_revoke" => {
                text("client_id").map(|client_id| self.state().remote_revoke(client_id))
            }
            "remote_rename" => text("client_id")
                .zip(text("name"))
                .map(|(client_id, name)| self.state().remote_rename(client_id, name)),
            "remote_clear" => Some(self.state().remote_clear()),
            "activity" => ActivityPage::deserialize(payload)
                .ok()
                .map(|asked| self.activity(&asked)),
            "activity_entry" => text("id").map(|id| self.activity_entry(id)),
            "activity_clear" => Some(self.activity_clear()),
            "pause" => Some(pause_reply(self.state().pause.is_on())),
            PAUSE_SET => flag("paused").map(|paused| self.pause_set(paused)),
            "stop_controls" => Some(self.stop_controls()),
            STOP_CONTROLS_SET => {
                flag("button")
                    .zip(flag("volume_keys"))
                    .map(|(button, volume_keys)| {
                        self.stop_controls_set(StopChoice {
                            button,
                            volume_keys,
                        })
                    })
            }
            _ => return None,
        };
        Some(answered.unwrap_or_else(|| failure("INVALID_PAYLOAD")))
    }

    /// Checks the credentials against the control plane before anything is committed, and without
    /// keeping the other connections waiting for its answer.
    fn tunnel_configure(&self, tunnel_id: &str, api_key: &str) -> Value {
        if !valid_tunnel_id(tunnel_id) || !valid_api_key(api_key) {
            return failure("INVALID_CONFIG");
        }
        let (product_version, revision) = {
            let state = self.state();
            (state.product_version.clone(), state.tunnel_revision)
        };
        match validate_tunnel_credentials(tunnel_id, api_key, &product_version) {
            "valid" => self.state().tunnel_set(tunnel_id, api_key, revision),
            "invalid_tunnel" => failure("TUNNEL_NOT_FOUND"),
            "invalid_key" => failure("API_KEY_INVALID"),
            _ => failure("OPENAI_UNAVAILABLE"),
        }
    }

    fn state(&self) -> MutexGuard<'_, State<H>> {
        lock(&self.state)
    }
}

fn lock<H>(state: &Mutex<State<H>>) -> MutexGuard<'_, State<H>> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<H: McpHost + Clone + 'static> State<H> {
    fn host(&self, connection: AgentConnection) -> Option<&H> {
        match &self.service[connection as usize] {
            Service::Served(host) if !self.off[connection as usize] && !self.pause.is_on() => {
                Some(host)
            }
            Service::Served(_) | Service::Withheld(_) => None,
        }
    }

    fn serves(&self, connection: AgentConnection) -> bool {
        self.host(connection).is_some()
    }

    /// Why an enabled connection is not served, when that is worth telling.
    fn withheld_reason(&self, connection: AgentConnection) -> Option<&'static str> {
        if self.off[connection as usize] {
            return Some(SETTING_NOT_SAVED);
        }
        match self.service[connection as usize] {
            Service::Served(_) => None,
            Service::Withheld(reason) => reason,
        }
    }

    fn is_enabled(&self, connection: AgentConnection) -> bool {
        match connection {
            AgentConnection::Local => self.settings.mcp().is_ok_and(|settings| settings.enabled),
            AgentConnection::Tunnel => self
                .settings
                .tunnel()
                .is_ok_and(|settings| settings.is_some_and(|settings| settings.enabled)),
            AgentConnection::Remote => self.remote.is_enabled(),
        }
    }

    fn is_held(&self, connection: AgentConnection) -> bool {
        match connection {
            AgentConnection::Local => self.local_running(),
            AgentConnection::Tunnel => self.serves(connection) && self.is_enabled(connection),
            // A transport that ended starts again by itself, and the listener with it.
            AgentConnection::Remote => {
                self.serves(connection)
                    && self.is_enabled(connection)
                    && (self.listener.is_some() || self.remote.has_transport_program())
            }
        }
    }

    fn withhold(&mut self, connection: AgentConnection, reason: Option<&'static str>) {
        self.service[connection as usize] = Service::Withheld(reason);
        self.stop(connection);
    }

    /// Turns a connection off without its setting, or back on.
    fn switch(&mut self, connection: AgentConnection, on: bool) {
        self.off[connection as usize] = !on;
        if !on {
            self.stop(connection);
        }
    }

    fn stop(&mut self, connection: AgentConnection) {
        match connection {
            AgentConnection::Local => self.reconcile_listener(),
            AgentConnection::Tunnel => self.stop_tunnel(),
            AgentConnection::Remote => {
                self.remote.suspend();
                self.reconcile_listener();
            }
        }
    }

    /// Brings every served connection to its committed settings.
    fn reconcile(&mut self, shared: &Arc<Mutex<Self>>) {
        self.reconcile_remote(shared);
        self.reconcile_tunnel();
    }

    fn reconcile_remote(&mut self, shared: &Arc<Mutex<Self>>) {
        if !self.serves(AgentConnection::Remote) {
            self.reconcile_listener();
            return;
        }
        self.remote.reconcile();
        self.reconcile_listener();
        let Some(port) = self.port() else {
            self.remote.suspend();
            return;
        };
        let shared: Weak<Mutex<Self>> = Arc::downgrade(shared);
        self.remote.reconcile_transport(
            port,
            // Runs on the helper's own thread, which never holds this lock.
            Arc::new(move || {
                if let Some(shared) = shared.upgrade() {
                    let mut state = lock(&shared);
                    if state.serves(AgentConnection::Remote) {
                        state.reconcile_remote(&shared);
                    }
                }
            }),
        );
    }

    fn mcp_settings(&self) -> Value {
        match self.settings.mcp() {
            Ok(settings) => self.mcp_status(&settings),
            Err(_) => failure("IO_ERROR"),
        }
    }

    fn mcp_set_enabled(&mut self, enabled: bool) -> Value {
        let Ok(mut settings) = self.settings.mcp() else {
            return failure("IO_ERROR");
        };
        if settings.enabled != enabled {
            settings.enabled = enabled;
            if self.settings.commit_mcp(&settings).is_err() {
                if !enabled {
                    self.switch(AgentConnection::Local, false);
                }
                return failure("IO_ERROR");
            }
        }
        self.switch(AgentConnection::Local, true);
        self.reconcile_listener();
        self.mcp_status(&settings)
    }

    /// Where the listener is or will be, for Local MCP and for remote access behind it; none while
    /// that cannot be read.
    fn port(&self) -> Option<u16> {
        match &self.listener {
            Some((listener, _)) => Some(listener.port()),
            None => Some(self.chosen_port(&self.settings.mcp().ok()?)),
        }
    }

    fn chosen_port(&self, settings: &McpSettings) -> u16 {
        settings.port.unwrap_or(self.default_port)
    }

    /// Moves the listener, unless another program holds [port], and starts every connection anew so
    /// that none keeps the old one.
    fn mcp_set_port(&mut self, shared: &Arc<Mutex<Self>>, port: u64) -> Value {
        // Those below are the system's.
        let Some(port) = u16::try_from(port).ok().filter(|port| *port >= 1_024) else {
            return failure("INVALID_PORT");
        };
        let Ok(mut settings) = self.settings.mcp() else {
            return failure("IO_ERROR");
        };
        if port != self.chosen_port(&settings) {
            if TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_err() {
                return failure("PORT_IN_USE");
            }
            settings.port = (port != self.default_port).then_some(port);
            if self.settings.commit_mcp(&settings).is_err() {
                return failure("IO_ERROR");
            }
            self.stop_listener();
            self.stop_tunnel();
            self.remote.suspend();
            self.reconcile(shared);
        }
        self.mcp_status(&settings)
    }

    fn mcp_rotate(&mut self) -> Value {
        let Ok(mut settings) = self.settings.mcp() else {
            return failure("IO_ERROR");
        };
        settings.token = crate::random_token();
        if self.settings.commit_mcp(&settings).is_err() {
            return failure("IO_ERROR");
        }
        self.reconcile_listener();
        self.mcp_status(&settings)
    }

    fn mcp_reveal(&self) -> Value {
        match self.settings.mcp() {
            Ok(settings) => json!({"schema_version": 1, "token": settings.token}),
            Err(_) => failure("IO_ERROR"),
        }
    }

    fn local_running(&self) -> bool {
        self.listener
            .as_ref()
            .is_some_and(|(listener, _)| listener.local_state() == "running")
    }

    fn mcp_status(&self, settings: &McpSettings) -> Value {
        let enabled = settings.enabled;
        let running = enabled && self.local_running();
        let paused = enabled && self.pause.is_on();
        let reason = if !enabled || running || paused {
            None
        } else if self.serves(AgentConnection::Local) {
            Some(LISTENER_FAILED)
        } else {
            self.withheld_reason(AgentConnection::Local)
        };
        let state = match (reason, running) {
            (Some(_), _) => "failed",
            (None, true) => "running",
            (None, false) if paused => PAUSED,
            (None, false) => "stopped",
        };
        let mut status = json!({
            "schema_version": 1,
            "enabled": enabled,
            "listener": state,
            "endpoint": format!("http://127.0.0.1:{}/mcp", self.chosen_port(settings)),
            "protocol_version": crate::MCP_PROTOCOL_VERSION,
        });
        if let Some(reason) = reason {
            status["reason"] = Value::from(reason);
        }
        if running
            && let Some(call) = self
                .listener
                .as_ref()
                .and_then(|(listener, _)| listener.last_local_call_ms())
        {
            status["last_call_epoch_ms"] = Value::from(call);
        }
        status
    }

    fn tunnel_settings(&self) -> Value {
        match self.settings.tunnel() {
            Ok(settings) => self.tunnel_status(settings),
            Err(_) => failure("IO_ERROR"),
        }
    }

    /// Commits credentials found valid, unless others were committed or cleared since [revision].
    fn tunnel_set(&mut self, tunnel_id: &str, api_key: &str, revision: u64) -> Value {
        if self.tunnel_revision != revision {
            return self.tunnel_settings();
        }
        let Ok(current) = self.settings.tunnel() else {
            return failure("IO_ERROR");
        };
        let off = self.off[AgentConnection::Tunnel as usize];
        let enabled = current.is_some_and(|settings| settings.enabled) && !off;
        let Ok(settings) = self.settings.set_tunnel(tunnel_id, api_key, enabled) else {
            return failure("IO_ERROR");
        };
        self.tunnel_revision += 1;
        self.switch(AgentConnection::Tunnel, true);
        self.reconcile_tunnel();
        self.tunnel_status(Some(settings))
    }

    fn tunnel_set_enabled(&mut self, enabled: bool) -> Value {
        // Stopped before the settings are read, because it commits the first call to them.
        if !enabled {
            self.stop_tunnel();
        }
        let mut settings = match self.settings.tunnel() {
            Ok(Some(settings)) => settings,
            Ok(None) => return failure("NOT_CONFIGURED"),
            Err(_) => return failure("IO_ERROR"),
        };
        if settings.enabled != enabled {
            settings.enabled = enabled;
            if self.settings.commit_tunnel(&settings).is_err() {
                if !enabled {
                    self.switch(AgentConnection::Tunnel, false);
                }
                return failure("IO_ERROR");
            }
        }
        self.switch(AgentConnection::Tunnel, true);
        self.reconcile_tunnel();
        self.tunnel_status(Some(settings))
    }

    fn tunnel_clear(&mut self) -> Value {
        self.tunnel_revision += 1;
        self.stop_tunnel();
        if self.settings.clear_tunnel().is_err() {
            return failure("IO_ERROR");
        }
        self.tunnel_status(None)
    }

    fn tunnel_status(&self, settings: Option<TunnelSettings>) -> Value {
        let observed_call = self.observed_call();
        let settings = settings.map(|settings| self.keep_first_call(settings, observed_call));
        let enabled = settings.as_ref().is_some_and(|settings| settings.enabled);
        let native = self.tunnel.as_ref().map(|(tunnel, _)| tunnel.state());
        let paused = enabled && self.pause.is_on();
        let reason = if !enabled || paused {
            None
        } else if !self.serves(AgentConnection::Tunnel) {
            self.withheld_reason(AgentConnection::Tunnel)
        } else if native == Some("failed") {
            Some(TUNNEL_RUNTIME_FAILED)
        } else {
            self.tunnel_failure
        };
        let state = match (enabled, reason, native) {
            (false, _, _) => "stopped",
            _ if paused => PAUSED,
            (true, Some(_), _) => "failed",
            (true, None, Some("running")) => "running",
            (true, None, _) => "connecting",
        };
        let mut status = json!({
            "schema_version": 1,
            "configured": settings.is_some(),
            "enabled": enabled,
            "state": state,
            "protocol_version": crate::MCP_PROTOCOL_VERSION,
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

    /// Keeps the loopback HTTP listener alive while either Local MCP or remote access is served.
    fn reconcile_listener(&mut self) {
        let token = self
            .settings
            .mcp()
            .ok()
            .filter(|settings| settings.enabled && self.serves(AgentConnection::Local))
            .map(|settings| settings.token);
        let remote_host = self
            .host(AgentConnection::Remote)
            .filter(|_| self.remote.is_enabled());
        let remote = self
            .remote
            .active_server()
            .filter(|_| remote_host.is_some());
        let local_host = self
            .host(AgentConnection::Local)
            .filter(|_| token.is_some());
        let Some(host) = local_host.or(remote_host).cloned() else {
            self.stop_listener();
            return;
        };
        if let Some((listener, current)) = &mut self.listener {
            if listener
                .set_token(token.clone())
                .and_then(|()| listener.set_remote(remote.clone()))
                .is_ok()
            {
                *current = token;
                return;
            }
            // A listener still holding a replaced token or remote config must not keep serving.
            self.stop_listener();
            return;
        }
        let started = McpFacade::new(host, self.product_version.clone())
            .map(|facade| facade.with_activity(Arc::clone(&self.activity)))
            .and_then(|facade| {
                let port = self.chosen_port(&self.settings.mcp()?);
                McpListener::start(port, token.clone(), facade)
            })
            .and_then(|listener| match listener.set_remote(remote) {
                Ok(()) => Ok(listener),
                Err(error) => {
                    listener.stop();
                    Err(error)
                }
            });
        self.listener = started.ok().map(|listener| (listener, token));
    }

    fn remote_settings(&self) -> Value {
        let mut settings = self
            .remote
            .settings_json(self.listener.is_some(), self.port());
        if settings["enabled"] == true && self.pause.is_on() {
            settings["state"] = PAUSED.into();
        }
        settings
    }

    /// Commits the transport and what it needs; a first configuration turns remote access on.
    /// Pairing codes are issued on demand by [Self::remote_pair].
    fn remote_configure(&mut self, shared: &Arc<Mutex<Self>>, payload: &Value) -> Value {
        let text = |name: &str| payload.get(name).and_then(Value::as_str).unwrap_or("");
        let Some(transport) = RemoteTransport::from_wire(text("transport")) else {
            return failure("INVALID_TRANSPORT");
        };
        match self.remote.configure(
            transport,
            text("public_url"),
            text("token"),
            text("device_name"),
        ) {
            Ok(_) => {
                self.switch(AgentConnection::Remote, true);
                self.reconcile_remote(shared);
                self.remote_settings()
            }
            Err(code) => failure(code),
        }
    }

    /// Issues an ephemeral 6-digit pairing code on the running OAuthServer in place.
    fn remote_pair(&mut self) -> Value {
        if self.pause.is_on() {
            return failure("NOT_RUNNING");
        }
        match self.remote.start_pairing() {
            Ok((settings, session)) => self.remote.pairing_reply_json(
                settings,
                self.listener.is_some(),
                self.port(),
                &session,
            ),
            Err(code) => failure(code),
        }
    }

    fn remote_set_enabled(&mut self, shared: &Arc<Mutex<Self>>, enabled: bool) -> Value {
        match self.remote.set_enabled(enabled) {
            Ok(_) => {
                self.switch(AgentConnection::Remote, true);
                self.reconcile_remote(shared);
                self.remote_settings()
            }
            Err(code) => {
                if !enabled {
                    self.switch(AgentConnection::Remote, false);
                }
                failure(code)
            }
        }
    }

    /// Revokes one approved client and every token it holds.
    fn remote_revoke(&mut self, client_id: &str) -> Value {
        match self.remote.revoke(client_id) {
            Ok(_) => self.remote_settings(),
            Err(code) => failure(code),
        }
    }

    fn remote_rename(&mut self, client_id: &str, name: &str) -> Value {
        match self.remote.rename(client_id, name) {
            Ok(_) => self.remote_settings(),
            Err(code) => failure(code),
        }
    }

    fn remote_clear(&mut self) -> Value {
        let cleared = self.remote.clear();
        // A partly failed clear has already stopped what it removed.
        self.reconcile_listener();
        match cleared {
            Ok(()) => self.remote_settings(),
            Err(code) => failure(code),
        }
    }

    fn reconcile_tunnel(&mut self) {
        let settings = self.settings.tunnel().ok().flatten().filter(|settings| {
            settings.enabled
                && self.serves(AgentConnection::Tunnel)
                && self.network != DefaultNetwork::Lost
        });
        let host = self.host(AgentConnection::Tunnel).cloned();
        let (Some(settings), Some(host)) = (settings, host) else {
            self.stop_tunnel();
            return;
        };
        if self.tunnel.as_ref().is_some_and(|(tunnel, running)| {
            running.same_tunnel(&settings) && tunnel.state() != "failed"
        }) {
            return;
        }
        self.stop_tunnel();
        let Ok(api_key) = self.settings.api_key(&settings) else {
            self.tunnel_failure = Some(CREDENTIALS_UNAVAILABLE);
            return;
        };
        let started = McpFacade::new(host, self.product_version.clone())
            .map(|facade| facade.with_activity(Arc::clone(&self.activity)))
            .ok()
            .and_then(|facade| {
                TunnelClient::new(facade, &settings.tunnel_id, &api_key, &self.product_version).ok()
            })
            .and_then(|client| TunnelRuntime::start(client, self.tunnel_diagnostics.clone()).ok());
        match started {
            Some(tunnel) => self.tunnel = Some((tunnel, settings)),
            None => self.tunnel_failure = Some(TUNNEL_RUNTIME_FAILED),
        }
    }

    fn tunnel_diagnostics(&self) -> Value {
        match &self.tunnel {
            Some((tunnel, _)) => tunnel.diagnostics_snapshot(),
            None => self.tunnel_diagnostics.snapshot(
                if self.tunnel_failure.is_some() {
                    "failed"
                } else {
                    "stopped"
                },
                0,
                None,
            ),
        }
    }
}

impl<H> State<H> {
    fn stop_listener(&mut self) {
        if let Some((listener, _)) = self.listener.take() {
            listener.stop();
        }
    }

    fn observed_call(&self) -> Option<i64> {
        self.tunnel
            .as_ref()
            .map(|(tunnel, _)| tunnel.last_call_epoch_ms())
            .filter(|value| *value > 0)
    }

    /// A tunnel knows only calls since it started, so the first one is committed.
    fn keep_first_call(&self, settings: TunnelSettings, observed: Option<i64>) -> TunnelSettings {
        if settings.first_call_epoch_ms.is_some() || observed.is_none() {
            return settings;
        }
        let mut called = settings.clone();
        called.first_call_epoch_ms = observed;
        match self.settings.commit_tunnel(&called) {
            Ok(()) => called,
            Err(_) => settings,
        }
    }

    fn stop_tunnel(&mut self) {
        // The settings may already hold other credentials, whose first call this was not.
        if let (Some(observed), Some((_, running)), Ok(Some(settings))) =
            (self.observed_call(), &self.tunnel, self.settings.tunnel())
            && running.same_tunnel(&settings)
        {
            self.keep_first_call(settings, Some(observed));
        }
        if let Some((tunnel, _)) = self.tunnel.take() {
            tunnel.stop();
        }
        self.tunnel_failure = None;
    }
}

impl<H> Drop for State<H> {
    fn drop(&mut self) {
        self.stop_listener();
        self.stop_tunnel();
    }
}

fn pause_reply(paused: bool) -> Value {
    json!({"schema_version": 1, "paused": paused})
}

fn stop_reply(choice: StopChoice) -> Value {
    json!({
        "schema_version": 1,
        "button": choice.button,
        "volume_keys": choice.volume_keys,
    })
}

fn failure(code: &str) -> Value {
    json!({"schema_version": 1, "error": code})
}

#[cfg(test)]
mod tests {
    use super::{AgentConnection, AgentConnections, ConnectionsConfig};
    use crate::{McpArtifactReply, McpHost, PortFuture, SealedApiKey, TunnelKeySeal};
    use domain::DomainError;
    use serde_json::{Value, json};
    use std::{
        collections::HashMap,
        io::{Read, Write},
        net::TcpStream,
        path::{Path, PathBuf},
        sync::Arc,
    };

    #[derive(Clone)]
    struct Host;

    impl McpHost for Host {
        fn submit<'a>(&'a self, envelope: Vec<u8>) -> PortFuture<'a, Result<Vec<u8>, DomainError>> {
            Box::pin(async move {
                let request: Value = serde_json::from_slice(&envelope).unwrap();
                let result = match request["payload"]["tool"].as_str() {
                    Some("command") => json!({
                        "state": "failed", "failure_code": "EXECUTION_FAILED", "exit_code": 3,
                        "requested_run_as": "root", "actual_run_as": "root",
                        "execution_class": "magisk", "duration_ms": 12, "stdout": "secret",
                        "stdout_truncated": false, "stderr_truncated": false,
                    }),
                    _ => json!({"tasks": []}),
                };
                Ok(serde_json::to_vec(&json!({
                    "protocol_version": 1,
                    "request_id": request["request_id"],
                    "outcome": "success",
                    "result": result,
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

    impl AgentConnections<Host> {
        fn run(&self, operation: &str, payload: Value) -> Value {
            self.handle(operation, &payload).unwrap()
        }
    }

    fn serving_nothing(
        base: &Path,
        port: u16,
        tunnel_key_seal: Option<Arc<dyn TunnelKeySeal>>,
    ) -> AgentConnections<Host> {
        AgentConnections::new(ConnectionsConfig {
            base: base.to_path_buf(),
            port,
            product_version: "0.0.0".to_owned(),
            tunnel_key_seal,
            tsnet_binary: None,
            cloudflared: None,
        })
    }

    fn external(public_url: &str) -> Value {
        json!({"transport": "external", "public_url": public_url})
    }

    fn fresh(label: &str) -> (PathBuf, u16) {
        let base = std::env::temp_dir().join(format!("droidbridge-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        (base, port)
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
        let mut head = format!("{method} {target} HTTP/1.1\r\nConnection: close\r\n");
        if !headers.iter().any(|(name, _)| *name == "Host") {
            head.push_str(&format!("Host: {HOST}\r\n"));
        }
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
        mcp_call_at(port, HOST, token)
    }

    fn mcp_call_at(port: u16, host: &str, token: &str) -> Response {
        let list = json!({"action": "list", "input": {}});
        mcp_tool_call(port, host, token, "task_control", list)
    }

    fn mcp_tool_call(port: u16, host: &str, token: &str, tool: &str, call: Value) -> Response {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": tool, "arguments": call,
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
                ("Host", host),
                ("Authorization", &format!("Bearer {token}")),
                ("Content-Type", "application/json"),
                ("Accept", "application/json, text/event-stream"),
                ("MCP-Protocol-Version", "2026-07-28"),
                ("Mcp-Method", "tools/call"),
                ("Mcp-Name", tool),
            ],
            &body,
        )
    }

    #[test]
    fn an_agent_approved_with_the_pin_reaches_mcp_through_the_public_origin() {
        let (base, port) = fresh("remote");
        let connections = serving_nothing(&base, port, None);
        connections.attach(Some(Host));
        assert_eq!(
            connections.run("mcp_set_enabled", json!({"enabled": true}))["listener"],
            "running"
        );

        assert_eq!(
            connections.run("remote_configure", external("http://pad.example.xyz"))["error"],
            "INVALID_URL"
        );
        let configured = connections.run("remote_configure", external("https://pad.example.xyz/"));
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
        let paired = connections.run("remote_pair", json!({}));
        let pairing_code = paired["pairing_code"].as_str().unwrap();
        let approved = send(
            port,
            "POST",
            "/oauth/authorize",
            &[("Content-Type", "application/x-www-form-urlencoded")],
            &format!("request={request}&pin={pairing_code}&decision=allow"),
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

        let settings = connections.run("remote_settings", json!({}));
        assert_eq!(settings["clients"][0]["client_name"], "Gemini");
        assert!(settings["clients"][0]["last_used_ms"].is_u64());
        // A restart keeps the approval: a fresh ingress reads it back.
        drop(connections);
        let connections = serving_nothing(&base, port, None);
        connections.attach(Some(Host));
        assert_eq!(mcp_call(port, &access).status, 200);

        let renamed = connections.run(
            "remote_rename",
            json!({"client_id": client_id, "name": "My Gemini"}),
        );
        assert_eq!(renamed["clients"][0]["client_name"], "My Gemini");
        assert_eq!(mcp_call(port, &access).status, 200);
        let activity = connections.run("activity", json!({}));
        assert_eq!(activity["entries"].as_array().unwrap().len(), 3);
        assert_eq!(activity["entries"][0]["agent"], "My Gemini");
        assert_eq!(activity["entries"][2]["agent"], "Gemini");
        assert_eq!(activity["entries"][0]["operation"], "task_control.list");
        assert_eq!(activity["entries"][0]["outcome"], "completed");
        assert_eq!(
            connections.run("activity_clear", json!({}))["entries"],
            json!([])
        );

        let revoked = connections.run("remote_revoke", json!({"client_id": client_id}));
        assert_eq!(revoked["clients"], json!([]), "{revoked}");
        assert_eq!(mcp_call(port, &access).status, 401);

        assert_eq!(
            connections.run("remote_set_enabled", json!({"enabled": false}))["state"],
            "off"
        );
        assert_eq!(mcp_call(port, &access).status, 403);
        assert_eq!(
            connections.run("remote_clear", json!({}))["configured"],
            false
        );
        drop(connections);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn remote_access_runs_with_local_mcp_disabled_and_stops_listener_when_both_off() {
        let (base, port) = fresh("remote-only");
        let connections = serving_nothing(&base, port, None);
        connections.attach(Some(Host));

        assert_eq!(connections.run("mcp_settings", json!({}))["enabled"], false);
        assert_eq!(
            connections.run("mcp_settings", json!({}))["listener"],
            "stopped"
        );

        let configured = connections.run("remote_configure", external("https://pad.example.xyz/"));
        assert_eq!(configured["state"], "running", "{configured}");
        assert_eq!(
            connections.run("mcp_settings", json!({}))["listener"],
            "stopped"
        );

        let discovery = send(
            port,
            "GET",
            "/.well-known/oauth-protected-resource",
            &[],
            "",
        );
        assert_eq!(discovery.status, 200, "{}", discovery.body);

        // Turning remote off when local MCP is also off closes the loopback socket.
        assert_eq!(
            connections.run("remote_set_enabled", json!({"enabled": false}))["state"],
            "off"
        );
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());

        drop(connections);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_command_that_failed_is_told_with_its_text_and_exit_code_but_not_its_output() {
        let (base, port) = fresh("activity-command");
        let connections = serving_nothing(&base, port, None);
        connections.run("mcp_set_enabled", json!({"enabled": true}));
        connections.serve(AgentConnection::Local, Host);
        let token = connections.run("mcp_reveal_token", json!({}))["token"].clone();
        let served = mcp_tool_call(
            port,
            &format!("127.0.0.1:{port}"),
            token.as_str().unwrap(),
            "command",
            json!({"action": "run", "input": {"command": "ls /none\nexit 3", "run_as": "root"}}),
        );
        assert_eq!(served.status, 200, "{}", served.body);

        let listed = connections.run("activity", json!({}))["entries"][0].clone();
        assert_eq!(listed["subject"], "ls /none exit 3");
        assert_eq!(listed["outcome"], "failed");
        let read = connections.run("activity_entry", json!({"id": listed["id"]}));
        assert_eq!(read["entry"]["subject"], "ls /none\nexit 3");
        assert_eq!(
            read["entry"]["command"],
            json!({"run_as": "root", "exit_code": 3, "timed_out": false, "duration_ms": 12})
        );
        assert!(!read.to_string().contains("secret"));
        assert_eq!(
            connections.run("activity_entry", json!({"id": "other"}))["error"],
            "NOT_FOUND"
        );
        drop(connections);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_pause_stops_every_connection_until_the_user_goes_on_and_keeps_their_switches() {
        let (base, port) = fresh("pause");
        let connections = serving_nothing(&base, port, None);
        connections.attach(Some(Host));
        connections.run("mcp_set_enabled", json!({"enabled": true}));
        connections.run("remote_configure", external("https://pad.example.xyz"));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());

        let reply = connections.run("pause_set", json!({"paused": true}));
        assert_eq!(reply, json!({"schema_version": 1, "paused": true}));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
        drop(connections);

        // It outlives a restart, and what is turned on meanwhile waits with the others.
        let connections = serving_nothing(&base, port, None);
        connections.attach(Some(Host));
        write_owner_only(
            &base.join("tunnel.json"),
            &json!({
                "schema_version": 1, "enabled": false, "api_key": "sk-test",
                "tunnel_id": format!("tunnel_{}", "a".repeat(32)),
            })
            .to_string(),
        );
        connections.run("tunnel_set_enabled", json!({"enabled": true}));
        connections.run("mcp_rotate_token", json!({}));
        let local = connections.run("mcp_settings", json!({}));
        assert_eq!(local["enabled"], true);
        assert_eq!(local["listener"], "paused");
        assert_eq!(local["reason"], Value::Null);
        for operation in ["tunnel_settings", "remote_settings"] {
            let settings = connections.run(operation, json!({}));
            assert_eq!(settings["enabled"], true, "{settings}");
            assert_eq!(settings["state"], "paused", "{settings}");
        }
        assert_eq!(
            connections.run("remote_pair", json!({}))["error"],
            "NOT_RUNNING"
        );
        for connection in AgentConnection::ALL {
            assert!(!connections.is_held(connection) && !connections.is_wanted(connection));
        }
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());

        connections.run("tunnel_set_enabled", json!({"enabled": false}));
        connections.run("pause_set", json!({"paused": false}));
        assert_eq!(connections.run("pause", json!({}))["paused"], false);
        assert_eq!(
            connections.run("mcp_settings", json!({}))["listener"],
            "running"
        );
        assert_eq!(
            connections.run("remote_settings", json!({}))["state"],
            "running"
        );
        assert_eq!(
            connections.run("tunnel_settings", json!({}))["state"],
            "stopped"
        );

        // A choice that cannot be read keeps agents out until it is made again.
        std::fs::write(base.join("pause.json"), "{").unwrap();
        assert_eq!(connections.run("pause", json!({}))["paused"], true);
        connections.run("pause_set", json!({"paused": false}));
        assert_eq!(connections.run("pause", json!({}))["paused"], false);
        drop(connections);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn local_mcp_serves_its_token_until_it_is_rotated_or_withheld() {
        let (base, port) = fresh("local");
        let connections = serving_nothing(&base, port, None);
        let token = |connections: &AgentConnections<Host>| {
            connections.run("mcp_reveal_token", json!({}))["token"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let local = |token: &str| mcp_call_at(port, &format!("127.0.0.1:{port}"), token).status;

        // A connection nothing serves yet only keeps its setting.
        let enabled = connections.run("mcp_set_enabled", json!({"enabled": true}));
        assert_eq!(enabled["enabled"], true);
        assert_eq!(enabled["listener"], "stopped");
        assert!(!enabled.to_string().contains(&token(&connections)));
        assert!(!connections.is_held(AgentConnection::Local));

        connections.serve(AgentConnection::Local, Host);
        let running = connections.run("mcp_settings", json!({}));
        assert_eq!(running["listener"], "running", "{running}");
        assert_eq!(running["last_call_epoch_ms"], Value::Null);
        let first = token(&connections);
        assert_eq!(local(&first), 200);
        assert!(connections.run("mcp_settings", json!({}))["last_call_epoch_ms"].is_u64());

        connections.run("mcp_rotate_token", json!({}));
        let second = token(&connections);
        assert_ne!(first, second);
        assert_eq!(local(&first), 401);
        assert_eq!(local(&second), 200);

        connections.withhold(AgentConnection::Local, Some("FGS_START_REJECTED"));
        let withheld = connections.run("mcp_settings", json!({}));
        assert_eq!(withheld["enabled"], true);
        assert_eq!(withheld["listener"], "failed");
        assert_eq!(withheld["reason"], "FGS_START_REJECTED");
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());

        connections.attach(None);
        let unavailable = connections.run("mcp_settings", json!({}));
        assert_eq!(unavailable["reason"], "RUNTIME_UNAVAILABLE");
        drop(connections);

        // A port somebody else holds is a failure of the listener.
        let occupied = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
        let connections = serving_nothing(&base, port, None);
        connections.serve(AgentConnection::Local, Host);
        let failed = connections.run("mcp_settings", json!({}));
        assert_eq!(failed["reason"], "MCP_LISTENER_FAILED");
        assert!(!connections.is_held(AgentConnection::Local));
        drop(occupied);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn the_listener_moves_to_the_port_the_user_chose() {
        let (base, port) = fresh("port");
        let (other, chosen) = fresh("port-chosen");
        std::fs::remove_dir_all(other).unwrap();
        let connections = serving_nothing(&base, port, None);
        connections.attach(Some(Host));
        connections.run("mcp_set_enabled", json!({"enabled": true}));
        connections.run("remote_configure", external("https://pad.example.xyz/"));
        let token = connections.run("mcp_reveal_token", json!({}))["token"]
            .as_str()
            .unwrap()
            .to_owned();
        let local = |port: u16| mcp_call_at(port, &format!("127.0.0.1:{port}"), &token).status;
        let set = |port: Value| connections.run("mcp_set_port", json!({ "port": port }));

        for refused in [json!(0), json!(80), json!(65_536)] {
            assert_eq!(set(refused)["error"], "INVALID_PORT");
        }
        assert_eq!(set(json!("8765"))["error"], "INVALID_PAYLOAD");
        let occupied = std::net::TcpListener::bind(("127.0.0.1", chosen)).unwrap();
        assert_eq!(set(json!(chosen))["error"], "PORT_IN_USE");
        assert_eq!(local(port), 200);
        drop(occupied);

        let moved = set(json!(chosen));
        assert_eq!(moved["listener"], "running", "{moved}");
        assert_eq!(moved["endpoint"], format!("http://127.0.0.1:{chosen}/mcp"));
        assert_eq!(local(chosen), 200);
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
        let remote = connections.run("remote_settings", json!({}));
        assert_eq!(remote["state"], "running", "{remote}");
        assert_eq!(
            remote["tunnel_target"],
            format!("http://127.0.0.1:{chosen}")
        );
        connections.run("mcp_rotate_token", json!({}));

        // While the choice cannot be read, remote access stays where it is, or does not start.
        let file = std::fs::read(base.join("mcp.json")).unwrap();
        std::fs::write(base.join("mcp.json"), "{").unwrap();
        connections.run("remote_set_enabled", json!({"enabled": true}));
        let remote = connections.run("remote_settings", json!({}));
        assert_eq!(remote["state"], "running", "{remote}");
        connections.withhold(AgentConnection::Remote, None);
        connections.serve(AgentConnection::Remote, Host);
        let remote = connections.run("remote_settings", json!({}));
        assert_eq!(remote["state"], "failed", "{remote}");
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
        std::fs::write(base.join("mcp.json"), file).unwrap();
        drop(connections);

        // It outlasts a restart, and the edition's own port leaves nothing in the file.
        let connections = serving_nothing(&base, port, None);
        connections.attach(Some(Host));
        let kept = connections.run("mcp_settings", json!({}));
        assert_eq!(kept["endpoint"], format!("http://127.0.0.1:{chosen}/mcp"));
        connections.run("mcp_set_port", json!({ "port": port }));
        let file = std::fs::read_to_string(base.join("mcp.json")).unwrap();
        assert!(!file.contains("port"), "{file}");
        drop(connections);
        std::fs::remove_dir_all(base).unwrap();
    }

    struct LostKey;

    impl TunnelKeySeal for LostKey {
        fn seal(&self, _: &str, _: &str) -> Result<SealedApiKey, DomainError> {
            Err(DomainError::invalid("no keystore"))
        }

        fn open(&self, _: &str, _: &SealedApiKey) -> Result<String, DomainError> {
            Err(DomainError::invalid("no keystore"))
        }

        fn forget(&self) -> Result<(), DomainError> {
            Ok(())
        }
    }

    #[test]
    fn a_tunnel_follows_the_default_network_and_remembers_its_first_call() {
        let (base, port) = fresh("tunnel");
        let tunnel_id = format!("tunnel_{}", "a1".repeat(16));
        let file = json!({
            "schema_version": 1, "enabled": true, "tunnel_id": tunnel_id,
            "api_key": "sk-test", "first_call_epoch_ms": 5,
        });
        write_owner_only(&base.join("tunnel.json"), &file.to_string());
        let connections = serving_nothing(&base, port, None);
        let state = |connections: &AgentConnections<Host>| {
            connections.run("tunnel_settings", json!({}))["state"].clone()
        };
        let instance = |connections: &AgentConnections<Host>| {
            let state = connections.state.lock().unwrap();
            state
                .tunnel
                .as_ref()
                .map(|(tunnel, _)| tunnel.diagnostics_snapshot()["instance_id_prefix"].clone())
        };

        // Without a network the tunnel waits; a network starts it and another one replaces it.
        connections.default_network(None);
        connections.serve(AgentConnection::Tunnel, Host);
        assert_eq!(state(&connections), "connecting");
        assert!(connections.is_held(AgentConnection::Tunnel));
        assert!(instance(&connections).is_none());
        connections.default_network(Some("1".to_owned()));
        let first = instance(&connections).unwrap();
        connections.default_network(Some("1".to_owned()));
        assert_eq!(instance(&connections).as_ref(), Some(&first));
        connections.default_network(Some("2".to_owned()));
        assert_ne!(instance(&connections).as_ref(), Some(&first));
        // Another port starts every connection anew.
        let second = instance(&connections).unwrap();
        let (other, chosen) = fresh("tunnel-port");
        std::fs::remove_dir_all(other).unwrap();
        connections.run("mcp_set_port", json!({ "port": chosen }));
        assert_ne!(instance(&connections).unwrap(), second);
        connections.default_network(None);
        assert!(instance(&connections).is_none());

        let settings = connections.run("tunnel_settings", json!({}));
        assert_eq!(settings["last_call_epoch_ms"], 5);
        let refused = json!({"tunnel_id": "tunnel_short", "api_key": "sk-test"});
        let refused = connections.run("tunnel_configure", refused);
        assert_eq!(refused["error"], "INVALID_CONFIG");

        // A disabled tunnel stays off whatever the network does.
        assert_eq!(
            connections.run("tunnel_set_enabled", json!({"enabled": false}))["state"],
            "stopped"
        );
        connections.default_network(Some("3".to_owned()));
        assert!(instance(&connections).is_none());
        assert!(!connections.is_held(AgentConnection::Tunnel));
        assert_eq!(
            connections.run("tunnel_clear", json!({}))["configured"],
            false
        );
        assert_eq!(
            connections.run("tunnel_set_enabled", json!({"enabled": true}))["error"],
            "NOT_CONFIGURED"
        );
        drop(connections);

        let sealed = json!({
            "schema_version": 1, "enabled": true, "tunnel_id": tunnel_id,
            "ciphertext": "c", "iv": "i",
        });
        write_owner_only(&base.join("tunnel.json"), &sealed.to_string());
        let connections = serving_nothing(&base, port, Some(Arc::new(LostKey)));
        connections.serve(AgentConnection::Tunnel, Host);
        let failed = connections.run("tunnel_settings", json!({}));
        assert_eq!(failed["reason"], "CREDENTIALS_UNAVAILABLE", "{failed}");
        drop(connections);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_withheld_remote_keeps_its_setting_and_unknown_operations_are_not_answered() {
        let (base, port) = fresh("remote-withheld");
        let connections = serving_nothing(&base, port, None);
        connections.serve(AgentConnection::Remote, Host);
        let configured = connections.run("remote_configure", external("https://pad.example.xyz"));
        assert_eq!(configured["state"], "running", "{configured}");
        assert!(connections.is_held(AgentConnection::Remote));
        connections.withhold(AgentConnection::Remote, None);
        assert!(connections.is_wanted(AgentConnection::Remote));
        assert!(!connections.is_held(AgentConnection::Remote));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
        connections.serve(AgentConnection::Remote, Host);
        assert!(connections.is_held(AgentConnection::Remote));

        assert_eq!(
            connections.run("remote_rename", json!({"client_id": "c"}))["error"],
            "INVALID_PAYLOAD"
        );
        assert!(connections.handle("submit", &json!({})).is_none());
        drop(connections);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn the_ways_to_stop_an_agent_are_both_on_until_the_user_turns_one_off() {
        let (base, port) = fresh("stop-controls");
        let connections = serving_nothing(&base, port, None);
        let both = json!({"schema_version": 1, "button": true, "volume_keys": true});
        assert_eq!(connections.run("stop_controls", json!({})), both);
        let keys = json!({"schema_version": 1, "button": false, "volume_keys": true});
        for reply in [
            connections.run(
                "stop_controls_set",
                json!({"button": false, "volume_keys": true}),
            ),
            connections.run("stop_controls", json!({})),
        ] {
            assert_eq!(reply, keys);
        }
        assert_eq!(
            connections.run("stop_controls_set", json!({"button": true}))["error"],
            "INVALID_PAYLOAD"
        );

        std::fs::write(base.join("stop_controls.json"), "{").unwrap();
        assert_eq!(connections.run("stop_controls", json!({})), both);
        let unwritten = base.join(".stop_controls.json.tmp");
        std::fs::create_dir(&unwritten).unwrap();
        let off = json!({"button": false, "volume_keys": false});
        assert_eq!(
            connections.run("stop_controls_set", off)["error"],
            "IO_ERROR"
        );
        assert_eq!(connections.run("stop_controls", json!({})), both);
    }

    #[test]
    fn a_first_call_outlives_its_tunnel_but_not_its_credentials() {
        let (base, port) = fresh("tunnel-call");
        let tunnel_id = format!("tunnel_{}", "a1".repeat(16));
        let file = json!({
            "schema_version": 1, "enabled": true, "tunnel_id": tunnel_id, "api_key": "sk-test",
        });
        write_owner_only(&base.join("tunnel.json"), &file.to_string());
        let connections = serving_nothing(&base, port, None);
        connections.default_network(Some("1".to_owned()));
        connections.serve(AgentConnection::Tunnel, Host);
        let called = |at: i64| {
            let state = connections.state.lock().unwrap();
            state.tunnel.as_ref().unwrap().0.record_call(at);
        };
        let last_call =
            || connections.run("tunnel_settings", json!({}))["last_call_epoch_ms"].clone();
        assert_eq!(last_call(), Value::Null);

        // Nobody read the state between the call and the change of network.
        called(7);
        connections.default_network(Some("2".to_owned()));
        assert_eq!(last_call(), 7);
        connections.run("tunnel_set_enabled", json!({"enabled": false}));
        assert_eq!(last_call(), 7);
        connections.run("tunnel_set_enabled", json!({"enabled": true}));
        assert_eq!(last_call(), 7);

        let set = |api_key: &str, revision: u64| {
            let mut state = connections.state.lock().unwrap();
            state.tunnel_set(&tunnel_id, api_key, revision)
        };
        called(9);
        let replaced = set("sk-other", 0);
        assert_eq!(replaced["enabled"], true);
        assert_eq!(replaced["last_call_epoch_ms"], Value::Null);
        assert_eq!(last_call(), Value::Null);

        // Credentials whose check ends after they were cleared stay cleared.
        connections.run("tunnel_clear", json!({}));
        assert_eq!(set("sk-late", 1)["configured"], false);
        assert!(!base.join("tunnel.json").exists());
        let unanswered = connections.run(
            "tunnel_configure",
            json!({"tunnel_id": tunnel_id, "api_key": "sk-test"}),
        );
        assert_eq!(unanswered["error"], "OPENAI_UNAVAILABLE");
        assert!(!base.join("tunnel.json").exists());
        drop(connections);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_connection_turned_off_stops_even_when_the_setting_cannot_be_written() {
        let (base, port) = fresh("unwritable");
        let file = json!({
            "schema_version": 1, "enabled": true,
            "tunnel_id": format!("tunnel_{}", "a1".repeat(16)), "api_key": "sk-test",
        });
        write_owner_only(&base.join("tunnel.json"), &file.to_string());
        let connections = serving_nothing(&base, port, None);
        connections.serve(AgentConnection::Tunnel, Host);
        connections.serve(AgentConnection::Local, Host);
        connections.run("mcp_set_enabled", json!({"enabled": true}));
        let token = connections.run("mcp_reveal_token", json!({}))["token"]
            .as_str()
            .unwrap()
            .to_owned();
        let local = |token: &str| mcp_call_at(port, &format!("127.0.0.1:{port}"), token).status;
        assert_eq!(local(&token), 200);

        connections.serve(AgentConnection::Remote, Host);
        connections.run("remote_configure", external("https://pad.example.xyz"));
        for name in [".mcp.json.tmp", ".tunnel.json.tmp", ".remote.json.tmp"] {
            std::fs::create_dir(base.join(name)).unwrap();
        }
        // A token that could not be replaced stays the one that is served.
        assert_eq!(
            connections.run("mcp_rotate_token", json!({}))["error"],
            "IO_ERROR"
        );
        assert_eq!(local(&token), 200);
        for (operation, connection) in [
            ("mcp_set_enabled", AgentConnection::Local),
            ("tunnel_set_enabled", AgentConnection::Tunnel),
            ("remote_set_enabled", AgentConnection::Remote),
        ] {
            let refused = connections.run(operation, json!({"enabled": false}));
            assert_eq!(refused["error"], "IO_ERROR", "{operation}");
            // Nothing but turning it on again brings it back.
            connections.default_network(Some(operation.to_owned()));
            connections.run("mcp_rotate_token", json!({}));
            assert!(!connections.is_held(connection), "{operation}");
            connections.withhold(connection, None);
            assert!(!connections.is_wanted(connection), "{operation}");
            connections.serve(connection, Host);
            assert!(!connections.is_held(connection), "{operation}");
        }
        assert!(connections.state.lock().unwrap().tunnel.is_none());
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());

        for name in [".mcp.json.tmp", ".tunnel.json.tmp", ".remote.json.tmp"] {
            std::fs::remove_dir(base.join(name)).unwrap();
        }
        for (operation, connection) in [
            ("mcp_set_enabled", AgentConnection::Local),
            ("tunnel_set_enabled", AgentConnection::Tunnel),
            ("remote_set_enabled", AgentConnection::Remote),
        ] {
            connections.run(operation, json!({"enabled": true}));
            assert!(connections.is_held(connection), "{operation}");
        }
        assert_eq!(local(&token), 200);
        drop(connections);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_reset_removes_remote_access_even_when_the_activity_log_stays() {
        let (base, port) = fresh("reset");
        let connections = serving_nothing(&base, port, None);
        connections.attach(Some(Host));
        connections.run("remote_configure", external("https://pad.example.xyz"));
        std::fs::create_dir(base.join("activity.jsonl")).unwrap();

        assert_eq!(connections.clear_for_reset()["error"], "IO_ERROR");
        assert_eq!(
            connections.run("remote_settings", json!({}))["configured"],
            false
        );
        std::fs::remove_dir(base.join("activity.jsonl")).unwrap();
        assert!(connections.clear_for_reset().get("error").is_none());
        drop(connections);
        std::fs::remove_dir_all(base).unwrap();
    }

    fn write_owner_only(path: &Path, content: &str) {
        std::fs::write(path, content).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
}
