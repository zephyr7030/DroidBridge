//! The agent connections of the APK `:runtime` process. The connections themselves are the shared
//! Runtime ones; their tool calls and artifact queries go to the Kotlin HostController, the single
//! path to the authoritative Runtime host.

use contract::ErrorCode;
use domain::DomainError;
use jni::{
    EnvUnowned, Outcome,
    objects::{JClass, JString},
    sys::{JNI_FALSE, JNI_TRUE, jboolean, jint, jlong, jstring},
};
use runtime::{
    ActivityLog, AgentConnection, AgentConnections, ConnectionsConfig, MCP_DEBUG_PORT,
    MCP_STABLE_PORT, McpArtifactReply, McpHost, PauseHold, PortFuture, RemoteAccessManager,
    RemoteStore, SealedApiKey, StopChoice, TunnelKeySeal,
};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    ptr,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::sync::{Semaphore, oneshot};

/// Bounds the Kotlin host calls in flight, each on its own short-lived thread.
const MAX_HOST_CALLS: usize = 16;
/// How long a call waits for a slot before it is answered as busy. A call whose client left keeps
/// its slot until it finishes, so an unbounded wait would hang every client behind it.
const HOST_SLOT_WAIT: Duration = Duration::from_secs(10);

static CONNECTIONS: OnceLock<AgentConnections<KotlinMcpHost>> = OnceLock::new();

/// The Kotlin HostController, which submits to the APK Runtime.
#[derive(Clone)]
struct KotlinMcpHost {
    permits: Arc<Semaphore>,
    slot_wait: Duration,
}

