//! The loopback MCP listener (S-MCP-001, S-STACK-011). Pinned Hyper frames HTTP/1.1 and the shared
//! facade owns every protocol decision; the host it is built with is the authoritative Runtime.

use crate::{
    MCP_BODY_LIMIT_BYTES, McpFacade, McpHost, McpRequest, OAUTH_BODY_LIMIT_BYTES, OAuthServer,
    RemoteOutcome, RemoteRequest,
};
use bytes::Bytes;
use contract::ErrorCode;
use domain::DomainError;
use http_body_util::{BodyExt, Full};
use hyper::{
    Request, Response, StatusCode, body::Incoming, header, server::conn::http1, service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{
    convert::Infallible,
    net::{Ipv4Addr, SocketAddr, TcpListener as StdTcpListener},
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Semaphore;

/// Bounds the open connections. Any local App may connect before it proves the token, so without
/// this bound idle connections could exhaust the process's descriptors.
const MAX_CONNECTIONS: usize = 32;
/// A connection that has not sent a complete request head within this time is closed, including
/// one that sits idle between requests.
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);
/// A request body that has not fully arrived within this time is refused.
const BODY_READ_TIMEOUT: Duration = Duration::from_secs(30);
/// The pause after a failed accept, which is transient (descriptor or memory pressure, or a peer
/// that went away) and must not end the listener.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);

/// Remote access, while the owner has it on: requests that name its public origin are its.
type RemoteSlot = Arc<RwLock<Option<Arc<OAuthServer>>>>;
/// Loopback bearer token, present only while Local MCP is enabled.
type TokenSlot = Arc<RwLock<Option<String>>>;
/// Epoch milliseconds of the last loopback request the token admitted; 0 until one arrives.
type LastCall = Arc<AtomicU64>;

pub struct McpListener {
    runtime: tokio::runtime::Runtime,
    token: TokenSlot,
    remote: RemoteSlot,
    last_local_call: LastCall,
    port: u16,
}

impl McpListener {
    /// Binds the IPv4 loopback endpoint and returns only once it accepts connections.
    pub fn start<H: McpHost + 'static>(
        port: u16,
        token: Option<String>,
        facade: McpFacade<H>,
    ) -> Result<Self, DomainError> {
        let listener = StdTcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
            .map_err(|_| listener_failed())?;
        Self::serve(listener, token, facade)
    }

    pub fn serve<H: McpHost + 'static>(
        listener: StdTcpListener,
        token: Option<String>,
        facade: McpFacade<H>,
    ) -> Result<Self, DomainError> {
        listener
            .set_nonblocking(true)
            .map_err(|_| listener_failed())?;
        let port = listener.local_addr().map_err(|_| listener_failed())?.port();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("droidbridge-mcp")
            .enable_all()
            .build()
            .map_err(|_| listener_failed())?;
        let listener = {
            let _entered = runtime.enter();
            tokio::net::TcpListener::from_std(listener).map_err(|_| listener_failed())?
        };
        let token = Arc::new(RwLock::new(token));
        let remote = RemoteSlot::default();
        let last_local_call = LastCall::default();
        runtime.spawn(accept_loop(
            listener,
            Arc::new(facade),
            Arc::clone(&token),
            Arc::clone(&remote),
            Arc::clone(&last_local_call),
        ));
        Ok(Self {
            runtime,
            token,
            remote,
            last_local_call,
            port,
        })
    }

    pub const fn port(&self) -> u16 {
        self.port
    }

    pub fn set_remote(&self, remote: Option<Arc<OAuthServer>>) -> Result<(), DomainError> {
        *self.remote.write().map_err(|_| {
            DomainError::new(
                ErrorCode::InternalError,
                "remote access slot is unavailable",
            )
        })? = remote;
        Ok(())
    }

    /// A changed token also forgets the last call, which was made with the previous one.
    pub fn set_token(&self, token: Option<String>) -> Result<(), DomainError> {
        let mut slot = self.token.write().map_err(|_| {
            DomainError::new(ErrorCode::InternalError, "MCP token slot is unavailable")
        })?;
        if *slot != token {
            self.last_local_call.store(0, Ordering::SeqCst);
        }
        *slot = token;
        Ok(())
    }

    /// `running` only while Local MCP is enabled on this listener, `stopped` while it serves
    /// remote access only, or `failed` if the token slot was poisoned.
    pub fn local_state(&self) -> &'static str {
        match self.token.read() {
            Ok(slot) if slot.is_some() => "running",
            Ok(_) => "stopped",
            Err(_) => "failed",
        }
    }

    /// When an agent last reached Local MCP with the current token.
    pub fn last_local_call_ms(&self) -> Option<u64> {
        Some(self.last_local_call.load(Ordering::SeqCst)).filter(|ms| *ms > 0)
    }

    pub fn is_idle(&self) -> bool {
        let local_off = self.token.read().is_ok_and(|slot| slot.is_none());
        let remote_off = self.remote.read().is_ok_and(|slot| slot.is_none());
        local_off && remote_off
    }

    /// Closes the listening socket and every open exchange; admitted Runtime work is unaffected.
    pub fn stop(self) {
        self.runtime.shutdown_timeout(Duration::from_secs(2));
    }
}

