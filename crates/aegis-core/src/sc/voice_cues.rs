//! Star Citizen Cockpit Voice Warning System ("Bitchin' Betty" — `ScVoiceCueService`).
//! Embeds all 40 neural `.wav` callouts at compile time, synthesizes fighter-jet procedural
//! RWR/GPWS/MasterCaution/MasterWarning/Fault/Quantum/Squad tones, evaluates GPWS/NAV-shield-guard/
//! boost/combat/annunciator/quantum/vitals hysteresis, supports priority preemption and recent-cue
//! history, and mixes audio asynchronously over WASAPI via `rodio`.

use std::collections::{HashMap, VecDeque};
use std::f64::consts::PI;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use chrono::{DateTime, Utc};
use rodio::{Decoder, OutputStream, Sink};
use serde::{Deserialize, Serialize};

use super::sc5_service::Sc5LiveTelemetryFrame;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ScVoiceCuePriority {
    Info = 0,
    Caution = 1,
    Warning = 2,
    Critical = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScWarningToneKind {
    None = 0,
    CautionBeep = 1,
    MasterCaution = 2,
    MasterWarning = 3,
    GpwsWhoop = 4,
    RwrLock = 5,
    RwrMissile = 6,
    DepletedBeep = 7,
    TacticalChime = 8,
    FaultBuzz = 9,
    QuantumChime = 10,
    ModePip = 11,
    SquadDown = 12,
    SquadKia = 13,
    KillConfirm = 14,
    BiosignPulse = 15,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScVoiceCueCategory {
    AltitudeGpws,
    BoostAfterburner,
    CombatAnnunciators,
    ShipSystems,
    FlightOps,
    FlightVitals,
    TacticalIntel,
    SquadEvents,
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScVoiceCueDefinition {
    pub id: &'static str,
    pub title: &'static str,
    pub spoken_phrase: &'static str,
    pub category: ScVoiceCueCategory,
    pub priority: ScVoiceCuePriority,
    pub tone: ScWarningToneKind,
    pub cooldown_seconds: f64,
}

#[derive(Debug, Clone)]
pub struct ScTriggeredVoiceCue {
    pub definition: ScVoiceCueDefinition,
    pub context_detail: String,
    pub triggered_utc: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScVoiceCueSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub play_warning_tones: bool,
    #[serde(default = "default_vol")]
    pub volume_percent: i32,
    #[serde(default = "default_true")]
    pub altitude_gpws_enabled: bool,
    #[serde(default = "default_true")]
    pub boost_warnings_enabled: bool,
    #[serde(default = "default_true")]
    pub combat_warnings_enabled: bool,
    #[serde(default = "default_true")]
    pub ship_systems_enabled: bool,
    #[serde(default = "default_true")]
    pub flight_ops_enabled: bool,
    #[serde(default = "default_true")]
    pub flight_vitals_enabled: bool,
    #[serde(default = "default_true")]
    pub tactical_intel_enabled: bool,
    #[serde(default = "default_true")]
    pub squad_events_enabled: bool,
    #[serde(default = "default_true")]
    pub suppress_info_in_combat: bool,
    #[serde(default)]
    pub mode_switch_voice_enabled: bool,
    #[serde(default)]
    pub kill_confirm_enabled: bool,
    #[serde(default)]
    pub sustenance_warnings_enabled: bool,
    #[serde(default)]
    pub disabled_cue_ids: Vec<String>,
    #[serde(default)]
    pub tone_only_cue_ids: Vec<String>,
    #[serde(default = "default_low_alt")]
    pub low_altitude_meters: f64,
    #[serde(default = "default_tti")]
    pub pull_up_tti_seconds: f64,
    #[serde(default = "default_sink")]
    pub max_sink_rate_mps: f64,
    #[serde(default = "default_boost_low")]
    pub boost_low_pct: f64,
    #[serde(default = "default_boost_crit")]
    pub boost_critical_pct: f64,
    #[serde(default = "default_hull_warn")]
    pub hull_warning_pct: f64,
    #[serde(default = "default_hull_crit")]
    pub hull_critical_pct: f64,
    #[serde(default = "default_bingo_decoys")]
    pub bingo_decoys_count: i32,
    #[serde(default = "default_bingo_noise")]
    pub bingo_noise_count: i32,
    #[serde(default = "default_fuel_low")]
    pub bingo_fuel_pct: f64,
    #[serde(default = "default_fuel_low")]
    pub quantum_fuel_low_pct: f64,
    #[serde(default = "default_high_g")]
    pub high_g_threshold: f64,
    #[serde(default = "default_oxy_low")]
    pub oxygen_low_pct: f64,
    #[serde(default = "default_health_crit")]
    pub actor_health_critical_pct: f64,
    #[serde(default = "default_rad_warn")]
    pub radiation_warning_rate: f64,
    #[serde(default = "default_sust_low")]
    pub sustenance_low_pct: f64,
}

fn default_true() -> bool {
    true
}
fn default_vol() -> i32 {
    85
}
fn default_low_alt() -> f64 {
    250.0
}
fn default_tti() -> f64 {
    3.8
}
fn default_sink() -> f64 {
    35.0
}
fn default_boost_low() -> f64 {
    25.0
}
fn default_boost_crit() -> f64 {
    10.0
}
fn default_hull_warn() -> f64 {
    55.0
}
fn default_hull_crit() -> f64 {
    30.0
}
fn default_bingo_decoys() -> i32 {
    3
}
fn default_bingo_noise() -> i32 {
    2
}
fn default_fuel_low() -> f64 {
    15.0
}
fn default_high_g() -> f64 {
    8.5
}
fn default_oxy_low() -> f64 {
    25.0
}
fn default_health_crit() -> f64 {
    35.0
}
fn default_rad_warn() -> f64 {
    1.0
}
fn default_sust_low() -> f64 {
    15.0
}

impl Default for ScVoiceCueSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            play_warning_tones: true,
            volume_percent: 85,
            altitude_gpws_enabled: true,
            boost_warnings_enabled: true,
            combat_warnings_enabled: true,
            ship_systems_enabled: true,
            flight_ops_enabled: true,
            flight_vitals_enabled: true,
            tactical_intel_enabled: true,
            squad_events_enabled: true,
            suppress_info_in_combat: true,
            mode_switch_voice_enabled: false,
            kill_confirm_enabled: false,
            sustenance_warnings_enabled: false,
            disabled_cue_ids: Vec::new(),
            tone_only_cue_ids: Vec::new(),
            low_altitude_meters: 250.0,
            pull_up_tti_seconds: 3.8,
            max_sink_rate_mps: 35.0,
            boost_low_pct: 25.0,
            boost_critical_pct: 10.0,
            hull_warning_pct: 55.0,
            hull_critical_pct: 30.0,
            bingo_decoys_count: 3,
            bingo_noise_count: 2,
            bingo_fuel_pct: 15.0,
            quantum_fuel_low_pct: 15.0,
            high_g_threshold: 8.5,
            oxygen_low_pct: 25.0,
            actor_health_critical_pct: 35.0,
            radiation_warning_rate: 1.0,
            sustenance_low_pct: 15.0,
        }
    }
}

