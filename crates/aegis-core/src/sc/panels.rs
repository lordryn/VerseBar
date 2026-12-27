//! Star Citizen 5.0 Custom Telemetry MFD Panel Store (`sc_telemetry_panels.json`)
//! and Modular In-Game Floating HUD Panel Store (`sc_hud_panels.json`, with Schema v1 -> v2
//! Wyvern Raid migration and persistent Named Pilot Chip Boxes).

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};


// =============================================================================
// 1. Custom MFD Telemetry Panels (`ScTelemetryPanelStore`)
// =============================================================================

pub const WIDGET_WYVERN_RAID_BOARD: &str = "wyvern_raid_board";
pub const WIDGET_WYVERN_COMBAT_LOG: &str = "wyvern_combat_log";
pub const WIDGET_SHIP_MASTER_MODE: &str = "ship_master_mode";
pub const WIDGET_SHIELDS_FACES: &str = "shields_faces";
pub const WIDGET_FLIGHT_INSTRUMENTS: &str = "flight_instruments";
pub const WIDGET_IFCS_SETTINGS: &str = "ifcs_settings";
pub const WIDGET_WEAPONS_CM: &str = "weapons_cm";
pub const WIDGET_ANNUNCIATORS: &str = "annunciators";
pub const WIDGET_QUANTUM_DRIVE: &str = "quantum_drive";
pub const WIDGET_LOCATION_LAW: &str = "location_law";
pub const WIDGET_TRACKED_CONTRACT: &str = "tracked_contract";
pub const WIDGET_ACTOR_VITALS: &str = "actor_vitals";
pub const WIDGET_SUIT_ENVIRONMENT: &str = "suit_environment";
pub const WIDGET_ECONOMY_WALLET: &str = "economy_wallet";
pub const WIDGET_SUBSYSTEM_POWER: &str = "subsystem_power";
pub const WIDGET_SERVER_NETWORK_SHARD: &str = "server_network_shard";
pub const WIDGET_CLIENT_GPU_PERF: &str = "client_gpu_perf";
pub const WIDGET_TELEMETRY_LINK: &str = "telemetry_link";
pub const WIDGET_PYAM_MINI: &str = "pyam_mini";
pub const WIDGET_TIMERS_MINI: &str = "timers_mini";
pub const WIDGET_KILLS_SEEN_MINI: &str = "kills_seen_mini";
pub const WIDGET_ACTION_PAD: &str = "action_pad";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScPanelActionButton {
    pub id: String,
    pub label: String,
    pub action_name: String,
    #[serde(default = "default_btn_style")]
    pub style: String,
    pub hold_ms: Option<i32>,
}

