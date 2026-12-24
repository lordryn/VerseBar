//! Star Citizen 5.0 Ship & Station Catalog (`sc_ships.json` embedded at compile time).

use std::collections::HashMap;
use std::fs;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

const EMBEDDED_SC_SHIPS_JSON: &str = include_str!("../../data/sc_ships.json");

static NUMERIC_TAIL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_\d{6,}$").unwrap());
static AI_SUFFIX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)_(?:AI|PU|Swarm|PIR|CIV|UEE|Ninetails|Crusader|Hurston)(?:_.*)?$").unwrap()
});

static SHIPS_MAP: LazyLock<HashMap<String, String>> = LazyLock::new(load_ships_map);
static MFG_PREFIXES: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    HashMap::from([
        ("aegs", "Aegis"),
        ("anvl", "Anvil"),
        ("argo", "Argo"),
        ("banu", "Banu"),
        ("cnou", "C.O."),
        ("crus", "Crusader"),
        ("drak", "Drake"),
        ("espr", "Esperia"),
        ("gama", "Gatac"),
        ("glsn", "Grey's"),
        ("grin", "Greycat"),
        ("grey", "Greycat"),
        ("krig", "Kruger"),
        ("miri", "Mirai"),
        ("mrai", "Mirai"),
        ("misc", "MISC"),
        ("orig", "Origin"),
        ("rsi", "RSI"),
        ("tmbl", "Tumbril"),
        ("vncl", "Vanduul"),
        ("xian", "Aopoa"),
        ("xnaa", "Aopoa"),
    ])
});

static STATION_NAMES_NORM: LazyLock<HashMap<String, &'static str>> = LazyLock::new(|| {
    STATION_NAMES
        .iter()
        .map(|(k, v)| (k.replace('_', ""), *v))
        .collect()
});
static PAREN_NAME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(([^()]{2,})\)\s*$").unwrap());
static STATION_NAMES: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    HashMap::from([
        ("rr_cru_leo", "Seraphim Station"),
        ("rr_cru_l1", "Ambitious Dream Station (CRU-L1)"),
        ("rr_cru_l4", "Shallow Fields Station (CRU-L4)"),
        ("rr_cru_l5", "Beautiful Glen Station (CRU-L5)"),
        ("rr_hur_leo", "Everus Harbor"),
        ("rr_hur_l1", "Green Glade Station (HUR-L1)"),
        ("rr_hur_l2", "Faithful Dream Station (HUR-L2)"),
        ("rr_hur_l3", "Thundering Express Station (HUR-L3)"),
        ("rr_hur_l4", "Melodic Fields Station (HUR-L4)"),
        ("rr_hur_l5", "High Course Station (HUR-L5)"),
        ("rr_arc_leo", "Baijini Point"),
        ("rr_arc_l1", "Wide Forest Station (ARC-L1)"),
        ("rr_arc_l2", "Lively Pathway Station (ARC-L2)"),
        ("rr_arc_l3", "Modern Express Station (ARC-L3)"),
        ("rr_arc_l4", "Faint Glen Station (ARC-L4)"),
        ("rr_arc_l5", "Yellow Core Station (ARC-L5)"),
        ("rr_mic_leo", "Port Tressler"),
        ("rr_mic_l1", "Shallow Frontier Station (MIC-L1)"),
        ("rr_mic_l2", "Long Forest Station (MIC-L2)"),
        ("rr_mic_l3", "Endless Odyssey Station (MIC-L3)"),
        ("rr_mic_l4", "Red Crossroads Station (MIC-L4)"),
        ("rr_mic_l5", "Modern Icarus Station (MIC-L5)"),
        ("rr_p2_l4", "Checkmate (P2-L4)"),
        ("rr_p3_leo", "Orbituary"),
        ("rr_p3_l1", "Starlight Service Station (P3-L1)"),
        ("rr_p3_l3", "Patch City (P3-L3)"),
        ("rr_p5_l2", "Gaslight (P5-L2)"),
        ("rr_p5_l4", "Rod's Fuel 'N Supplies (P5-L4)"),
        ("rr_p5_l5", "Rat's Nest (P5-L5)"),
        ("rr_p6_leo", "Ruin Station"),
        ("rr_p6_l3", "Endgame (P6-L3)"),
        ("rr_p6_l4", "Dudley & Daughters (P6-L4)"),
        ("rr_p6_l5", "Megumi Refueling (P6-L5)"),
        ("asteroid_cluster_base_nyx_social_g_001", "Levski"),
        ("asteroid_cluster_base_nyx_social_keeger_001", "People's Service Station Alpha"),
        ("rr_jp_stanton_pyro", "Pyro Gateway (Stanton)"),
        ("rr_jp_pyro_stanton", "Stanton Gateway (Pyro)"),
        ("rr_jp_stanton_nyx", "Nyx Gateway (Stanton)"),
        ("rr_jp_nyx_stanton", "Stanton Gateway (Nyx)"),
        ("rr_jp_pyro_nyx", "Nyx Gateway (Pyro)"),
        ("rr_jp_nyx_pyro", "Pyro Gateway (Nyx)"),
    ])
});

