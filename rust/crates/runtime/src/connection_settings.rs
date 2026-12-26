//! The settings of the two connections `remote.json` does not hold: Local MCP in `mcp.json` and the
//! ChatGPT tunnel in `tunnel.json`. Both editions keep them in this format, readable by their owner
//! only.

use crate::remote_store::{read_bounded, sync_directory, write_owner_only};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use contract::ErrorCode;
use domain::DomainError;
use serde::{Deserialize, Serialize};
use std::{fs, io, path::PathBuf, sync::Arc};

const MCP_FILE: &str = "mcp.json";
const TUNNEL_FILE: &str = "tunnel.json";
const SCHEMA_VERSION: u32 = 1;
const TOKEN_BYTES: usize = 32;
const MAX_API_KEY_BYTES: usize = 512;
const MAX_SETTINGS_BYTES: u64 = 4_096;

/// Keeps the tunnel's API key encrypted under a key that never leaves the platform's keystore. A
/// host whose files no App can read has none and stores the API key as it is.
pub trait TunnelKeySeal: Send + Sync {
    fn seal(&self, tunnel_id: &str, api_key: &str) -> Result<SealedApiKey, DomainError>;
    fn open(&self, tunnel_id: &str, sealed: &SealedApiKey) -> Result<String, DomainError>;
    /// Removes the keystore's key together with the last thing it encrypted.
    fn forget(&self) -> Result<(), DomainError>;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SealedApiKey {
    pub ciphertext: String,
    pub iv: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct McpSettings {
    schema_version: u32,
    pub(crate) enabled: bool,
    pub(crate) token: String,
    /// The user's own port; none for the edition's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) port: Option<u16>,
}

/// Holds either the API key or its sealed form.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TunnelSettings {
    schema_version: u32,
    pub(crate) enabled: bool,
    pub(crate) tunnel_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ciphertext: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    iv: Option<String>,
    /// When ChatGPT first called through this tunnel; kept so first setup stays finished across
    /// restarts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) first_call_epoch_ms: Option<i64>,
}

impl TunnelSettings {
    fn valid(&self, sealed: bool) -> bool {
        let credential = match (&self.api_key, &self.ciphertext, &self.iv) {
            (Some(api_key), None, None) => !sealed && valid_api_key(api_key),
            (None, Some(ciphertext), Some(iv)) => {
                sealed && !ciphertext.is_empty() && !iv.is_empty()
            }
            _ => false,
        };
        credential
            && self.schema_version == SCHEMA_VERSION
            && valid_tunnel_id(&self.tunnel_id)
            && self.first_call_epoch_ms.is_none_or(|value| value > 0)
    }

    /// Whether [other] connects as this one does.
    pub(crate) fn same_tunnel(&self, other: &Self) -> bool {
        (&self.tunnel_id, &self.api_key, &self.ciphertext, &self.iv)
            == (
                &other.tunnel_id,
                &other.api_key,
                &other.ciphertext,
                &other.iv,
            )
    }
}

#[derive(Clone)]
pub(crate) struct ConnectionSettings {
    base: PathBuf,
    seal: Option<Arc<dyn TunnelKeySeal>>,
}

impl ConnectionSettings {
    pub(crate) fn new(base: PathBuf, seal: Option<Arc<dyn TunnelKeySeal>>) -> Self {
        Self { base, seal }
    }

    /// The committed MCP settings; a first read commits MCP disabled with a fresh token.
    pub(crate) fn mcp(&self) -> Result<McpSettings, DomainError> {
        let read = read_bounded::<McpSettings>(&self.base.join(MCP_FILE), MAX_SETTINGS_BYTES)?;
        match read {
            Some(settings)
                if settings.schema_version == SCHEMA_VERSION && valid_token(&settings.token) =>
            {
                Ok(settings)
            }
            Some(_) => Err(DomainError::new(
                ErrorCode::IoError,
                "MCP settings are invalid",
            )),
            None => {
                let settings = McpSettings {
                    schema_version: SCHEMA_VERSION,
                    enabled: false,
                    token: crate::random_token(),
                    port: None,
                };
                self.commit_mcp(&settings)?;
                Ok(settings)
            }
        }
    }

