//! The APK `:runtime` side of the loopback MCP listener: tool calls and artifact queries go to the
//! Kotlin HostController, the single path to the authoritative Runtime host.

use contract::ErrorCode;
use domain::DomainError;
use jni::{
    EnvUnowned, Outcome,
    objects::{JClass, JString},
    sys::{JNI_FALSE, JNI_TRUE, jboolean, jint, jlong, jstring},
};
use runtime::{
    MCP_DEBUG_PORT, MCP_STABLE_PORT, McpArtifactReply, McpFacade, McpHost, McpListener, PortFuture,
    RemoteAccessManager, RemoteStore, RemoteTransport,
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    ptr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{Semaphore, oneshot};

/// Bounds the Kotlin host calls in flight, each on its own short-lived thread.
const MAX_HOST_CALLS: usize = 16;
/// How long a call waits for a slot before it is answered as busy. A call whose client left keeps
/// its slot until it finishes, so an unbounded wait would hang every client behind it.
const HOST_SLOT_WAIT: Duration = Duration::from_secs(10);

struct IngressState {
    listener: Option<McpListener>,
    local_token: Option<String>,
    remote: Option<RemoteAccessManager>,
    port: Option<u16>,
    product_version: Option<String>,
    tsnet_binary: Option<PathBuf>,
    tsnet_dns: Vec<String>,
}

impl IngressState {
    const fn new() -> Self {
        Self {
            listener: None,
            local_token: None,
            remote: None,
            port: None,
            product_version: None,
            tsnet_binary: None,
            tsnet_dns: Vec::new(),
        }
    }

    fn ensure_remote(
        &mut self,
        base_dir: &str,
        port: u16,
        product_version: &str,
        tsnet_binary: Option<PathBuf>,
    ) -> &mut RemoteAccessManager {
        self.port = Some(port);
        self.product_version = Some(product_version.to_owned());
        if let Some(binary) = tsnet_binary {
            self.tsnet_binary = Some(binary);
        }
        let base = PathBuf::from(base_dir);
        let recreate = self
            .remote
            .as_ref()
            .is_none_or(|manager| manager.store().base() != base.as_path());
        if recreate {
            let mut manager = RemoteAccessManager::new(RemoteStore::new(base));
            manager.set_tsnet_binary(self.tsnet_binary.clone());
            manager.update_tsnet_dns(self.tsnet_dns.clone());
            self.remote = Some(manager);
        } else if let Some(manager) = self.remote.as_mut() {
            manager.set_tsnet_binary(self.tsnet_binary.clone());
        }
        self.remote.as_mut().expect("remote manager initialized")
    }

    fn listener_running(&self) -> bool {
        self.listener
            .as_ref()
            .is_some_and(|listener| listener.state() == "running")
    }

    fn stop_listener(&mut self) {
        if let Some(listener) = self.listener.take() {
            listener.stop();
        }
    }

    fn reconcile_listener(&mut self) -> Result<(), DomainError> {
        let token = self.local_token.clone();
        let remote = self
            .remote
            .as_ref()
            .and_then(RemoteAccessManager::active_server);
        let remote_enabled = self
            .remote
            .as_ref()
            .is_some_and(RemoteAccessManager::is_enabled);
        if token.is_none() && !remote_enabled {
            self.stop_listener();
            return Ok(());
        }
        if let Some(listener) = &self.listener {
            if listener.state() == "running" {
                let updated = listener
                    .set_token(token.clone())
                    .and_then(|()| listener.set_remote(remote.clone()));
                if updated.is_ok() {
                    return Ok(());
                }
                self.stop_listener();
            } else {
                self.stop_listener();
            }
        }
        let port = self
            .port
            .ok_or_else(|| DomainError::invalid("MCP port is not configured"))?;
        let product_version = self
            .product_version
            .clone()
            .ok_or_else(|| DomainError::invalid("MCP product version is not configured"))?;
        let facade = kotlin_facade(product_version)?;
        let listener = McpListener::start(port, token, facade)?;
        if let Err(error) = listener.set_remote(remote) {
            listener.stop();
            return Err(error);
        }
        self.listener = Some(listener);
        Ok(())
    }

    fn reconcile_transport(&mut self) {
        let Some(port) = self.port else {
            return;
        };
        if let Some(manager) = self.remote.as_mut() {
            manager.reconcile_transport(
                port,
                Arc::new(|| {
                    if let Ok(mut state) = ingress_slot() {
                        match state.remote.as_mut() {
                            Some(manager) if !manager.is_suspended() => manager.reconcile(),
                            _ => return,
                        };
                        let _ = state.reconcile_listener();
                        state.reconcile_transport();
                    }
                }),
            );
        }
    }
}

static INGRESS: Mutex<IngressState> = Mutex::new(IngressState::new());

/// The Kotlin HostController, which submits to the APK Runtime.
pub(crate) struct KotlinMcpHost {
    permits: Arc<Semaphore>,
    slot_wait: Duration,
}

impl KotlinMcpHost {
    pub(crate) fn new() -> Self {
        Self {
            permits: Arc::new(Semaphore::new(MAX_HOST_CALLS)),
            slot_wait: HOST_SLOT_WAIT,
        }
    }

    async fn on_host_thread<T: Send + 'static>(
        &self,
        call: impl FnOnce() -> Result<T, DomainError> + Send + 'static,
    ) -> Result<T, DomainError> {
        let permit = match tokio::time::timeout(
            self.slot_wait,
            Arc::clone(&self.permits).acquire_owned(),
        )
        .await
        {
            Ok(Ok(permit)) => permit,
            Ok(Err(_)) => {
                return Err(DomainError::new(
                    ErrorCode::CapabilityUnavailable,
                    "MCP host is closed",
                ));
            }
            Err(_) => {
                return Err(DomainError::new(
                    ErrorCode::ResourceLimit,
                    "MCP host is busy: every call slot is held by a call that is still running; retry shortly",
                ));
            }
        };
        let (sender, receiver) = oneshot::channel();
        // A plain thread rather than `spawn_blocking`: the host call can block on the APK
        // Runtime's own executor, which refuses to start inside another Tokio runtime context.
        std::thread::Builder::new()
            .name("droidbridge-mcp-host".to_owned())
            .spawn(move || {
                // Client cancellation must not free capacity while this host call is still running.
                let _permit = permit;
                // A departed client drops the receiver; the reply and any descriptor close here.
                let _ = sender.send(call());
            })
            .map_err(|_| DomainError::new(ErrorCode::ResourceLimit, "MCP host thread failed"))?;
        receiver.await.map_err(|_| {
            DomainError::new(
                ErrorCode::InternalError,
                "MCP host call ended without a result",
            )
        })?
    }
}

