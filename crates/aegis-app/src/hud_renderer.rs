//! Pure Native `egui` Renderer for Modular In-Game Floating HUD Windows (`VerseBar`)
//! with Phosphor Vector Icons, Zero Tofu Glyphs, and Exact Auto-Fitted Content Heights.

use std::sync::Arc;

use aegis_core::runtime::AegisRuntimeContext;
use aegis_core::sc::bolo::BoloStanding;
use aegis_core::sc::panels::*;
use aegis_core::sc::sc5_service::Sc5LiveTelemetryFrame;
use egui::{Color32, FontId, RichText, Rounding, Sense, Stroke, Ui};

use crate::theme::*;

pub fn all_hud_widget_options() -> Vec<(&'static str, String)> {
    vec![
        (HUD_CONTACTS_SEEN, format!("{} Contacts & Ship Tags", ph::EYE)),
        (HUD_KILL_FEED, format!("{} Combat Kill Feed", ph::SWORD)),
        (HUD_SHIP_SHIELDS, format!("{} Ship, Hull & Shields", ph::SHIELD_CHECK)),
        (HUD_SHIELDS_ONLY, format!("{} Quadrant Shields Mini", ph::SHIELD)),
        (HUD_FLIGHT_QUANTUM, format!("{} Flight, Fuel & Quantum", ph::AIRPLANE_IN_FLIGHT)),
        (HUD_QUANTUM_ONLY, format!("{} Quantum Drive & ETA", ph::COMPASS)),
        (HUD_ADVANCED_FLIGHT, format!("{} Advanced Flight HUD (Split Wings)", ph::CROSSHAIR)),
        (HUD_WEAPONS_CM, format!("{} Weapons & Countermeasures", ph::CROSSHAIR)),
        (HUD_ANNUNCIATORS, format!("{} Master Caution Strip", ph::SIREN)),
        (HUD_SERVER_LOCATION, format!("{} Server FPS & Location", ph::GLOBE)),
        (HUD_SERVER_PERF, format!("{} Server & GPU Perf Mini", ph::CHART_BAR)),
        (HUD_LOCATION_LAW, format!("{} Location & CrimeStat", ph::MAP_PIN)),
        (HUD_ACTOR_VITALS, format!("{} Pilot Vitals & Suit", ph::HEARTBEAT)),
        (HUD_SUBSYSTEM_POWER, format!("{} Subsystem Power Matrix", ph::LIGHTNING)),
        (HUD_CONTRACT_OPS, format!("{} Tracked Contract", ph::SCROLL)),
        (HUD_WALLET_KD, format!("{} Wallet & Session K/D", ph::COINS)),
        (HUD_PYAM_HANGAR, format!("{} PYAM Exec Hangar 5-LED", ph::BANK)),
        (HUD_ACTIVE_TIMERS, format!("{} Active Countdown Timers", ph::TIMER)),
    ]
}

/// Returns `true` if `panel` currently has live visible content to draw (or `is_edit_mode == true`).
/// Strictly suppresses empty idle boxes when not in Edit Mode so zero empty windows appear on screen.
pub fn panel_has_active_content(
    ctx: &AegisRuntimeContext,
    panel: &ScHudPanelBox,
    is_edit_mode: bool,
) -> bool {
    if !panel.enabled || panel.widgets.is_empty() {
        return false;
    }
    if is_edit_mode {
        return true;
    }
    panel.widgets.iter().any(|w| {
        let wk = w.as_str();
        let strictly_data_driven = matches!(
            wk,
            HUD_KILL_FEED
                | HUD_QUANTUM_ONLY
                | HUD_ANNUNCIATORS
                | HUD_CONTRACT_OPS
                | HUD_ACTIVE_TIMERS
        );

        if strictly_data_driven || panel.auto_hide_when_idle {
            widget_has_live_data(ctx, wk)
        } else {
            true
        }
    })
}

