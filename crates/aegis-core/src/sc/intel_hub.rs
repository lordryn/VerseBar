//! Unified Star Citizen Tactical Intel Hub (`ScIntelHubService`):
//! Coordinates `ScGameLogTailer`, `Sc5TelemetryService`, `RsiDossierResolver`,
//! `BoloWatchlistService`, `ScVoiceCueService`, `ScTelemetryPanelStore`, `ScHudPanelStore`,
//! `GlobalHotkeyManager`, and `Sdl3HosasWatcher`.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::broadcast;

use super::bolo::{BoloEvaluation, BoloStanding, BoloWatchlistService};
use super::log_tailer::{ScGameLogTailer, ScKillEvent};
use super::panels::{ScHudPanelStore, ScTelemetryPanelStore};
use super::rsi::{RsiDossierProfile, RsiDossierResolver};
use super::sc5_service::{Sc5ConnectionConfig, Sc5TelemetryService};
use super::voice_cues::{ScVoiceCueService, ScVoiceCueSettings};
use crate::input::hotkeys::{
    GlobalHotkeyManager, SLOT_COMMAND_PALETTE, SLOT_TOGGLE_DRAWER,
};
use crate::input::sdl3::{canonicalize_hosas_bind, Sdl3HosasWatcher};
use crate::security::dpapi::local_app_data_dir;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScHotkeySettings {
    #[serde(default = "default_toggle_drawer")]
    pub toggle_drawer: String,
    #[serde(default = "default_off")]
    pub toggle_drawer_hosas: String,
    #[serde(default = "default_cmd_palette")]
    pub command_palette: String,
}

fn default_toggle_drawer() -> String {
    "Alt+Space".to_string()
}
fn default_off() -> String {
    "Off".to_string()
}
fn default_cmd_palette() -> String {
    "Ctrl+Shift+Space".to_string()
}

