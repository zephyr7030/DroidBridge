//! Remote access through a public HTTPS address (the owner's tunnel to the loopback listener):
//! an OAuth 2.1 authorization server in the shape the MCP authorization specification asks for.
//! A remote client registers itself, the owner approves it on the authorization page with the
//! PIN, and the client then calls `/mcp` with a token this server issued. The loopback token never
//! leaves the phone, and each approval can be revoked on its own.

use crate::McpCaller;
use base64::Engine as _;
use domain::DomainError;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    fmt::Write as _,
    sync::{Arc, Mutex, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

const ACCESS_TOKEN_MS: u64 = 60 * 60 * 1000;
const REFRESH_TOKEN_MS: u64 = 30 * 24 * 60 * 60 * 1000;
const AUTHORIZATION_MS: u64 = 10 * 60 * 1000;
const PAIRING_TTL_MS: u64 = 10 * 60 * 1000;
const CODE_MS: u64 = 60 * 1000;
/// How long a repeated refresh gets the answer it already got: an agent may refresh from several
/// workers at once.
const REFRESH_REPLAY_MS: u64 = 60 * 1000;
const PIN_ATTEMPTS: u32 = 5;
/// Registration needs no credential, so unapproved clients stay in memory and the oldest one
/// makes room for a new one.
const MAX_PENDING_CLIENTS: usize = 32;
const MAX_PENDING_AUTHORIZATIONS: usize = 32;
const MAX_CODES: usize = 32;
const MAX_GRANTS: usize = 32;
/// Gemini registers six: three Google redirect hosts, each with two paths.
const MAX_REDIRECT_URIS: usize = 16;
const MAX_URI_CHARS: usize = 2_048;
const MAX_CLIENT_NAME_CHARS: usize = 100;
const MAX_CLIENT_ID_CHARS: usize = 128;
/// `state` is opaque to us (RFC 6749 §4.1.1); Gemini sends an encrypted one of about 1.1 KiB.
const MAX_STATE_CHARS: usize = 8_192;
pub const OAUTH_BODY_LIMIT_BYTES: usize = 16 * 1024;

/// The owner's settings for remote access.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteAccessConfig {
    /// `https://host[:port]`, as [normalize_public_origin] returns it.
    pub public_origin: String,
}

/// An active on-demand 6-digit pairing code shown once on the device UI.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PairingSession {
    pub code: String,
    pub expires_ms: u64,
}

/// What survives a restart: the approved clients and their grants, with token hashes only.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OAuthRecords {
    pub clients: Vec<OAuthClient>,
    pub grants: Vec<OAuthGrant>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OAuthClient {
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_name: Option<String>,
    pub redirect_uris: Vec<String>,
    pub registered_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OAuthGrant {
    pub grant_id: String,
    pub client_id: String,
    pub created_ms: u64,
    pub access_hash: String,
    pub access_expires_ms: u64,
    pub refresh_hash: String,
    pub refresh_expires_ms: u64,
    /// The refresh token this one replaced. Presenting it once the replacement is in use means it
    /// was copied, so the grant is revoked (OAuth 2.1 §4.3.1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_refresh_hash: Option<String>,
    /// The replacement has not been used, so its reply may never have reached the agent over the
    /// tunnel; until then the replaced token still refreshes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replacement_unused: bool,
}

/// One approved client as the owner sees it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct RemoteClientSummary {
    pub client_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_name: Option<String>,
    pub redirect_host: String,
    pub authorized_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_used_ms: Option<u64>,
}

/// Commits the records before the server applies them, so an approval or a revocation that is
/// answered is also durable.
pub trait OAuthPersistence: Send + Sync {
    fn commit(&self, records: &OAuthRecords) -> Result<(), DomainError>;
}

/// One HTTP request addressed to the public origin.
pub struct RemoteRequest<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
}

#[derive(Debug, Eq, PartialEq)]
pub struct HttpReply {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum RemoteOutcome {
    Reply(HttpReply),
    /// The call carried the valid access token of `caller`; the MCP facade serves it.
    ServeMcp {
        caller: McpCaller,
    },
}

pub struct OAuthServer {
    config: RemoteAccessConfig,
    authority: String,
    persistence: Arc<dyn OAuthPersistence>,
    inner: Mutex<Inner>,
}

struct ActivePairing {
    salt: String,
    hash: String,
    expires_ms: u64,
    failures: u32,
}

#[derive(Clone, Copy)]
enum PairingNotice {
    None,
    NotActive,
    Wrong(u32),
    Locked,
}

/// Why an agent that asked for an authorization, or for a new token of one, got none. The agent
/// decides whether it shows the reason, so the owner sees the last one on the phone too.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthFailure {
    OtherAddress,
    CodeUnknown,
    CodeExpired,
    RedirectMismatch,
    VerifierMismatch,
    OtherClient,
    RefreshReused,
    RefreshUnknown,
    RefreshExpired,
    NotSaved,
}

impl AuthFailure {
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::OtherAddress => "other_address",
            Self::CodeUnknown => "code_unknown",
            Self::CodeExpired => "code_expired",
            Self::RedirectMismatch => "redirect_mismatch",
            Self::VerifierMismatch => "verifier_mismatch",
            Self::OtherClient => "other_client",
            Self::RefreshReused => "refresh_reused",
            Self::RefreshUnknown => "refresh_unknown",
            Self::RefreshExpired => "refresh_expired",
            Self::NotSaved => "not_saved",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::OtherAddress => {
                "resource is not this phone's address; add the connection again with the address DroidBridge shows"
            }
            Self::CodeUnknown => "the code is unknown or was already used; connect again",
            Self::CodeExpired => "the code expired, it is valid for 60 seconds; connect again",
            Self::RedirectMismatch => {
                "redirect_uri is not the one the authorization was requested with"
            }
            Self::VerifierMismatch => {
                "code_verifier does not match the code_challenge the authorization was requested with"
            }
            Self::OtherClient => "it was issued to another client_id; connect again",
            Self::RefreshReused => {
                "the refresh token was already used, so its authorization was revoked; connect again"
            }
            Self::RefreshUnknown => {
                "the refresh token is unknown, its authorization may have been revoked; connect again"
            }
            Self::RefreshExpired => {
                "the refresh token expired after 30 days without use; connect again"
            }
            Self::NotSaved => "the grant could not be saved on the phone",
        }
    }

    fn error(self) -> (u16, &'static str) {
        match self {
            Self::OtherAddress => (400, "invalid_target"),
            Self::NotSaved => (500, "server_error"),
            _ => (400, "invalid_grant"),
        }
    }
}

struct Inner {
    last_failure: Option<(AuthFailure, u64)>,
    records: OAuthRecords,
    pending_clients: VecDeque<OAuthClient>,
    authorizations: HashMap<String, PendingAuthorization>,
    codes: HashMap<String, IssuedCode>,
    pairing: Option<ActivePairing>,
    last_used: HashMap<String, u64>,
    /// The last refresh of each grant, by grant id. Memory only: it holds the tokens themselves.
    refreshed: HashMap<String, Refreshed>,
}

struct Refreshed {
    presented_hash: String,
    access: String,
    refresh: String,
    until_ms: u64,
}

struct PendingAuthorization {
    client_id: String,
    redirect_uri: String,
    state: Option<String>,
    code_challenge: String,
    created_ms: u64,
}

struct IssuedCode {
    client_id: String,
    redirect_uri: String,
    code_challenge: String,
    expires_ms: u64,
}

impl OAuthServer {
    pub fn new(
        config: RemoteAccessConfig,
        records: OAuthRecords,
        persistence: Arc<dyn OAuthPersistence>,
    ) -> Result<Self, DomainError> {
        let authority = config
            .public_origin
            .strip_prefix("https://")
            .filter(|_| {
                normalize_public_origin(&config.public_origin).as_ref()
                    == Some(&config.public_origin)
            })
            .ok_or_else(|| DomainError::invalid("remote access origin is invalid"))?
            .to_ascii_lowercase();
        Ok(Self {
            config,
            authority,
            persistence,
            inner: Mutex::new(Inner {
                last_failure: None,
                records,
                pending_clients: VecDeque::new(),
                authorizations: HashMap::new(),
                codes: HashMap::new(),
                pairing: None,
                last_used: HashMap::new(),
                refreshed: HashMap::new(),
            }),
        })
    }