pub fn embedded_voice_cue_wav(id: &str) -> Option<&'static [u8]> {
    match id {
        "altitude_low" => Some(include_bytes!("../../audio/voice_cues/altitude_low.wav")),
        "bingo_decoys" => Some(include_bytes!("../../audio/voice_cues/bingo_decoys.wav")),
        "bingo_fuel" => Some(include_bytes!("../../audio/voice_cues/bingo_fuel.wav")),
        "bingo_noise" => Some(include_bytes!("../../audio/voice_cues/bingo_noise.wav")),
        "bolo_kos" => Some(include_bytes!("../../audio/voice_cues/bolo_kos.wav")),
        "boost_critical" => Some(include_bytes!("../../audio/voice_cues/boost_critical.wav")),
        "boost_depleted" => Some(include_bytes!("../../audio/voice_cues/boost_depleted.wav")),
        "boost_low" => Some(include_bytes!("../../audio/voice_cues/boost_low.wav")),
        "crimestat_active" => Some(include_bytes!("../../audio/voice_cues/crimestat_active.wav")),
        "door_unsecured" => Some(include_bytes!("../../audio/voice_cues/door_unsecured.wav")),
        "health_critical" => Some(include_bytes!("../../audio/voice_cues/health_critical.wav")),
        "high_g" => Some(include_bytes!("../../audio/voice_cues/high_g.wav")),
        "hull_critical" => Some(include_bytes!("../../audio/voice_cues/hull_critical.wav")),
        "hull_warning" => Some(include_bytes!("../../audio/voice_cues/hull_warning.wav")),
        "kill_confirm" => Some(include_bytes!("../../audio/voice_cues/kill_confirm.wav")),
        "landing_gear" => Some(include_bytes!("../../audio/voice_cues/landing_gear.wav")),
        "missile_inbound" => Some(include_bytes!("../../audio/voice_cues/missile_inbound.wav")),
        "missile_lock" => Some(include_bytes!("../../audio/voice_cues/missile_lock.wav")),
        "mode_nav_warning" => Some(include_bytes!("../../audio/voice_cues/mode_nav_warning.wav")),
        "mode_scm_ready" => Some(include_bytes!("../../audio/voice_cues/mode_scm_ready.wav")),
        "oxygen_low" => Some(include_bytes!("../../audio/voice_cues/oxygen_low.wav")),
        "pull_up" => Some(include_bytes!("../../audio/voice_cues/pull_up.wav")),
        "pyam_opening" => Some(include_bytes!("../../audio/voice_cues/pyam_opening.wav")),
        "quantum_exit" => Some(include_bytes!("../../audio/voice_cues/quantum_exit.wav")),
        "quantum_fuel_low" => Some(include_bytes!("../../audio/voice_cues/quantum_fuel_low.wav")),
        "quantum_spooled" => Some(include_bytes!("../../audio/voice_cues/quantum_spooled.wav")),
        "radiation_high" => Some(include_bytes!("../../audio/voice_cues/radiation_high.wav")),
        "shield_face_down" => Some(include_bytes!("../../audio/voice_cues/shield_face_down.wav")),
        "shields_down" => Some(include_bytes!("../../audio/voice_cues/shields_down.wav")),
        "sink_rate" => Some(include_bytes!("../../audio/voice_cues/sink_rate.wav")),
        "squad_down" => Some(include_bytes!("../../audio/voice_cues/squad_down.wav")),
        "squad_kia" => Some(include_bytes!("../../audio/voice_cues/squad_kia.wav")),
        "sustenance_low" => Some(include_bytes!("../../audio/voice_cues/sustenance_low.wav")),
        "sys_fault_coolers" => Some(include_bytes!("../../audio/voice_cues/sys_fault_coolers.wav")),
        "sys_fault_power" => Some(include_bytes!("../../audio/voice_cues/sys_fault_power.wav")),
        "sys_fault_thrusters" => Some(include_bytes!("../../audio/voice_cues/sys_fault_thrusters.wav")),
        "sys_fault_weapons" => Some(include_bytes!("../../audio/voice_cues/sys_fault_weapons.wav")),
        "temp_extreme" => Some(include_bytes!("../../audio/voice_cues/temp_extreme.wav")),
        "timer_complete" => Some(include_bytes!("../../audio/voice_cues/timer_complete.wav")),
        "voice_online" => Some(include_bytes!("../../audio/voice_cues/voice_online.wav")),
        _ => None,
    }
}

pub fn get_voice_cue_catalog() -> Vec<ScVoiceCueDefinition> {
    use ScVoiceCueCategory::*;
    use ScVoiceCuePriority::*;
    use ScWarningToneKind::*;
    let mk = |id, title, spoken_phrase, category, priority, tone, cooldown_seconds| {
        ScVoiceCueDefinition {
            id,
            title,
            spoken_phrase,
            category,
            priority,
            tone,
            cooldown_seconds,
        }
    };
    vec![
        // Altitude / GPWS
        mk("pull_up", "Pull Up (GPWS)", "Pull up! Pull up!", AltitudeGpws, Critical, GpwsWhoop, 4.0),
        mk("altitude_low", "Low Altitude", "Altitude. Altitude.", AltitudeGpws, Warning, MasterCaution, 8.0),
        mk("sink_rate", "Sink Rate", "Sink rate.", AltitudeGpws, Warning, MasterCaution, 7.0),
        mk("landing_gear", "Landing Gear", "Warning. Landing gear.", AltitudeGpws, Caution, CautionBeep, 15.0),
        // Boost / Afterburner
        mk("boost_low", "Afterburner Low", "Caution. Afterburner low.", BoostAfterburner, Caution, CautionBeep, 10.0),
        mk("boost_critical", "Afterburner Critical", "Warning. Afterburner critical.", BoostAfterburner, Warning, MasterCaution, 8.0),
        mk("boost_depleted", "Afterburner Depleted", "Afterburner depleted.", BoostAfterburner, Warning, DepletedBeep, 10.0),
        // Combat Annunciators
        mk("missile_inbound", "Missile Inbound", "Warning! Missile! Missile!", CombatAnnunciators, Critical, RwrMissile, 5.5),
        mk("missile_lock", "Missile Lock", "Missile lock.", CombatAnnunciators, Warning, RwrLock, 8.0),
        mk("shields_down", "Shields Down", "Warning. Shields down.", CombatAnnunciators, Warning, MasterCaution, 12.0),
        mk("shield_face_down", "Shield Face Breach", "Shield face down.", CombatAnnunciators, Warning, MasterCaution, 12.0),
        mk("hull_warning", "Hull Compromised", "Caution. Hull compromised.", CombatAnnunciators, Caution, CautionBeep, 25.0),
        mk("hull_critical", "Hull Critical", "Warning! Hull critical!", CombatAnnunciators, Critical, MasterWarning, 15.0),
        mk("bingo_decoys", "Bingo Decoys", "Bingo decoys.", CombatAnnunciators, Caution, CautionBeep, 20.0),
        mk("bingo_noise", "Bingo Noise", "Bingo noise.", CombatAnnunciators, Caution, CautionBeep, 20.0),
        // Ship Systems
        mk("sys_fault_thrusters", "Thruster Fault", "Warning. Thruster fault.", ShipSystems, Warning, FaultBuzz, 15.0),
        mk("sys_fault_power", "Powerplant Fault", "Warning. Powerplant fault.", ShipSystems, Warning, FaultBuzz, 15.0),
        mk("sys_fault_coolers", "Cooler Fault", "Caution. Cooler fault.", ShipSystems, Caution, FaultBuzz, 15.0),
        mk("sys_fault_weapons", "Weapons Fault", "Caution. Weapons fault.", ShipSystems, Caution, FaultBuzz, 15.0),
        mk("door_unsecured", "Doors Unsecured", "Caution. Doors unsecured.", ShipSystems, Caution, CautionBeep, 25.0),
        // Flight / Quantum Ops
        mk("quantum_exit", "Exiting Quantum", "Exiting quantum.", FlightOps, Info, QuantumChime, 10.0),
        mk("quantum_spooled", "Quantum Spooled", "Quantum spooled.", FlightOps, Info, QuantumChime, 15.0),
        mk("mode_nav_warning", "NAV Mode (Shields Off)", "Nav mode. Shields offline.", FlightOps, Info, ModePip, 3.0),
        mk("mode_scm_ready", "SCM Combat Mode", "Combat mode.", FlightOps, Info, ModePip, 3.0),
        // Flight Vitals & Environment
        mk("bingo_fuel", "Bingo Hydrogen Fuel", "Bingo fuel.", FlightVitals, Warning, MasterCaution, 30.0),
        mk("quantum_fuel_low", "Quantum Fuel Low", "Caution. Quantum fuel low.", FlightVitals, Caution, CautionBeep, 45.0),
        mk("high_g", "Over-G Warning", "Over G.", FlightVitals, Warning, CautionBeep, 9.0),
        mk("oxygen_low", "Suit Oxygen Critical", "Warning. Oxygen critical.", FlightVitals, Critical, MasterWarning, 15.0),
        mk("health_critical", "Suit Health Critical", "Warning! Medical emergency!", FlightVitals, Critical, BiosignPulse, 18.0),
        mk("radiation_high", "Radiation Hazard", "Warning. Radiation hazard.", FlightVitals, Warning, BiosignPulse, 20.0),
        mk("temp_extreme", "Extreme Temperature", "Caution. Extreme temperature.", FlightVitals, Caution, BiosignPulse, 30.0),
        mk("sustenance_low", "Sustenance Low", "Advisory. Sustenance low.", FlightVitals, Info, CautionBeep, 180.0),
        // Tactical Intel
        mk("bolo_kos", "Hostile BOLO Contact", "Alert. Hostile BOLO contact detected.", TacticalIntel, Critical, TacticalChime, 18.0),
        mk("crimestat_active", "Crimestat Active", "Alert. Crimestat active.", TacticalIntel, Warning, TacticalChime, 20.0),
        mk("pyam_opening", "PYAM Exec Hangar", "Advisory. Executive hangar window opening.", TacticalIntel, Info, TacticalChime, 30.0),
        mk("timer_complete", "Mission Timer Complete", "Advisory. Mission timer complete.", TacticalIntel, Info, TacticalChime, 5.0),
        // Squad & Combat Events
        mk("squad_down", "Friendly Downed", "Alert. Friendly down.", SquadEvents, Warning, SquadDown, 8.0),
        mk("squad_kia", "Friendly KIA", "Warning. Friendly lost.", SquadEvents, Critical, SquadKia, 10.0),
        mk("kill_confirm", "Kill Confirmed", "Splash.", SquadEvents, Info, KillConfirm, 2.5),
        // System
        mk("voice_online", "Voice System Self-Test", "Aegis flight warning system online.", System, Info, TacticalChime, 0.5),
    ]
}