fn widget_has_live_data(ctx: &AegisRuntimeContext, widget: &str) -> bool {
    let sc5 = ctx.sc_intel.sc5_telemetry.latest_frame();
    match widget {
        HUD_CONTACTS_SEEN => {
            let seen = ctx.sc_intel.latest_seen();
            !seen.characters.is_empty()
                || !seen.ship_tags.is_empty()
                || !ctx.sc_intel.tailer.get_active_proximity_ships().is_empty()
        }
        HUD_KILL_FEED => !ctx.sc_intel.get_filtered_kills(true).is_empty(),
        HUD_ADVANCED_FLIGHT => sc5.is_in_pilot_or_turret_seat(),
        HUD_SHIP_SHIELDS | HUD_SHIELDS_ONLY | HUD_FLIGHT_QUANTUM | HUD_WEAPONS_CM
        | HUD_SUBSYSTEM_POWER => {
            (sc5.is_connected && sc5.has_vehicle) || !ctx.sc_intel.tailer.local_ship().is_empty()
        }
        HUD_QUANTUM_ONLY => {
            sc5.is_connected
                && sc5.has_vehicle
                && !matches!(sc5.quantum_state.as_str(), "OFF" | "IDLE" | "—")
        }
        HUD_ANNUNCIATORS => {
            sc5.is_connected
                && sc5
                    .annunciators
                    .values()
                    .any(|v| v == "WARN" || v == "CRIT")
        }
        HUD_SERVER_LOCATION | HUD_SERVER_PERF | HUD_LOCATION_LAW | HUD_ACTOR_VITALS
        | HUD_WALLET_KD => sc5.is_connected,
        HUD_CONTRACT_OPS => sc5.is_connected && sc5.tracked_contract.is_some(),
        HUD_PYAM_HANGAR => true,
        HUD_ACTIVE_TIMERS => !ctx.timers.get_timers(false).is_empty(),
        _ => false,
    }
}

/// Renders the HUD card filling the exact viewport width and returns `(measured_height_px, drag_delta)`.
pub fn render_hud_panel_box(
    ui: &mut Ui,
    ctx: &Arc<AegisRuntimeContext>,
    panel: &ScHudPanelBox,
    is_edit_mode: bool,
) -> (f32, Option<egui::Vec2>) {
    let border_col = if is_edit_mode {
        ACCENT_CYAN
    } else {
        parse_hex_color(&panel.accent_hex)
    };
    let stroke = Stroke::new(if is_edit_mode { 1.5_f32 } else { 1.0_f32 }, border_col);

    let mut drag_delta_out = None;
    let frame_resp = egui::Frame::none()
        .fill(BG_HUD_SOLID)
        .stroke(stroke)
        .rounding(Rounding::same(8.0))
        .inner_margin(egui::Margin::symmetric(10.0, 7.0))
        .show(ui, |ui| {
            ui.set_width((ui.available_width()).max(180.0));
            ui.spacing_mut().item_spacing.y = 3.5;

            if is_edit_mode {
                drag_delta_out = render_hud_edit_toolbar(ui, ctx, panel);
                ui.separator();
            }

            let mut rendered_any = false;
            for widget in &panel.widgets {
                if !is_edit_mode && panel.widgets.len() > 1 && !widget_has_live_data(ctx, widget) {
                    continue;
                }
                if rendered_any {
                    ui.add_space(3.0);
                    ui.separator();
                    ui.add_space(3.0);
                }
                render_single_hud_widget(ui, ctx, widget, is_edit_mode);
                rendered_any = true;
            }
        });

    // Upper bound is applied by the host against the monitor height (a fixed 760px cap clipped
    // Auto-scroll when a panel has many rows (prevents tall cards from overflowing the monitor).
    let exact_h = frame_resp.response.rect.height().ceil().max(32.0);
    (exact_h, drag_delta_out)
}