    pub(crate) fn commit_mcp(&self, settings: &McpSettings) -> Result<(), DomainError> {
        write_owner_only(&self.base, MCP_FILE, settings)
    }

    /// The committed tunnel settings, or none while no tunnel is configured.
    pub(crate) fn tunnel(&self) -> Result<Option<TunnelSettings>, DomainError> {
        let read =
            read_bounded::<TunnelSettings>(&self.base.join(TUNNEL_FILE), MAX_SETTINGS_BYTES)?;
        match read {
            Some(settings) if settings.valid(self.seal.is_some()) => Ok(Some(settings)),
            Some(_) => Err(DomainError::new(
                ErrorCode::IoError,
                "tunnel settings are invalid",
            )),
            None => Ok(None),
        }
    }

    /// Commits a tunnel that has not been called yet.
    pub(crate) fn set_tunnel(
        &self,
        tunnel_id: &str,
        api_key: &str,
        enabled: bool,
    ) -> Result<TunnelSettings, DomainError> {
        let mut settings = TunnelSettings {
            schema_version: SCHEMA_VERSION,
            enabled,
            tunnel_id: tunnel_id.to_owned(),
            api_key: None,
            ciphertext: None,
            iv: None,
            first_call_epoch_ms: None,
        };
        match &self.seal {
            Some(seal) => {
                let sealed = seal.seal(tunnel_id, api_key)?;
                settings.ciphertext = Some(sealed.ciphertext);
                settings.iv = Some(sealed.iv);
            }
            None => settings.api_key = Some(api_key.to_owned()),
        }
        self.commit_tunnel(&settings)?;
        Ok(settings)
    }

    pub(crate) fn commit_tunnel(&self, settings: &TunnelSettings) -> Result<(), DomainError> {
        write_owner_only(&self.base, TUNNEL_FILE, settings)
    }

    pub(crate) fn api_key(&self, settings: &TunnelSettings) -> Result<String, DomainError> {
        let api_key = match (&self.seal, settings) {
            (
                Some(seal),
                TunnelSettings {
                    ciphertext: Some(ciphertext),
                    iv: Some(iv),
                    ..
                },
            ) => Some(seal.open(
                &settings.tunnel_id,
                &SealedApiKey {
                    ciphertext: ciphertext.clone(),
                    iv: iv.clone(),
                },
            )?),
            (None, _) => settings.api_key.clone(),
            _ => None,
        };
        api_key
            .filter(|api_key| valid_api_key(api_key))
            .ok_or_else(|| DomainError::new(ErrorCode::IoError, "tunnel API key is unavailable"))
    }

    pub(crate) fn clear_tunnel(&self) -> Result<(), DomainError> {
        match fs::remove_file(self.base.join(TUNNEL_FILE)) {
            Ok(()) => sync_directory(&self.base)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(DomainError::os(
                    ErrorCode::IoError,
                    "cannot remove tunnel settings",
                    &error,
                ));
            }
        }
        self.seal.as_ref().map_or(Ok(()), |seal| seal.forget())
    }
}

fn valid_token(value: &str) -> bool {
    URL_SAFE_NO_PAD
        .decode(value)
        .is_ok_and(|bytes| bytes.len() == TOKEN_BYTES)
}

/// `tunnel_` followed by 32 lowercase ASCII letters or digits.
pub(crate) fn valid_tunnel_id(value: &str) -> bool {
    value.strip_prefix("tunnel_").is_some_and(|rest| {
        rest.len() == 32
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    })
}

pub(crate) fn valid_api_key(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_API_KEY_BYTES
        && value.bytes().all(|byte| byte.is_ascii_graphic())
}

#[cfg(test)]
mod tests {
    use super::{
        ConnectionSettings, SealedApiKey, TunnelKeySeal, TunnelSettings, valid_api_key,
        valid_tunnel_id,
    };
    use domain::DomainError;
    use std::{fs, path::PathBuf, sync::Arc};

    /// Seals by reversing, bound to the tunnel as a keystore cipher binds it.
    struct Reversed;

    impl TunnelKeySeal for Reversed {
        fn seal(&self, tunnel_id: &str, api_key: &str) -> Result<SealedApiKey, DomainError> {
            Ok(SealedApiKey {
                ciphertext: api_key.chars().rev().collect(),
                iv: tunnel_id.to_owned(),
            })
        }