async fn accept_loop<H: McpHost + 'static>(
    listener: tokio::net::TcpListener,
    facade: Arc<McpFacade<H>>,
    token: TokenSlot,
    remote: RemoteSlot,
    last_local_call: LastCall,
) {
    let connections = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        // A full set of connections leaves new ones waiting in the kernel backlog.
        let Ok(permit) = Arc::clone(&connections).acquire_owned().await else {
            return;
        };
        match listener.accept().await {
            Ok((stream, _)) => {
                let facade = Arc::clone(&facade);
                let token = Arc::clone(&token);
                let remote = Arc::clone(&remote);
                let last_local_call = Arc::clone(&last_local_call);
                tokio::spawn(async move {
                    let _permit = permit;
                    let service = service_fn(move |request| {
                        respond(
                            request,
                            Arc::clone(&facade),
                            Arc::clone(&token),
                            Arc::clone(&remote),
                            Arc::clone(&last_local_call),
                        )
                    });
                    // A client disconnect aborts only its own exchange (S-MCP-001); an admitted
                    // Task stays Runtime-owned, so nothing is left to settle here.
                    let _ = http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(HEADER_READ_TIMEOUT)
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
            Err(_) => tokio::time::sleep(ACCEPT_RETRY_DELAY).await,
        }
    }
}

async fn respond<H: McpHost>(
    request: Request<Incoming>,
    facade: Arc<McpFacade<H>>,
    token: TokenSlot,
    remote: RemoteSlot,
    last_local_call: LastCall,
) -> Result<Response<Full<Bytes>>, Infallible> {
    // A poisoned slot serves no remote request rather than a stale configuration.
    let remotes = remote;
    let remote = remotes
        .read()
        .ok()
        .and_then(|slot| slot.clone())
        .filter(|remote| {
            let hosts = request
                .headers()
                .get_all(header::HOST)
                .iter()
                .collect::<Vec<_>>();
            match hosts.as_slice() {
                [host] => remote.serves(host.to_str().ok()),
                _ => false,
            }
        });
    if let Some(remote) = remote {
        return Ok(respond_remote(request, &facade, &remote, &remotes).await);
    }
    // A poisoned or cleared token slot admits no local request.
    let accepted = || token.read().ok().and_then(|slot| slot.clone());
    if accepted().is_none() {
        return Ok(empty(StatusCode::NOT_FOUND));
    }
    if request.uri().path() != "/mcp" {
        return Ok(empty(StatusCode::NOT_FOUND));
    }
    let method = request.method().as_str().to_owned();
    let headers = request
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();
    let body = match tokio::time::timeout(
        BODY_READ_TIMEOUT,
        bounded_body(request.into_body(), MCP_BODY_LIMIT_BYTES),
    )
    .await
    {
        Ok(Ok(body)) => body,
        Ok(Err(_)) => return Ok(empty(StatusCode::BAD_REQUEST)),
        Err(_) => return Ok(empty(StatusCode::REQUEST_TIMEOUT)),
    };
    // Read once the body is here: a token replaced while it was sent no longer admits it.
    let Some(accepted) = accepted() else {
        return Ok(empty(StatusCode::NOT_FOUND));
    };
    let response = facade
        .handle(
            McpRequest {
                method,
                headers,
                body,
            },
            &accepted,
        )
        .await;
    // The facade answers a refused method, origin or token before any protocol work, never 2xx.
    // A call admitted under a token replaced meanwhile is not a call with the current one.
    let current = token
        .read()
        .is_ok_and(|slot| slot.as_deref() == Some(accepted.as_str()));
    if current && (200..300).contains(&response.status) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| {
                u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
            });
        last_local_call.store(now, Ordering::SeqCst);
    }
    Ok(facade_response(response))
}