pub(crate) fn initialize_host_bridge(env: &mut jni::Env<'_>) -> jni::errors::Result<()> {
    #[cfg(target_os = "android")]
    bridge::initialize(env)?;
    #[cfg(not(target_os = "android"))]
    let _ = env;
    Ok(())
}

pub(crate) fn kotlin_facade(
    product_version: String,
) -> Result<McpFacade<KotlinMcpHost>, DomainError> {
    McpFacade::new(KotlinMcpHost::new(), product_version)
}

impl McpHost for KotlinMcpHost {
    fn submit<'a>(&'a self, envelope: Vec<u8>) -> PortFuture<'a, Result<Vec<u8>, DomainError>> {
        Box::pin(self.on_host_thread(move || bridge::submit(&envelope)))
    }

    fn artifact_query<'a>(
        &'a self,
        query: Value,
    ) -> PortFuture<'a, Result<McpArtifactReply, DomainError>> {
        Box::pin(async move {
            let encoded = serde_json::to_vec(&query).map_err(|_| {
                DomainError::new(ErrorCode::InternalError, "artifact query encoding failed")
            })?;
            self.on_host_thread(move || bridge::query_artifacts(&encoded))
                .await
        })
    }
}

#[cfg(target_os = "android")]
mod bridge {
    use super::*;
    use jni::{
        Env, JValue, JavaVM, jni_sig, jni_str,
        objects::{Global, JByteArray},
    };
    use std::{fs, os::fd::FromRawFd, sync::OnceLock};

    static MCP_HOST_BRIDGE: OnceLock<Global<JClass<'static>>> = OnceLock::new();

