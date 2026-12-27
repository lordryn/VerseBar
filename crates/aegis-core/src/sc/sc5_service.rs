//! Star Citizen 5.0 Live gRPC (`h2c` `:2942`) Telemetry Client, Frame Normalizer,
//! Contract Revision Latch, and Allowlisted Game Action Dispatcher (`Sc5TelemetryService`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aegis_proto::{
    decode_list_triggerable_actions_response, decode_stream_response,
    decode_trigger_game_action_response, encode_trigger_game_action_request,
    try_extract_grpc_frame, wrap_grpc_frame, RawActorContract, RawTelemetryStreamResponse,
    RawVehiclePowerState, RawWeaponItem, SERVICE_PATH_PREFIX,
};
use bytes::{Bytes, BytesMut};
use chrono::{DateTime, Utc};
use http::{HeaderMap, Request};
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio::sync::watch;

use super::sc5_auth::{Sc5PassphraseRotator, Sc5TelemetryAuth, STATE_IDLE};
use super::ship_catalog::ShipCatalog;

const EMBEDDED_TRIGGERABLE_ACTIONS_JSON: &str =
    include_str!("../../data/triggerable_actions_5_0.json");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sc5TriggerableActionInfo {
    pub action_name: String,
    pub category: String,
    pub holdable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sc5ActionDispatchResult {
    pub ok: bool,
    pub status_name: String,
    pub message: String,
    pub action_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sc5ContractInfo {
    pub revision: u32,
    pub contract_id: String,
    pub title: String,
    pub giver_name: String,
    pub current_objective: String,
    pub objectives_completed: u32,
    pub objectives_total: u32,
    pub ends_at_unix_ms: Option<i64>,
    pub pending_details: bool,
}

#[derive(Default)]
pub struct Sc5ContractStateLatch {
    inner: Mutex<(u32, Option<Sc5ContractInfo>)>,
}

impl Sc5ContractStateLatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.0 = 0;
            g.1 = None;
        }
    }

    pub fn absorb(&self, raw: Option<&RawActorContract>) -> Option<Sc5ContractInfo> {
        let mut g = self.inner.lock().ok()?;
        let Some(raw) = raw else {
            g.0 = 0;
            g.1 = None;
            return None;
        };
        if raw.revision == 0 {
            g.0 = 0;
            g.1 = None;
            return None;
        }

        if let Some(ref d) = raw.details {
            g.0 = raw.revision;
            let info = Sc5ContractInfo {
                revision: raw.revision,
                contract_id: d.contract_id.clone(),
                title: d.title.clone(),
                giver_name: d.giver_name.clone(),
                current_objective: d.current_objective_text.clone().unwrap_or_default(),
                objectives_completed: d.objectives_completed,
                objectives_total: d.objectives_total,
                ends_at_unix_ms: d.ends_at_unix_ms,
                pending_details: false,
            };
            g.1 = Some(info.clone());
            return Some(info);
        }

        match g.1 {
            None => Some(Sc5ContractInfo {
                revision: raw.revision,
                pending_details: true,
                ..Default::default()
            }),
            Some(ref latched) => Some(Sc5ContractInfo {
                revision: raw.revision,
                contract_id: latched.contract_id.clone(),
                title: latched.title.clone(),
                giver_name: latched.giver_name.clone(),
                current_objective: latched.current_objective.clone(),
                objectives_completed: latched.objectives_completed,
                objectives_total: latched.objectives_total,
                ends_at_unix_ms: latched.ends_at_unix_ms,
                pending_details: g.0 != raw.revision,
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sc5LiveTelemetryFrame {
    pub captured_utc: DateTime<Utc>,
    pub is_connected: bool,
    pub auth_state: String,
    pub status_text: String,
    pub sequence: u64,
    pub game_state: String,
    pub menu_open: bool,
    pub game_mode: String,
    pub client_fps: f64,
    pub gpu_ms: Option<f64>,
    pub vram_used_mb: Option<u32>,
    pub vram_budget_mb: Option<u32>,
    pub ping_ms: Option<f64>,
    pub server_fps: Option<f64>,
    pub shard_id: String,
    pub shard_name: String,

    pub has_actor: bool,
    pub player_name: String,
    pub locomotion: String,
    pub crew_role: String,
    pub seat_name: String,
    pub operator_mode: String,
    pub uec_balance: Option<i64>,
    pub crime_stat: u32,
    pub armistice_zone: bool,
    pub jurisdiction: String,
    pub system_name: String,
    pub local_location: String,
    pub location_breadcrumbs: Vec<String>,
    pub actor_health_pct: Option<f64>,
    pub actor_oxygen_pct: Option<f64>,
    pub actor_hunger_pct: Option<f64>,
    pub actor_thirst_pct: Option<f64>,
    pub actor_body_temp_c: Option<f64>,
    pub heart_rate_bpm: f64,
    pub external_temp_c: Option<f64>,
    pub radiation_rate: Option<f64>,
    pub breathable_atmosphere: bool,
    pub tracked_contract: Option<Sc5ContractInfo>,

    pub has_vehicle: bool,
    pub vehicle_name: String,
    pub vehicle_class_name: String,
    pub vehicle_manufacturer: String,
    pub vehicle_type: String,
    pub lights_enabled: bool,
    pub door_open_state: String,
    pub door_lock_state: String,
    pub master_mode: String,
    pub master_mode_spooled: bool,
    pub hull_pct: Option<f64>,
    pub shield_overall_pct: Option<f64>,
    pub shield_faces_pct: Vec<f64>,
    pub is_landed: bool,
    pub gear_state: String,
    pub vtol_state: String,
    pub speed_mps: f64,
    pub speed_kmh: f64,
    #[serde(default)]
    pub accel_mps2: f64,
    pub hydrogen_fuel_pct: Option<f64>,
    pub quantum_fuel_pct: Option<f64>,
    pub g_current: Option<f64>,
    pub g_max: Option<f64>,
    pub boost_engaged: bool,
    pub boost_reserves_pct: Option<f64>,
    pub boost_critical: bool,
    pub altitude_meters: Option<f64>,
    pub radar_altitude_meters: Option<f64>,
    pub vertical_speed_mps: f64,
    pub atmospheric_density: f64,
    pub heading_deg: Option<f64>,
    pub coupled: Option<bool>,
    pub esp: Option<bool>,
    pub g_safe: Option<bool>,
    pub cruise_mode: Option<bool>,
    pub speed_limiter: Option<bool>,
    pub proximity_assist: Option<bool>,
    pub transformation_state: String,
    pub gravity_comp: Option<bool>,
    pub stability: Option<bool>,
    pub ifcs_core: Option<bool>,
    pub light_amplification: bool,
    pub boost_output: f64,
    pub annunciators: HashMap<String, String>,
    pub power: RawVehiclePowerState,
    pub quantum_state: String,
    pub quantum_spool_pct: f64,
    pub quantum_calibration_pct: f64,
    pub quantum_destination: String,
    pub quantum_eta_seconds: Option<f64>,
    pub quantum_remaining_meters: Option<f64>,

    pub has_weapons: bool,
    pub staggered_fire: bool,
    pub use_lag_pips: bool,
    pub gimbals_locked: bool,
    pub weapons: Vec<RawWeaponItem>,
    pub decoy_count: i32,
    pub noise_count: i32,
    pub event_names: Vec<String>,
}

impl Sc5LiveTelemetryFrame {
    /// Returns `true` when the player is actively seated in a vehicle pilot seat.
    #[allow(dead_code)]
    pub fn is_in_pilot_seat(&self) -> bool {
        if !self.is_connected || !self.has_vehicle {
            return false;
        }
        if self.crew_role == "PILOT" {
            return true;
        }
        if self.crew_role == "GUNNER" || self.crew_role == "CREW" {
            return false;
        }
        // Fallback when SC5 omits crew_role: seated in a pilot seat (excluding copilot).
        if self.locomotion == "SEATED" {
            let seat = self.seat_name.to_ascii_lowercase();
            return seat.contains("pilot")
                && !seat.contains("copilot")
                && !seat.contains("co-pilot")
                && !seat.contains("co_pilot");
        }
        false
    }

    /// Returns `true` when the player is seated in a vehicle pilot or turret/gunner seat.
    pub fn is_in_pilot_or_turret_seat(&self) -> bool {
        if !self.is_connected || !self.has_vehicle {
            return false;
        }
        if matches!(self.crew_role.as_str(), "PILOT" | "GUNNER") {
            return true;
        }
        if self.operator_mode == "TURRET" {
            return true;
        }
        if self.crew_role == "CREW" {
            let seat = self.seat_name.to_ascii_lowercase();
            return seat.contains("turret") || seat.contains("gunner");
        }
        if self.locomotion == "SEATED" {
            let seat = self.seat_name.to_ascii_lowercase();
            let is_pilot = seat.contains("pilot")
                && !seat.contains("copilot")
                && !seat.contains("co-pilot")
                && !seat.contains("co_pilot");
            let is_turret = seat.contains("turret") || seat.contains("gunner");
            return is_pilot || is_turret;
        }
        false
    }
}

impl Default for Sc5LiveTelemetryFrame {
    fn default() -> Self {
        Self {
            captured_utc: Utc::now(),
            is_connected: false,
            auth_state: STATE_IDLE.to_string(),
            status_text: "Standby (:2942)".to_string(),
            sequence: 0,
            game_state: "UNSPECIFIED".to_string(),
            menu_open: false,
            game_mode: String::new(),
            client_fps: 0.0,
            gpu_ms: None,
            vram_used_mb: None,
            vram_budget_mb: None,
            ping_ms: None,
            server_fps: None,
            shard_id: String::new(),
            shard_name: String::new(),
            has_actor: false,
            player_name: String::new(),
            locomotion: "—".to_string(),
            crew_role: "—".to_string(),
            seat_name: String::new(),
            operator_mode: String::new(),
            uec_balance: None,
            crime_stat: 0,
            armistice_zone: false,
            jurisdiction: String::new(),
            system_name: String::new(),
            local_location: String::new(),
            location_breadcrumbs: Vec::new(),
            actor_health_pct: None,
            actor_oxygen_pct: None,
            actor_hunger_pct: None,
            actor_thirst_pct: None,
            actor_body_temp_c: None,
            heart_rate_bpm: 0.0,
            external_temp_c: None,
            radiation_rate: None,
            breathable_atmosphere: true,
            tracked_contract: None,
            has_vehicle: false,
            vehicle_name: String::new(),
            vehicle_class_name: String::new(),
            vehicle_manufacturer: String::new(),
            vehicle_type: String::new(),
            lights_enabled: false,
            door_open_state: "—".to_string(),
            door_lock_state: "—".to_string(),
            master_mode: "—".to_string(),
            master_mode_spooled: false,
            hull_pct: None,
            shield_overall_pct: None,
            shield_faces_pct: Vec::new(),
            is_landed: false,
            gear_state: "—".to_string(),
            vtol_state: "—".to_string(),
            speed_mps: 0.0,
            speed_kmh: 0.0,
            accel_mps2: 0.0,
            hydrogen_fuel_pct: None,
            quantum_fuel_pct: None,
            g_current: None,
            g_max: None,
            boost_engaged: false,
            boost_reserves_pct: None,
            boost_critical: false,
            altitude_meters: None,
            radar_altitude_meters: None,
            vertical_speed_mps: 0.0,
            atmospheric_density: 0.0,
            heading_deg: None,
            coupled: None,
            esp: None,
            g_safe: None,
            cruise_mode: None,
            speed_limiter: None,
            proximity_assist: None,
            transformation_state: "—".to_string(),
            gravity_comp: None,
            stability: None,
            ifcs_core: None,
            light_amplification: false,
            boost_output: 0.0,
            annunciators: HashMap::new(),
            power: RawVehiclePowerState::default(),
            quantum_state: "—".to_string(),
            quantum_spool_pct: 0.0,
            quantum_calibration_pct: 0.0,
            quantum_destination: String::new(),
            quantum_eta_seconds: None,
            quantum_remaining_meters: None,
            has_weapons: false,
            staggered_fire: false,
            use_lag_pips: false,
            gimbals_locked: false,
            weapons: Vec::new(),
            decoy_count: 0,
            noise_count: 0,
            event_names: Vec::new(),
        }
    }
}

impl Sc5LiveTelemetryFrame {
    pub fn format_duration(seconds: Option<f64>) -> String {
        let Some(sec) = seconds else {
            return "—".to_string();
        };
        if !sec.is_finite() || sec <= 0.0 {
            return "—".to_string();
        }
        let s = sec.round() as u64;
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

#[derive(Debug, Clone)]
pub struct Sc5ConnectionConfig {
    pub enabled: bool,
    pub port: u16,
    pub preferred_channel: String,
    pub manual_passphrase: String,
    pub ui_emit_hz: f64,
    pub actions_enabled: bool,
}

impl Default for Sc5ConnectionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            port: 2942,
            preferred_channel: "AUTO".to_string(),
            manual_passphrase: String::new(),
            ui_emit_hz: 5.0,
            actions_enabled: false,
        }
    }
}

pub struct Sc5TelemetryService {
    config_provider: Arc<dyn Fn() -> Sc5ConnectionConfig + Send + Sync>,
    allowlist: Mutex<HashMap<String, Sc5TriggerableActionInfo>>,
    debounce: Mutex<HashMap<String, Instant>>,
    active_passphrase: Mutex<String>,
    frame_tx: watch::Sender<Arc<Sc5LiveTelemetryFrame>>,
    frame_rx: watch::Receiver<Arc<Sc5LiveTelemetryFrame>>,
    running: Arc<AtomicBool>,
}

impl Sc5TelemetryService {
    pub fn new<F>(config_provider: F) -> Arc<Self>
    where
        F: Fn() -> Sc5ConnectionConfig + Send + Sync + 'static,
    {
        let mut map = HashMap::new();
        if let Ok(parsed) =
            serde_json::from_str::<Vec<Sc5TriggerableActionInfo>>(EMBEDDED_TRIGGERABLE_ACTIONS_JSON)
        {
            for item in parsed {
                map.insert(item.action_name.clone(), item);
            }
        }
        let initial = Arc::new(Sc5LiveTelemetryFrame::default());
        let (frame_tx, frame_rx) = watch::channel(initial);

        Arc::new(Self {
            config_provider: Arc::new(config_provider),
            allowlist: Mutex::new(map),
            debounce: Mutex::new(HashMap::new()),
            active_passphrase: Mutex::new(String::new()),
            frame_tx,
            frame_rx,
            running: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn subscribe_frames(&self) -> watch::Receiver<Arc<Sc5LiveTelemetryFrame>> {
        self.frame_rx.clone()
    }

    pub fn latest_frame(&self) -> Arc<Sc5LiveTelemetryFrame> {
        self.frame_rx.borrow().clone()
    }

    pub fn get_allowlisted_actions(&self) -> Vec<Sc5TriggerableActionInfo> {
        let Ok(g) = self.allowlist.lock() else {
            return Vec::new();
        };
        let mut list: Vec<_> = g.values().cloned().collect();
        list.sort_by(|a, b| a.action_name.cmp(&b.action_name));
        list
    }

    pub fn normalize_frame(
        raw: &RawTelemetryStreamResponse,
        latch: &Sc5ContractStateLatch,
    ) -> Sc5LiveTelemetryFrame {
        Self::normalize_frame_with_meta(
            raw,
            latch,
            true,
            "OK",
            "Streaming 5.0 gRPC (:2942)",
        )
    }

    pub fn normalize_frame_with_meta(
        raw: &RawTelemetryStreamResponse,
        latch: &Sc5ContractStateLatch,
        is_connected: bool,
        auth_state: &str,
        status_text: &str,
    ) -> Sc5LiveTelemetryFrame {
        let mut f = Sc5LiveTelemetryFrame {
            captured_utc: Utc::now(),
            is_connected,
            auth_state: auth_state.to_string(),
            status_text: status_text.to_string(),
            sequence: raw.sequence,
            ..Default::default()
        };

        for &ev in &raw.event_types {
            let name = match ev {
                1 => "ACTOR_SPAWN".to_string(),
                2 => "ACTOR_DEAD".to_string(),
                3 => "ENTER_SEAT".to_string(),
                4 => "LEAVE_SEAT".to_string(),
                5 => "ACTOR_RESPAWN".to_string(),
                6 => "ACTOR_DOWNED".to_string(),
                other => format!("EVENT_{}", other),
            };
            f.event_names.push(name);
        }

        if let Some(ref gf) = raw.game {
            f.game_state = match gf.state {
                1 => "FRONT_END",
                2 => "LOADING",
                3 => "IN_GAME",
                _ => "UNSPECIFIED",
            }
            .to_string();
            f.menu_open = gf.menu_open;
            f.game_mode = gf.game_mode.clone();
            if let Some(ref dbg) = gf.debug {
                f.client_fps = round1(dbg.fps as f64);
                f.gpu_ms = dbg.gpu_ms.map(|v| round2(v as f64));
                f.vram_used_mb = dbg.vram_used_mb;
                f.vram_budget_mb = dbg.vram_budget_mb;
                f.ping_ms = dbg.ping_ms.map(|v| round1(v as f64));
                f.server_fps = dbg.server_fps.map(|v| round1(v as f64));
                f.shard_id = dbg.shard_id.clone().unwrap_or_default();
                f.shard_name = dbg.shard_name.clone().unwrap_or_default();
            }
        }

        if let Some(ref af) = raw.actor {
            f.has_actor = true;
            if let Some(ref vt) = af.vitals {
                f.actor_health_pct = vt.health_current.filter(|v| v.is_finite()).map(|v| round1(v as f64));
                f.actor_oxygen_pct = vt.oxygen_current.and_then(pct_from_ratio);
                f.actor_hunger_pct = vt.hunger_current.filter(|v| v.is_finite()).map(|v| round1(v as f64));
                f.actor_thirst_pct = vt.thirst_current.filter(|v| v.is_finite()).map(|v| round1(v as f64));
                f.actor_body_temp_c = vt.body_temp_current.filter(|v| v.is_finite()).map(|v| round1(v as f64));
                f.heart_rate_bpm = if vt.heart_rate.is_finite() { round1(vt.heart_rate as f64) } else { 0.0 };
            }
            if let Some(ref st) = af.state {
                f.locomotion = match st.locomotion {
                    1 => "ON FOOT",
                    2 => "EVA",
                    3 => "SEATED",
                    _ => "—",
                }
                .to_string();
                f.crew_role = match st.crew_role {
                    1 => "PILOT",
                    2 => "GUNNER",
                    3 => "CREW",
                    _ => "—",
                }
                .to_string();
                f.seat_name = st.seat_name.clone();
                f.uec_balance = if st.uec_balance > 0 {
                    Some(st.uec_balance)
                } else {
                    None
                };
                f.operator_mode = match st.operator_mode.unwrap_or(0) {
                    1 => "INACTIVE",
                    2 => "FLIGHT",
                    3 => "COMBAT",
                    4 => "TURRET",
                    5 => "MISSILE",
                    6 => "SCANNING",
                    7 => "MINING",
                    8 => "QUANTUM NAV",
                    9 => "REFUEL",
                    11 => "SALVAGE",
                    _ => "",
                }
                .to_string();
                f.armistice_zone = st.armistice_zone;
                if let Some(ref jur) = st.jurisdiction {
                    f.jurisdiction =
                        ShipCatalog::resolve_location_display_name(&jur.id, &jur.display_name);
                }
                for h in &st.hierarchy {
                    let resolved =
                        ShipCatalog::resolve_location_display_name(&h.id, &h.display_name);
                    if !resolved.is_empty() {
                        f.location_breadcrumbs.push(resolved);
                    }
                }
                if let Some(first) = f.location_breadcrumbs.first() {
                    f.system_name = first.clone();
                }
                if let Some(last) = f.location_breadcrumbs.last() {
                    f.local_location = last.clone();
                }
                f.tracked_contract = latch.absorb(st.tracked_contract.as_ref());
                f.crime_stat = st.crime_stat;
                f.player_name = st.player_name.clone();
            }
            if let Some(ref env) = af.environment {
                f.external_temp_c = env.external_temperature.is_finite().then(|| round1(env.external_temperature as f64));
                f.radiation_rate = env.ambient_radiation_rate.is_finite().then(|| round2(env.ambient_radiation_rate as f64));
                f.breathable_atmosphere = env.breathable_atmosphere;
            }
        }

        if let Some(ref vs) = raw.vehicle {
            f.has_vehicle = true;
            f.vehicle_class_name = vs.class_name.clone();
            f.vehicle_name = if !vs.name.trim().is_empty() && !vs.name.trim().starts_with('@') {
                vs.name.trim().to_string()
            } else {
                ShipCatalog::friendly_name(&vs.class_name)
            };
            f.vehicle_manufacturer = vs.manufacturer.clone();
            f.vehicle_type = match vs.vehicle_type {
                1 => "SPACESHIP",
                2 => "GROUND",
                3 => "GRAVLEV",
                4 => "BOAT",
                _ => "",
            }
            .to_string();
            f.lights_enabled = vs.lights_enabled;
            f.door_open_state = match vs.door_open_state {
                1 => "OPEN",
                2 => "CLOSED",
                _ => "—",
            }
            .to_string();
            f.door_lock_state = match vs.door_lock_state {
                1 => "UNLOCKED",
                2 => "LOCKED",
                _ => "—",
            }
            .to_string();

            let ann_keys = [
                "", "pwr", "wpn", "thr", "shld", "cool", "qdrv", "radr", "prox", "hit", "misl",
            ];
            for idx in 1..=10 {
                let st_str = match vs.annunciators[idx] {
                    1 => "NOMINAL",
                    2 => "OFF",
                    3 | 4 => "WARN",
                    5 | 6 => "CRIT",
                    _ => "—",
                };
                f.annunciators
                    .insert(ann_keys[idx].to_string(), st_str.to_string());
            }

            f.hull_pct = vs.health_ratio.and_then(pct_from_ratio);
            f.shield_overall_pct = vs.shield_level_ratio.and_then(pct_from_ratio);
            f.shield_faces_pct = vs
                .shield_faces_ratio
                .iter()
                .filter_map(|&r| pct_from_ratio(r))
                .collect();

            if vs.has_master_mode {
                f.master_mode = match vs.master_mode {
                    1 => "NAV",
                    2 => "SCM",
                    3 => "STEALTH",
                    _ => "SMP",
                }
                .to_string();
                f.master_mode_spooled = vs.master_mode_spooled;
            }

            if let Some(ref pw) = vs.power {
                f.power = pw.clone();
            }

            if let Some(ref fl) = vs.flight {
                f.is_landed = fl.is_landed;
                f.gear_state = deploy_enum_str(fl.gear_state);
                f.vtol_state = deploy_enum_str(fl.vtol_state);
                f.transformation_state = deploy_enum_str(fl.transformation_state);
                f.light_amplification = fl.light_amplification;
                if fl.has_instruments {
                    f.speed_mps = if fl.speed_mps.is_finite() { round2(fl.speed_mps as f64) } else { 0.0 };
                    f.speed_kmh = if fl.speed_mps.is_finite() { round1((fl.speed_mps as f64) * 3.6) } else { 0.0 };
                    f.hydrogen_fuel_pct = fl.hydrogen_fuel_ratio.and_then(pct_from_ratio);
                    f.quantum_fuel_pct = fl.quantum_fuel_ratio.and_then(pct_from_ratio);
                    f.g_current = fl.g_current.filter(|g| g.is_finite()).map(|g| round2(g as f64));
                    f.g_max = fl.g_max.filter(|g| g.is_finite()).map(|g| round2(g as f64));
                    f.boost_engaged = fl.boost_engaged;
                    f.boost_output = if fl.boost_output.is_finite() { round2(fl.boost_output as f64) } else { 0.0 };
                    f.boost_reserves_pct = fl.boost_reserves_ratio.and_then(pct_from_ratio);
                    f.boost_critical = fl.boost_critical;
                    f.altitude_meters = fl
                        .altitude_meters
                        .filter(|a| a.is_finite() && a.abs() < 1_000_000.0)
                        .map(|a| round1(a as f64));
                    f.radar_altitude_meters = fl
                        .radar_altitude_meters
                        .filter(|a| a.is_finite() && a.abs() < 1_000_000.0 && (*a > 0.01 || (fl.is_landed && *a >= 0.0)))
                        .map(|a| round1(a as f64));
                    f.vertical_speed_mps = if !fl.vertical_speed_mps.is_finite() || fl.vertical_speed_mps.abs() < 0.05 {
                        0.0
                    } else {
                        round1(fl.vertical_speed_mps as f64)
                    };
                    f.atmospheric_density = if fl.atmospheric_density.is_finite() {
                        round2(fl.atmospheric_density as f64)
                    } else {
                        0.0
                    };
                    f.heading_deg = fl.heading_deg.filter(|h| h.is_finite()).map(|h| round1(h as f64));
                }
                f.coupled = fl.coupled;
                f.esp = fl.esp;
                f.g_safe = fl.g_safe;
                f.cruise_mode = fl.cruise_mode;
                f.speed_limiter = fl.speed_limiter;
                f.proximity_assist = fl.proximity_assist;
                f.gravity_comp = fl.gravity_comp;
                f.stability = fl.stability;
                f.ifcs_core = fl.ifcs_core;
            }

            if let Some(ref qt) = vs.quantum {
                f.quantum_state = match qt.state {
                    1 => "OFF",
                    2 => "IDLE",
                    3 => "ALIGNING",
                    4 => "TRAVELING",
                    5 => "COOLDOWN",
                    _ => "—",
                }
                .to_string();
                f.quantum_spool_pct = pct_from_ratio(qt.spool_ratio).unwrap_or(0.0);
                f.quantum_calibration_pct = pct_from_ratio(qt.calibration_ratio).unwrap_or(0.0);
                if let Some(ref dest) = qt.destination {
                    f.quantum_destination =
                        ShipCatalog::resolve_location_display_name(&dest.id, &dest.display_name);
                }
                f.quantum_eta_seconds = qt.eta_seconds.filter(|e| e.is_finite()).map(|e| e as f64);
                f.quantum_remaining_meters = qt.remaining_distance_meters.filter(|d| d.is_finite());
            }
        }

        if let Some(ref wf) = raw.weapons {
            f.has_weapons = true;
            f.staggered_fire = wf.staggered_fire;
            f.use_lag_pips = wf.use_lag_pips;
            f.gimbals_locked = wf.gimbals_locked;
            f.weapons = wf.weapons.clone();
            f.decoy_count = wf.decoys as i32;
            f.noise_count = wf.noise as i32;
        }

        f
    }

    pub async fn trigger_game_action(
        &self,
        action_name: &str,
        hold_ms: Option<i32>,
    ) -> Sc5ActionDispatchResult {
        let cfg = (self.config_provider)();
        let act = action_name.trim();
        if !cfg.actions_enabled {
            return Sc5ActionDispatchResult {
                ok: false,
                status_name: "DISABLED".to_string(),
                message: "SC 5.0 remote action dispatch is locked in settings.".to_string(),
                action_name: act.to_string(),
            };
        }

        let meta = self
            .allowlist
            .lock()
            .ok()
            .and_then(|g| g.get(act).cloned());
        let Some(meta) = meta else {
            return Sc5ActionDispatchResult {
                ok: false,
                status_name: "UNKNOWN_ACTION".to_string(),
                message: format!("Action '{}' is not in the SC 5.0 allowlist.", act),
                action_name: act.to_string(),
            };
        };

        let clamped_hold = match hold_ms {
            Some(ms) if ms > 0 => {
                if !meta.holdable {
                    return Sc5ActionDispatchResult {
                        ok: false,
                        status_name: "HOLD_NOT_ALLOWED".to_string(),
                        message: format!("Action '{}' does not permit hold_ms.", act),
                        action_name: act.to_string(),
                    };
                }
                Some((ms as u32).clamp(1, 10_000))
            }
            _ => None,
        };

        if let Ok(mut deb) = self.debounce.lock() {
            let now = Instant::now();
            if let Some(prev) = deb.get(act) {
                if now.duration_since(*prev) < Duration::from_millis(220) {
                    return Sc5ActionDispatchResult {
                        ok: false,
                        status_name: "DEBOUNCED".to_string(),
                        message: "Action debounced (220ms)".to_string(),
                        action_name: act.to_string(),
                    };
                }
            }
            deb.insert(act.to_string(), now);
        }

        let passphrase = self
            .active_passphrase
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let req_proto = encode_trigger_game_action_request(act, clamped_hold);
        let framed = wrap_grpc_frame(&req_proto);

        match unary_h2c_grpc_call(
            cfg.port,
            &format!("{}/TriggerGameAction", SERVICE_PATH_PREFIX),
            &passphrase,
            framed,
        )
        .await
        {
            Ok((grpc_status, frame_opt)) => {
                if let Some(payload) = frame_opt {
                    if let Ok(decoded) = decode_trigger_game_action_response(&payload) {
                        let status_name = match decoded.status_code {
                            1 => "OK",
                            2 => "UNKNOWN_ACTION",
                            3 => "MAP_INACTIVE",
                            4 => "RATE_LIMITED",
                            5 => "FAILED",
                            6 => "HOLD_NOT_ALLOWED",
                            7 => "FILTERED",
                            _ => "UNSPECIFIED",
                        };
                        return Sc5ActionDispatchResult {
                            ok: decoded.status_code == 1 && grpc_status == 0,
                            status_name: status_name.to_string(),
                            message: decoded.message,
                            action_name: act.to_string(),
                        };
                    }
                }
                Sc5ActionDispatchResult {
                    ok: grpc_status == 0,
                    status_name: format!("GRPC_{}", grpc_status),
                    message: format!("gRPC status {}", grpc_status),
                    action_name: act.to_string(),
                }
            }
            Err(e) => Sc5ActionDispatchResult {
                ok: false,
                status_name: "UNAVAILABLE".to_string(),
                message: e,
                action_name: act.to_string(),
            },
        }
    }

    pub fn start(self: &Arc<Self>, on_every_frame: Option<Arc<dyn Fn(&Sc5LiveTelemetryFrame) + Send + Sync>>) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let svc = Arc::clone(self);
        tokio::spawn(async move {
            let mut rotator = Sc5PassphraseRotator::new(1.5, 15.0);
            let latch = Sc5ContractStateLatch::new();

            while svc.running.load(Ordering::Relaxed) {
                let cfg = (svc.config_provider)();
                if !cfg.enabled {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }

                let channels =
                    Sc5TelemetryAuth::discover_channels(&Sc5TelemetryAuth::default_sc_root());
                let cands = Sc5TelemetryAuth::resolve_candidates(
                    &channels,
                    &cfg.manual_passphrase,
                    &cfg.preferred_channel,
                );
                rotator.refresh(cands);
                let cur_cand = rotator.current();
                if let Ok(mut ap) = svc.active_passphrase.lock() {
                    *ap = cur_cand.passphrase.clone();
                }

                let addr = format!("127.0.0.1:{}", cfg.port);
                let Ok(Ok(tcp)) =
                    tokio::time::timeout(Duration::from_millis(2500), TcpStream::connect(&addr))
                        .await
                else {
                    rotator.on_disconnect();
                    latch.clear();
                    svc.publish_disconnected(&rotator.auth_state, "Standby (:2942)");
                    tokio::time::sleep(Duration::from_millis(2800)).await;
                    continue;
                };
                let _ = tcp.set_nodelay(true);

                let Ok((mut send_req, conn)) = h2::client::handshake(tcp).await else {
                    rotator.on_disconnect();
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    continue;
                };
                tokio::spawn(async move {
                    let _ = conn.await;
                });

                // Refresh dynamic allowlist best-effort
                if let Ok((0, Some(act_bytes))) = unary_h2c_on_sender(
                    &mut send_req,
                    cfg.port,
                    &format!("{}/ListTriggerableActions", SERVICE_PATH_PREFIX),
                    &cur_cand.passphrase,
                    wrap_grpc_frame(&[]),
                )
                .await
                {
                    if let Ok(actions) = decode_list_triggerable_actions_response(&act_bytes) {
                        if !actions.is_empty() {
                            if let Ok(mut g) = svc.allowlist.lock() {
                                for a in actions {
                                    g.insert(
                                        a.action_name.clone(),
                                        Sc5TriggerableActionInfo {
                                            action_name: a.action_name,
                                            category: a.category,
                                            holdable: a.holdable,
                                        },
                                    );
                                }
                            }
                        }
                    }
                }

                let req = build_grpc_h2_request(
                    cfg.port,
                    &format!("{}/TelemetryStream", SERVICE_PATH_PREFIX),
                    &cur_cand.passphrase,
                );
                let Ok((resp_fut, mut send_stream)) = send_req.send_request(req, false) else {
                    tokio::time::sleep(Duration::from_millis(2500)).await;
                    continue;
                };
                let _ = send_stream.send_data(Bytes::from(wrap_grpc_frame(&[])), true);

                let Ok(Ok(resp)) =
                    tokio::time::timeout(Duration::from_millis(4500), resp_fut).await
                else {
                    rotator.on_disconnect();
                    tokio::time::sleep(Duration::from_millis(2500)).await;
                    continue;
                };

                let init_status = extract_grpc_status(resp.headers());
                if init_status == 16 {
                    let wait = rotator.on_auth_failure();
                    svc.publish_disconnected(&rotator.auth_state, "Auth rejected (:2942)");
                    tokio::time::sleep(Duration::from_secs_f64(wait)).await;
                    continue;
                }
                if init_status == 8 {
                    tokio::time::sleep(Duration::from_millis(1600)).await;
                    continue;
                }
                if init_status != 0 {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    continue;
                }

                rotator.on_success();
                let mut body = resp.into_body();
                let mut buf = BytesMut::with_capacity(16 * 1024);
                let mut hz_window_start = Instant::now();
                let mut hz_frames = 0u32;
                let mut measured_hz = 20.0f64;
                let mut last_ui_emit = Instant::now() - Duration::from_secs(10);
                let mut auth_failed_in_trailers = false;
                let mut prev_speed_sample: Option<(Instant, f64, String)> = None;
                let mut smoothed_accel = 0.0f64;

                while svc.running.load(Ordering::Relaxed) {
                    match tokio::time::timeout(Duration::from_secs(15), body.data()).await {
                        Ok(Some(Ok(chunk))) => {
                            let _ = body.flow_control().release_capacity(chunk.len());
                            buf.extend_from_slice(&chunk);
                            while let Ok(Some(frame_bytes)) = try_extract_grpc_frame(&mut buf) {
                                if let Ok(raw) = decode_stream_response(&frame_bytes) {
                                    hz_frames += 1;
                                    let win_el = hz_window_start.elapsed().as_secs_f64();
                                    if win_el >= 1.0 {
                                        measured_hz = (hz_frames as f64) / win_el;
                                        hz_frames = 0;
                                        hz_window_start = Instant::now();
                                    }

                                    let status_txt = format!(
                                        "LIVE 5.0 gRPC • {} • {:.1} Hz",
                                        rotator.active_source, measured_hz
                                    );
                                    let mut norm = Self::normalize_frame_with_meta(
                                        &raw,
                                        &latch,
                                        true,
                                        &rotator.auth_state,
                                        &status_txt,
                                    );
                                    let now_inst = Instant::now();
                                    if norm.has_vehicle {
                                        let in_qt = norm.quantum_state == "TRAVELING";
                                        if in_qt {
                                            smoothed_accel = 0.0;
                                            prev_speed_sample = None;
                                        } else if let Some((pt, ps, ref pveh)) = prev_speed_sample {
                                            let dt = now_inst.duration_since(pt).as_secs_f64();
                                            if pveh == &norm.vehicle_class_name && dt >= 0.04 && dt <= 2.0 {
                                                let raw_a = (norm.speed_mps - ps) / dt;
                                                if raw_a.is_finite() && raw_a.abs() <= 250.0 {
                                                    smoothed_accel = smoothed_accel * 0.65 + raw_a * 0.35;
                                                }
                                                prev_speed_sample = Some((now_inst, norm.speed_mps, norm.vehicle_class_name.clone()));
                                            } else if pveh != &norm.vehicle_class_name || dt > 2.0 {
                                                smoothed_accel = 0.0;
                                                prev_speed_sample = Some((now_inst, norm.speed_mps, norm.vehicle_class_name.clone()));
                                            }
                                        } else {
                                            smoothed_accel = 0.0;
                                            prev_speed_sample = Some((now_inst, norm.speed_mps, norm.vehicle_class_name.clone()));
                                        }
                                        norm.accel_mps2 = if smoothed_accel.abs() < 0.08 { 0.0 } else { round1(smoothed_accel) };
                                    } else {
                                        smoothed_accel = 0.0;
                                        prev_speed_sample = None;
                                    }
                                    if let Some(ref cb) = on_every_frame {
                                        cb(&norm);
                                    }

                                    let cur_cfg = (svc.config_provider)();
                                    let min_gap_ms =
                                        1000.0 / cur_cfg.ui_emit_hz.clamp(1.0, 20.0);
                                    if !raw.event_types.is_empty()
                                        || last_ui_emit.elapsed().as_secs_f64() * 1000.0
                                            >= min_gap_ms
                                    {
                                        last_ui_emit = Instant::now();
                                        let _ = svc.frame_tx.send(Arc::new(norm));
                                    }
                                }
                            }
                        }
                        Ok(None) => {
                            if let Ok(Some(trailers)) = body.trailers().await {
                                let ts = extract_grpc_status(&trailers);
                                if ts == 16 {
                                    auth_failed_in_trailers = true;
                                }
                            }
                            break;
                        }
                        _ => break,
                    }
                }

                latch.clear();
                if auth_failed_in_trailers {
                    let wait = rotator.on_auth_failure();
                    svc.publish_disconnected(&rotator.auth_state, "Auth rejected (:2942)");
                    tokio::time::sleep(Duration::from_secs_f64(wait)).await;
                } else {
                    rotator.on_disconnect();
                    svc.publish_disconnected(&rotator.auth_state, "Disconnected (:2942)");
                    tokio::time::sleep(Duration::from_millis(2500)).await;
                }
            }
        });
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }

    fn publish_disconnected(&self, auth_state: &str, status: &str) {
        let f = Sc5LiveTelemetryFrame {
            is_connected: false,
            auth_state: auth_state.to_string(),
            status_text: status.to_string(),
            ..Default::default()
        };
        let _ = self.frame_tx.send(Arc::new(f));
    }
}

fn build_grpc_h2_request(port: u16, path: &str, passphrase: &str) -> Request<()> {
    let uri = format!("http://127.0.0.1:{}{}", port, path);
    let mut builder = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/grpc")
        .header("te", "trailers")
        .header("user-agent", concat!("VerseBar-Rust/", env!("CARGO_PKG_VERSION"), " grpc-h2c"));
    if let Some(bearer) = Sc5TelemetryAuth::format_bearer_header_value(passphrase) {
        builder = builder.header("authorization", bearer);
    }
    builder.body(()).unwrap()
}

fn extract_grpc_status(headers: &HeaderMap) -> i32 {
    headers
        .get("grpc-status")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or(0)
}

async fn unary_h2c_grpc_call(
    port: u16,
    path: &str,
    passphrase: &str,
    framed_body: Vec<u8>,
) -> Result<(i32, Option<Vec<u8>>), String> {
    let addr = format!("127.0.0.1:{}", port);
    let tcp = tokio::time::timeout(Duration::from_millis(2500), TcpStream::connect(&addr))
        .await
        .map_err(|_| "gRPC connect timeout".to_string())?
        .map_err(|e| e.to_string())?;
    let _ = tcp.set_nodelay(true);
    let (mut send_req, conn) = h2::client::handshake(tcp)
        .await
        .map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    unary_h2c_on_sender(&mut send_req, port, path, passphrase, framed_body).await
}

async fn unary_h2c_on_sender(
    send_req: &mut h2::client::SendRequest<Bytes>,
    port: u16,
    path: &str,
    passphrase: &str,
    framed_body: Vec<u8>,
) -> Result<(i32, Option<Vec<u8>>), String> {
    let req = build_grpc_h2_request(port, path, passphrase);
    let (resp_fut, mut send_stream) = send_req
        .send_request(req, false)
        .map_err(|e| e.to_string())?;
    send_stream
        .send_data(Bytes::from(framed_body), true)
        .map_err(|e| e.to_string())?;

    let resp = tokio::time::timeout(Duration::from_millis(2500), resp_fut)
        .await
        .map_err(|_| "gRPC unary header timeout".to_string())?
        .map_err(|e| e.to_string())?;

    let mut status = extract_grpc_status(resp.headers());
    let mut body = resp.into_body();
    let mut buf = BytesMut::new();
    while let Some(Ok(chunk)) = body.data().await {
        let _ = body.flow_control().release_capacity(chunk.len());
        buf.extend_from_slice(&chunk);
    }
    if let Ok(Some(trailers)) = body.trailers().await {
        let ts = extract_grpc_status(&trailers);
        if status == 0 && ts != 0 {
            status = ts;
        }
    }
    let frame = try_extract_grpc_frame(&mut buf)
        .ok()
        .flatten()
        .map(|b| b.to_vec());
    Ok((status, frame))
}

fn deploy_enum_str(v: i32) -> String {
    match v {
        1 => "UP",
        2 => "DEPLOYING",
        3 => "DOWN",
        4 => "RETRACTING",
        _ => "—",
    }
    .to_string()
}

fn pct_from_ratio(r: f32) -> Option<f64> {
    r.is_finite().then(|| round1((r.clamp(0.0, 1.0) as f64) * 100.0))
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_in_pilot_seat_checks_connection_vehicle_role_and_seat_name() {
        let mut f = Sc5LiveTelemetryFrame::default();
        assert!(!f.is_in_pilot_seat());

        f.is_connected = true;
        f.has_vehicle = true;
        f.locomotion = "SEATED".to_string();
        f.crew_role = "PILOT".to_string();
        assert!(f.is_in_pilot_seat());

        f.crew_role = "GUNNER".to_string();
        f.seat_name = "Turret_Top".to_string();
        assert!(!f.is_in_pilot_seat());

        f.crew_role = "CREW".to_string();
        f.seat_name = "Seat_CoPilot".to_string();
        assert!(!f.is_in_pilot_seat());

        // Fallback when crew_role is unset
        f.crew_role = "—".to_string();
        f.seat_name = "Seat_Pilot".to_string();
        assert!(f.is_in_pilot_seat());

        f.seat_name = "Seat_CoPilot".to_string();
        assert!(!f.is_in_pilot_seat());

        f.seat_name = "Seat_Co-Pilot".to_string();
        assert!(!f.is_in_pilot_seat());

        f.seat_name = "Seat_Pilot".to_string();
        f.locomotion = "ON FOOT".to_string();
        assert!(!f.is_in_pilot_seat());

        f.locomotion = "SEATED".to_string();
        f.has_vehicle = false;
        assert!(!f.is_in_pilot_seat());
    }

    #[test]
    fn is_in_pilot_or_turret_seat_includes_gunners_and_turret_mode() {
        let mut f = Sc5LiveTelemetryFrame::default();
        assert!(!f.is_in_pilot_or_turret_seat());

        f.is_connected = true;
        f.has_vehicle = true;
        f.locomotion = "SEATED".to_string();

        f.crew_role = "PILOT".to_string();
        assert!(f.is_in_pilot_or_turret_seat());

        f.crew_role = "GUNNER".to_string();
        f.seat_name = "Turret_Top".to_string();
        assert!(f.is_in_pilot_or_turret_seat());

        f.crew_role = "CREW".to_string();
        f.seat_name = "Seat_CoPilot".to_string();
        f.operator_mode = "INACTIVE".to_string();
        assert!(!f.is_in_pilot_or_turret_seat());

        f.operator_mode = "TURRET".to_string();
        assert!(f.is_in_pilot_or_turret_seat());

        f.operator_mode = "INACTIVE".to_string();
        f.seat_name = "Remote_Turret_L".to_string();
        assert!(f.is_in_pilot_or_turret_seat());
    }
}