impl KotlinMcpHost {
    fn new() -> Self {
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

/// Seals the tunnel's API key in the Android keystore.
struct KotlinTunnelKeySeal;

impl TunnelKeySeal for KotlinTunnelKeySeal {
    fn seal(&self, tunnel_id: &str, api_key: &str) -> Result<SealedApiKey, DomainError> {
        bridge::tunnel_key("seal", tunnel_id, api_key, "")?
            .split_once('.')
            .map(|(ciphertext, iv)| SealedApiKey {
                ciphertext: ciphertext.to_owned(),
                iv: iv.to_owned(),
            })
            .ok_or_else(|| DomainError::new(ErrorCode::InternalError, "sealed API key is invalid"))
    }

    fn open(&self, tunnel_id: &str, sealed: &SealedApiKey) -> Result<String, DomainError> {
        bridge::tunnel_key("open", tunnel_id, &sealed.ciphertext, &sealed.iv)
    }

    fn forget(&self) -> Result<(), DomainError> {
        bridge::tunnel_key("forget", "", "", "").map(|_| ())
    }
}

#[cfg(target_os = "android")]
mod bridge {
    use super::*;
    use jni::{
        Env, JValue, JavaVM, jni_sig, jni_str,
        objects::{Global, JByteArray},
    };
    use std::{fs, os::fd::FromRawFd};

    static MCP_HOST_BRIDGE: OnceLock<Global<JClass<'static>>> = OnceLock::new();
    static TUNNEL_KEY_SEAL: OnceLock<Global<JClass<'static>>> = OnceLock::new();

    /// Resolves the bridge classes on a Java thread, where the App class loader is visible.
    pub(super) fn initialize(env: &mut Env<'_>) -> jni::errors::Result<()> {
        if MCP_HOST_BRIDGE.get().is_some() {
            return Ok(());
        }
        let class = env.find_class(jni_str!(
            "com/droidbridge/standalone/runtimehost/McpHostBridge"
        ))?;
        let global = env.new_global_ref(class)?;
        let _ = MCP_HOST_BRIDGE.set(global);
        let class = env.find_class(jni_str!(
            "com/droidbridge/standalone/runtimehost/AndroidTunnelKeySeal"
        ))?;
        let global = env.new_global_ref(class)?;
        let _ = TUNNEL_KEY_SEAL.set(global);
        Ok(())
    }

    pub(super) fn tunnel_key(
        operation: &str,
        tunnel_id: &str,
        value: &str,
        iv: &str,
    ) -> Result<String, DomainError> {
        let failed = || DomainError::new(ErrorCode::IoError, "Android keystore refused the key");
        let seal = TUNNEL_KEY_SEAL.get().ok_or_else(failed)?;
        let vm = JavaVM::singleton().map_err(|_| failed())?;
        vm.attach_current_thread(|env| -> jni::errors::Result<Option<String>> {
            let arguments = [
                env.new_string(operation)?,
                env.new_string(tunnel_id)?,
                env.new_string(value)?,
                env.new_string(iv)?,
            ];
            let result = env.call_static_method(
                &**seal,
                jni_str!("run"),
                jni_sig!(
                    "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"
                ),
                &[
                    JValue::Object(arguments[0].as_ref()),
                    JValue::Object(arguments[1].as_ref()),
                    JValue::Object(arguments[2].as_ref()),
                    JValue::Object(arguments[3].as_ref()),
                ],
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
            let text = env.cast_local::<JString>(result)?;
            Ok(Some(text.mutf8_chars(env)?.to_str().into_owned()))
        })
        .map_err(|_| failed())?
        .ok_or_else(failed)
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

    pub(super) fn initialize(_env: &mut jni::Env<'_>) -> jni::errors::Result<()> {
        Ok(())
    }

    pub(super) fn tunnel_key(
        _operation: &str,
        _tunnel_id: &str,
        _value: &str,
        _iv: &str,
    ) -> Result<String, DomainError> {
        Err(unavailable())
    }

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

/// What the user stops an agent on the main screen with.
pub(crate) fn stop_choice() -> StopChoice {
    CONNECTIONS.get().map_or(
        StopChoice {
            button: true,
            volume_keys: true,
        },
        AgentConnections::stop_choice,
    )
}

/// Goes on by itself: a step that cannot be broken off may take a while to end.
async fn end_all_work(core: crate::ApkCore, hold: PauseHold) {
    if let Err(error) = runtime::end_all_work(core, hold).await {
        eprintln!(
            "DroidBridge: the pause did not end everything: {:?} {}",
            error.code, error.reason
        );
    }
}

/// Removes remote access and the activity log as part of a Runtime reset, before the reset counts as done.
pub(crate) fn clear_for_reset(base: &Path) -> Result<(), DomainError> {
    let failed = match CONNECTIONS.get() {
        Some(connections) => connections.clear_for_reset().get("error").is_some(),
        None => {
            let remote = RemoteAccessManager::new(RemoteStore::new(base.to_path_buf())).clear();
            let activity = ActivityLog::new(base).clear();
            remote.is_err() || activity.is_err()
        }
    };
    if failed {
        return Err(DomainError::new(
            ErrorCode::IoError,
            "remote access or the activity log was not cleared",
        ));
    }
    Ok(())
}

fn build_port(port: jint) -> Option<u16> {
    u16::try_from(port)
        .ok()
        .filter(|port| *port == MCP_STABLE_PORT || *port == MCP_DEBUG_PORT)
}

fn connection(index: jint) -> Option<AgentConnection> {
    AgentConnection::ALL
        .into_iter()
        .find(|connection| *connection as jint == index)
}

/// Prepares the connections of this process once; none is served yet.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeConnectionsOpen(
    mut env: EnvUnowned,
    _class: JClass,
    base: JString,
    port: jint,
    product_version: JString,
    tsnet_binary: JString,
) -> jboolean {
    match env
        .with_env(|owned| -> jni::errors::Result<jboolean> {
            bridge::initialize(owned)?;
            let base = base.mutf8_chars(owned)?.to_str().into_owned();
            let product_version = product_version.mutf8_chars(owned)?.to_str().into_owned();
            let tsnet_binary = tsnet_binary.mutf8_chars(owned)?.to_str().into_owned();
            let Some(port) = build_port(port) else {
                return Ok(JNI_FALSE);
            };
            CONNECTIONS.get_or_init(|| {
                AgentConnections::new(ConnectionsConfig {
                    base: PathBuf::from(base),
                    port,
                    product_version,
                    tunnel_key_seal: Some(Arc::new(KotlinTunnelKeySeal)),
                    tsnet_binary: Some(PathBuf::from(tsnet_binary)),
                    cloudflared: None,
                })
            });
            Ok(JNI_TRUE)
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => JNI_FALSE,
    }
}

/// Runs one operation of the interface; null for a name that is not one of its operations.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeConnectionsCall(
    mut env: EnvUnowned,
    _class: JClass,
    operation: JString,
    payload: JString,
) -> jstring {
    match env
        .with_env(|owned| -> jni::errors::Result<jstring> {
            let operation = operation.mutf8_chars(owned)?.to_str().into_owned();
            let payload = payload.mutf8_chars(owned)?.to_str().into_owned();
            // Without a Runtime nothing runs.
            let hold = (operation == runtime::PAUSE_SET)
                .then(|| crate::with_host(|host| Ok(host.core.hold_for_pause())).ok()?)
                .flatten();
            let reply = CONNECTIONS.get().and_then(|connections| {
                let payload = serde_json::from_str(&payload).ok()?;
                connections.handle(&operation, &payload)
            });
            if operation == runtime::STOP_CONTROLS_SET {
                // Without a Runtime no agent is at work.
                let _ = crate::with_host(|host| runtime::stop_choice_changed(&host.core));
            }
            if let Some(hold) = hold
                && reply.as_ref().is_some_and(|reply| reply["paused"] == true)
            {
                let _ = crate::with_host(|host| {
                    host.async_runtime
                        .spawn(end_all_work(host.core.clone(), hold));
                    Ok(())
                });
            }
            match reply {
                Some(reply) => Ok(owned.new_string(reply.to_string())?.into_raw()),
                None => Ok(ptr::null_mut()),
            }
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => ptr::null_mut(),
    }
}

/// Serves one connection whose foreground keeper is in place.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeConnectionServe(
    _env: EnvUnowned,
    _class: JClass,
    index: jint,
) {
    if let Some((connections, connection)) = CONNECTIONS.get().zip(connection(index)) {
        connections.serve(connection, KotlinMcpHost::new());
    }
}

/// Stops one connection and leaves its setting. `rejected` says that Android refused the
/// foreground start it needs, which an enabled connection then reports.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeConnectionWithhold(
    _env: EnvUnowned,
    _class: JClass,
    index: jint,
    rejected: jboolean,
) {
    if let Some((connections, connection)) = CONNECTIONS.get().zip(connection(index)) {
        let reason = (rejected != JNI_FALSE).then_some("FGS_START_REJECTED");
        connections.withhold(connection, reason);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeConnectionWanted(
    _env: EnvUnowned,
    _class: JClass,
    index: jint,
) -> jboolean {
    CONNECTIONS
        .get()
        .zip(connection(index))
        .is_some_and(|(connections, connection)| connections.is_wanted(connection))
}

/// Whether the connection runs or waits for something it will run on, and so needs its keeper.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeConnectionHeld(
    _env: EnvUnowned,
    _class: JClass,
    index: jint,
) -> jboolean {
    CONNECTIONS
        .get()
        .zip(connection(index))
        .is_some_and(|(connections, connection)| connections.is_held(connection))
}

/// The handle of the default network, or 0 while there is none.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeConnectionsNetwork(
    _env: EnvUnowned,
    _class: JClass,
    handle: jlong,
) {
    if let Some(connections) = CONNECTIONS.get() {
        connections.default_network((handle != 0).then(|| handle.to_string()));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeConnectionsDns(
    mut env: EnvUnowned,
    _class: JClass,
    servers_csv: JString,
) {
    let _ = env
        .with_env(|owned| -> jni::errors::Result<()> {
            let csv = servers_csv.mutf8_chars(owned)?.to_str().into_owned();
            if let Some(connections) = CONNECTIONS.get() {
                connections.update_dns(
                    csv.split(',')
                        .filter(|server| !server.is_empty())
                        .map(str::to_owned)
                        .collect(),
                );
            }
            Ok(())
        })
        .into_outcome();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_droidbridge_standalone_runtimehost_NativeRuntime_nativeTunnelDiagnostics(
    mut env: EnvUnowned,
    _class: JClass,
) -> jstring {
    match env
        .with_env(|owned| -> jni::errors::Result<jstring> {
            match CONNECTIONS.get() {
                Some(connections) => Ok(owned
                    .new_string(connections.tunnel_diagnostics().to_string())?
                    .into_raw()),
                None => Ok(ptr::null_mut()),
            }
        })
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => ptr::null_mut(),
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
