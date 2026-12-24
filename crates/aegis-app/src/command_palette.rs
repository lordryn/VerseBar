//! Tactical Command Palette (`Ctrl+Shift+Space` — `VerseBar Command Palette`).
//! Supports `@handle`, `$commodity`, `?item`, `!recipe`, `/pyam`, `/timer`, `/hud`, `/panels`, and `/voice`.

use std::sync::{Arc, Mutex};

use aegis_core::input::win32::restore_external_foreground_window;
use aegis_core::runtime::AegisRuntimeContext;
use aegis_core::sc::bolo::BoloStanding;
use aegis_core::verse::timers::MissionTimerService;
use egui::{Color32, Key, RichText, Rounding, Stroke, Ui};
use serde_json::Value;

use crate::theme::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawerTab {
    TelemetryPanels,
    ScIntel,
    VerseMfd,
    UexNative,
    PyamAndTimers,
    Settings,
}

pub enum PaletteUiCommand {
    OpenDrawerTab {
        tab: DrawerTab,
        widen: bool,
        verse_tool_and_query: Option<(String, String)>,
    },
    ToggleHudEdit,
    ClosePalette,
}

#[derive(Default)]
pub struct CommandPaletteState {
    pub query: String,
    pub request_focus: bool,
    pub inline_result: Arc<Mutex<Option<InlinePaletteResult>>>,
}

#[derive(Clone)]
pub enum InlinePaletteResult {
    Loading(String),
    RsiDossier {
        handle: String,
        summary: String,
        orgs: String,
        age: String,
        is_kos: bool,
    },
    UexMatches(Vec<(String, i32, i64, String, String, i32)>),
    Message(String),
}

