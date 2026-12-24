//! Real-time Star Citizen `Game.log` Tailer (`ScGameLogTailer`):
//! Parses pilot login/GEID, active ship, soft-death & `COOK-OFF` promotions, Arena Commander 1v1
//! opponent backfill, ATC radar proximity ships, comms channel ship owners, and session K/D.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use chrono::{DateTime, Local, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::sc5_auth::{Sc5TelemetryAuth, SC_CHANNELS};
use super::ship_catalog::ShipCatalog;

const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;

static RE_TS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^<(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z)>").unwrap());
static RE_LOGIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)<AccountLoginCharacterStatus_Character>.*?geid\s+(\d+)\s+-\s+accountId\s+(\d+)\s+-\s+name\s+(\S+)",
    )
    .unwrap()
});
static RE_HANDLE_FB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:User Login Success - Handle\[([^\]]+)\]|<Update Inventory Location>\s*Player\s*\[([^\]]+)\]|\[CompleteAuthentication\][^\r\n]*?\bhandle\[([^\]]+)\])",
    )
    .unwrap()
});
static RE_VEH_DEST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)<Vehicle Destroyed>\s+Vehicle\s+'([^']+)'\s+\[(\d+)\]\s+class\s+'([^']+)'\s+\(owner player \[(\d+)\],\s*driver \[(\d+)\]\)\s+destroyed:\s+reason \[([^\]]+)\]\s+level \[(\d+)\]\s*->\s*\[(\d+)\].*?killer\s+'([^']*)'\s+\[(\d+)\]",
    )
    .unwrap()
});
static RE_CLEAR_DRIVER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)<Vehicle Control Flow>\s+CVehicleMovementBase::ClearDriver:\s+Local client node \[(\d+)\] releasing control token for '([^']+)' \[(\d+)\]",
    )
    .unwrap()
});
static RE_ACTOR_DEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)<\[ActorState\] Dead>.*?Actor\s+'([^']+)'\s+\[(\d+)\]\s+ejected from zone\s+'([^']+)'\s+\[(\d+)\]",
    )
    .unwrap()
});
static RE_LOBBY_TEAMS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)Sync Complete for CustomLobby Members, now (\d+) players").unwrap()
});
static RE_INSTANCE_INFO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<Get player instance info>\s+Request instance info for player (\d+)").unwrap()
});
static RE_GEID_QUOTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"'([A-Za-z0-9_\-]{3,25})'\s*\[(\d{8,20})\]").unwrap());
static RE_GEID_ID_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bid\s*=\s*(\d{8,20})\s+name\s*=\s*([A-Za-z0-9_\-]{3,25})").unwrap()
});
static RE_GEID_PLAYER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:Player:?|for|Actor:?)\s+([A-Za-z0-9_\-]{3,25})\s*\[(\d{8,20})\]").unwrap()
});
static RE_GEID_NICK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"nickname="([A-Za-z0-9_\-]{3,25})"\s+playerGEID=(\d{8,20})"#).unwrap()
});
static RE_NUMERIC_TAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_\d{6,}$").unwrap());
static RE_ATC_SHIP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<ATC_Reset_VehiclesBeingStoredCleared>\s+ATC\s+'([A-Za-z0-9_]+?)_(?:Ship)?ATCDataManager_(\d{6,})'")
        .unwrap()
});
static RE_SHIP_CHANNEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)You have (?:joined|left) (?:the )?channel '([^':\r\n]{2,45}?)\s*:\s*([A-Za-z0-9_\-]{3,26})'",
    )
    .unwrap()
});