fn default_btn_style() -> String {
    "SecondaryBtn".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScPanelSlot {
    pub slot_id: String,
    pub widget_kind: String,
    #[serde(default)]
    pub custom_title: String,
    #[serde(default)]
    pub full_width: bool,
    #[serde(default)]
    pub actions: Vec<ScPanelActionButton>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScTelemetryPanel {
    pub id: String,
    pub title: String,
    pub icon: String,
    #[serde(default = "default_cols_2")]
    pub columns: i32,
    #[serde(default)]
    pub is_default_seed: bool,
    #[serde(default)]
    pub slots: Vec<ScPanelSlot>,
}

fn default_cols_2() -> i32 {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ScTelemetryPanelsFile {
    #[serde(default = "default_schema_2")]
    schema: i32,
    #[serde(default)]
    active_panel_id: String,
    #[serde(default)]
    panels: Vec<ScTelemetryPanel>,
}

fn default_schema_2() -> i32 {
    2
}

pub struct ScTelemetryPanelStore {
    storage_path: PathBuf,
    inner: Mutex<ScTelemetryPanelsFile>,
}

impl ScTelemetryPanelStore {
    pub fn new(override_path: Option<PathBuf>) -> Self {
        let storage_path = override_path.unwrap_or_else(|| {
            crate::security::dpapi::local_app_data_dir()
                .join("VerseBar")
                .join("data")
                .join("sc_telemetry_panels.json")
        });
        let data = Self::load_or_seed(&storage_path);
        Self {
            storage_path,
            inner: Mutex::new(data),
        }
    }

    fn load_or_seed(path: &PathBuf) -> ScTelemetryPanelsFile {
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(mut parsed) =
                serde_json::from_str::<ScTelemetryPanelsFile>(raw.trim_start_matches('\u{feff}'))
            {
                if !parsed.panels.is_empty() {
                    if parsed.schema < 2
                        && !parsed.panels.iter().any(|p| p.id == "default_wyvern_raid")
                    {
                        if let Some(wyv) = Self::seed_defaults()
                            .into_iter()
                            .find(|p| p.id == "default_wyvern_raid")
                        {
                            parsed.panels.push(wyv);
                        }
                        parsed.schema = 2;
                    }
                    if !parsed
                        .panels
                        .iter()
                        .any(|p| p.id == parsed.active_panel_id)
                    {
                        parsed.active_panel_id = parsed.panels[0].id.clone();
                    }
                    return parsed;
                }
            }
        }
        let seeds = Self::seed_defaults();
        let file = ScTelemetryPanelsFile {
            schema: 2,
            active_panel_id: "default_flight_combat".to_string(),
            panels: seeds,
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&file) {
            let _ = fs::write(path, json.as_bytes());
        }
        file
    }

    fn seed_defaults() -> Vec<ScTelemetryPanel> {
        let mk_slot = |id: &str, kind: &str, actions: Vec<ScPanelActionButton>| ScPanelSlot {
            slot_id: id.to_string(),
            widget_kind: kind.to_string(),
            custom_title: String::new(),
            full_width: false,
            actions,
        };
        let mk_act = |id: &str, lbl: &str, act: &str, style: &str| ScPanelActionButton {
            id: id.to_string(),
            label: lbl.to_string(),
            action_name: act.to_string(),
            style: style.to_string(),
            hold_ms: None,
        };

        vec![
            ScTelemetryPanel {
                id: "default_flight_combat".to_string(),
                title: "Flight & Combat".to_string(),
                icon: "✈️".to_string(),
                columns: 2,
                is_default_seed: true,
                slots: vec![
                    mk_slot("fc_1", WIDGET_SHIP_MASTER_MODE, Vec::new()),
                    mk_slot("fc_2", WIDGET_SHIELDS_FACES, Vec::new()),
                    mk_slot("fc_3", WIDGET_FLIGHT_INSTRUMENTS, Vec::new()),
                    mk_slot("fc_4", WIDGET_WEAPONS_CM, Vec::new()),
                    mk_slot(
                        "fc_5",
                        WIDGET_ACTION_PAD,
                        vec![
                            mk_act("a1", "⚡ Flight Ready", "v_flightready", "EmeraldBtn"),
                            mk_act("a2", "🛞 Landing Gear", "v_toggle_landing_system", "SecondaryBtn"),
                            mk_act("a3", "💡 Headlights", "v_lights", "SecondaryBtn"),
                            mk_act("a4", "🔒 Lock Doors", "v_lock_all_doors", "WarnBtn"),
                        ],
                    ),
                ],
            },
            ScTelemetryPanel {
                id: "default_nav_quantum".to_string(),
                title: "Nav & Quantum".to_string(),
                icon: "🌀".to_string(),
                columns: 2,
                is_default_seed: true,
                slots: vec![
                    mk_slot("nq_1", WIDGET_QUANTUM_DRIVE, Vec::new()),
                    mk_slot("nq_2", WIDGET_LOCATION_LAW, Vec::new()),
                    mk_slot("nq_3", WIDGET_TRACKED_CONTRACT, Vec::new()),
                    mk_slot("nq_4", WIDGET_IFCS_SETTINGS, Vec::new()),
                ],
            },
            ScTelemetryPanel {
                id: "default_vitals_eva".to_string(),
                title: "Pilot Vitals & Suit".to_string(),
                icon: "🫀".to_string(),
                columns: 2,
                is_default_seed: true,
                slots: vec![
                    mk_slot("ve_1", WIDGET_ACTOR_VITALS, Vec::new()),
                    mk_slot("ve_2", WIDGET_SUIT_ENVIRONMENT, Vec::new()),
                    mk_slot("ve_3", WIDGET_ECONOMY_WALLET, Vec::new()),
                    mk_slot("ve_4", WIDGET_KILLS_SEEN_MINI, Vec::new()),
                ],
            },
            ScTelemetryPanel {
                id: "default_industrial_power".to_string(),
                title: "Power & Ops".to_string(),
                icon: "⚡".to_string(),
                columns: 2,
                is_default_seed: true,
                slots: vec![
                    mk_slot("ip_1", WIDGET_SUBSYSTEM_POWER, Vec::new()),
                    mk_slot("ip_2", WIDGET_ANNUNCIATORS, Vec::new()),
                    mk_slot("ip_3", WIDGET_PYAM_MINI, Vec::new()),
                    mk_slot("ip_4", WIDGET_TIMERS_MINI, Vec::new()),
                ],
            },
            ScTelemetryPanel {
                id: "default_server_perf".to_string(),
                title: "Server & Perf".to_string(),
                icon: "📈".to_string(),
                columns: 2,
                is_default_seed: true,
                slots: vec![
                    mk_slot("sp_1", WIDGET_SERVER_NETWORK_SHARD, Vec::new()),
                    mk_slot("sp_2", WIDGET_CLIENT_GPU_PERF, Vec::new()),
                    mk_slot("sp_3", WIDGET_TELEMETRY_LINK, Vec::new()),
                ],
            },
            ScTelemetryPanel {
                id: "default_wyvern_raid".to_string(),
                title: "Wyvern Raid".to_string(),
                icon: "🐉".to_string(),
                columns: 1,
                is_default_seed: true,
                slots: vec![
                    mk_slot("wr_1", WIDGET_WYVERN_RAID_BOARD, Vec::new()),
                    mk_slot("wr_2", WIDGET_WYVERN_COMBAT_LOG, Vec::new()),
                ],
            },
        ]
    }

    pub fn active_panel_id(&self) -> String {
        self.inner
            .lock()
            .map(|g| g.active_panel_id.clone())
            .unwrap_or_else(|_| "default_flight_combat".to_string())
    }

    pub fn set_active_panel(&self, id: &str) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        if g.panels.iter().any(|p| p.id == id) {
            g.active_panel_id = id.to_string();
            self.save_locked(&g);
            return true;
        }
        false
    }

    pub fn get_panels(&self) -> Vec<ScTelemetryPanel> {
        self.inner
            .lock()
            .map(|g| g.panels.clone())
            .unwrap_or_default()
    }

    pub fn get_active_panel(&self) -> ScTelemetryPanel {
        let Ok(g) = self.inner.lock() else {
            return Self::seed_defaults().into_iter().next().unwrap();
        };
        g.panels
            .iter()
            .find(|p| p.id == g.active_panel_id)
            .cloned()
            .unwrap_or_else(|| g.panels[0].clone())
    }

    pub fn create_panel(
        &self,
        title: &str,
        icon: &str,
        columns: i32,
        initial_widgets: &[&str],
    ) -> ScTelemetryPanel {
        let id = format!("panel_{}", random_hex_8());
        let slots: Vec<ScPanelSlot> = initial_widgets
            .iter()
            .enumerate()
            .map(|(idx, &w)| ScPanelSlot {
                slot_id: format!("slot_{}_{}", idx + 1, random_hex_8()),
                widget_kind: w.to_string(),
                custom_title: String::new(),
                full_width: false,
                actions: Vec::new(),
            })
            .collect();

        let panel = ScTelemetryPanel {
            id: id.clone(),
            title: if title.trim().is_empty() {
                "Custom MFD".to_string()
            } else {
                title.trim().to_string()
            },
            icon: if icon.trim().is_empty() {
                "📡".to_string()
            } else {
                icon.trim().to_string()
            },
            columns: columns.clamp(1, 3),
            is_default_seed: false,
            slots,
        };

        if let Ok(mut g) = self.inner.lock() {
            g.panels.push(panel.clone());
            g.active_panel_id = id;
            self.save_locked(&g);
        }
        panel
    }

    pub fn swap_widget_in_slot(&self, panel_id: &str, slot_id: &str, new_widget_kind: &str) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let Some(panel) = g.panels.iter_mut().find(|p| p.id == panel_id) else {
            return false;
        };
        let Some(slot) = panel.slots.iter_mut().find(|s| s.slot_id == slot_id) else {
            return false;
        };
        slot.widget_kind = new_widget_kind.to_string();
        self.save_locked(&g);
        true
    }

    pub fn add_or_swap_action_button(
        &self,
        panel_id: &str,
        slot_id: &str,
        action_name: &str,
        label: &str,
        style: &str,
        hold_ms: Option<i32>,
    ) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let Some(panel) = g.panels.iter_mut().find(|p| p.id == panel_id) else {
            return false;
        };
        let Some(slot) = panel.slots.iter_mut().find(|s| s.slot_id == slot_id) else {
            return false;
        };
        if let Some(existing) = slot
            .actions
            .iter_mut()
            .find(|a| a.action_name == action_name)
        {
            existing.label = label.to_string();
            existing.style = style.to_string();
            existing.hold_ms = hold_ms;
        } else {
            slot.actions.push(ScPanelActionButton {
                id: format!("act_{}", random_hex_8()),
                label: label.to_string(),
                action_name: action_name.to_string(),
                style: style.to_string(),
                hold_ms,
            });
        }
        self.save_locked(&g);
        true
    }

    /// Deletes a user-created custom panel (default seeds are protected). Returns true on success.
    pub fn delete_panel(&self, panel_id: &str) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let before = g.panels.len();
        g.panels.retain(|p| !(p.id == panel_id && !p.is_default_seed));
        if g.panels.len() == before || g.panels.is_empty() {
            return false;
        }
        if g.active_panel_id == panel_id {
            g.active_panel_id = g.panels[0].id.clone();
        }
        self.save_locked(&g);
        true
    }

    pub fn reset_to_default_panels(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.schema = 2;
            g.panels = Self::seed_defaults();
            g.active_panel_id = "default_flight_combat".to_string();
            self.save_locked(&g);
        }
    }

    fn save_locked(&self, g: &ScTelemetryPanelsFile) {
        if let Some(parent) = self.storage_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(g) {
            let _ = fs::write(&self.storage_path, json.as_bytes());
        }
    }
}