impl CommandPaletteState {
    /// Renders the Command Palette card and returns `(optional_command, exact_measured_height_px)`.
    pub fn render(
        &mut self,
        ui: &mut Ui,
        ctx: &Arc<AegisRuntimeContext>,
        rt: &tokio::runtime::Handle,
    ) -> (Option<PaletteUiCommand>, f32) {
        let mut out_cmd: Option<PaletteUiCommand> = None;

        if ui.input(|i| i.key_pressed(Key::Escape)) {
            restore_external_foreground_window();
            return (Some(PaletteUiCommand::ClosePalette), 112.0);
        }

        let frame_resp = egui::Frame::none()
            .fill(BG_DRAWER_SOLID)
            .stroke(Stroke::new(1.5_f32, ACCENT_CYAN))
            .rounding(Rounding::same(8.0))
            .inner_margin(egui::Margin::same(13.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} VERSEBAR COMMAND PALETTE",
                            ph::LIGHTNING
                        ))
                        .size(11.5)
                        .strong()
                        .color(ACCENT_CYAN),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Esc").clicked() {
                            restore_external_foreground_window();
                            out_cmd = Some(PaletteUiCommand::ClosePalette);
                        }
                    });
                });
                ui.add_space(5.0);

                let edit = egui::TextEdit::singleline(&mut self.query)
                    .hint_text("@pilot  |  $commodity  |  ?item (CStone)  |  !recipe (SCMDB)  |  /pyam  |  /timer 14m Claim  |  /hud  |  /voice")
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Body);
                let resp = ui.add_sized([ui.available_width(), 30.0], edit);
                if self.request_focus {
                    if resp.has_focus() {
                        self.request_focus = false;
                    } else if ui.input(|i| i.pointer.any_pressed()) && !resp.hovered() {
                        self.request_focus = false;
                    } else {
                        resp.request_focus();
                        // Also keep the OS memory-focus locked to this TextEdit so typing works immediately
                        ui.memory_mut(|m| m.request_focus(resp.id));
                    }
                }

                let submitted = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if submitted {
                    out_cmd = self.execute_submit(ctx, rt);
                }

                ui.add_space(5.0);
                let trimmed = self.query.trim();
                if trimmed.eq_ignore_ascii_case("/pyam") || trimmed.eq_ignore_ascii_case("/exec") {
                    if let Ok(eh) = ctx.exec_hangar.lock() {
                        let snap = eh.compute_snapshot();
                        draw_card(ui, BORDER_CYAN, |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} PYAM Cycle #{} — {} ({})",
                                    ph::BANK,
                                    snap.current_cycle_number,
                                    snap.status_label,
                                    snap.countdown_text
                                ))
                                .strong()
                                .color(ACCENT_EMERALD_LIGHT),
                            );
                            for tr in snap.upcoming_schedule.iter().take(4) {
                                ui.label(
                                    RichText::new(format!(
                                        "  · Cycle #{}: {} @ {}",
                                        tr.cycle_number,
                                        tr.transition_type,
                                        tr.timestamp_local.format("%a %H:%M:%S")
                                    ))
                                    .size(11.0)
                                    .color(TEXT_SECONDARY),
                                );
                            }
                        });
                    }
                } else {
                    let has_inline = self
                        .inline_result
                        .lock()
                        .ok()
                        .and_then(|g| g.clone());
                    if let Some(res) = has_inline {
                        match res {
                            InlinePaletteResult::Loading(msg) => {
                                ui.label(RichText::new(msg).color(ACCENT_CYAN));
                            }
                            InlinePaletteResult::Message(msg) => {
                                ui.label(RichText::new(msg).color(ACCENT_EMERALD_LIGHT));
                            }
                            InlinePaletteResult::RsiDossier {
                                handle,
                                summary,
                                orgs,
                                age,
                                is_kos,
                            } => {
                                draw_card(ui, BORDER_CYAN, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "{} {} ({})",
                                                ph::USER,
                                                handle,
                                                age
                                            ))
                                            .strong()
                                            .color(Color32::WHITE),
                                        );
                                        if !is_kos
                                            && styled_btn(
                                                ui,
                                                &format!("{} Tag {} KOS", ph::SIREN, handle),
                                                "DangerBtn",
                                            )
                                            .clicked()
                                        {
                                            ctx.bolo.upsert(
                                                &handle,
                                                false,
                                                BoloStanding::Kos,
                                                "Tagged via Command Palette",
                                            );
                                        }
                                    });
                                    ui.label(RichText::new(orgs).size(11.5).color(ACCENT_CYAN));
                                    ui.label(
                                        RichText::new(summary).size(11.0).color(TEXT_SECONDARY),
                                    );
                                });
                            }
                            InlinePaletteResult::UexMatches(rows) => {
                                draw_card(ui, BORDER_CYAN, |ui| {
                                    for (name, p_scu, full_p, buy, sell, scu) in rows {
                                        ui.label(
                                            RichText::new(format!(
                                                "{} {}  ·  +{} aUEC/SCU (+{} @ {} SCU)",
                                                ph::COINS,
                                                name,
                                                p_scu,
                                                full_p,
                                                scu
                                            ))
                                            .strong()
                                            .color(ACCENT_EMERALD_LIGHT),
                                        );
                                        ui.label(
                                            RichText::new(format!(
                                                "   Buy: {}  ->  Sell: {}",
                                                buy, sell
                                            ))
                                            .size(11.0)
                                            .color(TEXT_SECONDARY),
                                        );
                                    }
                                });
                            }
                        }
                    } else {
                        ui.label(
                            RichText::new("Prefixes: @handle (RSI) · $ore (UEX 2.0) · ?gear (CStone) · !blueprint (SCMDB) · /timer · /pyam · /hud · /voice")
                                .size(10.5)
                                .color(TEXT_MUTED),
                        );
                    }
                }
            });

        let exact_h = frame_resp.response.rect.height().ceil().clamp(104.0, 420.0);
        (out_cmd, exact_h)
    }

    fn execute_submit(
        &mut self,
        ctx: &Arc<AegisRuntimeContext>,
        rt: &tokio::runtime::Handle,
    ) -> Option<PaletteUiCommand> {
        let q = self.query.trim().to_string();
        if q.is_empty() {
            return None;
        }

        if let Some(handle) = q.strip_prefix('@') {
            let h = handle.trim().to_string();
            let slot = Arc::clone(&self.inline_result);
            if let Ok(mut g) = slot.lock() {
                *g = Some(InlinePaletteResult::Loading(format!(
                    "Resolving RSI Citizen Dossier for @{}...",
                    h
                )));
            }
            let c = Arc::clone(ctx);
            rt.spawn(async move {
                let val = c.sc_intel.lookup_rsi(&h, false).await;
                let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(false);
                let res = if ok {
                    let handle_out = val
                        .get("handle")
                        .and_then(Value::as_str)
                        .unwrap_or(&h)
                        .to_string();
                    let age = val
                        .get("account_age")
                        .and_then(Value::as_str)
                        .unwrap_or("Unknown age")
                        .to_string();
                    let orgs = val
                        .get("orgs_summary")
                        .and_then(Value::as_str)
                        .unwrap_or("No Org")
                        .to_string();
                    let enlisted = val
                        .get("enlisted")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let uee = val
                        .get("uee_record")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let is_kos = c.sc_intel.evaluate_pilot_bolo(&handle_out).standing
                        == BoloStanding::Kos;
                    InlinePaletteResult::RsiDossier {
                        handle: handle_out,
                        summary: format!("Enlisted: {}  ·  Record: {}", enlisted, uee),
                        orgs,
                        age,
                        is_kos,
                    }
                } else {
                    InlinePaletteResult::Message(format!("Citizen @{} not found", h))
                };
                if let Ok(mut g) = slot.lock() {
                    *g = Some(res);
                }
            });
            return None;
        }

        if let Some(comm) = q.strip_prefix('$') {
            let cq = comm.trim().to_string();
            let slot = Arc::clone(&self.inline_result);
            if let Ok(mut g) = slot.lock() {
                *g = Some(InlinePaletteResult::Loading(format!(
                    "Querying UEX 2.0 terminals for '{}'...",
                    cq
                )));
            }
            let c = Arc::clone(ctx);
            rt.spawn(async move {
                let ship = c.sc_intel.latest_telemetry().ship_name;
                let scu = c
                    .uex
                    .resolve_ship_spec(&ship)
                    .await
                    .map(|s| s.scu)
                    .filter(|&s| s > 0)
                    .unwrap_or(120);
                let matches = c.uex.search_commodities(&cq, scu).await;
                let rows: Vec<_> = matches
                    .into_iter()
                    .take(4)
                    .map(|m| {
                        let b = m
                            .best_buy_terminals
                            .first()
                            .map(|x| format!("{} @ {}", x.price_per_scu, x.terminal_name))
                            .unwrap_or_else(|| "Mine/Salvage".into());
                        let s = m
                            .best_sell_terminals
                            .first()
                            .map(|x| format!("{} @ {}", x.price_per_scu, x.terminal_name))
                            .unwrap_or_else(|| "N/A".into());
                        (
                            m.name,
                            m.profit_per_scu,
                            m.estimated_full_load_profit,
                            b,
                            s,
                            scu,
                        )
                    })
                    .collect();
                if let Ok(mut g) = slot.lock() {
                    *g = Some(InlinePaletteResult::UexMatches(rows));
                }
            });
            return None;
        }

        if let Some(item) = q.strip_prefix('?') {
            return Some(PaletteUiCommand::OpenDrawerTab {
                tab: DrawerTab::VerseMfd,
                widen: true,
                verse_tool_and_query: Some(("cstone".to_string(), item.trim().to_string())),
            });
        }

        if let Some(recipe) = q.strip_prefix('!') {
            return Some(PaletteUiCommand::OpenDrawerTab {
                tab: DrawerTab::VerseMfd,
                widen: true,
                verse_tool_and_query: Some(("scmdb".to_string(), recipe.trim().to_string())),
            });
        }

        if let Some(timer_spec) = q.strip_prefix("/timer") {
            if let Some((dur, lbl)) = MissionTimerService::try_parse_quick_timer_spec(timer_spec) {
                ctx.timers.start_timer(&lbl, dur, "Tactical", true);
                restore_external_foreground_window();
                return Some(PaletteUiCommand::OpenDrawerTab {
                    tab: DrawerTab::PyamAndTimers,
                    widen: false,
                    verse_tool_and_query: None,
                });
            }
        }

        if q.eq_ignore_ascii_case("/hud") {
            restore_external_foreground_window();
            return Some(PaletteUiCommand::ToggleHudEdit);
        }

        if q.eq_ignore_ascii_case("/panels") || q.eq_ignore_ascii_case("/telemetry") {
            return Some(PaletteUiCommand::OpenDrawerTab {
                tab: DrawerTab::TelemetryPanels,
                widen: false,
                verse_tool_and_query: None,
            });
        }

        if q.starts_with("/voice") || q.starts_with("/betty") {
            if q.to_ascii_lowercase().contains("test") {
                ctx.sc_intel.voice_cues.play_self_test();
            } else {
                let next = !ctx.sc_intel.get_settings().voice_cues.enabled;
                ctx.sc_intel.set_voice_cues_enabled(next);
            }
            restore_external_foreground_window();
            return Some(PaletteUiCommand::ClosePalette);
        }

        // Default unprefixed search -> CStone Universal Item Finder
        Some(PaletteUiCommand::OpenDrawerTab {
            tab: DrawerTab::VerseMfd,
            widen: true,
            verse_tool_and_query: Some(("cstone".to_string(), q)),
        })
    }
}
