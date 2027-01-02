//! Single-authority storage and runtime manager for remote access (`remote.json` + optional
//! embedded Tailscale `tsnet` helper).
//!
//! Both the root daemon and the standalone APK `:runtime` process share this store so the OAuth
//! authorization server, embedded `tsnet` helper, and user settings mutations serialize on one
//! authority and one file format.

use crate::{
    CloudflaredHandle, CloudflaredHost, CloudflaredState, OAuthPersistence, OAuthRecords,
    OAuthServer, PairingSession, RemoteAccessConfig, StartLine, TsnetHandle, TsnetMode, TsnetPhase,
    TsnetRoute, clear_tsnet_state, tsnet_state_dir,
};
use contract::ErrorCode;
use domain::DomainError;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

const REMOTE_FILE: &str = "remote.json";
const DEFAULT_DEVICE_NAME: &str = "droidbridge";
const SCHEMA_VERSION: u32 = 1;
/// The bound `remote.json` is both read and written under, so no commit leaves a file the next
/// read refuses; ordinary clients stay far below it, and a commit past it is refused instead.
const MAX_REMOTE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteTransport {
    #[default]
    External,
    TailscaleFunnel,
    TailscaleTailnet,
    Cloudflare,
}

impl RemoteTransport {
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "external" => Some(Self::External),
            "tailscale_funnel" => Some(Self::TailscaleFunnel),
            "tailscale_tailnet" => Some(Self::TailscaleTailnet),
            "cloudflare" => Some(Self::Cloudflare),
            _ => None,
        }
    }

    pub fn as_wire(self) -> &'static str {
        match self {
            Self::External => "external",
            Self::TailscaleFunnel => "tailscale_funnel",
            Self::TailscaleTailnet => "tailscale_tailnet",
            Self::Cloudflare => "cloudflare",
        }
    }

    pub fn tsnet_mode(self) -> Option<TsnetMode> {
        match self {
            Self::External | Self::Cloudflare => None,
            Self::TailscaleFunnel => Some(TsnetMode::Funnel),
            Self::TailscaleTailnet => Some(TsnetMode::Tailnet),
        }
    }

    pub fn is_tailscale(self) -> bool {
        self.tsnet_mode().is_some()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteSettings {
    schema_version: u32,
    pub enabled: bool,
    #[serde(default)]
    pub transport: RemoteTransport,
    pub public_origin: String,
    /// The owner's name for this phone in Tailscale; empty for the default one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device_name: String,
    /// The Cloudflare tunnel's token; set exactly while that is the transport, and never shown again.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    tunnel_token: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pin_salt: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pin_hash: String,
    #[serde(default)]
    pub records: OAuthRecords,
}

impl RemoteSettings {
    /// The name the Tailscale helper runs under.
    fn helper_name(&self) -> &str {
        if self.device_name.is_empty() {
            DEFAULT_DEVICE_NAME
        } else {
            &self.device_name
        }
    }

    pub fn new(public_origin: String) -> Self {
        Self::with_transport(RemoteTransport::External, public_origin)
    }

    pub fn with_transport(transport: RemoteTransport, public_origin: String) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            enabled: false,
            transport,
            public_origin,
            device_name: String::new(),
            tunnel_token: String::new(),
            pin_salt: String::new(),
            pin_hash: String::new(),
            records: OAuthRecords::default(),
        }
    }

    pub fn has_origin(&self) -> bool {
        !self.public_origin.is_empty()
    }

    fn served(&self) -> bool {
        self.enabled && self.has_origin()
    }

    pub fn config(&self) -> RemoteAccessConfig {
        RemoteAccessConfig {
            public_origin: self.public_origin.clone(),
        }
    }

    pub fn valid(&self) -> bool {
        let origin_ok = if self.transport.is_tailscale() && self.public_origin.is_empty() {
            true
        } else {
            crate::normalize_public_origin(&self.public_origin).as_ref()
                == Some(&self.public_origin)
        };
        let token_ok =
            (self.transport == RemoteTransport::Cloudflare) != self.tunnel_token.is_empty();
        let name_ok = crate::device_name(&self.device_name).as_ref() == Some(&self.device_name);
        self.schema_version == SCHEMA_VERSION && origin_ok && token_ok && name_ok
    }
}

/// Serializes every read and write of `remote.json` in one directory.
#[derive(Clone)]
pub struct RemoteStore {
    base: PathBuf,
    lock: Arc<Mutex<()>>,
    /// The authorization servers given somewhere to commit; only the last one may.
    servers: Arc<AtomicU64>,
}

impl RemoteStore {
    pub fn new(base: PathBuf) -> Self {
        Self {
            base,
            lock: Arc::default(),
            servers: Arc::default(),
        }
    }

    pub fn base(&self) -> &Path {
        &self.base
    }

    /// The committed remote access settings, or none while it is not configured.
    pub fn read(&self) -> Result<Option<RemoteSettings>, DomainError> {
        let _lock = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.read_unlocked()
    }