fn facade_response(response: crate::McpResponse) -> Response<Full<Bytes>> {
    let status = StatusCode::from_u16(response.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let built = match response.body {
        Some(body) => Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Full::new(Bytes::from(body))),
        None => Response::builder()
            .status(status)
            .body(Full::new(Bytes::new())),
    };
    built.unwrap_or_else(|_| empty(StatusCode::INTERNAL_SERVER_ERROR))
}

/// Serves a request addressed to the public origin: the authorization server answers it, or it is
/// an MCP call whose access token the server accepted.
async fn respond_remote<H: McpHost>(
    request: Request<Incoming>,
    facade: &McpFacade<H>,
    remote: &Arc<OAuthServer>,
    remotes: &RemoteSlot,
) -> Response<Full<Bytes>> {
    let method = request.method().as_str().to_owned();
    let path = request.uri().path().to_owned();
    let query = request.uri().query().map(str::to_owned);
    let headers = request
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect::<Vec<_>>();
    let limit = if path == "/mcp" {
        MCP_BODY_LIMIT_BYTES
    } else {
        OAUTH_BODY_LIMIT_BYTES
    };
    let body =
        match tokio::time::timeout(BODY_READ_TIMEOUT, bounded_body(request.into_body(), limit))
            .await
        {
            Ok(Ok(body)) => body,
            Ok(Err(_)) => return empty(StatusCode::BAD_REQUEST),
            Err(_) => return empty(StatusCode::REQUEST_TIMEOUT),
        };
    if path != "/mcp" && body.len() > limit {
        return empty(StatusCode::PAYLOAD_TOO_LARGE);
    }
    // Remote access turned off or replaced while the body was sent no longer serves it.
    let serving = remotes
        .read()
        .is_ok_and(|slot| slot.as_ref().is_some_and(|now| Arc::ptr_eq(now, remote)));
    if !serving {
        return empty(StatusCode::NOT_FOUND);
    }
    let outcome = remote.handle(&RemoteRequest {
        method: &method,
        path: &path,
        query: query.as_deref(),
        headers: &headers,
        body: &body,
    });
    match outcome {
        RemoteOutcome::Reply(reply) => {
            let mut built = Response::builder().status(
                StatusCode::from_u16(reply.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            );
            for (name, value) in reply.headers {
                built = built.header(name, value);
            }
            built
                .body(Full::new(Bytes::from(reply.body)))
                .unwrap_or_else(|_| empty(StatusCode::INTERNAL_SERVER_ERROR))
        }
        RemoteOutcome::ServeMcp { caller } => {
            let response = facade
                .handle_tunnel(
                    McpRequest {
                        method,
                        headers,
                        body,
                    },
                    &caller,
                )
                .await;
            facade_response(response)
        }
    }
}

/// Buffers at most one byte past the S-MCP-001 cap, which is enough for the facade to answer 413
/// in its admission order without holding an oversized body.
async fn bounded_body(mut body: Incoming, limit: usize) -> Result<Vec<u8>, hyper::Error> {
    let mut bytes = Vec::new();
    while let Some(frame) = body.frame().await {
        if let Ok(data) = frame?.into_data() {
            let room = limit + 1 - bytes.len();
            bytes.extend_from_slice(&data[..data.len().min(room)]);
            if bytes.len() > limit {
                break;
            }
        }
    }
    Ok(bytes)
}

fn empty(status: StatusCode) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::new()));
    *response.status_mut() = status;
    response
}