// =============================================================================
// Procedural Fighter-Jet Warning Tone & Composite 16-bit PCM WAV Builder
// =============================================================================

pub fn synthesize_warning_tone_pcm(tone: ScWarningToneKind, sample_rate: u32) -> Vec<i16> {
    let mut out = Vec::new();
    let add_seg = |buf: &mut Vec<i16>, f1: f64, f2: f64, dur: f64, amp: f64| {
        let n = ((sample_rate as f64) * dur).round() as usize;
        if n == 0 {
            return;
        }
        let ramp = 1.max((n / 4).min(((sample_rate as f64) * 0.007) as usize));
        for i in 0..n {
            let t = (i as f64) / (sample_rate as f64);
            let env = if i < ramp {
                (i as f64) / (ramp as f64)
            } else if i >= n - ramp {
                ((n - 1 - i) as f64) / (ramp as f64)
            } else {
                1.0
            };
            let wave = if f2 > 0.0 {
                0.72 * (2.0 * PI * f1 * t).sin() + 0.28 * (2.0 * PI * f2 * t).sin()
            } else {
                (2.0 * PI * f1 * t).sin()
            };
            let sample = (wave * amp * env * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
            buf.push(sample);
        }
    };
    let add_gap = |buf: &mut Vec<i16>, dur: f64| {
        let n = ((sample_rate as f64) * dur).round() as usize;
        buf.resize(buf.len() + n, 0i16);
    };

    match tone {
        ScWarningToneKind::None => {}
        ScWarningToneKind::CautionBeep => add_seg(&mut out, 1040.0, 2080.0, 0.085, 0.30),
        ScWarningToneKind::MasterCaution => {
            add_seg(&mut out, 800.0, 0.0, 0.065, 0.34);
            add_seg(&mut out, 1500.0, 0.0, 0.065, 0.34);
            add_seg(&mut out, 800.0, 0.0, 0.065, 0.34);
            add_seg(&mut out, 1500.0, 0.0, 0.065, 0.34);
        }
        ScWarningToneKind::MasterWarning => {
            add_seg(&mut out, 920.0, 1840.0, 0.085, 0.40);
            add_gap(&mut out, 0.025);
            add_seg(&mut out, 920.0, 1840.0, 0.085, 0.40);
            add_gap(&mut out, 0.025);
            add_seg(&mut out, 1180.0, 2360.0, 0.095, 0.42);
        }
        ScWarningToneKind::GpwsWhoop => {
            for _ in 0..2 {
                let n = ((sample_rate as f64) * 0.165).round() as usize;
                let ramp = 1.max((n / 4).min(((sample_rate as f64) * 0.007) as usize));
                let mut phase = 0.0f64;
                for i in 0..n {
                    let frac = (i as f64) / (n as f64);
                    let freq = 480.0 + (1220.0 - 480.0) * frac * frac;
                    phase += 2.0 * PI * freq / (sample_rate as f64);
                    let env = if i < ramp {
                        (i as f64) / (ramp as f64)
                    } else if i >= n - ramp {
                        ((n - 1 - i) as f64) / (ramp as f64)
                    } else {
                        1.0
                    };
                    let w = (0.78 * phase.sin() + 0.22 * (2.0 * phase).sin()) * 0.42 * env;
                    out.push((w * 32767.0).round().clamp(-32768.0, 32767.0) as i16);
                }
                add_gap(&mut out, 0.025);
            }
        }
        ScWarningToneKind::RwrLock => {
            add_seg(&mut out, 1320.0, 2640.0, 0.070, 0.32);
            add_gap(&mut out, 0.030);
            add_seg(&mut out, 1320.0, 2640.0, 0.070, 0.32);
        }
        ScWarningToneKind::RwrMissile => {
            for idx in 0..4 {
                add_seg(&mut out, 2150.0, 1075.0, 0.055, 0.42);
                if idx < 3 {
                    add_gap(&mut out, 0.022);
                }
            }
        }
        ScWarningToneKind::DepletedBeep => {
            add_seg(&mut out, 980.0, 0.0, 0.075, 0.32);
            add_gap(&mut out, 0.020);
            add_seg(&mut out, 620.0, 0.0, 0.110, 0.34);
        }
        ScWarningToneKind::TacticalChime => {
            add_seg(&mut out, 784.0, 1568.0, 0.080, 0.28);
            add_seg(&mut out, 1046.5, 2093.0, 0.115, 0.30);
        }
        ScWarningToneKind::FaultBuzz => {
            for idx in 0..3 {
                add_seg(&mut out, 520.0, 1040.0, 0.048, 0.34);
                if idx < 2 {
                    add_gap(&mut out, 0.022);
                }
            }
        }
        ScWarningToneKind::QuantumChime => {
            add_seg(&mut out, 523.25, 1046.5, 0.095, 0.24);
            add_gap(&mut out, 0.015);
            add_seg(&mut out, 659.25, 1318.5, 0.145, 0.26);
        }
        ScWarningToneKind::ModePip => {
            add_seg(&mut out, 1480.0, 740.0, 0.045, 0.22);
        }
        ScWarningToneKind::SquadDown => {
            add_seg(&mut out, 690.0, 1380.0, 0.065, 0.32);
            add_gap(&mut out, 0.024);
            add_seg(&mut out, 550.0, 1100.0, 0.085, 0.34);
        }
        ScWarningToneKind::SquadKia => {
            add_seg(&mut out, 460.0, 920.0, 0.085, 0.38);
            add_gap(&mut out, 0.022);
            add_seg(&mut out, 370.0, 740.0, 0.130, 0.40);
        }
        ScWarningToneKind::KillConfirm => {
            add_seg(&mut out, 880.0, 1760.0, 0.055, 0.26);
            add_gap(&mut out, 0.018);
            add_seg(&mut out, 1318.5, 2637.0, 0.075, 0.28);
        }
        ScWarningToneKind::BiosignPulse => {
            add_seg(&mut out, 940.0, 0.0, 0.060, 0.32);
            add_gap(&mut out, 0.035);
            add_seg(&mut out, 940.0, 0.0, 0.060, 0.36);
        }
    }
    out
}

/// Parses a 16-bit PCM WAV, optionally prepends the synthesized fighter-jet tone + 45ms gap,
/// scales by `volume_percent`, and emits a valid RIFF WAVE byte buffer.
pub fn try_build_composite_wav(
    voice_wav_bytes: &[u8],
    tone: ScWarningToneKind,
    volume_percent: i32,
) -> Option<Vec<u8>> {
    if voice_wav_bytes.len() < 44 || &voice_wav_bytes[0..4] != b"RIFF" || &voice_wav_bytes[8..12] != b"WAVE" {
        return None;
    }

    let gain = ((volume_percent as f64) / 100.0).clamp(0.0, 1.25);
    let mut pos = 12usize;
    let mut channels = 1u16;
    let mut sample_rate = 24000u32;
    let mut bits_per_sample = 16u16;
    let mut data_offset = 0usize;
    let mut data_len = 0usize;

    while pos + 8 <= voice_wav_bytes.len() {
        let chunk_id = &voice_wav_bytes[pos..pos + 4];
        let chunk_sz = u32::from_le_bytes([
            voice_wav_bytes[pos + 4],
            voice_wav_bytes[pos + 5],
            voice_wav_bytes[pos + 6],
            voice_wav_bytes[pos + 7],
        ]) as usize;
        let body_start = pos + 8;
        if body_start + chunk_sz > voice_wav_bytes.len() {
            break;
        }
        if chunk_id == b"fmt " && chunk_sz >= 16 {
            let fmt_tag = u16::from_le_bytes([voice_wav_bytes[body_start], voice_wav_bytes[body_start + 1]]);
            if fmt_tag != 1 {
                return None;
            }
            channels = u16::from_le_bytes([voice_wav_bytes[body_start + 2], voice_wav_bytes[body_start + 3]]);
            sample_rate = u32::from_le_bytes([
                voice_wav_bytes[body_start + 4],
                voice_wav_bytes[body_start + 5],
                voice_wav_bytes[body_start + 6],
                voice_wav_bytes[body_start + 7],
            ]);
            bits_per_sample = u16::from_le_bytes([voice_wav_bytes[body_start + 14], voice_wav_bytes[body_start + 15]]);
        } else if chunk_id == b"data" {
            data_offset = body_start;
            data_len = chunk_sz;
            break;
        }
        pos = body_start + chunk_sz + (chunk_sz & 1);
    }

    if data_offset == 0 || bits_per_sample != 16 || channels == 0 {
        return None;
    }

    if tone == ScWarningToneKind::None {
        // Preserve exact byte layout & length while scaling 16-bit PCM samples in-place!
        let mut cloned = voice_wav_bytes.to_vec();
        for chunk in cloned[data_offset..data_offset + data_len].chunks_exact_mut(2) {
            let s = i16::from_le_bytes([chunk[0], chunk[1]]);
            let scaled = ((s as f64) * gain).round().clamp(-32768.0, 32767.0) as i16;
            let b = scaled.to_le_bytes();
            chunk[0] = b[0];
            chunk[1] = b[1];
        }
        return Some(cloned);
    }

    let mono_tone = synthesize_warning_tone_pcm(tone, sample_rate);
    let gap_frames = ((sample_rate as f64) * 0.045).round() as usize;
    let ch = channels as usize;
    let prefix_bytes_len = (mono_tone.len() + gap_frames) * ch * 2;
    let total_data_len = prefix_bytes_len + data_len;

    let mut out = Vec::with_capacity(44 + total_data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + total_data_len) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    let byte_rate = sample_rate * (channels as u32) * 2;
    let block_align = channels * 2;
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(total_data_len as u32).to_le_bytes());

    for s in mono_tone {
        let scaled = ((s as f64) * gain).round().clamp(-32768.0, 32767.0) as i16;
        let b = scaled.to_le_bytes();
        for _ in 0..ch {
            out.extend_from_slice(&b);
        }
    }
    out.resize(out.len() + gap_frames * ch * 2, 0u8);

    for chunk in voice_wav_bytes[data_offset..data_offset + data_len].chunks_exact(2) {
        let s = i16::from_le_bytes([chunk[0], chunk[1]]);
        let scaled = ((s as f64) * gain).round().clamp(-32768.0, 32767.0) as i16;
        out.extend_from_slice(&scaled.to_le_bytes());
    }
    Some(out)
}