fn load_ships_map() -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(EMBEDDED_SC_SHIPS_JSON) {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                if !s.trim().is_empty() {
                    map.insert(k.to_ascii_lowercase(), s.to_string());
                }
            }
        }
    }

    let mut cands = vec![crate::security::dpapi::local_app_data_dir()
        .join("VerseBar")
        .join("data")
        .join("sc_catalog.json")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            cands.push(dir.join("sc_catalog.json"));
        }
    }
    for cand in cands {
        if !cand.is_file() {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(&cand) {
            if let Ok(root) = serde_json::from_str::<Value>(&raw) {
                if let Some(Value::Object(ships)) = root.get("ships") {
                    for (k, v) in ships {
                        if let Some(s) = v.as_str() {
                            if !s.trim().is_empty() {
                                map.entry(k.to_ascii_lowercase())
                                    .or_insert_with(|| s.to_string());
                            }
                        }
                    }
                    break;
                }
            }
        }
    }

    let aliases = [
        ("anvl_pisces_rescue", "Anvil C8R Pisces Rescue"),
        ("anvl_pisces", "Anvil C8X Pisces"),
        ("crus_starrunner", "Crusader Mercury Star Runner"),
        ("orig_890jump", "Origin 890 Jump"),
        ("orig_m60", "Origin M60"),
        ("orig_m80", "Origin M80"),
        ("orig_m50", "Origin M50 Interceptor"),
        ("rsi_constellation_mk5_centaurus", "RSI Constellation Mk V Centaurus"),
        ("rsi_skylark", "RSI Skylark"),
        ("misc_freelancer_max", "MISC Freelancer MAX"),
        ("misc_freelancer_dur", "MISC Freelancer DUR"),
        ("anvl_hornet_f7a_mk2", "Anvil F7A Hornet Mk II"),
        ("anvl_hornet_f7c_mk2", "Anvil F7C Hornet Mk II"),
        ("aegs_gladius", "Aegis Gladius"),
        ("rsi_polaris", "RSI Polaris"),
        ("argo_mole", "Argo MOLE"),
        ("crus_starlifter_c2", "Crusader C2 Hercules Starlifter"),
        ("crus_starlifter_m2", "Crusader M2 Hercules Starlifter"),
        ("crus_starlifter_a2", "Crusader A2 Hercules Starlifter"),
        ("drak_corsair", "Drake Corsair"),
        ("drak_cutlass_black", "Drake Cutlass Black"),
        ("drak_vulture", "Drake Vulture"),
    ];
    for (k, v) in aliases {
        map.entry(k.to_string()).or_insert_with(|| v.to_string());
    }
    map
}

pub struct ShipCatalog;

impl ShipCatalog {
    pub fn resolve_location_display_name(id: &str, display_name: &str) -> String {
        let disp = display_name.trim();
        if !disp.is_empty() && !disp.starts_with('@') {
            return disp.to_string();
        }
        let raw = id.trim();
        if raw.is_empty() {
            return String::new();
        }
        // SC 5.0 Game.log embeds friendly names inline, e.g. "cluster_... (Lucky Wells)"
        if let Some(caps) = PAREN_NAME_RE.captures(raw) {
            let inner = caps[1].trim();
            if !inner.is_empty() && !inner.starts_with('@') {
                return inner.to_string();
            }
        }
        let lower = raw.to_ascii_lowercase();
        if let Some(mapped) = STATION_NAMES.get(lower.as_str()) {
            return (*mapped).to_string();
        }
        let norm = lower.replace('_', "");
        if let Some(mapped) = STATION_NAMES_NORM.get(norm.as_str()) {
            return (*mapped).to_string();
        }
        let clean = NUMERIC_TAIL_RE.replace(raw, "").replace('_', " ");
        let trimmed = clean.trim();
        if trimmed.is_empty() {
            raw.to_string()
        } else {
            trimmed.to_string()
        }
    }

    pub fn friendly_name(raw_class: &str) -> String {
        let s = raw_class.trim();
        if s.is_empty() {
            return "Unknown Ship".to_string();
        }
        let s_clean = NUMERIC_TAIL_RE.replace(s, "").into_owned();
        let low_clean = s_clean.to_ascii_lowercase();
        let low_s = s.to_ascii_lowercase();

        if let Some(hit) = SHIPS_MAP
            .get(&low_clean)
            .or_else(|| SHIPS_MAP.get(&low_s))
            .or_else(|| SHIPS_MAP.get(&format!("{}_gs", low_clean)))
        {
            return hit.clone();
        }

        let cleaned = AI_SUFFIX_RE.replace(&s_clean, "").into_owned();
        let low_cleaned = cleaned.to_ascii_lowercase();
        if let Some(hit) = SHIPS_MAP
            .get(&low_cleaned)
            .or_else(|| SHIPS_MAP.get(&format!("{}_gs", low_cleaned)))
        {
            return hit.clone();
        }

        let mut parts: Vec<&str> = cleaned.split('_').filter(|p| !p.is_empty()).collect();
        if parts.is_empty() {
            return s_clean;
        }
        if parts.len() > 1 && parts.last().unwrap().eq_ignore_ascii_case("gs") {
            parts.pop();
        }
        if parts.len() > 1 {
            let p0 = parts[0].to_ascii_lowercase();
            if let Some(mfg) = MFG_PREFIXES.get(p0.as_str()) {
                return format!("{} {}", mfg, parts[1..].join(" "));
            }
        }
        parts.join(" ")
    }
}
