//! Pure Native `egui` Views for All 6 Tactical Drawer & Control Center Tabs:
//! 1. `TelemetryPanels` (SC 5.0 Custom MFD Deck, Slot Editor & Remote Action Pad)
//! 2. `ScIntel` (Seen Contacts, RSI Citizen Lookup, BOLO/KOS Watchlist & Combat Kill Feed)
//! 3. `VerseMfd` (On-Demand Lazy `wry` WebView2 Deck + custom pinned tools)
//! 4. `UexNative` (Native UEX 2.0 Commodity & Ship Dealership/Rental/Pledge Terminal)
//! 5. `PyamAndTimers` (PYAM Executive Hangar 5-LED Tracker & Mission Timers)
//! 6. `Settings` (SC 5.0 Link, HUD, Hotkeys/HOSAS, Betty Voice, UEX, Updates)

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aegis_core::input::hotkeys::{SLOT_COMMAND_PALETTE, SLOT_TOGGLE_DRAWER};
use aegis_core::input::sdl3::HosasConflictAuditor;
use aegis_core::runtime::AegisRuntimeContext;
use aegis_core::sc::bolo::{BoloEvaluation, BoloStanding};
use aegis_core::sc::panels::*;
use aegis_core::sc::rsi::{
    citizen_profile_url, org_profile_url, RsiDossierProfile, RsiOrgSummary, RsiSuggestion,
};
use aegis_core::sc::voice_cues::ScVoiceCueService;
use aegis_core::verse::timers::MissionTimerService;
use aegis_core::verse::uex::{CommodityTradeSummary, ShipCargoSpec};
use chrono::Utc;
use egui::{Color32, FontId, RichText, Ui};

use crate::command_palette::DrawerTab;
use crate::theme::*;
use crate::webview_child::{VerseWebViewHost, WEBVIEW2_RUNTIME_URL};

const RELEASES_URL: &str = "https://github.com/lordryn/VerseBar/releases";

/// Every MFD widget kind the slot editor can swap into a deck slot.
const ALL_MFD_WIDGETS: &[(&str, &str)] = &[
    (WIDGET_SHIP_MASTER_MODE, "Ship & Master Mode"),
    (WIDGET_SHIELDS_FACES, "Shield Faces"),
    (WIDGET_FLIGHT_INSTRUMENTS, "Flight Instruments"),
    (WIDGET_IFCS_SETTINGS, "IFCS Flags"),
    (WIDGET_WEAPONS_CM, "Weapons & Countermeasures"),
    (WIDGET_ANNUNCIATORS, "Annunciators"),
    (WIDGET_QUANTUM_DRIVE, "Quantum Drive"),
    (WIDGET_LOCATION_LAW, "Location & Law"),
    (WIDGET_TRACKED_CONTRACT, "Tracked Contract"),
    (WIDGET_ACTOR_VITALS, "Pilot Vitals"),
    (WIDGET_SUIT_ENVIRONMENT, "Suit Environment"),
    (WIDGET_ECONOMY_WALLET, "Wallet & Law"),
    (WIDGET_SUBSYSTEM_POWER, "Subsystem Power"),
    (WIDGET_SERVER_NETWORK_SHARD, "Server & Shard"),
    (WIDGET_CLIENT_GPU_PERF, "Client GPU Perf"),
    (WIDGET_TELEMETRY_LINK, "Telemetry Link"),
    (WIDGET_PYAM_MINI, "PYAM Mini"),
    (WIDGET_TIMERS_MINI, "Timers Mini"),
    (WIDGET_KILLS_SEEN_MINI, "Kills & Seen Mini"),
    (WIDGET_ACTION_PAD, "Action Pad"),
];

fn widget_display_name(kind: &str) -> String {
    ALL_MFD_WIDGETS
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, n)| n.to_string())
        .unwrap_or_else(|| kind.replace('_', " "))
}

fn set_status(slot: &Arc<Mutex<(String, bool, Instant)>>, msg: impl Into<String>, ok: bool) {
    if let Ok(mut g) = slot.lock() {
        *g = (msg.into(), ok, Instant::now());
    }
}

fn show_status(ui: &mut Ui, slot: &Arc<Mutex<(String, bool, Instant)>>) {
    if let Ok(g) = slot.lock() {
        if !g.0.is_empty() && g.2.elapsed() < Duration::from_secs(12) {
            let (icon, col) = if g.1 {
                (ph::CHECK_CIRCLE, ACCENT_EMERALD_LIGHT)
            } else {
                (ph::WARNING, ACCENT_AMBER_LIGHT)
            };
            ui.label(
                RichText::new(format!("{} {}", icon, g.0))
                    .size(11.0)
                    .color(col),
            );
        }
    }
}

fn is_lookupable_pilot(raw: &str) -> bool {
    let clean = raw.trim().trim_start_matches('@');
    if clean.len() < 3 || clean.contains(' ') {
        return false;
    }
    !matches!(
        clean.to_ascii_lowercase().as_str(),
        "unknown" | "npc" | "none" | "null" | "environment" | "standby"
    )
}

fn render_pilot_handle_and_links(
    ui: &mut Ui,
    ctx: &Arc<AegisRuntimeContext>,
    handle: &str,
    color: Color32,
    show_cached_orgs: bool,
    pending_lookup: &mut Option<String>,
) {
    let clean = handle.trim().trim_start_matches('@');
    if !is_lookupable_pilot(clean) {
        ui.label(RichText::new(handle).size(11.0).color(color));
        return;
    }
    if compact_link_chip(
        ui,
        &format!("{} {}", ph::MAGNIFYING_GLASS, clean),
        color,
        BORDER_SUBTLE,
        BG_PILL,
        &format!("Lookup {} in main RSI Dossier", clean),
    )
    .clicked()
    {
        *pending_lookup = Some(clean.to_string());
    }
    let rsi_url = citizen_profile_url(clean);
    if !rsi_url.is_empty()
        && compact_link_chip(
            ui,
            &format!("{} RSI", ph::ARROW_SQUARE_OUT),
            ACCENT_SKY,
            BORDER_PILL,
            BG_INPUT,
            &format!("Open {}", rsi_url),
        )
        .clicked()
    {
        open_external_url(&rsi_url);
    }
    if show_cached_orgs {
        if let Some(prof) = ctx.sc_intel.get_cached_pilot_profile(clean) {
            if let Some(ref m) = prof.main_org {
                render_org_link_chip(ui, m, false);
            }
            let aff_limit = if prof.main_org.is_some() { 1 } else { 2 };
            for a in prof.affiliated_orgs.iter().take(aff_limit) {
                render_org_link_chip(ui, a, false);
            }
        }
    }
}

#[derive(Clone, Default)]
pub struct RsiLookupUiState {
    pub loading_handle: Option<String>,
    pub profile: Option<RsiDossierProfile>,
    pub bolo: Option<BoloEvaluation>,
    pub suggestions: Vec<RsiSuggestion>,
    pub error: Option<String>,
}

pub struct SharedTabsUiState {
    // Verse WebView2
    pub webview_host: VerseWebViewHost,
    pub verse_inject_input: String,
    pub custom_tool_title: String,
    pub custom_tool_url: String,
    pub verse_manage_open: bool,

    // SC 5.0 MFD deck
    pub deck_edit_mode: bool,
    pub action_status: Arc<Mutex<(String, bool, Instant)>>,
    pub new_panel_title: String,
    pub new_panel_cols: i32,

    // SC Intel & BOLO
    pub rsi_search_input: String,
    pub rsi_lookup: Arc<Mutex<RsiLookupUiState>>,
    pub pending_tab_switch: Option<DrawerTab>,
    pub bolo_target_input: String,
    pub bolo_is_org: bool,
    pub bolo_standing_idx: usize,
    pub bolo_note_input: String,

    // UEX 2.0 Native Terminal
    pub uex_query: String,
    pub uex_scu_override: i32,
    pub uex_show_ships: bool,
    pub uex_commodities: Arc<Mutex<Vec<CommodityTradeSummary>>>,
    pub uex_ships: Arc<Mutex<Vec<ShipCargoSpec>>>,
    pub uex_initialized: bool,
    pub uex_busy: Arc<Mutex<bool>>,

    // PYAM & Timers
    pub quick_timer_input: String,

    // Settings / Hotkeys
    pub hk_drawer_input: String,
    pub hk_palette_input: String,
    pub hosas_drawer_input: String,
    pub auditor: HosasConflictAuditor,
    pub reserve_screen_space: Arc<AtomicBool>,
    pub on_reserve_screen_space_changed: Option<Box<dyn Fn(bool) + Send + Sync>>,
    pub settings_status: Arc<Mutex<(String, bool, Instant)>>,
    pub sc5_pass_input: String,
    pub uex_token_input: String,
    pub muted_pilot_input: String,
}

impl SharedTabsUiState {
    pub fn new(ctx: &Arc<AegisRuntimeContext>, reserve_screen_space: Arc<AtomicBool>) -> Self {
        let verse_cfg = ctx.verse_registry.get_settings();
        let init_tool = ctx
            .verse_registry
            .get_tool_or_default(&verse_cfg.last_active_tool_id);
        let sc_cfg = ctx.sc_intel.get_settings();
        let mut auditor = HosasConflictAuditor::new();
        auditor.load_default_rig_profiles(None);
        let empty_status = || Arc::new(Mutex::new((String::new(), true, Instant::now())));

        Self {
            webview_host: VerseWebViewHost::new(&init_tool.id, &init_tool.url),
            verse_inject_input: String::new(),
            custom_tool_title: String::new(),
            custom_tool_url: String::new(),
            verse_manage_open: false,
            deck_edit_mode: false,
            action_status: empty_status(),
            new_panel_title: String::new(),
            new_panel_cols: 2,
            rsi_search_input: String::new(),
            rsi_lookup: Arc::new(Mutex::new(RsiLookupUiState::default())),
            pending_tab_switch: None,
            bolo_target_input: String::new(),
            bolo_is_org: false,
            bolo_standing_idx: 0,
            bolo_note_input: String::new(),
            uex_query: String::new(),
            uex_scu_override: 120,
            uex_show_ships: false,
            uex_commodities: Arc::new(Mutex::new(Vec::new())),
            uex_ships: Arc::new(Mutex::new(Vec::new())),
            uex_initialized: false,
            uex_busy: Arc::new(Mutex::new(false)),
            quick_timer_input: "14m Claim Hornet Mk II".to_string(),
            hk_drawer_input: sc_cfg.hotkeys.toggle_drawer.clone(),
            hk_palette_input: sc_cfg.hotkeys.command_palette.clone(),
            hosas_drawer_input: sc_cfg.hotkeys.toggle_drawer_hosas.clone(),
            auditor,
            reserve_screen_space,
            on_reserve_screen_space_changed: None,
            settings_status: empty_status(),
            sc5_pass_input: sc_cfg.sc5_manual_passphrase.clone(),
            uex_token_input: verse_cfg.uex_bearer_token.clone(),
            muted_pilot_input: String::new(),
        }
    }