    fn read_unlocked(&self) -> Result<Option<RemoteSettings>, DomainError> {
        match read_bounded::<RemoteSettings>(&self.base.join(REMOTE_FILE), MAX_REMOTE_BYTES)? {
            Some(settings) if settings.valid() => Ok(Some(settings)),
            Some(_) => Err(DomainError::new(
                ErrorCode::IoError,
                "remote access settings are invalid",
            )),
            None => Ok(None),
        }
    }

    pub fn commit(&self, settings: &RemoteSettings) -> Result<(), DomainError> {
        let _lock = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        write_owner_only(&self.base, REMOTE_FILE, settings)
    }

    /// Changes the committed settings while nothing else can commit, so a grant that is refreshed
    /// or revoked meanwhile is not undone. [change] returns whether there is anything to write.
    pub fn update(
        &self,
        change: impl FnOnce(&mut Option<RemoteSettings>) -> bool,
    ) -> Result<Option<RemoteSettings>, DomainError> {
        let _lock = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let mut settings = self.read_unlocked()?;
        if change(&mut settings)
            && let Some(settings) = &settings
        {
            write_owner_only(&self.base, REMOTE_FILE, settings)?;
        }
        Ok(settings)
    }

    /// Commits the Tailscale-assigned origin when remote access is enabled in Tailscale mode.
    pub fn commit_tsnet_origin(&self, origin: &str) -> Result<bool, DomainError> {
        let Some(normalized) = crate::normalize_public_origin(origin) else {
            return Ok(false);
        };
        let _lock = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(mut settings) = self.read_unlocked()? else {
            return Ok(false);
        };
        if !settings.enabled || !settings.transport.is_tailscale() {
            return Ok(false);
        }
        if settings.public_origin == normalized {
            return Ok(false);
        }
        if !settings.public_origin.is_empty() {
            settings.records = OAuthRecords::default();
        }
        settings.public_origin = normalized;
        write_owner_only(&self.base, REMOTE_FILE, &settings)?;
        Ok(true)
    }

    pub fn clear(&self) -> Result<(), DomainError> {
        let _lock = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        match fs::remove_file(self.base.join(REMOTE_FILE)) {
            Ok(()) => sync_directory(&self.base),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(DomainError::os(
                ErrorCode::IoError,
                "cannot remove remote access settings",
                &error,
            )),
        }
    }

    /// What a new authorization server starts from and where it commits its records, or none while
    /// remote access is not served. Both are taken at once, so the server it replaces cannot grant
    /// anything that the new one would not know of.
    pub fn open_server(&self) -> Result<Option<(RemoteSettings, RemoteRecordsStore)>, DomainError> {
        let _lock = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(settings) = self.read_unlocked()?.filter(RemoteSettings::served) else {
            return Ok(None);
        };
        let records = RemoteRecordsStore {
            store: self.clone(),
            config: settings.config(),
            server: self.servers.fetch_add(1, Ordering::SeqCst) + 1,
        };
        Ok(Some((settings, records)))
    }
}

/// The records of one authorization server. A server built for settings the owner has since
/// changed, or one that another server has replaced, commits nothing, so its grants cannot outlive
/// the address or PIN they were issued for nor undo what was decided since.
pub struct RemoteRecordsStore {
    store: RemoteStore,
    config: RemoteAccessConfig,
    server: u64,
}

impl OAuthPersistence for RemoteRecordsStore {
    fn commit(&self, records: &OAuthRecords) -> Result<(), DomainError> {
        let _lock = self
            .store
            .lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(mut settings) = self.store.read_unlocked()?.filter(|settings| {
            settings.enabled
                && settings.config() == self.config
                && self.store.servers.load(Ordering::SeqCst) == self.server
        }) else {
            return Err(DomainError::new(
                ErrorCode::RevisionConflict,
                "remote access settings changed",
            ));
        };
        settings.records = records.clone();
        write_owner_only(&self.store.base, REMOTE_FILE, &settings)
    }
}

/// Owns the active `OAuthServer`, optional `TsnetHandle`, and all mutations over one `RemoteStore`.
pub struct RemoteAccessManager {
    store: RemoteStore,
    running: Option<(Arc<OAuthServer>, RemoteAccessConfig)>,
    failed: bool,
    tsnet_binary: Option<PathBuf>,
    tsnet_dns: Vec<String>,
    tsnet: Option<TsnetHandle>,
    /// Helpers in a row that ended before they reached the tailnet.
    tsnet_failures: u32,
    cloudflared_host: Option<CloudflaredHost>,
    cloudflared: Option<CloudflaredHandle>,
    /// Runs in a row that ended early.
    cloudflared_failures: u32,
    transport_error: Option<String>,
    /// The host stopped serving; a helper that ends or reports only now starts nothing again.
    suspended: bool,
}

impl RemoteAccessManager {
    pub fn new(store: RemoteStore) -> Self {
        Self {
            store,
            running: None,
            failed: false,
            tsnet_binary: None,
            tsnet_dns: Vec::new(),
            tsnet: None,
            tsnet_failures: 0,
            cloudflared_host: None,
            cloudflared: None,
            cloudflared_failures: 0,
            transport_error: None,
            suspended: false,
        }
    }

    /// Whether a program that carries the transport was started and is started again when it ends.
    pub(crate) fn has_transport_program(&self) -> bool {
        self.tsnet.is_some() || self.cloudflared.is_some()
    }

