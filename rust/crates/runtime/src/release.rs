//! The newest signed release, as `context status` reports it. The Runtime fetches the release
//! manifest the App's updater verifies, checks the same detached P-256 signature against the key
//! in `release-config.properties`, and keeps the verified facts; it never installs anything.

use base64::Engine;
use contract::{LatestRelease, ProductStatus, RuntimeHost};
use rustls::pki_types::alg_id;
use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const OWNER: &str = env!("DROIDBRIDGE_GITHUB_OWNER");
const REPOSITORY: &str = env!("DROIDBRIDGE_GITHUB_REPO");
const MANIFEST_URL: &str = env!("DROIDBRIDGE_RELEASE_MANIFEST_URL");
const KEY_ID: &str = env!("DROIDBRIDGE_RELEASE_KEY_ID");
const PUBLIC_KEY: &str = env!("DROIDBRIDGE_RELEASE_PUBLIC_KEY");

/// A verified answer stands this long before the next status call checks again.
const RECHECK_MS: u64 = 6 * 3_600_000;
/// A failed check is retried no sooner than this.
const RETRY_MS: u64 = 30 * 60_000;
const MAX_METADATA_BYTES: usize = 256 * 1024;
const MAX_REDIRECTS: usize = 5;
/// The hosts a GitHub release download passes through, as the App's updater allows them.
const ALLOWED_HOSTS: &[&str] = &[
    "github.com",
    "api.github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

pub fn source_url() -> String {
    format!("https://github.com/{OWNER}/{REPOSITORY}")
}

pub fn issues_url() -> String {
    format!("https://github.com/{OWNER}/{REPOSITORY}/issues")
}

#[derive(Clone, Debug, PartialEq)]
struct VerifiedRelease {
    version: String,
    version_code: u64,
    published_at: String,
}

#[derive(Default)]
struct WatchState {
    verified: Option<(VerifiedRelease, String)>,
    last_attempt_ms: Option<u64>,
    last_succeeded: bool,
    checking: bool,
    /// Off until the host enables it, so a Runtime under test never reaches the network.
    enabled: bool,
}

/// One per Runtime: status calls read the cached answer and start a background check when it is
/// due, so a status call never waits on the network.
#[derive(Clone)]
pub struct ReleaseWatch {
    host: RuntimeHost,
    installed_version: String,
    installed_code: u64,
    state: Arc<Mutex<WatchState>>,
}

impl ReleaseWatch {
    pub fn new(host: RuntimeHost, installed_version: String, installed_code: u64) -> Self {
        Self {
            host,
            installed_version,
            installed_code,
            state: Arc::default(),
        }
    }

    pub fn enable(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.enabled = true;
        }
    }

    pub fn product(&self, now_ms: u64) -> ProductStatus {
        ProductStatus {
            version: self.installed_version.clone(),
            latest_release: self.latest(now_ms),
            source_url: source_url(),
            issues_url: issues_url(),
        }
    }

    fn latest(&self, now_ms: u64) -> Option<LatestRelease> {
        let mut state = self.state.lock().ok()?;
        let wait = if state.last_succeeded {
            RECHECK_MS
        } else {
            RETRY_MS
        };
        let due = state
            .last_attempt_ms
            .is_none_or(|attempt| now_ms.saturating_sub(attempt) >= wait);
        if state.enabled && due && !state.checking {
            state.checking = true;
            state.last_attempt_ms = Some(now_ms);
            let shared = Arc::clone(&self.state);
            let spawned = std::thread::Builder::new()
                .name("release-check".to_owned())
                .spawn(move || {
                    let verified = fetch_verified();
                    if let Ok(mut state) = shared.lock() {
                        state.checking = false;
                        state.last_succeeded = verified.is_some();
                        if let Some(release) = verified {
                            state.verified = Some((release, now_rfc3339()));
                        }
                    }
                });
            if spawned.is_err() {
                state.checking = false;
            }
        }
        let (release, checked_at) = state.verified.as_ref()?;
        Some(LatestRelease {
            version: release.version.clone(),
            published_at: release.published_at.clone(),
            newer: release.version_code > self.installed_code,
            release_url: self.release_url(&release.version),
            checked_at: checked_at.clone(),
        })
    }

    fn release_url(&self, version: &str) -> String {
        let tag = match self.host {
            RuntimeHost::MagiskBackend => "magisk",
            RuntimeHost::ApkRuntime => "apk",
        };
        format!("https://github.com/{OWNER}/{REPOSITORY}/releases/tag/{tag}-v{version}")
    }
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn fetch_verified() -> Option<VerifiedRelease> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    runtime.block_on(async {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                let allowed = attempt.url().scheme() == "https"
                    && attempt
                        .url()
                        .host_str()
                        .is_some_and(|host| ALLOWED_HOSTS.contains(&host));
                if !allowed || attempt.previous().len() > MAX_REDIRECTS {
                    attempt.stop()
                } else {
                    attempt.follow()
                }
            }))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(30))
            .tls_backend_preconfigured(crate::network_tls_client_config().as_ref().clone())
            .build()
            .ok()?;
        let manifest = download(&client, MANIFEST_URL).await?;
        let signature = download(&client, &format!("{MANIFEST_URL}.sig")).await?;
        verify(&release_public_key()?, &manifest, &signature)
    })
}