    pub fn trigger_main_rsi_lookup(
        &mut self,
        handle: &str,
        ctx: &Arc<AegisRuntimeContext>,
        rt: &tokio::runtime::Handle,
        refresh: bool,
        switch_to_intel_tab: bool,
        repaint_ctx: Option<egui::Context>,
    ) {
        let clean = handle.trim().trim_start_matches('@').to_string();
        if clean.is_empty() {
            return;
        }
        self.rsi_search_input = clean.clone();
        if switch_to_intel_tab {
            self.pending_tab_switch = Some(DrawerTab::ScIntel);
        }
        let slot = Arc::clone(&self.rsi_lookup);
        if let Ok(mut g) = slot.lock() {
            g.loading_handle = Some(clean.clone());
            g.error = None;
        }
        let c = Arc::clone(ctx);
        rt.spawn(async move {
            let val = c.sc_intel.lookup_rsi(&clean, refresh).await;
            let prof: RsiDossierProfile = serde_json::from_value(val.clone()).unwrap_or_default();
            let bolo: Option<BoloEvaluation> = val
                .get("bolo")
                .and_then(|b| serde_json::from_value(b.clone()).ok())
                .or_else(|| {
                    if prof.ok {
                        Some(c.sc_intel.evaluate_pilot_bolo(&prof.handle))
                    } else {
                        None
                    }
                });

            if let Ok(mut g) = slot.lock() {
                g.loading_handle = None;
                if prof.ok {
                    g.error = None;
                    g.suggestions.clear();
                    g.bolo = bolo;
                    g.profile = Some(prof);
                } else {
                    g.profile = None;
                    g.bolo = None;
                    g.suggestions = prof.suggestions;
                    g.error = Some(
                        prof.error
                            .unwrap_or_else(|| format!("Citizen '{}' not found", clean)),
                    );
                }
            }
            if let Some(rc) = repaint_ctx {
                rc.request_repaint();
            }
        });
    }

    pub fn render_active_tab(
        &mut self,
        ui: &mut Ui,
        tab: DrawerTab,
        ctx: &Arc<AegisRuntimeContext>,
        rt: &tokio::runtime::Handle,
        parent_hwnd_for_webview: Option<isize>,
    ) {
        if tab != DrawerTab::VerseMfd {
            self.webview_host.hide_or_suspend(false);
        }

        match tab {
            DrawerTab::TelemetryPanels => self.render_telemetry_panels(ui, ctx, rt),
            DrawerTab::ScIntel => self.render_sc_intel_bolo(ui, ctx, rt),
            DrawerTab::VerseMfd => self.render_verse_mfd(ui, ctx, parent_hwnd_for_webview),
            DrawerTab::UexNative => self.render_uex_terminal(ui, ctx, rt),
            DrawerTab::PyamAndTimers => self.render_pyam_and_timers(ui, ctx),
            DrawerTab::Settings => self.render_settings(ui, ctx, rt),
        }
    }