    /// Resolves the bridge class on a Java thread, where the App class loader is visible.
    pub(super) fn initialize(env: &mut Env<'_>) -> jni::errors::Result<()> {
        if MCP_HOST_BRIDGE.get().is_some() {
            return Ok(());
        }
        let class = env.find_class(jni_str!(
            "com/droidbridge/standalone/runtimehost/McpHostBridge"
        ))?;
        let global = env.new_global_ref(class)?;
        let _ = MCP_HOST_BRIDGE.set(global);
        Ok(())
    }

    pub(super) fn submit(envelope: &[u8]) -> Result<Vec<u8>, DomainError> {
        let bridge = MCP_HOST_BRIDGE.get().ok_or_else(unavailable)?;
        let vm = JavaVM::singleton()
            .map_err(|_| DomainError::new(ErrorCode::InternalError, "Java VM is unavailable"))?;
        vm.attach_current_thread(|env| -> jni::errors::Result<Option<Vec<u8>>> {
            let envelope = env.byte_array_from_slice(envelope)?;
            let result = env.call_static_method(
                &**bridge,
                jni_str!("submit"),
                jni_sig!("([B)[B"),
                &[JValue::Object(envelope.as_ref())],
            );
            let result = match result {
                Ok(value) => value.into_object()?,
                Err(error) => {
                    env.exception_clear();
                    return Err(error);
                }
            };
            if result.is_null() {
                return Ok(None);
            }
            let bytes = env.cast_local::<JByteArray>(result)?;
            Ok(Some(env.convert_byte_array(&bytes)?))
        })
        .map_err(|_| DomainError::new(ErrorCode::IoError, "MCP host bridge failed"))?
        .ok_or_else(unavailable)
    }

    pub(super) fn query_artifacts(query: &[u8]) -> Result<McpArtifactReply, DomainError> {
        let bridge = MCP_HOST_BRIDGE.get().ok_or_else(unavailable)?;
        let vm = JavaVM::singleton()
            .map_err(|_| DomainError::new(ErrorCode::InternalError, "Java VM is unavailable"))?;
        let (payload, descriptor) = vm
            .attach_current_thread(
                |env| -> jni::errors::Result<(Option<Vec<u8>>, Option<fs::File>)> {
                    let query = env.byte_array_from_slice(query)?;
                    let slot = env.new_int_array(1)?;
                    slot.set_region(env, 0, &[-1])?;
                    let result = env.call_static_method(
                        &**bridge,
                        jni_str!("queryArtifacts"),
                        jni_sig!("([B[I)[B"),
                        &[
                            JValue::Object(query.as_ref()),
                            JValue::Object(slot.as_ref()),
                        ],
                    );
                    let result = match result {
                        Ok(value) => value.into_object()?,
                        Err(error) => {
                            env.exception_clear();
                            return Err(error);
                        }
                    };
                    let mut raw = [-1];
                    slot.get_region(env, 0, &mut raw)?;
                    // Owned at once, so every later failure still closes the descriptor.
                    let descriptor =
                        (raw[0] >= 0).then(|| unsafe { fs::File::from_raw_fd(raw[0]) });
                    if result.is_null() {
                        return Ok((None, descriptor));
                    }
                    let bytes = env.cast_local::<JByteArray>(result)?;
                    Ok((Some(env.convert_byte_array(&bytes)?), descriptor))
                },
            )
            .map_err(|_| DomainError::new(ErrorCode::IoError, "MCP host bridge failed"))?;
        let payload = payload.ok_or_else(unavailable)?;
        Ok(McpArtifactReply {
            payload: serde_json::from_slice(&payload).map_err(|_| {
                DomainError::new(ErrorCode::IoError, "artifact query reply is not JSON")
            })?,
            descriptor,
        })
    }

    fn unavailable() -> DomainError {
        DomainError::new(
            ErrorCode::CapabilityUnavailable,
            "authoritative Runtime host is unavailable",
        )
    }
}

#[cfg(not(target_os = "android"))]
mod bridge {
    use super::*;

    pub(super) fn submit(_envelope: &[u8]) -> Result<Vec<u8>, DomainError> {
        Err(unavailable())
    }

    pub(super) fn query_artifacts(_query: &[u8]) -> Result<McpArtifactReply, DomainError> {
        Err(unavailable())
    }

    fn unavailable() -> DomainError {
        DomainError::new(
            ErrorCode::CapabilityUnavailable,
            "the MCP host bridge requires Android",
        )
    }
}