    pub fn set_tsnet_binary(&mut self, binary: Option<PathBuf>) {
        self.tsnet_binary = binary;
    }

    /// The host that has `cloudflared` says how to run it; one that has not offers no such transport.
    pub fn set_cloudflared(&mut self, host: Option<CloudflaredHost>) {
        self.cloudflared_host = host;
    }

    pub fn update_tsnet_dns(&mut self, servers: Vec<String>) {
        if self.tsnet_dns == servers {
            return;
        }
        self.tsnet_dns = servers;
        if let Some(handle) = &self.tsnet {
            handle.update_dns(&self.tsnet_dns);
        }
    }

    /// Reconciles the in-memory `OAuthServer` with `remote.json`, keeping the running server while
    /// its public origin and PIN hash are unchanged.
    pub fn reconcile(&mut self) -> Option<Arc<OAuthServer>> {
        self.adopt_tsnet_origin();
        let running = self.running.take();
        self.failed = false;
        let next = self.store.read().and_then(|settings| {
            let Some(settings) = settings.filter(RemoteSettings::served) else {
                return Ok(None);
            };
            if let Some(running) = running.filter(|(_, config)| *config == settings.config()) {
                return Ok(Some(running));
            }
            let Some((settings, records)) = self.store.open_server()? else {
                return Ok(None);
            };
            let config = settings.config();
            let server = OAuthServer::new(config.clone(), settings.records, Arc::new(records))?;
            Ok(Some((Arc::new(server), config)))
        });
        match next {
            Ok(next) => self.running = next,
            Err(_) => self.failed = true,
        }
        self.active_server()
    }

    /// Commits the address of the helper that runs for the settings as they are. One started for
    /// earlier settings may still run, and its address is not theirs.
    fn adopt_tsnet_origin(&self) {
        let Some(helper) = &self.tsnet else {
            return;
        };
        let wanted = self.store.read().ok().flatten();
        let own = wanted.is_some_and(|settings| {
            settings.transport.tsnet_mode() == Some(helper.route().mode)
                && settings.helper_name() == helper.route().hostname
        });
        if own
            && let Some(origin) = helper.running_origin()
            && let Err(error) = self.store.commit_tsnet_origin(&origin)
        {
            eprintln!("DroidBridge: Tailscale address not saved: {}", error.reason);
        }
    }

    /// Starts, keeps, or stops the program that carries the committed transport. `on_change` runs
    /// when the Tailscale helper has an address or a program that ended by itself is due again; the
    /// caller reconciles everything it serves.
    pub fn reconcile_transport(&mut self, port: u16, on_change: Arc<dyn Fn() + Send + Sync>) {
        self.suspended = false;
        let settings = self
            .store
            .read()
            .ok()
            .flatten()
            .filter(|settings| settings.enabled);
        let route = settings.as_ref().and_then(|settings| {
            Some(TsnetRoute {
                mode: settings.transport.tsnet_mode()?,
                hostname: settings.helper_name().to_owned(),
                target: format!("http://127.0.0.1:{port}"),
            })
        });
        let token = settings
            .map(|settings| settings.tunnel_token)
            .filter(|token| !token.is_empty());
        if route.is_none() {
            self.tsnet = None;
        }
        if token.is_none() {
            self.cloudflared = None;
        }
        match (route, token) {
            (Some(route), _) => self.reconcile_tsnet(route, on_change),
            (None, Some(token)) => self.reconcile_cloudflared(&token, on_change),
            (None, None) => self.transport_error = None,
        }
    }

    fn reconcile_cloudflared(&mut self, token: &str, on_change: Arc<dyn Fn() + Send + Sync>) {
        if self
            .cloudflared
            .as_ref()
            .is_some_and(|handle| handle.token() == token && handle.ended_after().is_none())
        {
            return;
        }
        let ended = self.cloudflared.take().and_then(|it| it.ended_after());
        self.cloudflared_failures = match ended {
            Some(ran) if ran < MAX_RETRY_DELAY => self.cloudflared_failures.saturating_add(1),
            _ => 0,
        };
        let failures = self.cloudflared_failures;
        let on_exit = Box::new(move |ran| {
            std::thread::sleep(retry_delay(if ran < MAX_RETRY_DELAY {
                failures
            } else {
                0
            }));
            on_change();
        });
        let started = match &self.cloudflared_host {
            Some(host) => CloudflaredHandle::start(host.clone(), token, on_exit)
                .map_err(|error| format!("cannot start cloudflared: {error}")),
            None => Err("cloudflared is not installed".to_owned()),
        };
        match started {
            Ok(handle) => {
                self.cloudflared = Some(handle);
                self.transport_error = None;
            }
            Err(error) => self.transport_error = Some(error),
        }
    }

