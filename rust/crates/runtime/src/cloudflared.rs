//! Runs the unmodified official `cloudflared` for a tunnel the user made in Cloudflare's dashboard.
//! Only its documented surface is used: the token, the readiness endpoint and the text of its errors.

use base64::Engine;
use serde::Deserialize;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

/// The addresses `cloudflared` itself looks up. Android has no `/etc/resolv.conf`, so it cannot,
/// and is told them instead.
const EDGE_HOSTS: [&str; 2] = ["region1.v2.argotunnel.com", "region2.v2.argotunnel.com"];
const EDGE_PORT: u16 = 7844;
const EDGE_ADDRESSES_PER_HOST: usize = 2;
const READY_TIMEOUT: Duration = Duration::from_millis(300);
const MAX_DETAIL_CHARS: usize = 300;

/// Prepares the command that starts the program, as whoever the host wants it to run as.
pub type CloudflaredCommand = Arc<dyn Fn() -> io::Result<Command> + Send + Sync>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CloudflaredState {
    Connecting,
    Connected,
    /// What it last reported; it goes on trying unless it has ended.
    Failed(String),
}

#[derive(Default)]
struct Shared {
    child: Option<Child>,
    stopping: bool,
    /// How long it ran, once it has ended.
    ended: Option<Duration>,
    error: Option<String>,
}

/// One running `cloudflared`, which ends with this handle or with the process that owns it.
pub struct CloudflaredHandle {
    token: String,
    metrics: SocketAddr,
    shared: Arc<Mutex<Shared>>,
}

