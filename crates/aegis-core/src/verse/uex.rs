//! Native Rust UEX Corp API 2.0 client (`https://api.uexcorp.space/2.0`) with local disk cache,
//! optional personal Bearer token, active-ship SCU matching, and built-in Star Citizen 4.x baseline.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::security::dpapi::local_app_data_dir;

pub const BASE_UEX_API_URL: &str = "https://api.uexcorp.space/2.0";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalPriceQuote {
    pub terminal_name: String,
    pub star_system: String,
    pub price_per_scu: i32,
    pub scu_available: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommodityTradeSummary {
    pub code: String,
    pub name: String,
    pub kind: String,
    pub best_buy_terminals: Vec<TerminalPriceQuote>,
    pub best_sell_terminals: Vec<TerminalPriceQuote>,
    pub best_buy_price: i32,
    pub best_sell_price: i32,
    pub profit_per_scu: i32,
    pub estimated_full_load_profit: i64,
    pub reference_scu: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShipDealershipQuote {
    pub terminal_name: String,
    pub price_auec: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShipCargoSpec {
    pub name: String,
    pub scu: i32,
    pub buy_price_auec: i32,
    pub showroom_location: String,
    pub rent_price_per_day_auec: i32,
    pub rental_location: String,
    pub pledge_usd: i32,
    pub pad_type: String,
    pub crew: String,
    pub container_sizes: String,
    pub is_concept: bool,
    pub purchase_quotes: Vec<ShipDealershipQuote>,
}

impl ShipCargoSpec {
    fn builtin(name: &str, scu: i32, buy: i32, loc: &str) -> Self {
        Self {
            name: name.to_string(),
            scu,
            buy_price_auec: buy,
            showroom_location: loc.to_string(),
            rent_price_per_day_auec: 0,
            rental_location: String::new(),
            pledge_usd: 0,
            pad_type: String::new(),
            crew: String::new(),
            container_sizes: String::new(),
            is_concept: false,
            purchase_quotes: Vec::new(),
        }
    }
}

pub struct UexApiClient {
    http: Client,
    cache_dir: PathBuf,
    state: Mutex<UexCacheState>,
}

struct UexCacheState {
    bearer_token: String,
    last_data_source: String,
    live_commodities: Option<Vec<CommodityTradeSummary>>,
    live_ships: Option<Vec<ShipCargoSpec>>,
    last_fetch: Option<Instant>,
}

impl UexApiClient {
    pub fn new(bearer_token: Option<&str>, override_cache_dir: Option<PathBuf>) -> Self {
        let cache_dir =
            override_cache_dir.unwrap_or_else(|| local_app_data_dir().join("VerseBar").join("Cache"));
        let _ = fs::create_dir_all(&cache_dir);
        let http = Client::builder()
            .timeout(Duration::from_millis(7500))
            .user_agent(concat!("VerseBar-Rust/", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_default();

        Self {
            http,
            cache_dir,
            state: Mutex::new(UexCacheState {
                bearer_token: bearer_token.unwrap_or_default().to_string(),
                last_data_source: "Built-in SC 4.x Baseline (Ready)".to_string(),
                live_commodities: None,
                live_ships: None,
                last_fetch: None,
            }),
        }
    }

    pub fn set_bearer_token(&self, token: &str) {
        if let Ok(mut g) = self.state.lock() {
            g.bearer_token = token.trim().to_string();
        }
    }

    pub fn last_data_source(&self) -> String {
        self.state
            .lock()
            .map(|g| g.last_data_source.clone())
            .unwrap_or_else(|_| "Built-in SC 4.x Baseline".to_string())
    }

    pub async fn refresh_live_market_data_if_stale(&self, force: bool) {
        let bearer = {
            let Ok(g) = self.state.lock() else { return };
            if !force
                && g.live_commodities.is_some()
                && g.last_fetch
                    .map(|t| t.elapsed() < Duration::from_secs(15 * 60))
                    .unwrap_or(false)
            {
                return;
            }
            g.bearer_token.clone()
        };

        let disk_prices = self.cache_dir.join("uex_commodities_prices_all.json");
        let disk_vehicles = self.cache_dir.join("uex_vehicles.json");
        let disk_purchases = self.cache_dir.join("uex_vehicles_purchases_prices_all.json");
        let disk_rentals = self.cache_dir.join("uex_vehicles_rentals_prices_all.json");
        let disk_pledges = self.cache_dir.join("uex_vehicles_prices.json");

        if let Some(raw_prices) = self
            .fetch_or_cached("/commodities_prices_all", &disk_prices, &bearer)
            .await
        {
            let parsed = Self::parse_uex_prices_all_json(&raw_prices);
            if !parsed.is_empty() {
                if let Ok(mut g) = self.state.lock() {
                    g.live_commodities = Some(parsed);
                    g.last_fetch = Some(Instant::now());
                    g.last_data_source = "UEX Corp API 2.0 (Live)".to_string();
                }
            }
        }

        if let Some(raw_veh) = self.fetch_or_cached("/vehicles", &disk_vehicles, &bearer).await {
            let raw_pur = self
                .fetch_or_cached("/vehicles_purchases_prices_all", &disk_purchases, &bearer)
                .await;
            let raw_ren = self
                .fetch_or_cached("/vehicles_rentals_prices_all", &disk_rentals, &bearer)
                .await;
            let raw_plg = self
                .fetch_or_cached("/vehicles_prices", &disk_pledges, &bearer)
                .await;
            let ships = Self::parse_uex_vehicles_json(
                &raw_veh,
                raw_pur.as_deref(),
                raw_ren.as_deref(),
                raw_plg.as_deref(),
            );
            if !ships.is_empty() {
                if let Ok(mut g) = self.state.lock() {
                    g.live_ships = Some(ships);
                }
            }
        }
    }

    async fn fetch_or_cached(&self, endpoint: &str, disk_path: &PathBuf, bearer: &str) -> Option<String> {
        let url = format!("{}{}", BASE_UEX_API_URL, endpoint);
        let mut req = self.http.get(&url);
        if !bearer.trim().is_empty() {
            req = req.bearer_auth(bearer.trim());
        }
        if let Ok(resp) = req.send().await {
            if resp.status().is_success() {
                if let Ok(text) = resp.text().await {
                    if text.contains("\"data\"") {
                        let _ = fs::write(disk_path, text.as_bytes());
                        return Some(text);
                    }
                }
            }
        }
        fs::read_to_string(disk_path).ok()
    }

    pub async fn resolve_ship_spec(&self, ship_query: &str) -> Option<ShipCargoSpec> {
        let q = ship_query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return None;
        }
        let ships = self
            .state
            .lock()
            .ok()
            .and_then(|g| g.live_ships.clone())
            .unwrap_or_else(builtin_ships);

        ships
            .iter()
            .find(|s| s.name.to_ascii_lowercase() == q)
            .or_else(|| {
                ships
                    .iter()
                    .find(|s| s.name.to_ascii_lowercase().contains(&q) || q.contains(&s.name.to_ascii_lowercase()))
            })
            .cloned()
    }

    pub async fn search_ships(&self, query: &str) -> Vec<ShipCargoSpec> {
        let q = query.trim().to_ascii_lowercase();
        let ships = self
            .state
            .lock()
            .ok()
            .and_then(|g| g.live_ships.clone())
            .unwrap_or_else(builtin_ships);

        ships
            .into_iter()
            .filter(|s| q.is_empty() || s.name.to_ascii_lowercase().contains(&q))
            .collect()
    }

    pub async fn search_commodities(&self, query: &str, reference_scu: i32) -> Vec<CommodityTradeSummary> {
        let scu = if reference_scu > 0 { reference_scu } else { 120 };
        let q = query.trim().to_ascii_lowercase();
        let base = self
            .state
            .lock()
            .ok()
            .and_then(|g| g.live_commodities.clone())
            .unwrap_or_else(builtin_commodities);

        let mut matches: Vec<CommodityTradeSummary> = base
            .into_iter()
            .filter(|c| {
                q.is_empty()
                    || c.code.to_ascii_lowercase().contains(&q)
                    || c.name.to_ascii_lowercase().contains(&q)
                    || c.kind.to_ascii_lowercase().contains(&q)
            })
            .map(|mut c| {
                c.reference_scu = scu;
                c.estimated_full_load_profit = (c.profit_per_scu as i64) * (scu as i64);
                c
            })
            .collect();

        matches.sort_by(|a, b| {
            b.profit_per_scu
                .cmp(&a.profit_per_scu)
                .then(b.best_sell_price.cmp(&a.best_sell_price))
        });
        matches
    }

    pub fn parse_uex_prices_all_json(raw_json: &str) -> Vec<CommodityTradeSummary> {
        let Ok(root) = serde_json::from_str::<Value>(raw_json) else {
            return Vec::new();
        };
        let Some(arr) = root.get("data").and_then(Value::as_array) else {
            return Vec::new();
        };

        struct Group {
            code: String,
            name: String,
            kind: String,
            buys: Vec<TerminalPriceQuote>,
            sells: Vec<TerminalPriceQuote>,
        }
        let mut by_code: HashMap<String, Group> = HashMap::new();

        for row in arr {
            // UEX 2.0 `/commodities_prices_all` rows carry `id_commodity` + `commodity_name` but NO
            // `commodity_code`, so fall back to the name (grouping key) when no code is present.
            let name_opt = val_str(row, "commodity_name")
                .or_else(|| val_str(row, "name"))
                .filter(|s| !s.trim().is_empty());
            let code = val_str(row, "commodity_code")
                .or_else(|| val_str(row, "code"))
                .filter(|s| !s.trim().is_empty())
                .or_else(|| name_opt.clone())
                .unwrap_or_default()
                .trim()
                .to_ascii_uppercase();
            if code.is_empty() {
                continue;
            }
            let name = name_opt.unwrap_or_else(|| code.clone());
            let term = val_str(row, "terminal_name").unwrap_or_else(|| "Unknown Terminal".to_string());
            let sys = val_str(row, "star_system_name")
                .or_else(|| val_str(row, "star_system"))
                .unwrap_or_default();
            let p_buy = val_i32(row, "price_buy");
            let p_sell = val_i32(row, "price_sell");
            let scu_buy = val_i32_any(row, &["scu_buy", "scu_buy_avg"]);
            let scu_sell = val_i32_any(row, &["scu_sell_stock", "scu_sell", "scu_sell_avg"]);

            let entry = by_code.entry(code.clone()).or_insert_with(|| Group {
                code,
                name,
                kind: "Commodity".to_string(),
                buys: Vec::new(),
                sells: Vec::new(),
            });

            if p_buy > 0 {
                entry.buys.push(TerminalPriceQuote {
                    terminal_name: term.clone(),
                    star_system: sys.clone(),
                    price_per_scu: p_buy,
                    scu_available: scu_buy,
                });
            }
            if p_sell > 0 {
                entry.sells.push(TerminalPriceQuote {
                    terminal_name: term,
                    star_system: sys,
                    price_per_scu: p_sell,
                    scu_available: scu_sell,
                });
            }
        }

        let mut out = Vec::with_capacity(by_code.len());
        for (_, mut g) in by_code {
            if g.buys.is_empty() && g.sells.is_empty() {
                continue;
            }
            g.buys.sort_by_key(|q| q.price_per_scu);
            g.sells.sort_by(|a, b| b.price_per_scu.cmp(&a.price_per_scu));
            g.buys.truncate(5);
            g.sells.truncate(5);

            let best_buy = g.buys.first().map(|b| b.price_per_scu).unwrap_or(0);
            let best_sell = g.sells.first().map(|s| s.price_per_scu).unwrap_or(0);
            // Only a real buy→sell route has a margin; sell-only goods (ore, loot, salvage) have 0
            // profit so they never outrank genuine trade routes.
            let profit = if best_buy > 0 && best_sell > 0 {
                (best_sell - best_buy).max(0)
            } else {
                0
            };

            out.push(CommodityTradeSummary {
                code: g.code,
                name: g.name,
                kind: g.kind,
                best_buy_terminals: g.buys,
                best_sell_terminals: g.sells,
                best_buy_price: best_buy,
                best_sell_price: best_sell,
                profit_per_scu: profit,
                estimated_full_load_profit: (profit as i64) * 120,
                reference_scu: 120,
            });
        }
        out.sort_by(|a, b| {
            b.profit_per_scu
                .cmp(&a.profit_per_scu)
                .then(b.best_sell_price.cmp(&a.best_sell_price))
        });
        out
    }

    pub fn parse_uex_vehicles_json(
        raw_json: &str,
        raw_purchases_json: Option<&str>,
        raw_rentals_json: Option<&str>,
        raw_pledge_prices_json: Option<&str>,
    ) -> Vec<ShipCargoSpec> {
        let Ok(root) = serde_json::from_str::<Value>(raw_json) else {
            return Vec::new();
        };
        let Some(arr) = root.get("data").and_then(Value::as_array) else {
            return Vec::new();
        };

        let mut purchases_by_id: HashMap<i64, Vec<ShipDealershipQuote>> = HashMap::new();
        if let Some(pj) = raw_purchases_json {
            if let Ok(pr) = serde_json::from_str::<Value>(pj) {
                if let Some(parr) = pr.get("data").and_then(Value::as_array) {
                    for row in parr {
                        let id = val_i64(row, "id_vehicle");
                        let price = val_i32(row, "price_buy");
                        let term = val_str(row, "terminal_name").unwrap_or_default();
                        if id > 0 && price > 0 && !term.is_empty() {
                            purchases_by_id.entry(id).or_default().push(ShipDealershipQuote {
                                terminal_name: term,
                                price_auec: price,
                            });
                        }
                    }
                }
            }
        }

        let mut rentals_by_id: HashMap<i64, (i32, String)> = HashMap::new();
        if let Some(rj) = raw_rentals_json {
            if let Ok(rr) = serde_json::from_str::<Value>(rj) {
                if let Some(rarr) = rr.get("data").and_then(Value::as_array) {
                    for row in rarr {
                        let id = val_i64(row, "id_vehicle");
                        let price = val_i32(row, "price_rent");
                        let term = val_str(row, "terminal_name").unwrap_or_default();
                        if id > 0 && price > 0 {
                            let replace = rentals_by_id
                                .get(&id)
                                .map(|(cur_p, _)| price < *cur_p)
                                .unwrap_or(true);
                            if replace {
                                rentals_by_id.insert(id, (price, term));
                            }
                        }
                    }
                }
            }
        }

        let mut pledges_by_id: HashMap<i64, (i32, i64)> = HashMap::new();
        if let Some(plj) = raw_pledge_prices_json {
            if let Ok(plr) = serde_json::from_str::<Value>(plj) {
                if let Some(parr) = plr.get("data").and_then(Value::as_array) {
                    for row in parr {
                        let id = val_i64(row, "id_vehicle");
                        let price = val_i32(row, "price");
                        let modified = val_i64(row, "date_modified");
                        if id > 0 && price > 0 {
                            let replace = pledges_by_id
                                .get(&id)
                                .map(|(_, prev_mod)| modified >= *prev_mod)
                                .unwrap_or(true);
                            if replace {
                                pledges_by_id.insert(id, (price, modified));
                            }
                        }
                    }
                }
            }
        }

        let mut out = Vec::new();
        for row in arr {
            let id = val_i64(row, "id");
            let name = val_str(row, "name_full")
                .filter(|s| !s.trim().is_empty())
                .or_else(|| val_str(row, "name"))
                .unwrap_or_default();
            if name.trim().is_empty() {
                continue;
            }
            let scu = val_i32(row, "scu");
            let pad_type = val_str(row, "pad_type").unwrap_or_default();
            let crew = val_str(row, "crew").unwrap_or_default();
            let container_sizes = val_str(row, "container_sizes").unwrap_or_default();
            let is_concept = val_i32(row, "is_concept") != 0
                || row.get("is_concept").and_then(Value::as_bool).unwrap_or(false);

            let mut quotes = purchases_by_id.remove(&id).unwrap_or_default();
            quotes.sort_by_key(|q| q.price_auec);
            let (buy_price, showroom) = if let Some(first) = quotes.first() {
                (first.price_auec, first.terminal_name.clone())
            } else if is_concept {
                (0, "Concept / Unreleased".to_string())
            } else {
                (0, "Special Variant / Pledge / Wikelo".to_string())
            };

            let (rent_price, rent_loc) = rentals_by_id.remove(&id).unwrap_or_default();
            let pledge_usd = pledges_by_id.get(&id).map(|(p, _)| *p).unwrap_or(0);

            out.push(ShipCargoSpec {
                name,
                scu,
                buy_price_auec: buy_price,
                showroom_location: showroom,
                rent_price_per_day_auec: rent_price,
                rental_location: rent_loc,
                pledge_usd,
                pad_type,
                crew,
                container_sizes,
                is_concept,
                purchase_quotes: quotes,
            });
        }
        out
    }
}

fn val_str(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn val_i64(v: &Value, key: &str) -> i64 {
    match v.get(key) {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f.round() as i64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<f64>().map(|f| f.round() as i64).unwrap_or(0),
        _ => 0,
    }
}

fn val_i32(v: &Value, key: &str) -> i32 {
    val_i64(v, key) as i32
}

fn val_i32_any(v: &Value, keys: &[&str]) -> i32 {
    for k in keys {
        let val = val_i32(v, k);
        if val != 0 {
            return val;
        }
    }
    0
}

fn builtin_ships() -> Vec<ShipCargoSpec> {
    vec![
        ShipCargoSpec::builtin("Anvil F7A Hornet Mk II", 0, 0, "Exec Hangar / Wikelo / Event"),
        ShipCargoSpec::builtin("Anvil F7C Hornet Mk II", 2, 4_850_000, "Astro Armada (Area18)"),
        ShipCargoSpec::builtin("Aegis Gladius", 0, 2_381_400, "New Deal (Lorville)"),
        ShipCargoSpec::builtin("Aegis Sabre", 0, 4_498_200, "New Deal (Lorville)"),
        ShipCargoSpec::builtin("Anvil Arrow", 0, 1_971_000, "Astro Armada (Area18)"),
        ShipCargoSpec::builtin("RSI Polaris", 576, 0, "Wikelo / Fleet Pledge"),
        ShipCargoSpec::builtin("Argo MOLE", 96, 8_930_250, "New Deal (Lorville)"),
        ShipCargoSpec::builtin("MISC Prospector", 32, 2_929_500, "New Deal (Lorville)"),
        ShipCargoSpec::builtin("Drake Vulture", 12, 2_646_000, "New Deal (Lorville)"),
        ShipCargoSpec::builtin("Aegis Reclaimer", 420, 31_752_000, "New Deal (Lorville)"),
        ShipCargoSpec::builtin("Crusader C2 Hercules", 696, 18_900_000, "Crusader Showroom (Orison)"),
        ShipCargoSpec::builtin("Crusader M2 Hercules", 522, 29_484_000, "Crusader Showroom (Orison)"),
        ShipCargoSpec::builtin("Drake Caterpillar", 576, 12_474_000, "New Deal (Lorville)"),
        ShipCargoSpec::builtin("Drake Corsair", 72, 6_552_000, "New Deal (Lorville)"),
        ShipCargoSpec::builtin("Drake Cutlass Black", 46, 2_116_800, "Teach's / New Deal (Lorville)"),
        ShipCargoSpec::builtin("RSI Constellation Taurus", 174, 8_043_840, "New Deal (Lorville)"),
        ShipCargoSpec::builtin("RSI Constellation Andromeda", 96, 10_160_640, "New Deal (Lorville)"),
        ShipCargoSpec::builtin("MISC Freelancer MAX", 120, 4_233_600, "New Deal (Lorville)"),
        ShipCargoSpec::builtin("Argo RAFT", 96, 3_543_750, "New Deal (Lorville)"),
        ShipCargoSpec::builtin("RSI Zeus Mk II CL", 128, 6_800_000, "New Deal (Lorville)"),
        ShipCargoSpec::builtin("MISC Hull C", 4608, 16_537_500, "Astro Armada (Area18)"),
        ShipCargoSpec::builtin("Crusader Mercury Star Runner", 114, 12_285_000, "Crusader Showroom (Orison)"),
        ShipCargoSpec::builtin("Anvil C8R Pisces Rescue", 0, 555_660, "Astro Armada (Area18)"),
        ShipCargoSpec::builtin("Anvil C8X Pisces", 4, 406_000, "Astro Armada (Area18)"),
    ]
}

fn builtin_commodities() -> Vec<CommodityTradeSummary> {
    let mk_q = |t: &str, s: &str, p: i32, scu: i32| TerminalPriceQuote {
        terminal_name: t.to_string(),
        star_system: s.to_string(),
        price_per_scu: p,
        scu_available: scu,
    };
    let mk_c = |code: &str,
                name: &str,
                kind: &str,
                buys: Vec<TerminalPriceQuote>,
                sells: Vec<TerminalPriceQuote>| {
        let bb = buys.first().map(|x| x.price_per_scu).unwrap_or(0);
        let bs = sells.first().map(|x| x.price_per_scu).unwrap_or(0);
        let prof = if bb > 0 && bs > 0 { (bs - bb).max(0) } else { bs };
        CommodityTradeSummary {
            code: code.to_string(),
            name: name.to_string(),
            kind: kind.to_string(),
            best_buy_terminals: buys,
            best_sell_terminals: sells,
            best_buy_price: bb,
            best_sell_price: bs,
            profit_per_scu: prof,
            estimated_full_load_profit: (prof as i64) * 120,
            reference_scu: 120,
        }
    };

    vec![
        mk_c(
            "RMC",
            "Recycled Material Composite (RMC)",
            "Salvage",
            vec![
                mk_q("Rappel", "Stanton (Hurston)", 9_850, 240),
                mk_q("Picker's Field", "Stanton (Hurston)", 10_100, 180),
            ],
            vec![
                mk_q("TDD Area18", "Stanton (ArcCorp)", 13_950, 1200),
                mk_q("TDD Orison", "Stanton (Crusader)", 13_820, 950),
            ],
        ),
        mk_c(
            "CMAT",
            "Construction Materials",
            "Salvage",
            vec![mk_q("Salvage Processing", "Stanton / Pyro", 0, 999)],
            vec![
                mk_q("Ruin Station Admin", "Pyro", 2_620, 1500),
                mk_q("Admin GrimHEX", "Stanton", 2_450, 2000),
            ],
        ),
        mk_c(
            "GOLD",
            "Gold",
            "Metal",
            vec![
                mk_q("SMO-18", "Stanton (microTech)", 6_180, 320),
                mk_q("Shubin SCD-1", "Stanton (Daymar)", 6_250, 280),
            ],
            vec![
                mk_q("TDD New Babbage", "Stanton (microTech)", 7_950, 1800),
                mk_q("TDD Area18", "Stanton (ArcCorp)", 7_890, 1500),
            ],
        ),
        mk_c(
            "QUAN",
            "Quantanium (Refined)",
            "Mineral",
            vec![mk_q("Refinery Deck (CRU-L1 / HUR-L1)", "Stanton", 0, 500)],
            vec![
                mk_q("Ruin Station TDD", "Pyro", 27_400, 900),
                mk_q("TDD Area18", "Stanton (ArcCorp)", 25_800, 1500),
            ],
        ),
        mk_c(
            "TARA",
            "Taranite (Refined)",
            "Mineral",
            vec![mk_q("Orbituary / CRU-L1 Refinery", "Pyro / Stanton", 8_200, 240)],
            vec![mk_q("TDD Area18", "Stanton (ArcCorp)", 10_850, 900)],
        ),
        mk_c(
            "BEXA",
            "Bexalite (Refined)",
            "Mineral",
            vec![mk_q("Refinery Deck", "Stanton / Pyro", 6_400, 260)],
            vec![mk_q("TDD Orison", "Stanton (Crusader)", 8_420, 1000)],
        ),
        mk_c(
            "BERY",
            "Beryl",
            "Mineral",
            vec![mk_q("SMO-10", "Stanton (microTech)", 2_260, 1200)],
            vec![mk_q("TDD Orison", "Stanton (Crusader)", 2_890, 4500)],
        ),
        mk_c(
            "LARA",
            "Laranite",
            "Mineral",
            vec![mk_q("Tram & Myers", "Stanton (Cellin)", 2_450, 380)],
            vec![mk_q("CBD Lorville", "Stanton (Hurston)", 3_110, 2400)],
        ),
        mk_c(
            "HADA",
            "Hadanite (Gem)",
            "Gem",
            vec![mk_q("ROC / Hand Mining", "Aberdeen / Daymar / Pyro", 0, 100)],
            vec![mk_q("Admin Port Tressler", "Stanton", 275_000, 200)],
        ),
        mk_c(
            "MEDS",
            "Medical Supplies",
            "Medical",
            vec![mk_q("Deakins Research", "Stanton (Yela)", 1_780, 600)],
            vec![mk_q("Checkmate Station", "Pyro", 2_590, 800)],
        ),
        mk_c(
            "SLAM",
            "SLAM",
            "Vice",
            vec![mk_q("Ashland", "Pyro (Ignis)", 8_950, 200)],
            vec![mk_q("Ruin Station No-Questions", "Pyro", 14_850, 300)],
        ),
    ]
}
