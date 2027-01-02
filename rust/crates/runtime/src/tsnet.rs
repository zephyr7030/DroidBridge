//! Bounded subprocess supervisor for the embedded Go `tsnet` reverse-proxy helper.
//!
//! The helper handles only Tailscale/Funnel TLS termination and Host-preserving HTTP forwarding to
//! the local loopback `McpListener`; all OAuth 2.1, PIN, token and MCP authority remains in Rust.

use crate::{StartLine, StartLog};
use serde::Deserialize;
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const STOP_GRACE: Duration = Duration::from_secs(2);
const STOP_POLL: Duration = Duration::from_millis(25);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TsnetMode {
    Funnel,
    Tailnet,
}

impl TsnetMode {
    pub fn as_arg(self) -> &'static str {
        match self {
            Self::Funnel => "funnel",
            Self::Tailnet => "tailnet",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TsnetPhase {
    Starting,
    NeedsLogin,
    FunnelUnavailable,
    Running,
    Stopped,
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TsnetStatus {
    pub phase: TsnetPhase,
    pub auth_url: Option<String>,
    pub enable_url: Option<String>,
    pub origin: Option<String>,
    pub detail: Option<String>,
}

impl Default for TsnetStatus {
    fn default() -> Self {
        Self {
            phase: TsnetPhase::Starting,
            auth_url: None,
            enable_url: None,
            origin: None,
            detail: None,
        }
    }
}

#[derive(Deserialize)]
struct HelperEvent {
    event: String,
    #[serde(default)]
    origin: Option<String>,
    #[serde(default)]
    auth_url: Option<String>,
    #[serde(default)]
    enable_url: Option<String>,
    #[serde(default)]
    detail: Option<String>,
}

/// What the helper is started for; a change of any part needs another helper.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TsnetRoute {
    pub mode: TsnetMode,
    pub hostname: String,
    /// The loopback listener it forwards to.
    pub target: String,
}

/// Owns one running `tsnet` helper child process and guarantees bounded cleanup on stop or drop.
pub struct TsnetHandle {
    route: TsnetRoute,
    child: Mutex<Option<Child>>,
    stdin: Mutex<Option<ChildStdin>>,
    status: Arc<Mutex<TsnetStatus>>,
    log: Arc<Mutex<StartLog>>,
    stopping: Arc<AtomicBool>,
    reader: Option<JoinHandle<()>>,
}

impl TsnetHandle {
    pub fn start(
        binary: &Path,
        state_dir: &Path,
        route: TsnetRoute,
        dns_servers: &[String],
        on_running: Arc<dyn Fn() + Send + Sync>,
        on_exit: Box<dyn FnOnce(bool) + Send>,
    ) -> Result<Self, String> {
        if !binary.is_file() {
            return Err("tsnet helper binary is unavailable".to_owned());
        }
        let mut command = Command::new(binary);
        command
            .arg("--state-dir")
            .arg(state_dir)
            .arg("--target")
            .arg(&route.target)
            .arg("--mode")
            .arg(route.mode.as_arg())
            .arg("--hostname")
            .arg(&route.hostname);
        if !dns_servers.is_empty() {
            command.arg("--dns").arg(dns_servers.join(","));
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        let mut child = command
            .spawn()
            .map_err(|error| format!("cannot start tsnet helper: {error}"))?;
        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "tsnet helper stdout unavailable".to_owned())?;
        let status = Arc::new(Mutex::new(TsnetStatus::default()));
        let stopping = Arc::new(AtomicBool::new(false));
        let log = Arc::new(Mutex::new(StartLog::default()));
        let log_for_reader = Arc::clone(&log);
        let status_for_reader = Arc::clone(&status);
        let status_at_exit = Arc::clone(&status);
        let stopping_for_reader = Arc::clone(&stopping);
        let reader = thread::Builder::new()
            .name("droidbridge-tsnet-reader".to_owned())
            .spawn(move || {
                let exited = read_events(
                    stdout,
                    status_for_reader,
                    &log_for_reader,
                    stopping_for_reader,
                    on_running,
                );
                if exited {
                    // Off the reader thread, which a replacement of this handle joins.
                    let _ = thread::Builder::new()
                        .name("droidbridge-tsnet-exit".to_owned())
                        .spawn(move || {
                            let served = status_at_exit
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .origin
                                .is_some();
                            on_exit(served);
                        });
                }
            })
            .map_err(|error| format!("cannot watch tsnet helper: {error}"))?;

        Ok(Self {
            route,
            child: Mutex::new(Some(child)),
            stdin: Mutex::new(stdin),
            status,
            log,
            stopping,
            reader: Some(reader),
        })
    }

    pub fn route(&self) -> &TsnetRoute {
        &self.route
    }

    pub fn status(&self) -> TsnetStatus {
        self.status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn log(&self) -> Vec<StartLine> {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .lines()
    }

    /// The address it is reached at now, once it serves there.
    pub fn running_origin(&self) -> Option<String> {
        let status = self.status();
        status
            .origin
            .filter(|_| status.phase == TsnetPhase::Running)
    }

    pub fn is_failed(&self) -> bool {
        matches!(
            self.status().phase,
            TsnetPhase::Failed | TsnetPhase::Stopped
        )
    }

    pub fn update_dns(&self, servers: &[String]) {
        let payload = json!({"cmd": "set_dns", "servers": servers}).to_string();
        let mut guard = self.stdin.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(stdin) = guard.as_mut() {
            let _ = stdin.write_all(payload.as_bytes());
            let _ = stdin.write_all(b"\n");
            let _ = stdin.flush();
        }
    }

    fn shutdown(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        {
            let mut guard = self.stdin.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(mut stdin) = guard.take() {
                let _ = stdin.write_all(b"{\"cmd\":\"stop\"}\n");
                let _ = stdin.flush();
            }
        }
        {
            let mut guard = self.child.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(mut child) = guard.take() {
                let deadline = Instant::now() + STOP_GRACE;
                loop {
                    match child.try_wait() {
                        Ok(Some(_)) => break,
                        Ok(None) if Instant::now() < deadline => thread::sleep(STOP_POLL),
                        _ => {
                            let _ = child.kill();
                            let _ = child.wait();
                            break;
                        }
                    }
                }
            }
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Drop for TsnetHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Follows the helper until its output ends; whether it ended without being asked to is returned.
fn read_events(
    stdout: impl std::io::Read,
    status: Arc<Mutex<TsnetStatus>>,
    log: &Mutex<StartLog>,
    stopping: Arc<AtomicBool>,
    on_running: Arc<dyn Fn() + Send + Sync>,
) -> bool {
    let reader = BufReader::new(stdout);
    for line in reader.lines() {
        let Ok(line) = line else {
            break;
        };
        let Ok(event) = serde_json::from_str::<HelperEvent>(&line) else {
            continue;
        };
        if let Some(detail) = &event.detail {
            log.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .add(detail, event.event != "log");
        }
        let mut running = false;
        {
            let mut current = status.lock().unwrap_or_else(PoisonError::into_inner);
            match event.event.as_str() {
                "starting" => {
                    current.phase = TsnetPhase::Starting;
                    current.detail = None;
                }
                "needs_login" => {
                    current.phase = TsnetPhase::NeedsLogin;
                    current.auth_url = event.auth_url;
                    current.detail = None;
                }
                "funnel_unavailable" => {
                    current.phase = TsnetPhase::FunnelUnavailable;
                    current.origin = event
                        .origin
                        .and_then(|o| crate::normalize_public_origin(&o));
                    current.enable_url = event.enable_url.filter(|u| !u.is_empty());
                    current.detail = event.detail;
                }
                "running" => {
                    let normalized = event
                        .origin
                        .and_then(|o| crate::normalize_public_origin(&o));
                    current.phase = TsnetPhase::Running;
                    current.auth_url = None;
                    current.enable_url = None;
                    current.detail = None;
                    running = normalized.is_some();
                    current.origin = normalized;
                }
                "stopped" => {
                    current.phase = TsnetPhase::Stopped;
                }
                "error" => {
                    current.phase = TsnetPhase::Failed;
                    current.detail = event.detail;
                }
                _ => {}
            }
        }
        // Invoke callback off the reader thread so stop() joining reader can never deadlock on parent locks.
        if running {
            let callback = Arc::clone(&on_running);
            let _ = thread::Builder::new()
                .name("droidbridge-tsnet-origin".to_owned())
                .spawn(move || callback());
        }
    }
    let unasked = !stopping.load(Ordering::SeqCst);
    if unasked {
        let mut current = status.lock().unwrap_or_else(PoisonError::into_inner);
        if !matches!(current.phase, TsnetPhase::Stopped | TsnetPhase::Failed) {
            current.phase = TsnetPhase::Failed;
            if current.detail.is_none() {
                current.detail = Some("tsnet helper exited unexpectedly".to_owned());
            }
        }
    }
    unasked
}

/// The name Tailscale knows this phone by, which becomes the first part of its address, from what
/// the owner typed: blank keeps the default, and none is returned for what cannot be such a name.
pub fn device_name(typed: &str) -> Option<String> {
    let name = typed.trim().to_ascii_lowercase();
    let valid = name.len() <= 63
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    valid.then_some(name)
}

/// Removes the private `tsnet` state directory, ignoring `NotFound`.
pub fn clear_tsnet_state(base: &Path) -> Result<(), std::io::Error> {
    let dir = base.join("tsnet");
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub fn tsnet_state_dir(base: &Path) -> PathBuf {
    base.join("tsnet")
}

#[cfg(test)]
mod tests {
    use super::{TsnetPhase, TsnetStatus, device_name, read_events};
    use crate::StartLog;
    use std::sync::{Arc, Mutex, atomic::AtomicBool, mpsc};
    use std::time::Duration;

    #[test]
    fn parses_helper_lifecycle_events_and_notifies_origin() {
        let input = concat!(
            "{\"event\":\"starting\",\"mode\":\"funnel\"}\n",
            "{\"event\":\"log\",\"detail\":\"Connecting to Tailscale\"}\n",
            "{\"event\":\"needs_login\",\"mode\":\"funnel\",\"auth_url\":\"https://login.tailscale.com/a/xyz\"}\n",
            "{\"event\":\"funnel_unavailable\",\"mode\":\"funnel\",\"origin\":\"https://droidbridge.tail123.ts.net\",\"enable_url\":\"https://login.tailscale.com/f/funnel?node=n123\",\"detail\":\"Funnel is not enabled\"}\n",
            "{\"event\":\"running\",\"mode\":\"funnel\",\"origin\":\"https://droidbridge.tail123.ts.net/\"}\n",
            "{\"event\":\"stopped\",\"mode\":\"funnel\"}\n",
        );
        let status = Arc::new(Mutex::new(TsnetStatus::default()));
        let stopping = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let log = Mutex::new(StartLog::default());
        read_events(
            input.as_bytes(),
            Arc::clone(&status),
            &log,
            stopping,
            Arc::new(move || {
                let _ = tx.send(());
            }),
        );
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let final_status = status.lock().unwrap().clone();
        assert_eq!(final_status.phase, TsnetPhase::Stopped);
        assert_eq!(
            final_status.origin.as_deref(),
            Some("https://droidbridge.tail123.ts.net")
        );
        assert_eq!(final_status.auth_url, None);
        let told = log.lock().unwrap().lines();
        let told: Vec<_> = told.iter().map(|it| (&*it.text, it.error)).collect();
        assert_eq!(
            told,
            [
                ("Connecting to Tailscale", false),
                ("Funnel is not enabled", true)
            ]
        );
    }

    #[test]
    fn a_device_name_is_one_label_of_an_address() {
        assert_eq!(device_name(" Pixel-9 ").as_deref(), Some("pixel-9"));
        assert_eq!(device_name("").as_deref(), Some(""));
        for refused in ["my phone", "手机", "a.b", "-a", "a-", &"a".repeat(64)] {
            assert_eq!(device_name(refused), None, "{refused}");
        }
    }

    #[test]
    fn unexpected_eof_marks_status_failed() {
        let input = "{\"event\":\"starting\",\"mode\":\"funnel\"}\n";
        let status = Arc::new(Mutex::new(TsnetStatus::default()));
        let stopping = Arc::new(AtomicBool::new(false));
        assert!(read_events(
            input.as_bytes(),
            Arc::clone(&status),
            &Mutex::default(),
            stopping,
            Arc::new(|| {}),
        ));
        let asked = Arc::new(AtomicBool::new(true));
        assert!(!read_events(
            input.as_bytes(),
            Arc::default(),
            &Mutex::default(),
            asked,
            Arc::new(|| {})
        ));
        let final_status = status.lock().unwrap().clone();
        assert_eq!(final_status.phase, TsnetPhase::Failed);
        assert!(final_status.detail.is_some());
    }
}