    // =========================================================================
    // 1. SC 5.0 Custom MFD Telemetry Panels, Slot Editor & Remote Action Pad
    // =========================================================================
    fn render_telemetry_panels(
        &mut self,
        ui: &mut Ui,
        ctx: &Arc<AegisRuntimeContext>,
        rt: &tokio::runtime::Handle,
    ) {
        let sc5 = ctx.sc_intel.sc5_telemetry.latest_frame();
        let panels = ctx.sc_intel.panel_store.get_panels();
        let active_id = ctx.sc_intel.panel_store.active_panel_id();
        let mut armed = ctx.sc_intel.get_settings().sc5_actions_enabled;

        // Deck switcher
        ui.horizontal_wrapped(|ui| {
            for p in &panels {
                let is_act = p.id == active_id;
                let style = if is_act { "PrimaryBtn" } else { "SecondaryBtn" };
                if styled_btn(ui, &format!("{} {}", p.icon, p.title), style).clicked() {
                    ctx.sc_intel.panel_store.set_active_panel(&p.id);
                }
            }
        });

        // Status + controls row
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("{} {}", ph::BROADCAST, sc5.status_text))
                    .size(11.0)
                    .color(if sc5.is_connected {
                        ACCENT_EMERALD_LIGHT
                    } else {
                        TEXT_SECONDARY
                    }),
            );
            ui.separator();
            let arm_col = if armed { ACCENT_AMBER_LIGHT } else { TEXT_SECONDARY };
            if ui
                .checkbox(
                    &mut armed,
                    RichText::new(format!("{} Arm Remote Actions", ph::LOCK_OPEN)).color(arm_col),
                )
                .on_hover_text("Action buttons send key actions to Star Citizen via the SC 5.0 link")
                .changed()
            {
                ctx.sc_intel.update_settings(|s| s.sc5_actions_enabled = armed);
            }
            ui.separator();
            let edit_lbl = if self.deck_edit_mode {
                format!("{} Done Editing", ph::CHECK)
            } else {
                format!("{} Edit Deck", ph::PENCIL_SIMPLE)
            };
            if ui.selectable_label(self.deck_edit_mode, edit_lbl).clicked() {
                self.deck_edit_mode = !self.deck_edit_mode;
            }
        });
        if !armed {
            ui.label(
                RichText::new("Action buttons are locked — tick \"Arm Remote Actions\" to send them to the game.")
                    .size(10.5)
                    .color(TEXT_MUTED),
            );
        }
        show_status(ui, &self.action_status);

        let active_panel = ctx.sc_intel.panel_store.get_active_panel();

        if self.deck_edit_mode {
            draw_card(ui, BORDER_CYAN, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("New deck:").color(TEXT_SECONDARY));
                    ui.add_sized(
                        [150.0, 22.0],
                        egui::TextEdit::singleline(&mut self.new_panel_title)
                            .hint_text("Deck title..."),
                    );
                    ui.add(egui::DragValue::new(&mut self.new_panel_cols).range(1..=3).suffix(" cols"));
                    if styled_btn(ui, &format!("{} Create", ph::PLUS), "PrimaryBtn").clicked() {
                        ctx.sc_intel.panel_store.create_panel(
                            &self.new_panel_title,
                            ph::TARGET,
                            self.new_panel_cols,
                            &[WIDGET_SHIP_MASTER_MODE, WIDGET_SHIELDS_FACES, WIDGET_FLIGHT_INSTRUMENTS, WIDGET_ACTION_PAD],
                        );
                        self.new_panel_title.clear();
                    }
                    ui.separator();
                    if !active_panel.is_default_seed
                        && styled_btn(ui, &format!("{} Delete \"{}\"", ph::TRASH, active_panel.title), "DangerBtn")
                            .clicked()
                    {
                        ctx.sc_intel.panel_store.delete_panel(&active_panel.id);
                    }
                    if styled_btn(ui, &format!("{} Reset All Decks", ph::ARROW_COUNTER_CLOCKWISE), "WarnBtn")
                        .on_hover_text("Restores the 6 default decks and removes custom ones")
                        .clicked()
                    {
                        ctx.sc_intel.panel_store.reset_to_default_panels();
                    }
                });
                ui.label(
                    RichText::new("Use the dropdown on each card to swap which widget it shows.")
                        .size(10.5)
                        .color(TEXT_MUTED),
                );
            });
            ui.add_space(4.0);
        }

        ui.separator();

        let cols = active_panel.columns.clamp(1, 3) as usize;
        let edit = self.deck_edit_mode;
        let status = Arc::clone(&self.action_status);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // Build rows: full-width slots get their own row, others are packed `cols` per row.
            let mut rows: Vec<Vec<&ScPanelSlot>> = Vec::new();
            let mut cur: Vec<&ScPanelSlot> = Vec::new();
            for slot in &active_panel.slots {
                if slot.full_width || cols == 1 {
                    if !cur.is_empty() {
                        rows.push(std::mem::take(&mut cur));
                    }
                    rows.push(vec![slot]);
                } else {
                    cur.push(slot);
                    if cur.len() == cols {
                        rows.push(std::mem::take(&mut cur));
                    }
                }
            }
            if !cur.is_empty() {
                rows.push(cur);
            }

            let mut pending_mfd_lookup: Option<String> = None;
            for row in rows {
                let n = if row.len() == 1 && row[0].full_width { 1 } else { cols };
                ui.columns(n, |columns| {
                    for (i, slot) in row.iter().enumerate() {
                        let col_ui = &mut columns[i];
                        draw_card(col_ui, BORDER_SUBTLE, |ui| {
                            ui.set_width(ui.available_width());
                            render_mfd_slot_card(
                                ui,
                                ctx,
                                rt,
                                &active_panel.id,
                                slot,
                                &sc5,
                                armed,
                                edit,
                                &status,
                                &mut pending_mfd_lookup,
                            );
                        });
                    }
                });
                ui.add_space(6.0);
            }
            if let Some(h) = pending_mfd_lookup {
                self.trigger_main_rsi_lookup(&h, ctx, rt, false, true, Some(ui.ctx().clone()));
            }
        });
    }

    // =========================================================================
    // 2. Star Citizen Intel, Seen Contacts, RSI Lookup & BOLO Watchlist
    // =========================================================================
    fn render_sc_intel_bolo(
        &mut self,
        ui: &mut Ui,
        ctx: &Arc<AegisRuntimeContext>,
        rt: &tokio::runtime::Handle,
    ) {
        // RSI Citizen Lookup Bar & Structured Dossier Card
        let mut pending_lookup: Option<(String, bool)> = None;
        draw_card(ui, BORDER_SUBTLE, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("{} RSI Dossier:", ph::MAGNIFYING_GLASS))
                        .strong()
                        .color(ACCENT_CYAN),
                );
                let resp = ui.add_sized(
                    [180.0, 24.0],
                    egui::TextEdit::singleline(&mut self.rsi_search_input)
                        .hint_text("Pilot handle or moniker..."),
                );
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if styled_btn(ui, "Lookup", "PrimaryBtn").clicked() || enter {
                    let h = self.rsi_search_input.trim().trim_start_matches('@').to_string();
                    if !h.is_empty() {
                        pending_lookup = Some((h, true));
                    }
                }
                if styled_btn(ui, ph::ARROW_CLOCKWISE, "SecondaryBtn")
                    .on_hover_text("Force fresh RSI lookup (bypass cache)")
                    .clicked()
                {
                    let h = self.rsi_search_input.trim().trim_start_matches('@').to_string();
                    if !h.is_empty() {
                        pending_lookup = Some((h, true));
                    }
                }
                let q_url = citizen_profile_url(&self.rsi_search_input);
                if !q_url.is_empty()
                    && styled_btn(ui, &format!("{} RSI", ph::ARROW_SQUARE_OUT), "SecondaryBtn")
                        .on_hover_text(format!("Open {}", q_url))
                        .clicked()
                {
                    open_external_url(&q_url);
                }
            });

            let snap = self.rsi_lookup.lock().map(|g| g.clone()).unwrap_or_default();
            if let Some(ref loading) = snap.loading_handle {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new(format!("Resolving RSI Dossier for @{}...", loading))
                            .size(11.0)
                            .color(ACCENT_CYAN),
                    );
                });
            }

            if let Some(ref prof) = snap.profile {
                ui.add_space(4.0);
                let live_bolo = ctx.sc_intel.evaluate_pilot_bolo(&prof.handle);
                let bolo = if live_bolo.standing != BoloStanding::None {
                    live_bolo
                } else {
                    snap.bolo.clone().unwrap_or(live_bolo)
                };
                let rsi_url = if !prof.profile_url.is_empty() {
                    prof.profile_url.clone()
                } else {
                    citizen_profile_url(&prof.handle)
                };
                let disp_suffix = if !prof.display_name.is_empty()
                    && !prof.display_name.eq_ignore_ascii_case(&prof.handle)
                {
                    format!(" ({})", prof.display_name)
                } else {
                    String::new()
                };

                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("{} {}{}", ph::CHECK_CIRCLE, prof.handle, disp_suffix))
                            .size(12.0)
                            .strong()
                            .color(ACCENT_EMERALD_LIGHT),
                    );
                    if !bolo.badge_text.is_empty() {
                        let bcol = match bolo.standing {
                            BoloStanding::Kos => ACCENT_CRIMSON_LIGHT,
                            BoloStanding::Watch => ACCENT_AMBER_LIGHT,
                            BoloStanding::Ally => ACCENT_EMERALD_LIGHT,
                            BoloStanding::None => TEXT_SECONDARY,
                        };
                        ui.label(
                            RichText::new(sanitize_legacy_icons(&bolo.badge_text))
                                .size(11.0)
                                .strong()
                                .color(bcol),
                        );
                    }
                    if !rsi_url.is_empty()
                        && compact_link_chip(
                            ui,
                            &format!("{} Open RSI", ph::ARROW_SQUARE_OUT),
                            ACCENT_SKY,
                            BORDER_CYAN,
                            BG_PILL,
                            &format!("Open {}", rsi_url),
                        )
                        .clicked()
                    {
                        open_external_url(&rsi_url);
                    }
                    if ui.small_button("KOS").on_hover_text("Add pilot to BOLO as KOS").clicked() {
                        ctx.bolo.upsert(&prof.handle, false, BoloStanding::Kos, "RSI Dossier");
                    }
                    if ui.small_button("Watch").clicked() {
                        ctx.bolo.upsert(&prof.handle, false, BoloStanding::Watch, "RSI Dossier");
                    }
                    if ui.small_button("Ally").clicked() {
                        ctx.bolo.upsert(&prof.handle, false, BoloStanding::Ally, "RSI Dossier");
                    }
                });

                let mut meta_parts = Vec::new();
                meta_parts.push(format!(
                    "Age: {}",
                    if prof.account_age.is_empty() { "—" } else { prof.account_age.as_str() }
                ));
                meta_parts.push(format!(
                    "Enlisted: {}",
                    if prof.enlisted.is_empty() { "—" } else { prof.enlisted.as_str() }
                ));
                if !prof.uee_record.is_empty() {
                    meta_parts.push(format!("Record: {}", prof.uee_record));
                }
                if !prof.location.is_empty() {
                    meta_parts.push(prof.location.clone());
                }
                if !prof.fluency.is_empty() {
                    meta_parts.push(prof.fluency.clone());
                }
                if !prof.resolved_via.is_empty() {
                    meta_parts.push(format!("via {}", prof.resolved_via));
                }
                ui.label(
                    RichText::new(meta_parts.join(" · "))
                        .size(11.0)
                        .color(if prof.is_new_account { ACCENT_AMBER_LIGHT } else { TEXT_SECONDARY }),
                );

                ui.horizontal_wrapped(|ui| {
                    let mut any_org = false;
                    if let Some(ref main_org) = prof.main_org {
                        ui.label(RichText::new("Main:").size(10.5).color(TEXT_MUTED));
                        render_org_link_chip(ui, main_org, true);
                        any_org = true;
                    }
                    if !prof.affiliated_orgs.is_empty() {
                        ui.label(RichText::new("Affil:").size(10.5).color(TEXT_MUTED));
                        for a in prof.affiliated_orgs.iter().take(4) {
                            render_org_link_chip(ui, a, true);
                        }
                        if prof.affiliated_orgs.len() > 4 {
                            ui.label(
                                RichText::new(format!("+{} more", prof.affiliated_orgs.len() - 4))
                                    .size(10.5)
                                    .color(TEXT_MUTED),
                            );
                        }
                        any_org = true;
                    }
                    if !any_org {
                        let txt = if prof.orgs_summary.is_empty() {
                            "No Org (Freelancer)"
                        } else {
                            prof.orgs_summary.as_str()
                        };
                        ui.label(RichText::new(txt).size(11.0).color(TEXT_MUTED));
                    }
                });
            } else if let Some(ref err) = snap.error {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("{} {}", ph::WARNING, err))
                        .size(11.0)
                        .color(ACCENT_AMBER_LIGHT),
                );
                if !snap.suggestions.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Try:").size(10.5).color(TEXT_MUTED));
                        for sg in &snap.suggestions {
                            let lbl = if sg.org_sid.is_empty() {
                                format!("@{}", sg.handle)
                            } else {
                                format!("@{} [{}]", sg.handle, sg.org_sid)
                            };
                            if compact_link_chip(
                                ui,
                                &lbl,
                                ACCENT_SKY,
                                BORDER_PILL,
                                BG_PILL,
                                "Run main lookup for this citizen",
                            )
                            .clicked()
                            {
                                pending_lookup = Some((sg.handle.clone(), false));
                            }
                        }
                    });
                }
            }
        });

        ui.add_space(6.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // Seen Contacts & Game.log Sightings
            let seen = ctx.sc_intel.latest_seen();
            let ship_owners = ctx.sc_intel.tailer.get_recent_ship_owners(1800);
            let prox_ships = ctx.sc_intel.tailer.get_active_proximity_ships();
            let muted = ctx.sc_intel.get_settings().muted_pilots;
            draw_card(ui, BORDER_CYAN, |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} SEEN CONTACTS ({} pilots, {} ship tags)",
                        ph::EYE,
                        seen.characters.len(),
                        seen.ship_tags.len(),
                    ))
                    .strong()
                    .color(ACCENT_CYAN),
                );
                for c in &seen.characters {
                    let is_muted = muted.iter().any(|m| m.eq_ignore_ascii_case(&c.handle));
                    ui.horizontal_wrapped(|ui| {
                        let col = match c.bolo.standing {
                            BoloStanding::Kos => ACCENT_CRIMSON_LIGHT,
                            BoloStanding::Watch => ACCENT_AMBER_LIGHT,
                            BoloStanding::Ally => ACCENT_EMERALD_LIGHT,
                            BoloStanding::None => if is_muted { TEXT_MUTED } else { TEXT_PRIMARY },
                        };
                        let icon = if c.low_confidence { "?" } else { ph::USER };
                        ui.label(RichText::new(icon).size(11.0).color(col));

                        let mut clicked_handle: Option<String> = None;
                        render_pilot_handle_and_links(ui, ctx, &c.handle, col, false, &mut clicked_handle);
                        if let Some(h) = clicked_handle {
                            pending_lookup = Some((h, false));
                        }

                        if !c.account_age.is_empty() {
                            ui.label(RichText::new(format!("[{}]", c.account_age)).size(10.5).color(col));
                        }

                        let mut rendered_org_chip = false;
                        if let Some(ref m_org) = c.main_org {
                            render_org_link_chip(ui, m_org, false);
                            rendered_org_chip = true;
                        }
                        let aff_cap = if c.main_org.is_some() { 2 } else { 3 };
                        for a in c.affiliated_orgs.iter().take(aff_cap) {
                            render_org_link_chip(ui, a, false);
                            rendered_org_chip = true;
                        }
                        if !rendered_org_chip {
                            let sum = sanitize_legacy_icons(&c.orgs_summary);
                            if !sum.is_empty() {
                                ui.label(RichText::new(sum).size(10.5).color(TEXT_SECONDARY));
                            }
                        }

                        ui.label(RichText::new(format!("({}s ago)", c.ago_sec)).size(10.5).color(TEXT_MUTED));
                        if ui.small_button("KOS").on_hover_text("Add to BOLO as Kill-On-Sight").clicked() {
                            ctx.bolo.upsert(&c.handle, false, BoloStanding::Kos, "Seen board");
                        }
                        if ui.small_button("Watch").clicked() {
                            ctx.bolo.upsert(&c.handle, false, BoloStanding::Watch, "Seen board");
                        }
                        if ui.small_button("Ally").clicked() {
                            ctx.bolo.upsert(&c.handle, false, BoloStanding::Ally, "Seen board");
                        }
                        let mute_lbl = if is_muted { "Unmute" } else { "Mute" };
                        if ui.small_button(mute_lbl).on_hover_text("Hide this pilot from HUD toasts").clicked() {
                            let h = c.handle.clone();
                            ctx.sc_intel.update_settings(|s| {
                                if is_muted {
                                    s.muted_pilots.retain(|m| !m.eq_ignore_ascii_case(&h));
                                } else {
                                    s.muted_pilots.push(h);
                                }
                            });
                        }
                    });
                }
                for tag in &seen.ship_tags {
                    let tcol = if tag.iff == "HOSTILE" { ACCENT_CRIMSON_LIGHT } else { TEXT_SECONDARY };
                    ui.label(
                        RichText::new(format!(
                            "{} {} [{}] {} ({}x · {}s ago)",
                            ph::TARGET,
                            tag.tag,
                            tag.iff,
                            tag.distance,
                            tag.sightings,
                            tag.ago_sec
                        ))
                        .size(10.5)
                        .color(tcol),
                    );
                }
                for own in &ship_owners {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("{} Comms:", ph::BROADCAST)).size(10.5).color(ACCENT_CYAN));
                        let mut clicked_handle: Option<String> = None;
                        render_pilot_handle_and_links(ui, ctx, &own.handle, TEXT_PRIMARY, true, &mut clicked_handle);
                        if let Some(h) = clicked_handle {
                            pending_lookup = Some((h, false));
                        }
                        ui.label(RichText::new(format!("· {}", own.ship_name)).size(10.5).color(TEXT_SECONDARY));
                    });
                }
                for p in &prox_ships {
                    ui.label(
                        RichText::new(format!("{} {} (Radar Bubble)", ph::BROADCAST, p.ship_name))
                            .size(10.5)
                            .color(TEXT_SECONDARY),
                    );
                }
                if seen.characters.is_empty() && seen.ship_tags.is_empty() && ship_owners.is_empty() && prox_ships.is_empty() {
                    ui.label(
                        RichText::new("No contacts on board yet.")
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                }
            });

            ui.add_space(8.0);
            // BOLO Watchlist Editor
            draw_card(ui, BORDER_SUBTLE, |ui| {
                ui.label(
                    RichText::new(format!("{} BOLO / KOS / ALLY IFF WATCHLIST", ph::SIREN))
                        .strong()
                        .color(ACCENT_CRIMSON_LIGHT),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.add_sized(
                        [130.0, 22.0],
                        egui::TextEdit::singleline(&mut self.bolo_target_input).hint_text("Handle or Org SID"),
                    );
                    ui.checkbox(&mut self.bolo_is_org, "Org SID");
                    let standings = ["KOS", "WATCH", "ALLY"];
                    egui::ComboBox::from_id_salt("bolo_st_combo")
                        .selected_text(standings[self.bolo_standing_idx.min(2)])
                        .width(75.0)
                        .show_ui(ui, |ui| {
                            for (i, &s) in standings.iter().enumerate() {
                                ui.selectable_value(&mut self.bolo_standing_idx, i, s);
                            }
                        });
                    ui.add_sized(
                        [130.0, 22.0],
                        egui::TextEdit::singleline(&mut self.bolo_note_input).hint_text("Reason / note"),
                    );
                    if styled_btn(ui, &format!("{} Add", ph::PLUS), "DangerBtn").clicked()
                        && !self.bolo_target_input.trim().is_empty()
                    {
                        let st = match self.bolo_standing_idx {
                            0 => BoloStanding::Kos,
                            1 => BoloStanding::Watch,
                            _ => BoloStanding::Ally,
                        };
                        ctx.bolo.upsert(&self.bolo_target_input, self.bolo_is_org, st, &self.bolo_note_input);
                        self.bolo_target_input.clear();
                        self.bolo_note_input.clear();
                    }
                });
                let entries = ctx.bolo.get_all_entries();
                if entries.is_empty() {
                    ui.label(RichText::new("Watchlist is empty.").size(11.0).color(TEXT_MUTED));
                }
                for entry in entries {
                    ui.horizontal_wrapped(|ui| {
                        let col = match entry.standing.to_ascii_uppercase().as_str() {
                            "KOS" => ACCENT_CRIMSON_LIGHT,
                            "WATCH" => ACCENT_AMBER_LIGHT,
                            "ALLY" => ACCENT_EMERALD_LIGHT,
                            _ => TEXT_SECONDARY,
                        };
                        ui.label(RichText::new(format!("[{}]", entry.standing)).size(11.0).strong().color(col));
                        if entry.is_org {
                            let org = ctx
                                .sc_intel
                                .get_cached_org_by_sid(&entry.target)
                                .unwrap_or_else(|| RsiOrgSummary {
                                    sid: entry.target.clone(),
                                    name: entry.target.clone(),
                                    url: org_profile_url(&entry.target),
                                    ..Default::default()
                                });
                            render_org_link_chip(ui, &org, false);
                            let note_s = if entry.note.is_empty() {
                                "(ORG)".to_string()
                            } else {
                                format!("(ORG) — {}", entry.note)
                            };
                            ui.label(RichText::new(note_s).size(11.0).color(col));
                        } else {
                            let mut clicked_handle: Option<String> = None;
                            render_pilot_handle_and_links(ui, ctx, &entry.target, col, true, &mut clicked_handle);
                            if let Some(h) = clicked_handle {
                                pending_lookup = Some((h, false));
                            }
                            if !entry.note.is_empty() {
                                ui.label(RichText::new(format!("— {}", entry.note)).size(11.0).color(col));
                            }
                        }
                        if ui.small_button(ph::X).on_hover_text("Remove").clicked() {
                            ctx.bolo.remove(&entry.target, entry.is_org);
                        }
                    });
                }
            });

            ui.add_space(8.0);
            // Combat Kill Feed
            let kd = ctx.sc_intel.tailer.compute_session_kd();
            draw_card(ui, BORDER_SUBTLE, |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} SESSION COMBAT LOG ({}K / {} PvP / {}D)",
                        ph::SWORD,
                        kd.kills_total,
                        kd.kills_pvp,
                        kd.deaths
                    ))
                    .strong()
                    .color(ACCENT_CYAN),
                );
                let kills = ctx.sc_intel.get_filtered_kills(false);
                if kills.is_empty() {
                    ui.label(RichText::new("No combat events this session.").size(11.0).color(TEXT_MUTED));
                }
                for k in kills.iter().rev().take(30) {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("[{}]", k.time_text)).size(11.0).color(TEXT_MUTED));
                        let mut clicked_k: Option<String> = None;
                        render_pilot_handle_and_links(ui, ctx, &k.killer, TEXT_PRIMARY, true, &mut clicked_k);
                        if let Some(h) = clicked_k {
                            pending_lookup = Some((h, false));
                        }
                        ui.label(RichText::new(ph::ARROW_RIGHT).size(11.0).color(TEXT_SECONDARY));
                        let mut clicked_v: Option<String> = None;
                        render_pilot_handle_and_links(ui, ctx, &k.victim, TEXT_PRIMARY, true, &mut clicked_v);
                        if let Some(h) = clicked_v {
                            pending_lookup = Some((h, false));
                        }
                        ui.label(
                            RichText::new(format!("· {} [{}]", k.ship_name, k.method_tag))
                                .size(11.0)
                                .color(TEXT_SECONDARY),
                        );
                    });
                }
            });
        });

        if let Some((h, refresh)) = pending_lookup {
            self.trigger_main_rsi_lookup(&h, ctx, rt, refresh, false, Some(ui.ctx().clone()));
        }
    }

    // =========================================================================
    // 3. Embedded Lazy `wry` (`WebView2`) Verse MFD Deck
    // =========================================================================
    fn render_verse_mfd(&mut self, ui: &mut Ui, ctx: &Arc<AegisRuntimeContext>, parent_hwnd: Option<isize>) {
        let tools = ctx.verse_registry.get_all_tools();
        let active_id = self.webview_host.active_tool_id().to_string();

        ui.horizontal_wrapped(|ui| {
            for t in &tools {
                let is_act = t.id.eq_ignore_ascii_case(&active_id);
                let style = if is_act { "PrimaryBtn" } else { "SecondaryBtn" };
                if styled_btn(ui, &format!("{} {}", t.icon, t.title), style)
                    .on_hover_text(&t.description)
                    .clicked()
                {
                    ctx.verse_registry
                        .update_settings(|s| s.last_active_tool_id = t.id.clone());
                    self.webview_host.navigate_tool(&t.id, &t.url, None);
                }
            }
            if ui
                .selectable_label(self.verse_manage_open, format!("{} Manage", ph::PLUS))
                .on_hover_text("Pin or remove custom MFD sites")
                .clicked()
            {
                self.verse_manage_open = !self.verse_manage_open;
            }
        });

        if self.verse_manage_open {
            draw_card(ui, BORDER_CYAN, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.add_sized(
                        [140.0, 22.0],
                        egui::TextEdit::singleline(&mut self.custom_tool_title).hint_text("Tab title"),
                    );
                    ui.add_sized(
                        [260.0, 22.0],
                        egui::TextEdit::singleline(&mut self.custom_tool_url).hint_text("https://..."),
                    );
                    if styled_btn(ui, &format!("{} Pin Site", ph::PUSH_PIN), "PrimaryBtn").clicked() {
                        if let Some(def) = ctx.verse_registry.add_custom_tool(
                            &self.custom_tool_title,
                            &self.custom_tool_url,
                            ph::LINK,
                        ) {
                            self.webview_host.navigate_tool(&def.id, &def.url, None);
                            self.custom_tool_title.clear();
                            self.custom_tool_url.clear();
                        }
                    }
                });
                let customs: Vec<_> = tools.iter().filter(|t| t.is_custom).collect();
                if customs.is_empty() {
                    ui.label(RichText::new("No custom sites pinned.").size(10.5).color(TEXT_MUTED));
                }
                for t in customs {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{} {} — {}", t.icon, t.title, t.url)).size(11.0));
                        if ui.small_button(ph::TRASH).on_hover_text("Remove").clicked() {
                            ctx.verse_registry.remove_custom_tool(&t.id);
                        }
                    });
                }
            });
        }

        ui.horizontal(|ui| {
            if ui.button(ph::CARET_LEFT).on_hover_text("Back").clicked() {
                self.webview_host.go_back();
            }
            if ui.button(ph::CARET_RIGHT).on_hover_text("Forward").clicked() {
                self.webview_host.go_forward();
            }
            if ui.button(ph::ARROW_CLOCKWISE).on_hover_text("Reload").clicked() {
                self.webview_host.reload();
            }
            if ui.button(ph::ARROW_SQUARE_OUT).on_hover_text("Open in desktop browser").clicked() {
                self.webview_host.open_external();
            }

            let resp = ui.add_sized(
                [(ui.available_width() - 190.0).max(120.0), 24.0],
                egui::TextEdit::singleline(&mut self.verse_inject_input)
                    .hint_text("Search this tool, or paste an https:// URL and press Enter..."),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let txt = self.verse_inject_input.trim().to_string();
                if txt.starts_with("http://") || txt.starts_with("https://") {
                    self.webview_host.navigate_custom_url(&txt);
                } else if !txt.is_empty() {
                    self.webview_host.inject_search(&txt);
                }
            }

            let ship = ctx.sc_intel.latest_telemetry().ship_name;
            let ship_lbl = if ship.is_empty() {
                format!("{} Ship: Standby", ph::ROCKET_LAUNCH)
            } else {
                format!("{} {}", ph::ROCKET_LAUNCH, ship)
            };
            if ui
                .button(RichText::new(ship_lbl).size(10.5).color(ACCENT_SKY))
                .on_hover_text("Search the active tool for your current ship")
                .clicked()
                && !ship.is_empty()
            {
                self.webview_host.inject_search(&ship);
            }
        });

        // Reserve the remaining area for the child WebView2 HWND
        let avail = ui.available_size();
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(avail.x.max(100.0), (avail.y - 4.0).max(120.0)),
            egui::Sense::hover(),
        );
        ui.painter()
            .rect_stroke(rect, 4.0, egui::Stroke::new(1.0_f32, BORDER_SUBTLE));
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            if parent_hwnd.is_some() {
                "Loading Verse tool…"
            } else {
                "Open Verse MFD inside the Slide-Down Drawer to use the embedded browser"
            },
            FontId::proportional(13.0),
            TEXT_SECONDARY,
        );

        if let Some(err_msg) = self.webview_host.last_error().map(|s| s.to_string()) {
            draw_card(ui, ACCENT_AMBER, |ui| {
                ui.label(
                    RichText::new(format!("{} WebView2 Unavailable", ph::WARNING))
                        .strong()
                        .color(ACCENT_AMBER_LIGHT),
                );
                ui.label(RichText::new(&err_msg).size(11.0).color(TEXT_SECONDARY));
                ui.horizontal(|ui| {
                    if styled_btn(
                        ui,
                        &format!("{} Get WebView2 Runtime", ph::ARROW_SQUARE_OUT),
                        "PrimaryBtn",
                    )
                    .clicked()
                    {
                        VerseWebViewHost::open_url_in_default_browser(WEBVIEW2_RUNTIME_URL);
                    }
                    if styled_btn(ui, &format!("{} Open Tool in Browser", ph::GLOBE), "SecondaryBtn")
                        .clicked()
                    {
                        self.webview_host.open_external();
                    }
                    if ui.small_button("Retry").clicked() {
                        self.webview_host.clear_error();
                    }
                });
            });
            return;
        }

        if let Some(hwnd) = parent_hwnd {
            self.webview_host.sync_in_drawer(
                hwnd,
                rect.min.x as f64,
                rect.min.y as f64,
                rect.width() as f64,
                rect.height() as f64,
            );
        }
    }

    // =========================================================================
    // 4. Native UEX Corp API 2.0 Commodity & Ship Showroom Terminal
    // =========================================================================
    fn render_uex_terminal(&mut self, ui: &mut Ui, ctx: &Arc<AegisRuntimeContext>, rt: &tokio::runtime::Handle) {
        if !self.uex_initialized {
            self.uex_initialized = true;
            // Make sure live data is pulled (stale-guarded, 15 min) before the first search.
            self.trigger_uex_search(ctx, rt, false, true);
        }

        let mut retrigger = false;
        ui.horizontal_wrapped(|ui| {
            let resp = ui.add_sized(
                [220.0, 24.0],
                egui::TextEdit::singleline(&mut self.uex_query)
                    .hint_text("Search commodity or ship (Gold, Laranite, Taurus)..."),
            );
            retrigger |= resp.changed();
            if !self.uex_show_ships {
                retrigger |= ui
                    .add(egui::DragValue::new(&mut self.uex_scu_override).range(1..=5000).suffix(" SCU"))
                    .on_hover_text("Cargo capacity used for full-load profit")
                    .changed();
                let ship = ctx.sc_intel.latest_telemetry().ship_name;
                if !ship.is_empty()
                    && ui
                        .small_button(format!("{} Use my ship", ph::ROCKET_LAUNCH))
                        .on_hover_text(format!("Set SCU from {}", ship))
                        .clicked()
                {
                    let c = Arc::clone(ctx);
                    let out_c = Arc::clone(&self.uex_commodities);
                    let q = self.uex_query.clone();
                    rt.spawn(async move {
                        if let Some(spec) = c.uex.resolve_ship_spec(&ship).await {
                            if spec.scu > 0 {
                                let comms = c.uex.search_commodities(&q, spec.scu).await;
                                if let Ok(mut g) = out_c.lock() {
                                    *g = comms;
                                }
                            }
                        }
                    });
                }
            }
            ui.separator();
            if ui.selectable_label(!self.uex_show_ships, format!("{} Commodities", ph::COINS)).clicked() {
                self.uex_show_ships = false;
                retrigger = true;
            }
            if ui.selectable_label(self.uex_show_ships, format!("{} Ship Showroom", ph::ROCKET_LAUNCH)).clicked() {
                self.uex_show_ships = true;
                retrigger = true;
            }
            ui.separator();
            if styled_btn(ui, &format!("{} Refresh Live", ph::ARROW_CLOCKWISE), "SecondaryBtn").clicked() {
                self.trigger_uex_search(ctx, rt, true, true);
            }
            let busy = self.uex_busy.lock().map(|g| *g).unwrap_or(false);
            if busy {
                ui.spinner();
            }
            ui.label(RichText::new(ctx.uex.last_data_source()).size(10.5).color(TEXT_MUTED));
        });
        if retrigger {
            self.trigger_uex_search(ctx, rt, false, false);
        }
        ui.separator();

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if self.uex_show_ships {
                if let Ok(ships) = self.uex_ships.lock() {
                    if ships.is_empty() {
                        ui.label(RichText::new("No ships match.").color(TEXT_MUTED));
                    }
                    for s in ships.iter().take(80) {
                        draw_card(ui, BORDER_SUBTLE, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&s.name).strong().color(Color32::WHITE));
                                ui.label(RichText::new(format!("• {} SCU", s.scu)).color(ACCENT_CYAN));
                                if !s.pad_type.is_empty() {
                                    ui.label(RichText::new(format!("• Pad {}", s.pad_type)).size(11.0).color(TEXT_SECONDARY));
                                }
                                if s.pledge_usd > 0 {
                                    ui.label(
                                        RichText::new(format!("(${} USD)", s.pledge_usd))
                                            .size(11.0)
                                            .color(TEXT_MUTED),
                                    );
                                }
                            });
                            if s.purchase_quotes.is_empty() {
                                ui.label(RichText::new(format!("Buy: {}", s.showroom_location)).size(11.0).color(TEXT_SECONDARY));
                            }
                            for q in s.purchase_quotes.iter().take(3) {
                                ui.label(
                                    RichText::new(format!("Buy: {} aUEC @ {}", q.price_auec, q.terminal_name))
                                        .size(11.0)
                                        .color(ACCENT_EMERALD_LIGHT),
                                );
                            }
                            if s.rent_price_per_day_auec > 0 {
                                ui.label(
                                    RichText::new(format!(
                                        "Rent: {} aUEC/day @ {}",
                                        s.rent_price_per_day_auec, s.rental_location
                                    ))
                                    .size(10.5)
                                    .color(TEXT_SECONDARY),
                                );
                            }
                        });
                        ui.add_space(4.0);
                    }
                }
            } else if let Ok(comms) = self.uex_commodities.lock() {
                if comms.is_empty() {
                    ui.label(RichText::new("No commodities match.").color(TEXT_MUTED));
                }
                for c in comms.iter().take(60) {
                    draw_card(ui, BORDER_SUBTLE, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&c.name).strong().color(Color32::WHITE));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let txt = if c.best_buy_price > 0 {
                                    format!(
                                        "+{} aUEC/SCU  ·  +{} per {} SCU",
                                        c.profit_per_scu, c.estimated_full_load_profit, c.reference_scu
                                    )
                                } else {
                                    format!("Sells up to {} aUEC/SCU", c.best_sell_price)
                                };
                                ui.label(RichText::new(txt).strong().color(ACCENT_EMERALD_LIGHT));
                            });
                        });
                        let fmt_q = |q: &aegis_core::verse::uex::TerminalPriceQuote| {
                            if q.star_system.is_empty() {
                                format!("{} aUEC @ {}", q.price_per_scu, q.terminal_name)
                            } else {
                                format!("{} aUEC @ {} ({})", q.price_per_scu, q.terminal_name, q.star_system)
                            }
                        };
                        let buy = c
                            .best_buy_terminals
                            .first()
                            .map(fmt_q)
                            .unwrap_or_else(|| "Mine / Salvage / Loot".into());
                        let sell = c.best_sell_terminals.first().map(fmt_q).unwrap_or_else(|| "N/A".into());
                        ui.label(RichText::new(format!("Buy:  {}", buy)).size(11.0).color(TEXT_SECONDARY));
                        ui.label(RichText::new(format!("Sell: {}", sell)).size(11.0).color(ACCENT_CYAN));
                    });
                    ui.add_space(4.0);
                }
            }
        });
    }

    fn trigger_uex_search(
        &self,
        ctx: &Arc<AegisRuntimeContext>,
        rt: &tokio::runtime::Handle,
        force_refresh: bool,
        ensure_live: bool,
    ) {
        let q = self.uex_query.clone();
        let scu = self.uex_scu_override;
        let out_c = Arc::clone(&self.uex_commodities);
        let out_s = Arc::clone(&self.uex_ships);
        let busy = Arc::clone(&self.uex_busy);
        let c = Arc::clone(ctx);
        rt.spawn(async move {
            if ensure_live {
                if let Ok(mut b) = busy.lock() {
                    *b = true;
                }
                c.uex.refresh_live_market_data_if_stale(force_refresh).await;
            }
            let comms = c.uex.search_commodities(&q, scu).await;
            let ships = c.uex.search_ships(&q).await;
            if let Ok(mut g) = out_c.lock() {
                *g = comms;
            }
            if let Ok(mut g) = out_s.lock() {
                *g = ships;
            }
            if let Ok(mut b) = busy.lock() {
                *b = false;
            }
        });
    }

    // =========================================================================
    // 5. PYAM Executive Hangar 5-LED Tracker & Mission Timers
    // =========================================================================
    fn render_pyam_and_timers(&mut self, ui: &mut Ui, ctx: &Arc<AegisRuntimeContext>) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if let Ok(mut eh) = ctx.exec_hangar.lock() {
                let snap = eh.compute_snapshot();
                draw_card(ui, BORDER_CYAN, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} PYAM EXECUTIVE HANGAR — Cycle #{}",
                                ph::BANK,
                                snap.current_cycle_number
                            ))
                            .size(13.0)
                            .strong()
                            .color(ACCENT_CYAN),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let mut changed = None;
                            if eh.manual_offset_seconds.abs() > 0.1 && ui.small_button("Reset").clicked() {
                                changed = Some(0.0);
                            }
                            if ui.small_button("+15s").on_hover_text("Hangar opens later than shown").clicked() {
                                changed = Some(eh.manual_offset_seconds + 15.0);
                            }
                            if ui.small_button("-15s").on_hover_text("Hangar opens earlier than shown").clicked() {
                                changed = Some(eh.manual_offset_seconds - 15.0);
                            }
                            ui.label(
                                RichText::new(format!("Offset {:+.0}s", eh.manual_offset_seconds))
                                    .size(10.5)
                                    .color(TEXT_MUTED),
                            );
                            if let Some(off) = changed {
                                eh.manual_offset_seconds = off;
                                ctx.verse_registry.update_settings(|s| s.pyam_offset_seconds = off);
                            }
                        });
                    });

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        for c in &snap.led_colors {
                            let col = match c.as_str() {
                                "green" => ACCENT_EMERALD,
                                "red" => ACCENT_CRIMSON,
                                _ => Color32::from_rgb(0x1E, 0x29, 0x3B),
                            };
                            let (r, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
                            paint_glowing_led(ui.painter(), r.center(), 7.5, col, c != "off");
                        }
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!("{}  •  {}", snap.status_label, snap.countdown_text))
                                .font(FontId::monospace(14.0))
                                .strong()
                                .color(if snap.is_online { ACCENT_EMERALD_LIGHT } else { Color32::WHITE }),
                        );
                    });

                    let mut alert_5m = ctx.timers.alert_5m_before_pyam();
                    if ui
                        .checkbox(
                            &mut alert_5m,
                            format!("{} Phone push + Betty voice 5 minutes before PYAM opens", ph::DEVICE_MOBILE),
                        )
                        .changed()
                    {
                        ctx.timers.set_alert_5m_before_pyam(alert_5m);
                        ctx.verse_registry.update_settings(|s| s.alert_5m_before_pyam = alert_5m);
                    }

                    ui.separator();
                    for tr in &snap.upcoming_schedule {
                        ui.label(
                            RichText::new(format!(
                                "Cycle #{}: {:<17} @ {}",
                                tr.cycle_number,
                                tr.transition_type,
                                tr.timestamp_local.format("%a %b %d  %H:%M:%S")
                            ))
                            .font(FontId::monospace(11.0))
                            .color(TEXT_SECONDARY),
                        );
                    }
                });
            }

            ui.add_space(8.0);
            draw_card(ui, BORDER_SUBTLE, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(format!("{} PHONE-SYNCED MISSION & ASOP TIMERS", ph::TIMER))
                        .strong()
                        .color(ACCENT_CYAN),
                );
                let mut parse_err = false;
                ui.horizontal(|ui| {
                    let resp = ui.add_sized(
                        [240.0, 24.0],
                        egui::TextEdit::singleline(&mut self.quick_timer_input)
                            .hint_text("e.g. 14m Claim F7A, 1h30m Refinery, 45s Test"),
                    );
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if styled_btn(ui, &format!("{} Start Timer", ph::PLAY), "EmeraldBtn").clicked() || enter {
                        match MissionTimerService::try_parse_quick_timer_spec(&self.quick_timer_input) {
                            Some((dur, lbl)) => {
                                ctx.timers.start_timer(&lbl, dur, "ASOP / Tactical", true);
                            }
                            None => parse_err = true,
                        }
                    }
                });
                if parse_err {
                    set_status(&self.action_status, "Couldn't read that duration — try \"14m Label\" or \"1h30m Label\"", false);
                }
                show_status(ui, &self.action_status);
                ui.horizontal_wrapped(|ui| {
                    for (lbl, secs, cat) in [
                        ("4m30s Fighter Claim", 270u64, "ASOP Claim"),
                        ("14m Heavy Claim", 14 * 60, "ASOP Claim"),
                        ("30m CZ Keycard", 30 * 60, "Contested Zone"),
                        ("1h Refinery", 3600, "Refinery"),
                    ] {
                        if ui.small_button(lbl).clicked() {
                            ctx.timers.start_timer(lbl, Duration::from_secs(secs), cat, true);
                        }
                    }
                });
                ui.separator();
                let timers = ctx.timers.get_timers(true);
                if timers.is_empty() {
                    ui.label(RichText::new("No timers running.").size(11.0).color(TEXT_MUTED));
                }
                let any_done = timers.iter().any(|t| t.completed);
                for t in timers {
                    ui.horizontal(|ui| {
                        let total = t.total_duration_secs.max(1) as f32;
                        let frac = 1.0 - (t.remaining_duration().as_secs_f32() / total).clamp(0.0, 1.0);
                        let (txt, col) = if t.completed {
                            (format!("{} {} ({}) — DONE", ph::CHECK_CIRCLE, t.label, t.category), ACCENT_EMERALD_LIGHT)
                        } else {
                            (
                                format!("{} {} ({}) — {}", ph::CLOCK, t.label, t.category, t.remaining_text()),
                                Color32::WHITE,
                            )
                        };
                        ui.label(RichText::new(txt).strong().color(col));
                        ui.add(egui::ProgressBar::new(frac).desired_width(90.0).desired_height(6.0));
                        let btn = if t.completed { "Dismiss" } else { "Cancel" };
                        if ui.small_button(btn).clicked() {
                            ctx.timers.cancel_timer(&t.id);
                        }
                    });
                }
                if any_done && ui.small_button("Clear finished").clicked() {
                    ctx.timers.clear_completed();
                }
            });
        });
    }

    // =========================================================================
    // 7. Settings
    // =========================================================================
    fn render_settings(&mut self, ui: &mut Ui, ctx: &Arc<AegisRuntimeContext>, rt: &tokio::runtime::Handle) {
        show_status(ui, &self.settings_status);
        let mut pending_settings_lookup: Option<String> = None;

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let mut sc_cfg = ctx.sc_intel.get_settings();

            // ---- SC 5.0 Telemetry Link -----------------------------------------------------
            egui::CollapsingHeader::new(RichText::new(format!("{} SC 5.0 TELEMETRY LINK", ph::BROADCAST)).strong().color(ACCENT_CYAN))
                .default_open(true)
                .show(ui, |ui| {
                    let frame = ctx.sc_intel.sc5_telemetry.latest_frame();
                    ui.label(
                        RichText::new(format!("Status: {} ({})", frame.status_text, frame.auth_state))
                            .size(11.0)
                            .color(if frame.is_connected { ACCENT_EMERALD_LIGHT } else { TEXT_SECONDARY }),
                    );
                    let mut changed = false;
                    changed |= ui.checkbox(&mut sc_cfg.sc5_telemetry_enabled, "Enable SC 5.0 telemetry link").changed();
                    ui.horizontal(|ui| {
                        ui.label("Port:");
                        changed |= ui.add(egui::DragValue::new(&mut sc_cfg.sc5_telemetry_port).range(1024..=65535)).changed();
                        ui.label("Channel:");
                        egui::ComboBox::from_id_salt("sc5_channel")
                            .selected_text(sc_cfg.sc5_preferred_channel.clone())
                            .show_ui(ui, |ui| {
                                for ch in ["AUTO", "LIVE", "PTU", "EPTU", "TECH-PREVIEW", "HOTFIX"] {
                                    if ui.selectable_value(&mut sc_cfg.sc5_preferred_channel, ch.to_string(), ch).changed() {
                                        changed = true;
                                    }
                                }
                            });
                        ui.label("UI rate:");
                        changed |= ui.add(egui::Slider::new(&mut sc_cfg.sc5_ui_emit_hz, 1.0..=20.0).suffix(" Hz")).changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label("Manual passphrase:");
                        ui.add_sized([180.0, 22.0], egui::TextEdit::singleline(&mut self.sc5_pass_input).password(true).hint_text("auto-discovered if empty"));
                        if ui.small_button("Save").clicked() {
                            sc_cfg.sc5_manual_passphrase = self.sc5_pass_input.trim().to_string();
                            changed = true;
                        }
                    });
                    changed |= ui.checkbox(&mut sc_cfg.sc5_actions_enabled, "Allow remote action buttons (MFD action pads)").changed();
                    if changed {
                        let c2 = sc_cfg.clone();
                        ctx.sc_intel.update_settings(|s| {
                            s.sc5_telemetry_enabled = c2.sc5_telemetry_enabled;
                            s.sc5_telemetry_port = c2.sc5_telemetry_port;
                            s.sc5_preferred_channel = c2.sc5_preferred_channel.clone();
                            s.sc5_ui_emit_hz = c2.sc5_ui_emit_hz;
                            s.sc5_manual_passphrase = c2.sc5_manual_passphrase.clone();
                            s.sc5_actions_enabled = c2.sc5_actions_enabled;
                        });
                        set_status(&self.settings_status, "SC 5.0 link settings saved (applies on next reconnect)", true);
                    }
                });

            // ---- HUD & Overlay --------------------------------------------------------------
            egui::CollapsingHeader::new(RichText::new(format!("{} HUD & OVERLAY", ph::DESKTOP)).strong().color(ACCENT_CYAN))
                .default_open(true)
                .show(ui, |ui| {
                    let mut changed = false;
                    changed |= ui.checkbox(&mut sc_cfg.hud_visible, "Show floating HUD cards").changed();
                    changed |= ui.checkbox(&mut sc_cfg.show_sc5_telemetry_hud, "SC 5.0 telemetry HUD cards").changed();
                    changed |= ui.checkbox(&mut sc_cfg.show_kill_feed_hud, "Combat kill feed HUD").changed();
                    changed |= ui.checkbox(&mut sc_cfg.show_seen_box_hud, "Contacts-seen HUD").changed();
                    changed |= ui.checkbox(&mut sc_cfg.show_pyam_topbar, "PYAM LEDs in Top Bar").changed();
                    changed |= ui.checkbox(&mut sc_cfg.pov_only, "Kill feed: only my kills/deaths").changed();
                    changed |= ui.checkbox(&mut sc_cfg.show_chaff, "Kill feed: show NPC / chaff kills").changed();
                    changed |= ui.add(egui::Slider::new(&mut sc_cfg.fade_seconds, 5..=120).text("HUD fade (s)")).changed();
                    changed |= ui.add(egui::Slider::new(&mut sc_cfg.drawer_opacity, 0.50..=1.0).text("Drawer glass opacity")).changed();
                    let mut reserve = self.reserve_screen_space.load(Ordering::Relaxed);
                    if ui
                        .checkbox(
                            &mut reserve,
                            format!(
                                "{} Reserve screen space & nudge windowed apps below Top Bar (opt-in)",
                                ph::MAGNET
                            ),
                        )
                        .on_hover_text("Off by default for multi-monitor / multi-DPI safety")
                        .changed()
                    {
                        self.reserve_screen_space.store(reserve, Ordering::Relaxed);
                        if let Some(ref cb) = self.on_reserve_screen_space_changed {
                            cb(reserve);
                        }
                    }
                    if changed {
                        let c2 = sc_cfg.clone();
                        ctx.sc_intel.update_settings(|s| {
                            s.hud_visible = c2.hud_visible;
                            s.show_sc5_telemetry_hud = c2.show_sc5_telemetry_hud;
                            s.show_kill_feed_hud = c2.show_kill_feed_hud;
                            s.show_seen_box_hud = c2.show_seen_box_hud;
                            s.show_pyam_topbar = c2.show_pyam_topbar;
                            s.pov_only = c2.pov_only;
                            s.show_chaff = c2.show_chaff;
                            s.fade_seconds = c2.fade_seconds;
                            s.drawer_opacity = c2.drawer_opacity;
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.label("Muted pilots:");
                        ui.add_sized([140.0, 22.0], egui::TextEdit::singleline(&mut self.muted_pilot_input).hint_text("handle"));
                        if ui.small_button(format!("{} Mute", ph::PLUS)).clicked() && !self.muted_pilot_input.trim().is_empty() {
                            let h = self.muted_pilot_input.trim().to_string();
                            ctx.sc_intel.update_settings(|s| {
                                if !s.muted_pilots.iter().any(|m| m.eq_ignore_ascii_case(&h)) {
                                    s.muted_pilots.push(h);
                                }
                            });
                            self.muted_pilot_input.clear();
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        for m in &sc_cfg.muted_pilots {
                            render_pilot_handle_and_links(ui, ctx, m, TEXT_SECONDARY, true, &mut pending_settings_lookup);
                            if ui.small_button(ph::X).on_hover_text("Unmute").clicked() {
                                let h = m.clone();
                                ctx.sc_intel.update_settings(|s| s.muted_pilots.retain(|x| x != &h));
                            }
                        }
                    });
                });

            // ---- Keybinds -------------------------------------------------------------------
            egui::CollapsingHeader::new(RichText::new(format!("{} KEYBINDS & VKB HOSAS CHORDS", ph::KEYBOARD)).strong().color(ACCENT_CYAN))
                .default_open(false)
                .show(ui, |ui| {
                    let st = Arc::clone(&self.settings_status);
                    let report = |ok: bool, canon: &str, msg: &str, what: &str| {
                        if ok {
                            set_status(&st, format!("{} bound to {}", what, canon), true);
                        } else {
                            set_status(&st, if msg.is_empty() { format!("Invalid binding for {}", what) } else { msg.to_string() }, false);
                        }
                    };
                    egui::Grid::new("hk_grid").num_columns(3).spacing([8.0, 6.0]).show(ui, |ui| {
                        ui.label("Toggle Drawer:");
                        ui.text_edit_singleline(&mut self.hk_drawer_input);
                        if ui.small_button("Apply").clicked() {
                            let (ok, canon, msg) = ctx.sc_intel.hotkeys.set_slot_hotkey(SLOT_TOGGLE_DRAWER, &self.hk_drawer_input);
                            if ok {
                                self.hk_drawer_input = canon.clone();
                                let c2 = canon.clone();
                                ctx.sc_intel.update_settings(|s| s.hotkeys.toggle_drawer = c2);
                            }
                            report(ok, &canon, &msg, "Toggle Drawer");
                        }
                        ui.end_row();

                        ui.label("Command Palette:");
                        ui.text_edit_singleline(&mut self.hk_palette_input);
                        if ui.small_button("Apply").clicked() {
                            let (ok, canon, msg) = ctx.sc_intel.hotkeys.set_slot_hotkey(SLOT_COMMAND_PALETTE, &self.hk_palette_input);
                            if ok {
                                self.hk_palette_input = canon.clone();
                                let c2 = canon.clone();
                                ctx.sc_intel.update_settings(|s| s.hotkeys.command_palette = c2);
                            }
                            report(ok, &canon, &msg, "Command Palette");
                        }
                        ui.end_row();

                        ui.label("Drawer HOSAS Chord:");
                        ui.text_edit_singleline(&mut self.hosas_drawer_input);
                        if ui.small_button("Apply").clicked() {
                            let (ok, canon, msg) = ctx.sc_intel.set_drawer_hosas_bind(&self.hosas_drawer_input);
                            if ok {
                                self.hosas_drawer_input = canon.clone();
                            }
                            report(ok, &canon, &msg, "Drawer HOSAS chord");
                        }
                        ui.end_row();
                    });
                    ui.label(RichText::new("Keys: e.g. Alt+Space, Ctrl+Shift+F9.  HOSAS: e.g. L:B5+R:B5, or Off.").size(10.5).color(TEXT_MUTED));
                    for spec in [&self.hosas_drawer_input] {
                        if spec.eq_ignore_ascii_case("off") || spec.trim().is_empty() {
                            continue;
                        }
                        let audit = self.auditor.check_conflict(spec);
                        ui.label(
                            RichText::new(format!("{}: {}", spec, audit.summary))
                                .size(10.5)
                                .color(if audit.has_conflict { ACCENT_AMBER_LIGHT } else { ACCENT_EMERALD_LIGHT }),
                        );
                    }
                });

            // ---- Voice ----------------------------------------------------------------------
            egui::CollapsingHeader::new(RichText::new(format!("{} COCKPIT VOICE WARNINGS (BETTY)", ph::SPEAKER_HIGH)).strong().color(ACCENT_CYAN))
                .default_open(false)
                .show(ui, |ui| {
                    let vc = &mut sc_cfg.voice_cues;
                    let mut changed = false;
                    ui.horizontal(|ui| {
                        changed |= ui.checkbox(&mut vc.enabled, "Enable voice annunciator").changed();
                        if styled_btn(ui, &format!("{} Self-Test", ph::SPEAKER_HIGH), "PrimaryBtn").clicked() {
                            ctx.sc_intel.voice_cues.play_self_test();
                        }
                    });
                    changed |= ui.checkbox(&mut vc.play_warning_tones, "Prepend RWR / GPWS / master-caution tones").changed();
                    changed |= ui.checkbox(&mut vc.suppress_info_in_combat, "Suppress non-urgent cues during critical combat alerts").changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.volume_percent, 10..=120).text("Volume %")).changed();
                    ui.label(RichText::new("Categories").strong().size(11.0));
                    ui.horizontal_wrapped(|ui| {
                        changed |= ui.checkbox(&mut vc.altitude_gpws_enabled, "Altitude / GPWS").changed();
                        changed |= ui.checkbox(&mut vc.boost_warnings_enabled, "Boost").changed();
                        changed |= ui.checkbox(&mut vc.combat_warnings_enabled, "Combat").changed();
                        changed |= ui.checkbox(&mut vc.ship_systems_enabled, "Ship systems").changed();
                        changed |= ui.checkbox(&mut vc.flight_ops_enabled, "Flight / QT ops").changed();
                        changed |= ui.checkbox(&mut vc.flight_vitals_enabled, "Flight vitals").changed();
                        changed |= ui.checkbox(&mut vc.tactical_intel_enabled, "Tactical intel").changed();
                        changed |= ui.checkbox(&mut vc.squad_events_enabled, "Squad events").changed();
                    });
                    ui.label(RichText::new("Optional cues").strong().size(11.0));
                    ui.horizontal_wrapped(|ui| {
                        changed |= ui.checkbox(&mut vc.mode_switch_voice_enabled, "Speak NAV/SCM mode changes (off = tone pip)").changed();
                        changed |= ui.checkbox(&mut vc.kill_confirm_enabled, "Kill confirm ('Splash')").changed();
                        changed |= ui.checkbox(&mut vc.sustenance_warnings_enabled, "Hunger / thirst low").changed();
                    });
                    ui.label(RichText::new("Thresholds").strong().size(11.0));
                    changed |= ui.add(egui::Slider::new(&mut vc.low_altitude_meters, 50.0..=1500.0).text("Low altitude (m)")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.pull_up_tti_seconds, 1.0..=10.0).text("Pull-up time-to-impact (s)")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.max_sink_rate_mps, 10.0..=150.0).text("Max sink rate (m/s)")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.boost_low_pct, 5.0..=60.0).text("Boost low %")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.boost_critical_pct, 2.0..=40.0).text("Boost critical %")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.hull_warning_pct, 20.0..=95.0).text("Hull compromised %")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.hull_critical_pct, 10.0..=90.0).text("Hull critical %")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.bingo_decoys_count, 0..=20).text("Bingo decoys")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.bingo_noise_count, 0..=20).text("Bingo noise")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.bingo_fuel_pct, 5.0..=60.0).text("Bingo fuel %")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.quantum_fuel_low_pct, 5.0..=50.0).text("Quantum fuel low %")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.high_g_threshold, 4.0..=15.0).text("High-G threshold")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.oxygen_low_pct, 5.0..=60.0).text("Oxygen low %")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.actor_health_critical_pct, 10.0..=75.0).text("Suit health critical %")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.radiation_warning_rate, 0.1..=20.0).text("Radiation hazard (rad/s)")).changed();
                    changed |= ui.add(egui::Slider::new(&mut vc.sustenance_low_pct, 5.0..=50.0).text("Sustenance low %")).changed();

                    egui::CollapsingHeader::new(format!("Individual cues ({})", ScVoiceCueService::get_catalog().len()))
                        .default_open(false)
                        .show(ui, |ui| {
                            for def in ScVoiceCueService::get_catalog() {
                                ui.horizontal(|ui| {
                                    let is_off = vc.disabled_cue_ids.iter().any(|d| d.eq_ignore_ascii_case(def.id));
                                    let is_tone_only = !is_off
                                        && vc.tone_only_cue_ids.iter().any(|t| t.eq_ignore_ascii_case(def.id));
                                    let mode_label = if is_off {
                                        "Off"
                                    } else if is_tone_only {
                                        "Tone"
                                    } else {
                                        "Voice"
                                    };
                                    if ui
                                        .small_button(mode_label)
                                        .on_hover_text("Cycle: Voice+Tone → Tone-only → Off")
                                        .clicked()
                                    {
                                        vc.disabled_cue_ids.retain(|d| !d.eq_ignore_ascii_case(def.id));
                                        vc.tone_only_cue_ids.retain(|t| !t.eq_ignore_ascii_case(def.id));
                                        if !is_off && !is_tone_only {
                                            vc.tone_only_cue_ids.push(def.id.to_string());
                                        } else if is_tone_only {
                                            vc.disabled_cue_ids.push(def.id.to_string());
                                        }
                                        changed = true;
                                    }
                                    ui.label(RichText::new(def.title).size(11.0))
                                        .on_hover_text(def.spoken_phrase);
                                    if ui.small_button(ph::PLAY).on_hover_text("Preview").clicked() {
                                        let _ = ctx.sc_intel.voice_cues.trigger_cue_by_id(def.id, "Preview", Utc::now(), true);
                                    }
                                });
                            }
                        });

                    let recent = ctx.sc_intel.voice_cues.recent_triggered_cues();
                    egui::CollapsingHeader::new(format!("Recent cue log ({})", recent.len()))
                        .default_open(false)
                        .show(ui, |ui| {
                            if recent.is_empty() {
                                ui.label(RichText::new("No cues triggered yet.").size(10.5).color(TEXT_SECONDARY));
                            } else {
                                for item in recent.iter().take(8) {
                                    let ts = item.triggered_utc.with_timezone(&chrono::Local).format("%H:%M:%S");
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(format!("{} · {}", ts, item.definition.title))
                                                .size(10.5)
                                                .color(TEXT_SECONDARY),
                                        );
                                        if is_lookupable_pilot(&item.context_detail) {
                                            render_pilot_handle_and_links(
                                                ui,
                                                ctx,
                                                &item.context_detail,
                                                TEXT_SECONDARY,
                                                true,
                                                &mut pending_settings_lookup,
                                            );
                                        } else if !item.context_detail.is_empty() {
                                            ui.label(
                                                RichText::new(format!("({})", item.context_detail))
                                                    .size(10.5)
                                                    .color(TEXT_SECONDARY),
                                            );
                                        }
                                    });
                                }
                            }
                        });
                    if changed {
                        let v2 = vc.clone();
                        ctx.sc_intel.update_settings(|s| s.voice_cues = v2);
                    }
                });

            // ---- UEX ------------------------------------------------------------------------
            egui::CollapsingHeader::new(RichText::new(format!("{} UEX CORP API", ph::COINS)).strong().color(ACCENT_CYAN))
                .default_open(false)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Personal API token:");
                        ui.add_sized([240.0, 22.0], egui::TextEdit::singleline(&mut self.uex_token_input).password(true).hint_text("optional"));
                        if ui.small_button("Save").clicked() {
                            let tok = self.uex_token_input.trim().to_string();
                            ctx.uex.set_bearer_token(&tok);
                            ctx.verse_registry.update_settings(|s| s.uex_bearer_token = tok);
                            set_status(&self.settings_status, "UEX token saved", true);
                        }
                    });
                    ui.label(RichText::new(format!("Data source: {}", ctx.uex.last_data_source())).size(10.5).color(TEXT_MUTED));
                });

            // ---- Updates --------------------------------------------------------------------
            egui::CollapsingHeader::new(RichText::new(format!("{} UPDATES", ph::ARROW_CIRCLE_UP)).strong().color(ACCENT_CYAN))
                .default_open(true)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("VerseBar v{}", env!("CARGO_PKG_VERSION")))
                            .size(12.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new("Releases are distributed via GitHub Releases and Velopack (automatic in-app updates coming in a future minor release).")
                            .size(11.0)
                            .color(TEXT_SECONDARY),
                    );
                    ui.add_space(4.0);
                    if styled_btn(ui, &format!("{} Open GitHub Releases", ph::ARROW_SQUARE_OUT), "SecondaryBtn").clicked() {
                        VerseWebViewHost::open_url_in_default_browser(RELEASES_URL);
                    }
                });
        });
        if let Some(h) = pending_settings_lookup {
            self.trigger_main_rsi_lookup(&h, ctx, rt, false, true, Some(ui.ctx().clone()));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_mfd_slot_card(
    ui: &mut Ui,
    ctx: &Arc<AegisRuntimeContext>,
    rt: &tokio::runtime::Handle,
    panel_id: &str,
    slot: &ScPanelSlot,
    sc5: &aegis_core::sc::sc5_service::Sc5LiveTelemetryFrame,
    armed: bool,
    edit_mode: bool,
    status: &Arc<Mutex<(String, bool, Instant)>>,
    pending_lookup: &mut Option<String>,
) {
    let title = if !slot.custom_title.is_empty() {
        slot.custom_title.clone()
    } else {
        widget_display_name(&slot.widget_kind)
    };

    if edit_mode {
        ui.horizontal(|ui| {
            let mut sel = slot.widget_kind.clone();
            egui::ComboBox::from_id_salt(format!("slot_swap_{}", slot.slot_id))
                .selected_text(widget_display_name(&sel))
                .width(ui.available_width().min(220.0))
                .show_ui(ui, |ui| {
                    for (k, n) in ALL_MFD_WIDGETS {
                        ui.selectable_value(&mut sel, k.to_string(), *n);
                    }
                });
            if sel != slot.widget_kind {
                ctx.sc_intel.panel_store.swap_widget_in_slot(panel_id, &slot.slot_id, &sel);
            }
        });
    } else {
        ui.label(RichText::new(title.to_ascii_uppercase()).size(10.5).strong().color(ACCENT_CYAN));
    }

    let no_link = || RichText::new("Waiting for SC 5.0 telemetry…").size(11.0).color(TEXT_MUTED);
    let on_off = |b: Option<bool>| match b {
        Some(true) => ("ON", ACCENT_EMERALD_LIGHT),
        Some(false) => ("OFF", TEXT_MUTED),
        None => ("—", TEXT_MUTED),
    };

    match slot.widget_kind.as_str() {
        WIDGET_SHIP_MASTER_MODE => {
            ui.label(
                RichText::new(format!(
                    "{}  [{}]",
                    if sc5.vehicle_name.is_empty() { "No active vehicle" } else { &sc5.vehicle_name },
                    sc5.master_mode
                ))
                .strong(),
            );
            draw_telemetry_bar(ui, "HULL", sc5.hull_pct.unwrap_or(0.0), ACCENT_EMERALD);
        }
        WIDGET_SHIELDS_FACES => {
            draw_telemetry_bar(ui, "SHLD", sc5.shield_overall_pct.unwrap_or(0.0), ACCENT_CYAN);
            for (i, &f) in sc5.shield_faces_pct.iter().take(6).enumerate() {
                draw_telemetry_bar(ui, &format!("F{}", i + 1), f, ACCENT_SKY);
            }
        }
        WIDGET_FLIGHT_INSTRUMENTS => {
            ui.label(format!(
                "Speed {:.0} km/h  •  {:.1} G  •  Gear {}",
                sc5.speed_kmh,
                sc5.g_current.unwrap_or(0.0),
                sc5.gear_state
            ));
            let alt_parts = match (sc5.radar_altitude_meters, sc5.altitude_meters) {
                (Some(r), Some(a)) => Some(format!("AGL {:.0} m  •  MSL {:.0} m", r, a)),
                (Some(r), None) => Some(format!("AGL {:.0} m", r)),
                (None, Some(a)) => Some(format!("MSL {:.0} m", a)),
                (None, None) => None,
            };
            if let Some(alt_lbl) = alt_parts {
                ui.label(RichText::new(alt_lbl).size(11.0).color(TEXT_SECONDARY));
            } else {
                ui.label(RichText::new("SPACE").size(11.0).color(TEXT_MUTED));
            }
            ui.label(
                RichText::new(format!(
                    "V/S {:+.0} m/s  •  ACC {:+.1} m/s²",
                    sc5.vertical_speed_mps, sc5.accel_mps2
                ))
                .font(FontId::monospace(10.5))
                .color(TEXT_SECONDARY),
            );
            draw_telemetry_bar(ui, "H2", sc5.hydrogen_fuel_pct.unwrap_or(0.0), ACCENT_SKY);
            draw_telemetry_bar(ui, "Q-FL", sc5.quantum_fuel_pct.unwrap_or(0.0), ACCENT_CYAN);
            if let Some(b) = sc5.boost_reserves_pct {
                draw_telemetry_bar(ui, "BOOST", b, if sc5.boost_critical { ACCENT_CRIMSON } else { ACCENT_AMBER });
            }
        }
        WIDGET_IFCS_SETTINGS => {
            egui::Grid::new(format!("ifcs_{}", slot.slot_id)).num_columns(2).show(ui, |ui| {
                for (lbl, v) in [
                    ("Coupled", sc5.coupled),
                    ("ESP", sc5.esp),
                    ("G-Safe", sc5.g_safe),
                    ("Cruise", sc5.cruise_mode),
                    ("Speed limiter", sc5.speed_limiter),
                    ("Proximity assist", sc5.proximity_assist),
                ] {
                    let (t, c) = on_off(v);
                    ui.label(RichText::new(lbl).size(11.0).color(TEXT_SECONDARY));
                    ui.label(RichText::new(t).size(11.0).strong().color(c));
                    ui.end_row();
                }
            });
        }
        WIDGET_WEAPONS_CM => {
            ui.label(format!("Decoys {}  •  Noise {}", sc5.decoy_count, sc5.noise_count));
            ui.label(
                RichText::new(format!(
                    "Gimbals {}  •  Staggered {}",
                    if sc5.gimbals_locked { "LOCKED" } else { "free" },
                    if sc5.staggered_fire { "on" } else { "off" }
                ))
                .size(11.0)
                .color(TEXT_SECONDARY),
            );
            for w in sc5.weapons.iter().take(8) {
                let (dot, col) = if !w.is_powered {
                    (ph::CIRCLE, TEXT_MUTED)
                } else if w.ready_to_fire {
                    (ph::CROSSHAIR, ACCENT_EMERALD_LIGHT)
                } else {
                    (ph::CLOCK, ACCENT_AMBER_LIGHT)
                };
                ui.label(RichText::new(format!("{} {}", dot, w.name)).size(10.5).color(col));
            }
        }
        WIDGET_ANNUNCIATORS => {
            if sc5.annunciators.is_empty() {
                ui.label(no_link());
            } else {
                let mut items: Vec<_> = sc5.annunciators.iter().collect();
                items.sort_by(|a, b| a.0.cmp(b.0));
                ui.horizontal_wrapped(|ui| {
                    for (k, v) in items {
                        let lv = v.to_ascii_lowercase();
                        let col = if lv.contains("major") || lv.contains("crit") || lv.contains("flash") {
                            ACCENT_CRIMSON_LIGHT
                        } else if lv.contains("minor") || lv.contains("warn") || lv.contains("caution") {
                            ACCENT_AMBER_LIGHT
                        } else if lv.contains("nominal") || lv.contains("off") || lv.is_empty() {
                            TEXT_MUTED
                        } else {
                            ACCENT_EMERALD_LIGHT
                        };
                        ui.label(RichText::new(format!("{} {}", k.replace('_', " "), ph::DOT_OUTLINE)).size(10.5).color(col))
                            .on_hover_text(v);
                    }
                });
            }
        }
        WIDGET_QUANTUM_DRIVE => {
            ui.label(format!("State: {}  {}  {}", sc5.quantum_state, ph::ARROW_RIGHT, sc5.quantum_destination));
            draw_telemetry_bar(ui, "SPOOL", sc5.quantum_spool_pct, ACCENT_CYAN);
            draw_telemetry_bar(ui, "CALIB", sc5.quantum_calibration_pct, ACCENT_EMERALD);
            if let Some(eta) = sc5.quantum_eta_seconds {
                ui.label(RichText::new(format!("ETA {:.0}s", eta)).size(11.0).color(TEXT_SECONDARY));
            }
        }
        WIDGET_LOCATION_LAW => {
            let sep = format!(" {} ", ph::CARET_RIGHT);
            if sc5.location_breadcrumbs.is_empty() {
                ui.label(no_link());
            } else {
                ui.label(sc5.location_breadcrumbs.join(&sep));
            }
            ui.label(
                RichText::new(format!(
                    "CrimeStat {}  •  {}{}",
                    sc5.crime_stat,
                    if sc5.jurisdiction.is_empty() { "—" } else { &sc5.jurisdiction },
                    if sc5.armistice_zone { "  •  ARMISTICE" } else { "" }
                ))
                .size(11.0)
                .color(if sc5.crime_stat > 0 { ACCENT_CRIMSON_LIGHT } else { TEXT_SECONDARY }),
            );
        }
        WIDGET_TRACKED_CONTRACT => {
            if let Some(ref c) = sc5.tracked_contract {
                ui.label(RichText::new(&c.title).strong());
                ui.label(RichText::new(&c.current_objective).size(11.0).color(TEXT_SECONDARY));
            } else {
                ui.label(RichText::new("No tracked contract").color(TEXT_MUTED));
            }
        }
        WIDGET_ACTOR_VITALS | WIDGET_SUIT_ENVIRONMENT => {
            draw_telemetry_bar(ui, "HP", sc5.actor_health_pct.unwrap_or(100.0), ACCENT_EMERALD);
            draw_telemetry_bar(ui, "O2", sc5.actor_oxygen_pct.unwrap_or(100.0), ACCENT_CYAN);
            if slot.widget_kind == WIDGET_SUIT_ENVIRONMENT {
                if let Some(h) = sc5.actor_hunger_pct {
                    draw_telemetry_bar(ui, "FOOD", h, ACCENT_AMBER);
                }
                if let Some(t) = sc5.actor_thirst_pct {
                    draw_telemetry_bar(ui, "WATER", t, ACCENT_SKY);
                }
                ui.label(
                    RichText::new(format!(
                        "Ext {}  •  {}",
                        sc5.external_temp_c.map(|t| format!("{:.0}°C", t)).unwrap_or_else(|| "—".into()),
                        if sc5.breathable_atmosphere { "Breathable" } else { "No atmosphere" }
                    ))
                    .size(11.0)
                    .color(TEXT_SECONDARY),
                );
            } else {
                ui.label(format!("Heart {:.0} BPM", sc5.heart_rate_bpm));
            }
        }
        WIDGET_ECONOMY_WALLET => {
            ui.label(
                RichText::new(format!(
                    "{} {} aUEC",
                    ph::WALLET,
                    sc5.uec_balance.map(|b| b.to_string()).unwrap_or_else(|| "—".into())
                ))
                .strong()
                .color(ACCENT_EMERALD_LIGHT),
            );
            let kd = ctx.sc_intel.tailer.compute_session_kd();
            ui.label(RichText::new(format!("Session {}K / {}D", kd.kills_total, kd.deaths)).size(11.0).color(TEXT_SECONDARY));
        }
        WIDGET_SUBSYSTEM_POWER => {
            let p = &sc5.power;
            ui.horizontal_wrapped(|ui| {
                for (lbl, on) in [
                    ("Power", p.powerplants),
                    ("Engines", p.engines),
                    ("Weapons", p.weapons),
                    ("Coolers", p.coolers),
                    ("Shields", p.shield_generators),
                    ("Sensors", p.sensors),
                    ("Life supp.", p.life_support),
                    ("Gravity", p.gravity_generators),
                ] {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 12.0), egui::Sense::hover());
                    paint_glowing_led(ui.painter(), r.center(), 3.5, ACCENT_EMERALD, on);
                    ui.label(RichText::new(lbl).size(10.5).color(if on { TEXT_PRIMARY } else { TEXT_MUTED }));
                }
            });
        }
        WIDGET_SERVER_NETWORK_SHARD | WIDGET_CLIENT_GPU_PERF | WIDGET_TELEMETRY_LINK => {
            match slot.widget_kind.as_str() {
                WIDGET_CLIENT_GPU_PERF => {
                    ui.label(format!(
                        "Client {:.0} FPS  •  GPU {}",
                        sc5.client_fps,
                        sc5.gpu_ms.map(|m| format!("{:.1} ms", m)).unwrap_or_else(|| "—".into())
                    ));
                    if let (Some(u), Some(b)) = (sc5.vram_used_mb, sc5.vram_budget_mb) {
                        draw_telemetry_bar(ui, "VRAM", (u as f64 / (b as f64).max(1.0)) * 100.0, ACCENT_SKY);
                    }
                }
                WIDGET_TELEMETRY_LINK => {
                    ui.label(
                        RichText::new(format!("{} (seq {})", sc5.status_text, sc5.sequence))
                            .color(if sc5.is_connected { ACCENT_EMERALD_LIGHT } else { TEXT_SECONDARY }),
                    );
                    ui.label(RichText::new(format!("Auth: {}  •  Game state: {}", sc5.auth_state, sc5.game_state)).size(11.0).color(TEXT_SECONDARY));
                }
                _ => {
                    ui.label(format!(
                        "Server {}  •  Ping {}",
                        sc5.server_fps.map(|f| format!("{:.1} FPS", f)).unwrap_or_else(|| "—".into()),
                        sc5.ping_ms.map(|p| format!("{:.0} ms", p)).unwrap_or_else(|| "—".into())
                    ));
                    ui.label(
                        RichText::new(if sc5.shard_id.is_empty() {
                            "—".to_string()
                        } else {
                            crate::sc_server_clocks::format_shard_with_time(
                                &sc5.shard_id,
                                chrono::Utc::now(),
                                crate::sc_server_clocks::use_24h(),
                            )
                        })
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                }
            }
        }
        WIDGET_PYAM_MINI => {
            if let Ok(eh) = ctx.exec_hangar.lock() {
                let snap = eh.compute_snapshot();
                ui.horizontal(|ui| {
                    for c in &snap.led_colors {
                        let col = match c.as_str() {
                            "green" => ACCENT_EMERALD,
                            "red" => ACCENT_CRIMSON,
                            _ => Color32::from_rgb(0x1E, 0x29, 0x3B),
                        };
                        let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                        paint_glowing_led(ui.painter(), r.center(), 4.5, col, c != "off");
                    }
                });
                ui.label(
                    RichText::new(format!("{} • {}", snap.status_label, snap.countdown_text))
                        .font(FontId::monospace(12.0))
                        .color(if snap.is_online { ACCENT_EMERALD_LIGHT } else { Color32::WHITE }),
                );
            }
        }
        WIDGET_TIMERS_MINI => {
            let timers = ctx.timers.get_timers(false);
            if timers.is_empty() {
                ui.label(RichText::new("No timers running").size(11.0).color(TEXT_MUTED));
            }
            for t in timers.iter().take(4) {
                ui.label(
                    RichText::new(format!("{} {} — {}", ph::CLOCK, t.label, t.remaining_text()))
                        .font(FontId::monospace(11.0)),
                );
            }
        }
        WIDGET_KILLS_SEEN_MINI => {
            let kd = ctx.sc_intel.tailer.compute_session_kd();
            let seen = ctx.sc_intel.latest_seen();
            ui.label(
                RichText::new(format!(
                    "{} {}K / {} PvP / {}D   {} {} seen",
                    ph::SWORD,
                    kd.kills_total,
                    kd.kills_pvp,
                    kd.deaths,
                    ph::EYE,
                    seen.characters.len()
                ))
                .strong(),
            );
            for k in ctx.sc_intel.get_filtered_kills(false).iter().rev().take(3) {
                ui.horizontal_wrapped(|ui| {
                    render_pilot_handle_and_links(ui, ctx, &k.killer, TEXT_SECONDARY, true, pending_lookup);
                    ui.label(RichText::new(ph::ARROW_RIGHT).size(10.5).color(TEXT_MUTED));
                    render_pilot_handle_and_links(ui, ctx, &k.victim, TEXT_SECONDARY, true, pending_lookup);
                });
            }
            for c in seen.characters.iter().take(3) {
                ui.horizontal_wrapped(|ui| {
                    render_pilot_handle_and_links(ui, ctx, &c.handle, TEXT_PRIMARY, false, pending_lookup);
                    if let Some(ref m) = c.main_org {
                        render_org_link_chip(ui, m, false);
                    } else if let Some(a) = c.affiliated_orgs.first() {
                        render_org_link_chip(ui, a, false);
                    }
                });
            }
        }
        WIDGET_ACTION_PAD => {}
        other => {
            ui.label(RichText::new(format!("Unknown widget '{}'", other)).size(11.0).color(TEXT_MUTED));
        }
    }

    if !slot.actions.is_empty() {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            for act in &slot.actions {
                let resp = ui.add_enabled_ui(armed, |ui| styled_btn(ui, &act.label, &act.style)).inner;
                let resp = if let Some(ms) = act.hold_ms {
                    resp.on_hover_text(format!("{} (hold {} ms)", act.action_name, ms))
                } else {
                    resp.on_hover_text(&act.action_name)
                };
                if resp.clicked() {
                    let c = Arc::clone(ctx);
                    let name = act.action_name.clone();
                    let label = sanitize_legacy_icons(&act.label);
                    let hold = act.hold_ms;
                    let st = Arc::clone(status);
                    rt.spawn(async move {
                        let res = c.sc_intel.sc5_telemetry.trigger_game_action(&name, hold).await;
                        let msg = if res.ok {
                            format!("{} sent", label.trim())
                        } else {
                            format!("{} failed: {} — {}", label.trim(), res.status_name, res.message)
                        };
                        set_status(&st, msg, res.ok);
                    });
                }
            }
        });
    }
}