impl CloudflaredHandle {
    /// `on_exit` runs when it ended without being asked to.
    pub fn start(
        command: CloudflaredCommand,
        token: &str,
        on_exit: Box<dyn FnOnce() + Send>,
    ) -> io::Result<Self> {
        let metrics = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?;
        let shared = Arc::new(Mutex::new(Shared::default()));
        let watched = Arc::clone(&shared);
        let own_token = token.to_owned();
        let started = Instant::now();
        // This thread starts the program and stays until it ends, because the kernel ends the
        // program with the thread that started it.
        thread::Builder::new()
            .name("droidbridge-cloudflared".to_owned())
            .spawn(move || {
                if let Err(error) = run(&command, &own_token, metrics, &watched) {
                    lock(&watched).error = Some(error.to_string());
                }
                let unasked = {
                    let mut shared = lock(&watched);
                    shared.ended = Some(started.elapsed());
                    !shared.stopping
                };
                if unasked {
                    on_exit();
                }
            })?;
        Ok(Self {
            token: token.to_owned(),
            metrics,
            shared,
        })
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// How long it ran, or None while it still does.
    pub fn ended_after(&self) -> Option<Duration> {
        lock(&self.shared).ended
    }

    pub fn state(&self) -> CloudflaredState {
        let connected = self.ended_after().is_none() && is_ready(self.metrics);
        let mut shared = lock(&self.shared);
        if connected {
            shared.error = None;
            return CloudflaredState::Connected;
        }
        match &shared.error {
            Some(error) => CloudflaredState::Failed(error.clone()),
            None if shared.ended.is_some() => {
                CloudflaredState::Failed("cloudflared ended".to_owned())
            }
            None => CloudflaredState::Connecting,
        }
    }
}

impl Drop for CloudflaredHandle {
    fn drop(&mut self) {
        let mut shared = lock(&self.shared);
        shared.stopping = true;
        if let Some(child) = &mut shared.child {
            let _ = child.kill();
        }
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn run(
    command: &CloudflaredCommand,
    token: &str,
    metrics: SocketAddr,
    shared: &Mutex<Shared>,
) -> io::Result<()> {
    let mut command = command()?;
    command.args(["tunnel", "--no-autoupdate", "--protocol", "http2"]);
    command.args(["--ha-connections", "2", "--metrics", &metrics.to_string()]);
    for address in edge_addresses()? {
        command.args(["--edge", &address.to_string()]);
    }
    command
        .arg("run")
        .env("TUNNEL_TOKEN", token)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let output = {
        let mut shared = lock(shared);
        if shared.stopping {
            return Ok(());
        }
        let mut child = command.spawn()?;
        let output = child.stderr.take();
        shared.child = Some(child);
        output
    };
    if let Some(output) = output {
        for line in BufReader::new(output).split(b'\n') {
            if let Some(error) = reported_error(&String::from_utf8_lossy(&line?)) {
                lock(shared).error = Some(error);
            }
        }
    }
    // It closed its output, so it has ended or is about to; the lock is free while waiting.
    let child = lock(shared).child.take();
    if let Some(mut child) = child {
        let _ = child.kill();
        child.wait()?;
    }
    Ok(())
}

fn edge_addresses() -> io::Result<Vec<SocketAddr>> {
    let found = EDGE_HOSTS
        .iter()
        .filter_map(|host| (*host, EDGE_PORT).to_socket_addrs().ok())
        .flat_map(|addresses| {
            let (v4, v6): (Vec<_>, Vec<_>) = addresses.partition(SocketAddr::is_ipv4);
            let usable = if v4.is_empty() { v6 } else { v4 };
            usable.into_iter().take(EDGE_ADDRESSES_PER_HOST)
        })
        .collect::<Vec<_>>();
    if found.is_empty() {
        return Err(io::Error::other("Cloudflare's addresses were not found"));
    }
    Ok(found)
}

/// The reason in one line of its log, when the line reports an error.
fn reported_error(line: &str) -> Option<String> {
    let (_, message) = line.split_once(" ERR ")?;
    let reason = message
        .split_once("error=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map_or(message, |(reason, _)| reason);
    // Optional extras it looks up by name, which it cannot do here; the tunnel works without them.
    if reason.contains("[::1]:53") || reason.contains("127.0.0.1:53") {
        return None;
    }
    Some(reason.trim().chars().take(MAX_DETAIL_CHARS).collect())
}

/// Whether at least one connection to Cloudflare is up, as its readiness endpoint reports it.
fn is_ready(metrics: SocketAddr) -> bool {
    let answer = || -> io::Result<String> {
        let mut stream = TcpStream::connect_timeout(&metrics, READY_TIMEOUT)?;
        stream.set_read_timeout(Some(READY_TIMEOUT))?;
        stream.write_all(b"GET /ready HTTP/1.0\r\nHost: localhost\r\n\r\n")?;
        let mut answer = String::new();
        stream.take(4096).read_to_string(&mut answer)?;
        Ok(answer)
    };
    answer().is_ok_and(|answer| {
        answer
            .split_whitespace()
            .nth(1)
            .is_some_and(|status| status == "200")
    })
}

#[derive(Deserialize)]
struct Token {
    #[serde(rename = "a")]
    account: String,
    #[serde(rename = "t")]
    tunnel: String,
    #[serde(rename = "s")]
    secret: String,
}

/// The tunnel token `text` is, or None when it is something else. A missing padding is restored,
/// because cloudflared refuses a token without it.
pub fn tunnel_token(text: &str) -> Option<String> {
    let bare = text.trim().trim_end_matches('=');
    let decoded = base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(bare)
        .ok()?;
    let token = serde_json::from_slice::<Token>(&decoded).ok()?;
    let complete = ![token.account, token.tunnel, token.secret]
        .iter()
        .any(String::is_empty);
    complete.then(|| format!("{bare:=<width$}", width = bare.len().next_multiple_of(4)))
}

#[cfg(test)]
mod tests {
    use super::{is_ready, reported_error, tunnel_token};
    use base64::Engine;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };

    #[test]
    fn takes_a_whole_token_and_restores_its_padding() {
        for secret in ["c2VjcmV0", "c2VjcmV0MQ==", "c2VjcmV0MTI="] {
            let json = format!(r#"{{"a":"account","t":"tunnel","s":"{secret}"}}"#);
            let token = base64::engine::general_purpose::STANDARD.encode(json);
            for given in [
                format!(" {token}\n"),
                token.trim_end_matches('=').to_owned(),
            ] {
                assert_eq!(tunnel_token(&given).as_deref(), Some(&*token), "{given}");
            }
        }
        for other in ["", "cloudflared", "eyJhIjoiYSJ9", "tskey-auth-abc"] {
            assert_eq!(tunnel_token(other), None);
        }
    }

    #[test]
    fn names_the_reason_it_reports_and_not_the_lookups_it_can_do_without() {
        let refused = r#"2026-12-20T04:27:59Z ERR Register tunnel error from server side error="Failed to get tunnel" connIndex=0"#;
        assert_eq!(
            reported_error(refused).as_deref(),
            Some("Failed to get tunnel")
        );
        assert_eq!(
            reported_error("2026-12-20T04:27:59Z ERR no more connections active and exiting")
                .as_deref(),
            Some("no more connections active and exiting")
        );
        for line in [
            "2026-12-20T04:27:57Z INF Initial protocol http2",
            r#"2026-12-20T04:27:57Z ERR Failed to fetch features, default to disable error="lookup cfd-features.argotunnel.com on [::1]:53: read: connection refused""#,
        ] {
            assert_eq!(reported_error(line), None);
        }
    }

    #[test]
    fn is_connected_only_while_the_readiness_endpoint_says_so() {
        for (status, ready) in [("200 OK", true), ("503 Service Unavailable", false)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.read(&mut [0; 256]).unwrap();
                write!(stream, "HTTP/1.0 {status}\r\n\r\n{{}}").unwrap();
            });
            assert_eq!(is_ready(address), ready);
            server.join().unwrap();
            assert!(!is_ready(address));
        }
    }
}