    fn reconcile_tsnet(&mut self, route: TsnetRoute, on_change: Arc<dyn Fn() + Send + Sync>) {
        if self
            .tsnet
            .as_ref()
            .is_some_and(|handle| *handle.route() == route && !handle.is_failed())
        {
            self.transport_error = None;
            return;
        }
        self.tsnet_failures = match self.tsnet.take() {
            Some(handle) if handle.is_failed() && handle.status().origin.is_none() => {
                self.tsnet_failures.saturating_add(1)
            }
            _ => 0,
        };
        let Some(binary) = self.tsnet_binary.clone() else {
            self.transport_error = Some("embedded Tailscale helper is not installed".to_owned());
            return;
        };
        let state_dir = tsnet_state_dir(self.store.base());
        let on_running = Arc::clone(&on_change);
        let failures = self.tsnet_failures;
        let on_exit = Box::new(move |served| {
            std::thread::sleep(retry_delay(if served { 0 } else { failures }));
            on_change();
        });
        match TsnetHandle::start(
            &binary,
            &state_dir,
            route,
            &self.tsnet_dns,
            on_running,
            on_exit,
        ) {
            Ok(handle) => {
                self.tsnet = Some(handle);
                self.transport_error = None;
            }
            Err(error) => {
                self.transport_error = Some(error);
            }
        }
    }

    /// Stops serving without modifying committed settings (used when the host Service suspends).
    pub fn suspend(&mut self) {
        self.suspended = true;
        self.tsnet = None;
        self.cloudflared = None;
        self.transport_error = None;
        self.running = None;
        self.failed = false;
    }

    pub fn active_server(&self) -> Option<Arc<OAuthServer>> {
        self.running.as_ref().map(|(server, _)| Arc::clone(server))
    }

    pub fn is_enabled(&self) -> bool {
        self.store
            .read()
            .ok()
            .flatten()
            .is_some_and(|settings| settings.enabled)
    }