async fn download(client: &reqwest::Client, url: &str) -> Option<Vec<u8>> {
    let mut response = client.get(url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_METADATA_BYTES {
            return None;
        }
    }
    Some(body)
}

/// The DER prefix of a P-256 SubjectPublicKeyInfo; the 65-byte uncompressed point follows it.
const P256_SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

fn release_public_key() -> Option<Vec<u8>> {
    p256_point(PUBLIC_KEY)
}

fn p256_point(spki_base64: &str) -> Option<Vec<u8>> {
    let spki = base64::engine::general_purpose::STANDARD
        .decode(spki_base64)
        .ok()?;
    let point = spki.strip_prefix(&P256_SPKI_PREFIX[..])?;
    (point.len() == 65).then(|| point.to_vec())
}

/// Verifies the detached ECDSA P-256 SHA-256 signature over the exact bytes, then the fields
/// that identify a stable release of this product, as the App's updater does.
fn verify(public_point: &[u8], manifest: &[u8], signature: &[u8]) -> Option<VerifiedRelease> {
    if manifest.len() > MAX_METADATA_BYTES || signature.len() > MAX_METADATA_BYTES {
        return None;
    }
    let provider = rustls::crypto::ring::default_provider();
    let algorithm = provider
        .signature_verification_algorithms
        .all
        .iter()
        .find(|algorithm| {
            algorithm.public_key_alg_id() == alg_id::ECDSA_P256
                && algorithm.signature_alg_id() == alg_id::ECDSA_SHA256
        })?;
    algorithm
        .verify_signature(public_point, manifest, signature)
        .ok()?;
    let root: Value = serde_json::from_slice(manifest).ok()?;
    let field = |key: &str| root.get(key);
    let text = |key: &str| field(key).and_then(Value::as_str);
    if field("schema_version").and_then(Value::as_u64) != Some(1)
        || text("channel") != Some("stable")
        || root
            .pointer("/provenance/release_key_id")
            .and_then(Value::as_str)
            != Some(KEY_ID)
    {
        return None;
    }
    let version = text("version")?.to_owned();
    let version_code = field("version_code").and_then(Value::as_u64)?;
    if version_code == 0 || stable_version_code(&version)? != version_code {
        return None;
    }
    let notes = format!("https://github.com/{OWNER}/{REPOSITORY}/releases/tag/apk-v{version}");
    if text("release_notes_url") != Some(notes.as_str()) {
        return None;
    }
    let published_at = text("published_at")?;
    if published_at.len() > 64 || chrono::DateTime::parse_from_rfc3339(published_at).is_err() {
        return None;
    }
    Some(VerifiedRelease {
        version,
        version_code,
        published_at: published_at.to_owned(),
    })
}