    /// Whether the request names the public origin. Requests to any other host are the loopback
    /// listener's.
    pub fn serves(&self, host: Option<&str>) -> bool {
        host.is_some_and(|host| host.eq_ignore_ascii_case(&self.authority))
    }

    pub fn handle(&self, request: &RemoteRequest<'_>) -> RemoteOutcome {
        match header(request.headers, "origin") {
            Ok(None) => {}
            Ok(Some(origin)) if origin.eq_ignore_ascii_case(&self.config.public_origin) => {}
            _ => return RemoteOutcome::Reply(status_only(403)),
        }
        let now = now_ms();
        let reply = match (request.method, request.path) {
            (_, "/mcp") => return self.authorize_mcp(request.headers, now),
            ("GET", "/.well-known/oauth-protected-resource")
            | ("GET", "/.well-known/oauth-protected-resource/mcp") => {
                json_reply(200, &self.resource_metadata())
            }
            ("GET", "/.well-known/oauth-authorization-server") => {
                json_reply(200, &self.server_metadata())
            }
            ("POST", "/oauth/register") => self.register(request.body, now),
            ("GET", "/oauth/authorize") => self.begin_authorization(request.query, now),
            ("POST", "/oauth/authorize") => self.decide_authorization(request.body, now),
            ("POST", "/oauth/token") => self.token(request.body, now),
            ("POST", "/oauth/revoke") => self.revoke(request.body),
            (_, "/oauth/register" | "/oauth/authorize" | "/oauth/token" | "/oauth/revoke") => {
                status_only(405)
            }
            _ => status_only(404),
        };
        RemoteOutcome::Reply(reply)
    }

    /// Issues a fresh 6-digit, 10-minute, single-use pairing code in place without disturbing
    /// any pending client registrations or open authorization pages.
    pub fn start_pairing(&self) -> PairingSession {
        let now = now_ms();
        let code = random_pairing_code();
        let salt = random_token();
        let hash = hash_pin(salt.as_bytes(), &code);
        let expires_ms = now + PAIRING_TTL_MS;
        let mut inner = self.lock();
        inner.pairing = Some(ActivePairing {
            salt,
            hash,
            expires_ms,
            failures: 0,
        });
        PairingSession { code, expires_ms }
    }

    /// Returns the expiry timestamp (epoch ms) of the active pairing session, if any.
    pub fn pairing_expires_ms(&self) -> Option<u64> {
        let now = now_ms();
        let mut inner = self.lock();
        if inner
            .pairing
            .as_ref()
            .is_some_and(|pairing| pairing.expires_ms <= now)
        {
            inner.pairing = None;
        }
        inner.pairing.as_ref().map(|pairing| pairing.expires_ms)
    }

    /// The last refused authorization and when it was, until an agent is authorized.
    pub fn last_failure(&self) -> Option<(AuthFailure, u64)> {
        self.lock().last_failure
    }

    /// The approved clients, one entry each, newest approval first.
    pub fn clients(&self) -> Vec<RemoteClientSummary> {
        let inner = self.lock();
        client_summaries(&inner.records, &inner.last_used, now_ms())
    }

    /// Removes the client and every token issued to it.
    pub fn revoke_client(&self, client_id: &str) -> Result<bool, DomainError> {
        let mut inner = self.lock();
        let mut records = inner.records.clone();
        if !remove_client(&mut records, client_id) {
            return Ok(false);
        }
        self.persistence.commit(&records)?;
        inner.records = records;
        Ok(true)
    }

