//! The frontend link. The root edition's frontend App shows and changes this daemon's state and
//! runs nothing itself. The App listens on its abstract socket and this daemon connects, so each
//! side authenticates the other by peer credentials: the App accepts only root, and this daemon
//! answers only the uid that owns the frontend package's data directory.
//!
//! After one hello each way, every frame is a request from the App or the response to one, with
//! the request's `id`; only [MainScreenWindow] tells the App something unasked. Requests are served concurrently up to [MAX_IN_FLIGHT]; beyond that a
//! request is answered `RESOURCE_LIMIT` without running.

use crate::{
    ModuleIdentity,
    unix_transport::{peer_uid, receive_json, send_json},
};
use contract::ErrorCode;
use domain::DomainError;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

pub const FRONTEND_PROTOCOL_VERSION: u32 = 1;
pub const MAX_IN_FLIGHT: usize = 8;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DaemonHello {
    pub protocol_version: u32,
    pub role: String,
    pub module_id: String,
    pub version_name: String,
    pub version_code: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrontendHello {
    pub protocol_version: u32,
    pub role: String,
    pub package: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrontendRequest {
    pub id: u64,
    pub operation: String,
    #[serde(default)]
    pub payload: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrontendResponse {
    pub id: u64,
    pub payload: Value,
}

/// Moves the frontend's window on the main screen, which answers with `main_screen_window_moved`.
#[derive(Serialize)]
struct WindowMove {
    r#move: u64,
    aside: bool,
}

/// Takes the window or notification on the main screen away.
#[derive(Serialize)]
struct WindowClose {
    close: bool,
}

/// The window through which the user stops an agent on the main screen. The frontend announces it
/// before it shows it, so that no picture is taken and no touch sent while it is in the way.
pub(crate) static MAIN_SCREEN_WINDOW: MainScreenWindow = MainScreenWindow {
    state: Mutex::new(WindowState {
        writer: None,
        shown: false,
        silent: false,
        aside: false,
        sent: 0,
        moved: 0,
    }),
    changed: Condvar::new(),
};

const WINDOW_MOVE_TIMEOUT: Duration = Duration::from_secs(1);

pub(crate) struct MainScreenWindow {
    state: Mutex<WindowState>,
    changed: Condvar,
}

struct WindowState {
    writer: Option<Arc<Mutex<UnixStream>>>,
    shown: bool,
    /// It did not answer the last move. Android has frozen its process then, which it does only while
    /// the window cannot be seen, so nothing waits for it until it answers again.
    silent: bool,
    aside: bool,
    sent: u64,
    moved: u64,
}

impl MainScreenWindow {
    fn state(&self) -> MutexGuard<'_, WindowState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The window ends with the link it was announced on.
    fn linked(&self, writer: Option<Arc<Mutex<UnixStream>>>) {
        let mut state = self.state();
        state.writer = writer;
        state.shown = false;
        state.silent = false;
        self.changed.notify_all();
    }

    /// Answers whether it has to stay out of the way for now.
    pub(crate) fn shown(&self, shown: bool) -> bool {
        let mut state = self.state();
        state.shown = shown;
        self.changed.notify_all();
        state.aside
    }

    pub(crate) fn close(&self) {
        let Some(writer) = self.state().writer.clone() else {
            return;
        };
        // A link that has ended took the window with it.
        let _ = send_json(
            &mut writer.lock().unwrap_or_else(PoisonError::into_inner),
            &WindowClose { close: true },
        );
    }

    pub(crate) fn moved(&self, number: u64) {
        let mut state = self.state();
        state.moved = state.moved.max(number);
        state.silent = false;
        self.changed.notify_all();
    }

    pub(crate) fn step_aside(&self, aside: bool) {
        let mut state = self.state();
        state.aside = aside;
        let Some(writer) = state.writer.clone().filter(|_| state.shown) else {
            return;
        };
        state.sent += 1;
        let number = state.sent;
        let sent = send_json(
            &mut writer.lock().unwrap_or_else(PoisonError::into_inner),
            &WindowMove {
                r#move: number,
                aside,
            },
        );
        if sent.is_err() || !aside || state.silent {
            return;
        }
        let (mut state, waited) = self
            .changed
            .wait_timeout_while(state, WINDOW_MOVE_TIMEOUT, |state| {
                state.shown && state.moved < number
            })
            .unwrap_or_else(PoisonError::into_inner);
        if waited.timed_out() {
            state.silent = true;
            eprintln!("droidbridged: the main screen window did not move");
        }
    }
}

/// Answers one request: its operation name and payload in, the response payload out.
pub type Handler = Arc<dyn Fn(&str, &Value) -> Value + Send + Sync>;

/// The response payload of a refused request.
pub fn error_payload(error: &DomainError) -> Value {
    let mut body = json!({"code": error.code, "reason": error.reason});
    if let Some(peer) = &error.peer_reason {
        body["peer_reason"] = Value::from(peer.clone());
    }
    json!({"error": body})
}

/// Has the frontend show how to stop the agent on the main screen. The App need not be running for
/// it, so it goes through its provider, which Android starts for the call.
pub(crate) fn show_main_screen_notice(package: &'static str, notice: runtime::MainScreenNotice) {
    thread::spawn(move || {
        let shown = serde_json::to_string(&notice)
            .map_err(std::io::Error::other)
            .and_then(|notice| {
                Command::new("/system/bin/content")
                    .args(["call", "--uri"])
                    .arg(format!("content://{package}.secondscreen"))
                    .args(["--method", "main_screen", "--arg"])
                    .arg(notice)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .status()
            });
        match shown {
            Ok(status) if status.success() => {}
            Ok(status) => eprintln!("droidbridged: main screen notice failed: {status}"),
            Err(error) => eprintln!("droidbridged: main screen notice failed: {error}"),
        }
    });
}

/// Serves one connected frontend until the connection ends.
pub(crate) fn serve(
    mut stream: UnixStream,
    identity: &ModuleIdentity,
    handler: Handler,
) -> Result<(), DomainError> {
    // Any App can bind the abstract name while the frontend is not running, so the peer is
    // authenticated before this daemon tells it anything.
    let expected_uid = fs::metadata(Path::new("/data/user_de/0").join(identity.frontend_package))
        .map_err(|error| {
            DomainError::os(
                ErrorCode::NotFound,
                "frontend package data directory is missing",
                &error,
            )
        })?
        .uid();
    let peer = peer_uid(&stream).map_err(|error| {
        DomainError::os(
            ErrorCode::IoError,
            "cannot authenticate frontend socket",
            &error,
        )
    })?;
    if peer != expected_uid {
        return Err(DomainError::new(
            ErrorCode::PermissionDenied,
            "frontend socket peer is not the frontend package",
        ));
    }
    send_json(
        &mut stream,
        &DaemonHello {
            protocol_version: FRONTEND_PROTOCOL_VERSION,
            role: "droidbridged".to_owned(),
            module_id: identity.module_id.to_owned(),
            version_name: env!("CARGO_PKG_VERSION").to_owned(),
            version_code: crate::VERSION_CODE,
        },
    )?;
    let hello: FrontendHello = receive_json(&mut stream)?;
    if hello.protocol_version != FRONTEND_PROTOCOL_VERSION
        || hello.role != "frontend"
        || hello.package != identity.frontend_package
    {
        return Err(DomainError::new(
            ErrorCode::ProtocolIncompatible,
            "frontend hello does not match this module",
        ));
    }
    let writer = Arc::new(Mutex::new(stream.try_clone().map_err(|error| {
        DomainError::os(ErrorCode::IoError, "cannot share frontend socket", &error)
    })?));
    MAIN_SCREEN_WINDOW.linked(Some(Arc::clone(&writer)));
    let ended = answer_requests(&mut stream, &writer, &handler);
    MAIN_SCREEN_WINDOW.linked(None);
    ended
}

fn answer_requests(
    stream: &mut UnixStream,
    writer: &Arc<Mutex<UnixStream>>,
    handler: &Handler,
) -> Result<(), DomainError> {
    let in_flight = Arc::new(AtomicUsize::new(0));
    loop {
        let request: FrontendRequest = receive_json(stream)?;
        if in_flight.fetch_add(1, Ordering::AcqRel) >= MAX_IN_FLIGHT {
            in_flight.fetch_sub(1, Ordering::AcqRel);
            respond(
                writer,
                request.id,
                error_payload(&DomainError::new(
                    ErrorCode::ResourceLimit,
                    "frontend request slots are full",
                )),
            );
            continue;
        }
        let handler = Arc::clone(handler);
        let writer = Arc::clone(writer);
        let in_flight = Arc::clone(&in_flight);
        thread::spawn(move || {
            let payload = handler(&request.operation, &request.payload);
            respond(&writer, request.id, payload);
            in_flight.fetch_sub(1, Ordering::AcqRel);
        });
    }
}

/// A response that cannot be written belongs to a connection that has ended; the read loop
/// observes that end on its own.
fn respond(writer: &Mutex<UnixStream>, id: u64, payload: Value) {
    let mut stream = writer.lock().unwrap_or_else(PoisonError::into_inner);
    let _ = send_json(&mut stream, &FrontendResponse { id, payload });
}