    /// Commits the transport and the address, which the user has to name unless Tailscale does; a
    /// first configuration turns remote access on. Cloudflare needs its tunnel's token, or keeps the
    /// saved one when `token` is empty. Tailscale takes the device name, which the other transports
    /// leave as it was. Pairing codes are issued on demand while running.
    pub fn configure(
        &mut self,
        transport: RemoteTransport,
        public_url: &str,
        token: &str,
        device_name: &str,
    ) -> Result<RemoteSettings, &'static str> {
        let device_name = if transport.is_tailscale() {
            Some(crate::device_name(device_name).ok_or("INVALID_DEVICE_NAME")?)
        } else {
            None
        };
        let external_origin = if transport.is_tailscale() {
            None
        } else {
            Some(crate::normalize_public_origin(public_url).ok_or("INVALID_URL")?)
        };
        let tunnel_token = if transport != RemoteTransport::Cloudflare {
            String::new()
        } else if token.trim().is_empty() {
            self.store
                .read()
                .map_err(|_| "IO_ERROR")?
                .map(|settings| settings.tunnel_token)
                .filter(|token| !token.is_empty())
                .ok_or("INVALID_TOKEN")?
        } else {
            crate::tunnel_token(token).ok_or("INVALID_TOKEN")?
        };
        let next = |current: Option<RemoteSettings>| match current {
            Some(mut current) => {
                if let Some(name) = device_name {
                    current.device_name = name;
                }
                let next_origin = match external_origin {
                    Some(origin) => origin,
                    None => {
                        if current.transport.is_tailscale() {
                            current.public_origin.clone()
                        } else {
                            String::new()
                        }
                    }
                };
                if current.public_origin != next_origin {
                    current.public_origin = next_origin;
                    current.records = OAuthRecords::default();
                }
                current.transport = transport;
                current.tunnel_token = tunnel_token;
                current.pin_salt.clear();
                current.pin_hash.clear();
                current
            }
            None => {
                let mut created =
                    RemoteSettings::with_transport(transport, external_origin.unwrap_or_default());
                created.enabled = true;
                created.device_name = device_name.unwrap_or_default();
                created.tunnel_token = tunnel_token;
                created
            }
        };
        if !transport.is_tailscale() {
            self.tsnet = None;
            self.transport_error = None;
        }
        let settings = self
            .store
            .update(|settings| {
                *settings = Some(next(settings.take()));
                true
            })
            .map_err(|_| "IO_ERROR")?
            .ok_or("IO_ERROR")?;
        self.reconcile();
        Ok(settings)
    }

    /// Issues an ephemeral 6-digit pairing code on the running OAuthServer in place.
    pub fn start_pairing(&mut self) -> Result<(RemoteSettings, PairingSession), &'static str> {
        let settings = match self.store.read() {
            Ok(Some(settings)) => settings,
            Ok(None) => return Err("NOT_CONFIGURED"),
            Err(_) => return Err("IO_ERROR"),
        };
        if !settings.enabled || !settings.has_origin() {
            return Err("NOT_RUNNING");
        }
        let server = self.reconcile().ok_or("NOT_RUNNING")?;
        let session = server.start_pairing();
        Ok((settings, session))
    }

    pub fn set_enabled(&mut self, enabled: bool) -> Result<RemoteSettings, &'static str> {
        let settings = self
            .store
            .update(|settings| {
                settings.as_mut().is_some_and(|settings| {
                    std::mem::replace(&mut settings.enabled, enabled) != enabled
                })
            })
            .map_err(|_| "IO_ERROR")?
            .ok_or("NOT_CONFIGURED")?;
        if !enabled {
            self.tsnet = None;
            self.cloudflared = None;
            self.transport_error = None;
        }
        self.reconcile();
        Ok(settings)
    }

    /// Revokes one approved client and every token it holds.
    pub fn revoke(&mut self, client_id: &str) -> Result<Option<RemoteSettings>, &'static str> {
        if let Some((server, _)) = &self.running {
            server.revoke_client(client_id).map_err(|_| "IO_ERROR")?;
        } else {
            self.store
                .update(|settings| {
                    settings.as_mut().is_some_and(|settings| {
                        crate::remove_client(&mut settings.records, client_id)
                    })
                })
                .map_err(|_| "IO_ERROR")?
                .ok_or("NOT_CONFIGURED")?;
        }
        self.store.read().map_err(|_| "IO_ERROR")
    }

    /// Gives one approved client the name the owner wants to see.
    pub fn rename(
        &mut self,
        client_id: &str,
        name: &str,
    ) -> Result<Option<RemoteSettings>, &'static str> {
        let mut renamed = false;
        if let Some((server, _)) = &self.running {
            renamed = server
                .rename_client(client_id, name)
                .map_err(|_| "IO_ERROR")?;
        } else {
            self.store
                .update(|settings| {
                    renamed = settings.as_mut().is_some_and(|settings| {
                        crate::rename_client(&mut settings.records, client_id, name)
                    });
                    renamed
                })
                .map_err(|_| "IO_ERROR")?;
        }
        if !renamed {
            return Err("INVALID_NAME");
        }
        self.store.read().map_err(|_| "IO_ERROR")
    }

    pub fn clear(&mut self) -> Result<(), &'static str> {
        self.tsnet = None;
        self.cloudflared = None;
        self.transport_error = None;
        let cleared = self.store.clear();
        // The running server answers only for what is still stored, whichever removal failed.
        self.reconcile();
        cleared.map_err(|_| "IO_ERROR")?;
        clear_tsnet_state(self.store.base()).map_err(|_| "IO_ERROR")
    }

    /// What the program that carries the connection told last; empty when none runs.
    pub fn start_log(&self) -> Vec<StartLine> {
        let tailscale = self.tsnet.as_ref().map(TsnetHandle::log);
        tailscale
            .or_else(|| self.cloudflared.as_ref().map(CloudflaredHandle::log))
            .unwrap_or_default()
    }

    pub fn settings_json(&self, listener_running: bool, port: Option<u16>) -> Value {
        match self.store.read() {
            Ok(settings) => self.status_json(settings, listener_running, port),
            Err(_) => json!({"schema_version": SCHEMA_VERSION, "error": "IO_ERROR"}),
        }
    }

    pub fn status_json(
        &self,
        settings: Option<RemoteSettings>,
        listener_running: bool,
        port: Option<u16>,
    ) -> Value {
        let tunnel_target = port.map(|port| format!("http://127.0.0.1:{port}"));
        let tsnet_available = self
            .tsnet_binary
            .as_ref()
            .is_some_and(|binary| binary.is_file());
        let Some(settings) = settings else {
            return json!({
                "schema_version": SCHEMA_VERSION,
                "configured": false,
                "enabled": false,
                "transport": RemoteTransport::TailscaleFunnel.as_wire(),
                "tsnet_available": tsnet_available,
                "cloudflared_available": self.cloudflared_host.is_some(),
                "state": "off",
                "tunnel_target": tunnel_target,
                "clients": [],
            });
        };
        let running = self
            .running
            .as_ref()
            .filter(|(_, config)| *config == settings.config());
        let tsnet_status = self.tsnet.as_ref().map(TsnetHandle::status);
        let cloudflared = self.cloudflared.as_ref().map(CloudflaredHandle::state);
        let served = listener_running && running.is_some();
        let state = if !settings.enabled {
            "off"
        } else if settings.transport == RemoteTransport::Cloudflare {
            match &cloudflared {
                Some(CloudflaredState::Connected) if served => {
                    let host = settings.public_origin.trim_start_matches("https://");
                    let tunnel = self.cloudflared.as_ref();
                    match tunnel.and_then(|tunnel| tunnel.leads_to(host, port?)) {
                        Some(true) => "running",
                        Some(false) => "route_mismatch",
                        None => "starting",
                    }
                }
                Some(CloudflaredState::Connecting) if !self.failed => "starting",
                _ => "failed",
            }
        } else if settings.transport.is_tailscale() {
            match &tsnet_status {
                Some(status) => match status.phase {
                    TsnetPhase::Starting => "starting",
                    TsnetPhase::NeedsLogin => "needs_login",
                    TsnetPhase::FunnelUnavailable => "funnel_unavailable",
                    TsnetPhase::Running => {
                        if served {
                            "running"
                        } else if self.failed {
                            "failed"
                        } else {
                            "starting"
                        }
                    }
                    TsnetPhase::Stopped | TsnetPhase::Failed => "failed",
                },
                None => "failed",
            }
        } else if self.failed || !served {
            "failed"
        } else {
            "running"
        };
        let clients = match running {
            Some((server, _)) => server.clients(),
            None => {
                crate::client_summaries(&settings.records, &HashMap::new(), crate::oauth::now_ms())
            }
        };
        let mut reply = json!({
            "schema_version": SCHEMA_VERSION,
            "configured": true,
            "enabled": settings.enabled,
            "transport": settings.transport.as_wire(),
            "tsnet_available": tsnet_available,
            "cloudflared_available": self.cloudflared_host.is_some(),
            "state": state,
            "tunnel_target": tunnel_target,
            "clients": clients,
        });
        if !settings.device_name.is_empty() {
            reply["device_name"] = Value::from(settings.device_name.clone());
        }
        if let Some((failure, at_ms)) = running.and_then(|(server, _)| server.last_failure()) {
            reply["auth_failure"] = json!({"code": failure.as_wire(), "at_ms": at_ms});
        }
        if !settings.public_origin.is_empty() {
            reply["public_origin"] = Value::from(settings.public_origin.clone());
            reply["endpoint"] = Value::from(format!("{}/mcp", settings.public_origin));
        } else if let Some(origin) = tsnet_status.as_ref().and_then(|s| s.origin.as_ref()) {
            reply["public_origin"] = Value::from(origin.clone());
            reply["endpoint"] = Value::from(format!("{origin}/mcp"));
        }
        if let Some(auth_url) = tsnet_status.as_ref().and_then(|s| s.auth_url.as_ref()) {
            reply["auth_url"] = Value::from(auth_url.clone());
        }
        if let Some(enable_url) = tsnet_status.as_ref().and_then(|s| s.enable_url.as_ref()) {
            reply["enable_url"] = Value::from(enable_url.clone());
        }
        if let Some(detail) = tsnet_status
            .as_ref()
            .and_then(|s| s.detail.as_ref())
            .or(match &cloudflared {
                Some(CloudflaredState::Failed(reason)) => Some(reason),
                _ => None,
            })
            .or(self.transport_error.as_ref())
        {
            reply["tsnet_detail"] = Value::from(detail.clone());
        }
        if let Some(expires_ms) = running.and_then(|(server, _)| server.pairing_expires_ms()) {
            reply["pairing_expires_ms"] = Value::from(expires_ms);
        }
        reply
    }

    pub fn pairing_reply_json(
        &self,
        settings: RemoteSettings,
        listener_running: bool,
        port: Option<u16>,
        session: &PairingSession,
    ) -> Value {
        let mut reply = self.status_json(Some(settings), listener_running, port);
        reply["pairing_code"] = Value::from(session.code.clone());
        reply["pairing_expires_ms"] = Value::from(session.expires_ms);
        reply
    }
}

