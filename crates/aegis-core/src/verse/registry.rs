//! Registry of built-in Star Citizen Verse web tools (`SCMDB`, `CStone`, `UEX`, `PYAM`, `CZ Timers`,
//! `Erkul`, `Regolith`, `SPViewer`, `VerseGuide`) + user-pinned custom MFD tabs.

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::security::dpapi::local_app_data_dir;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerseToolDefinition {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub url: String,
    pub description: String,
    #[serde(default)]
    pub is_custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerseToolsSettings {
    #[serde(default)]
    pub uex_bearer_token: String,
    #[serde(default = "default_active_tool")]
    pub last_active_tool_id: String,
    #[serde(default)]
    pub pyam_offset_seconds: f64,
    #[serde(default)]
    pub alert_5m_before_pyam: bool,
    #[serde(default)]
    pub custom_tools: Vec<VerseToolDefinition>,
}

fn default_active_tool() -> String {
    "scmdb".to_string()
}

impl Default for VerseToolsSettings {
    fn default() -> Self {
        Self {
            uex_bearer_token: String::new(),
            last_active_tool_id: default_active_tool(),
            pyam_offset_seconds: 0.0,
            alert_5m_before_pyam: false,
            custom_tools: Vec::new(),
        }
    }
}

pub struct VerseToolRegistry {
    settings_path: PathBuf,
    settings: Mutex<VerseToolsSettings>,
}

impl VerseToolRegistry {
    pub fn new(override_settings_path: Option<PathBuf>) -> Self {
        let settings_path = override_settings_path.unwrap_or_else(|| {
            local_app_data_dir()
                .join("VerseBar")
                .join("data")
                .join("verse_tools_settings.json")
        });
        let loaded = fs::read_to_string(&settings_path)
            .ok()
            .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default();

        Self {
            settings_path,
            settings: Mutex::new(loaded),
        }
    }

    pub fn builtin_tools() -> Vec<VerseToolDefinition> {
        let mk = |id: &str, icon: &str, title: &str, url: &str, desc: &str| VerseToolDefinition {
            id: id.to_string(),
            icon: icon.to_string(),
            title: title.to_string(),
            url: url.to_string(),
            description: desc.to_string(),
            is_custom: false,
        };
        vec![
            mk(
                "scmdb",
                "🛠️",
                "SCMDB",
                "https://scmdb.net/",
                "Star Citizen Crafting Blueprints, Recipes & Mission Target-Farming DB",
            ),
            mk(
                "cstone",
                "🔎",
                "CStone Finder",
                "https://finder.cstone.space/",
                "Cornerstone Universal Item Finder — FPS Gear, Weapons & Component Shops",
            ),
            mk(
                "uex",
                "💰",
                "UEX Corp",
                "https://uexcorp.space/",
                "Live Commodity Terminals, Hauling Routes, Marketplace & Asset Manager",
            ),
            mk(
                "exec_hangar",
                "🏛️",
                "Exec Hangar",
                "https://exec.xyxyll.com/",
                "PYAM Executive Hangar Precision 5-LED Cycle & Upcoming Windows",
            ),
            mk(
                "cz_timers",
                "🗝️",
                "CZ Timers",
                "https://contestedzonetimers.com/",
                "Pyro Contested Zone Keycard Cooldowns, Compboards & Hangar Tracker",
            ),
            mk(
                "erkul",
                "🚀",
                "Erkul DPS",
                "https://www.erkul.games/live/calculator",
                "Ship Loadout Builder, DPS, Shields, Power & Component Buy Locations",
            ),
            mk(
                "regolith",
                "⛏️",
                "Regolith",
                "https://regolith.rocks/",
                "Mining Rock Clusters, Laser/Module Loadouts & Refinery Yield Companion",
            ),
            mk(
                "spviewer",
                "📊",
                "SPViewer",
                "https://www.spviewer.eu/",
                "Detailed Ship Flight Envelopes, G-Forces, Hull HP & Side-by-Side Comparison",
            ),
            mk(
                "verseguide",
                "🪐",
                "VerseGuide",
                "https://verseguide.com/",
                "Stanton & Pyro Planetary Outpost Maps, Atmospheres & Quantum Navigation",
            ),
        ]
    }

    pub fn get_settings(&self) -> VerseToolsSettings {
        self.settings
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn update_settings<F: FnOnce(&mut VerseToolsSettings)>(&self, f: F) {
        if let Ok(mut g) = self.settings.lock() {
            f(&mut g);
            self.save_locked(&g);
        }
    }

    pub fn get_all_tools(&self) -> Vec<VerseToolDefinition> {
        let mut list = Self::builtin_tools();
        if let Ok(g) = self.settings.lock() {
            list.extend(g.custom_tools.iter().cloned());
        }
        list
    }

    pub fn get_tool_or_default(&self, id: &str) -> VerseToolDefinition {
        let all = self.get_all_tools();
        all.iter()
            .find(|t| t.id.eq_ignore_ascii_case(id))
            .cloned()
            .unwrap_or_else(|| all.into_iter().next().unwrap())
    }

    pub fn add_custom_tool(&self, title: &str, url: &str, icon: &str) -> Option<VerseToolDefinition> {
        let parsed = Url::parse(url.trim()).ok()?;
        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return None;
        }
        let host = parsed.host_str().unwrap_or("custom").to_string();
        let clean_title = if title.trim().is_empty() {
            host.clone()
        } else {
            title.trim().to_string()
        };
        let mut rnd = [0u8; 4];
        OsRng.fill_bytes(&mut rnd);
        let def = VerseToolDefinition {
            id: format!("custom_{}", hex::encode(rnd)),
            title: clean_title,
            icon: if icon.trim().is_empty() {
                "🔗".to_string()
            } else {
                icon.trim().to_string()
            },
            url: parsed.to_string(),
            description: format!("Custom pinned MFD tab ({})", host),
            is_custom: true,
        };
        self.update_settings(|s| s.custom_tools.push(def.clone()));
        Some(def)
    }

    pub fn remove_custom_tool(&self, id: &str) -> bool {
        let mut removed = false;
        self.update_settings(|s| {
            let before = s.custom_tools.len();
            s.custom_tools.retain(|t| !t.id.eq_ignore_ascii_case(id));
            removed = s.custom_tools.len() != before;
        });
        removed
    }

    fn save_locked(&self, settings: &VerseToolsSettings) {
        if let Some(parent) = self.settings_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(settings) {
            let _ = fs::write(&self.settings_path, json.as_bytes());
        }
    }

    pub fn build_spa_search_injection_script(query: &str) -> String {
        let json_q = serde_json::to_string(query).unwrap_or_else(|_| "\"\"".to_string());
        format!(
            r#"(function(q) {{
  try {{
    const selectors = [
      'input[type="search"]',
      'input[placeholder*="Search" i]',
      'input[placeholder*="Find" i]',
      'input[placeholder*="Item" i]',
      'input[placeholder*="Blueprint" i]',
      'input[type="text"]:not([readonly])'
    ];
    let el = null;
    for (const sel of selectors) {{
      const cand = document.querySelector(sel);
      if (cand && cand.offsetParent !== null) {{ el = cand; break; }}
    }}
    if (!el) return false;
    el.focus();
    const nativeSetter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value')?.set;
    if (nativeSetter) nativeSetter.call(el, q);
    else el.value = q;
    el.dispatchEvent(new Event('input', {{ bubbles: true }}));
    el.dispatchEvent(new Event('change', {{ bubbles: true }}));
    el.dispatchEvent(new KeyboardEvent('keydown', {{ key: 'Enter', code: 'Enter', keyCode: 13, bubbles: true }}));
    return true;
  }} catch (e) {{ return false; }}
}})({});"#,
            json_q
        )
    }

    pub fn build_cockpit_scrollbar_css_script() -> &'static str {
        r#"(function() {
  try {
    if (document.getElementById('versebar-mfd-style')) return;
    const st = document.createElement('style');
    st.id = 'versebar-mfd-style';
    st.textContent = `
      ::-webkit-scrollbar { width: 8px; height: 8px; }
      ::-webkit-scrollbar-track { background: #070b14; }
      ::-webkit-scrollbar-thumb { background: #1e293b; border-radius: 4px; }
      ::-webkit-scrollbar-thumb:hover { background: #06b6d4; }
    `;
    document.head.appendChild(st);
  } catch (e) {}
})();"#
    }
}