impl Default for ScHotkeySettings {
    fn default() -> Self {
        Self {
            toggle_drawer: default_toggle_drawer(),
            toggle_drawer_hosas: default_off(),
            command_palette: default_cmd_palette(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScHudSettings {
    #[serde(default = "default_true")]
    pub hud_visible: bool,
    #[serde(default = "default_true")]
    pub show_kill_feed_hud: bool,
    #[serde(default = "default_true")]
    pub show_seen_box_hud: bool,
    #[serde(default = "default_true")]
    pub show_pyam_topbar: bool,
    #[serde(default)]
    pub reserve_screen_space: bool,
    #[serde(default)]
    pub pov_only: bool,
    #[serde(default = "default_true")]
    pub show_chaff: bool,
    #[serde(default)]
    pub cut_one_offs: bool,
    #[serde(default = "default_fade")]
    pub fade_seconds: i32,
    #[serde(default)]
    pub muted_pilots: Vec<String>,
    #[serde(default = "default_anchor")]
    pub hud_anchor: String,
    #[serde(default)]
    pub drawer_pinned: bool,
    #[serde(default)]
    pub drawer_wide_mfd: bool,
    #[serde(default = "default_drawer_op")]
    pub drawer_opacity: f64,
    #[serde(default = "default_true")]
    pub sc5_telemetry_enabled: bool,
    #[serde(default = "default_sc5_port")]
    pub sc5_telemetry_port: u16,
    #[serde(default = "default_auto")]
    pub sc5_preferred_channel: String,
    #[serde(default)]
    pub sc5_manual_passphrase: String,
    #[serde(default = "default_emit_hz")]
    pub sc5_ui_emit_hz: f64,
    #[serde(default)]
    pub sc5_actions_enabled: bool,
    #[serde(default = "default_true")]
    pub show_sc5_telemetry_hud: bool,
    #[serde(default)]
    pub voice_cues: ScVoiceCueSettings,
    #[serde(default)]
    pub hotkeys: ScHotkeySettings,
}

fn default_true() -> bool {
    true
}
fn default_fade() -> i32 {
    18
}
fn default_anchor() -> String {
    "top-right".to_string()
}
fn default_drawer_op() -> f64 {
    0.96
}
fn default_sc5_port() -> u16 {
    2942
}
fn default_auto() -> String {
    "AUTO".to_string()
}
fn default_emit_hz() -> f64 {
    5.0
}

impl Default for ScHudSettings {
    fn default() -> Self {
        Self {
            hud_visible: true,
            show_kill_feed_hud: true,
            show_seen_box_hud: true,
            show_pyam_topbar: true,
            reserve_screen_space: false,
            pov_only: false,
            show_chaff: true,
            cut_one_offs: false,
            fade_seconds: 18,
            muted_pilots: Vec::new(),
            hud_anchor: default_anchor(),
            drawer_pinned: false,
            drawer_wide_mfd: false,
            drawer_opacity: 0.96,
            sc5_telemetry_enabled: true,
            sc5_telemetry_port: 2942,
            sc5_preferred_channel: default_auto(),
            sc5_manual_passphrase: String::new(),
            sc5_ui_emit_hz: 5.0,
            sc5_actions_enabled: false,
            show_sc5_telemetry_hud: true,
            voice_cues: ScVoiceCueSettings::default(),
            hotkeys: ScHotkeySettings::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScTelemetrySnapshot {
    pub sc5_connected: bool,
    pub state_name: String,
    pub pilot_handle: String,
    pub ship_name: String,
    pub location: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeenShipTagEntry {
    pub tag: String,
    pub iff: String,
    pub distance: String,
    pub ago_sec: i32,
    pub sightings: i32,
    pub low_confidence: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeenCharacterEntry {
    pub handle: String,
    pub seen_as: String,
    pub display_name: String,
    pub account_age: String,
    pub account_age_days: i32,
    pub is_new_account: bool,
    pub main_org_sid: String,
    pub orgs_summary: String,
    pub primary_source: String,
    pub iff: String,
    pub ship_distance: String,
    pub ago_sec: i32,
    pub low_confidence: bool,
    pub bolo: BoloEvaluation,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeenBoardSnapshot {
    pub characters: Vec<SeenCharacterEntry>,
    pub ship_tags: Vec<SeenShipTagEntry>,
    pub total_high_confidence_count: usize,
    pub total_low_confidence_count: usize,
    pub total_high_tag_count: usize,
    pub total_low_tag_count: usize,
}

#[derive(Debug, Clone)]
pub enum ScUiEvent {
    ToggleDrawerHotkey,
    CommandPaletteHotkey,
    HudToast {
        level: String,
        text: String,
        duration_ms: u64,
    },
    KillRecorded(ScKillEvent),
    StateUpdated,
}

pub struct ScIntelHubService {
    settings_path: PathBuf,
    settings: Arc<Mutex<ScHudSettings>>,
    pub bolo: Arc<BoloWatchlistService>,
    pub tailer: Arc<ScGameLogTailer>,
    pub rsi: Arc<RsiDossierResolver>,
    pub panel_store: Arc<ScTelemetryPanelStore>,
    pub hud_panel_store: Arc<ScHudPanelStore>,
    pub voice_cues: Arc<ScVoiceCueService>,
    pub sc5_telemetry: Arc<Sc5TelemetryService>,
    pub hotkeys: Arc<GlobalHotkeyManager>,
    pub drawer_hosas_watcher: Arc<Sdl3HosasWatcher>,

    latest_telemetry: Mutex<ScTelemetrySnapshot>,
    latest_seen: Mutex<SeenBoardSnapshot>,
    rsi_cache: Mutex<HashMap<String, RsiDossierProfile>>,
    ui_events_tx: broadcast::Sender<ScUiEvent>,
    running: Arc<AtomicBool>,
}

impl ScIntelHubService {
    pub fn new(
        bolo: Option<Arc<BoloWatchlistService>>,
        override_settings_path: Option<PathBuf>,
    ) -> Arc<Self> {
        let settings_path = override_settings_path.unwrap_or_else(|| {
            local_app_data_dir()
                .join("VerseBar")
                .join("data")
                .join("sc_hud_settings.json")
        });
        let loaded_settings: ScHudSettings = fs::read_to_string(&settings_path)
            .ok()
            .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default();

        let settings = Arc::new(Mutex::new(loaded_settings.clone()));
        let bolo = bolo.unwrap_or_else(|| Arc::new(BoloWatchlistService::new(None)));
        let tailer = Arc::new(ScGameLogTailer::new(None, None));
        let rsi = Arc::new(RsiDossierResolver::new());
        let panel_store = Arc::new(ScTelemetryPanelStore::new(None));
        let hud_panel_store = Arc::new(ScHudPanelStore::new(None));

        let settings_for_voice = Arc::clone(&settings);
        let voice_cues = ScVoiceCueService::new(
            move || {
                settings_for_voice
                    .lock()
                    .map(|g| g.voice_cues.clone())
                    .unwrap_or_default()
            },
            true,
        );

        let settings_for_sc5 = Arc::clone(&settings);
        let sc5_telemetry = Sc5TelemetryService::new(move || {
            let s = settings_for_sc5
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            Sc5ConnectionConfig {
                enabled: s.sc5_telemetry_enabled,
                port: s.sc5_telemetry_port,
                preferred_channel: s.sc5_preferred_channel,
                manual_passphrase: s.sc5_manual_passphrase,
                ui_emit_hz: s.sc5_ui_emit_hz,
                actions_enabled: s.sc5_actions_enabled,
            }
        });

        let hotkeys = Arc::new(GlobalHotkeyManager::new());
        let drawer_hosas_watcher = Arc::new(Sdl3HosasWatcher::new());
        let _ = drawer_hosas_watcher.set_bind(&loaded_settings.hotkeys.toggle_drawer_hosas, false);

        let (ui_events_tx, _) = broadcast::channel(128);

        Arc::new(Self {
            settings_path,
            settings,
            bolo,
            tailer,
            rsi,
            panel_store,
            hud_panel_store,
            voice_cues,
            sc5_telemetry,
            hotkeys,
            drawer_hosas_watcher,
            latest_telemetry: Mutex::new(ScTelemetrySnapshot {
                state_name: "STANDBY".to_string(),
                ..Default::default()
            }),
            latest_seen: Mutex::new(SeenBoardSnapshot::default()),
            rsi_cache: Mutex::new(HashMap::new()),
            ui_events_tx,
            running: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<ScUiEvent> {
        self.ui_events_tx.subscribe()
    }

    pub fn get_settings(&self) -> ScHudSettings {
        self.settings
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn update_settings<F: FnOnce(&mut ScHudSettings)>(&self, f: F) {
        if let Ok(mut g) = self.settings.lock() {
            f(&mut g);
            self.save_settings_locked(&g);
        }
        let _ = self.ui_events_tx.send(ScUiEvent::StateUpdated);
    }

    pub fn save_settings(&self) {
        if let Ok(g) = self.settings.lock() {
            self.save_settings_locked(&g);
        }
    }

    fn save_settings_locked(&self, s: &ScHudSettings) {
        if let Some(parent) = self.settings_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(s) {
            let _ = fs::write(&self.settings_path, json.as_bytes());
        }
    }

    pub fn set_voice_cues_enabled(&self, enabled: bool) {
        self.update_settings(|s| s.voice_cues.enabled = enabled);
    }

    pub fn set_drawer_hosas_bind(&self, spec: &str) -> (bool, String, String) {
        match canonicalize_hosas_bind(spec) {
            Ok(canon) => {
                let res = self.drawer_hosas_watcher.set_bind(&canon, true);
                if res.0 {
                    self.update_settings(|s| s.hotkeys.toggle_drawer_hosas = canon);
                }
                res
            }
            Err(e) => (false, spec.to_string(), e),
        }
    }

    pub fn latest_telemetry(&self) -> ScTelemetrySnapshot {
        self.latest_telemetry
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn latest_seen(&self) -> SeenBoardSnapshot {
        self.latest_seen
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn evaluate_pilot_bolo(&self, handle: &str) -> BoloEvaluation {
        let cached = self
            .rsi_cache
            .lock()
            .ok()
            .and_then(|g| g.get(&handle.to_ascii_lowercase()).cloned());
        if let Some(prof) = cached {
            let main_sid = prof.main_org.as_ref().map(|o| o.sid.as_str());
            let aff: Vec<String> = prof.affiliated_orgs.iter().map(|o| o.sid.clone()).collect();
            self.bolo
                .evaluate(handle, main_sid, &aff, prof.is_new_account)
        } else {
            self.bolo.evaluate(handle, None, &[], false)
        }
    }

    pub fn get_cached_pilot_badge(&self, handle: &str) -> String {
        let Ok(g) = self.rsi_cache.lock() else {
            return String::new();
        };
        let Some(prof) = g.get(&handle.trim().to_ascii_lowercase()) else {
            return String::new();
        };
        let mut parts = Vec::new();
        if let Some(ref org) = prof.main_org {
            if !org.sid.is_empty() {
                parts.push(format!("[{}]", org.sid));
            }
        } else if !prof.orgs_summary.is_empty() {
            parts.push(prof.orgs_summary.clone());
        }
        if !prof.account_age.is_empty() {
            parts.push(prof.account_age.clone());
        }
        parts.join(" · ")
    }

    pub fn get_filtered_kills(&self, for_hud: bool) -> Vec<ScKillEvent> {
        let cfg = self.get_settings();
        let me = self.tailer.local_handle().unwrap_or_default();
        let now = Utc::now();
        self.tailer
            .get_kill_history()
            .into_iter()
            .filter(|ev| {
                if for_hud
                    && cfg.fade_seconds > 0
                    && (now - ev.timestamp_utc).num_seconds() > (cfg.fade_seconds as i64)
                {
                    return false;
                }
                if !cfg.show_chaff && ev.is_ai {
                    return false;
                }
                if cfg.pov_only
                    && !me.is_empty()
                    && !ev.killer.eq_ignore_ascii_case(&me)
                    && !ev.victim.eq_ignore_ascii_case(&me)
                {
                    return false;
                }
                !cfg.muted_pilots
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(&ev.killer) || m.eq_ignore_ascii_case(&ev.victim))
            })
            .collect()
    }

    pub async fn lookup_rsi(&self, handle: &str, refresh: bool) -> Value {
        let clean = handle.trim().trim_start_matches('@');
        if !refresh {
            if let Ok(g) = self.rsi_cache.lock() {
                if let Some(cached) = g.get(&clean.to_ascii_lowercase()) {
                    let main_sid = cached.main_org.as_ref().map(|o| o.sid.as_str());
                    let bolo = self
                        .bolo
                        .evaluate(clean, main_sid, &[], cached.is_new_account);
                    let mut v = serde_json::to_value(cached).unwrap_or_else(|_| json!({}));
                    if let Some(obj) = v.as_object_mut() {
                        obj.insert("bolo".to_string(), serde_json::to_value(bolo).unwrap_or_default());
                    }
                    return v;
                }
            }
        }

        let resolved = self.rsi.resolve_handle(clean).await;
        if resolved.ok {
            if let Ok(mut cache) = self.rsi_cache.lock() {
                cache.insert(clean.to_ascii_lowercase(), resolved.clone());
            }
        }
        let main_sid = resolved.main_org.as_ref().map(|o| o.sid.as_str());
        let bolo = self
            .bolo
            .evaluate(clean, main_sid, &[], resolved.is_new_account);
        let mut v = serde_json::to_value(&resolved).unwrap_or_else(|_| json!({}));
        if let Some(obj) = v.as_object_mut() {
            obj.insert("bolo".to_string(), serde_json::to_value(bolo).unwrap_or_default());
        }
        v
    }

    pub fn start(self: &Arc<Self>) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }

        let cfg = self.get_settings();
        {
            let tx = self.ui_events_tx.clone();
            self.hotkeys
                .register_slot(SLOT_TOGGLE_DRAWER, &cfg.hotkeys.toggle_drawer, move || {
                    let _ = tx.send(ScUiEvent::ToggleDrawerHotkey);
                });
        }
        {
            let tx = self.ui_events_tx.clone();
            self.hotkeys.register_slot(
                SLOT_COMMAND_PALETTE,
                &cfg.hotkeys.command_palette,
                move || {
                    let _ = tx.send(ScUiEvent::CommandPaletteHotkey);
                },
            );
        }
        self.hotkeys.start();

        {
            let tx = self.ui_events_tx.clone();
            self.drawer_hosas_watcher.set_on_triggered(move || {
                let _ = tx.send(ScUiEvent::ToggleDrawerHotkey);
            });
            self.drawer_hosas_watcher.start_polling();
        }

        // Start SC 5.0 gRPC stream -> Betty voice cues on every frame
        let voice = Arc::clone(&self.voice_cues);
        self.sc5_telemetry.start(Some(Arc::new(move |frame| {
            let _ = voice.process_telemetry_frame(frame, Utc::now());
        })));

        // Background 500ms Game.log poller + local telemetry snapshot refresher
        let svc_loop = Arc::clone(self);
        tokio::spawn(async move {
            let mut tick = 0u64;
            let mut interval = tokio::time::interval(Duration::from_millis(500));
            while svc_loop.running.load(Ordering::Relaxed) {
                interval.tick().await;
                let (new_kills, mutated) = svc_loop.tailer.poll_disk_once();
                for ev in new_kills {
                    let me = svc_loop.tailer.local_handle().unwrap_or_default();
                    let i_am_killer = !me.is_empty() && ev.killer.eq_ignore_ascii_case(&me);
                    let other = if i_am_killer {
                        &ev.victim
                    } else {
                        &ev.killer
                    };
                    if i_am_killer {
                        svc_loop
                            .voice_cues
                            .notify_kill_confirmed(&ev.victim, &ev.ship_name);
                    }
                    if svc_loop.evaluate_pilot_bolo(other).standing == BoloStanding::Kos {
                        svc_loop.voice_cues.notify_bolo_kos_detected(other, Utc::now());
                    }
                    let _ = svc_loop.ui_events_tx.send(ScUiEvent::KillRecorded(ev));
                }
                if mutated {
                    let _ = svc_loop.ui_events_tx.send(ScUiEvent::StateUpdated);
                }

                if tick % 5 == 0 {
                    svc_loop.refresh_local_telemetry();
                }
                tick = tick.wrapping_add(1);
            }
        });
    }

    fn refresh_local_telemetry(&self) {
        let sc5 = self.sc5_telemetry.latest_frame();
        let snap = ScTelemetrySnapshot {
            sc5_connected: sc5.is_connected,
            pilot_handle: if !sc5.player_name.is_empty() {
                sc5.player_name.clone()
            } else {
                self.tailer.local_handle().unwrap_or_default()
            },
            ship_name: if sc5.has_vehicle && !sc5.vehicle_name.is_empty() {
                sc5.vehicle_name.clone()
            } else {
                self.tailer.local_ship()
            },
            location: sc5.local_location.clone(),
            state_name: if sc5.is_connected {
                sc5.game_state.clone()
            } else {
                "STANDBY".to_string()
            },
        };

        if let Ok(mut g) = self.latest_telemetry.lock() {
            *g = snap;
        }
        let _ = self.ui_events_tx.send(ScUiEvent::StateUpdated);
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        self.sc5_telemetry.stop();
        self.tailer.flush_geid_cache();
    }
}
