//! Concurrent ASOP Ship Claim, Refinery, Contested Zone, and PYAM pre-open countdown timers.

use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use rand::rngs::OsRng;
use rand::RngCore;
use regex::Regex;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use super::exec_hangar::ExecutiveHangarService;

static RE_QUICK_TIMER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s)?$").unwrap());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveMissionTimer {
    pub id: String,
    pub label: String,
    pub category: String,
    pub total_duration_secs: u64,
    pub ends_at_utc: DateTime<Utc>,
    pub alert_phone_on_finish: bool,
    pub completed: bool,
}

impl ActiveMissionTimer {
    pub fn remaining_duration(&self) -> Duration {
        let now = Utc::now();
        if self.ends_at_utc > now {
            (self.ends_at_utc - now)
                .to_std()
                .unwrap_or(Duration::ZERO)
        } else {
            Duration::ZERO
        }
    }

    pub fn remaining_text(&self) -> String {
        let total_secs = self.remaining_duration().as_secs();
        let hours = total_secs / 3600;
        let mins = (total_secs % 3600) / 60;
        let secs = total_secs % 60;
        if hours >= 1 {
            format!("{}:{:02}:{:02}", hours, mins, secs)
        } else {
            format!("{:02}:{:02}", mins, secs)
        }
    }
}

#[derive(Debug, Clone)]
pub enum TimerEvent {
    Updated,
    Completed(ActiveMissionTimer),
    PyamAlert { title: String, body: String },
}

pub struct MissionTimerService {
    inner: Mutex<TimerState>,
    exec_hangar: Arc<Mutex<ExecutiveHangarService>>,
    events_tx: broadcast::Sender<TimerEvent>,
}

struct TimerState {
    timers: Vec<ActiveMissionTimer>,
    alert_5m_before_pyam: bool,
    last_alerted_pyam_cycle: i32,
}