const IGNORE_PREFIXES: &[&str] = &[
    "streaming",
    "anvl_",
    "aegs_",
    "drak_",
    "rsi_",
    "misc_",
    "orig_",
    "mrai_",
    "krig_",
    "espr_",
    "xian_",
    "vncl_",
    "glsn_",
    "grin_",
    "crus_",
    "argo_",
    "cnou_",
    "banu_",
    "pu_",
    "ai_",
    "npc_",
    "aimodule_",
    "orbital_sentry",
    "body_",
    "cds_",
    "behr_",
    "klwe_",
    "gmni_",
    "volt_",
    "crlf_",
    "clda_",
    "rrs_",
    "partymembermarker",
    "corpsemarker",
    "missionobjective",
    "unattendedvehicle",
    "race_",
    "solarsystem",
    "defaultsolarsystem",
    "ooc_",
    "bed_",
    "scitem",
    "warmingspot",
    "idlespot",
    "leanspot",
    "sofa_",
    "counter_",
    "leisurespot",
    "seat_",
    "cluster_",
    "maintenance_",
    "objectcontainer",
    "drink_",
    "fuse_",
    "landingarea",
    "jumppoint_",
    "rs_int_",
    "p5_l2",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScKillEvent {
    pub id: String,
    pub timestamp_utc: DateTime<Utc>,
    pub time_text: String,
    pub vehicle_id: String,
    pub killer: String,
    pub victim: String,
    pub ship_name: String,
    pub method_tag: String,
    pub is_pvp: bool,
    pub is_ai: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProximityShipEntry {
    pub entity_id: String,
    pub ship_name: String,
    pub seen_utc: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShipOwnerSeenEntry {
    pub handle: String,
    pub ship_name: String,
    pub seen_utc: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionKdSummary {
    pub kills_total: i32,
    pub kills_pvp: i32,
    pub deaths: i32,
}

pub struct ScGameLogTailer {
    geid_path: PathBuf,
    sc_root: PathBuf,
    inner: Mutex<TailerState>,
}

struct TailerState {
    active_log_path: Option<PathBuf>,
    read_offset: u64,
    partial_line: String,
    local_handle: Option<String>,
    local_geid: Option<String>,
    local_ship: String,
    geid_map: HashMap<String, String>,
    dirty_geids: usize,
    my_controlled_vehicles: HashSet<String>,
    custom_lobby_player_count: i32,
    lobby_opponent_geids: Vec<String>,
    kill_history: Vec<ScKillEvent>,
    seen_event_ids: HashSet<String>,
    proximity_ships: HashMap<String, ProximityShipEntry>,
    ship_owners: HashMap<String, ShipOwnerSeenEntry>,
}

impl ScGameLogTailer {
    pub fn new(override_geid_path: Option<PathBuf>, override_sc_root: Option<PathBuf>) -> Self {
        let geid_path = override_geid_path.unwrap_or_else(|| {
            crate::security::dpapi::local_app_data_dir()
                .join("VerseBar")
                .join("data")
                .join("geid_db.json")
        });
        let sc_root = override_sc_root.unwrap_or_else(Sc5TelemetryAuth::default_sc_root);
        let geid_map = load_geid_db(&geid_path);

        Self {
            geid_path,
            sc_root,
            inner: Mutex::new(TailerState {
                active_log_path: None,
                read_offset: 0,
                partial_line: String::new(),
                local_handle: None,
                local_geid: None,
                local_ship: String::new(),
                geid_map,
                dirty_geids: 0,
                my_controlled_vehicles: HashSet::new(),
                custom_lobby_player_count: 0,
                lobby_opponent_geids: Vec::new(),
                kill_history: Vec::new(),
                seen_event_ids: HashSet::new(),
                proximity_ships: HashMap::new(),
                ship_owners: HashMap::new(),
            }),
        }
    }

    pub fn local_handle(&self) -> Option<String> {
        self.inner.lock().ok().and_then(|g| g.local_handle.clone())
    }

    pub fn local_geid(&self) -> Option<String> {
        self.inner.lock().ok().and_then(|g| g.local_geid.clone())
    }

    pub fn local_ship(&self) -> String {
        self.inner
            .lock()
            .map(|g| g.local_ship.clone())
            .unwrap_or_default()
    }

    pub fn get_kill_history(&self) -> Vec<ScKillEvent> {
        self.inner
            .lock()
            .map(|g| g.kill_history.clone())
            .unwrap_or_default()
    }

    pub fn get_active_proximity_ships(&self) -> Vec<ProximityShipEntry> {
        let now = Utc::now();
        let Ok(g) = self.inner.lock() else {
            return Vec::new();
        };
        g.proximity_ships
            .values()
            .filter(|e| (now - e.seen_utc).num_seconds() <= 300)
            .cloned()
            .collect()
    }

    pub fn get_recent_ship_owners(&self, max_age_secs: i64) -> Vec<ShipOwnerSeenEntry> {
        let now = Utc::now();
        let Ok(g) = self.inner.lock() else {
            return Vec::new();
        };
        g.ship_owners
            .values()
            .filter(|e| (now - e.seen_utc).num_seconds() <= max_age_secs)
            .cloned()
            .collect()
    }

    pub fn compute_session_kd(&self) -> SessionKdSummary {
        let Ok(g) = self.inner.lock() else {
            return SessionKdSummary::default();
        };
        let Some(ref me) = g.local_handle else {
            return SessionKdSummary::default();
        };
        let mut kd = SessionKdSummary::default();
        for ev in &g.kill_history {
            if ev.killer.eq_ignore_ascii_case(me) && !ev.victim.eq_ignore_ascii_case(me) {
                // Exclude self-destructs, crashes, and unattributed events from K/D totals.
                if ev.method_tag == "SELF-DESTRUCT"
                    || ev.method_tag == "CRASH"
                    || ev.killer == "Unknown"
                {
                    continue;
                }
                kd.kills_total += 1;
                if ev.is_pvp {
                    kd.kills_pvp += 1;
                }
            } else if ev.victim.eq_ignore_ascii_case(me) {
                kd.deaths += 1;
            }
        }
        kd
    }

    pub fn poll_disk_once(&self) -> (Vec<ScKillEvent>, bool) {
        let Some(newest_log) = self.find_newest_game_log() else {
            return (Vec::new(), false);
        };

        let chunk = {
            let Ok(mut g) = self.inner.lock() else {
                return (Vec::new(), false);
            };
            if g.active_log_path.as_ref() != Some(&newest_log) {
                g.active_log_path = Some(newest_log.clone());
                g.read_offset = 0;
                g.partial_line.clear();
            }

            let Ok(mut file) = File::options()
                .read(true)
                .share_mode(FILE_SHARE_ALL)
                .open(&newest_log)
            else {
                return (Vec::new(), false);
            };
            let Ok(meta) = file.metadata() else {
                return (Vec::new(), false);
            };
            if meta.len() < g.read_offset {
                g.read_offset = 0;
                g.partial_line.clear();
            }
            if meta.len() == g.read_offset {
                return (Vec::new(), false);
            }
            if file.seek(SeekFrom::Start(g.read_offset)).is_err() {
                return (Vec::new(), false);
            }
            let to_read = ((meta.len() - g.read_offset) as usize).min(4 * 1024 * 1024);
            let mut buf = vec![0u8; to_read];
            let Ok(n) = file.read(&mut buf) else {
                return (Vec::new(), false);
            };
            if n == 0 {
                return (Vec::new(), false);
            }
            g.read_offset += n as u64;
            let text = String::from_utf8_lossy(&buf[..n]);
            let combined = format!("{}{}", g.partial_line, text);
            let mut lines: Vec<String> = combined.split('\n').map(String::from).collect();
            g.partial_line = lines.pop().unwrap_or_default();
            lines
        };

        let mut new_kills = Vec::new();
        let mut any_mut = false;
        for line in chunk {
            let trimmed = line.trim_end_matches('\r');
            if trimmed.is_empty() {
                continue;
            }
            let (ev, mutated) = self.process_single_line(trimmed);
            if let Some(k) = ev {
                new_kills.push(k);
            }
            if mutated {
                any_mut = true;
            }
        }
        (new_kills, any_mut)
    }

    fn find_newest_game_log(&self) -> Option<PathBuf> {
        let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
        for &ch in SC_CHANNELS {
            let p = self.sc_root.join(ch).join("Game.log");
            if let Ok(m) = fs::metadata(&p) {
                if let Ok(mt) = m.modified() {
                    if best.as_ref().map(|(b, _)| mt > *b).unwrap_or(true) {
                        best = Some((mt, p));
                    }
                }
            }
        }
        best.map(|(_, p)| p)
    }

    pub fn process_single_line(&self, line: &str) -> (Option<ScKillEvent>, bool) {
        let Ok(mut g) = self.inner.lock() else {
            return (None, false);
        };
        let mut mutated = false;

        let ts_utc = RE_TS
            .captures(line)
            .and_then(|c| DateTime::parse_from_rfc3339(&c[1]).ok())
            .map(|d| d.with_timezone(&Utc))
            .unwrap_or_else(Utc::now);

        // Lobby state resets
        if line.contains("OnLobbyPostGameUnload")
            || line.contains("<[EALobby] EALobbyCreate>")
            || line.contains("<[EALobby] EALobbyQuit>")
        {
            g.custom_lobby_player_count = 0;
            g.lobby_opponent_geids.clear();
        }

        if let Some(caps) = RE_LOBBY_TEAMS.captures(line) {
            if let Ok(cnt) = caps[1].parse::<i32>() {
                g.custom_lobby_player_count = cnt;
            }
        }

        // Login character & GEID
        if let Some(caps) = RE_LOGIN.captures(line) {
            let geid = caps[1].to_string();
            let handle = caps[3].to_string();
            if is_valid_handle(&handle) {
                g.local_geid = Some(geid.clone());
                g.local_handle = Some(handle.clone());
                record_geid(&mut g, &geid, &handle);
            }
        } else if g.local_handle.is_none() {
            if let Some(caps) = RE_HANDLE_FB.captures(line) {
                if let Some(h) = caps
                    .get(1)
                    .or_else(|| caps.get(2))
                    .or_else(|| caps.get(3))
                    .map(|m| m.as_str())
                {
                    if is_valid_handle(h) {
                        g.local_handle = Some(h.to_string());
                    }
                }
            }
        }

        // Passive GEID harvesting across log line formats
        for caps in RE_GEID_QUOTED.captures_iter(line) {
            if record_geid(&mut g, &caps[2], &caps[1]) {
                mutated |= try_backfill_ac_opponent(&mut g);
            }
        }
        for caps in RE_GEID_ID_NAME.captures_iter(line) {
            if record_geid(&mut g, &caps[1], &caps[2]) {
                mutated |= try_backfill_ac_opponent(&mut g);
            }
        }
        for caps in RE_GEID_PLAYER.captures_iter(line) {
            if record_geid(&mut g, &caps[2], &caps[1]) {
                mutated |= try_backfill_ac_opponent(&mut g);
            }
        }
        for caps in RE_GEID_NICK.captures_iter(line) {
            if record_geid(&mut g, &caps[2], &caps[1]) {
                mutated |= try_backfill_ac_opponent(&mut g);
            }
        }

        if let Some(caps) = RE_INSTANCE_INFO.captures(line) {
            let p_geid = caps[1].to_string();
            if g.local_geid.as_deref() != Some(p_geid.as_str())
                && !p_geid.starts_with("200000")
                && !g.lobby_opponent_geids.contains(&p_geid)
            {
                g.lobby_opponent_geids.push(p_geid);
            }
            mutated |= try_backfill_ac_opponent(&mut g);
        }

        // Active piloted vehicle control flow
        if let Some(caps) = RE_CLEAR_DRIVER.captures(line) {
            let veh_ent = &caps[2];
            let vid = caps[3].to_string();
            g.local_ship = ShipCatalog::friendly_name(veh_ent);
            g.my_controlled_vehicles.insert(vid);
        }

        // Radar bubble ATC ship sightings
        if let Some(caps) = RE_ATC_SHIP.captures(line) {
            let raw_cls = &caps[1];
            let ent_id = caps[2].to_string();
            if !g.my_controlled_vehicles.contains(&ent_id) {
                let ship_name = ShipCatalog::friendly_name(raw_cls);
                g.proximity_ships.insert(
                    ent_id.clone(),
                    ProximityShipEntry {
                        entity_id: ent_id,
                        ship_name,
                        seen_utc: ts_utc,
                    },
                );
            }
        }

        // Comms channel ship owners
        if let Some(caps) = RE_SHIP_CHANNEL.captures(line) {
            let ship_raw = caps[1].trim();
            let owner = caps[2].trim();
            if is_valid_handle(owner) {
                g.ship_owners.insert(
                    owner.to_ascii_lowercase(),
                    ShipOwnerSeenEntry {
                        handle: owner.to_string(),
                        ship_name: ShipCatalog::friendly_name(ship_raw),
                        seen_utc: ts_utc,
                    },
                );
            }
        }

        // ActorState Dead ejection backfill
        if let Some(caps) = RE_ACTOR_DEAD.captures(line) {
            let dead_actor = &caps[1];
            let dead_geid = &caps[2];
            let from_vid = &caps[4];
            if is_valid_handle(dead_actor) {
                record_geid(&mut g, dead_geid, dead_actor);
                for ev in g.kill_history.iter_mut().rev() {
                    if ev.vehicle_id == from_vid
                        && (ev.victim == "AC Opponent" || ev.victim.starts_with("Unknown"))
                    {
                        ev.victim = dead_actor.to_string();
                        mutated = true;
                        break;
                    }
                }
            }
        }

        // Vehicle Destroyed kill / soft-death / cook-off parser
        let mut new_event = None;
        if let Some(caps) = RE_VEH_DEST.captures(line) {
            let veh_ent = &caps[1];
            let vid = caps[2].to_string();
            let veh_cls = &caps[3];
            let owner_geid = &caps[4];
            let driver_geid = &caps[5];
            let reason = &caps[6];
            let lvl_from: i32 = caps[7].parse().unwrap_or(0);
            let lvl_to: i32 = caps[8].parse().unwrap_or(2);
            let killer_raw = &caps[9];
            let killer_geid = &caps[10];

            if is_valid_handle(killer_raw) {
                record_geid(&mut g, killer_geid, killer_raw);
            }

            // Soft-death [0->1] upgrading to hard-death [1->2] mutates existing event to COOK-OFF
            if lvl_from == 1 && lvl_to == 2 {
                if let Some(prev) = g
                    .kill_history
                    .iter_mut()
                    .rev()
                    .find(|e| e.vehicle_id == vid)
                {
                    prev.method_tag = "COOK-OFF".to_string();
                    return (None, true);
                }
            }

            let dedup_id = format!("{}_{}_{:.1}", vid, lvl_to, ts_utc.timestamp_millis() as f64 / 1000.0);
            if !g.seen_event_ids.insert(dedup_id.clone()) {
                return (None, mutated);
            }

            let is_ai = is_ai_entity(veh_ent, veh_cls) || is_ai_entity(killer_raw, "");
            let killer_is_none = killer_geid == "0"
                || killer_raw.trim().is_empty()
                || killer_raw.trim().eq_ignore_ascii_case("none");
            let killer_name = if is_valid_handle(killer_raw) {
                killer_raw.to_string()
            } else if let Some(h) = g.geid_map.get(killer_geid) {
                h.clone()
            } else if is_ai_entity(killer_raw, "") {
                "NPC / Environment".to_string()
            } else {
                "Unknown".to_string()
            };

            let victim_name = resolve_victim_name(&g, driver_geid, owner_geid, is_ai);
            let is_self = killer_name.eq_ignore_ascii_case(&victim_name);

            let mut method_tag = if lvl_to == 1 {
                "SOFT DEATH".to_string()
            } else {
                "FULL KILL".to_string()
            };
            let reason_low = reason.to_ascii_lowercase();
            let is_self_destruct = reason_low.contains("selfdestruct");
            let is_crash = reason_low.contains("collision") && (is_self || killer_is_none);
            if is_self_destruct {
                method_tag = "SELF-DESTRUCT".to_string();
            } else if reason_low.contains("collision") {
                method_tag = if is_crash {
                    "CRASH".to_string()
                } else {
                    "RAM".to_string()
                };
            }

            let ship_name = ShipCatalog::friendly_name(veh_cls);
            let is_pvp = !is_ai
                && !is_self
                && !is_self_destruct
                && !is_crash
                && !killer_is_none
                && victim_name != "NPC";

            let ev = ScKillEvent {
                id: dedup_id,
                timestamp_utc: ts_utc,
                time_text: ts_utc.with_timezone(&Local).format("%H:%M:%S").to_string(),
                vehicle_id: vid,
                killer: killer_name,
                victim: victim_name,
                ship_name,
                method_tag,
                is_pvp,
                is_ai,
            };
            g.kill_history.push(ev.clone());
            if g.kill_history.len() > 250 {
                g.kill_history.remove(0);
            }
            new_event = Some(ev);
        }

        if g.dirty_geids >= 10 {
            save_geid_db(&self.geid_path, &g.geid_map);
            g.dirty_geids = 0;
        }

        (new_event, mutated)
    }

    pub fn flush_geid_cache(&self) {
        if let Ok(mut g) = self.inner.lock() {
            if g.dirty_geids > 0 {
                save_geid_db(&self.geid_path, &g.geid_map);
                g.dirty_geids = 0;
            }
        }
    }
}

fn is_valid_handle(raw: &str) -> bool {
    let s = raw.trim();
    if s.len() < 3 || s.len() > 28 {
        return false;
    }
    if s.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if RE_NUMERIC_TAIL.is_match(s) {
        return false;
    }
    let low = s.to_ascii_lowercase();
    if matches!(
        low.as_str(),
        "" | "none"
            | "null"
            | "invalid"
            | "unavailable"
            | "unknown"
            | "player"
            | "client"
            | "user"
            | "actor"
            | "for"
    ) {
        return false;
    }
    !IGNORE_PREFIXES.iter().any(|p| low.starts_with(p))
}

fn is_ai_entity(ent: &str, cls: &str) -> bool {
    let e = ent.to_ascii_uppercase();
    let c = cls.to_ascii_uppercase();
    e.contains("_AI_")
        || e.contains("PU_PILOTS")
        || e.contains("NPC_")
        || e.contains("_SWARM")
        || c.contains("_AI")
}

fn record_geid(g: &mut TailerState, geid: &str, handle: &str) -> bool {
    let geid_t = geid.trim();
    let handle_t = handle.trim();
    if geid_t.is_empty()
        || geid_t == "0"
        || geid_t.starts_with("200000")
        || !is_valid_handle(handle_t)
    {
        return false;
    }
    let changed = g
        .geid_map
        .get(geid_t)
        .map(|cur| cur != handle_t)
        .unwrap_or(true);
    if changed {
        g.geid_map.insert(geid_t.to_string(), handle_t.to_string());
        g.dirty_geids += 1;
    }
    changed
}

fn resolve_victim_name(g: &TailerState, driver_geid: &str, owner_geid: &str, is_ai: bool) -> String {
    if is_ai {
        return "NPC".to_string();
    }
    if driver_geid != "0" {
        if let Some(h) = g.geid_map.get(driver_geid) {
            return h.clone();
        }
    }
    if owner_geid != "0" && !owner_geid.starts_with("200000") {
        if let Some(h) = g.geid_map.get(owner_geid) {
            return h.clone();
        }
    }
    if g.custom_lobby_player_count == 2 || g.lobby_opponent_geids.len() == 1 {
        if let Some(opp_geid) = g.lobby_opponent_geids.first() {
            if let Some(opp_h) = g.geid_map.get(opp_geid) {
                return opp_h.clone();
            }
        }
        return "AC Opponent".to_string();
    }
    "Unknown Pilot".to_string()
}

fn try_backfill_ac_opponent(g: &mut TailerState) -> bool {
    if g.custom_lobby_player_count != 2 && g.lobby_opponent_geids.len() != 1 {
        return false;
    }
    let opp_handle = g
        .lobby_opponent_geids
        .iter()
        .find_map(|geid| g.geid_map.get(geid).cloned());
    let Some(opp_h) = opp_handle else {
        return false;
    };
    let mut updated = false;
    for ev in &mut g.kill_history {
        if ev.victim == "AC Opponent" {
            ev.victim = opp_h.clone();
            updated = true;
        }
    }
    updated
}

fn load_geid_db(path: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(raw) = fs::read_to_string(path) else {
        return out;
    };
    let Ok(root) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) else {
        return out;
    };
    let map_val = root
        .get("geids")
        .or_else(|| root.get("geid_map"))
        .or_else(|| root.get("pilots"));
    if let Some(Value::Object(obj)) = map_val {
        for (k, v) in obj {
            let handle = v
                .as_str()
                .or_else(|| v.get("handle").and_then(Value::as_str));
            if let Some(h) = handle {
                if !k.is_empty() && is_valid_handle(h) {
                    out.insert(k.clone(), h.to_string());
                }
            }
        }
    }
    out
}

fn save_geid_db(path: &Path, map: &HashMap<String, String>) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(&json!({ "geids": map })) {
        let _ = fs::write(path, json.as_bytes());
    }
}