// =============================================================================
// 2. Modular In-Game Floating HUD Boxes (`ScHudPanelStore`)
// =============================================================================

pub const HUD_CONTACTS_SEEN: &str = "contacts_seen";
pub const HUD_KILL_FEED: &str = "kill_feed";
pub const HUD_DELPHI_REP: &str = "delphi_rep";
pub const HUD_SHIP_SHIELDS: &str = "ship_shields";
pub const HUD_SHIELDS_ONLY: &str = "shields_only";
pub const HUD_FLIGHT_QUANTUM: &str = "flight_quantum";
pub const HUD_QUANTUM_ONLY: &str = "quantum_only";
pub const HUD_ADVANCED_FLIGHT: &str = "advanced_flight";
pub const HUD_WEAPONS_CM: &str = "weapons_cm";
pub const HUD_ANNUNCIATORS: &str = "annunciators";
pub const HUD_SERVER_LOCATION: &str = "server_location";
pub const HUD_SERVER_PERF: &str = "server_perf";
pub const HUD_LOCATION_LAW: &str = "location_law";
pub const HUD_ACTOR_VITALS: &str = "actor_vitals";
pub const HUD_SUBSYSTEM_POWER: &str = "subsystem_power";
pub const HUD_CONTRACT_OPS: &str = "contract_ops";
pub const HUD_WALLET_KD: &str = "wallet_kd";
pub const HUD_PYAM_HANGAR: &str = "pyam_hangar";
pub const HUD_ACTIVE_TIMERS: &str = "active_timers";
pub const HUD_WYVERN_RAID: &str = "wyvern_raid";
pub const HUD_WYVERN_NOTIFS: &str = "wyvern_notifs";
pub const WYVERN_PILOT_PREFIX: &str = "wyvern_pilot:";
pub const WYVERN_DIV_PREFIX: &str = "wyvern_div:";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdvancedHudConfig {
    #[serde(default = "default_wing_gap")]
    pub wing_gap_px: f64,
    #[serde(default = "default_wing_width")]
    pub wing_width_px: f64,
    #[serde(default = "default_true_b")]
    pub show_heading_tape: bool,
    #[serde(default = "default_true_b")]
    pub show_flight_bars: bool,
    #[serde(default = "default_true_b")]
    pub show_ifcs_pills: bool,
    #[serde(default = "default_true_b")]
    pub show_shields_hull: bool,
    #[serde(default = "default_true_b")]
    pub show_weapons_cm: bool,
    #[serde(default = "default_true_b")]
    pub show_ship_state: bool,
    #[serde(default = "default_true_b")]
    pub show_annunciators: bool,
    #[serde(default = "default_true_b")]
    pub show_quantum: bool,
}