impl MissionTimerService {
    pub fn new(exec_hangar: Arc<Mutex<ExecutiveHangarService>>) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel(64);
        Arc::new(Self {
            inner: Mutex::new(TimerState {
                timers: Vec::new(),
                alert_5m_before_pyam: false,
                last_alerted_pyam_cycle: -1,
            }),
            exec_hangar,
            events_tx,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<TimerEvent> {
        self.events_tx.subscribe()
    }

    pub fn exec_hangar(&self) -> Arc<Mutex<ExecutiveHangarService>> {
        Arc::clone(&self.exec_hangar)
    }

    pub fn alert_5m_before_pyam(&self) -> bool {
        self.inner
            .lock()
            .map(|g| g.alert_5m_before_pyam)
            .unwrap_or(false)
    }

    pub fn set_alert_5m_before_pyam(&self, enabled: bool) {
        if let Ok(mut g) = self.inner.lock() {
            g.alert_5m_before_pyam = enabled;
        }
        let _ = self.events_tx.send(TimerEvent::Updated);
    }

    pub fn start_background_ticker(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(1));
            loop {
                interval.tick().await;
                let Some(svc) = weak.upgrade() else {
                    break;
                };
                svc.tick_once();
            }
        });
    }

    pub fn start_timer(
        &self,
        label: &str,
        duration: Duration,
        category: &str,
        alert_phone: bool,
    ) -> ActiveMissionTimer {
        let dur = if duration.is_zero() {
            Duration::from_secs(10)
        } else {
            duration
        };
        let mut id_bytes = [0u8; 4];
        OsRng.fill_bytes(&mut id_bytes);
        let clean_label = if label.trim().is_empty() {
            category.to_string()
        } else {
            label.trim().to_string()
        };
        let timer = ActiveMissionTimer {
            id: hex::encode(id_bytes),
            label: clean_label,
            category: category.to_string(),
            total_duration_secs: dur.as_secs(),
            ends_at_utc: Utc::now() + TimeDelta::from_std(dur).unwrap_or_else(|_| TimeDelta::seconds(10)),
            alert_phone_on_finish: alert_phone,
            completed: false,
        };

        if let Ok(mut g) = self.inner.lock() {
            g.timers.push(timer.clone());
        }
        let _ = self.events_tx.send(TimerEvent::Updated);
        timer
    }

    pub fn cancel_timer(&self, id: &str) {
        let mut removed = false;
        if let Ok(mut g) = self.inner.lock() {
            let before = g.timers.len();
            g.timers.retain(|t| t.id != id);
            removed = g.timers.len() != before;
        }
        if removed {
            let _ = self.events_tx.send(TimerEvent::Updated);
        }
    }

    pub fn clear_completed(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.timers.retain(|t| !t.completed);
        }
        let _ = self.events_tx.send(TimerEvent::Updated);
    }

    pub fn get_timers(&self, include_completed: bool) -> Vec<ActiveMissionTimer> {
        let Ok(g) = self.inner.lock() else {
            return Vec::new();
        };
        let mut out: Vec<ActiveMissionTimer> = g
            .timers
            .iter()
            .filter(|t| include_completed || !t.completed)
            .cloned()
            .collect();
        out.sort_by_key(|t| t.ends_at_utc);
        out
    }

    pub fn try_parse_quick_timer_spec(raw_input: &str) -> Option<(Duration, String)> {
        let s = raw_input.trim();
        if s.is_empty() {
            return None;
        }
        let mut split = s.splitn(2, char::is_whitespace);
        let dur_tok = split.next()?.trim().to_ascii_lowercase();
        let label = split
            .next()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .unwrap_or("Tactical Timer")
            .to_string();

        if let Some(caps) = RE_QUICK_TIMER.captures(&dur_tok) {
            if caps.get(1).is_some() || caps.get(2).is_some() || caps.get(3).is_some() {
                let h: u64 = caps
                    .get(1)
                    .and_then(|m| m.as_str().parse().ok())
                    .unwrap_or(0);
                let m: u64 = caps
                    .get(2)
                    .and_then(|m| m.as_str().parse().ok())
                    .unwrap_or(0);
                let sec: u64 = caps
                    .get(3)
                    .and_then(|m| m.as_str().parse().ok())
                    .unwrap_or(0);
                let total = h * 3600 + m * 60 + sec;
                if total > 0 {
                    return Some((Duration::from_secs(total), label));
                }
            }
        }

        if let Ok(plain_mins) = dur_tok.parse::<f64>() {
            if plain_mins > 0.0 {
                let secs = (plain_mins * 60.0).round() as u64;
                if secs > 0 {
                    return Some((Duration::from_secs(secs), label));
                }
            }
        }

        None
    }

    pub fn tick_once(&self) {
        let now = Utc::now();
        let mut newly_completed = Vec::new();
        let mut check_pyam = false;

        if let Ok(mut g) = self.inner.lock() {
            for t in &mut g.timers {
                if !t.completed && now >= t.ends_at_utc {
                    t.completed = true;
                    newly_completed.push(t.clone());
                }
            }
            g.timers
                .retain(|t| !t.completed || (now - t.ends_at_utc).num_minutes() <= 5);
            check_pyam = g.alert_5m_before_pyam;
        }

        for done in newly_completed {
            let _ = self.events_tx.send(TimerEvent::Completed(done));
        }

        if check_pyam {
            let snap = self
                .exec_hangar
                .lock()
                .map(|eh| eh.compute_snapshot())
                .ok();
            if let Some(snap) = snap {
                let rem_secs = snap.time_remaining_ms as f64 / 1000.0;
                if !snap.is_online && rem_secs <= 300.0 && rem_secs > 290.0 {
                    let mut should_fire = false;
                    if let Ok(mut g) = self.inner.lock() {
                        if g.last_alerted_pyam_cycle != snap.current_cycle_number {
                            g.last_alerted_pyam_cycle = snap.current_cycle_number;
                            should_fire = true;
                        }
                    }
                    if should_fire {
                        let _ = self.events_tx.send(TimerEvent::PyamAlert {
                            title: "🏛 PYAM Executive Hangar Opening in 5m!".to_string(),
                            body: format!(
                                "Cycle #{} enters the 65-minute GREEN open window in {}.",
                                snap.current_cycle_number, snap.countdown_text
                            ),
                        });
                    }
                }
            }
        }

        let _ = self.events_tx.send(TimerEvent::Updated);
    }
}