/// `major * 1_000_000 + minor * 1_000 + patch` for a stable `MAJOR.MINOR.PATCH`, as the product
/// version code is defined.
fn stable_version_code(version: &str) -> Option<u64> {
    let mut parts = version.split('.');
    let mut next = || -> Option<u64> {
        let part = parts.next()?;
        let plain = !part.is_empty()
            && part.bytes().all(|byte| byte.is_ascii_digit())
            && (part == "0" || !part.starts_with('0'));
        if plain { part.parse().ok() } else { None }
    };
    let (major, minor, patch) = (next()?, next()?, next()?);
    if parts.next().is_some() || minor >= 1_000 || patch >= 1_000 {
        return None;
    }
    Some(major * 1_000_000 + minor * 1_000 + patch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::{SignatureScheme, pki_types::PrivateKeyDer};

    /// A throwaway key made for these tests only; releases are signed with the offline key.
    const TEST_PKCS8: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgUzuaRI/SPqNZSgr22to9Rqi4eL3Fmc5vjoI3DDVmeo+hRANCAAT7b9YMIMQtrtGYxtoktYk0VLkNBbljOy3aRjRGqOYB1RSj3+D0avRNja72uVX4RyIuDcIl7MsjvQbRwR7zWgv9";
    const TEST_SPKI: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE+2/WDCDELa7RmMbaJLWJNFS5DQW5Yzst2kY0RqjmAdUUo9/g9Gr0TY2u9rlV+EciLg3CJezLI70G0cEe81oL/Q==";

    fn sign(message: &[u8]) -> Vec<u8> {
        let der = base64::engine::general_purpose::STANDARD
            .decode(TEST_PKCS8)
            .unwrap();
        let key = rustls::crypto::ring::default_provider()
            .key_provider
            .load_private_key(PrivateKeyDer::Pkcs8(der.into()))
            .unwrap();
        key.choose_scheme(&[SignatureScheme::ECDSA_NISTP256_SHA256])
            .unwrap()
            .sign(message)
            .unwrap()
    }

    fn manifest(version: &str, code: u64) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "schema_version": 1,
            "channel": "stable",
            "version": version,
            "version_code": code,
            "published_at": "2026-12-18T00:44:48Z",
            "release_notes_url": format!("https://github.com/{OWNER}/{REPOSITORY}/releases/tag/apk-v{version}"),
            "provenance": {"release_key_id": KEY_ID},
        }))
        .unwrap()
    }

    #[test]
    fn a_signed_stable_manifest_verifies_and_anything_else_does_not() {
        let point = p256_point(TEST_SPKI).unwrap();
        let signed = manifest("0.6.3", 6_003);
        assert_eq!(
            verify(&point, &signed, &sign(&signed)),
            Some(VerifiedRelease {
                version: "0.6.3".to_owned(),
                version_code: 6_003,
                published_at: "2026-12-18T00:44:48Z".to_owned(),
            })
        );
        let mut altered = signed.clone();
        altered[10] ^= 1;
        assert_eq!(verify(&point, &altered, &sign(&signed)), None);
        let wrong_code = manifest("0.6.3", 6_004);
        assert_eq!(verify(&point, &wrong_code, &sign(&wrong_code)), None);
        let prerelease = manifest("0.6.3-rc1", 6_003);
        assert_eq!(verify(&point, &prerelease, &sign(&prerelease)), None);
        assert!(
            release_public_key().is_some(),
            "the configured release key is P-256"
        );
    }

    #[test]
    fn version_codes_follow_the_product_formula() {
        assert_eq!(stable_version_code("0.6.3"), Some(6_003));
        assert_eq!(stable_version_code("1.2.10"), Some(1_002_010));
        for invalid in ["0.6", "0.6.3.1", "0.06.3", "0.6.x", "0.1000.0", ""] {
            assert_eq!(stable_version_code(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn the_release_page_names_the_edition_and_newer_compares_version_codes() {
        let watch = ReleaseWatch::new(RuntimeHost::MagiskBackend, "0.6.2".to_owned(), 6_002);
        if let Ok(mut state) = watch.state.lock() {
            state.verified = Some((
                VerifiedRelease {
                    version: "0.6.3".to_owned(),
                    version_code: 6_003,
                    published_at: "2026-12-18T00:44:48Z".to_owned(),
                },
                "2026-12-18T01:00:00.000Z".to_owned(),
            ));
            state.last_attempt_ms = Some(1_000);
            state.last_succeeded = true;
        }
        let product = watch.product(1_000);
        let latest = product.latest_release.unwrap();
        assert!(latest.newer);
        assert!(latest.release_url.ends_with("/releases/tag/magisk-v0.6.3"));
        assert!(
            product
                .issues_url
                .ends_with(&format!("{OWNER}/{REPOSITORY}/issues"))
        );
    }
}