fn default_wing_gap() -> f64 {
    520.0
}
fn default_wing_width() -> f64 {
    248.0
}

impl Default for AdvancedHudConfig {
    fn default() -> Self {
        Self {
            wing_gap_px: default_wing_gap(),
            wing_width_px: default_wing_width(),
            show_heading_tape: true,
            show_flight_bars: true,
            show_ifcs_pills: true,
            show_shields_hull: true,
            show_weapons_cm: true,
            show_ship_state: true,
            show_annunciators: true,
            show_quantum: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScHudPanelBox {
    pub id: String,
    pub title: String,
    #[serde(default = "default_true_b")]
    pub enabled: bool,
    #[serde(default)]
    pub widgets: Vec<String>,
    #[serde(default = "default_anchor")]
    pub anchor: String,
    #[serde(default)]
    pub offset_x: f64,
    #[serde(default)]
    pub offset_y: f64,
    #[serde(default = "default_hud_width")]
    pub width: f64,
    #[serde(default = "default_hud_opacity")]
    pub opacity: f64,
    #[serde(default = "default_true_b")]
    pub auto_hide_when_idle: bool,
    #[serde(default = "default_accent")]
    pub accent_hex: String,
    #[serde(default)]
    pub is_default_seed: bool,
    #[serde(default)]
    pub advanced_hud: AdvancedHudConfig,
}

fn default_true_b() -> bool {
    true
}
fn default_anchor() -> String {
    "top-right".to_string()
}
fn default_hud_width() -> f64 {
    350.0
}
fn default_hud_opacity() -> f64 {
    0.94
}
fn default_accent() -> String {
    "#38BDF8".to_string()
}

impl ScHudPanelBox {
    pub fn primary_widget(&self) -> &str {
        self.widgets
            .first()
            .map(String::as_str)
            .unwrap_or(HUD_CONTACTS_SEEN)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ScHudPanelsFile {
    #[serde(default = "default_schema_2")]
    schema: i32,
    #[serde(default)]
    panels: Vec<ScHudPanelBox>,
}

pub struct ScHudPanelStore {
    storage_path: PathBuf,
    inner: Mutex<ScHudPanelsFile>,
}

impl ScHudPanelStore {
    pub fn new(override_path: Option<PathBuf>) -> Self {
        let storage_path = override_path.unwrap_or_else(|| {
            crate::security::dpapi::local_app_data_dir()
                .join("VerseBar")
                .join("data")
                .join("sc_hud_panels.json")
        });
        let data = Self::load_or_seed(&storage_path);
        Self {
            storage_path,
            inner: Mutex::new(data),
        }
    }

    fn load_or_seed(path: &PathBuf) -> ScHudPanelsFile {
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(mut parsed) =
                serde_json::from_str::<ScHudPanelsFile>(raw.trim_start_matches('\u{feff}'))
            {
                if !parsed.panels.is_empty() {
                    let mut migrated = false;
                    if parsed.schema < 2 {
                        let seeds = Self::seed_defaults();
                        for wyv_widget in [HUD_WYVERN_RAID, HUD_WYVERN_NOTIFS] {
                            if !parsed
                                .panels
                                .iter()
                                .any(|p| p.widgets.iter().any(|w| w == wyv_widget))
                            {
                                if let Some(seed_box) =
                                    seeds.iter().find(|s| s.primary_widget() == wyv_widget)
                                {
                                    parsed.panels.push(seed_box.clone());
                                }
                            }
                        }
                        parsed.schema = 2;
                        migrated = true;
                    }
                    if parsed.schema < 3 {
                        let seeds = Self::seed_defaults();
                        if !parsed
                            .panels
                            .iter()
                            .any(|p| p.widgets.iter().any(|w| w == HUD_ADVANCED_FLIGHT))
                        {
                            if let Some(seed_box) =
                                seeds.iter().find(|s| s.primary_widget() == HUD_ADVANCED_FLIGHT)
                            {
                                parsed.panels.push(seed_box.clone());
                            }
                        }
                        parsed.schema = 3;
                        migrated = true;
                    }
                    if migrated {
                        if let Ok(json) = serde_json::to_string_pretty(&parsed) {
                            let _ = fs::write(path, json.as_bytes());
                        }
                    }
                    return parsed;
                }
            }
        }
        let file = ScHudPanelsFile {
            schema: 3,
            panels: Self::seed_defaults(),
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&file) {
            let _ = fs::write(path, json.as_bytes());
        }
        file
    }

    pub fn seed_defaults() -> Vec<ScHudPanelBox> {
        let mk = |id: &str,
                  title: &str,
                  enabled: bool,
                  widget: &str,
                  anchor: &str,
                  ox: f64,
                  oy: f64,
                  w: f64,
                  op: f64,
                  accent: &str| ScHudPanelBox {
            id: id.to_string(),
            title: title.to_string(),
            enabled,
            widgets: vec![widget.to_string()],
            anchor: anchor.to_string(),
            offset_x: ox,
            offset_y: oy,
            width: w,
            opacity: op,
            auto_hide_when_idle: true,
            accent_hex: accent.to_string(),
            is_default_seed: true,
            advanced_hud: AdvancedHudConfig::default(),
        };

        vec![
            mk("hud_default_contacts", "Contacts & Ship Tags", true, HUD_CONTACTS_SEEN, "top-right", 14.0, 42.0, 370.0, 0.94, "#38BDF8"),
            mk("hud_default_kills", "Combat Kill Feed", true, HUD_KILL_FEED, "top-right", 14.0, 236.0, 370.0, 0.94, "#06B6D4"),
            mk("hud_default_delphi", "Delphi Rep Caliper", true, HUD_DELPHI_REP, "top-right", 14.0, 430.0, 370.0, 0.94, "#22D3EE"),
            mk("hud_default_ship_shields", "Ship, Hull & Shields", true, HUD_SHIP_SHIELDS, "top-left", 14.0, 42.0, 325.0, 0.94, "#10B981"),
            mk("hud_default_flight_qt", "Flight, Fuel & Quantum", true, HUD_FLIGHT_QUANTUM, "top-left", 14.0, 224.0, 325.0, 0.94, "#06B6D4"),
            mk("hud_default_server_loc", "Server FPS & Location", true, HUD_SERVER_LOCATION, "top-left", 14.0, 398.0, 325.0, 0.94, "#34D399"),
            mk("hud_default_vitals", "Pilot Vitals & Suit", false, HUD_ACTOR_VITALS, "bottom-left", 14.0, 22.0, 315.0, 0.94, "#10B981"),
            mk("hud_default_contract", "Tracked Contract", false, HUD_CONTRACT_OPS, "bottom-right", 14.0, 22.0, 340.0, 0.94, "#67E8F9"),
            mk("hud_default_wyvern_raid", "Wyvern Raid Chips", true, HUD_WYVERN_RAID, "top-left", 352.0, 42.0, 280.0, 0.95, "#EF4444"),
            mk("hud_default_wyvern_notifs", "Wyvern Combat Notifs", true, HUD_WYVERN_NOTIFS, "top-right", 396.0, 42.0, 300.0, 0.96, "#F59E0B"),
            mk("hud_default_advanced_flight", "Advanced Flight HUD", true, HUD_ADVANCED_FLIGHT, "center", 0.0, 20.0, 248.0, 0.68, "#22D3EE"),
        ]
    }

    pub fn get_panels(&self) -> Vec<ScHudPanelBox> {
        self.inner
            .lock()
            .map(|g| g.panels.clone())
            .unwrap_or_default()
    }

    pub fn get_panel(&self, id: &str) -> Option<ScHudPanelBox> {
        self.inner
            .lock()
            .ok()
            .and_then(|g| g.panels.iter().find(|p| p.id == id).cloned())
    }

    pub fn create_panel(&self, primary_widget: &str, title: &str) -> ScHudPanelBox {
        let panel = ScHudPanelBox {
            id: format!("hud_{}", random_hex_8()),
            title: if title.trim().is_empty() {
                "Custom HUD Box".to_string()
            } else {
                title.trim().to_string()
            },
            enabled: true,
            widgets: vec![primary_widget.to_string()],
            anchor: "top-left".to_string(),
            offset_x: 60.0,
            offset_y: 80.0,
            width: 340.0,
            opacity: 0.94,
            auto_hide_when_idle: true,
            accent_hex: "#22D3EE".to_string(),
            is_default_seed: false,
            advanced_hud: AdvancedHudConfig::default(),
        };
        if let Ok(mut g) = self.inner.lock() {
            g.panels.push(panel.clone());
            self.save_locked(&g);
        }
        panel
    }

    pub fn set_panel_enabled(&self, id: &str, enabled: bool) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let Some(p) = g.panels.iter_mut().find(|p| p.id == id) else {
            return false;
        };
        p.enabled = enabled;
        self.save_locked(&g);
        true
    }

    pub fn delete_panel(&self, id: &str) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let before = g.panels.len();
        g.panels.retain(|p| p.id != id);
        if g.panels.len() != before {
            self.save_locked(&g);
            return true;
        }
        false
    }

    pub fn update_panel_position_and_size(
        &self,
        id: &str,
        anchor: &str,
        offset_x: f64,
        offset_y: f64,
        width: Option<f64>,
    ) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let Some(p) = g.panels.iter_mut().find(|p| p.id == id) else {
            return false;
        };
        let valid_anchor = match anchor {
            "top-left" | "top-center" | "top-right" | "bottom-left" | "bottom-center"
            | "bottom-right" | "center" => anchor,
            _ => "top-right",
        };
        p.anchor = valid_anchor.to_string();
        if valid_anchor == "center" || valid_anchor.ends_with("center") {
            p.offset_x = offset_x;
            p.offset_y = if valid_anchor == "center" {
                offset_y
            } else {
                offset_y.max(0.0)
            };
        } else {
            p.offset_x = offset_x.max(0.0);
            p.offset_y = offset_y.max(0.0);
        }
        if let Some(w) = width {
            p.width = w.clamp(180.0, 960.0);
        }
        self.save_locked(&g);
        true
    }

    pub fn update_advanced_hud_config(&self, id: &str, mut cfg: AdvancedHudConfig) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let Some(p) = g.panels.iter_mut().find(|p| p.id == id) else {
            return false;
        };
        cfg.wing_gap_px = cfg.wing_gap_px.clamp(240.0, 1400.0);
        cfg.wing_width_px = cfg.wing_width_px.clamp(180.0, 340.0);
        p.advanced_hud = cfg;
        self.save_locked(&g);
        true
    }

