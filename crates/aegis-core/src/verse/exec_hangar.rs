//! Precision PYAM Executive Hangar 5-LED Power Cycle Tracker calibrated to Star Citizen 4.10.3-LIVE
//! (`65m Online + 120m Offline + 279ms drift` per cycle, epoch `2026-11-12T15:01:40.977-04:00`).

use std::fs;
use std::path::Path;

use chrono::{DateTime, FixedOffset, Local, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use crate::security::dpapi::local_app_data_dir;

pub const DESIGN_ONLINE_MIN: i64 = 65;
pub const DESIGN_OFFLINE_MIN: i64 = 120;
pub const DESIGN_CYCLE_MIN: i64 = DESIGN_ONLINE_MIN + DESIGN_OFFLINE_MIN; // 185 min
pub const DESIGN_ONLINE_MS: i64 = DESIGN_ONLINE_MIN * 60 * 1000;
pub const DESIGN_OFFLINE_MS: i64 = DESIGN_OFFLINE_MIN * 60 * 1000;
pub const DESIGN_CYCLE_MS: i64 = DESIGN_CYCLE_MIN * 60 * 1000;
pub const DEFAULT_CYCLE_DRIFT_MS: i64 = 279;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExecHangarPhase {
    OnlineOpen,
    OnlineBlackoutWarning,
    OfflineCharging,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecHangarTransition {
    pub cycle_number: i32,
    pub transition_type: String,
    pub timestamp_local: DateTime<Local>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecHangarSnapshot {
    pub phase: ExecHangarPhase,
    pub is_online: bool,
    pub status_label: String,
    pub short_pill_text: String,
    pub countdown_text: String,
    pub time_remaining_ms: i64,
    pub led_colors: [String; 5],
    pub current_cycle_number: i32,
    pub upcoming_schedule: Vec<ExecHangarTransition>,
}

#[derive(Debug, Clone)]
pub struct ExecutiveHangarService {
    pub initial_open_time: DateTime<FixedOffset>,
    pub cycle_drift_ms: i64,
    pub manual_offset_seconds: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PyamCalibrationOverride {
    #[serde(default)]
    pub initial_open_time_rfc3339: Option<String>,
    #[serde(default)]
    pub cycle_drift_ms: Option<i64>,
    #[serde(default)]
    pub manual_offset_seconds: Option<f64>,
}

impl Default for ExecutiveHangarService {
    fn default() -> Self {
        Self::from_optional_calibration_file(&Self::default_calibration_path())
    }
}

impl ExecutiveHangarService {
    pub fn default_calibration_path() -> std::path::PathBuf {
        local_app_data_dir()
            .join("VerseBar")
            .join("data")
            .join("pyam_calibration.json")
    }

    pub fn from_optional_calibration_file(path: &Path) -> Self {
        let mut svc = Self {
            initial_open_time: Self::default_initial_open_time(),
            cycle_drift_ms: DEFAULT_CYCLE_DRIFT_MS,
            manual_offset_seconds: 0.0,
        };
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(cfg) =
                serde_json::from_str::<PyamCalibrationOverride>(raw.trim_start_matches('\u{feff}'))
            {
                if let Some(ref ts) = cfg.initial_open_time_rfc3339 {
                    if let Ok(parsed) = DateTime::parse_from_rfc3339(ts.trim()) {
                        svc.initial_open_time = parsed;
                    }
                }
                if let Some(drift) = cfg.cycle_drift_ms {
                    svc.cycle_drift_ms = drift;
                }
                if let Some(offset) = cfg.manual_offset_seconds {
                    svc.manual_offset_seconds = offset;
                }
            }
        }
        svc
    }

    pub fn default_initial_open_time() -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339("2026-11-12T15:01:40.977-04:00")
            .expect("valid PYAM initial open timestamp")
    }

    pub fn compute_snapshot(&self) -> ExecHangarSnapshot {
        self.compute_snapshot_at(Utc::now().fixed_offset())
    }

    pub fn compute_snapshot_at(&self, at_time: DateTime<FixedOffset>) -> ExecHangarSnapshot {
        let offset_ms = (self.manual_offset_seconds * 1000.0).round() as i64;
        let now = at_time + TimeDelta::milliseconds(offset_ms);

        let cycle_duration_ms = (DESIGN_CYCLE_MS + self.cycle_drift_ms) as f64;
        let open_duration_ms =
            (cycle_duration_ms * (DESIGN_ONLINE_MS as f64) / (DESIGN_CYCLE_MS as f64)).round();
        let close_duration_ms = cycle_duration_ms - open_duration_ms;

        let elapsed_ms = (now - self.initial_open_time).num_milliseconds() as f64;
        let mut time_in_cycle = elapsed_ms % cycle_duration_ms;
        if time_in_cycle < 0.0 {
            time_in_cycle += cycle_duration_ms;
        }

        let cycle_num = (elapsed_ms / cycle_duration_ms).floor() as i32 + 2;
        let is_online = time_in_cycle < open_duration_ms;

        let remaining_ms_f = if is_online {
            open_duration_ms - time_in_cycle
        } else {
            close_duration_ms - (time_in_cycle - open_duration_ms)
        };
        let remaining_ms = remaining_ms_f.max(0.0).round() as i64;

        let leds = compute_leds(time_in_cycle, open_duration_ms, close_duration_ms);
        let (phase, status_label) = if is_online {
            let is_blackout_final_5m = time_in_cycle >= (60.0 / 65.0) * open_duration_ms;
            if is_blackout_final_5m {
                (
                    ExecHangarPhase::OnlineBlackoutWarning,
                    "ONLINE (5m RESET WARNING!)".to_string(),
                )
            } else {
                (ExecHangarPhase::OnlineOpen, "ONLINE (OPEN)".to_string())
            }
        } else {
            let green_count = leds.iter().filter(|c| c.as_str() == "green").count();
            (
                ExecHangarPhase::OfflineCharging,
                format!("OFFLINE (CHARGING {}/5)", green_count),
            )
        };

        let countdown = format_countdown_ms(remaining_ms);
        let led_dots: String = leds
            .iter()
            .map(|c| match c.as_str() {
                "green" => "🟢",
                "red" => "🔴",
                _ => "⚫",
            })
            .collect();
        let short_pill = if is_online {
            format!("🏛 PYAM OPEN {}", countdown)
        } else {
            format!("🏛 PYAM {} {}", led_dots, countdown)
        };

        let mut upcoming = Vec::with_capacity(6);
        let mut cursor = now + TimeDelta::milliseconds(remaining_ms);
        let mut next_is_online = !is_online;
        for _ in 0..6 {
            let c_elapsed = (cursor - self.initial_open_time).num_milliseconds() as f64;
            let c_num = (c_elapsed / cycle_duration_ms).floor() as i32 + 2;
            upcoming.push(ExecHangarTransition {
                cycle_number: c_num,
                transition_type: if next_is_online {
                    "ONLINE (Opens)".to_string()
                } else {
                    "OFFLINE (Closes)".to_string()
                },
                timestamp_local: cursor.with_timezone(&Local),
            });
            let step_ms = if next_is_online {
                open_duration_ms.round() as i64
            } else {
                close_duration_ms.round() as i64
            };
            cursor += TimeDelta::milliseconds(step_ms);
            next_is_online = !next_is_online;
        }

        ExecHangarSnapshot {
            phase,
            is_online,
            status_label,
            short_pill_text: short_pill,
            countdown_text: countdown,
            time_remaining_ms: remaining_ms,
            led_colors: leds,
            current_cycle_number: cycle_num,
            upcoming_schedule: upcoming,
        }
    }
}

fn compute_leds(time_in_cycle: f64, open_duration_ms: f64, close_duration_ms: f64) -> [String; 5] {
    let mk = |a: &str, b: &str, c: &str, d: &str, e: &str| {
        [
            a.to_string(),
            b.to_string(),
            c.to_string(),
            d.to_string(),
            e.to_string(),
        ]
    };
    if time_in_cycle < open_duration_ms {
        let ratio = time_in_cycle / open_duration_ms;
        if ratio < 12.0 / 65.0 {
            return mk("green", "green", "green", "green", "green");
        }
        if ratio < 24.0 / 65.0 {
            return mk("green", "green", "green", "green", "empty");
        }
        if ratio < 36.0 / 65.0 {
            return mk("green", "green", "green", "empty", "empty");
        }
        if ratio < 48.0 / 65.0 {
            return mk("green", "green", "empty", "empty", "empty");
        }
        if ratio < 60.0 / 65.0 {
            return mk("green", "empty", "empty", "empty", "empty");
        }
        return mk("empty", "empty", "empty", "empty", "empty");
    }

    let off_ratio = (time_in_cycle - open_duration_ms) / close_duration_ms;
    if off_ratio < 1.0 / 5.0 {
        return mk("red", "red", "red", "red", "red");
    }
    if off_ratio < 2.0 / 5.0 {
        return mk("green", "red", "red", "red", "red");
    }
    if off_ratio < 3.0 / 5.0 {
        return mk("green", "green", "red", "red", "red");
    }
    if off_ratio < 4.0 / 5.0 {
        return mk("green", "green", "green", "red", "red");
    }
    mk("green", "green", "green", "green", "red")
}

fn format_countdown_ms(ms: i64) -> String {
    let total_secs = (ms.max(0) / 1000) as i64;
    let total_mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{:02}:{:02}", total_mins, secs)
}