    /// Keeps `name`, which is not blank, as the owner's name for the client.
    pub fn rename_client(&self, client_id: &str, name: &str) -> Result<bool, DomainError> {
        let mut inner = self.lock();
        let mut records = inner.records.clone();
        if !rename_client(&mut records, client_id, name) {
            return Ok(false);
        }
        self.persistence.commit(&records)?;
        inner.records = records;
        Ok(true)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn resource(&self) -> String {
        format!("{}/mcp", self.config.public_origin)
    }

    fn resource_metadata(&self) -> Value {
        json!({
            "resource": self.resource(),
            "authorization_servers": [self.config.public_origin],
            "bearer_methods_supported": ["header"],
            "resource_name": "DroidBridge",
        })
    }

    fn server_metadata(&self) -> Value {
        let origin = &self.config.public_origin;
        json!({
            "issuer": origin,
            "authorization_endpoint": format!("{origin}/oauth/authorize"),
            "token_endpoint": format!("{origin}/oauth/token"),
            "registration_endpoint": format!("{origin}/oauth/register"),
            "revocation_endpoint": format!("{origin}/oauth/revoke"),
            "response_types_supported": ["code"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["none"],
            "revocation_endpoint_auth_methods_supported": ["none"],
            "authorization_response_iss_parameter_supported": true,
        })
    }

    fn authorize_mcp(&self, headers: &[(String, String)], now: u64) -> RemoteOutcome {
        let challenge = |error: Option<&str>| {
            let mut value = format!(
                "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp\"",
                self.config.public_origin
            );
            if let Some(error) = error {
                let _ = write!(value, ", error=\"{error}\"");
            }
            RemoteOutcome::Reply(HttpReply {
                status: 401,
                headers: vec![("WWW-Authenticate", value)],
                body: Vec::new(),
            })
        };
        let token = match header(headers, "authorization") {
            Ok(Some(value)) => match value.strip_prefix("Bearer ") {
                Some(token) => token,
                None => return challenge(Some("invalid_request")),
            },
            Ok(None) => return challenge(None),
            Err(()) => return challenge(Some("invalid_request")),
        };
        let hash = token_hash(token);
        let mut inner = self.lock();
        let Some(index) = inner.records.grants.iter().position(|grant| {
            constant_eq(&grant.access_hash, &hash) && grant.access_expires_ms > now
        }) else {
            return challenge(Some("invalid_token"));
        };
        if inner.records.grants[index].replacement_unused {
            inner.records.grants[index].replacement_unused = false;
            // Not saved, the replaced token only stays usable until the next refresh is.
            let _ = self.persistence.commit(&inner.records);
        }
        let grant_id = inner.records.grants[index].grant_id.clone();
        inner.last_used.insert(grant_id, now);
        let client_id = &inner.records.grants[index].client_id;
        let agent = inner
            .records
            .clients
            .iter()
            .find(|client| &client.client_id == client_id)
            .and_then(|client| client.client_name.clone().or_else(|| redirect_host(client)));
        RemoteOutcome::ServeMcp {
            caller: McpCaller {
                id: client_id.clone().into(),
                agent: agent.map(Into::into),
            },
        }
    }

    fn register(&self, body: &[u8], now: u64) -> HttpReply {
        let Ok(Value::Object(metadata)) = serde_json::from_slice::<Value>(body) else {
            return oauth_error(
                400,
                "invalid_client_metadata",
                "the body is not a JSON object",
            );
        };
        let Some(uris) = metadata.get("redirect_uris").and_then(Value::as_array) else {
            return oauth_error(400, "invalid_redirect_uri", "redirect_uris is required");
        };
        if uris.is_empty() || uris.len() > MAX_REDIRECT_URIS {
            return oauth_error(
                400,
                "invalid_redirect_uri",
                "one to sixteen redirect_uris are accepted",
            );
        }
        let mut redirect_uris = Vec::with_capacity(uris.len());
        for uri in uris {
            match uri.as_str().filter(|uri| redirect_uri_is_acceptable(uri)) {
                Some(uri) => redirect_uris.push(uri.to_owned()),
                None => {
                    return oauth_error(
                        400,
                        "invalid_redirect_uri",
                        "a redirect URI must be https, or http on a loopback address",
                    );
                }
            }
        }
        for (field, accepted) in [
            ("grant_types", &["authorization_code", "refresh_token"][..]),
            ("response_types", &["code"][..]),
        ] {
            if let Some(values) = metadata.get(field) {
                let valid = values.as_array().is_some_and(|values| {
                    values.iter().all(|value| {
                        value
                            .as_str()
                            .is_some_and(|value| accepted.contains(&value))
                    })
                });
                if !valid {
                    return oauth_error(
                        400,
                        "invalid_client_metadata",
                        &format!("{field} accepts only {}", accepted.join(", ")),
                    );
                }
            }
        }
        let client_name = metadata
            .get("client_name")
            .and_then(Value::as_str)
            .and_then(kept_name);
        let client = OAuthClient {
            client_id: random_token(),
            client_name,
            redirect_uris,
            registered_ms: now,
        };
        Self::remember_pending(&mut self.lock(), client.clone());
        // Every client is public: PKCE binds the code to the client that asked for it.
        let mut body = json!({
            "client_id": client.client_id,
            "client_id_issued_at": now / 1000,
            "redirect_uris": client.redirect_uris,
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
        });
        if let Some(name) = &client.client_name {
            body["client_name"] = Value::from(name.clone());
        }
        json_reply(201, &body)
    }

    fn remember_pending(inner: &mut Inner, client: OAuthClient) {
        if inner.pending_clients.len() >= MAX_PENDING_CLIENTS {
            inner.pending_clients.pop_front();
        }
        inner.pending_clients.push_back(client);
    }

    /// Takes a client that is not registered. A restart, an eviction or a revocation forgets one,
    /// while Gemini keeps one `client_id` per address and never registers again; Muse can ask its
    /// user for an id instead of registering, and any they enter will do. Anyone may register any
    /// acceptable redirect URI, so this grants nothing a registration would not; the pairing code
    /// still decides.
    fn adopt(client_id: &str, redirect_uri: &str, now: u64) -> Option<OAuthClient> {
        let usable = (1..=MAX_CLIENT_ID_CHARS).contains(&client_id.len())
            && client_id.bytes().all(|byte| byte.is_ascii_graphic())
            && !McpCaller::is_connection(client_id);
        (usable && redirect_uri_is_acceptable(redirect_uri)).then(|| OAuthClient {
            client_id: client_id.to_owned(),
            client_name: None,
            redirect_uris: vec![redirect_uri.to_owned()],
            registered_ms: now,
        })
    }

    fn client(inner: &Inner, client_id: &str) -> Option<OAuthClient> {
        inner
            .records
            .clients
            .iter()
            .chain(inner.pending_clients.iter())
            .find(|client| client.client_id == client_id)
            .cloned()
    }

    fn begin_authorization(&self, query: Option<&str>, now: u64) -> HttpReply {
        let Some(params) = query.and_then(form_params) else {
            return page(
                400,
                &self.notice("请求无效 / Invalid request", "授权参数无法读取。"),
            );
        };
        let param = |name: &str| params.get(name).map(String::as_str);
        let mut inner = self.lock();
        let known = param("client_id").and_then(|id| Self::client(&inner, id));
        let client = match known {
            Some(client) => client,
            None => {
                let Some(client) = param("client_id")
                    .zip(param("redirect_uri"))
                    .and_then(|(id, uri)| Self::adopt(id, uri, now))
                else {
                    return page(
                        400,
                        &self.notice(
                            "未知的客户端 / Unknown client",
                            "智能体没有提供可用的 Client ID 或回调地址。请在智能体里重新添加连接。 / The agent sent no usable client ID or redirect URI. Add the connection again in your agent.",
                        ),
                    );
                };
                Self::remember_pending(&mut inner, client.clone());
                client
            }
        };
        let redirect_uri = match param("redirect_uri") {
            Some(uri) if client.redirect_uris.iter().any(|known| known == uri) => uri.to_owned(),
            None if client.redirect_uris.len() == 1 => client.redirect_uris[0].clone(),
            _ => {
                return page(
                    400,
                    &self.notice(
                        "回调地址不符 / Redirect URI mismatch",
                        "回调地址与注册时不一致。",
                    ),
                );
            }
        };
        let state = param("state").map(str::to_owned);
        let refuse = |error: &str, description: &str, state: Option<&str>| {
            self.redirect(
                &redirect_uri,
                &[("error", error), ("error_description", description)],
                state,
            )
        };
        if state
            .as_ref()
            .is_some_and(|state| state.len() > MAX_STATE_CHARS)
        {
            return refuse("invalid_request", "state is too long", None);
        }
        if param("response_type") != Some("code") {
            return refuse(
                "unsupported_response_type",
                "response_type must be code",
                state.as_deref(),
            );
        }
        let challenge = match (param("code_challenge"), param("code_challenge_method")) {
            (Some(challenge), Some("S256")) if is_code_challenge(challenge) => challenge.to_owned(),
            _ => {
                return refuse(
                    "invalid_request",
                    "a code_challenge with the method S256 is required",
                    state.as_deref(),
                );
            }
        };
        if param("resource").is_some_and(|resource| resource != self.resource()) {
            inner.last_failure = Some((AuthFailure::OtherAddress, now));
            return refuse(
                "invalid_target",
                AuthFailure::OtherAddress.description(),
                state.as_deref(),
            );
        }
        inner
            .authorizations
            .retain(|_, pending| now.saturating_sub(pending.created_ms) < AUTHORIZATION_MS);
        if inner.authorizations.len() >= MAX_PENDING_AUTHORIZATIONS
            && let Some(oldest) = inner
                .authorizations
                .iter()
                .min_by_key(|(_, pending)| pending.created_ms)
                .map(|(id, _)| id.clone())
        {
            inner.authorizations.remove(&oldest);
        }
        let request_id = random_token();
        inner.authorizations.insert(
            request_id.clone(),
            PendingAuthorization {
                client_id: client.client_id.clone(),
                redirect_uri: redirect_uri.clone(),
                state,
                code_challenge: challenge,
                created_ms: now,
            },
        );
        drop(inner);
        page(
            200,
            &self.consent(&client, &redirect_uri, &request_id, PairingNotice::None),
        )
    }

    fn decide_authorization(&self, body: &[u8], now: u64) -> HttpReply {
        let Some(params) = std::str::from_utf8(body).ok().and_then(form_params) else {
            return page(
                400,
                &self.notice("请求无效 / Invalid request", "表单无法读取。"),
            );
        };
        let Some(request_id) = params.get("request") else {
            return page(
                400,
                &self.notice("请求无效 / Invalid request", "缺少授权请求。"),
            );
        };
        let mut inner = self.lock();
        let Some(pending) = inner
            .authorizations
            .remove(request_id)
            .filter(|pending| now.saturating_sub(pending.created_ms) < AUTHORIZATION_MS)
        else {
            return page(
                400,
                &self.notice(
                    "授权已过期 / Authorization expired",
                    "请回到智能体重新发起连接。",
                ),
            );
        };
        let state = pending.state.clone();
        if params.get("decision").map(String::as_str) == Some("deny") {
            return self.redirect(
                &pending.redirect_uri,
                &[("error", "access_denied")],
                state.as_deref(),
            );
        }
        let Some(client) = Self::client(&inner, &pending.client_id) else {
            return page(
                400,
                &self.notice("未知的客户端 / Unknown client", "客户端注册已过期。"),
            );
        };
        let raw_pin = params.get("pin").map(String::as_str).unwrap_or_default();
        let pin: String = raw_pin.chars().filter(|c| !c.is_whitespace()).collect();
        let matched = match inner.pairing.as_mut() {
            Some(pairing) if pairing.expires_ms > now => {
                if constant_eq(&hash_pin(pairing.salt.as_bytes(), &pin), &pairing.hash) {
                    inner.pairing = None;
                    Ok(())
                } else {
                    pairing.failures += 1;
                    let remaining = PIN_ATTEMPTS.saturating_sub(pairing.failures);
                    if remaining == 0 {
                        inner.pairing = None;
                        Err((429, PairingNotice::Locked))
                    } else {
                        Err((401, PairingNotice::Wrong(remaining)))
                    }
                }
            }
            _ => {
                inner.pairing = None;
                Err((401, PairingNotice::NotActive))
            }
        };
        if let Err((status, notice)) = matched {
            let redirect_uri = pending.redirect_uri.clone();
            inner.authorizations.insert(request_id.clone(), pending);
            return page(
                status,
                &self.consent(&client, &redirect_uri, request_id, notice),
            );
        }
        inner.codes.retain(|_, code| code.expires_ms > now);
        if inner.codes.len() >= MAX_CODES
            && let Some(oldest) = inner
                .codes
                .iter()
                .min_by_key(|(_, code)| code.expires_ms)
                .map(|(hash, _)| hash.clone())
        {
            inner.codes.remove(&oldest);
        }
        let code = random_token();
        inner.codes.insert(
            token_hash(&code),
            IssuedCode {
                client_id: pending.client_id,
                redirect_uri: pending.redirect_uri.clone(),
                code_challenge: pending.code_challenge,
                expires_ms: now + CODE_MS,
            },
        );
        self.redirect(&pending.redirect_uri, &[("code", &code)], state.as_deref())
    }

    fn token(&self, body: &[u8], now: u64) -> HttpReply {
        let Some(params) = std::str::from_utf8(body).ok().and_then(form_params) else {
            return oauth_error(400, "invalid_request", "the body is not a form");
        };
        let param = |name: &str| params.get(name).map(String::as_str);
        let refuse = |inner: &mut Inner, failure: AuthFailure| {
            inner.last_failure = Some((failure, now));
            let (status, error) = failure.error();
            oauth_error(status, error, failure.description())
        };
        if param("resource").is_some_and(|resource| resource != self.resource()) {
            return refuse(&mut self.lock(), AuthFailure::OtherAddress);
        }
        let Some(client_id) = param("client_id") else {
            return oauth_error(400, "invalid_client", "client_id is required");
        };
        let mut inner = self.lock();
        match param("grant_type") {
            Some("authorization_code") => {
                let (Some(code), Some(verifier)) = (param("code"), param("code_verifier")) else {
                    return oauth_error(
                        400,
                        "invalid_request",
                        "code and code_verifier are required",
                    );
                };
                let Some(issued) = inner.codes.remove(&token_hash(code)) else {
                    return refuse(&mut inner, AuthFailure::CodeUnknown);
                };
                let mismatch = if issued.client_id != client_id {
                    Some(AuthFailure::OtherClient)
                } else if issued.expires_ms <= now {
                    Some(AuthFailure::CodeExpired)
                } else if param("redirect_uri").is_some_and(|uri| uri != issued.redirect_uri) {
                    Some(AuthFailure::RedirectMismatch)
                } else if !is_code_verifier(verifier)
                    || !constant_eq(&pkce_challenge(verifier), &issued.code_challenge)
                {
                    Some(AuthFailure::VerifierMismatch)
                } else {
                    None
                };
                if let Some(failure) = mismatch {
                    return refuse(&mut inner, failure);
                }
                let Some(client) = Self::client(&inner, client_id) else {
                    return oauth_error(400, "invalid_client", "the client is unknown");
                };
                let mut records = inner.records.clone();
                if !records
                    .clients
                    .iter()
                    .any(|known| known.client_id == client.client_id)
                {
                    records.clients.push(client.clone());
                }
                let (grant, access, refresh) = new_grant(client_id, now);
                records.grants.push(grant);
                evict_oldest_grants(&mut records);
                if self.persistence.commit(&records).is_err() {
                    return refuse(&mut inner, AuthFailure::NotSaved);
                }
                inner.last_failure = None;
                inner
                    .pending_clients
                    .retain(|pending| pending.client_id != client.client_id);
                inner.records = records;
                token_reply(&access, &refresh)
            }
            Some("refresh_token") => {
                let Some(refresh) = param("refresh_token") else {
                    return oauth_error(400, "invalid_request", "refresh_token is required");
                };
                let hash = token_hash(refresh);
                inner.refreshed.retain(|_, last| last.until_ms > now);
                let mut records = inner.records.clone();
                let replaced = records.grants.iter().position(|grant| {
                    grant
                        .previous_refresh_hash
                        .as_deref()
                        .is_some_and(|previous| constant_eq(previous, &hash))
                });
                if let Some(index) = replaced {
                    let grant = &records.grants[index];
                    if let Some(last) = inner.refreshed.get(&grant.grant_id)
                        && grant.client_id == client_id
                        && constant_eq(&last.presented_hash, &hash)
                    {
                        return token_reply(&last.access, &last.refresh);
                    }
                }
                if let Some(index) =
                    replaced.filter(|index| !records.grants[*index].replacement_unused)
                {
                    records.grants.remove(index);
                    retain_granted_clients(&mut records);
                    // It ends here even when that cannot be saved; the next save takes it along.
                    let _ = self.persistence.commit(&records);
                    inner.records = records;
                    return refuse(&mut inner, AuthFailure::RefreshReused);
                }
                let Some(index) = replaced.or_else(|| {
                    records
                        .grants
                        .iter()
                        .position(|grant| constant_eq(&grant.refresh_hash, &hash))
                }) else {
                    return refuse(&mut inner, AuthFailure::RefreshUnknown);
                };
                if records.grants[index].client_id != client_id {
                    return refuse(&mut inner, AuthFailure::OtherClient);
                }
                if records.grants[index].refresh_expires_ms <= now {
                    return refuse(&mut inner, AuthFailure::RefreshExpired);
                }
                let access = random_token();
                let next_refresh = random_token();
                let grant = &mut records.grants[index];
                grant.previous_refresh_hash = Some(hash.clone());
                grant.refresh_hash = token_hash(&next_refresh);
                grant.replacement_unused = true;
                let grant_id = grant.grant_id.clone();
                grant.access_hash = token_hash(&access);
                grant.access_expires_ms = now + ACCESS_TOKEN_MS;
                grant.refresh_expires_ms = now + REFRESH_TOKEN_MS;
                if self.persistence.commit(&records).is_err() {
                    return refuse(&mut inner, AuthFailure::NotSaved);
                }
                inner.records = records;
                let reply = token_reply(&access, &next_refresh);
                inner.refreshed.insert(
                    grant_id,
                    Refreshed {
                        presented_hash: hash,
                        access,
                        refresh: next_refresh,
                        until_ms: now + REFRESH_REPLAY_MS,
                    },
                );
                reply
            }
            _ => oauth_error(
                400,
                "unsupported_grant_type",
                "only authorization_code and refresh_token",
            ),
        }
    }

    /// Revokes the grant the token belongs to; an unknown token is answered the same (RFC 7009).
    fn revoke(&self, body: &[u8]) -> HttpReply {
        let Some(params) = std::str::from_utf8(body).ok().and_then(form_params) else {
            return oauth_error(400, "invalid_request", "the body is not a form");
        };
        let Some(token) = params.get("token") else {
            return oauth_error(400, "invalid_request", "token is required");
        };
        let hash = token_hash(token);
        let mut inner = self.lock();
        let mut records = inner.records.clone();
        let before = records.grants.len();
        records.grants.retain(|grant| {
            !constant_eq(&grant.access_hash, &hash) && !constant_eq(&grant.refresh_hash, &hash)
        });
        if records.grants.len() != before {
            retain_granted_clients(&mut records);
            if self.persistence.commit(&records).is_err() {
                return oauth_error(500, "server_error", "the revocation could not be saved");
            }
            inner.records = records;
        }
        status_only(200)
    }

    fn redirect(
        &self,
        redirect_uri: &str,
        pairs: &[(&str, &str)],
        state: Option<&str>,
    ) -> HttpReply {
        let Ok(mut location) = Url::parse(redirect_uri) else {
            return page(400, &self.notice("回调地址无效 / Invalid redirect URI", ""));
        };
        {
            let mut query = location.query_pairs_mut();
            for (name, value) in pairs {
                query.append_pair(name, value);
            }
            if let Some(state) = state {
                query.append_pair("state", state);
            }
            query.append_pair("iss", &self.config.public_origin);
        }
        HttpReply {
            status: 302,
            headers: vec![
                ("Location", location.to_string()),
                ("Cache-Control", "no-store".to_owned()),
            ],
            body: Vec::new(),
        }
    }

    fn notice(&self, title: &str, message: &str) -> String {
        format!(
            "<h1>{}</h1><p>{}</p>",
            escape_html(title),
            escape_html(message)
        )
    }

    fn consent(
        &self,
        client: &OAuthClient,
        redirect_uri: &str,
        request_id: &str,
        notice: PairingNotice,
    ) -> String {
        let name = client
            .client_name
            .as_deref()
            .unwrap_or("未命名智能体 / Unnamed agent");
        let destination = Url::parse(redirect_uri)
            .ok()
            .and_then(|uri| uri.host_str().map(str::to_owned))
            .unwrap_or_default();
        let mut html = format!(
            "<h1>授权远程访问 / Authorize remote access</h1>\
             <p><b>{}</b> 请求控制这台手机上的卓爱桥（DroidBridge）。<br>\
             <b>{}</b> is asking to control DroidBridge on this phone.</p>\
             <p>授权后，它可以使用你已在手机上授予 DroidBridge 的全部权限。你可随时在手机上吊销。<br>\
             It can then use every permission you have granted DroidBridge on this phone. You can revoke it there at any time.</p>\
             <p>授权后会返回到 / Returns to: <code>{}</code></p>\
             <p>请在手机「卓爱桥 → 智能体连接 → 远程连接」中点击<b>获取配对码</b>。<br>\
             Tap <b>Get pairing code</b> in DroidBridge → Agent connection → Remote connection on your phone.</p>",
            escape_html(name),
            escape_html(name),
            escape_html(&destination),
        );
        match notice {
            PairingNotice::None => {}
            PairingNotice::NotActive => {
                html.push_str(
                    "<p class=e>当前未开启配对或配对码已过期。请在手机点击「获取配对码」，输入新配对码后再点授权。<br>Pairing is not active or has expired. Tap 'Get pairing code' on your phone, then try again.</p>",
                );
            }
            PairingNotice::Locked => {
                html.push_str(
                    "<p class=e>配对码错误次数过多，已自动作废。请在手机重新获取配对码。<br>Too many wrong codes; this code has been invalidated. Get a new pairing code on your phone.</p>",
                );
            }
            PairingNotice::Wrong(remaining) => {
                let _ = write!(
                    html,
                    "<p class=e>配对码不正确，还可以再试 {remaining} 次。<br>Wrong pairing code; {remaining} attempts left.</p>"
                );
            }
        }
        let _ = write!(
            html,
            "<form method=post action=\"/oauth/authorize\">\
             <input type=hidden name=request value=\"{}\">\
             <label>配对码 / Pairing code <input type=text inputmode=numeric name=pin autocomplete=one-time-code autofocus></label>\
             <p><button name=decision value=allow>授权 / Authorize</button> \
             <button name=decision value=deny>拒绝 / Deny</button></p></form>",
            escape_html(request_id),
        );
        html
    }
}

fn redirect_host(client: &OAuthClient) -> Option<String> {
    let uri = Url::parse(client.redirect_uris.first()?).ok()?;
    uri.host_str().map(str::to_owned)
}

/// The clients in `records` whose approval still holds at `now`, newest first. `last_used` holds when each grant
/// last called, as far as the running server has seen.
pub fn client_summaries(
    records: &OAuthRecords,
    last_used: &HashMap<String, u64>,
    now: u64,
) -> Vec<RemoteClientSummary> {
    let mut summaries = records
        .clients
        .iter()
        .filter_map(|client| {
            let grants = records.grants.iter().filter(|grant| {
                grant.client_id == client.client_id && grant.refresh_expires_ms > now
            });
            Some(RemoteClientSummary {
                client_id: client.client_id.clone(),
                client_name: client.client_name.clone(),
                redirect_host: redirect_host(client).unwrap_or_default(),
                authorized_ms: grants.clone().map(|grant| grant.created_ms).max()?,
                last_used_ms: grants
                    .filter_map(|grant| last_used.get(&grant.grant_id).copied())
                    .max(),
            })
        })
        .collect::<Vec<_>>();
    summaries.sort_by_key(|summary| std::cmp::Reverse(summary.authorized_ms));
    summaries
}

fn kept_name(text: &str) -> Option<String> {
    let name: String = text.trim().chars().take(MAX_CLIENT_NAME_CHARS).collect();
    (!name.is_empty()).then_some(name)
}

/// Gives a client another name; whether it was there and the name is not blank is returned.
pub fn rename_client(records: &mut OAuthRecords, client_id: &str, name: &str) -> bool {
    let Some(name) = kept_name(name) else {
        return false;
    };
    records
        .clients
        .iter_mut()
        .find(|client| client.client_id == client_id)
        .map(|client| client.client_name = Some(name))
        .is_some()
}

/// Removes a client and every grant issued to it; whether it was there is returned.
pub fn remove_client(records: &mut OAuthRecords, client_id: &str) -> bool {
    let before = records.clients.len();
    records
        .clients
        .retain(|client| client.client_id != client_id);
    records.grants.retain(|grant| grant.client_id != client_id);
    records.clients.len() != before
}

/// `https://host[:port]` from what the owner typed, or none when it is not a bare HTTPS origin.
pub fn normalize_public_origin(value: &str) -> Option<String> {
    let url = Url::parse(value.trim()).ok()?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(url.path(), "" | "/")
    {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    Some(match url.port() {
        Some(port) => format!("https://{host}:{port}"),
        None => format!("https://{host}"),
    })
}

/// The stored verifier of a PIN: SHA-256 over the salt bytes and the PIN. Guessing is bounded by the
/// attempt limit, and the file holding it is readable only by root.
pub fn hash_pin(salt: &[u8], pin: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(salt);
    digest.update(pin.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(digest.finalize())
}

/// 32 bytes from the operating system's random source, URL-safe.
pub fn random_token() -> String {
    let mut bytes = [0_u8; 32];
    bytes[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Uniformly random 6-digit numeric pairing code using OS entropy.
fn random_pairing_code() -> String {
    const BOUND: u32 = (u32::MAX / 1_000_000) * 1_000_000;
    loop {
        let bytes = *uuid::Uuid::new_v4().as_bytes();
        let value = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        if value < BOUND {
            return format!("{:06}", value % 1_000_000);
        }
    }
}

pub(crate) fn token_hash(token: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(Sha256::digest(token.as_bytes()))
}

fn pkce_challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn new_grant(client_id: &str, now: u64) -> (OAuthGrant, String, String) {
    let access = random_token();
    let refresh = random_token();
    (
        OAuthGrant {
            grant_id: random_token(),
            client_id: client_id.to_owned(),
            created_ms: now,
            access_hash: token_hash(&access),
            access_expires_ms: now + ACCESS_TOKEN_MS,
            refresh_hash: token_hash(&refresh),
            refresh_expires_ms: now + REFRESH_TOKEN_MS,
            previous_refresh_hash: None,
            replacement_unused: false,
        },
        access,
        refresh,
    )
}

fn evict_oldest_grants(records: &mut OAuthRecords) {
    while records.grants.len() > MAX_GRANTS {
        if let Some(index) = records
            .grants
            .iter()
            .enumerate()
            .min_by_key(|(_, grant)| grant.created_ms)
            .map(|(index, _)| index)
        {
            records.grants.remove(index);
        }
    }
    retain_granted_clients(records);
}

/// A client stays approved only while it holds a grant.
fn retain_granted_clients(records: &mut OAuthRecords) {
    let granted = records
        .grants
        .iter()
        .map(|grant| grant.client_id.clone())
        .collect::<std::collections::HashSet<_>>();
    records
        .clients
        .retain(|client| granted.contains(&client.client_id));
}

fn redirect_uri_is_acceptable(uri: &str) -> bool {
    if uri.len() > MAX_URI_CHARS {
        return false;
    }
    let Ok(url) = Url::parse(uri) else {
        return false;
    };
    if url.fragment().is_some() || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    match url.scheme() {
        "https" => url.host_str().is_some_and(|host| !host.is_empty()),
        "http" => matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")),
        _ => false,
    }
}

fn is_code_challenge(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn is_code_verifier(value: &str) -> bool {
    (43..=128).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~'))
}

fn constant_eq(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0_u8, |difference, (a, b)| difference | (a ^ b))
            == 0
}

/// The single value of a header; a repeated one is refused.
fn header<'a>(headers: &'a [(String, String)], name: &str) -> Result<Option<&'a str>, ()> {
    let mut values = headers
        .iter()
        .filter(|(header, _)| header.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str());
    match (values.next(), values.next()) {
        (value, None) => Ok(value),
        _ => Err(()),
    }
}

/// `application/x-www-form-urlencoded` pairs; a repeated name makes the whole input invalid
/// (OAuth 2.1 §3.1).
fn form_params(input: &str) -> Option<HashMap<String, String>> {
    let mut params = HashMap::new();
    for pair in input.split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        if params
            .insert(percent_decode(name)?, percent_decode(value)?)
            .is_some()
        {
            return None;
        }
    }
    Some(params)
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => decoded.push(b' '),
            b'%' => {
                let hex = std::str::from_utf8(bytes.get(index + 1..index + 3)?).ok()?;
                decoded.push(u8::from_str_radix(hex, 16).ok()?);
                index += 2;
            }
            byte => decoded.push(byte),
        }
        index += 1;
    }
    String::from_utf8(decoded).ok()
}

fn escape_html(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

fn status_only(status: u16) -> HttpReply {
    HttpReply {
        status,
        headers: Vec::new(),
        body: Vec::new(),
    }
}

fn json_reply(status: u16, body: &Value) -> HttpReply {
    HttpReply {
        status,
        headers: vec![
            ("Content-Type", "application/json".to_owned()),
            ("Cache-Control", "no-store".to_owned()),
        ],
        body: body.to_string().into_bytes(),
    }
}

fn token_reply(access: &str, refresh: &str) -> HttpReply {
    json_reply(
        200,
        &json!({
            "access_token": access,
            "token_type": "Bearer",
            "expires_in": ACCESS_TOKEN_MS / 1000,
            "refresh_token": refresh,
        }),
    )
}

fn oauth_error(status: u16, error: &str, description: &str) -> HttpReply {
    json_reply(
        status,
        &json!({"error": error, "error_description": description}),
    )
}

/// The authorization page. It may not be framed, so another site cannot overlay the PIN field.
fn page(status: u16, content: &str) -> HttpReply {
    let body = format!(
        "<!doctype html><html><head><meta charset=utf-8>\
         <meta name=viewport content=\"width=device-width,initial-scale=1\">\
         <title>DroidBridge</title><style>body{{font-family:sans-serif;max-width:28rem;\
         margin:2rem auto;padding:0 1rem;line-height:1.5}}input,button{{font-size:1rem;\
         padding:.5rem}}input[type=text],input[type=password]{{width:100%;box-sizing:border-box}}\
         .e{{color:#b3261e}}code{{word-break:break-all}}</style></head><body>{content}</body></html>"
    );
    HttpReply {
        status,
        headers: vec![
            ("Content-Type", "text/html; charset=utf-8".to_owned()),
            ("Cache-Control", "no-store".to_owned()),
            ("X-Frame-Options", "DENY".to_owned()),
            (
                "Content-Security-Policy",
                "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'".to_owned(),
            ),
            ("Referrer-Policy", "same-origin".to_owned()),
        ],
        body: body.into_bytes(),
    }
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: &str = "https://pad.example.xyz";
    const REDIRECT: &str = "https://client.example.com/oauth/callback";
    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";

    #[derive(Default)]
    struct Memory {
        committed: Mutex<Vec<OAuthRecords>>,
        refuse: std::sync::atomic::AtomicBool,
    }

    impl OAuthPersistence for Memory {
        fn commit(&self, records: &OAuthRecords) -> Result<(), DomainError> {
            if self.refuse.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(DomainError::invalid("refused"));
            }
            self.committed.lock().unwrap().push(records.clone());
            Ok(())
        }
    }

    fn server() -> (OAuthServer, Arc<Memory>) {
        let memory = Arc::new(Memory::default());
        let config = RemoteAccessConfig {
            public_origin: ORIGIN.to_owned(),
        };
        let server = OAuthServer::new(config, OAuthRecords::default(), memory.clone()).unwrap();
        (server, memory)
    }

    fn call(
        server: &OAuthServer,
        method: &str,
        target: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> RemoteOutcome {
        let (path, query) = match target.split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (target, None),
        };
        let headers = headers
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect::<Vec<_>>();
        server.handle(&RemoteRequest {
            method,
            path,
            query,
            headers: &headers,
            body: body.as_bytes(),
        })
    }

    fn reply(outcome: RemoteOutcome) -> HttpReply {
        match outcome {
            RemoteOutcome::Reply(reply) => reply,
            RemoteOutcome::ServeMcp { .. } => panic!("expected a reply"),
        }
    }

    fn json_body(reply: &HttpReply) -> Value {
        serde_json::from_slice(&reply.body).unwrap()
    }

    fn header_value<'a>(reply: &'a HttpReply, name: &str) -> &'a str {
        reply
            .headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
            .unwrap()
    }

    fn encode(value: &str) -> String {
        let mut url = Url::parse("https://x/").unwrap();
        url.query_pairs_mut().append_pair("v", value);
        url.query().unwrap()[2..].to_owned()
    }

    fn register(server: &OAuthServer) -> String {
        let registered = reply(call(
            server,
            "POST",
            "/oauth/register",
            &[],
            &json!({"redirect_uris": [REDIRECT], "client_name": "Gemini <b>", "token_endpoint_auth_method": "client_secret_post"}).to_string(),
        ));
        assert_eq!(registered.status, 201);
        let body = json_body(&registered);
        assert_eq!(body["token_endpoint_auth_method"], "none");
        body["client_id"].as_str().unwrap().to_owned()
    }

    #[test]
    fn gemini_registers_its_six_google_redirect_uris() {
        let (server, _) = server();
        let uris: Vec<String> = ["oauth-redirect-sandbox", "oauth-redirect-test", "oauth-redirect"]
            .iter()
            .flat_map(|host| {
                ["r", "a"].map(|kind| {
                    format!("https://{host}.googleusercontent.com/{kind}/user_bound_custom-mcp-15c9c8cc03295553b14a2a38")
                })
            })
            .collect();
        let registered = reply(call(
            &server,
            "POST",
            "/oauth/register",
            &[],
            &json!({
                "client_name": "Google",
                "redirect_uris": uris,
                "response_types": ["code"],
                "grant_types": ["authorization_code", "refresh_token"],
                "token_endpoint_auth_method": "none",
            })
            .to_string(),
        ));
        assert_eq!(registered.status, 201);
        assert_eq!(json_body(&registered)["redirect_uris"], json!(uris));
    }

    #[test]
    fn gemini_authorizes_with_its_long_state() {
        let (server, _) = server();
        let client_id = register(&server);
        let state = "s".repeat(1_102);
        let page = reply(call(
            &server,
            "GET",
            &authorization_query(&client_id).replace("state=s%201", &format!("state={state}")),
            &[],
            "",
        ));
        assert_eq!(page.status, 200);
    }

    fn authorization_query(client_id: &str) -> String {
        format!(
            "/oauth/authorize?response_type=code&client_id={client_id}&redirect_uri={}&state=s%201&code_challenge={}&code_challenge_method=S256&resource={}",
            encode(REDIRECT),
            pkce_challenge(VERIFIER),
            encode(&format!("{ORIGIN}/mcp")),
        )
    }

    fn begin(server: &OAuthServer, client_id: &str) -> String {
        let page = reply(call(
            server,
            "GET",
            &authorization_query(client_id),
            &[],
            "",
        ));
        assert_eq!(page.status, 200);
        assert_eq!(header_value(&page, "X-Frame-Options"), "DENY");
        let html = String::from_utf8(page.body).unwrap();
        assert!(html.contains("Gemini &lt;b&gt;"));
        let start = html.find("name=request value=\"").unwrap() + "name=request value=\"".len();
        html[start..start + html[start..].find('"').unwrap()].to_owned()
    }

    fn approve(server: &OAuthServer, request: &str, pin: &str) -> HttpReply {
        reply(call(
            server,
            "POST",
            "/oauth/authorize",
            &[("Origin", ORIGIN)],
            &format!("request={request}&pin={}&decision=allow", encode(pin)),
        ))
    }

    fn code_from(reply: &HttpReply) -> String {
        assert_eq!(reply.status, 302);
        let location = Url::parse(header_value(reply, "Location")).unwrap();
        let pairs = location
            .query_pairs()
            .into_owned()
            .collect::<HashMap<_, _>>();
        assert_eq!(pairs["state"], "s 1");
        assert_eq!(pairs["iss"], ORIGIN);
        pairs["code"].clone()
    }

    fn exchange(server: &OAuthServer, client_id: &str, code: &str, verifier: &str) -> HttpReply {
        reply(call(
            server,
            "POST",
            "/oauth/token",
            &[],
            &format!(
                "grant_type=authorization_code&code={code}&client_id={client_id}&redirect_uri={}&code_verifier={verifier}",
                encode(REDIRECT)
            ),
        ))
    }

    fn bearer(server: &OAuthServer, token: &str) -> RemoteOutcome {
        call(
            server,
            "POST",
            "/mcp",
            &[("Authorization", &format!("Bearer {token}"))],
            "{}",
        )
    }

    #[test]
    fn a_client_approved_with_the_pin_calls_mcp_and_rotates_its_refresh_token() {
        let (server, memory) = server();
        assert!(server.serves(Some("PAD.example.xyz")));
        assert!(!server.serves(Some("127.0.0.1:8766")));

        let unauthorized = reply(bearer(&server, "nothing"));
        assert_eq!(unauthorized.status, 401);
        assert!(header_value(&unauthorized, "WWW-Authenticate").contains(
            "resource_metadata=\"https://pad.example.xyz/.well-known/oauth-protected-resource/mcp\""
        ));
        let metadata = json_body(&reply(call(
            &server,
            "GET",
            "/.well-known/oauth-protected-resource/mcp",
            &[],
            "",
        )));
        assert_eq!(metadata["resource"], "https://pad.example.xyz/mcp");
        let issuer = json_body(&reply(call(
            &server,
            "GET",
            "/.well-known/oauth-authorization-server",
            &[],
            "",
        )));
        assert_eq!(issuer["code_challenge_methods_supported"], json!(["S256"]));

        let client_id = register(&server);
        assert!(memory.committed.lock().unwrap().is_empty());
        // Opening /oauth/authorize BEFORE tapping "Get pairing code" works seamlessly.
        let request = begin(&server, &client_id);
        assert_eq!(approve(&server, &request, "000000").status, 401);
        let pairing = server.start_pairing();
        assert_eq!(pairing.code.len(), 6);
        assert!(server.pairing_expires_ms().is_some());
        let wrong = if pairing.code == "000000" {
            "111111"
        } else {
            "000000"
        };
        assert_eq!(approve(&server, &request, wrong).status, 401);
        let spaced = format!("{} {}", &pairing.code[..3], &pairing.code[3..]);
        let code = code_from(&approve(&server, &request, &spaced));
        // Pairing code is single-use and cleared on success.
        assert!(server.pairing_expires_ms().is_none());

        assert_eq!(
            exchange(&server, &client_id, &code, "x".repeat(43).as_str()).status,
            400
        );
        let request = begin(&server, &client_id);
        let pairing = server.start_pairing();
        let code = code_from(&approve(&server, &request, &pairing.code));
        let issued = exchange(&server, &client_id, &code, VERIFIER);
        assert_eq!(issued.status, 200);
        let tokens = json_body(&issued);
        assert_eq!(exchange(&server, &client_id, &code, VERIFIER).status, 400);
        let access = tokens["access_token"].as_str().unwrap();
        let refresh = tokens["refresh_token"].as_str().unwrap();
        assert_eq!(
            bearer(&server, access),
            RemoteOutcome::ServeMcp {
                caller: McpCaller {
                    id: client_id.clone().into(),
                    agent: Some("Gemini <b>".into()),
                },
            }
        );
        let stored = memory.committed.lock().unwrap().last().unwrap().clone();
        assert_eq!(stored.clients.len(), 1);
        assert!(!serde_json::to_string(&stored).unwrap().contains(access));
        assert_eq!(
            server.clients()[0].client_name.as_deref(),
            Some("Gemini <b>")
        );
        assert!(server.clients()[0].last_used_ms.is_some());

        assert!(!server.rename_client(&client_id, "  ").unwrap());
        assert!(!server.rename_client("other", "Gemini").unwrap());
        assert!(server.rename_client(&client_id, " Gemini ").unwrap());
        assert_eq!(
            bearer(&server, access),
            RemoteOutcome::ServeMcp {
                caller: McpCaller {
                    id: client_id.clone().into(),
                    agent: Some("Gemini".into()),
                },
            }
        );
        let stored = memory.committed.lock().unwrap().last().unwrap().clone();
        assert_eq!(stored.clients[0].client_name.as_deref(), Some("Gemini"));

        let refreshed = json_body(&reply(call(
            &server,
            "POST",
            "/oauth/token",
            &[],
            &format!("grant_type=refresh_token&refresh_token={refresh}&client_id={client_id}"),
        )));
        let next_access = refreshed["access_token"].as_str().unwrap();
        assert_eq!(reply(bearer(&server, access)).status, 401);
        assert!(matches!(
            bearer(&server, next_access),
            RemoteOutcome::ServeMcp { .. }
        ));

        // An approval that ran out is no agent that can call.
        assert_eq!(server.clients().len(), 1);
        let stored = memory.committed.lock().unwrap().last().unwrap().clone();
        let expired = now_ms() + REFRESH_TOKEN_MS + 1;
        assert!(client_summaries(&stored, &HashMap::new(), expired).is_empty());

        // The approval ends even when that cannot be saved.
        memory
            .refuse
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let reused = server.token(
            format!("grant_type=refresh_token&refresh_token={refresh}&client_id={client_id}")
                .as_bytes(),
            now_ms() + 2 * REFRESH_REPLAY_MS,
        );
        assert_eq!(json_body(&reused)["error"], "invalid_grant");
        assert_eq!(reply(bearer(&server, next_access)).status, 401);
        assert!(server.clients().is_empty());
    }

    #[test]
    fn five_wrong_pins_invalidate_pairing_and_a_denial_returns_access_denied() {
        let (server, _) = server();
        let client_id = register(&server);
        let request = begin(&server, &client_id);
        let pairing = server.start_pairing();
        let wrong = if pairing.code == "999999" {
            "888888"
        } else {
            "999999"
        };
        for _ in 0..4 {
            assert_eq!(approve(&server, &request, wrong).status, 401);
        }
        assert_eq!(approve(&server, &request, wrong).status, 429);
        assert!(server.pairing_expires_ms().is_none());
        assert_eq!(approve(&server, &request, &pairing.code).status, 401);

        let request = begin(&server, &client_id);
        let denied = reply(call(
            &server,
            "POST",
            "/oauth/authorize",
            &[],
            &format!("request={request}&decision=deny"),
        ));
        assert!(header_value(&denied, "Location").contains("error=access_denied"));
    }

    #[test]
    fn a_client_whose_registration_was_lost_pairs_again_with_its_old_id() {
        let (before, _) = server();
        let client_id = register(&before);
        // The server starts over without the registration, as after a restart.
        let (server, memory) = server();
        let query = authorization_query(&client_id);
        let opened = reply(call(&server, "GET", &query, &[], ""));
        assert_eq!(opened.status, 200);
        let html = String::from_utf8(opened.body).unwrap();
        assert!(html.contains("client.example.com"));
        let start = html.find("name=request value=\"").unwrap() + "name=request value=\"".len();
        let request = html[start..start + html[start..].find('"').unwrap()].to_owned();
        assert_eq!(approve(&server, &request, "123456").status, 401);
        assert!(memory.committed.lock().unwrap().is_empty());
        let pairing = server.start_pairing();
        let code = code_from(&approve(&server, &request, &pairing.code));
        let issued = exchange(&server, &client_id, &code, VERIFIER);
        assert_eq!(issued.status, 200);

        // A revoked client is back to needing a pairing code, under the same id.
        assert!(server.revoke_client(&client_id).unwrap());
        let access = json_body(&issued)["access_token"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(reply(bearer(&server, &access)).status, 401);
        assert_eq!(reply(call(&server, "GET", &query, &[], "")).status, 200);
        assert!(server.clients().is_empty());

        for refused in [
            query.replace(&client_id, "local"),
            query.replace(&client_id, "chatgpt_tunnel"),
            query.replace(&client_id, "a%20b"),
            query.replace(&client_id, ""),
            query.replace(&client_id, &"1".repeat(MAX_CLIENT_ID_CHARS + 1)),
            query
                .replace(&client_id, &random_token())
                .replace("https%3A%2F%2Fclient", "http%3A%2F%2Fclient"),
        ] {
            let refused = reply(call(&server, "GET", &refused, &[], ""));
            assert_eq!(refused.status, 400);
            assert!(refused.headers.iter().all(|(name, _)| *name != "Location"));
        }
    }

    #[test]
    fn a_client_id_the_user_entered_pairs_as_well() {
        let (server, _) = server();
        let opened = reply(call(&server, "GET", &authorization_query("1"), &[], ""));
        assert_eq!(opened.status, 200);
        let html = String::from_utf8(opened.body).unwrap();
        let start = html.find("name=request value=\"").unwrap() + "name=request value=\"".len();
        let request = html[start..start + html[start..].find('"').unwrap()].to_owned();
        assert_eq!(approve(&server, &request, "123456").status, 401);
        let pairing = server.start_pairing();
        let code = code_from(&approve(&server, &request, &pairing.code));
        let issued = exchange(&server, "1", &code, VERIFIER);
        assert_eq!(issued.status, 200);
        // It is held to the callback it was approved with.
        let elsewhere = authorization_query("1").replace("client.example.com", "evil.example");
        assert_eq!(reply(call(&server, "GET", &elsewhere, &[], "")).status, 400);
    }

    #[test]
    fn a_refresh_whose_reply_was_lost_keeps_the_approval_and_a_copied_one_ends_it() {
        let (server, _) = server();
        let client_id = register(&server);
        let request = begin(&server, &client_id);
        let pairing = server.start_pairing();
        let code = code_from(&approve(&server, &request, &pairing.code));
        let first = json_body(&exchange(&server, &client_id, &code, VERIFIER));
        let refresh = |token: &Value, now: u64| {
            let token = token["refresh_token"].as_str().unwrap();
            server.token(
                format!("grant_type=refresh_token&refresh_token={token}&client_id={client_id}")
                    .as_bytes(),
                now,
            )
        };
        let now = now_ms();

        // Two workers refreshing at once get the same tokens.
        let second = json_body(&refresh(&first, now));
        assert_eq!(json_body(&refresh(&first, now + 1_000)), second);

        // The reply never arrived and the agent comes back much later with what it has.
        let later = now + 3 * REFRESH_REPLAY_MS;
        let third = json_body(&refresh(&first, later));
        assert_ne!(third["access_token"], second["access_token"]);
        assert_eq!(refresh(&second, later).status, 400);
        let access = third["access_token"].as_str().unwrap();
        assert!(matches!(
            bearer(&server, access),
            RemoteOutcome::ServeMcp { .. }
        ));

        // Once the replacement is in use, the replaced token is a copy and ends the approval.
        let after = later + 2 * REFRESH_REPLAY_MS;
        assert_eq!(json_body(&refresh(&first, after))["error"], "invalid_grant");
        assert!(server.clients().is_empty());
        assert_eq!(refresh(&third, after).status, 400);
    }

    #[test]
    fn each_refused_grant_says_why_to_the_agent_and_to_the_owner() {
        let (server, _) = server();
        let client_id = register(&server);
        let refused = |client: &str, redirect: &str, verifier: &str, expired: bool| {
            let code = random_token();
            let now = now_ms();
            server.lock().codes.insert(
                token_hash(&code),
                IssuedCode {
                    client_id: client_id.clone(),
                    redirect_uri: REDIRECT.to_owned(),
                    code_challenge: pkce_challenge(VERIFIER),
                    expires_ms: if expired { now } else { now + CODE_MS },
                },
            );
            let body = format!(
                "grant_type=authorization_code&client_id={client}&code={code}&code_verifier={verifier}&redirect_uri={}",
                encode(redirect),
            );
            let answer = server.token(body.as_bytes(), now);
            (
                json_body(&answer)["error"].as_str().map(str::to_owned),
                json_body(&answer)["error_description"]
                    .as_str()
                    .map(str::to_owned),
            )
        };
        let other_verifier = "a".repeat(43);
        for (arguments, failure) in [
            (
                (&*client_id, REDIRECT, VERIFIER, true),
                AuthFailure::CodeExpired,
            ),
            (
                ("another", REDIRECT, VERIFIER, false),
                AuthFailure::OtherClient,
            ),
            (
                (&*client_id, "https://client.example.com/", VERIFIER, false),
                AuthFailure::RedirectMismatch,
            ),
            (
                (&*client_id, REDIRECT, &*other_verifier, false),
                AuthFailure::VerifierMismatch,
            ),
        ] {
            let (client, redirect, verifier, expired) = arguments;
            assert_eq!(
                refused(client, redirect, verifier, expired),
                (
                    Some("invalid_grant".to_owned()),
                    Some(failure.description().to_owned())
                )
            );
            assert_eq!(server.last_failure().unwrap().0, failure);
        }
        let other_address = server.token(
            b"grant_type=refresh_token&client_id=c&resource=https%3A%2F%2Fold.example.xyz%2Fmcp",
            1,
        );
        assert_eq!(json_body(&other_address)["error"], "invalid_target");
        assert_eq!(server.last_failure(), Some((AuthFailure::OtherAddress, 1)));

        assert_eq!(refused(&client_id, REDIRECT, VERIFIER, false), (None, None));
        assert_eq!(server.last_failure(), None);
    }

    #[test]
    fn requests_outside_the_registered_client_are_refused() {
        let (server, _) = server();
        let client_id = register(&server);
        let foreign = reply(call(
            &server,
            "GET",
            "/.well-known/oauth-authorization-server",
            &[("Origin", "https://evil.example")],
            "",
        ));
        assert_eq!(foreign.status, 403);
        let wrong_redirect = reply(call(
            &server,
            "GET",
            &authorization_query(&client_id).replace("client.example.com", "evil.example"),
            &[],
            "",
        ));
        assert_eq!(wrong_redirect.status, 400);
        assert!(
            wrong_redirect
                .headers
                .iter()
                .all(|(name, _)| *name != "Location")
        );
        let plain = reply(call(
            &server,
            "GET",
            &authorization_query(&client_id).replace("S256", "plain"),
            &[],
            "",
        ));
        assert!(header_value(&plain, "Location").contains("error=invalid_request"));
        let other_resource = reply(call(
            &server,
            "GET",
            &authorization_query(&client_id).replace("pad.example.xyz", "other.example"),
            &[],
            "",
        ));
        assert!(header_value(&other_resource, "Location").contains("error=invalid_target"));
        for uri in [
            "http://client.example.com/cb",
            "myapp:/cb",
            "https://client.example.com/cb#x",
        ] {
            let refused = reply(call(
                &server,
                "POST",
                "/oauth/register",
                &[],
                &json!({"redirect_uris": [uri]}).to_string(),
            ));
            assert_eq!(refused.status, 400, "{uri}");
        }
        assert!(form_params("a=1&a=2").is_none());
    }

    #[test]
    fn a_grant_that_cannot_be_saved_issues_no_token() {
        let (server, memory) = server();
        let client_id = register(&server);
        let request = begin(&server, &client_id);
        let pairing = server.start_pairing();
        let code = code_from(&approve(&server, &request, &pairing.code));
        memory
            .refuse
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(exchange(&server, &client_id, &code, VERIFIER).status, 500);
        assert!(server.clients().is_empty());
    }

    #[test]
    fn only_a_bare_https_origin_is_a_public_origin() {
        assert_eq!(
            normalize_public_origin(" https://Pad.Example.xyz/ ").as_deref(),
            Some("https://pad.example.xyz")
        );
        assert_eq!(
            normalize_public_origin("https://pad.example.xyz:8443").as_deref(),
            Some("https://pad.example.xyz:8443")
        );
        for value in [
            "http://pad.example.xyz",
            "https://pad.example.xyz/mcp",
            "https://user@pad.example.xyz",
            "https://pad.example.xyz/?a=1",
            "pad.example.xyz",
        ] {
            assert_eq!(normalize_public_origin(value), None, "{value}");
        }
    }
}