fn render_hud_edit_toolbar(
    ui: &mut Ui,
    ctx: &Arc<AegisRuntimeContext>,
    panel: &ScHudPanelBox,
) -> Option<egui::Vec2> {
    let mut drag_delta = None;
    let options = all_hud_widget_options();

    ui.horizontal(|ui| {
        let clean_title = sanitize_legacy_icons(&panel.title);

        // Buttons are laid out right-to-left first; the drag title then takes (and truncates
        // into) whatever width remains so the toolbar never widens the HUD box.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !panel.is_default_seed {
                if ui
                    .small_button(ph::TRASH)
                    .on_hover_text("Delete custom HUD box")
                    .clicked()
                {
                    ctx.sc_intel.hud_panel_store.delete_panel(&panel.id);
                }
            } else if ui
                .small_button(ph::EYE_SLASH)
                .on_hover_text("Hide HUD box")
                .clicked()
            {
                ctx.sc_intel
                    .hud_panel_store
                    .set_panel_enabled(&panel.id, false);
            }

            egui::ComboBox::from_id_salt(format!("swap_{}", panel.id))
                .selected_text(format!("{} Swap", ph::ARROWS_LEFT_RIGHT))
                .width(86.0)
                .show_ui(ui, |ui| {
                    for (wk, wlabel) in &options {
                        if ui
                            .selectable_label(panel.primary_widget() == *wk, wlabel)
                            .clicked()
                        {
                            ctx.sc_intel
                                .hud_panel_store
                                .swap_panel_widget(&panel.id, wk, 0, true);
                        }
                    }
                });

            if panel.widgets.len() < 4 {
                egui::ComboBox::from_id_salt(format!("stack_{}", panel.id))
                    .selected_text(format!("{} Stack", ph::STACK))
                    .width(82.0)
                    .show_ui(ui, |ui| {
                        for (wk, wlabel) in &options {
                            if ui.selectable_label(false, wlabel).clicked() {
                                ctx.sc_intel
                                    .hud_panel_store
                                    .add_stacked_widget_to_panel(&panel.id, wk);
                            }
                        }
                    });
            }

            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let drag_lbl = ui.add(
                    egui::Label::new(
                        RichText::new(format!("{} {}", ph::ARROWS_OUT_CARDINAL, clean_title))
                            .size(11.0)
                            .strong()
                            .color(ACCENT_CYAN),
                    )
                    .truncate()
                    .sense(Sense::drag()),
                );
                if drag_lbl.dragged() {
                    drag_delta = Some(drag_lbl.drag_delta());
                }
            });
        });
    });

    // Sliders wrap onto separate lines and shrink to the box width instead of overflowing it.
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().slider_width = ((ui.available_width() - 56.0) * 0.5).clamp(60.0, 160.0);
        let mut w = panel.width as f32;
        if ui
            .add(egui::Slider::new(&mut w, 210.0..=960.0).text("W"))
            .changed()
        {
            ctx.sc_intel.hud_panel_store.update_panel_position_and_size(
                &panel.id,
                &panel.anchor,
                panel.offset_x,
                panel.offset_y,
                Some(w as f64),
            );
        }

        let mut op_pct = (panel.opacity * 100.0).round() as i32;
        if ui
            .add(egui::Slider::new(&mut op_pct, 35..=100).text("Glass%"))
            .changed()
        {
            ctx.sc_intel
                .hud_panel_store
                .update_panel_opacity(&panel.id, (op_pct as f64) / 100.0);
        }
    });

    drag_delta
}