fn listener_failed() -> DomainError {
    DomainError::new(ErrorCode::IoError, "MCP loopback listener failed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{McpArtifactReply, PortFuture};
    use serde_json::{Value, json};
    use std::io::{Read, Write};

    const TOKEN: &str = "tXw1sO3n6b2WqQm9J0gKf8yVhZcR4dLpA7eNuTiYkMs";
    const ROTATED: &str = "Q2Vk5Yv0nLm8sX1rT4aZ7uB3cW6eH9jK2pF5gD8iM0o";

    struct CannedHost;

    impl McpHost for CannedHost {
        fn submit<'a>(&'a self, envelope: Vec<u8>) -> PortFuture<'a, Result<Vec<u8>, DomainError>> {
            Box::pin(async move {
                let request: Value = serde_json::from_slice(&envelope).unwrap();
                let mut result = json!({"tasks": []});
                if let Some(agent) = request.get("agent") {
                    result["agent"] = agent.clone();
                }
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
            Box::pin(async { Err(listener_failed()) })
        }
    }

    fn exchange(port: u16, path: &str, token: &str, method: &str, body: &Value) -> String {
        let body = serde_json::to_vec(body).unwrap();
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\
             Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
             MCP-Protocol-Version: 2026-07-28\r\nMcp-Method: {method}\r\n{name}\
             Content-Length: {length}\r\nConnection: close\r\n\r\n",
            name = if method == "tools/call" {
                "Mcp-Name: task_control\r\n"
            } else {
                ""
            },
            length = body.len(),
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(&body).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }

    /// Sends everything but the last byte of the body, then what [between] changes, then the rest.
    fn exchange_around(port: u16, host: &str, token: &str, between: impl FnOnce()) -> String {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let body = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "task_control", "arguments": {"action": "list", "input": {}}, "_meta": meta(),
        }}))
        .unwrap();
        let head = format!(
            "POST /mcp HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\n\
             Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
             MCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/call\r\n\
             Mcp-Name: task_control\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let (first, last) = body.split_at(body.len() - 1);
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(first).unwrap();
        stream.flush().unwrap();
        // The listener has read the headers by the time the body is all that is missing.
        std::thread::sleep(Duration::from_millis(200));
        between();
        stream.write_all(last).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }

    #[test]
    fn a_token_replaced_while_a_request_is_sent_no_longer_admits_it() {
        let listener = StdTcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let facade = McpFacade::new(CannedHost, "0.1.0".to_owned()).unwrap();
        let served = McpListener::serve(listener, Some(TOKEN.to_owned()), facade).unwrap();
        let host = format!("127.0.0.1:{port}");
        let kept = exchange_around(port, &host, TOKEN, || {});
        assert!(kept.starts_with("HTTP/1.1 200 OK\r\n"), "{kept}");
        let rotated = exchange_around(port, &host, TOKEN, || {
            served.set_token(Some(ROTATED.to_owned())).unwrap();
        });
        assert!(
            rotated.starts_with("HTTP/1.1 401 Unauthorized\r\n"),
            "{rotated}"
        );
        served.stop();
    }

    fn meta() -> Value {
        json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.droidbridge/requestId": "99200000-0000-4000-8000-000000000009",
        })
    }

    #[test]
    fn i10_g06_loopback_listener_frames_http_through_the_shared_facade() {
        let listener = StdTcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let facade = McpFacade::new(CannedHost, "0.1.0".to_owned()).unwrap();
        let served = McpListener::serve(listener, Some(TOKEN.to_owned()), facade).unwrap();

        let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "task_control", "arguments": {"action": "list", "input": {}}, "_meta": meta(),
        }});
        let wrong_token = exchange(port, "/mcp", ROTATED, "tools/call", &call);
        assert!(
            wrong_token.starts_with("HTTP/1.1 401 Unauthorized\r\n"),
            "{wrong_token}"
        );
        assert_eq!(
            served.last_local_call_ms(),
            None,
            "a refused token is not a call"
        );
        let answered = exchange(port, "/mcp", TOKEN, "tools/call", &call);
        assert!(served.last_local_call_ms().is_some());
        assert!(answered.starts_with("HTTP/1.1 200 OK\r\n"), "{answered}");
        assert!(
            answered
                .to_ascii_lowercase()
                .contains("content-type: application/json\r\n"),
            "{answered}"
        );
        let body: Value = serde_json::from_str(answered.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(body["result"]["structuredContent"], json!({"tasks": []}));
        assert_eq!(body["result"]["isError"], false);

        // Rotation replaces the accepted token for the very next request.
        served.set_token(Some(ROTATED.to_owned())).unwrap();
        assert_eq!(
            served.last_local_call_ms(),
            None,
            "a call with the old token is forgotten"
        );
        let refused = exchange(port, "/mcp", TOKEN, "tools/call", &call);
        assert!(
            refused.starts_with("HTTP/1.1 401 Unauthorized\r\n"),
            "{refused}"
        );
        let rotated = exchange(port, "/mcp", ROTATED, "tools/call", &call);
        assert!(rotated.starts_with("HTTP/1.1 200 OK\r\n"), "{rotated}");

        let elsewhere = exchange(port, "/sse", ROTATED, "tools/call", &call);
        assert!(
            elsewhere.starts_with("HTTP/1.1 404 Not Found\r\n"),
            "{elsewhere}"
        );

        served.stop();
        assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
    }

    struct NoCommit;

    impl crate::OAuthPersistence for NoCommit {
        fn commit(&self, _: &crate::OAuthRecords) -> Result<(), DomainError> {
            Ok(())
        }
    }

    fn raw(port: u16, request: &str) -> String {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }

    /// The public origin accepts only tokens its authorization server issued, and the loopback
    /// token only on loopback, so the tunnel never exposes the token the phone's own agents use.
    #[test]
    fn the_public_origin_serves_oauth_and_admits_only_issued_tokens() {
        const ISSUED: &str = "Zr7mQ0vT3yLx8kN2bW5cJ9fH1dS4gA6eP0oU3iY7tRq";
        let listener = StdTcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let facade = McpFacade::new(CannedHost, "0.1.0".to_owned()).unwrap();
        let served = McpListener::serve(listener, Some(TOKEN.to_owned()), facade).unwrap();
        let records = crate::OAuthRecords {
            clients: Vec::new(),
            grants: vec![crate::OAuthGrant {
                grant_id: "grant".to_owned(),
                client_id: "client".to_owned(),
                created_ms: 1,
                access_hash: crate::oauth::token_hash(ISSUED),
                access_expires_ms: u64::MAX,
                refresh_hash: crate::oauth::token_hash("refresh"),
                refresh_expires_ms: u64::MAX,
                previous_refresh_hash: None,
                replacement_unused: false,
            }],
        };
        let remote = crate::OAuthServer::new(
            crate::RemoteAccessConfig {
                public_origin: "https://pad.example.xyz".to_owned(),
            },
            records,
            Arc::new(NoCommit),
        )
        .unwrap();
        served.set_remote(Some(Arc::new(remote))).unwrap();

        let metadata = raw(
            port,
            "GET /.well-known/oauth-protected-resource HTTP/1.1\r\nHost: pad.example.xyz\r\nConnection: close\r\n\r\n",
        );
        assert!(metadata.starts_with("HTTP/1.1 200 OK\r\n"), "{metadata}");
        assert!(metadata.contains("\"resource\":\"https://pad.example.xyz/mcp\""));

        let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "task_control", "arguments": {"action": "list", "input": {}}, "_meta": meta(),
        }});
        let body = serde_json::to_string(&call).unwrap();
        let remote_call = |token: &str| {
            raw(
                port,
                &format!(
                    "POST /mcp HTTP/1.1\r\nHost: pad.example.xyz\r\nAuthorization: Bearer {token}\r\n\
                     Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
                     MCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/call\r\nMcp-Name: task_control\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                ),
            )
        };
        let refused = remote_call(TOKEN);
        assert!(
            refused.starts_with("HTTP/1.1 401 Unauthorized\r\n"),
            "{refused}"
        );
        assert!(
            refused
                .to_ascii_lowercase()
                .contains("www-authenticate: bearer resource_metadata=")
        );
        let admitted = remote_call(ISSUED);
        assert!(admitted.starts_with("HTTP/1.1 200 OK\r\n"), "{admitted}");
        let loopback = exchange(port, "/mcp", ISSUED, "tools/call", &call);
        assert!(
            loopback.starts_with("HTTP/1.1 401 Unauthorized\r\n"),
            "{loopback}"
        );
        let own = exchange(port, "/mcp", TOKEN, "tools/call", &call);
        assert!(own.starts_with("HTTP/1.1 200 OK\r\n"), "{own}");

        served.set_remote(None).unwrap();
        let off = remote_call(ISSUED);
        assert!(off.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{off}");
        served.stop();
    }

    #[test]
    fn remote_access_runs_without_local_mcp_and_refuses_loopback_calls() {
        const ISSUED: &str = "Zr7mQ0vT3yLx8kN2bW5cJ9fH1dS4gA6eP0oU3iY7tRq";
        let listener = StdTcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let facade = McpFacade::new(CannedHost, "0.1.0".to_owned()).unwrap();
        let served = McpListener::serve(listener, None, facade).unwrap();
        assert_eq!(served.local_state(), "stopped");
        assert!(served.is_idle());

        let records = crate::OAuthRecords {
            clients: vec![crate::OAuthClient {
                client_id: "client".to_owned(),
                client_name: None,
                redirect_uris: vec!["https://agent.example/callback".to_owned()],
                registered_ms: 1,
            }],
            grants: vec![crate::OAuthGrant {
                grant_id: "grant".to_owned(),
                client_id: "client".to_owned(),
                created_ms: 1,
                access_hash: crate::oauth::token_hash(ISSUED),
                access_expires_ms: u64::MAX,
                refresh_hash: crate::oauth::token_hash("refresh"),
                refresh_expires_ms: u64::MAX,
                previous_refresh_hash: None,
                replacement_unused: false,
            }],
        };
        let remote = crate::OAuthServer::new(
            crate::RemoteAccessConfig {
                public_origin: "https://pad.example.xyz".to_owned(),
            },
            records,
            Arc::new(NoCommit),
        )
        .unwrap();
        served.set_remote(Some(Arc::new(remote))).unwrap();
        assert!(!served.is_idle());
        assert_eq!(served.local_state(), "stopped");

        let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "task_control", "arguments": {"action": "list", "input": {}}, "_meta": meta(),
        }});
        let loopback = exchange(port, "/mcp", TOKEN, "tools/call", &call);
        assert!(
            loopback.starts_with("HTTP/1.1 404 Not Found\r\n"),
            "{loopback}"
        );

        let body = serde_json::to_string(&call).unwrap();
        let admitted = raw(
            port,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: pad.example.xyz\r\nAuthorization: Bearer {ISSUED}\r\n\
                 Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
                 MCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/call\r\nMcp-Name: task_control\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(admitted.starts_with("HTTP/1.1 200 OK\r\n"), "{admitted}");
        assert!(
            admitted.contains(r#""agent":"agent.example""#),
            "{admitted}"
        );

        // Turning Local MCP on dynamically keeps the same listener and admits loopback calls.
        served.set_token(Some(TOKEN.to_owned())).unwrap();
        assert_eq!(served.local_state(), "running");
        let own = exchange(port, "/mcp", TOKEN, "tools/call", &call);
        assert!(own.starts_with("HTTP/1.1 200 OK\r\n"), "{own}");
        assert!(!own.contains(r#""agent""#), "{own}");
        served.stop();
    }

    #[test]
    fn a_silent_connection_is_closed_by_the_header_timeout() {
        let listener = StdTcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let facade = McpFacade::new(CannedHost, "0.1.0".to_owned()).unwrap();
        let served = McpListener::serve(listener, Some(TOKEN.to_owned()), facade).unwrap();

        let mut silent = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        silent
            .set_read_timeout(Some(HEADER_READ_TIMEOUT + Duration::from_secs(5)))
            .unwrap();
        let mut rest = Vec::new();
        // The server ends the exchange; a client-side read timeout would fail this read instead.
        silent.read_to_end(&mut rest).unwrap();

        served.stop();
    }
}
