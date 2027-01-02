//! Runs the unmodified official `cloudflared` for a tunnel the user made in Cloudflare's dashboard.
//! Used of it: the token, the text of its errors, and its local endpoints for readiness and for the
//! routes that Cloudflare gave it.

use crate::{StartLine, StartLog};
use base64::Engine;
use serde::Deserialize;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
    thread,
    time::{Duration, Instant},
};

/// The addresses `cloudflared` itself looks up. Android has no `/etc/resolv.conf`, so it cannot,
/// and is told them instead.
const EDGE_HOSTS: [&str; 2] = ["region1.v2.argotunnel.com", "region2.v2.argotunnel.com"];
const EDGE_PORT: u16 = 7844;
const EDGE_ADDRESSES_PER_HOST: usize = 2;
const READY_TIMEOUT: Duration = Duration::from_millis(300);
/// How often its readiness is asked, as Cloudflare's own Kubernetes guide does.
const READY_POLL: Duration = Duration::from_secs(10);
/// Longer than it needs to connect. One that is without a connection for so long is started again,
/// because it keeps the addresses it was given even when they lead nowhere any more, such as the
/// stand-ins a VPN app made up for them before it was restarted.
const OUTAGE: Duration = Duration::from_secs(30);
/// Cloudflare sends something on every connection each 5 s. After this long without any of it the
/// connections are dead, though the program calls itself ready: it never tests them, and a VPN app
/// keeps the near end of them open.
const QUIET: Duration = Duration::from_secs(20);
/// Cloudflare does not promise to send that, so a silence this short counts only in a run that was
/// heard at so many polls in a row.
const STEADY_POLLS: u32 = 6;
/// In any other run: long enough that starting an idle tunnel again so rarely would do no harm.
const UNSTEADY_QUIET: Duration = Duration::from_secs(300);
const MAX_ANSWER_BYTES: u64 = 1_024 * 1_024;
const MAX_DETAIL_CHARS: usize = 300;

/// Prepares the command that starts the program, as whoever the host wants it to run as.
pub type CloudflaredCommand = Arc<dyn Fn() -> io::Result<Command> + Send + Sync>;

/// What the host does for the program.
#[derive(Clone)]
pub struct CloudflaredHost {
    pub command: CloudflaredCommand,
    /// How long the process has received nothing on any of its connections to the remote port, or
    /// None when that cannot be told.
    pub silence: fn(pid: u32, remote_port: u16) -> Option<Duration>,
}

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
    log: StartLog,
    /// What it told last of where Cloudflare sends each address.
    routes: Option<Vec<Route>>,
}

/// One running `cloudflared`, which ends with this handle or with the process that owns it.
pub struct CloudflaredHandle {
    token: String,
    metrics: SocketAddr,
    shared: Arc<Mutex<Shared>>,
}