/// Removes remote access as part of a Runtime reset, before the reset counts as done.
pub(crate) fn clear_remote_for_reset(base: &std::path::Path) -> Result<(), DomainError> {
    let mut state = ingress_slot()?;
    let cleared = match state.remote.as_mut() {
        Some(manager) if manager.store().base() == base => manager.clear(),
        _ => RemoteAccessManager::new(RemoteStore::new(base.to_path_buf())).clear(),
    };
    // A partly failed clear has already stopped what it removed.
    let _ = state.reconcile_listener();
    cleared.map_err(|_| DomainError::new(ErrorCode::IoError, "remote access was not cleared"))
}

fn ingress_slot() -> Result<std::sync::MutexGuard<'static, IngressState>, DomainError> {
    INGRESS
        .lock()
        .map_err(|_| DomainError::new(ErrorCode::InternalError, "MCP listener slot is unavailable"))
}

fn validate_port(port: jint) -> Result<u16, DomainError> {
    u16::try_from(port)
        .ok()
        .filter(|port| *port == MCP_STABLE_PORT || *port == MCP_DEBUG_PORT)
        .ok_or_else(|| DomainError::invalid("MCP port is not a build endpoint"))
}

fn start_listener(port: jint, token: String, product_version: String) -> Result<(), DomainError> {
    let port = validate_port(port)?;
    let mut state = ingress_slot()?;
    state.port = Some(port);
    state.product_version = Some(product_version);
    state.local_token = Some(token);
    state.reconcile_listener()
}

fn remote_error_json(code: &str) -> String {
    json!({"schema_version": 1, "error": code}).to_string()
}