const MAX_RETRY_DELAY: Duration = Duration::from_secs(300);

/// The pause before a program that ended by itself is started again: 5 s, doubling to 5 min while it
/// keeps ending early.
fn retry_delay(failures: u32) -> Duration {
    Duration::from_secs(5 << failures.min(6)).min(MAX_RETRY_DELAY)
}

pub(crate) fn read_bounded<T: for<'de> Deserialize<'de>>(
    path: &Path,
    bound: u64,
) -> Result<Option<T>, DomainError> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(DomainError::os(
                ErrorCode::IoError,
                "cannot open settings",
                &error,
            ));
        }
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = file
            .metadata()
            .map_err(|error| {
                DomainError::os(ErrorCode::IoError, "cannot inspect settings", &error)
            })?
            .permissions()
            .mode();
        if mode & 0o077 != 0 {
            return Err(DomainError::new(
                ErrorCode::IoError,
                "settings are readable by others",
            ));
        }
    }
    let mut bytes = Vec::new();
    file.take(bound + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| DomainError::os(ErrorCode::IoError, "cannot read settings", &error))?;
    if bytes.len() as u64 > bound {
        return Err(DomainError::new(
            ErrorCode::IoError,
            "settings exceed their bound",
        ));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| DomainError::new(ErrorCode::IoError, "settings are not valid JSON"))
}

pub(crate) fn write_owner_only<T: Serialize>(
    base: &Path,
    name: &str,
    value: &T,
) -> Result<(), DomainError> {
    let body = serde_json::to_vec(value)
        .map_err(|_| DomainError::new(ErrorCode::InternalError, "settings encoding failed"))?;
    if body.len() as u64 > MAX_REMOTE_BYTES {
        return Err(DomainError::new(
            ErrorCode::ResourceLimit,
            "settings exceed their bound",
        ));
    }
    let temporary = base.join(format!(".{name}.tmp"));
    let target = base.join(name);
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options
        .open(&temporary)
        .and_then(|mut file| {
            file.write_all(&body)?;
            file.sync_all()
        })
        .and_then(|()| replace_file(&temporary, &target));
    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(DomainError::os(
            ErrorCode::IoError,
            "cannot commit settings",
            &error,
        ));
    }
    sync_directory(base)
}

#[cfg(unix)]
pub(crate) fn replace_file(temporary: &Path, target: &Path) -> io::Result<()> {
    fs::rename(temporary, target)
}

#[cfg(not(unix))]
pub(crate) fn replace_file(temporary: &Path, target: &Path) -> io::Result<()> {
    if target.exists() {
        fs::remove_file(target)?;
    }
    fs::rename(temporary, target)
}