        fn open(&self, tunnel_id: &str, sealed: &SealedApiKey) -> Result<String, DomainError> {
            assert_eq!(sealed.iv, tunnel_id);
            Ok(sealed.ciphertext.chars().rev().collect())
        }

        fn forget(&self) -> Result<(), DomainError> {
            Ok(())
        }
    }

    fn base(label: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!(
            "droidbridge-settings-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        base
    }

    fn tunnel_id() -> String {
        format!("tunnel_{}", "a1".repeat(16))
    }

    #[test]
    fn a_first_read_commits_disabled_mcp_with_a_stable_token() {
        let base = base("mcp");
        let store = ConnectionSettings::new(base.clone(), None);
        let first = store.mcp().unwrap();
        assert!(!first.enabled);
        assert_eq!(first.token.len(), 43);
        assert_eq!(store.mcp().unwrap(), first);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn malformed_mcp_settings_are_refused_and_left_as_they_are() {
        let base = base("mcp-malformed");
        let store = ConnectionSettings::new(base.clone(), None);
        let token = store.mcp().unwrap().token;
        for content in [
            r#"{"schema_version":1,"enabled":true}"#.to_owned(),
            format!(r#"{{"schema_version":2,"enabled":true,"token":"{token}"}}"#),
            format!(r#"{{"schema_version":1,"enabled":"true","token":"{token}"}}"#),
            r#"{"schema_version":1,"enabled":true,"token":"short"}"#.to_owned(),
            "not json".to_owned(),
        ] {
            // Written over the owner-only file, so only the content is wrong.
            fs::write(base.join("mcp.json"), &content).unwrap();
            assert!(store.mcp().is_err(), "{content}");
            assert_eq!(fs::read_to_string(base.join("mcp.json")).unwrap(), content);
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn tunnel_settings_round_trip_and_clear() {
        let base = base("tunnel");
        let store = ConnectionSettings::new(base.clone(), None);
        assert_eq!(store.tunnel().unwrap(), None);
        let settings = store.set_tunnel(&tunnel_id(), "sk-test", true).unwrap();
        assert_eq!(store.tunnel().unwrap().as_ref(), Some(&settings));
        assert_eq!(store.api_key(&settings).unwrap(), "sk-test");
        store.clear_tunnel().unwrap();
        assert_eq!(store.tunnel().unwrap(), None);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_sealed_api_key_never_reaches_the_file_and_is_never_mixed_with_a_plain_one() {
        let base = base("tunnel-sealed");
        let store = ConnectionSettings::new(base.clone(), Some(Arc::new(Reversed)));
        let settings = store.set_tunnel(&tunnel_id(), "sk-secret", true).unwrap();
        let file = fs::read_to_string(base.join("tunnel.json")).unwrap();
        assert!(!file.contains("sk-secret"), "{file}");
        assert_eq!(store.tunnel().unwrap().as_ref(), Some(&settings));
        assert_eq!(store.api_key(&settings).unwrap(), "sk-secret");
        assert!(
            ConnectionSettings::new(base.clone(), None)
                .tunnel()
                .is_err()
        );

        // The file as the App wrote it before this store existed.
        let earlier = format!(
            r#"{{"schema_version":1,"enabled":false,"tunnel_id":"{0}","ciphertext":"terces-ks","iv":"{0}","first_call_epoch_ms":5}}"#,
            tunnel_id()
        );
        fs::write(base.join("tunnel.json"), earlier).unwrap();
        let read: TunnelSettings = store.tunnel().unwrap().unwrap();
        assert_eq!(read.first_call_epoch_ms, Some(5));
        assert_eq!(store.api_key(&read).unwrap(), "sk-secret");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn identifiers_and_keys_are_bounded() {
        assert!(valid_tunnel_id(&format!("tunnel_{}", "0".repeat(32))));
        assert!(!valid_tunnel_id(&format!("tunnel_{}", "A".repeat(32))));
        assert!(!valid_tunnel_id("tunnel_short"));
        assert!(valid_api_key("sk-abc"));
        assert!(!valid_api_key("has space"));
        assert!(!valid_api_key(&"k".repeat(513)));
    }
}
