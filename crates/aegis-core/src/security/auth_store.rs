//! 256-bit secret store (`%LOCALAPPDATA%\VerseBar\auth_secret.json`).
//! URL-safe Base64 without padding + constant-time verification.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::Utc;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

use super::dpapi::{local_app_data_dir, lock_ntfs_acl};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthSecrets {
    pub pairing_token: String,
    pub bridge_secret: String,
    pub created_at: String,
}

static CACHED_SECRETS: LazyLock<Mutex<Option<(PathBuf, Option<SystemTime>, AuthSecrets)>>> =
    LazyLock::new(|| Mutex::new(None));

pub struct AuthStore;

impl AuthStore {
    pub fn get_auth_dir() -> PathBuf {
        local_app_data_dir().join("VerseBar")
    }

    pub fn get_default_secret_path() -> PathBuf {
        Self::get_auth_dir().join("auth_secret.json")
    }

    pub fn generate_url_safe_token_256() -> String {
        let mut bytes = [0u8; 32];
        OsRng.fill_bytes(&mut bytes);
        URL_SAFE_NO_PAD.encode(bytes)
    }

    pub fn constant_time_equals(candidate: &str, expected: &str) -> bool {
        let cand = candidate.trim();
        if cand.is_empty() || expected.is_empty() {
            return false;
        }
        let a = cand.as_bytes();
        let b = expected.as_bytes();
        if a.len() != b.len() {
            return false;
        }
        bool::from(a.ct_eq(b))
    }

    pub fn load_or_create_secrets() -> AuthSecrets {
        Self::load_or_create_secrets_at(&Self::get_default_secret_path())
    }

    pub fn load_or_create_secrets_at(secret_path: &Path) -> AuthSecrets {
        let mtime = fs::metadata(secret_path).and_then(|m| m.modified()).ok();
        if let Ok(guard) = CACHED_SECRETS.lock() {
            if let Some((ref cached_path, cached_mtime, ref secrets)) = *guard {
                if cached_path == secret_path && cached_mtime.is_some() && cached_mtime == mtime {
                    return secrets.clone();
                }
            }
        }

        if let Ok(raw) = fs::read_to_string(secret_path) {
            let trimmed = raw.trim_start_matches('\u{feff}');
            if let Ok(parsed) = serde_json::from_str::<AuthSecrets>(trimmed) {
                if parsed.pairing_token.trim().len() >= 32 && parsed.bridge_secret.trim().len() >= 32 {
                    let clean = AuthSecrets {
                        pairing_token: parsed.pairing_token.trim().to_string(),
                        bridge_secret: parsed.bridge_secret.trim().to_string(),
                        created_at: parsed.created_at,
                    };
                    if let Ok(mut guard) = CACHED_SECRETS.lock() {
                        *guard = Some((secret_path.to_path_buf(), mtime, clean.clone()));
                    }
                    return clean;
                }
            }
        }

        let created = AuthSecrets {
            pairing_token: Self::generate_url_safe_token_256(),
            bridge_secret: Self::generate_url_safe_token_256(),
            created_at: Utc::now().to_rfc3339(),
        };

        if let Some(parent) = secret_path.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                eprintln!("[VerseBar][AuthStore] create_dir_all failed for '{}': {}", parent.display(), e);
            }
            if parent == Self::get_auth_dir() {
                if let Err(e) = lock_ntfs_acl(parent, true) {
                    eprintln!("[VerseBar][AuthStore] {}", e);
                }
            }
        }

        let tmp_path = secret_path.with_extension("json.tmp");
        if let Ok(json) = serde_json::to_string_pretty(&created) {
            if let Err(e) = fs::write(&tmp_path, json.as_bytes()) {
                eprintln!("[VerseBar][AuthStore] write failed for '{}': {}", tmp_path.display(), e);
            } else {
                if secret_path == Self::get_default_secret_path() {
                    if let Err(e) = lock_ntfs_acl(&tmp_path, false) {
                        eprintln!("[VerseBar][AuthStore] {}", e);
                    }
                }
                if let Err(e) = fs::rename(&tmp_path, secret_path) {
                    eprintln!(
                        "[VerseBar][AuthStore] rename '{}' -> '{}' failed: {}",
                        tmp_path.display(),
                        secret_path.display(),
                        e
                    );
                } else if secret_path == Self::get_default_secret_path() {
                    if let Err(e) = lock_ntfs_acl(secret_path, false) {
                        eprintln!("[VerseBar][AuthStore] {}", e);
                    }
                }
            }
        }

        let new_mtime = fs::metadata(secret_path).and_then(|m| m.modified()).ok();
        if let Ok(mut guard) = CACHED_SECRETS.lock() {
            *guard = Some((secret_path.to_path_buf(), new_mtime, created.clone()));
        }
        created
    }

    pub fn get_pairing_token() -> String {
        Self::load_or_create_secrets().pairing_token
    }

    pub fn get_bridge_secret() -> String {
        Self::load_or_create_secrets().bridge_secret
    }

    pub fn verify_pairing_token(candidate: &str) -> bool {
        let expected = Self::get_pairing_token();
        Self::constant_time_equals(candidate, &expected)
    }

    pub fn verify_bridge_secret(candidate: &str) -> bool {
        let expected = Self::get_bridge_secret();
        Self::constant_time_equals(candidate, &expected)
    }
}