#[cfg(unix)]
pub(crate) fn sync_directory(path: &Path) -> Result<(), DomainError> {
    fs::File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| {
            DomainError::os(ErrorCode::IoError, "cannot sync settings directory", &error)
        })
}

#[cfg(not(unix))]
pub(crate) fn sync_directory(_path: &Path) -> Result<(), DomainError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{RemoteAccessManager, RemoteSettings, RemoteStore, RemoteTransport};
    use crate::cloudflared::CloudflaredHandle;
    use crate::{OAuthClient, OAuthPersistence, OAuthRecords};
    use std::{
        fs,
        io::{Read, Write},
    };

    fn temp_store(label: &str) -> (RemoteStore, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!(
            "droidbridge-remote-store-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        (RemoteStore::new(base.clone()), base)
    }

    #[test]
    fn stale_authorization_server_cannot_commit_records() {
        let (store, base) = temp_store("stale");
        assert_eq!(store.read().unwrap(), None);
        let mut settings = RemoteSettings::new("https://pad.example.xyz".to_owned());
        settings.enabled = true;
        store.commit(&settings).unwrap();
        let records = store.open_server().unwrap().unwrap().1;
        let mut approved = OAuthRecords::default();
        approved.clients.push(OAuthClient {
            client_id: "c".to_owned(),
            client_name: None,
            redirect_uris: vec!["https://client.example/cb".to_owned()],
            registered_ms: 1,
        });
        records.commit(&approved).unwrap();
        assert_eq!(store.read().unwrap().unwrap().records, approved);

        settings.public_origin = "https://other.example.xyz".to_owned();
        settings.records = OAuthRecords::default();
        store.commit(&settings).unwrap();
        assert!(records.commit(&approved).is_err());
        assert_eq!(
            store.read().unwrap().unwrap().records,
            OAuthRecords::default()
        );
        store.clear().unwrap();
        assert_eq!(store.read().unwrap(), None);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_settings_change_keeps_what_was_granted_and_a_replaced_server_undoes_nothing() {
        let (store, base) = temp_store("generation");
        let mut settings = RemoteSettings::new("https://pad.example.xyz".to_owned());
        settings.enabled = true;
        store.commit(&settings).unwrap();
        let client = |id: &str| OAuthClient {
            client_id: id.to_owned(),
            client_name: None,
            redirect_uris: vec!["https://client.example/cb".to_owned()],
            registered_ms: 1,
        };
        let approved = |id: &str| OAuthRecords {
            clients: vec![client(id)],
            ..OAuthRecords::default()
        };
        let first = store.open_server().unwrap().unwrap().1;
        first.commit(&approved("first")).unwrap();
        for enabled in [false, true] {
            store
                .update(|settings| {
                    settings.as_mut().unwrap().enabled = enabled;
                    true
                })
                .unwrap();
        }
        assert_eq!(store.read().unwrap().unwrap().records, approved("first"));

        // Same address and enabled again, but another server answers for it now.
        let (opened, second) = store.open_server().unwrap().unwrap();
        assert_eq!(opened.records, approved("first"));
        second.commit(&approved("second")).unwrap();
        assert!(first.commit(&approved("first")).is_err());
        assert_eq!(store.read().unwrap().unwrap().records, approved("second"));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn records_past_the_read_bound_are_refused_and_the_last_commit_stays_readable() {
        let (store, base) = temp_store("bound");
        let mut settings = RemoteSettings::new("https://pad.example.xyz".to_owned());
        settings.enabled = true;
        store.commit(&settings).unwrap();
        let records = store.open_server().unwrap().unwrap().1;
        let oversized = OAuthRecords {
            clients: (0..600)
                .map(|index| OAuthClient {
                    client_id: format!("client-{index}"),
                    client_name: None,
                    redirect_uris: vec![format!("https://client.example/{}", "p".repeat(2_000))],
                    registered_ms: 1,
                })
                .collect(),
            ..OAuthRecords::default()
        };
        assert!(records.commit(&oversized).is_err());
        assert_eq!(store.read().unwrap(), Some(settings));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_failed_clear_never_leaves_the_old_server_answering() {
        let (store, base) = temp_store("clear");
        let mut manager = RemoteAccessManager::new(store);
        manager
            .configure(RemoteTransport::External, "https://pad.example.xyz", "", "")
            .unwrap();
        assert!(manager.reconcile().is_some());
        // A file where the Tailscale state directory belongs cannot be removed as a directory.
        fs::write(base.join("tsnet"), b"").unwrap();

        assert_eq!(manager.clear(), Err("IO_ERROR"));
        assert!(manager.active_server().is_none());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn manager_configures_external_and_tailscale_transports_and_commits_origin() {
        let (store, base) = temp_store("manager");
        let mut manager = RemoteAccessManager::new(store.clone());
        assert_eq!(
            manager.configure(RemoteTransport::External, "not-a-url", "", ""),
            Err("INVALID_URL")
        );
        assert_eq!(
            manager.configure(RemoteTransport::TailscaleFunnel, "", "", "my phone"),
            Err("INVALID_DEVICE_NAME")
        );
        let configured = manager
            .configure(RemoteTransport::TailscaleFunnel, "", "", "Pixel-9")
            .unwrap();
        assert_eq!(configured.device_name, "pixel-9");
        assert!(configured.enabled);
        assert_eq!(configured.transport, RemoteTransport::TailscaleFunnel);
        assert!(configured.public_origin.is_empty());
        assert!(manager.active_server().is_none());
        assert_eq!(manager.start_pairing(), Err("NOT_RUNNING"));

        assert!(
            store
                .commit_tsnet_origin("https://droidbridge.tail123.ts.net/")
                .unwrap()
        );
        assert!(manager.reconcile().is_some());
        let updated = store.read().unwrap().unwrap();
        assert_eq!(updated.public_origin, "https://droidbridge.tail123.ts.net");
        let (_, session) = manager.start_pairing().unwrap();
        assert_eq!(session.code.len(), 6);

        // Switching to External requires a valid URL and revokes previous Tailscale approvals.
        let external = manager
            .configure(
                RemoteTransport::External,
                "https://phone.example.com/",
                "",
                "",
            )
            .unwrap();
        assert_eq!(external.device_name, "pixel-9");
        assert_eq!(external.transport, RemoteTransport::External);
        assert_eq!(external.public_origin, "https://phone.example.com");
        assert_eq!(
            manager.status_json(Some(external), true, Some(8765))["state"],
            "running"
        );

        // Create a dummy tsnet dir to prove clear() removes it cleanly.
        let tsnet_dir = base.join("tsnet");
        fs::create_dir_all(&tsnet_dir).unwrap();
        fs::write(tsnet_dir.join("tailscaled.state"), b"state").unwrap();
        manager.clear().unwrap();
        assert!(!tsnet_dir.exists());
        assert!(!manager.is_enabled());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_tunnel_that_is_up_does_not_run_while_its_route_leads_elsewhere() {
        const TOKEN: &str = "eyJhIjoiYWNjb3VudCIsInQiOiJ0dW5uZWwiLCJzIjoiYzJWamNtVjAifQ==";
        let (store, base) = temp_store("cloudflare-route");
        let mut manager = RemoteAccessManager::new(store);
        manager
            .configure(
                RemoteTransport::Cloudflare,
                "https://phone.example.com",
                TOKEN,
                "",
            )
            .unwrap();
        manager.reconcile();
        for (service, state) in [
            ("http://127.0.0.1:8766", "running"),
            ("http://127.0.0.1:18766", "route_mismatch"),
        ] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let route = format!(
                r#"{{"config":{{"ingress":[{{"hostname":"phone.example.com","service":"{service}"}}]}}}}"#
            );
            let cloudflared = std::thread::spawn(move || {
                for body in ["{}", route.as_str()] {
                    let (mut stream, _) = listener.accept().unwrap();
                    let _ = stream.read(&mut [0; 256]).unwrap();
                    let answer = format!("HTTP/1.0 200 OK\r\n\r\n{body}");
                    stream.write_all(answer.as_bytes()).unwrap();
                }
            });
            manager.cloudflared = Some(CloudflaredHandle::reporting_at(address));
            assert_eq!(manager.settings_json(true, Some(8766))["state"], state);
            cloudflared.join().unwrap();
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_cloudflare_tunnel_needs_an_address_and_a_token_that_is_never_shown() {
        const TOKEN: &str = "eyJhIjoiYWNjb3VudCIsInQiOiJ0dW5uZWwiLCJzIjoiYzJWamNtVjAifQ==";
        let (store, base) = temp_store("cloudflare");
        let mut manager = RemoteAccessManager::new(store.clone());
        let mut configure =
            |url: &str, token: &str| manager.configure(RemoteTransport::Cloudflare, url, token, "");
        assert_eq!(configure("", TOKEN), Err("INVALID_URL"));
        assert_eq!(
            configure("https://pad.example.xyz", ""),
            Err("INVALID_TOKEN")
        );
        assert_eq!(
            configure("https://pad.example.xyz", "not a token"),
            Err("INVALID_TOKEN")
        );
        configure("https://pad.example.xyz", TOKEN).unwrap();
        // Changing only the address keeps the saved token.
        let saved = configure("https://phone.example.com", "").unwrap();
        assert_eq!(saved.tunnel_token, TOKEN);
        let shown = manager.status_json(Some(saved), true, Some(8766));
        assert!(!shown.to_string().contains(TOKEN));
        assert_eq!(shown["cloudflared_available"], false);
        // Without the program nothing is served, and the user is told why.
        manager.reconcile_transport(8766, std::sync::Arc::new(|| {}));
        let shown = manager.settings_json(true, Some(8766));
        assert_eq!(shown["state"], "failed");
        assert_eq!(shown["tsnet_detail"], "cloudflared is not installed");

        manager
            .configure(
                RemoteTransport::External,
                "https://phone.example.com",
                "",
                "",
            )
            .unwrap();
        assert!(
            !fs::read_to_string(base.join("remote.json"))
                .unwrap()
                .contains(TOKEN)
        );
        fs::remove_dir_all(base).unwrap();
    }
}