impl CloudflaredHandle {
    /// `on_exit` runs when it ended without being asked to, and is told how long it ran.
    pub fn start(
        host: CloudflaredHost,
        token: &str,
        on_exit: Box<dyn FnOnce(Duration) + Send>,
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
                let outages = Arc::downgrade(&watched);
                thread::spawn(move || {
                    let mut is_heard = is_heard(|| {
                        let pid = lock(&*outages.upgrade()?).child.as_ref()?.id();
                        (host.silence)(pid, EDGE_PORT)
                    });
                    end_on_outage(&outages, READY_POLL, OUTAGE, || {
                        // Without a network a new start would find no addresses either.
                        (is_ready(metrics) && is_heard()) || edge_addresses().is_err()
                    });
                });
                if let Err(error) = run(&host.command, &own_token, metrics, &watched) {
                    let mut shared = lock(&watched);
                    shared.log.add(&error.to_string(), true);
                    shared.error = Some(error.to_string());
                }
                let ran = started.elapsed();
                let unasked = {
                    let mut shared = lock(&watched);
                    shared.ended = Some(ran);
                    !shared.stopping
                };
                if unasked {
                    on_exit(ran);
                }
            })?;
        Ok(Self {
            token: token.to_owned(),
            metrics,
            shared,
        })
    }

    #[cfg(test)]
    pub(crate) fn reporting_at(metrics: SocketAddr) -> Self {
        Self {
            token: String::new(),
            metrics,
            shared: Arc::default(),
        }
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

    pub fn log(&self) -> Vec<StartLine> {
        lock(&self.shared).log.lines()
    }

    /// Whether Cloudflare sends `host` to `port` of this phone, as the program told last; None until
    /// it has told once.
    pub fn leads_to(&self, host: &str, port: u16) -> Option<bool> {
        let read = || {
            let answer = ask(self.metrics, "/config").ok()?;
            let (_, body) = answer.split_once("\r\n\r\n")?;
            Some(serde_json::from_str::<Routes>(body).ok()?.config.ingress)
        };
        let read = read();
        let mut shared = lock(&self.shared);
        if read.is_some() {
            shared.routes = read;
        }
        shared
            .routes
            .as_ref()
            .map(|routes| serves(routes, host, port))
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
            let line = line?;
            let line = String::from_utf8_lossy(&line);
            let Some((text, error)) = told(&line) else {
                continue;
            };
            let mut shared = lock(shared);
            shared.log.add(text, error);
            if error {
                shared.error = Some(reason(text));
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

/// Ends the program once `is_fine` has denied it for `outage`; whoever started it starts it again.
fn end_on_outage(
    shared: &Weak<Mutex<Shared>>,
    poll: Duration,
    outage: Duration,
    mut is_fine: impl FnMut() -> bool,
) {
    let mut fine_at = Instant::now();
    loop {
        thread::sleep(poll);
        let fine = is_fine();
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let mut shared = lock(&shared);
        if shared.stopping || shared.ended.is_some() {
            return;
        }
        if fine {
            fine_at = Instant::now();
        } else if fine_at.elapsed() >= outage
            && let Some(child) = &mut shared.child
        {
            let _ = child.kill();
            return;
        }
    }
}

/// Denies that Cloudflare is still heard.
fn is_heard(mut silence: impl FnMut() -> Option<Duration>) -> impl FnMut() -> bool {
    let mut heard = 0;
    move || {
        let Some(silence) = silence() else {
            heard = 0;
            return true;
        };
        if silence < QUIET {
            heard += 1;
            return true;
        }
        if heard >= STEADY_POLLS {
            return false;
        }
        heard = 0;
        silence < UNSTEADY_QUIET
    }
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

/// What one line of its log tells the user, and whether that is an error.
fn told(line: &str) -> Option<(&str, bool)> {
    let (_, rest) = line.split_once("Z ")?;
    let (level, message) = rest.split_once(' ')?;
    // Optional extras it looks up by name, which it cannot do here, and its advice on that; what it
    // then checks by name fails as well. The tunnel works without them.
    const NEEDLESS: [&str; 13] = [
        "[::1]:53",
        "127.0.0.1:53",
        "Please try the following things",
        "component=\"Cloudflare API\"",
        "ICMP",
        "ping_group_range",
        // What it runs with, and the checks that passed.
        "Settings: ",
        "Environmental variables ",
        "GOOS: ",
        "Generated Connector ID: ",
        "curve preferences",
        "status=pass",
        "precheck complete",
    ];
    // A table for a terminal, whose rows it logs one by one as well, and the rest of the advice.
    if message.starts_with(['|', '+', ' ']) || NEEDLESS.iter().any(|it| message.contains(it)) {
        return None;
    }
    matches!(level, "INF" | "WRN" | "ERR").then_some((message, level == "ERR"))
}

/// The reason within the text of an error.
fn reason(text: &str) -> String {
    text.split_once("error=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map_or(text, |(reason, _)| reason)
        .trim()
        .chars()
        .take(MAX_DETAIL_CHARS)
        .collect()
}

/// Whether at least one connection to Cloudflare is up, as its readiness endpoint reports it.
fn is_ready(metrics: SocketAddr) -> bool {
    ask(metrics, "/ready").is_ok_and(|answer| {
        answer
            .split_whitespace()
            .nth(1)
            .is_some_and(|status| status == "200")
    })
}

fn ask(metrics: SocketAddr, path: &str) -> io::Result<String> {
    let mut stream = TcpStream::connect_timeout(&metrics, READY_TIMEOUT)?;
    stream.set_read_timeout(Some(READY_TIMEOUT))?;
    // In one piece: a formatted write would send it in several.
    let request = format!("GET {path} HTTP/1.0\r\nHost: localhost\r\n\r\n");
    stream.write_all(request.as_bytes())?;
    let mut answer = String::new();
    stream.take(MAX_ANSWER_BYTES).read_to_string(&mut answer)?;
    Ok(answer)
}

#[derive(Deserialize)]
struct Routes {
    config: RouteConfig,
}

#[derive(Deserialize)]
struct RouteConfig {
    #[serde(default)]
    ingress: Vec<Route>,
}

#[derive(Deserialize)]
struct Route {
    #[serde(default)]
    hostname: String,
    /// Set on a route for some addresses of the host only.
    #[serde(default)]
    path: Option<serde_json::Value>,
    service: String,
}

/// What a client asks for between adding the connector and using it.
const SERVED_PATHS: [&str; 6] = [
    "/mcp",
    "/.well-known/oauth-protected-resource",
    "/.well-known/oauth-authorization-server",
    "/oauth/register",
    "/oauth/authorize",
    "/oauth/token",
];

/// The first route that takes the host and a path decides, as it does in cloudflared.
fn serves(routes: &[Route], host: &str, port: u16) -> bool {
    SERVED_PATHS
        .iter()
        .all(|path| serves_path(routes, host, path, port))
}

fn serves_path(routes: &[Route], host: &str, path: &str, port: u16) -> bool {
    let takes = |route: &&Route| {
        let on_path = match route.path.as_ref().and_then(serde_json::Value::as_str) {
            None => true,
            Some(pattern) => takes_path(pattern, path),
        };
        let name = route.hostname.as_str();
        on_path
            && (matches!(name, "" | "*")
                || name.eq_ignore_ascii_case(host)
                || name.strip_prefix('*').is_some_and(|domain| {
                    host.to_ascii_lowercase()
                        .ends_with(&domain.to_ascii_lowercase())
                }))
    };
    routes.iter().find(takes).is_some_and(|route| {
        let service = route.service.trim_end_matches('/');
        ["127.0.0.1", "localhost"]
            .iter()
            .any(|own| service == format!("http://{own}:{port}"))
    })
}

/// Whether `pattern`, a regular expression that may match anywhere, takes `path`. Only plain text with
/// anchors, escapes and `.*` at an end is understood; a route with anything else is passed over.
fn takes_path(pattern: &str, path: &str) -> bool {
    let (pattern, from_start) = match pattern.strip_prefix('^') {
        Some(rest) => (rest, true),
        None => (pattern, false),
    };
    let (pattern, to_end) = match pattern.strip_suffix('$') {
        Some(rest) if !rest.ends_with('\\') => (rest, true),
        _ => (pattern, false),
    };
    let (pattern, from_start) = match pattern.strip_prefix(".*") {
        Some(rest) => (rest, false),
        None => (pattern, from_start),
    };
    let (pattern, to_end) = match pattern.strip_suffix(".*") {
        Some(rest) if !rest.ends_with('\\') => (rest, false),
        _ => (pattern, to_end),
    };
    let mut text = String::new();
    let mut characters = pattern.chars();
    while let Some(character) = characters.next() {
        match character {
            '\\' => match characters.next() {
                Some(escaped) if escaped.is_ascii_punctuation() => text.push(escaped),
                _ => return false,
            },
            // One in a file name stands for itself far more often than for any character.
            '.' => text.push('.'),
            _ if "^$*+?()[]{}|".contains(character) => return false,
            _ => text.push(character),
        }
    }
    match (from_start, to_end) {
        (true, true) => path == text,
        (true, false) => path.starts_with(&text),
        (false, true) => path.ends_with(&text),
        (false, false) => path.contains(&text),
    }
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
    use super::{
        QUIET, Routes, STEADY_POLLS, Shared, UNSTEADY_QUIET, end_on_outage, is_heard, is_ready,
        lock, serves, tunnel_token,
    };
    use base64::Engine;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        process::Command,
        sync::{Arc, Mutex},
        thread,
        time::Duration,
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
    fn tells_how_it_starts_and_not_the_lookups_it_can_do_without() {
        let tells = |line: &str| {
            let line = format!("2026-12-20T04:27:59Z {line}");
            super::told(&line).map(|(text, error)| (text.to_owned(), error))
        };
        for (line, error, reason) in [
            (
                r#"ERR Register tunnel error from server side error="Failed to get tunnel" connIndex=0"#,
                true,
                "Failed to get tunnel",
            ),
            (
                "ERR no more connections active and exiting",
                true,
                "no more connections active and exiting",
            ),
            (
                "INF Registered tunnel connection connIndex=0 location=sin08",
                false,
                "Registered tunnel connection connIndex=0 location=sin08",
            ),
        ] {
            let (text, is_error) = tells(line).unwrap();
            assert_eq!((&*text, is_error), (&line[4..], error));
            assert_eq!(super::reason(&text), reason);
        }
        for line in [
            r#"ERR Failed to fetch features, default to disable error="lookup cfd-features.argotunnel.com on [::1]:53: read: connection refused""#,
            r#"ERR edge discovery: error looking up Cloudflare edge IPs: the DNS query failed error="lookup _v2-origintunneld._tcp.argotunnel.com on 127.0.0.1:53: connection refused" event=0"#,
            "ERR Please try the following things to diagnose this issue: event=0",
            r#"ERR   1. ensure that argotunnel.com is returning "origintunneld" service records. event=0"#,
            "INF |  COMPONENT         TARGET                  STATUS  DETAILS |",
            r#"INF precheck component="Cloudflare API" details="API Connection failed" status=fail"#,
            "INF Settings: map[no-autoupdate:true protocol:http2]",
            "INF Environmental variables map[TUNNEL_TOKEN:*****]",
            r#"INF precheck component="TCP Connectivity" details="HTTP/2 connection successful" status=pass target=198.18.0.129:7844"#,
            "DBG Connecting via http2 connIndex=0",
        ] {
            assert_eq!(tells(line), None);
        }
    }

    #[test]
    fn a_host_is_served_only_when_its_route_leads_to_the_port_of_this_phone() {
        let serves = |ingress: &str| {
            let answer = format!(r#"{{"version":3,"config":{{"ingress":[{ingress}]}}}}"#);
            let routes: Routes = serde_json::from_str(&answer).unwrap();
            serves(&routes.config.ingress, "phone.example.com", 8766)
        };
        let route = |host: &str, service: &str| {
            format!(r#"{{"hostname":"{host}","path":null,"service":"{service}"}}"#)
        };
        let rest = route("", "http_status:404");
        assert!(serves(&route("phone.example.com", "http://127.0.0.1:8766")));
        assert!(serves(&route("*.example.com", "http://localhost:8766/")));
        assert!(serves(&route("", "http://127.0.0.1:8766")));
        assert!(!serves(&route(
            "phone.example.com",
            "http://127.0.0.1:18766"
        )));
        assert!(!serves(&route(
            "phone.example.com",
            "https://127.0.0.1:8766"
        )));
        let other = route("pad.example.com", "http://127.0.0.1:8766");
        assert!(!serves(&format!("{other},{rest}")));
        assert!(!serves(&rest));
        assert!(!serves(""));
        let part =
            r#"{"hostname":"phone.example.com","path":"blog","service":"http://127.0.0.1:80"}"#;
        let own = route("phone.example.com", "http://127.0.0.1:8766");
        assert!(serves(&format!("{part},{own}")));
        let on_path = |path: &str, service: &str| {
            format!(r#"{{"hostname":"phone.example.com","path":"{path}","service":"{service}"}}"#)
        };
        // A route for the endpoint alone comes first, whatever the rest of the host does.
        for path in ["^/mcp$", "mcp", "/mcp.*", "^\\\\/mcp"] {
            let away = on_path(path, "http://127.0.0.1:80");
            assert!(!serves(&format!("{away},{own}")), "{path}");
        }
        for path in ["", ".*", "^/", "^/.*$"] {
            let whole = on_path(path, "http://127.0.0.1:8766");
            assert!(serves(&format!("{whole},{rest}")), "{path}");
        }
        // Approving an agent needs more than the endpoint.
        let endpoint = on_path("^/mcp$", "http://127.0.0.1:8766");
        assert!(!serves(&format!("{endpoint},{rest}")));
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

    #[test]
    fn a_short_silence_tells_a_dead_connection_only_where_cloudflare_was_heard_steadily() {
        let heard = |before: u32, then: &[Option<Duration>]| {
            let beats = (0..before).map(|_| Some(Duration::from_secs(5)));
            let mut answers = beats.chain(then.iter().copied());
            let mut is_heard = is_heard(|| answers.next().unwrap());
            assert!((0..before).all(|_| is_heard()));
            then.iter().map(|_| is_heard()).collect::<Vec<_>>()
        };
        let quiet = Some(QUIET);
        let beat = Some(Duration::ZERO);
        assert_eq!(
            heard(STEADY_POLLS, &[quiet, quiet, beat, quiet]),
            [false, false, true, false]
        );
        assert_eq!(heard(STEADY_POLLS, &[None, quiet]), [true, true]);
        assert_eq!(
            heard(
                STEADY_POLLS - 1,
                &[quiet, beat, quiet, Some(UNSTEADY_QUIET)]
            ),
            [true, true, true, false]
        );
    }

    /// Stands in for the program in the test below.
    #[test]
    #[ignore = "started as a process of its own"]
    fn runs_until_it_is_ended() {
        thread::sleep(Duration::from_secs(30));
    }

    #[test]
    fn a_program_without_a_connection_is_ended_and_one_with_it_is_left_alone() {
        let ends = |fine: bool| {
            let child = Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "runs_until_it_is_ended"])
                .spawn()
                .unwrap();
            let shared = Arc::new(Mutex::new(Shared {
                child: Some(child),
                ..Shared::default()
            }));
            let watched = Arc::downgrade(&shared);
            let watch = thread::spawn(move || {
                let poll = Duration::from_millis(20);
                end_on_outage(&watched, poll, Duration::from_millis(200), || fine);
            });
            thread::sleep(Duration::from_millis(1_000));
            let ended = watch.is_finished();
            lock(&shared).stopping = true;
            watch.join().unwrap();
            let mut child = lock(&shared).child.take().unwrap();
            if !ended {
                assert!(child.try_wait().unwrap().is_none());
                child.kill().unwrap();
            }
            assert!(!child.wait().unwrap().success());
            ended
        };
        assert!(ends(false));
        assert!(!ends(true));
    }
}
