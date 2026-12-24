//! Tactical BOLO / KOS / Ally IFF Watchlist (`%LOCALAPPDATA%\VerseBar\data\bolo_watchlist.json`).

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use chrono::Utc;
use serde::{Deserialize, Serialize};


#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BoloStanding {
    None = 0,
    Ally = 1,
    Watch = 2,
    Kos = 3,
}

impl BoloStanding {
    pub fn as_str(self) -> &'static str {
        match self {
            BoloStanding::Kos => "KOS",
            BoloStanding::Watch => "WATCH",
            BoloStanding::Ally => "ALLY",
            BoloStanding::None => "NONE",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_uppercase().as_str() {
            "KOS" | "HOSTILE" => BoloStanding::Kos,
            "WATCH" | "CAUTION" => BoloStanding::Watch,
            "ALLY" | "FRIENDLY" => BoloStanding::Ally,
            _ => BoloStanding::None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoloEntry {
    pub target: String,
    #[serde(default)]
    pub is_org: bool,
    pub standing: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub added_utc: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoloEvaluation {
    pub standing: BoloStanding,
    pub badge_text: String,
    pub reason: String,
}

impl Default for BoloEvaluation {
    fn default() -> Self {
        Self {
            standing: BoloStanding::None,
            badge_text: String::new(),
            reason: String::new(),
        }
    }
}

pub struct BoloWatchlistService {
    storage_path: PathBuf,
    inner: Mutex<BoloMaps>,
}

#[derive(Default)]
struct BoloMaps {
    pilots: HashMap<String, BoloEntry>,
    orgs: HashMap<String, BoloEntry>,
}

impl BoloWatchlistService {
    pub fn new(override_path: Option<PathBuf>) -> Self {
        let storage_path = override_path.unwrap_or_else(|| {
            crate::security::dpapi::local_app_data_dir()
                .join("VerseBar")
                .join("data")
                .join("bolo_watchlist.json")
        });
        let svc = Self {
            storage_path,
            inner: Mutex::new(BoloMaps::default()),
        };
        svc.load();
        svc
    }

    pub fn get_all_entries(&self) -> Vec<BoloEntry> {
        let Ok(g) = self.inner.lock() else {
            return Vec::new();
        };
        let mut all: Vec<BoloEntry> = g
            .orgs
            .values()
            .chain(g.pilots.values())
            .cloned()
            .collect();
        all.sort_by(|a, b| {
            BoloStanding::parse(&b.standing)
                .cmp(&BoloStanding::parse(&a.standing))
                .then_with(|| a.target.to_ascii_lowercase().cmp(&b.target.to_ascii_lowercase()))
        });
        all
    }

    pub fn upsert(&self, target: &str, is_org: bool, standing: BoloStanding, note: &str) {
        let clean = target.trim().trim_matches(|c| c == '[' || c == ']');
        if clean.is_empty() {
            return;
        }
        let key = clean.to_ascii_lowercase();
        if let Ok(mut g) = self.inner.lock() {
            let dict = if is_org { &mut g.orgs } else { &mut g.pilots };
            if standing == BoloStanding::None {
                dict.remove(&key);
            } else {
                dict.insert(
                    key,
                    BoloEntry {
                        target: if is_org {
                            clean.to_ascii_uppercase()
                        } else {
                            clean.to_string()
                        },
                        is_org,
                        standing: standing.as_str().to_string(),
                        note: note.trim().to_string(),
                        added_utc: Utc::now().to_rfc3339(),
                    },
                );
            }
            self.save_locked(&g);
        }
    }

    pub fn remove(&self, target: &str, is_org: bool) {
        self.upsert(target, is_org, BoloStanding::None, "");
    }

    pub fn evaluate(
        &self,
        handle: &str,
        main_org_sid: Option<&str>,
        affiliated_org_sids: &[String],
        is_new_account: bool,
    ) -> BoloEvaluation {
        let h = handle
            .trim()
            .trim_end_matches(|c| matches!(c, ' ' | '(' | '?' | ')'));

        if let Ok(g) = self.inner.lock() {
            if !h.is_empty() {
                if let Some(p_entry) = g.pilots.get(&h.to_ascii_lowercase()) {
                    let st = BoloStanding::parse(&p_entry.standing);
                    let label = match st {
                        BoloStanding::Kos => "🚨 KOS PILOT",
                        BoloStanding::Watch => "⚠️ WATCH PILOT",
                        BoloStanding::Ally => "🛡️ ALLY",
                        BoloStanding::None => "",
                    };
                    return BoloEvaluation {
                        standing: st,
                        badge_text: label.to_string(),
                        reason: if p_entry.note.is_empty() {
                            h.to_string()
                        } else {
                            p_entry.note.clone()
                        },
                    };
                }
            }

            let mut org_cands = Vec::new();
            if let Some(main) = main_org_sid {
                let s = main.trim().trim_matches(|c| c == '[' || c == ']');
                if !s.is_empty() {
                    org_cands.push(s.to_string());
                }
            }
            for aff in affiliated_org_sids {
                let s = aff.trim().trim_matches(|c| c == '[' || c == ']');
                if !s.is_empty() {
                    org_cands.push(s.to_string());
                }
            }

            let mut best_org: Option<BoloEntry> = None;
            let mut best_st = BoloStanding::None;

            for sid in org_cands {
                if let Some(o_entry) = g.orgs.get(&sid.to_ascii_lowercase()) {
                    let st = BoloStanding::parse(&o_entry.standing);
                    if st > best_st {
                        best_st = st;
                        best_org = Some(o_entry.clone());
                    }
                } else if sid.eq_ignore_ascii_case("WVN") && best_st == BoloStanding::None {
                    best_st = BoloStanding::Ally;
                    best_org = Some(BoloEntry {
                        target: "WVN".to_string(),
                        is_org: true,
                        standing: "ALLY".to_string(),
                        note: "Home Org".to_string(),
                        added_utc: String::new(),
                    });
                }
            }

            if let Some(org) = best_org {
                if best_st != BoloStanding::None {
                    let label = match best_st {
                        BoloStanding::Kos => format!("🚨 KOS ORG [{}]", org.target),
                        BoloStanding::Watch => format!("⚠️ WATCH ORG [{}]", org.target),
                        BoloStanding::Ally => format!("🛡️ [{}]", org.target),
                        BoloStanding::None => String::new(),
                    };
                    return BoloEvaluation {
                        standing: best_st,
                        badge_text: label,
                        reason: org.note,
                    };
                }
            }
        }

        if is_new_account {
            return BoloEvaluation {
                standing: BoloStanding::Watch,
                badge_text: "⚠️ NEW ALT (<120d)".to_string(),
                reason: "Recently enlisted RSI account".to_string(),
            };
        }

        BoloEvaluation::default()
    }

    fn load(&self) {
        let Ok(raw) = fs::read_to_string(&self.storage_path) else {
            return;
        };
        let Ok(list) = serde_json::from_str::<Vec<BoloEntry>>(raw.trim_start_matches('\u{feff}'))
        else {
            return;
        };
        if let Ok(mut g) = self.inner.lock() {
            g.pilots.clear();
            g.orgs.clear();
            for item in list {
                if item.target.trim().is_empty() {
                    continue;
                }
                let clean = item
                    .target
                    .trim()
                    .trim_matches(|c| c == '[' || c == ']')
                    .to_ascii_lowercase();
                if item.is_org {
                    g.orgs.insert(clean, item);
                } else {
                    g.pilots.insert(clean, item);
                }
            }
        }
    }

    fn save_locked(&self, g: &BoloMaps) {
        if let Some(parent) = self.storage_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let all: Vec<&BoloEntry> = g.orgs.values().chain(g.pilots.values()).collect();
        if let Ok(json) = serde_json::to_string_pretty(&all) {
            let _ = fs::write(&self.storage_path, json.as_bytes());
        }
    }
}
