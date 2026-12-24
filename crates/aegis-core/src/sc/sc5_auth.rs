//! Read-only Star Citizen 5.0 gRPC Telemetry Passphrase Discovery & Rate-Limit-Safe Rotator
//! (`Sc5TelemetryAuth` & `Sc5PassphraseRotator`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::SystemTime;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::security::dpapi::is_reparse_point;

pub const STATE_IDLE: &str = "IDLE";
pub const STATE_OK: &str = "OK";
pub const STATE_REJECTED: &str = "REJECTED";

pub const SC_CHANNELS: &[&str] = &["LIVE", "PTU", "EPTU", "TECH-PREVIEW", "HOTFIX"];

static RE_XML_PASSPHRASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)<Attr\s+name\s*=\s*"GameTelemetryPassphrase"\s+value\s*=\s*"([^"]*)"\s*/?>"#)
        .unwrap()
});
static RE_CFG_PASSPHRASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*server\.game\.telemetry\.passphrase\s*=\s*(.*?)\s*$").unwrap()
});

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sc5ChannelDir {
    pub channel: String,
    pub path: PathBuf,
    pub log_mtime: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sc5PassphraseCandidate {
    pub source_label: String,
    pub passphrase: String,
}

pub struct Sc5TelemetryAuth;

impl Sc5TelemetryAuth {
    pub fn default_sc_root() -> PathBuf {
        // 1. Explicit env var override
        if let Ok(dir) = std::env::var("STARCITIZEN_DIR") {
            let p = PathBuf::from(dir.trim());
            if p.is_dir() && !is_reparse_point(&p) {
                return p;
            }
        }

        // 2. RSI Launcher settings.json (APPDATA\rsilauncher\settings.json)
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let settings_path = PathBuf::from(appdata).join("rsilauncher").join("settings.json");
            if let Ok(raw) = fs::read_to_string(&settings_path) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{feff}')) {
                    if let Some(lib_folder) = val.get("libraryFolder").and_then(|v| v.as_str()) {
                        let base = PathBuf::from(lib_folder.trim());
                        let sc = if base
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(|n| n.eq_ignore_ascii_case("StarCitizen"))
                            .unwrap_or(false)
                        {
                            base
                        } else {
                            base.join("StarCitizen")
                        };
                        if sc.is_dir() && !is_reparse_point(&sc) {
                            return sc;
                        }
                    }
                }
            }
        }

        // 3. Common install locations across drives C:..F:
        for candidate in [
            r"C:\Program Files\Roberts Space Industries\StarCitizen",
            r"C:\Roberts Space Industries\StarCitizen",
            r"D:\Program Files\Roberts Space Industries\StarCitizen",
            r"D:\Roberts Space Industries\StarCitizen",
            r"D:\Games\Roberts Space Industries\StarCitizen",
            r"D:\StarCitizen",
            r"E:\Program Files\Roberts Space Industries\StarCitizen",
            r"E:\Roberts Space Industries\StarCitizen",
            r"E:\Games\Roberts Space Industries\StarCitizen",
            r"E:\StarCitizen",
            r"F:\Roberts Space Industries\StarCitizen",
            r"F:\Games\Roberts Space Industries\StarCitizen",
            r"F:\StarCitizen",
        ] {
            let p = PathBuf::from(candidate);
            if p.is_dir() && !is_reparse_point(&p) {
                return p;
            }
        }

        PathBuf::from(r"C:\Program Files\Roberts Space Industries\StarCitizen")
    }

    pub fn try_validate_passphrase(raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > 128 {
            return None;
        }
        if !trimmed.bytes().all(|b| (0x20..=0x7E).contains(&b)) {
            return None;
        }
        Some(trimmed.to_string())
    }

    pub fn format_bearer_header_value(passphrase: &str) -> Option<String> {
        let valid = Self::try_validate_passphrase(passphrase)?;
        Some(format!("Bearer {}", valid))
    }

    pub fn discover_channels(sc_root: &Path) -> Vec<Sc5ChannelDir> {
        if !sc_root.is_dir() || is_reparse_point(sc_root) {
            return Vec::new();
        }
        let mut out = Vec::new();
        for &ch in SC_CHANNELS {
            let dir = sc_root.join(ch);
            if !dir.is_dir() || is_reparse_point(&dir) {
                continue;
            }
            let log_path = dir.join("Game.log");
            let mtime = if !is_reparse_point(&log_path) {
                fs::metadata(&log_path).and_then(|m| m.modified()).ok()
            } else {
                None
            };
            out.push(Sc5ChannelDir {
                channel: ch.to_string(),
                path: dir,
                log_mtime: mtime,
            });
        }
        out.sort_by(|a, b| b.log_mtime.cmp(&a.log_mtime));
        out
    }

    pub fn resolve_candidates(
        channels: &[Sc5ChannelDir],
        manual_passphrase: &str,
        preferred_channel: &str,
    ) -> Vec<Sc5PassphraseCandidate> {
        let mut ordered: Vec<&Sc5ChannelDir> = Vec::with_capacity(channels.len());
        let pref = preferred_channel.trim();
        if !pref.is_empty() && !pref.eq_ignore_ascii_case("AUTO") {
            if let Some(hit) = channels
                .iter()
                .find(|c| c.channel.eq_ignore_ascii_case(pref))
            {
                ordered.push(hit);
            }
        }
        for c in channels {
            if !ordered.iter().any(|x| x.channel == c.channel) {
                ordered.push(c);
            }
        }

        let mut list: Vec<Sc5PassphraseCandidate> = Vec::new();
        let mut push_unique = |source_label: String, passphrase: String| {
            if !list.iter().any(|x| x.passphrase == passphrase) {
                list.push(Sc5PassphraseCandidate {
                    source_label,
                    passphrase,
                });
            }
        };

        if let Some(valid_manual) = Self::try_validate_passphrase(manual_passphrase) {
            push_unique("manual".to_string(), valid_manual);
        }

        for ch in ordered {
            // 1. attributes.xml
            if let Some(xml) = read_safe_subfile(
                &ch.path,
                &["USER", "Client", "0", "Profiles", "default", "attributes.xml"],
                512 * 1024,
            ) {
                if let Some(caps) = RE_XML_PASSPHRASE.captures(&xml) {
                    let decoded = html_unescape(&caps[1]);
                    if let Some(valid) = Self::try_validate_passphrase(&decoded) {
                        push_unique(format!("profile:{}", ch.channel), valid);
                    }
                }
            }

            // 2. user.cfg (last assignment wins)
            if let Some(cfg) = read_safe_subfile(&ch.path, &["user.cfg"], 256 * 1024) {
                let mut last_val: Option<String> = None;
                for line in cfg.lines() {
                    let t = line.trim();
                    if t.starts_with(';') || t.starts_with('#') || t.starts_with("--") {
                        continue;
                    }
                    if let Some(caps) = RE_CFG_PASSPHRASE.captures(t) {
                        let mut val = caps[1].trim();
                        if val.len() >= 2
                            && ((val.starts_with('"') && val.ends_with('"'))
                                || (val.starts_with('\'') && val.ends_with('\'')))
                        {
                            val = &val[1..val.len() - 1];
                        }
                        if let Some(valid) = Self::try_validate_passphrase(val) {
                            last_val = Some(valid);
                        }
                    }
                }
                if let Some(valid) = last_val {
                    push_unique(format!("user.cfg:{}", ch.channel), valid);
                }
            }
        }

        push_unique("none".to_string(), String::new());
        list
    }
}