    pub fn update_panel_opacity(&self, id: &str, opacity: f64) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let Some(p) = g.panels.iter_mut().find(|p| p.id == id) else {
            return false;
        };
        p.opacity = opacity.clamp(0.30, 1.0);
        self.save_locked(&g);
        true
    }

    pub fn update_panel_auto_hide(&self, id: &str, auto_hide_when_idle: bool) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let Some(p) = g.panels.iter_mut().find(|p| p.id == id) else {
            return false;
        };
        p.auto_hide_when_idle = auto_hide_when_idle;
        self.save_locked(&g);
        true
    }

    pub fn swap_panel_widget(
        &self,
        id: &str,
        new_widget: &str,
        slot_index: usize,
        update_title_to_match: bool,
    ) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let Some(p) = g.panels.iter_mut().find(|p| p.id == id) else {
            return false;
        };
        if p.widgets.is_empty() {
            p.widgets.push(new_widget.to_string());
        } else if slot_index < p.widgets.len() {
            p.widgets[slot_index] = new_widget.to_string();
        } else {
            return false;
        }
        if update_title_to_match {
            p.title = new_widget.replace('_', " ");
        }
        self.save_locked(&g);
        true
    }

    pub fn add_stacked_widget_to_panel(&self, id: &str, widget: &str) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let Some(p) = g.panels.iter_mut().find(|p| p.id == id) else {
            return false;
        };
        if p.widgets.len() >= 4 {
            return false;
        }
        p.widgets.push(widget.to_string());
        self.save_locked(&g);
        true
    }

    pub fn find_pilot_chip_panel(&self, handle: &str) -> Option<ScHudPanelBox> {
        let clean = clean_pilot_handle(handle);
        if clean.is_empty() {
            return None;
        }
        let target = format!("{}{}", WYVERN_PILOT_PREFIX, clean).to_ascii_lowercase();
        self.inner.lock().ok().and_then(|g| {
            g.panels
                .iter()
                .find(|p| p.primary_widget().to_ascii_lowercase() == target)
                .cloned()
        })
    }

    pub fn get_pinned_pilot_handles(&self) -> Vec<String> {
        let Ok(g) = self.inner.lock() else {
            return Vec::new();
        };
        g.panels
            .iter()
            .filter_map(|p| {
                let w = p.primary_widget();
                w.strip_prefix(WYVERN_PILOT_PREFIX).map(String::from)
            })
            .collect()
    }

    pub fn create_or_enable_pilot_chip_panel(
        &self,
        raw_handle: &str,
        auto_hide_when_idle: bool,
    ) -> (ScHudPanelBox, bool) {
        let clean = clean_pilot_handle(raw_handle);
        let target_lower = format!("{}{}", WYVERN_PILOT_PREFIX, clean).to_ascii_lowercase();

        if let Ok(mut g) = self.inner.lock() {
            if let Some(existing) = g
                .panels
                .iter_mut()
                .find(|p| p.primary_widget().to_ascii_lowercase() == target_lower)
            {
                existing.enabled = true;
                let cloned = existing.clone();
                self.save_locked(&g);
                return (cloned, false);
            }

            let created = ScHudPanelBox {
                id: format!("hud_pilot_{}", random_hex_8()),
                title: format!("🐉 {}", clean),
                enabled: true,
                widgets: vec![format!("{}{}", WYVERN_PILOT_PREFIX, clean)],
                anchor: "top-left".to_string(),
                offset_x: 352.0,
                offset_y: 120.0,
                width: 280.0,
                opacity: 0.95,
                auto_hide_when_idle,
                accent_hex: "#EF4444".to_string(),
                is_default_seed: false,
                advanced_hud: AdvancedHudConfig::default(),
            };
            g.panels.push(created.clone());
            self.save_locked(&g);
            return (created, true);
        }

        unreachable!()
    }

    pub fn bind_panel_to_pilot(&self, panel_id: &str, new_handle: &str, update_title: bool) -> bool {
        let clean = clean_pilot_handle(new_handle);
        if clean.is_empty() {
            return false;
        }
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let Some(p) = g.panels.iter_mut().find(|p| p.id == panel_id) else {
            return false;
        };
        let w = format!("{}{}", WYVERN_PILOT_PREFIX, clean);
        if p.widgets.is_empty() {
            p.widgets.push(w);
        } else {
            p.widgets[0] = w;
        }
        if update_title {
            p.title = format!("🐉 {}", clean);
        }
        self.save_locked(&g);
        true
    }

    pub fn reset_to_defaults(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.schema = 3;
            g.panels = Self::seed_defaults();
            self.save_locked(&g);
        }
    }

    fn save_locked(&self, g: &ScHudPanelsFile) {
        if let Some(parent) = self.storage_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(g) {
            let _ = fs::write(&self.storage_path, json.as_bytes());
        }
    }
}