pub fn build_standalone_tone_wav(tone: ScWarningToneKind, volume_percent: i32) -> Option<Vec<u8>> {
    if tone == ScWarningToneKind::None {
        return None;
    }
    let sr = 24000u32;
    let pcm = synthesize_warning_tone_pcm(tone, sr);
    if pcm.is_empty() {
        return None;
    }
    let gain = ((volume_percent as f64) / 100.0).clamp(0.0, 1.25);
    let data_len = pcm.len() * 2;
    let mut out = Vec::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sr.to_le_bytes());
    out.extend_from_slice(&(sr * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for s in pcm {
        let scaled = ((s as f64) * gain).round().clamp(-32768.0, 32767.0) as i16;
        out.extend_from_slice(&scaled.to_le_bytes());
    }
    Some(out)
}

// =============================================================================
// Hysteresis Engine & WASAPI Audio Playback Worker
// =============================================================================

const MAX_RECENT_CUES: usize = 12;

#[derive(Default)]
struct HysteresisState {
    last_vehicle_key: String,
    last_cue_times: HashMap<&'static str, DateTime<Utc>>,
    bolo_handle_times: HashMap<String, DateTime<Utc>>,
    recent_cues: VecDeque<ScTriggeredVoiceCue>,
    last_critical_combat_utc: Option<DateTime<Utc>>,

    oxy_armed: bool,
    oxy_latched: bool,
    health_armed: bool,
    health_latched: bool,
    rad_latched: bool,
    temp_latched: bool,
    sust_armed: bool,
    sust_latched: bool,
    prev_crime_stat: u32,

    prev_misl_state: String,
    hull_warn_latched: bool,
    hull_latched: bool,

    shields_armed: bool,
    shields_latched: bool,
    shield_faces_armed: bool,
    shield_face_latched: [bool; 4],

    decoys_armed: bool,
    decoys_latched: bool,
    noise_armed: bool,
    noise_latched: bool,

    boost_armed: bool,
    boost_low_latched: bool,
    boost_crit_latched: bool,
    boost_dep_latched: bool,

    prev_ann_thr: String,
    prev_ann_pwr: String,
    prev_ann_cool: String,
    prev_ann_wpn: String,
    door_latched: bool,

    prev_qt_state: String,
    qt_spooled_latched: bool,
    prev_master_mode: String,

    was_airborne: bool,
    sink_latched: bool,
    alt_low_latched: bool,
    gear_latched: bool,

    h2_armed: bool,
    h2_latched: bool,
    qf_armed: bool,
    qf_latched: bool,
    high_g_latched: bool,
}

impl HysteresisState {
    fn reset_all(&mut self) {
        let bolo = std::mem::take(&mut self.bolo_handle_times);
        let cues = std::mem::take(&mut self.last_cue_times);
        let recent = std::mem::take(&mut self.recent_cues);
        *self = Self::default();
        self.bolo_handle_times = bolo;
        self.last_cue_times = cues;
        self.recent_cues = recent;
    }

    fn reset_vehicle(&mut self) {
        self.prev_misl_state.clear();
        self.hull_warn_latched = false;
        self.hull_latched = false;
        self.shields_armed = false;
        self.shields_latched = false;
        self.shield_faces_armed = false;
        self.shield_face_latched = [false; 4];
        self.decoys_armed = false;
        self.decoys_latched = false;
        self.noise_armed = false;
        self.noise_latched = false;
        self.boost_armed = false;
        self.boost_low_latched = false;
        self.boost_crit_latched = false;
        self.boost_dep_latched = false;
        self.prev_ann_thr.clear();
        self.prev_ann_pwr.clear();
        self.prev_ann_cool.clear();
        self.prev_ann_wpn.clear();
        self.door_latched = false;
        self.prev_qt_state.clear();
        self.qt_spooled_latched = false;
        self.prev_master_mode.clear();
        self.was_airborne = false;
        self.sink_latched = false;
        self.alt_low_latched = false;
        self.gear_latched = false;
        self.h2_armed = false;
        self.h2_latched = false;
        self.qf_armed = false;
        self.qf_latched = false;
        self.high_g_latched = false;
    }
}

struct QueuedAudioItem {
    priority: ScVoiceCuePriority,
    queued_at: DateTime<Utc>,
    wav_bytes: Vec<u8>,
}

pub struct ScVoiceCueService {
    settings_fn: Arc<dyn Fn() -> ScVoiceCueSettings + Send + Sync>,
    catalog_map: HashMap<&'static str, ScVoiceCueDefinition>,
    state: Mutex<HysteresisState>,
    audio_queue: Arc<(Mutex<VecDeque<QueuedAudioItem>>, Condvar)>,
    active_interrupt: Arc<AtomicBool>,
    active_priority: Arc<AtomicU8>,
    disposed: Arc<AtomicBool>,
    enable_hardware_playback: bool,
}

impl ScVoiceCueService {
    pub fn new<F>(settings_fn: F, enable_hardware_playback: bool) -> Arc<Self>
    where
        F: Fn() -> ScVoiceCueSettings + Send + Sync + 'static,
    {
        let mut catalog_map = HashMap::new();
        for def in get_voice_cue_catalog() {
            catalog_map.insert(def.id, def);
        }
        let audio_queue = Arc::new((Mutex::new(VecDeque::new()), Condvar::new()));
        let active_interrupt = Arc::new(AtomicBool::new(false));
        let active_priority = Arc::new(AtomicU8::new(0));
        let disposed = Arc::new(AtomicBool::new(false));

        if enable_hardware_playback {
            let q = Arc::clone(&audio_queue);
            let intr = Arc::clone(&active_interrupt);
            let ap = Arc::clone(&active_priority);
            let d = Arc::clone(&disposed);
            thread::Builder::new()
                .name("AegisWasapiBetty".into())
                .spawn(move || wasapi_playback_worker(q, intr, ap, d))
                .ok();
        }

        Arc::new(Self {
            settings_fn: Arc::new(settings_fn),
            catalog_map,
            state: Mutex::new(HysteresisState::default()),
            audio_queue,
            active_interrupt,
            active_priority,
            disposed,
            enable_hardware_playback,
        })
    }

    pub fn get_catalog() -> Vec<ScVoiceCueDefinition> {
        get_voice_cue_catalog()
    }

    pub fn recent_triggered_cues(&self) -> Vec<ScTriggeredVoiceCue> {
        self.state
            .lock()
            .map(|g| g.recent_cues.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn play_tone_only(&self, tone: ScWarningToneKind) {
        if !self.enable_hardware_playback {
            return;
        }
        let cfg = (self.settings_fn)();
        if !cfg.enabled {
            return;
        }
        if let Some(wav) = build_standalone_tone_wav(tone, cfg.volume_percent) {
            self.enqueue_wav(ScVoiceCuePriority::Warning, Utc::now(), wav);
        }
    }

    pub fn trigger_cue_by_id(
        &self,
        id: &str,
        context_detail: &str,
        now: DateTime<Utc>,
        force_play_when_muted: bool,
    ) -> Option<ScTriggeredVoiceCue> {
        let def = self.catalog_map.get(id)?.clone();
        let cfg = (self.settings_fn)();
        if !force_play_when_muted {
            if !cfg.enabled {
                return None;
            }
            if cfg
                .disabled_cue_ids
                .iter()
                .any(|d| d.eq_ignore_ascii_case(def.id))
            {
                return None;
            }
            if def.id == "kill_confirm" && !cfg.kill_confirm_enabled {
                return None;
            }
            if def.id == "sustenance_low" && !cfg.sustenance_warnings_enabled {
                return None;
            }
            let cat_ok = match def.category {
                ScVoiceCueCategory::AltitudeGpws => cfg.altitude_gpws_enabled,
                ScVoiceCueCategory::BoostAfterburner => cfg.boost_warnings_enabled,
                ScVoiceCueCategory::CombatAnnunciators => cfg.combat_warnings_enabled,
                ScVoiceCueCategory::ShipSystems => cfg.ship_systems_enabled,
                ScVoiceCueCategory::FlightOps => cfg.flight_ops_enabled,
                ScVoiceCueCategory::FlightVitals => cfg.flight_vitals_enabled,
                ScVoiceCueCategory::TacticalIntel => cfg.tactical_intel_enabled,
                ScVoiceCueCategory::SquadEvents => cfg.squad_events_enabled,
                ScVoiceCueCategory::System => true,
            };
            if !cat_ok {
                return None;
            }
        }

        if let Ok(mut g) = self.state.lock() {
            if !force_play_when_muted {
                if cfg.suppress_info_in_combat
                    && def.priority == ScVoiceCuePriority::Info
                    && def.category != ScVoiceCueCategory::System
                {
                    if let Some(last_crit) = g.last_critical_combat_utc {
                        if (now - last_crit).num_milliseconds() < 8_000 {
                            return None;
                        }
                    }
                }
                if let Some(prev) = g.last_cue_times.get(def.id) {
                    let el = (now - *prev).num_milliseconds() as f64 / 1000.0;
                    if el < def.cooldown_seconds {
                        return None;
                    }
                }
            }
            g.last_cue_times.insert(def.id, now);
            if matches!(def.id, "pull_up" | "missile_inbound" | "hull_critical") {
                g.last_critical_combat_utc = Some(now);
            }
        }

        let triggered = ScTriggeredVoiceCue {
            definition: def.clone(),
            context_detail: context_detail.to_string(),
            triggered_utc: now,
        };

        if let Ok(mut g) = self.state.lock() {
            while g.recent_cues.len() >= MAX_RECENT_CUES {
                g.recent_cues.pop_back();
            }
            g.recent_cues.push_front(triggered.clone());
        }

        if self.enable_hardware_playback {
            let is_mode_switch_default_tone_only =
                matches!(def.id, "mode_nav_warning" | "mode_scm_ready")
                    && !cfg.mode_switch_voice_enabled;
            let force_tone_only = is_mode_switch_default_tone_only
                || cfg
                    .tone_only_cue_ids
                    .iter()
                    .any(|t| t.eq_ignore_ascii_case(def.id));

            if force_tone_only {
                let tone = if def.tone == ScWarningToneKind::None {
                    ScWarningToneKind::CautionBeep
                } else {
                    def.tone
                };
                if let Some(wav) = build_standalone_tone_wav(tone, cfg.volume_percent) {
                    self.enqueue_wav(def.priority, now, wav);
                }
            } else {
                let custom_wav = crate::security::dpapi::local_app_data_dir()
                    .join("VerseBar")
                    .join("data")
                    .join("voice_cues")
                    .join(format!("{}.wav", def.id));
                let raw_wav = std::fs::read(&custom_wav)
                    .ok()
                    .or_else(|| embedded_voice_cue_wav(def.id).map(|b| b.to_vec()));
                if let Some(raw) = raw_wav {
                    let tone = if cfg.play_warning_tones {
                        def.tone
                    } else {
                        ScWarningToneKind::None
                    };
                    if let Some(comp) = try_build_composite_wav(&raw, tone, cfg.volume_percent) {
                        self.enqueue_wav(def.priority, now, comp);
                    }
                } else if cfg.play_warning_tones && def.tone != ScWarningToneKind::None {
                    if let Some(wav) = build_standalone_tone_wav(def.tone, cfg.volume_percent) {
                        self.enqueue_wav(def.priority, now, wav);
                    }
                }
            }
        }

        Some(triggered)
    }

    pub fn notify_bolo_kos_detected(&self, handle: &str, now: DateTime<Utc>) -> bool {
        let h_key = handle.trim().to_ascii_lowercase();
        if h_key.is_empty() {
            return false;
        }
        if let Ok(mut g) = self.state.lock() {
            if let Some(prev) = g.bolo_handle_times.get(&h_key) {
                if (now - *prev).num_seconds() < 45 {
                    return false;
                }
            }
            g.bolo_handle_times.insert(h_key, now);
        }
        self.trigger_cue_by_id("bolo_kos", handle, now, false)
            .is_some()
    }

    pub fn notify_squad_casualty(&self, kind: &str, detail: &str) -> bool {
        let cue_id = match kind {
            "dead" => "squad_kia",
            "downed" => "squad_down",
            _ => return false,
        };
        self.trigger_cue_by_id(cue_id, detail, Utc::now(), false)
            .is_some()
    }

    pub fn notify_kill_confirmed(&self, victim: &str, ship: &str) -> bool {
        let detail = if ship.trim().is_empty() {
            victim.to_string()
        } else {
            format!("{} ({})", victim, ship)
        };
        self.trigger_cue_by_id("kill_confirm", &detail, Utc::now(), false)
            .is_some()
    }

    pub fn notify_pyam_window_opening(&self, detail: &str) {
        let _ = self.trigger_cue_by_id("pyam_opening", detail, Utc::now(), false);
    }

    pub fn notify_timer_completed(&self, label: &str) {
        let _ = self.trigger_cue_by_id("timer_complete", label, Utc::now(), false);
    }

    pub fn play_self_test(&self) {
        let _ = self.trigger_cue_by_id("voice_online", "Self-Test", Utc::now(), true);
    }

    pub fn process_telemetry_frame(
        &self,
        frame: &Sc5LiveTelemetryFrame,
        now: DateTime<Utc>,
    ) -> Vec<ScTriggeredVoiceCue> {
        let cfg = (self.settings_fn)();
        let mut fired = Vec::new();

        if !frame.is_connected
            || frame.game_state != "IN_GAME"
            || frame.event_names.iter().any(|e| e == "ACTOR_DEAD")
        {
            if let Ok(mut g) = self.state.lock() {
                g.reset_all();
            }
            return fired;
        }

        if frame.menu_open || frame.event_names.iter().any(|e| e == "ACTOR_DOWNED") {
            return fired;
        }

        let veh_key = if frame.has_vehicle {
            format!("{}|{}", frame.vehicle_class_name, frame.vehicle_name)
        } else {
            String::new()
        };

        let mut to_emit: Vec<(&'static str, String)> = Vec::new();
        {
            let Ok(mut g) = self.state.lock() else {
                return fired;
            };
            if g.last_vehicle_key != veh_key {
                g.last_vehicle_key = veh_key;
                g.reset_vehicle();
            }

            // 1. Suit Oxygen, Health, Radiation, Temperature, Sustenance & Crimestat (all roles)
            let oxy_thresh = cfg.oxygen_low_pct.clamp(5.0, 80.0);
            if let Some(oxy) = frame.actor_oxygen_pct {
                if oxy > oxy_thresh + 5.0 {
                    g.oxy_armed = true;
                }
                if g.oxy_armed && !g.oxy_latched && oxy > 0.0 && oxy <= oxy_thresh {
                    g.oxy_latched = true;
                    to_emit.push(("oxygen_low", format!("O2 {:.0}%", oxy)));
                } else if g.oxy_latched && oxy >= (oxy_thresh + 12.0).min(98.0) {
                    g.oxy_latched = false;
                }
            }

            let hp_thresh = cfg.actor_health_critical_pct.clamp(10.0, 75.0);
            if let Some(hp) = frame.actor_health_pct {
                if hp > hp_thresh + 10.0 {
                    g.health_armed = true;
                }
                if g.health_armed && !g.health_latched && hp > 0.1 && hp <= hp_thresh {
                    g.health_latched = true;
                    to_emit.push(("health_critical", format!("HP {:.0}%", hp)));
                } else if g.health_latched && hp >= (hp_thresh + 15.0).min(98.0) {
                    g.health_latched = false;
                }
            }

            let rad_thresh = cfg.radiation_warning_rate.clamp(0.1, 100.0);
            if let Some(rad) = frame.radiation_rate {
                if !g.rad_latched && rad >= rad_thresh {
                    g.rad_latched = true;
                    to_emit.push(("radiation_high", format!("{:.2} rad/s", rad)));
                } else if g.rad_latched && rad < rad_thresh * 0.55 {
                    g.rad_latched = false;
                }
            }

            if let Some(temp) = frame.actor_body_temp_c {
                if !g.temp_latched && (temp < 34.5 || temp > 40.5) {
                    g.temp_latched = true;
                    to_emit.push(("temp_extreme", format!("{:.1}°C", temp)));
                } else if g.temp_latched && (35.8..=38.8).contains(&temp) {
                    g.temp_latched = false;
                }
            }

            let sust_thresh = cfg.sustenance_low_pct.clamp(5.0, 50.0);
            let min_sust = match (frame.actor_hunger_pct, frame.actor_thirst_pct) {
                (Some(h), Some(t)) => Some(h.min(t)),
                (Some(h), None) => Some(h),
                (None, Some(t)) => Some(t),
                (None, None) => None,
            };
            if let Some(s) = min_sust {
                if s > sust_thresh + 5.0 {
                    g.sust_armed = true;
                }
                if g.sust_armed && !g.sust_latched && s > 0.0 && s <= sust_thresh {
                    g.sust_latched = true;
                    to_emit.push(("sustenance_low", format!("{:.0}%", s)));
                } else if g.sust_latched && s >= sust_thresh + 12.0 {
                    g.sust_latched = false;
                }
            }

            if frame.crime_stat > g.prev_crime_stat {
                to_emit.push(("crimestat_active", format!("CS {}", frame.crime_stat)));
            }
            g.prev_crime_stat = frame.crime_stat;

            if frame.has_vehicle {
                let is_passenger_or_gunner =
                    frame.crew_role == "GUNNER" || frame.crew_role == "CREW";
                let in_qt =
                    frame.quantum_state == "TRAVELING" || frame.quantum_state == "COOLDOWN";
                let is_spacecraft =
                    frame.vehicle_type.is_empty() || frame.vehicle_type == "SPACESHIP";

                // 2. RWR Missile Annunciator
                let misl = frame
                    .annunciators
                    .get("misl")
                    .map(String::as_str)
                    .unwrap_or("—");
                if misl == "CRIT" {
                    g.last_critical_combat_utc = Some(now);
                    to_emit.push(("missile_inbound", "RWR CRIT".to_string()));
                } else if misl == "WARN"
                    && g.prev_misl_state != "WARN"
                    && g.prev_misl_state != "CRIT"
                {
                    to_emit.push(("missile_lock", "RWR LOCK".to_string()));
                }
                g.prev_misl_state = misl.to_string();

                // 3. Hull Compromised -> Critical
                let hull_crit_t = cfg.hull_critical_pct.clamp(5.0, 85.0);
                let hull_warn_t = cfg.hull_warning_pct.clamp((hull_crit_t + 5.0).min(95.0), 95.0);
                if let Some(hull) = frame.hull_pct {
                    if !g.hull_latched && hull > 0.1 && hull <= hull_crit_t {
                        g.hull_latched = true;
                        g.hull_warn_latched = true;
                        to_emit.push(("hull_critical", format!("Hull {:.0}%", hull)));
                    } else if !g.hull_warn_latched && hull > hull_crit_t && hull <= hull_warn_t {
                        g.hull_warn_latched = true;
                        to_emit.push(("hull_warning", format!("Hull {:.0}%", hull)));
                    }
                    if g.hull_latched && hull >= (hull_crit_t + 12.0).min(99.0) {
                        g.hull_latched = false;
                    }
                    if g.hull_warn_latched && hull >= (hull_warn_t + 15.0).min(99.0) {
                        g.hull_warn_latched = false;
                    }
                }

                // 4. Shields Down & Individual Shield Face Breach (NAV & ShieldGenerator-off guard)
                if frame.master_mode == "NAV" || !frame.power.shield_generators {
                    g.shields_armed = false;
                    g.shields_latched = false;
                    g.shield_faces_armed = false;
                    g.shield_face_latched = [false; 4];
                } else {
                    if let Some(sh) = frame.shield_overall_pct {
                        if sh >= 20.0 {
                            g.shields_armed = true;
                        }
                        if g.shields_armed && !g.shields_latched && sh <= 5.0 {
                            g.shields_latched = true;
                            to_emit.push(("shields_down", format!("Shields {:.0}%", sh)));
                        } else if g.shields_latched && sh >= 25.0 {
                            g.shields_latched = false;
                        }
                    }

                    if !frame.shield_faces_pct.is_empty() && !g.shields_latched {
                        if frame.shield_faces_pct.iter().any(|&v| v >= 25.0) {
                            g.shield_faces_armed = true;
                        }
                        if g.shield_faces_armed {
                            let face_names = ["FRONT", "REAR", "LEFT", "RIGHT"];
                            let mut breach_name = None;
                            for (i, &pct) in frame.shield_faces_pct.iter().take(4).enumerate() {
                                if !g.shield_face_latched[i] && pct <= 2.0 {
                                    g.shield_face_latched[i] = true;
                                    if breach_name.is_none() {
                                        breach_name = Some(face_names[i]);
                                    }
                                } else if g.shield_face_latched[i] && pct >= 25.0 {
                                    g.shield_face_latched[i] = false;
                                }
                            }
                            if let Some(face) = breach_name {
                                to_emit.push(("shield_face_down", format!("{} 0%", face)));
                            }
                        }
                    }
                }

                // 4b. Ship System Annunciator Faults (edge-triggered on entering WARN/CRIT)
                let check_fault = |prev: &mut String, cur: &str, cue_id: &'static str, label: &str, out: &mut Vec<(&'static str, String)>| {
                    let is_bad = cur == "WARN" || cur == "CRIT";
                    let was_bad = prev.as_str() == "WARN" || prev.as_str() == "CRIT";
                    if is_bad && !was_bad {
                        out.push((cue_id, format!("{} {}", label, cur)));
                    }
                    prev.clear();
                    prev.push_str(cur);
                };
                if let Some(v) = frame.annunciators.get("thr") {
                    check_fault(&mut g.prev_ann_thr, v, "sys_fault_thrusters", "THR", &mut to_emit);
                }
                if let Some(v) = frame.annunciators.get("pwr") {
                    check_fault(&mut g.prev_ann_pwr, v, "sys_fault_power", "PWR", &mut to_emit);
                }
                if let Some(v) = frame.annunciators.get("cool") {
                    check_fault(&mut g.prev_ann_cool, v, "sys_fault_coolers", "COOL", &mut to_emit);
                }
                if let Some(v) = frame.annunciators.get("wpn") {
                    check_fault(&mut g.prev_ann_wpn, v, "sys_fault_weapons", "WPN", &mut to_emit);
                }

                // 5. Over-G (all vehicle roles)
                let g_thresh = cfg.high_g_threshold.clamp(4.0, 20.0);
                if let Some(g_cur) = frame.g_current {
                    if !g.high_g_latched && g_cur.abs() >= g_thresh {
                        g.high_g_latched = true;
                        to_emit.push(("high_g", format!("{:.1} G", g_cur)));
                    } else if g.high_g_latched && g_cur.abs() <= (g_thresh - 2.0).max(2.0) {
                        g.high_g_latched = false;
                    }
                }

                // Pilot-only cues
                if !is_passenger_or_gunner {
                    // 5b. Master Mode Transitions (SCM <-> NAV)
                    let mm = frame.master_mode.as_str();
                    if !g.prev_master_mode.is_empty() && g.prev_master_mode != mm {
                        if g.prev_master_mode == "SCM" && mm == "NAV" {
                            to_emit.push(("mode_nav_warning", "SCM → NAV".to_string()));
                        } else if g.prev_master_mode == "NAV" && mm == "SCM" {
                            to_emit.push(("mode_scm_ready", "NAV → SCM".to_string()));
                        }
                    }
                    if mm == "SCM" || mm == "NAV" || mm == "STEALTH" {
                        g.prev_master_mode = mm.to_string();
                    }

                    // 5c. Quantum Travel Awareness
                    let qt = frame.quantum_state.as_str();
                    if g.prev_qt_state == "TRAVELING"
                        && matches!(qt, "COOLDOWN" | "IDLE" | "OFF")
                    {
                        let dest = if frame.quantum_destination.is_empty() {
                            "Destination".to_string()
                        } else {
                            frame.quantum_destination.clone()
                        };
                        to_emit.push(("quantum_exit", dest));
                    }
                    if qt == "ALIGNING"
                        && frame.quantum_spool_pct >= 99.5
                        && frame.quantum_calibration_pct >= 99.5
                    {
                        if !g.qt_spooled_latched {
                            g.qt_spooled_latched = true;
                            to_emit.push(("quantum_spooled", frame.quantum_destination.clone()));
                        }
                    } else if qt != "ALIGNING" {
                        g.qt_spooled_latched = false;
                    }
                    if !qt.is_empty() && qt != "—" {
                        g.prev_qt_state = qt.to_string();
                    }

                    // 6. Bingo Decoys & Noise
                    let decoy_thresh = cfg.bingo_decoys_count.clamp(0, 25);
                    if frame.has_weapons {
                        if frame.decoy_count > decoy_thresh {
                            g.decoys_armed = true;
                        }
                        if g.decoys_armed && !g.decoys_latched && frame.decoy_count <= decoy_thresh
                        {
                            g.decoys_latched = true;
                            to_emit.push(("bingo_decoys", format!("{} decoys", frame.decoy_count)));
                        } else if g.decoys_latched && frame.decoy_count > decoy_thresh + 2 {
                            g.decoys_latched = false;
                        }

                        let noise_thresh = cfg.bingo_noise_count.clamp(0, 20);
                        if frame.noise_count > noise_thresh {
                            g.noise_armed = true;
                        }
                        if g.noise_armed && !g.noise_latched && frame.noise_count <= noise_thresh {
                            g.noise_latched = true;
                            to_emit.push(("bingo_noise", format!("{} noise", frame.noise_count)));
                        } else if g.noise_latched && frame.noise_count > noise_thresh + 2 {
                            g.noise_latched = false;
                        }
                    }

                    // 7. Afterburner / Boost Low -> Critical -> Depleted
                    let boost_low_t = cfg.boost_low_pct.clamp(10.0, 60.0);
                    let boost_crit_t = cfg.boost_critical_pct.clamp(3.0, boost_low_t - 3.0);
                    if let Some(boost) = frame.boost_reserves_pct {
                        if boost > boost_low_t || frame.boost_engaged {
                            g.boost_armed = true;
                        }
                        if g.boost_armed {
                            if boost <= 2.0 {
                                if !g.boost_dep_latched {
                                    g.boost_dep_latched = true;
                                    g.boost_crit_latched = true;
                                    g.boost_low_latched = true;
                                    to_emit.push(("boost_depleted", "Boost 0%".to_string()));
                                }
                            } else if frame.boost_critical || boost <= boost_crit_t {
                                if !g.boost_crit_latched {
                                    g.boost_crit_latched = true;
                                    g.boost_low_latched = true;
                                    to_emit.push((
                                        "boost_critical",
                                        format!("Boost {:.0}%", boost),
                                    ));
                                }
                            } else if boost <= boost_low_t && !g.boost_low_latched {
                                g.boost_low_latched = true;
                                to_emit.push(("boost_low", format!("Boost {:.0}%", boost)));
                            }

                            if g.boost_dep_latched && boost >= (boost_crit_t + 5.0).max(15.0) {
                                g.boost_dep_latched = false;
                            }
                            if g.boost_crit_latched
                                && !frame.boost_critical
                                && boost >= boost_crit_t + 10.0
                            {
                                g.boost_crit_latched = false;
                            }
                            if g.boost_low_latched && boost >= boost_low_t + 12.0 {
                                g.boost_low_latched = false;
                            }
                        }
                    }

                    // 8. Planetary GPWS / Altitude / Gear
                    let in_planetary_env =
                        frame.altitude_meters.is_some() || frame.atmospheric_density > 0.002;
                    if is_spacecraft && !in_qt && !frame.is_landed && in_planetary_env {
                        let agl = match (frame.radar_altitude_meters, frame.altitude_meters) {
                            (Some(ra), _) if ra > 0.05 => Some(ra),
                            (_, Some(ba)) if ba > 0.5 => Some(ba),
                            _ => None,
                        };
                        if let Some(agl) = agl {
                            let low_alt_t = cfg.low_altitude_meters.clamp(40.0, 3000.0);
                            let pull_tti_t = cfg.pull_up_tti_seconds.clamp(1.5, 10.0);
                            let max_sink_t = cfg.max_sink_rate_mps.clamp(12.0, 150.0);
                            let vsi = frame.vertical_speed_mps;
                            let gear_down =
                                frame.gear_state == "DOWN" || frame.gear_state == "DEPLOYING";

                            if agl >= (low_alt_t * 0.35).max(45.0) {
                                g.was_airborne = true;
                            }

                            let mut pull_up_fired = false;
                            if agl > 10.0 && vsi < -15.0 && !gear_down && (agl / vsi.abs()) <= pull_tti_t {
                                to_emit.push(("pull_up", format!("AGL {:.0}m VSI {:.0}", agl, vsi)));
                                pull_up_fired = true;
                            }

                            if !pull_up_fired {
                                if !g.sink_latched
                                    && agl > 14.0
                                    && agl <= (low_alt_t * 1.75).max(500.0)
                                    && vsi <= -max_sink_t
                                {
                                    g.sink_latched = true;
                                    to_emit.push(("sink_rate", format!("VSI {:.0} m/s", vsi)));
                                } else if g.sink_latched && vsi > -(max_sink_t * 0.60) {
                                    g.sink_latched = false;
                                }

                                if g.was_airborne
                                    && !gear_down
                                    && !g.alt_low_latched
                                    && agl > 5.0
                                    && agl <= low_alt_t
                                    && (vsi < -2.5 || frame.speed_mps > 45.0)
                                {
                                    g.alt_low_latched = true;
                                    to_emit.push(("altitude_low", format!("AGL {:.0}m", agl)));
                                } else if g.alt_low_latched && (agl >= low_alt_t * 1.30 || gear_down)
                                {
                                    g.alt_low_latched = false;
                                }

                                if !g.gear_latched
                                    && frame.gear_state == "UP"
                                    && (8.0..=85.0).contains(&agl)
                                    && frame.speed_mps < 48.0
                                    && vsi > -22.0
                                    && vsi < -2.5
                                {
                                    g.gear_latched = true;
                                    to_emit.push(("landing_gear", format!("AGL {:.0}m", agl)));
                                } else if g.gear_latched
                                    && (frame.gear_state != "UP" || agl > 130.0)
                                {
                                    g.gear_latched = false;
                                }

                                let door_risk = frame.door_open_state == "OPEN";
                                if !g.door_latched && agl > 25.0 && door_risk {
                                    g.door_latched = true;
                                    to_emit.push(("door_unsecured", format!("Door OPEN AGL {:.0}m", agl)));
                                } else if g.door_latched && !door_risk {
                                    g.door_latched = false;
                                }
                            }
                        }
                    }

                    // 9. Hydrogen & Quantum Fuel
                    let h2_t = cfg.bingo_fuel_pct.clamp(3.0, 50.0);
                    if let Some(h2) = frame.hydrogen_fuel_pct {
                        if h2 > h2_t + 2.0 {
                            g.h2_armed = true;
                        }
                        if g.h2_armed && !g.h2_latched && h2 > 0.0 && h2 <= h2_t {
                            g.h2_latched = true;
                            to_emit.push(("bingo_fuel", format!("H2 {:.0}%", h2)));
                        } else if g.h2_latched && h2 >= h2_t + 10.0 {
                            g.h2_latched = false;
                        }
                    }

                    let qf_t = cfg.quantum_fuel_low_pct.clamp(3.0, 50.0);
                    if let Some(qf) = frame.quantum_fuel_pct {
                        if qf > qf_t + 2.0 {
                            g.qf_armed = true;
                        }
                        if g.qf_armed && !g.qf_latched && qf > 0.0 && qf <= qf_t {
                            g.qf_latched = true;
                            to_emit.push(("quantum_fuel_low", format!("QF {:.0}%", qf)));
                        } else if g.qf_latched && qf >= qf_t + 10.0 {
                            g.qf_latched = false;
                        }
                    }
                }
            }
        }

        for (cue_id, detail) in to_emit {
            if let Some(trig) = self.trigger_cue_by_id(cue_id, &detail, now, false) {
                fired.push(trig);
            }
        }
        fired
    }

    fn enqueue_wav(&self, priority: ScVoiceCuePriority, now: DateTime<Utc>, wav_bytes: Vec<u8>) {
        if let Ok(mut q) = self.audio_queue.0.lock() {
            q.retain(|item| (now - item.queued_at).num_seconds() <= 6);
            if priority == ScVoiceCuePriority::Critical {
                q.retain(|item| item.priority > ScVoiceCuePriority::Caution);
                if self.active_priority.load(Ordering::Relaxed) < ScVoiceCuePriority::Critical as u8
                {
                    self.active_interrupt.store(true, Ordering::SeqCst);
                }
            }
            while q.len() >= 4 {
                // Drop lowest-priority item first (oldest among ties)
                let drop_idx = q
                    .iter()
                    .enumerate()
                    .min_by_key(|(idx, item)| (item.priority, *idx))
                    .map(|(idx, _)| idx)
                    .unwrap_or(0);
                q.remove(drop_idx);
            }
            q.push_back(QueuedAudioItem {
                priority,
                queued_at: now,
                wav_bytes,
            });
            self.audio_queue.1.notify_one();
        }
    }
}

impl Drop for ScVoiceCueService {
    fn drop(&mut self) {
        self.disposed.store(true, Ordering::SeqCst);
        self.active_interrupt.store(true, Ordering::SeqCst);
        self.audio_queue.1.notify_all();
    }
}

fn pop_highest_priority(q: &mut VecDeque<QueuedAudioItem>) -> Option<QueuedAudioItem> {
    if q.is_empty() {
        return None;
    }
    let mut best_idx = 0usize;
    let mut best_prio = q[0].priority;
    for (i, item) in q.iter().enumerate().skip(1) {
        if item.priority > best_prio {
            best_prio = item.priority;
            best_idx = i;
        }
    }
    q.remove(best_idx)
}

fn wasapi_playback_worker(
    queue: Arc<(Mutex<VecDeque<QueuedAudioItem>>, Condvar)>,
    active_interrupt: Arc<AtomicBool>,
    active_priority: Arc<AtomicU8>,
    disposed: Arc<AtomicBool>,
) {
    let mut audio_out: Option<(OutputStream, rodio::OutputStreamHandle)> = None;

    while !disposed.load(Ordering::Relaxed) {
        let next_item = {
            let Ok(guard) = queue.0.lock() else { break };
            let Ok((mut g, _)) = queue
                .1
                .wait_timeout_while(guard, Duration::from_secs(2), |q| {
                    q.is_empty() && !disposed.load(Ordering::Relaxed)
                })
            else {
                continue;
            };
            if disposed.load(Ordering::Relaxed) {
                break;
            }
            pop_highest_priority(&mut g)
        };

        let Some(item) = next_item else {
            continue;
        };
        if (Utc::now() - item.queued_at).num_seconds() > 6 {
            continue;
        }

        active_interrupt.store(false, Ordering::SeqCst);
        active_priority.store(item.priority as u8, Ordering::SeqCst);

        // Reuse the OutputStream on this worker thread; reopen only if missing or errored.
        if audio_out.is_none() {
            match OutputStream::try_default() {
                Ok(pair) => audio_out = Some(pair),
                Err(e) => {
                    eprintln!("[VerseBar][VoiceCues] OutputStream::try_default failed: {}", e);
                    active_priority.store(0, Ordering::SeqCst);
                    continue;
                }
            }
        }

        let sink_res = audio_out
            .as_ref()
            .map(|(_, handle)| Sink::try_new(handle));
        let sink = match sink_res {
            Some(Ok(s)) => s,
            Some(Err(e)) => {
                eprintln!("[VerseBar][VoiceCues] Sink::try_new failed, reopening audio stream: {}", e);
                audio_out = None;
                match OutputStream::try_default() {
                    Ok(pair) => {
                        let retry = Sink::try_new(&pair.1);
                        audio_out = Some(pair);
                        match retry {
                            Ok(s) => s,
                            Err(e2) => {
                                eprintln!("[VerseBar][VoiceCues] Sink::try_new retry failed: {}", e2);
                                active_priority.store(0, Ordering::SeqCst);
                                continue;
                            }
                        }
                    }
                    Err(e2) => {
                        eprintln!("[VerseBar][VoiceCues] OutputStream reopen failed: {}", e2);
                        active_priority.store(0, Ordering::SeqCst);
                        continue;
                    }
                }
            }
            None => {
                active_priority.store(0, Ordering::SeqCst);
                continue;
            }
        };

        match Decoder::new_wav(Cursor::new(item.wav_bytes)) {
            Ok(source) => {
                sink.append(source);
                while !sink.empty()
                    && !disposed.load(Ordering::Relaxed)
                    && !active_interrupt.load(Ordering::Relaxed)
                {
                    thread::sleep(Duration::from_millis(20));
                }
                if active_interrupt.load(Ordering::Relaxed)
                    || disposed.load(Ordering::Relaxed)
                {
                    sink.stop();
                }
            }
            Err(e) => {
                eprintln!("[VerseBar][VoiceCues] Failed to decode WAV cue: {}", e);
            }
        }
        active_priority.store(0, Ordering::SeqCst);
    }
}