fn read_safe_subfile(base: &Path, segments: &[&str], max_bytes: u64) -> Option<String> {
    let mut cur = base.to_path_buf();
    for seg in segments {
        if seg.is_empty() || *seg == "." || *seg == ".." || seg.contains('/') || seg.contains('\\')
        {
            return None;
        }
        cur.push(seg);
        if is_reparse_point(&cur) {
            return None;
        }
    }
    let meta = fs::symlink_metadata(&cur).ok()?;
    if !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    let raw = fs::read_to_string(&cur).ok()?;
    Some(raw.trim_start_matches('\u{feff}').to_string())
}

fn html_unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

pub struct Sc5PassphraseRotator {
    retry_spacing_seconds: f64,
    exhausted_backoff_seconds: f64,
    candidates: Vec<Sc5PassphraseCandidate>,
    index: usize,
    last_good: Option<String>,
    pub auth_state: String,
    pub active_source: String,
}

impl Sc5PassphraseRotator {
    pub fn new(retry_spacing_seconds: f64, exhausted_backoff_seconds: f64) -> Self {
        Self {
            retry_spacing_seconds: retry_spacing_seconds.max(1.25),
            exhausted_backoff_seconds: exhausted_backoff_seconds.max(5.0),
            candidates: vec![Sc5PassphraseCandidate {
                source_label: "none".to_string(),
                passphrase: String::new(),
            }],
            index: 0,
            last_good: None,
            auth_state: STATE_IDLE.to_string(),
            active_source: "none".to_string(),
        }
    }

    pub fn refresh(&mut self, mut cands: Vec<Sc5PassphraseCandidate>) {
        if cands.is_empty() {
            cands.push(Sc5PassphraseCandidate {
                source_label: "none".to_string(),
                passphrase: String::new(),
            });
        }
        if self.index == 0 {
            if let Some(ref good) = self.last_good {
                if let Some(pos) = cands.iter().position(|c| &c.passphrase == good) {
                    let item = cands.remove(pos);
                    cands.insert(0, item);
                }
            }
        }
        self.candidates = cands;
        if self.index >= self.candidates.len() {
            self.index = 0;
        }
    }

    pub fn current(&self) -> Sc5PassphraseCandidate {
        self.candidates
            .get(self.index)
            .cloned()
            .unwrap_or(Sc5PassphraseCandidate {
                source_label: "none".to_string(),
                passphrase: String::new(),
            })
    }

    pub fn on_success(&mut self) {
        let cur = self.current();
        self.last_good = Some(cur.passphrase);
        self.auth_state = STATE_OK.to_string();
        self.active_source = cur.source_label;
    }

    pub fn on_auth_failure(&mut self) -> f64 {
        let cur = self.current();
        if self.last_good.as_deref() == Some(cur.passphrase.as_str()) {
            self.last_good = None;
        }
        self.index += 1;
        if self.index < self.candidates.len() {
            self.retry_spacing_seconds
        } else {
            self.index = 0;
            self.auth_state = STATE_REJECTED.to_string();
            self.active_source = "none".to_string();
            self.exhausted_backoff_seconds
        }
    }

    pub fn on_disconnect(&mut self) {
        if self.auth_state == STATE_OK {
            self.auth_state = STATE_IDLE.to_string();
        }
    }
}