/// Binds the build endpoint, replacing any previous listener, and returns once it is live.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeMcpStart(
    mut env: EnvUnowned,
    _class: JClass,
    port: jint,
    token: JString,
    product_version: JString,
) -> jboolean {
    match env
        .with_env(|owned| -> jni::errors::Result<jboolean> {
            initialize_host_bridge(owned)?;
            let token = token.mutf8_chars(owned)?.to_str().into_owned();
            let product_version = product_version.mutf8_chars(owned)?.to_str().into_owned();
            Ok(if start_listener(port, token, product_version).is_ok() {
                JNI_TRUE
            } else {
                JNI_FALSE
            })
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => JNI_FALSE,
    }
}

/// Replaces the accepted bearer token; the next admitted request sees only the new token.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeMcpSetToken(
    mut env: EnvUnowned,
    _class: JClass,
    token: JString,
) -> jboolean {
    match env
        .with_env(|owned| -> jni::errors::Result<jboolean> {
            let token = token.mutf8_chars(owned)?.to_str().into_owned();
            let updated = ingress_slot().and_then(|mut state| {
                if state.local_token.is_some() {
                    state.local_token = Some(token.clone());
                    if let Some(listener) = &state.listener {
                        listener.set_token(Some(token))?;
                    }
                }
                Ok(())
            });
            Ok(if updated.is_ok() { JNI_TRUE } else { JNI_FALSE })
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => JNI_FALSE,
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeMcpStop(
    _env: EnvUnowned,
    _class: JClass,
) -> jboolean {
    match ingress_slot() {
        Ok(mut state) => {
            state.local_token = None;
            if state.reconcile_listener().is_ok() {
                JNI_TRUE
            } else {
                state.stop_listener();
                JNI_FALSE
            }
        }
        Err(_) => JNI_FALSE,
    }
}

/// The observed Local MCP listener: `stopped`, `running`, or `failed` when its slot cannot be read.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeMcpState(
    mut env: EnvUnowned,
    _class: JClass,
) -> jstring {
    match env
        .with_env(|owned| -> jni::errors::Result<jstring> {
            let state = match ingress_slot() {
                Ok(state) => state
                    .listener
                    .as_ref()
                    .map_or("stopped", McpListener::local_state),
                Err(_) => "failed",
            };
            Ok(owned.new_string(state)?.into_raw())
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => ptr::null_mut(),
    }
}

/// Epoch milliseconds of the last call an agent made to Local MCP with the token, 0 before the
/// first one since the listener started, or -1 when the listener slot cannot be read.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeMcpLastCall(
    _env: EnvUnowned,
    _class: JClass,
) -> jlong {
    match ingress_slot() {
        Ok(state) => state
            .listener
            .as_ref()
            .and_then(McpListener::last_local_call_ms)
            .map_or(0, |ms| jlong::try_from(ms).unwrap_or(jlong::MAX)),
        Err(_) => -1,
    }
}

fn optional_path(owned: &mut jni::Env<'_>, value: JString) -> jni::errors::Result<Option<PathBuf>> {
    if value.is_null() {
        return Ok(None);
    }
    let raw = value.mutf8_chars(owned)?.to_str().into_owned();
    Ok((!raw.is_empty()).then(|| PathBuf::from(raw)))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeRemoteSettings(
    mut env: EnvUnowned,
    _class: JClass,
    base_dir: JString,
    port: jint,
    product_version: JString,
    tsnet_binary: JString,
) -> jstring {
    match env
        .with_env(|owned| -> jni::errors::Result<jstring> {
            let base_dir = base_dir.mutf8_chars(owned)?.to_str().into_owned();
            let product_version = product_version.mutf8_chars(owned)?.to_str().into_owned();
            let tsnet_binary = optional_path(owned, tsnet_binary)?;
            let reply = match validate_port(port).and_then(|port| Ok((port, ingress_slot()?))) {
                Ok((port, mut state)) => {
                    let listener_running = state.listener_running();
                    state
                        .ensure_remote(&base_dir, port, &product_version, tsnet_binary)
                        .settings_json(listener_running, port)
                        .to_string()
                }
                Err(_) => remote_error_json("IO_ERROR"),
            };
            Ok(owned.new_string(reply)?.into_raw())
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeRemoteConfigure(
    mut env: EnvUnowned,
    _class: JClass,
    base_dir: JString,
    port: jint,
    product_version: JString,
    tsnet_binary: JString,
    transport: JString,
    public_url: JString,
    device_name: JString,
) -> jstring {
    match env
        .with_env(|owned| -> jni::errors::Result<jstring> {
            initialize_host_bridge(owned)?;
            let base_dir = base_dir.mutf8_chars(owned)?.to_str().into_owned();
            let product_version = product_version.mutf8_chars(owned)?.to_str().into_owned();
            let tsnet_binary = optional_path(owned, tsnet_binary)?;
            let transport_raw = transport.mutf8_chars(owned)?.to_str().into_owned();
            let public_url = public_url.mutf8_chars(owned)?.to_str().into_owned();
            let device_name = device_name.mutf8_chars(owned)?.to_str().into_owned();
            let reply = match (
                RemoteTransport::from_wire(&transport_raw),
                validate_port(port).and_then(|port| Ok((port, ingress_slot()?))),
            ) {
                (None, _) => remote_error_json("INVALID_TRANSPORT"),
                (Some(transport), Ok((port, mut state))) => {
                    let configured = state
                        .ensure_remote(&base_dir, port, &product_version, tsnet_binary.clone())
                        .configure(transport, &public_url, "", &device_name);
                    match configured {
                        Ok(settings) => {
                            let _ = state.reconcile_listener();
                            state.reconcile_transport();
                            let listener_running = state.listener_running();
                            state
                                .ensure_remote(&base_dir, port, &product_version, tsnet_binary)
                                .status_json(Some(settings), listener_running, port)
                                .to_string()
                        }
                        Err(code) => remote_error_json(code),
                    }
                }
                (_, Err(_)) => remote_error_json("IO_ERROR"),
            };
            Ok(owned.new_string(reply)?.into_raw())
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeRemotePair(
    mut env: EnvUnowned,
    _class: JClass,
    base_dir: JString,
    port: jint,
    product_version: JString,
    tsnet_binary: JString,
) -> jstring {
    match env
        .with_env(|owned| -> jni::errors::Result<jstring> {
            initialize_host_bridge(owned)?;
            let base_dir = base_dir.mutf8_chars(owned)?.to_str().into_owned();
            let product_version = product_version.mutf8_chars(owned)?.to_str().into_owned();
            let tsnet_binary = optional_path(owned, tsnet_binary)?;
            let reply = match validate_port(port).and_then(|port| Ok((port, ingress_slot()?))) {
                Ok((port, mut state)) => {
                    let listener_running = state.listener_running();
                    let paired = state
                        .ensure_remote(&base_dir, port, &product_version, tsnet_binary.clone())
                        .start_pairing();
                    match paired {
                        Ok((settings, session)) => state
                            .ensure_remote(&base_dir, port, &product_version, tsnet_binary)
                            .pairing_reply_json(settings, listener_running, port, &session)
                            .to_string(),
                        Err(code) => remote_error_json(code),
                    }
                }
                Err(_) => remote_error_json("IO_ERROR"),
            };
            Ok(owned.new_string(reply)?.into_raw())
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeRemoteSetEnabled(
    mut env: EnvUnowned,
    _class: JClass,
    base_dir: JString,
    port: jint,
    product_version: JString,
    tsnet_binary: JString,
    enabled: jboolean,
) -> jstring {
    match env
        .with_env(|owned| -> jni::errors::Result<jstring> {
            initialize_host_bridge(owned)?;
            let base_dir = base_dir.mutf8_chars(owned)?.to_str().into_owned();
            let product_version = product_version.mutf8_chars(owned)?.to_str().into_owned();
            let tsnet_binary = optional_path(owned, tsnet_binary)?;
            let enabled = enabled != JNI_FALSE;
            let reply = match validate_port(port).and_then(|port| Ok((port, ingress_slot()?))) {
                Ok((port, mut state)) => {
                    let updated = state
                        .ensure_remote(&base_dir, port, &product_version, tsnet_binary.clone())
                        .set_enabled(enabled);
                    match updated {
                        Ok(settings) => {
                            let _ = state.reconcile_listener();
                            state.reconcile_transport();
                            let listener_running = state.listener_running();
                            state
                                .ensure_remote(&base_dir, port, &product_version, tsnet_binary)
                                .status_json(Some(settings), listener_running, port)
                                .to_string()
                        }
                        Err(code) => remote_error_json(code),
                    }
                }
                Err(_) => remote_error_json("IO_ERROR"),
            };
            Ok(owned.new_string(reply)?.into_raw())
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeRemoteRevoke(
    mut env: EnvUnowned,
    _class: JClass,
    base_dir: JString,
    port: jint,
    product_version: JString,
    tsnet_binary: JString,
    client_id: JString,
) -> jstring {
    match env
        .with_env(|owned| -> jni::errors::Result<jstring> {
            let base_dir = base_dir.mutf8_chars(owned)?.to_str().into_owned();
            let product_version = product_version.mutf8_chars(owned)?.to_str().into_owned();
            let tsnet_binary = optional_path(owned, tsnet_binary)?;
            let client_id = client_id.mutf8_chars(owned)?.to_str().into_owned();
            let reply = match validate_port(port).and_then(|port| Ok((port, ingress_slot()?))) {
                Ok((port, mut state)) => {
                    let listener_running = state.listener_running();
                    let manager =
                        state.ensure_remote(&base_dir, port, &product_version, tsnet_binary);
                    match manager.revoke(&client_id) {
                        Ok(settings) => manager
                            .status_json(settings, listener_running, port)
                            .to_string(),
                        Err(code) => remote_error_json(code),
                    }
                }
                Err(_) => remote_error_json("IO_ERROR"),
            };
            Ok(owned.new_string(reply)?.into_raw())
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeRemoteRename(
    mut env: EnvUnowned,
    _class: JClass,
    base_dir: JString,
    port: jint,
    product_version: JString,
    tsnet_binary: JString,
    client_id: JString,
    name: JString,
) -> jstring {
    match env
        .with_env(|owned| -> jni::errors::Result<jstring> {
            let base_dir = base_dir.mutf8_chars(owned)?.to_str().into_owned();
            let product_version = product_version.mutf8_chars(owned)?.to_str().into_owned();
            let tsnet_binary = optional_path(owned, tsnet_binary)?;
            let client_id = client_id.mutf8_chars(owned)?.to_str().into_owned();
            let name = name.mutf8_chars(owned)?.to_str().into_owned();
            let reply = match validate_port(port).and_then(|port| Ok((port, ingress_slot()?))) {
                Ok((port, mut state)) => {
                    let listener_running = state.listener_running();
                    let manager =
                        state.ensure_remote(&base_dir, port, &product_version, tsnet_binary);
                    match manager.rename(&client_id, &name) {
                        Ok(settings) => manager
                            .status_json(settings, listener_running, port)
                            .to_string(),
                        Err(code) => remote_error_json(code),
                    }
                }
                Err(_) => remote_error_json("IO_ERROR"),
            };
            Ok(owned.new_string(reply)?.into_raw())
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeRemoteClear(
    mut env: EnvUnowned,
    _class: JClass,
    base_dir: JString,
    port: jint,
    product_version: JString,
    tsnet_binary: JString,
) -> jstring {
    match env
        .with_env(|owned| -> jni::errors::Result<jstring> {
            let base_dir = base_dir.mutf8_chars(owned)?.to_str().into_owned();
            let product_version = product_version.mutf8_chars(owned)?.to_str().into_owned();
            let tsnet_binary = optional_path(owned, tsnet_binary)?;
            let reply = match validate_port(port).and_then(|port| Ok((port, ingress_slot()?))) {
                Ok((port, mut state)) => {
                    let cleared = state
                        .ensure_remote(&base_dir, port, &product_version, tsnet_binary.clone())
                        .clear();
                    // A partly failed clear has already stopped what it removed.
                    let _ = state.reconcile_listener();
                    match cleared {
                        Ok(()) => {
                            let listener_running = state.listener_running();
                            state
                                .ensure_remote(&base_dir, port, &product_version, tsnet_binary)
                                .status_json(None, listener_running, port)
                                .to_string()
                        }
                        Err(code) => remote_error_json(code),
                    }
                }
                Err(_) => remote_error_json("IO_ERROR"),
            };
            Ok(owned.new_string(reply)?.into_raw())
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeRemoteRestore(
    mut env: EnvUnowned,
    _class: JClass,
    base_dir: JString,
    port: jint,
    product_version: JString,
    tsnet_binary: JString,
) -> jboolean {
    match env
        .with_env(|owned| -> jni::errors::Result<jboolean> {
            initialize_host_bridge(owned)?;
            let base_dir = base_dir.mutf8_chars(owned)?.to_str().into_owned();
            let product_version = product_version.mutf8_chars(owned)?.to_str().into_owned();
            let tsnet_binary = optional_path(owned, tsnet_binary)?;
            let active = match validate_port(port).and_then(|port| Ok((port, ingress_slot()?))) {
                Ok((port, mut state)) => {
                    let enabled = {
                        let manager =
                            state.ensure_remote(&base_dir, port, &product_version, tsnet_binary);
                        manager.reconcile();
                        manager.is_enabled()
                    };
                    if enabled {
                        let ok = state.reconcile_listener().is_ok() && state.listener_running();
                        state.reconcile_transport();
                        ok
                    } else {
                        let _ = state.reconcile_listener();
                        state.reconcile_transport();
                        false
                    }
                }
                Err(_) => false,
            };
            Ok(if active { JNI_TRUE } else { JNI_FALSE })
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => JNI_FALSE,
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeRemoteUpdateDns(
    mut env: EnvUnowned,
    _class: JClass,
    servers_csv: JString,
) -> jboolean {
    match env
        .with_env(|owned| -> jni::errors::Result<jboolean> {
            let csv = servers_csv.mutf8_chars(owned)?.to_str().into_owned();
            let servers = csv
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>();
            let ok = ingress_slot()
                .map(|mut state| {
                    state.tsnet_dns = servers.clone();
                    if let Some(manager) = state.remote.as_mut() {
                        manager.update_tsnet_dns(servers);
                    }
                })
                .is_ok();
            Ok(if ok { JNI_TRUE } else { JNI_FALSE })
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => JNI_FALSE,
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeRemoteSuspend(
    _env: EnvUnowned,
    _class: JClass,
) -> jboolean {
    match ingress_slot() {
        Ok(mut state) => {
            if let Some(manager) = state.remote.as_mut() {
                manager.suspend();
            }
            if state.reconcile_listener().is_ok() {
                JNI_TRUE
            } else {
                state.stop_listener();
                JNI_FALSE
            }
        }
        Err(_) => JNI_FALSE,
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeRemoteIsEnabled(
    mut env: EnvUnowned,
    _class: JClass,
    base_dir: JString,
) -> jboolean {
    match env
        .with_env(|owned| -> jni::errors::Result<jboolean> {
            let base_dir = base_dir.mutf8_chars(owned)?.to_str().into_owned();
            let enabled = RemoteStore::new(PathBuf::from(base_dir))
                .read()
                .ok()
                .flatten()
                .is_some_and(|settings| settings.enabled);
            Ok(if enabled { JNI_TRUE } else { JNI_FALSE })
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => JNI_FALSE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    #[derive(Debug)]
    struct DropTracked(Arc<AtomicBool>, Option<oneshot::Sender<()>>);

    impl Drop for DropTracked {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
            if let Some(finished) = self.1.take() {
                let _ = finished.send(());
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancelled_client_keeps_slot_until_worker_and_reply_are_finished() {
        let host = Arc::new(KotlinMcpHost {
            permits: Arc::new(Semaphore::new(1)),
            slot_wait: Duration::from_secs(5),
        });
        let (started, ready) = oneshot::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let (finished, ended) = oneshot::channel();
        let reply_dropped = Arc::new(AtomicBool::new(false));
        let worker_dropped = Arc::clone(&reply_dropped);
        let first_host = Arc::clone(&host);
        let first = tokio::spawn(async move {
            first_host
                .on_host_thread(move || {
                    let _ = started.send(());
                    let result = blocked.recv_timeout(Duration::from_secs(5));
                    result.expect("test must release the host worker");
                    Ok(DropTracked(worker_dropped, Some(finished)))
                })
                .await
        });
        tokio::time::timeout(Duration::from_secs(2), ready)
            .await
            .expect("host worker must start")
            .expect("worker must signal its start");

        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        let occupied_after_client_cancel = host.permits.available_permits() == 0;

        release.send(()).expect("host worker must still be running");
        tokio::time::timeout(Duration::from_secs(2), ended)
            .await
            .expect("worker must finish")
            .expect("worker must signal completion");
        let next = tokio::time::timeout(Duration::from_secs(2), host.on_host_thread(|| Ok(42)))
            .await
            .expect("a completed worker must release its slot")
            .expect("the next host call must complete");

        assert_eq!(next, 42);
        assert!(reply_dropped.load(Ordering::SeqCst));
        assert!(
            occupied_after_client_cancel,
            "client cancellation released a slot while its worker was still running"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_call_that_finds_every_slot_held_is_answered_busy_and_the_held_call_is_untouched() {
        let host = Arc::new(KotlinMcpHost {
            permits: Arc::new(Semaphore::new(1)),
            slot_wait: Duration::from_millis(150),
        });
        let (started, ready) = oneshot::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let held_host = Arc::clone(&host);
        let held = tokio::spawn(async move {
            held_host
                .on_host_thread(move || {
                    let _ = started.send(());
                    blocked
                        .recv_timeout(Duration::from_secs(5))
                        .expect("test must release the host worker");
                    Ok(7)
                })
                .await
        });
        tokio::time::timeout(Duration::from_secs(2), ready)
            .await
            .expect("host worker must start")
            .expect("worker must signal its start");

        let waited = std::time::Instant::now();
        let busy = host.on_host_thread(|| Ok(1)).await.unwrap_err();
        assert_eq!(busy.code, ErrorCode::ResourceLimit);
        assert!(busy.reason.contains("busy"), "{}", busy.reason);
        assert!(waited.elapsed() >= Duration::from_millis(100));
        assert!(waited.elapsed() < Duration::from_secs(3));

        // The call that holds the slot is not cancelled: it finishes with its own answer, and
        // only then does the slot take another call.
        release.send(()).expect("host worker must still be running");
        assert_eq!(held.await.unwrap().unwrap(), 7);
        let next = tokio::time::timeout(Duration::from_secs(2), host.on_host_thread(|| Ok(42)))
            .await
            .expect("a finished worker must release its slot")
            .unwrap();
        assert_eq!(next, 42);
    }

    #[tokio::test]
    async fn failed_host_call_releases_its_slot() {
        let host = KotlinMcpHost {
            permits: Arc::new(Semaphore::new(1)),
            slot_wait: Duration::from_secs(5),
        };
        let result = host
            .on_host_thread(|| {
                Err::<(), _>(DomainError::new(ErrorCode::IoError, "test host failure"))
            })
            .await;
        assert_eq!(result.unwrap_err().code, ErrorCode::IoError);
        let next = tokio::time::timeout(Duration::from_secs(2), host.on_host_thread(|| Ok(42)))
            .await
            .expect("a failed host call must release its slot")
            .unwrap();
        assert_eq!(next, 42);
    }
}