fn clean_pilot_handle(raw: &str) -> String {
    raw.trim().trim_start_matches('@').trim().to_string()
}

fn random_hex_8() -> String {
    let mut b = [0u8; 4];
    OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_2_migrates_to_3_with_enabled_advanced_flight_hud() {
        let tmp = std::env::temp_dir().join(format!("aegis_hud_mig_{}.json", random_hex_8()));
        let legacy = serde_json::json!({
            "schema": 2,
            "panels": [
                {
                    "id": "hud_default_contacts",
                    "title": "Contacts & Ship Tags",
                    "enabled": true,
                    "widgets": ["contacts_seen"],
                    "anchor": "top-right",
                    "offset_x": 14.0,
                    "offset_y": 42.0,
                    "width": 370.0,
                    "opacity": 0.94,
                    "auto_hide_when_idle": true,
                    "accent_hex": "#38BDF8",
                    "is_default_seed": true
                }
            ]
        });
        fs::write(&tmp, serde_json::to_string_pretty(&legacy).unwrap()).unwrap();

        let store = ScHudPanelStore::new(Some(tmp.clone()));
        let panels = store.get_panels();
        let adv = panels
            .iter()
            .find(|p| p.primary_widget() == HUD_ADVANCED_FLIGHT)
            .expect("advanced_flight should be migrated");
        assert!(adv.enabled);
        assert_eq!(adv.anchor, "center");
        assert!(adv.advanced_hud.show_heading_tape);
        assert!(adv.advanced_hud.show_ifcs_pills);

        assert!(store.update_panel_position_and_size(&adv.id, "center", -12.0, 24.0, Some(240.0)));
        let updated = store.get_panel(&adv.id).unwrap();
        assert_eq!(updated.offset_x, -12.0);
        assert_eq!(updated.offset_y, 24.0);
        assert_eq!(updated.width, 240.0);

        assert!(updated.auto_hide_when_idle);
        assert!(store.update_panel_auto_hide(&adv.id, false));
        assert!(!store.get_panel(&adv.id).unwrap().auto_hide_when_idle);
        assert!(store.update_panel_auto_hide(&adv.id, true));
        assert!(store.get_panel(&adv.id).unwrap().auto_hide_when_idle);

        let _ = fs::remove_file(&tmp);
    }
}