fn render_single_hud_widget(
    ui: &mut Ui,
    ctx: &Arc<AegisRuntimeContext>,
    widget: &str,
    is_edit_mode: bool,
) {
    let sc5 = ctx.sc_intel.sc5_telemetry.latest_frame();

    match widget {
        HUD_CONTACTS_SEEN => {
            let seen = ctx.sc_intel.latest_seen();
            let prox = ctx.sc_intel.tailer.get_active_proximity_ships();
            ui.label(
                RichText::new(format!(
                    "{} CONTACTS SEEN ({}+{}? PILOTS · {}+{}? TAGS)",
                    ph::EYE,
                    seen.total_high_confidence_count,
                    seen.total_low_confidence_count,
                    seen.total_high_tag_count,
                    seen.total_low_tag_count
                ))
                .size(10.5)
                .strong()
                .color(ACCENT_SKY),
            );
            // No screen-scan status banner in single-machine mode.
            for tag in seen.ship_tags.iter().take(6) {
                let is_hostile = tag.iff == "HOSTILE";
                let col = if is_hostile {
                    ACCENT_CRIMSON_LIGHT
                } else {
                    TEXT_SECONDARY
                };
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(8.0, 10.0), Sense::hover());
                    paint_glowing_led(
                        ui.painter(),
                        r.center(),
                        3.0,
                        if is_hostile { ACCENT_CRIMSON } else { TEXT_SECONDARY },
                        !tag.low_confidence,
                    );
                    let q = if tag.low_confidence { "? " } else { "" };
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "{}{}  {} ({}s)",
                                q, tag.tag, tag.distance, tag.ago_sec
                            ))
                            .size(10.5)
                            .color(col),
                        )
                        .wrap(),
                    );
                });
            }
            for c in seen.characters.iter().take(10) {
                let (prefix, col) = match c.bolo.standing {
                    BoloStanding::Kos => (format!("{} KOS", ph::SIREN), ACCENT_CRIMSON_LIGHT),
                    BoloStanding::Watch => (ph::WARNING.to_string(), ACCENT_AMBER_LIGHT),
                    BoloStanding::Ally => (ph::SHIELD_CHECK.to_string(), ACCENT_EMERALD_LIGHT),
                    BoloStanding::None if c.low_confidence => ("?".to_string(), TEXT_MUTED),
                    BoloStanding::None => (ph::USER.to_string(), TEXT_PRIMARY),
                };
                let age = if c.account_age.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", c.account_age)
                };
                let org_txt = {
                    let mut chips = Vec::new();
                    if let Some(ref m) = c.main_org {
                        let lbl = m.compact_chip_label();
                        if !lbl.is_empty() {
                            chips.push(lbl);
                        }
                    }
                    for a in c.affiliated_orgs.iter().take(2) {
                        let lbl = a.compact_chip_label();
                        if !lbl.is_empty() {
                            chips.push(lbl);
                        }
                    }
                    if !chips.is_empty() {
                        chips.join(" ")
                    } else if !c.orgs_summary.is_empty() {
                        sanitize_legacy_icons(&c.orgs_summary)
                    } else {
                        "No Org".to_string()
                    }
                };
                ui.label(
                    RichText::new(format!(
                        "{} {}{} · {} ({})",
                        prefix, c.handle, age, org_txt, c.primary_source
                    ))
                    .size(10.5)
                    .color(col),
                );
            }
            for p in prox.iter().take(3) {
                ui.label(
                    RichText::new(format!("{} {} (Radar Bubble)", ph::BROADCAST, p.ship_name))
                        .size(10.0)
                        .color(ACCENT_CYAN),
                );
            }
            if seen.characters.is_empty() && seen.ship_tags.is_empty() && prox.is_empty() {
                ui.label(
                    RichText::new("Standby — press Scan chord in-game")
                        .size(10.0)
                        .color(TEXT_MUTED),
                );
            }
        }
        HUD_KILL_FEED => {
            let kd = ctx.sc_intel.tailer.compute_session_kd();
            let kills = ctx.sc_intel.get_filtered_kills(!is_edit_mode);
            let me = ctx.sc_intel.tailer.local_handle().unwrap_or_default();
            ui.label(
                RichText::new(format!(
                    "{} COMBAT FEED · {}K ({} PvP) / {}D",
                    ph::SWORD,
                    kd.kills_total,
                    kd.kills_pvp,
                    kd.deaths
                ))
                .size(10.5)
                .strong()
                .color(ACCENT_CYAN),
            );
            for k in kills.iter().rev().take(6).rev() {
                let col = if !me.is_empty() && k.killer.eq_ignore_ascii_case(&me) {
                    ACCENT_EMERALD_LIGHT
                } else if !me.is_empty() && k.victim.eq_ignore_ascii_case(&me) {
                    ACCENT_CRIMSON_LIGHT
                } else {
                    TEXT_PRIMARY
                };
                let badge = ctx.sc_intel.get_cached_pilot_badge(&k.victim);
                let b_str = if badge.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", badge)
                };
                ui.label(
                    RichText::new(format!(
                        "{} -> {}{} · {} [{}]",
                        k.killer, k.victim, b_str, k.ship_name, k.method_tag
                    ))
                    .size(10.5)
                    .color(col),
                );
            }
            if is_edit_mode && kills.is_empty() {
                ui.label(
                    RichText::new("No active combat kills")
                        .size(10.0)
                        .color(TEXT_MUTED),
                );
            }
        }
        HUD_SHIP_SHIELDS | HUD_SHIELDS_ONLY => {
            let ship = if sc5.has_vehicle && !sc5.vehicle_name.is_empty() {
                sc5.vehicle_name.clone()
            } else {
                let s = ctx.sc_intel.tailer.local_ship();
                if s.is_empty() {
                    "Standby".to_string()
                } else {
                    s
                }
            };
            ui.label(
                RichText::new(format!("{} {} [{}]", ph::SHIELD_CHECK, ship, sc5.master_mode))
                    .size(10.5)
                    .strong()
                    .color(ACCENT_EMERALD_LIGHT),
            );
            if widget == HUD_SHIP_SHIELDS {
                let hull = sc5.hull_pct.unwrap_or(100.0);
                let h_col = if hull <= 35.0 {
                    ACCENT_CRIMSON
                } else {
                    ACCENT_EMERALD
                };
                draw_telemetry_bar(ui, "HULL", hull, h_col);
            }
            let sh = sc5.shield_overall_pct.unwrap_or(0.0);
            draw_telemetry_bar(ui, "SHLD", sh, ACCENT_CYAN);
            if !sc5.shield_faces_pct.is_empty() {
                let labels = ["FWD", "AFT", "PORT", "STBD"];
                ui.horizontal_wrapped(|ui| {
                    for (i, &fp) in sc5.shield_faces_pct.iter().take(4).enumerate() {
                        let c = if fp <= 25.0 {
                            ACCENT_CRIMSON_LIGHT
                        } else if fp <= 60.0 {
                            ACCENT_AMBER_LIGHT
                        } else {
                            ACCENT_CYAN
                        };
                        ui.label(
                            RichText::new(format!("{}:{:.0}%", labels.get(i).unwrap_or(&"F"), fp))
                                .font(FontId::monospace(9.5))
                                .color(c),
                        );
                    }
                });
            }
            if widget == HUD_SHIP_SHIELDS && sc5.has_vehicle {
                ui.label(
                    RichText::new(format!(
                        "GEAR: {}  ·  LIGHTS: {}  ·  DOORS: {}",
                        sc5.gear_state,
                        if sc5.lights_enabled { "ON" } else { "OFF" },
                        sc5.door_lock_state
                    ))
                    .size(9.5)
                    .color(TEXT_SECONDARY),
                );
            }
        }
        HUD_FLIGHT_QUANTUM | HUD_QUANTUM_ONLY => {
            if widget == HUD_FLIGHT_QUANTUM {
                let alt_str = match (sc5.radar_altitude_meters, sc5.altitude_meters) {
                    (Some(r), _) => format!("AGL {:.0}m", r),
                    (None, Some(a)) => format!("MSL {:.0}m", a),
                    (None, None) => "SPACE".to_string(),
                };
                let vs_val = if sc5.vertical_speed_mps.abs() < 0.5 {
                    0.0
                } else {
                    sc5.vertical_speed_mps
                };
                let acc_val = if sc5.accel_mps2.abs() < 0.08 {
                    0.0
                } else {
                    sc5.accel_mps2
                };
                let vs_col = if vs_val >= 0.5 {
                    ACCENT_EMERALD_LIGHT
                } else if vs_val <= -25.0 {
                    ACCENT_CRIMSON_LIGHT
                } else if vs_val <= -0.5 {
                    ACCENT_AMBER_LIGHT
                } else {
                    TEXT_PRIMARY
                };
                let acc_col = if acc_val >= 0.5 {
                    ACCENT_CYAN
                } else if acc_val <= -0.5 {
                    ACCENT_AMBER_LIGHT
                } else {
                    TEXT_PRIMARY
                };
                let hdg_str = sc5
                    .heading_deg
                    .map(|h| format!("{:03.0}°", h))
                    .unwrap_or_else(|| "—".to_string());

                egui::Grid::new(ui.id().with("hud_flt_grid"))
                    .num_columns(3)
                    .spacing([12.0, 2.0])
                    .show(ui, |ui| {
                        let cell = |ui: &mut egui::Ui, lbl: &str, val: String, col: Color32| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                ui.label(
                                    RichText::new(lbl)
                                        .font(FontId::monospace(8.5))
                                        .color(TEXT_MUTED),
                                );
                                ui.label(
                                    RichText::new(val)
                                        .font(FontId::monospace(9.8))
                                        .strong()
                                        .color(col),
                                );
                            });
                        };
                        cell(ui, "SPD", format!("{:>4.0} km/h", sc5.speed_kmh), ACCENT_CYAN);
                        cell(ui, "ALT", alt_str, TEXT_PRIMARY);
                        cell(ui, "G  ", format!("{:>4.1} G", sc5.g_current.unwrap_or(0.0)), TEXT_PRIMARY);
                        ui.end_row();

                        cell(ui, "ACC", format!("{:>+4.1} m/s²", acc_val), acc_col);
                        cell(ui, "V/S", format!("{:>+4.0} m/s", vs_val), vs_col);
                        cell(ui, "HDG", hdg_str, TEXT_SECONDARY);
                        ui.end_row();
                    });
                ui.add_space(2.0);
                draw_telemetry_bar(ui, "H2", sc5.hydrogen_fuel_pct.unwrap_or(0.0), ACCENT_SKY);
                draw_telemetry_bar(ui, "Q-FL", sc5.quantum_fuel_pct.unwrap_or(0.0), ACCENT_CYAN);
                if let Some(bst) = sc5.boost_reserves_pct {
                    if sc5.boost_engaged || bst < 99.0 {
                        draw_telemetry_bar(ui, "BOOST", bst, ACCENT_AMBER);
                    }
                }
            }
            if !matches!(sc5.quantum_state.as_str(), "OFF" | "—" | "")
                || widget == HUD_QUANTUM_ONLY
            {
                ui.label(
                    RichText::new(format!(
                        "{} QT {} -> {} · ETA {}",
                        ph::COMPASS,
                        sc5.quantum_state,
                        if sc5.quantum_destination.is_empty() {
                            "—"
                        } else {
                            &sc5.quantum_destination
                        },
                        Sc5LiveTelemetryFrame::format_duration(sc5.quantum_eta_seconds)
                    ))
                    .size(10.0)
                    .color(ACCENT_CYAN),
                );
            }
        }
        HUD_WEAPONS_CM => {
            let ready = sc5.weapons.iter().filter(|w| w.ready_to_fire).count();
            ui.label(
                RichText::new(format!(
                    "{} WEAPONS ({}/{}) · {} / {}",
                    ph::CROSSHAIR,
                    ready,
                    sc5.weapons.len(),
                    if sc5.use_lag_pips { "LAG" } else { "LEAD" },
                    if sc5.gimbals_locked {
                        "LOCKED"
                    } else {
                        "GIMBAL"
                    }
                ))
                .size(10.5)
                .strong()
                .color(ACCENT_CYAN),
            );
            let dec_col = if sc5.decoy_count <= 5 {
                ACCENT_CRIMSON_LIGHT
            } else {
                TEXT_PRIMARY
            };
            let stag = if sc5.staggered_fire {
                format!("   {} STAGGER", ph::LIGHTNING)
            } else {
                String::new()
            };
            ui.label(
                RichText::new(format!(
                    "{} DECOY: {}   {} NOISE: {}{}",
                    ph::FLAME,
                    sc5.decoy_count,
                    ph::CIRCLE_DASHED,
                    sc5.noise_count,
                    stag
                ))
                .size(10.0)
                .color(dec_col),
            );
        }
        HUD_ANNUNCIATORS => {
            let active: Vec<_> = sc5
                .annunciators
                .iter()
                .filter(|(_, v)| *v == "WARN" || *v == "CRIT")
                .collect();
            let has_crit = active.iter().any(|(_, v)| *v == "CRIT");
            let hdr = if has_crit {
                format!("{} MASTER WARNING", ph::SIREN)
            } else {
                format!("{} MASTER CAUTION", ph::WARNING)
            };
            ui.label(
                RichText::new(hdr)
                    .size(10.5)
                    .strong()
                    .color(if has_crit { ACCENT_CRIMSON } else { ACCENT_AMBER }),
            );
            ui.horizontal_wrapped(|ui| {
                for (k, v) in active {
                    let c = if v == "CRIT" {
                        ACCENT_CRIMSON_LIGHT
                    } else {
                        ACCENT_AMBER_LIGHT
                    };
                    ui.label(
                        RichText::new(format!("[{}:{}]", k.to_ascii_uppercase(), v))
                            .size(10.0)
                            .strong()
                            .color(c),
                    );
                }
            });
        }
        HUD_SERVER_LOCATION | HUD_SERVER_PERF | HUD_LOCATION_LAW => {
            if widget != HUD_LOCATION_LAW {
                let sfps = sc5.server_fps.unwrap_or(0.0);
                let scol = if sfps < 7.0 {
                    ACCENT_CRIMSON_LIGHT
                } else if sfps < 13.0 {
                    ACCENT_AMBER_LIGHT
                } else {
                    ACCENT_EMERALD_LIGHT
                };
                ui.label(
                    RichText::new(format!(
                        "{} SRV {:.1} FPS · {:.0}ms · {:.0} FPS",
                        ph::GLOBE,
                        sfps,
                        sc5.ping_ms.unwrap_or(0.0),
                        sc5.client_fps
                    ))
                    .size(10.5)
                    .strong()
                    .color(scol),
                );
            }
            if widget != HUD_SERVER_PERF {
                let sep = format!(" {} ", ph::CARET_RIGHT);
                let crumbs = if sc5.location_breadcrumbs.is_empty() {
                    "—".to_string()
                } else {
                    sc5.location_breadcrumbs.join(&sep)
                };
                ui.label(
                    RichText::new(format!("{} {}", ph::MAP_PIN, crumbs))
                        .size(10.0)
                        .color(TEXT_PRIMARY),
                );
                if sc5.armistice_zone || sc5.crime_stat > 0 || !sc5.shard_id.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        if sc5.armistice_zone {
                            ui.label(
                                RichText::new(format!("{} ARMISTICE", ph::SHIELD_CHECK))
                                    .size(9.5)
                                    .color(ACCENT_EMERALD_LIGHT),
                            );
                        }
                        if sc5.crime_stat > 0 {
                            ui.label(
                                RichText::new(format!("{} CS {}", ph::SIREN, sc5.crime_stat))
                                    .size(9.5)
                                    .strong()
                                    .color(ACCENT_CRIMSON_LIGHT),
                            );
                        }
                        if !sc5.shard_id.is_empty() {
                            let label = crate::sc_server_clocks::format_shard_with_time(
                                &sc5.shard_id,
                                chrono::Utc::now(),
                                crate::sc_server_clocks::use_24h(),
                            );
                            ui.label(RichText::new(label).size(9.5).color(TEXT_MUTED));
                        }
                    });
                }
            }
        }
        HUD_ACTOR_VITALS => {
            ui.label(
                RichText::new(format!(
                    "{} VITALS · {} {:.0} BPM · {}",
                    ph::HEARTBEAT,
                    ph::HEART,
                    sc5.heart_rate_bpm,
                    if sc5.breathable_atmosphere {
                        "BREATHABLE"
                    } else {
                        "SEALED/VAC"
                    }
                ))
                .size(10.5)
                .strong()
                .color(ACCENT_EMERALD_LIGHT),
            );
            draw_telemetry_bar(
                ui,
                "HP",
                sc5.actor_health_pct.unwrap_or(100.0),
                ACCENT_EMERALD,
            );
            draw_telemetry_bar(ui, "O2", sc5.actor_oxygen_pct.unwrap_or(100.0), ACCENT_CYAN);
        }
        HUD_SUBSYSTEM_POWER => {
            let p = &sc5.power;
            let items = [
                ("PWR", p.powerplants),
                ("ENG", p.engines),
                ("WPN", p.weapons),
                ("SHLD", p.shield_generators && p.shield_emitters),
                ("COOL", p.coolers),
                ("SENS", p.sensors),
                ("LIFE", p.life_support),
                ("GRAV", p.gravity_generators),
            ];
            ui.horizontal_wrapped(|ui| {
                for (lbl, on) in items {
                    let col = if on { ACCENT_EMERALD_LIGHT } else { TEXT_MUTED };
                    let (r, _) = ui.allocate_exact_size(egui::vec2(7.5, 10.0), Sense::hover());
                    paint_glowing_led(ui.painter(), r.center(), 2.8, ACCENT_EMERALD, on);
                    ui.label(
                        RichText::new(lbl)
                            .font(FontId::monospace(9.5))
                            .color(col),
                    );
                }
            });
        }
        HUD_CONTRACT_OPS => {
            if let Some(ref c) = sc5.tracked_contract {
                ui.label(
                    RichText::new(format!(
                        "{} CONTRACT ({}/{})",
                        ph::SCROLL,
                        c.objectives_completed,
                        c.objectives_total
                    ))
                    .size(10.5)
                    .strong()
                    .color(ACCENT_CYAN),
                );
                ui.label(
                    RichText::new(&c.title)
                        .size(10.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                if !c.current_objective.is_empty() {
                    ui.label(
                        RichText::new(format!("{} {}", ph::CARET_RIGHT, c.current_objective))
                            .size(10.0)
                            .color(TEXT_SECONDARY),
                    );
                }
            } else {
                ui.label(
                    RichText::new(format!("{} No Tracked Contract", ph::SCROLL))
                        .size(10.0)
                        .color(TEXT_MUTED),
                );
            }
        }
        HUD_WALLET_KD => {
            let kd = ctx.sc_intel.tailer.compute_session_kd();
            let uec = sc5
                .uec_balance
                .map(|b| format!("{} aUEC", b))
                .unwrap_or_else(|| "— aUEC".to_string());
            ui.label(
                RichText::new(format!(
                    "{} {} · {} {}K / {}D",
                    ph::COINS,
                    uec,
                    ph::SWORD,
                    kd.kills_total,
                    kd.deaths
                ))
                .size(10.5)
                .strong()
                .color(ACCENT_CYAN),
            );
        }
        HUD_PYAM_HANGAR => {
            if let Ok(eh) = ctx.exec_hangar.lock() {
                let snap = eh.compute_snapshot();
                ui.label(
                    RichText::new(format!("{} PYAM · {}", ph::BANK, snap.status_label))
                        .size(10.5)
                        .strong()
                        .color(if snap.is_online {
                            ACCENT_EMERALD_LIGHT
                        } else {
                            ACCENT_CYAN
                        }),
                );
                ui.horizontal(|ui| {
                    for c in &snap.led_colors {
                        let (col, lit) = match c.as_str() {
                            "green" => (ACCENT_EMERALD, true),
                            "red" => (ACCENT_CRIMSON, true),
                            _ => (TEXT_MUTED, false),
                        };
                        let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), Sense::hover());
                        paint_glowing_led(ui.painter(), r.center(), 4.5, col, lit);
                    }
                    ui.label(
                        RichText::new(&snap.countdown_text)
                            .font(FontId::monospace(11.5))
                            .strong()
                            .color(Color32::WHITE),
                    );
                });
            }
        }
        HUD_ACTIVE_TIMERS => {
            let timers = ctx.timers.get_timers(false);
            ui.label(
                RichText::new(format!("{} ACTIVE TIMERS ({})", ph::TIMER, timers.len()))
                    .size(10.5)
                    .strong()
                    .color(ACCENT_CYAN),
            );
            for t in timers.iter().take(5) {
                ui.label(
                    RichText::new(format!("{} {}: {}", ph::CLOCK, t.label, t.remaining_text()))
                        .size(10.5)
                        .color(TEXT_PRIMARY),
                );
            }
        }
        _ => {}
    }
}
