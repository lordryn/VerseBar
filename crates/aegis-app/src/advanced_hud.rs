//! Holographic Split-Wing Cockpit Flight HUD (`HUD_ADVANCED_FLIGHT`).
//!
//! Designed as a sleek, borderless fighter-jet / SC MFD reticle replacement that flanks the
//! center crosshair as TWO physically separate viewports (`:L` left wing and `:R` right wing)
//! plus an optional thin top-center heading compass & quantum ribbon (`:C`). Because the wings
//! live in separate Win32 layered windows, the center crosshair gap is 100% open game pixels
//! with zero darkening or card chrome over the reticle.

use std::sync::Arc;

use aegis_core::runtime::AegisRuntimeContext;
use aegis_core::sc::panels::{AdvancedHudConfig, ScHudPanelBox};
use aegis_core::sc::sc5_service::Sc5LiveTelemetryFrame;
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Rounding, Sense, Stroke, Ui, Vec2};

fn format_quantum_distance(meters: f64) -> String {
    if !meters.is_finite() || meters <= 0.0 {
        return "--".to_string();
    }
    if meters >= 1_000_000_000.0 {
        format!("{:.2} Gm", meters / 1_000_000_000.0)
    } else if meters >= 1_000_000.0 {
        format!("{:.1} Mm", meters / 1_000_000.0)
    } else if meters >= 1_000.0 {
        format!("{:.0} km", meters / 1_000.0)
    } else {
        format!("{:.0} m", meters)
    }
}

use crate::theme::*;

/// Slightly darker smoked tint for the holographic wings (the window itself uses `LWA_ALPHA`
/// controlled by `panel.opacity`).
pub const BG_HOLO_WING: Color32 = Color32::from_rgb(0x04, 0x08, 0x10);

fn mode_accent(sc5: &Sc5LiveTelemetryFrame, fallback_hex: &str) -> Color32 {
    match sc5.master_mode.as_str() {
        "NAV" => ACCENT_SKY,
        "STEALTH" => Color32::from_rgb(0xA7, 0x8B, 0xFA),
        "SCM" => parse_hex_color(fallback_hex),
        _ => parse_hex_color(fallback_hex),
    }
}

/// Smooth high-visibility blink pulse (`0.0..=1.0`) at `hz` cycles/sec.
/// Requests a repaint while active so transitions animate smoothly.
fn flash_pulse(ui: &Ui, hz: f64) -> f32 {
    let t = ui.input(|i| i.time);
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(50));
    ((t * hz * std::f64::consts::TAU).sin() * 0.5 + 0.5) as f32
}

fn is_transition_state(state: &str) -> bool {
    matches!(
        state,
        "DEPLOYING"
            | "RETRACTING"
            | "OPENING"
            | "CLOSING"
            | "LOCKING"
            | "UNLOCKING"
            | "ALIGNING"
            | "TRANSITIONING"
            | "EXTENDING"
    )
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| ((x as f32) + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

fn format_altitude_value(meters: f64) -> String {
    if !meters.is_finite() {
        return "--".to_string();
    }
    let abs = meters.abs();
    if abs >= 10_000.0 {
        format!("{:.1} km", meters / 1_000.0)
    } else {
        format!("{:.0} m", meters)
    }
}

fn draw_bracket_chrome(ui: &Ui, rect: Rect, accent: Color32, spine_on_right: bool, is_edit: bool) {
    let p = ui.painter();
    let spine_col = if is_edit {
        ACCENT_CYAN
    } else {
        accent.gamma_multiply(0.95)
    };
    let tick_col = accent.gamma_multiply(0.55);
    let chamfer = 9.0_f32;
    let stroke = Stroke::new(2.1_f32, spine_col);
    let thin = Stroke::new(1.1_f32, tick_col);

    if spine_on_right {
        // Left wing: vertical `]` bracket spine facing center crosshair
        let x = rect.right() - 1.5;
        let top = rect.top() + 2.0;
        let bot = rect.bottom() - 2.0;
        p.line_segment([Pos2::new(x - chamfer, top), Pos2::new(x, top + 4.0)], stroke);
        p.line_segment([Pos2::new(x, top + 4.0), Pos2::new(x, bot - 4.0)], stroke);
        p.line_segment([Pos2::new(x, bot - 4.0), Pos2::new(x - chamfer, bot)], stroke);

        // Subtle outer corner ticks
        p.line_segment([Pos2::new(rect.left() + 2.0, top), Pos2::new(rect.left() + 14.0, top)], thin);
        p.line_segment([Pos2::new(rect.left() + 2.0, top), Pos2::new(rect.left() + 2.0, top + 10.0)], thin);
        p.line_segment([Pos2::new(rect.left() + 2.0, bot), Pos2::new(rect.left() + 14.0, bot)], thin);
        p.line_segment([Pos2::new(rect.left() + 2.0, bot), Pos2::new(rect.left() + 2.0, bot - 10.0)], thin);

        // Subtle ladder ticks along inner spine
        let span = (bot - top - 28.0).max(20.0);
        let steps = (span / 18.0).floor().clamp(3.0, 14.0) as i32;
        for i in 0..=steps {
            let y = top + 14.0 + span * (i as f32 / steps as f32);
            let len = if i % 2 == 0 { 6.0 } else { 3.5 };
            p.line_segment([Pos2::new(x - len, y), Pos2::new(x, y)], thin);
        }
    } else {
        // Right wing: vertical `[` bracket spine facing center crosshair
        let x = rect.left() + 1.5;
        let top = rect.top() + 2.0;
        let bot = rect.bottom() - 2.0;
        p.line_segment([Pos2::new(x + chamfer, top), Pos2::new(x, top + 4.0)], stroke);
        p.line_segment([Pos2::new(x, top + 4.0), Pos2::new(x, bot - 4.0)], stroke);
        p.line_segment([Pos2::new(x, bot - 4.0), Pos2::new(x + chamfer, bot)], stroke);

        // Subtle outer corner ticks
        p.line_segment([Pos2::new(rect.right() - 14.0, top), Pos2::new(rect.right() - 2.0, top)], thin);
        p.line_segment([Pos2::new(rect.right() - 2.0, top), Pos2::new(rect.right() - 2.0, top + 10.0)], thin);
        p.line_segment([Pos2::new(rect.right() - 14.0, bot), Pos2::new(rect.right() - 2.0, bot)], thin);
        p.line_segment([Pos2::new(rect.right() - 2.0, bot), Pos2::new(rect.right() - 2.0, bot - 10.0)], thin);

        let span = (bot - top - 28.0).max(20.0);
        let steps = (span / 18.0).floor().clamp(3.0, 14.0) as i32;
        for i in 0..=steps {
            let y = top + 14.0 + span * (i as f32 / steps as f32);
            let len = if i % 2 == 0 { 6.0 } else { 3.5 };
            p.line_segment([Pos2::new(x, y), Pos2::new(x + len, y)], thin);
        }
    }
}

fn draw_slim_gauge(ui: &mut Ui, label: &str, pct: f64, color: Color32, warn: bool) {
    let clamped = pct.clamp(0.0, 100.0);
    let val_col = if warn { ACCENT_CRIMSON_LIGHT } else { TEXT_PRIMARY };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_sized(
            [36.0, 14.0],
            egui::Label::new(
                RichText::new(label)
                    .font(FontId::monospace(9.5))
                    .strong()
                    .color(TEXT_SECONDARY),
            ),
        );
        let bar_w = (ui.available_width() - 44.0).max(48.0);
        let (r, _) = ui.allocate_exact_size(egui::vec2(bar_w, 7.5), Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, Rounding::same(1.5), Color32::from_rgba_unmultiplied(0x1E, 0x2E, 0x4A, 175));
        let fill_w = (r.width() * (clamped as f32 / 100.0)).clamp(0.0, r.width());
        if fill_w > 0.5 {
            let fr = Rect::from_min_size(r.min, egui::vec2(fill_w, r.height()));
            p.rect_filled(fr, Rounding::same(1.5), color);
            let pip = Rect::from_min_size(
                Pos2::new((fr.right() - 2.2).max(fr.left()), fr.top() - 1.0),
                egui::vec2(2.2, r.height() + 2.0),
            );
            p.rect_filled(pip, Rounding::same(0.5), Color32::WHITE.gamma_multiply(0.92));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{:.0}%", clamped))
                    .font(FontId::monospace(10.0))
                    .strong()
                    .color(val_col),
            );
        });
    });
}

fn draw_micro_pill(ui: &mut Ui, label: &str, state: Option<bool>, active_col: Color32) {
    let (bg, bd, fg) = match state {
        Some(true) => (
            active_col.gamma_multiply(0.28),
            active_col.gamma_multiply(0.95),
            active_col,
        ),
        Some(false) => (
            Color32::from_rgba_unmultiplied(0x11, 0x1A, 0x2C, 160),
            Color32::from_rgba_unmultiplied(0x47, 0x55, 0x69, 185),
            Color32::from_rgb(0x94, 0xA3, 0xB8),
        ),
        None => (
            Color32::from_rgba_unmultiplied(0x0B, 0x10, 0x1C, 110),
            Color32::from_rgba_unmultiplied(0x27, 0x34, 0x49, 130),
            Color32::from_rgb(0x64, 0x74, 0x8B),
        ),
    };
    egui::Frame::none()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, bd))
        .rounding(Rounding::same(2.0))
        .inner_margin(egui::Margin::symmetric(4.5, 1.5))
        .show(ui, |ui| {
            ui.label(
                RichText::new(label)
                    .font(FontId::monospace(8.8))
                    .strong()
                    .color(fg),
            );
        });
}

fn draw_shield_diamond(ui: &mut Ui, faces: &[f64], hull_pct: f64, accent: Color32) {
    let size = Vec2::new(56.0, 52.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    let c = rect.center();

    let face_col = |pct: f64| -> Color32 {
        if pct <= 15.0 {
            ACCENT_CRIMSON
        } else if pct <= 50.0 {
            ACCENT_AMBER
        } else {
            accent
        }
    };

    let fwd = faces.first().copied().unwrap_or(0.0);
    let aft = faces.get(1).copied().unwrap_or(0.0);
    let port = faces.get(2).copied().unwrap_or(0.0);
    let stbd = faces.get(3).copied().unwrap_or(0.0);

    // 4 quadrant shield brackets around a crisp mini ship silhouette
    let r_y = 20.0_f32;
    let r_x = 22.0_f32;
    let gap = 4.0_f32;

    // FWD arc (top)
    p.line_segment(
        [Pos2::new(c.x - 11.0, c.y - r_y), Pos2::new(c.x + 11.0, c.y - r_y)],
        Stroke::new(3.0_f32, face_col(fwd).gamma_multiply((0.30 + 0.70 * (fwd / 100.0) as f32).clamp(0.25, 1.0))),
    );
    // AFT arc (bottom)
    p.line_segment(
        [Pos2::new(c.x - 11.0, c.y + r_y), Pos2::new(c.x + 11.0, c.y + r_y)],
        Stroke::new(3.0_f32, face_col(aft).gamma_multiply((0.30 + 0.70 * (aft / 100.0) as f32).clamp(0.25, 1.0))),
    );
    // PORT arc (left)
    p.line_segment(
        [Pos2::new(c.x - r_x, c.y - 12.0 + gap), Pos2::new(c.x - r_x, c.y + 12.0 - gap)],
        Stroke::new(3.0_f32, face_col(port).gamma_multiply((0.30 + 0.70 * (port / 100.0) as f32).clamp(0.25, 1.0))),
    );
    // STBD arc (right)
    p.line_segment(
        [Pos2::new(c.x + r_x, c.y - 12.0 + gap), Pos2::new(c.x + r_x, c.y + 12.0 - gap)],
        Stroke::new(3.0_f32, face_col(stbd).gamma_multiply((0.30 + 0.70 * (stbd / 100.0) as f32).clamp(0.25, 1.0))),
    );

    // Center minimal ship chevron colored by hull integrity
    let hull_col = if hull_pct <= 35.0 {
        ACCENT_CRIMSON
    } else if hull_pct <= 70.0 {
        ACCENT_AMBER_LIGHT
    } else {
        ACCENT_EMERALD_LIGHT
    };
    let ship_pts = vec![
        Pos2::new(c.x, c.y - 11.0),
        Pos2::new(c.x + 8.0, c.y + 9.0),
        Pos2::new(c.x, c.y + 4.5),
        Pos2::new(c.x - 8.0, c.y + 9.0),
    ];
    p.add(egui::Shape::convex_polygon(
        ship_pts,
        hull_col.gamma_multiply(0.32),
        Stroke::new(1.2_f32, hull_col),
    ));
}

fn render_edit_controls(
    ui: &mut Ui,
    ctx: &Arc<AegisRuntimeContext>,
    panel: &ScHudPanelBox,
) -> Option<Vec2> {
    let mut drag_delta = None;
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if panel.is_default_seed {
                if ui.small_button(ph::EYE_SLASH).on_hover_text("Hide Advanced HUD").clicked() {
                    ctx.sc_intel.hud_panel_store.set_panel_enabled(&panel.id, false);
                }
            } else if ui.small_button(ph::TRASH).on_hover_text("Delete panel").clicked() {
                ctx.sc_intel.hud_panel_store.delete_panel(&panel.id);
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let drag_lbl = ui.add(
                    egui::Label::new(
                        RichText::new(format!("{} ADV HUD (Drag)", ph::ARROWS_OUT_CARDINAL))
                            .size(9.5)
                            .strong()
                            .color(ACCENT_CYAN),
                    )
                    .sense(Sense::drag()),
                );
                if drag_lbl.dragged() {
                    drag_delta = Some(drag_lbl.drag_delta());
                }
            });
        });
    });

    let mut cfg: AdvancedHudConfig = panel.advanced_hud.clone();
    let mut cfg_changed = false;
    ui.spacing_mut().slider_width = 78.0;
    let mut gap = cfg.wing_gap_px as f32;
    if ui.add(egui::Slider::new(&mut gap, 240.0..=1400.0).text("Gap")).changed() {
        cfg.wing_gap_px = gap as f64;
        cfg_changed = true;
    }
    let mut ww = cfg.wing_width_px as f32;
    if ui.add(egui::Slider::new(&mut ww, 180.0..=320.0).text("W")).changed() {
        cfg.wing_width_px = ww as f64;
        cfg_changed = true;
    }
    let mut op_pct = (panel.opacity * 100.0).round() as i32;
    if ui.add(egui::Slider::new(&mut op_pct, 30..=100).text("Glass%")).changed() {
        ctx.sc_intel
            .hud_panel_store
            .update_panel_opacity(&panel.id, op_pct as f64 / 100.0);
    }

    // Visibility mode toggle: Auto (pilot/turret only) vs Always On
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 2.0);
        let auto_on = panel.auto_hide_when_idle;
        let auto_txt = RichText::new("AUTO (PILOT/TURRET)")
            .font(FontId::monospace(8.2))
            .strong()
            .color(if auto_on { ACCENT_CYAN } else { TEXT_MUTED });
        if ui
            .selectable_label(auto_on, auto_txt)
            .on_hover_text("Show Advanced HUD MFDs when seated in a pilot or turret seat")
            .clicked()
            && !auto_on
        {
            ctx.sc_intel
                .hud_panel_store
                .update_panel_auto_hide(&panel.id, true);
        }
        let always_txt = RichText::new("ALWAYS ON")
            .font(FontId::monospace(8.2))
            .strong()
            .color(if !auto_on { ACCENT_CYAN } else { TEXT_MUTED });
        if ui
            .selectable_label(!auto_on, always_txt)
            .on_hover_text("Keep Advanced HUD MFDs visible even outside a pilot or turret seat")
            .clicked()
            && auto_on
        {
            ctx.sc_intel
                .hud_panel_store
                .update_panel_auto_hide(&panel.id, false);
        }
    });

    // Section toggles so the user can disable anything they don't want on screen
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(3.0, 2.0);
        let mut toggle = |lbl: &str, val: &mut bool| {
            let txt = RichText::new(lbl).font(FontId::monospace(7.8)).strong().color(if *val {
                ACCENT_CYAN
            } else {
                TEXT_MUTED
            });
            if ui.selectable_label(*val, txt).clicked() {
                *val = !*val;
                cfg_changed = true;
            }
        };
        toggle("HDG", &mut cfg.show_heading_tape);
        toggle("FUEL", &mut cfg.show_flight_bars);
        toggle("IFCS", &mut cfg.show_ifcs_pills);
        toggle("SHLD", &mut cfg.show_shields_hull);
        toggle("WPN", &mut cfg.show_weapons_cm);
        toggle("STAT", &mut cfg.show_ship_state);
        toggle("ANN", &mut cfg.show_annunciators);
        toggle("QT", &mut cfg.show_quantum);
    });

    if cfg_changed {
        ctx.sc_intel.hud_panel_store.update_advanced_hud_config(&panel.id, cfg);
    }
    drag_delta
}

/// Renders the Left Holographic Bracket Wing (`]` facing center crosshair).
/// Returns `(measured_height_px, drag_delta)`.
pub fn render_advanced_hud_left_wing(
    ui: &mut Ui,
    ctx: &Arc<AegisRuntimeContext>,
    panel: &ScHudPanelBox,
    is_edit_mode: bool,
) -> (f32, Option<Vec2>) {
    let sc5 = ctx.sc_intel.sc5_telemetry.latest_frame();
    let accent = mode_accent(&sc5, &panel.accent_hex);
    let cfg = &panel.advanced_hud;
    let mut drag_delta = None;

    let frame_resp = egui::Frame::none()
        .fill(BG_HOLO_WING)
        .inner_margin(egui::Margin {
            left: 8.0,
            right: 12.0,
            top: 7.0,
            bottom: 7.0,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width().max(150.0));
            ui.spacing_mut().item_spacing.y = 4.0;

            if is_edit_mode {
                drag_delta = render_edit_controls(ui, ctx, panel);
                ui.add_space(2.0);
            }

            // Primary Speed Block: generous stacked layout so nothing overlaps at any wing width
            let speed_col = if sc5.boost_engaged {
                ACCENT_AMBER_LIGHT
            } else if sc5.master_mode == "NAV" {
                ACCENT_SKY
            } else {
                accent
            };
            let acc_val = if sc5.accel_mps2.abs() < 0.08 { 0.0 } else { sc5.accel_mps2 };
            let acc_col = if acc_val >= 0.5 {
                ACCENT_EMERALD_LIGHT
            } else if acc_val <= -0.5 {
                ACCENT_AMBER_LIGHT
            } else {
                TEXT_MUTED
            };

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.label(
                    RichText::new(format!("{:.0}", sc5.speed_mps))
                        .font(FontId::monospace(26.0))
                        .strong()
                        .color(speed_col),
                );
                ui.label(
                    RichText::new("m/s")
                        .font(FontId::monospace(11.0))
                        .strong()
                        .color(TEXT_SECONDARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let badge_col = if sc5.master_mode_spooled {
                        lerp_color(speed_col, Color32::WHITE, flash_pulse(ui, 2.4))
                    } else {
                        speed_col
                    };
                    ui.label(
                        RichText::new(format!(
                            "[{}]{}",
                            sc5.master_mode,
                            if sc5.master_mode_spooled { "*" } else { "" }
                        ))
                        .font(FontId::monospace(9.5))
                        .strong()
                        .color(badge_col),
                    );
                });
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{:.0} km/h", sc5.speed_kmh))
                        .font(FontId::monospace(10.2))
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("ACC {:>+.1} m/s²", acc_val))
                            .font(FontId::monospace(9.8))
                            .strong()
                            .color(if acc_val.abs() >= 0.5 { acc_col } else { TEXT_SECONDARY }),
                    );
                });
            });
            ui.add_space(2.0);

            // Fuel & Boost Tapes
            if cfg.show_flight_bars {
                let h2 = sc5.hydrogen_fuel_pct.unwrap_or(0.0);
                let qf = sc5.quantum_fuel_pct.unwrap_or(0.0);
                let bst = sc5.boost_reserves_pct.unwrap_or(100.0);
                draw_slim_gauge(ui, "H2", h2, ACCENT_SKY, h2 <= 15.0);
                draw_slim_gauge(ui, "Q-FL", qf, accent, qf <= 15.0);
                let bst_col = if sc5.boost_critical {
                    lerp_color(ACCENT_CRIMSON, ACCENT_CRIMSON_LIGHT, flash_pulse(ui, 2.8))
                } else if sc5.boost_engaged || sc5.boost_output > 0.05 {
                    ACCENT_AMBER_LIGHT
                } else {
                    ACCENT_AMBER.gamma_multiply(0.9)
                };
                draw_slim_gauge(ui, "BST", bst, bst_col, sc5.boost_critical);
            }

            // IFCS Flight Assist Matrix (aligned 5x2 grid)
            if cfg.show_ifcs_pills {
                ui.add_space(2.0);
                let items: [(&str, Option<bool>, Color32); 10] = [
                    ("CPLD", sc5.coupled, ACCENT_CYAN),
                    ("ESP", sc5.esp, ACCENT_SKY),
                    ("G-SF", sc5.g_safe, ACCENT_EMERALD_LIGHT),
                    ("LIM", sc5.speed_limiter, ACCENT_AMBER_LIGHT),
                    ("CRS", sc5.cruise_mode, ACCENT_CYAN),
                    ("PROX", sc5.proximity_assist, ACCENT_EMERALD_LIGHT),
                    ("STAB", sc5.stability, ACCENT_SKY),
                    ("GRV", sc5.gravity_comp, ACCENT_EMERALD_LIGHT),
                    ("CORE", sc5.ifcs_core, accent),
                    ("NV", Some(sc5.light_amplification), Color32::from_rgb(0xA3, 0xE6, 0x35)),
                ];
                egui::Grid::new(ui.id().with("adv_ifcs_grid"))
                    .num_columns(5)
                    .spacing([3.0, 3.0])
                    .show(ui, |ui| {
                        for (i, (lbl, st, col)) in items.iter().enumerate() {
                            draw_micro_pill(ui, lbl, *st, *col);
                            if i == 4 {
                                ui.end_row();
                            }
                        }
                    });
            }

            // Ship Mechanical / Access State Strip (flashes during transition phases)
            if cfg.show_ship_state {
                ui.add_space(2.0);
                let gear_st = sc5.gear_state.as_str();
                let vtol_st = sc5.vtol_state.as_str();
                let door_st = sc5.door_open_state.as_str();
                let lock_st = sc5.door_lock_state.as_str();
                let xf_st = sc5.transformation_state.as_str();

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 2.5);
                    let chip = |ui: &mut Ui, lbl: &str, val: &str, base_col: Color32, flashing: bool| {
                        let (fg, bg, bd) = if flashing {
                            let pulse = flash_pulse(ui, 2.6);
                            let lit = lerp_color(base_col, Color32::WHITE, pulse * 0.55);
                            (
                                lit,
                                base_col.gamma_multiply(0.14 + 0.36 * pulse),
                                base_col.gamma_multiply(0.45 + 0.55 * pulse),
                            )
                        } else if base_col == TEXT_MUTED {
                            (
                                Color32::from_rgb(0x94, 0xA3, 0xB8),
                                Color32::from_rgba_unmultiplied(0x11, 0x1A, 0x2C, 130),
                                Color32::from_rgba_unmultiplied(0x33, 0x41, 0x55, 160),
                            )
                        } else {
                            (
                                base_col,
                                base_col.gamma_multiply(0.20),
                                base_col.gamma_multiply(0.75),
                            )
                        };
                        egui::Frame::none()
                            .fill(bg)
                            .stroke(Stroke::new(0.95_f32, bd))
                            .rounding(Rounding::same(2.0))
                            .inner_margin(egui::Margin::symmetric(4.0, 1.5))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("{}:{}", lbl, val))
                                        .font(FontId::monospace(9.0))
                                        .strong()
                                        .color(fg),
                                );
                            });
                    };

                    let (gr_val, gr_col, gr_flash) = match gear_st {
                        "DEPLOYING" => ("DEP", ACCENT_AMBER_LIGHT, true),
                        "RETRACTING" => ("RET", ACCENT_CYAN, true),
                        "DOWN" => ("DN", ACCENT_AMBER_LIGHT, false),
                        _ => ("UP", TEXT_MUTED, false),
                    };
                    chip(ui, "GR", gr_val, gr_col, gr_flash);

                    let (vt_val, vt_col, vt_flash) = match vtol_st {
                        "DEPLOYING" => ("DEP", ACCENT_CYAN, true),
                        "RETRACTING" => ("RET", ACCENT_CYAN, true),
                        "DOWN" | "ENGAGED" | "ACTIVE" => ("ON", ACCENT_CYAN, false),
                        _ => ("OF", TEXT_MUTED, false),
                    };
                    chip(ui, "VT", vt_val, vt_col, vt_flash);

                    chip(
                        ui,
                        "LT",
                        if sc5.lights_enabled { "ON" } else { "OF" },
                        if sc5.lights_enabled { ACCENT_AMBER_LIGHT } else { TEXT_MUTED },
                        false,
                    );

                    let (dr_val, dr_col, dr_flash) = match door_st {
                        "OPENING" => ("OPN", ACCENT_AMBER_LIGHT, true),
                        "CLOSING" => ("CLS", ACCENT_AMBER_LIGHT, true),
                        "OPEN" => ("OP", ACCENT_AMBER_LIGHT, false),
                        _ => ("CL", TEXT_MUTED, false),
                    };
                    chip(ui, "DR", dr_val, dr_col, dr_flash);

                    let (lk_val, lk_col, lk_flash) = match lock_st {
                        "LOCKING" => ("LCK", ACCENT_EMERALD_LIGHT, true),
                        "UNLOCKING" => ("ULK", ACCENT_AMBER_LIGHT, true),
                        "LOCKED" => ("LK", ACCENT_EMERALD_LIGHT, false),
                        _ => ("UL", TEXT_MUTED, false),
                    };
                    chip(ui, "LK", lk_val, lk_col, lk_flash);

                    if xf_st != "—" && !xf_st.is_empty() {
                        let xf_short = match xf_st {
                            "DEPLOYING" => "DEP",
                            "RETRACTING" => "RET",
                            other => &other[..other.len().min(3)],
                        };
                        chip(ui, "XF", xf_short, accent, is_transition_state(xf_st));
                    }
                });
            }
        });

    draw_bracket_chrome(ui, frame_resp.response.rect, accent, true, is_edit_mode);
    (frame_resp.response.rect.height().ceil().max(48.0), drag_delta)
}

/// Renders the Right Holographic Bracket Wing (`[` facing center crosshair).
/// Returns `(measured_height_px, drag_delta)`.
pub fn render_advanced_hud_right_wing(
    ui: &mut Ui,
    ctx: &Arc<AegisRuntimeContext>,
    panel: &ScHudPanelBox,
    is_edit_mode: bool,
) -> (f32, Option<Vec2>) {
    let sc5 = ctx.sc_intel.sc5_telemetry.latest_frame();
    let accent = mode_accent(&sc5, &panel.accent_hex);
    let cfg = &panel.advanced_hud;
    let mut drag_delta = None;

    let frame_resp = egui::Frame::none()
        .fill(BG_HOLO_WING)
        .inner_margin(egui::Margin {
            left: 12.0,
            right: 8.0,
            top: 7.0,
            bottom: 7.0,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width().max(150.0));
            ui.spacing_mut().item_spacing.y = 4.0;

            if is_edit_mode {
                let drag_lbl = ui.add(
                    egui::Label::new(
                        RichText::new(format!("{} DRAG RIGHT WING", ph::ARROWS_OUT_CARDINAL))
                            .size(9.0)
                            .strong()
                            .color(ACCENT_CYAN),
                    )
                    .sense(Sense::drag()),
                );
                if drag_lbl.dragged() {
                    drag_delta = Some(drag_lbl.drag_delta());
                }
            }

            // Primary G-Force + Altitude / VSI Block (generous stacked layout)
            let g_cur = sc5.g_current.unwrap_or(0.0);
            let g_max = sc5.g_max.unwrap_or(0.0);
            let g_col = if g_cur.abs() >= 7.0 {
                ACCENT_CRIMSON_LIGHT
            } else if g_cur.abs() >= 4.0 {
                ACCENT_AMBER_LIGHT
            } else {
                accent
            };
            let (alt_tag, alt_val, alt_col) = match (sc5.radar_altitude_meters, sc5.altitude_meters) {
                (Some(r), _) => {
                    let c = if r <= 20.0 {
                        ACCENT_CRIMSON_LIGHT
                    } else if r <= 75.0 {
                        ACCENT_AMBER_LIGHT
                    } else {
                        TEXT_PRIMARY
                    };
                    ("R-ALT", format_altitude_value(r), c)
                }
                (None, Some(a)) => ("MSL", format_altitude_value(a), TEXT_PRIMARY),
                (None, None) => ("ALT", "SPACE".to_string(), TEXT_SECONDARY),
            };
            let vs_val = if sc5.vertical_speed_mps.abs() < 0.5 { 0.0 } else { sc5.vertical_speed_mps };
            let vs_col = if vs_val >= 0.5 {
                ACCENT_EMERALD_LIGHT
            } else if vs_val <= -25.0 {
                ACCENT_CRIMSON_LIGHT
            } else if vs_val <= -0.5 {
                ACCENT_AMBER_LIGHT
            } else {
                TEXT_SECONDARY
            };

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.label(
                    RichText::new(format!("{:.1}", g_cur))
                        .font(FontId::monospace(26.0))
                        .strong()
                        .color(g_col),
                );
                ui.label(
                    RichText::new("G")
                        .font(FontId::monospace(11.0))
                        .strong()
                        .color(g_col),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("PK {:.1}G", g_max))
                            .font(FontId::monospace(9.5))
                            .color(TEXT_SECONDARY),
                    );
                    if sc5.atmospheric_density > 0.01 {
                        ui.label(
                            RichText::new(format!("ATMO {:.2}", sc5.atmospheric_density))
                                .font(FontId::monospace(9.2))
                                .color(TEXT_SECONDARY),
                        );
                    }
                });
            });
            // Prominent Elevation / Altitude & Vertical Speed block
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(
                    RichText::new(alt_tag)
                        .font(FontId::monospace(9.5))
                        .strong()
                        .color(accent),
                );
                ui.label(
                    RichText::new(alt_val)
                        .font(FontId::monospace(15.5))
                        .strong()
                        .color(alt_col),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("VS {:>+.0}", vs_val))
                            .font(FontId::monospace(10.2))
                            .strong()
                            .color(vs_col),
                    );
                });
            });
            ui.add_space(2.0);

            // Hull & Quadrant Shield Diamond
            if cfg.show_shields_hull {
                let hull = sc5.hull_pct.unwrap_or(100.0);
                let shld = sc5.shield_overall_pct.unwrap_or(0.0);
                let hull_col = if hull <= 35.0 { ACCENT_CRIMSON } else { ACCENT_EMERALD };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    draw_shield_diamond(ui, &sc5.shield_faces_pct, hull, accent);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.set_width(ui.available_width().max(80.0));
                        draw_slim_gauge(ui, "HULL", hull, hull_col, hull <= 35.0);
                        draw_slim_gauge(ui, "SHLD", shld, accent, shld <= 20.0);
                        if !sc5.shield_faces_pct.is_empty() {
                            let f = &sc5.shield_faces_pct;
                            let fmt = |idx: usize, lbl: &str| {
                                let v = f.get(idx).copied().unwrap_or(0.0);
                                let c = if v <= 20.0 {
                                    ACCENT_CRIMSON_LIGHT
                                } else if v <= 55.0 {
                                    ACCENT_AMBER_LIGHT
                                } else {
                                    TEXT_SECONDARY
                                };
                                (format!("{}:{:.0}", lbl, v), c)
                            };
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(5.5, 1.5);
                                for (idx, lbl) in [(0, "F"), (1, "A"), (2, "P"), (3, "S")] {
                                    let (txt, c) = fmt(idx, lbl);
                                    ui.label(
                                        RichText::new(txt)
                                            .font(FontId::monospace(9.2))
                                            .strong()
                                            .color(c),
                                    );
                                }
                            });
                        }
                    });
                });
            }

            // Weapons & Countermeasures
            if cfg.show_weapons_cm {
                let ready = sc5.weapons.iter().filter(|w| w.ready_to_fire).count();
                let dec_col = if sc5.decoy_count <= 5 {
                    ACCENT_CRIMSON_LIGHT
                } else {
                    ACCENT_AMBER_LIGHT
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.label(
                        RichText::new(format!(
                            "WPN {}/{} {} {}",
                            ready,
                            sc5.weapons.len(),
                            if sc5.use_lag_pips { "LAG" } else { "LD" },
                            if sc5.gimbals_locked { "LCK" } else { "GMB" },
                        ))
                        .font(FontId::monospace(9.8))
                        .strong()
                        .color(TEXT_PRIMARY),
                    );
                    if sc5.staggered_fire {
                        ui.label(
                            RichText::new("STG")
                                .font(FontId::monospace(9.0))
                                .strong()
                                .color(ACCENT_AMBER_LIGHT),
                        );
                    }
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(
                        RichText::new(format!("{} DCY {:>2}", ph::FLAME, sc5.decoy_count))
                            .font(FontId::monospace(10.2))
                            .strong()
                            .color(dec_col),
                    );
                    ui.label(
                        RichText::new(format!("{} NS {:>2}", ph::CIRCLE_DASHED, sc5.noise_count))
                            .font(FontId::monospace(10.2))
                            .strong()
                            .color(ACCENT_SKY),
                    );
                });
            }

            // 10-Channel Annunciator Strip (aligned 5x2 grid)
            if cfg.show_annunciators {
                const KEYS: [(&str, &str); 10] = [
                    ("pwr", "PWR"),
                    ("wpn", "WPN"),
                    ("thr", "THR"),
                    ("shld", "SHL"),
                    ("cool", "COL"),
                    ("qdrv", "QDV"),
                    ("radr", "RDR"),
                    ("prox", "PRX"),
                    ("hit", "HIT"),
                    ("misl", "MSL"),
                ];
                egui::Grid::new(ui.id().with("adv_ann_grid"))
                    .num_columns(5)
                    .spacing([3.0, 2.5])
                    .show(ui, |ui| {
                        for (i, (k, lbl)) in KEYS.iter().enumerate() {
                            let st = sc5.annunciators.get(*k).map(String::as_str).unwrap_or("—");
                            let (bg, bd, fg) = match st {
                                "CRIT" => {
                                    let pulse = flash_pulse(ui, 3.0);
                                    (
                                        ACCENT_CRIMSON.gamma_multiply(0.20 + 0.42 * pulse),
                                        lerp_color(ACCENT_CRIMSON, Color32::WHITE, pulse * 0.45),
                                        Color32::WHITE,
                                    )
                                }
                                "WARN" => (
                                    ACCENT_AMBER.gamma_multiply(0.32),
                                    ACCENT_AMBER,
                                    ACCENT_AMBER_LIGHT,
                                ),
                                "NOMINAL" => (
                                    Color32::from_rgba_unmultiplied(0x0D, 0x1B, 0x2C, 155),
                                    Color32::from_rgba_unmultiplied(0x28, 0x3C, 0x5E, 165),
                                    Color32::from_rgb(0x7C, 0x93, 0xB0),
                                ),
                                _ => (
                                    Color32::from_rgba_unmultiplied(0x0A, 0x10, 0x1B, 115),
                                    Color32::from_rgba_unmultiplied(0x22, 0x30, 0x45, 130),
                                    Color32::from_rgb(0x52, 0x62, 0x7A),
                                ),
                            };
                            egui::Frame::none()
                                .fill(bg)
                                .stroke(Stroke::new(0.95_f32, bd))
                                .rounding(Rounding::same(1.5))
                                .inner_margin(egui::Margin::symmetric(4.5, 1.5))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(*lbl)
                                            .font(FontId::monospace(8.8))
                                            .strong()
                                            .color(fg),
                                    );
                                });
                            if i == 4 {
                                ui.end_row();
                            }
                        }
                    });
            }
        });

    draw_bracket_chrome(ui, frame_resp.response.rect, accent, false, is_edit_mode);
    (frame_resp.response.rect.height().ceil().max(48.0), drag_delta)
}

/// Returns `true` if the top-center heading compass ribbon should be displayed.
pub fn compass_ribbon_visible(
    panel: &ScHudPanelBox,
    is_edit_mode: bool,
) -> bool {
    let _ = is_edit_mode;
    panel.advanced_hud.show_heading_tape
}

/// Renders the sleek top-center scrolling Heading Compass Tape + Master Mode badge.
pub fn render_advanced_hud_compass_ribbon(
    ui: &mut Ui,
    ctx: &Arc<AegisRuntimeContext>,
    panel: &ScHudPanelBox,
    _is_edit_mode: bool,
) -> f32 {
    let sc5 = ctx.sc_intel.sc5_telemetry.latest_frame();
    let accent = mode_accent(&sc5, &panel.accent_hex);

    let resp = egui::Frame::none()
        .fill(BG_HOLO_WING)
        .inner_margin(egui::Margin::symmetric(10.0, 4.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().max(260.0));
            ui.spacing_mut().item_spacing.y = 2.0;

            let hdg = sc5.heading_deg.unwrap_or(0.0).rem_euclid(360.0);
            let tape_w = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(egui::vec2(tape_w, 26.0), Sense::hover());
            let p = ui.painter();
            let cx = rect.center().x;

            // Top hairline + center caret
            p.line_segment(
                [Pos2::new(rect.left(), rect.bottom() - 2.0), Pos2::new(rect.right(), rect.bottom() - 2.0)],
                Stroke::new(1.0_f32, accent.gamma_multiply(0.35)),
            );
            let caret = vec![
                Pos2::new(cx, rect.bottom() - 2.0),
                Pos2::new(cx - 4.0, rect.bottom() + 2.0),
                Pos2::new(cx + 4.0, rect.bottom() + 2.0),
            ];
            p.add(egui::Shape::convex_polygon(caret, accent, Stroke::NONE));

            // Draw ±60° scrolling compass tape
            let px_per_deg = (tape_w / 120.0).max(2.0);
            let start_deg = ((hdg - 60.0) / 15.0).floor() as i32 * 15;
            let end_deg = ((hdg + 60.0) / 15.0).ceil() as i32 * 15;
            for deg in (start_deg..=end_deg).step_by(15) {
                let delta = deg as f64 - hdg;
                let x = cx + (delta as f32) * px_per_deg;
                if x < rect.left() + 8.0 || x > rect.right() - 8.0 {
                    continue;
                }
                let d_norm = ((deg % 360) + 360) % 360;
                let is_major = d_norm % 45 == 0;
                let tick_h = if is_major { 6.5 } else { 3.5 };
                p.line_segment(
                    [Pos2::new(x, rect.bottom() - 2.0), Pos2::new(x, rect.bottom() - 2.0 - tick_h)],
                    Stroke::new(if is_major { 1.3_f32 } else { 0.9_f32 }, accent.gamma_multiply(if is_major { 0.85 } else { 0.45 })),
                );
                let lbl = match d_norm {
                    0 => "N".to_string(),
                    45 => "NE".to_string(),
                    90 => "E".to_string(),
                    135 => "SE".to_string(),
                    180 => "S".to_string(),
                    225 => "SW".to_string(),
                    270 => "W".to_string(),
                    315 => "NW".to_string(),
                    other => format!("{:03}", other),
                };
                p.text(
                    Pos2::new(x, rect.top() + 7.5),
                    Align2::CENTER_CENTER,
                    lbl,
                    FontId::monospace(if is_major { 10.5 } else { 8.8 }),
                    if is_major { TEXT_PRIMARY } else { TEXT_SECONDARY },
                );
            }

            // Mode badge + crisp digital heading readout centered over top edge
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let base_mm_col = if sc5.master_mode == "NAV" {
                        ACCENT_SKY
                    } else if sc5.master_mode == "STEALTH" {
                        Color32::from_rgb(0xA7, 0x8B, 0xFA)
                    } else {
                        accent
                    };
                    let mm_col = if sc5.master_mode_spooled {
                        lerp_color(base_mm_col, Color32::WHITE, flash_pulse(ui, 2.4))
                    } else {
                        base_mm_col
                    };
                    ui.label(
                        RichText::new(format!(
                            "[{}]{}",
                            sc5.master_mode,
                            if sc5.master_mode_spooled { "*" } else { "" }
                        ))
                        .font(FontId::monospace(10.0))
                        .strong()
                        .color(mm_col),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("HDG {:03.0}°", hdg))
                            .font(FontId::monospace(10.5))
                            .strong()
                            .color(accent),
                    );
                });
            });
        });

    resp.response.rect.height().ceil().max(26.0)
}

/// Returns `true` if the bottom-center Quantum Jump bar should be shown.
pub fn quantum_bar_visible(
    ctx: &AegisRuntimeContext,
    panel: &ScHudPanelBox,
    is_edit_mode: bool,
) -> bool {
    if !panel.advanced_hud.show_quantum {
        return false;
    }
    if is_edit_mode {
        return true;
    }
    let sc5 = ctx.sc_intel.sc5_telemetry.latest_frame();
    !matches!(sc5.quantum_state.as_str(), "OFF" | "IDLE" | "—" | "")
}

/// Renders the dedicated bottom-center Quantum Jump progress bar with destination, distance & ETA.
pub fn render_advanced_hud_quantum_bar(
    ui: &mut Ui,
    ctx: &Arc<AegisRuntimeContext>,
    panel: &ScHudPanelBox,
    is_edit_mode: bool,
    jump_total_meters: Option<f64>,
) -> f32 {
    let sc5 = ctx.sc_intel.sc5_telemetry.latest_frame();
    let st = sc5.quantum_state.as_str();
    let accent = match st {
        "TRAVELING" => ACCENT_SKY,
        "ALIGNING" => ACCENT_CYAN,
        "COOLDOWN" => ACCENT_AMBER_LIGHT,
        _ => parse_hex_color(&panel.accent_hex),
    };

    let dest = if sc5.quantum_destination.is_empty() {
        if is_edit_mode { "QUANTUM STANDBY" } else { "—" }
    } else {
        &sc5.quantum_destination
    };
    let dist = format_quantum_distance(sc5.quantum_remaining_meters.unwrap_or(0.0));
    let eta = Sc5LiveTelemetryFrame::format_duration(sc5.quantum_eta_seconds);

    let progress_pct: f64 = match st {
        "TRAVELING" => match (jump_total_meters, sc5.quantum_remaining_meters) {
            (Some(total), Some(rem)) if total > 1.0 && rem.is_finite() => {
                ((total - rem) / total * 100.0).clamp(0.0, 100.0)
            }
            _ => 0.0,
        },
        "ALIGNING" => sc5.quantum_calibration_pct.max(sc5.quantum_spool_pct).clamp(0.0, 100.0),
        "COOLDOWN" => 100.0,
        _ => if is_edit_mode { 42.0 } else { 0.0 },
    };

    let resp = egui::Frame::none()
        .fill(BG_HOLO_WING)
        .inner_margin(egui::Margin::symmetric(12.0, 7.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().max(280.0));
            ui.spacing_mut().item_spacing.y = 4.0;

            ui.horizontal(|ui| {
                let qt_col = match st {
                    "ALIGNING" => lerp_color(accent, Color32::WHITE, flash_pulse(ui, 2.2) * 0.65),
                    "COOLDOWN" => lerp_color(accent, Color32::WHITE, flash_pulse(ui, 1.2) * 0.35),
                    _ => accent,
                };
                ui.label(
                    RichText::new(format!(
                        "{} QT {}",
                        ph::COMPASS,
                        if st == "—" && is_edit_mode { "READY" } else { st }
                    ))
                    .font(FontId::monospace(10.0))
                    .strong()
                    .color(qt_col),
                );
                ui.label(
                    RichText::new(dest)
                        .font(FontId::monospace(11.5))
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("ETA {}", eta))
                            .font(FontId::monospace(10.5))
                            .strong()
                            .color(accent),
                    );
                    ui.label(
                        RichText::new(format!("{}  ·", dist))
                            .font(FontId::monospace(9.8))
                            .color(TEXT_SECONDARY),
                    );
                });
            });

            // Luminous bottom progress bar with leading pip and % readout
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let bar_w = (ui.available_width() - 42.0).max(120.0);
                let (r, _) = ui.allocate_exact_size(egui::vec2(bar_w, 8.0), Sense::hover());
                let p = ui.painter();
                p.rect_filled(r, Rounding::same(1.5), Color32::from_rgba_unmultiplied(0x1E, 0x2E, 0x4A, 175));
                let fill_w = (r.width() * (progress_pct as f32 / 100.0)).clamp(0.0, r.width());
                if fill_w > 0.5 {
                    let fr = Rect::from_min_size(r.min, egui::vec2(fill_w, r.height()));
                    p.rect_filled(fr, Rounding::same(1.5), accent);
                    let pip = Rect::from_min_size(
                        Pos2::new((fr.right() - 2.5).max(fr.left()), fr.top() - 1.0),
                        egui::vec2(2.5, r.height() + 2.0),
                    );
                    p.rect_filled(pip, Rounding::same(0.5), Color32::WHITE.gamma_multiply(0.92));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{:.0}%", progress_pct))
                            .font(FontId::monospace(10.0))
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                });
            });
        });

    // Subtle chamfered horizontal bracket accents top & bottom
    let rect = resp.response.rect;
    let p = ui.painter();
    let s = Stroke::new(1.5_f32, accent.gamma_multiply(0.85));
    let thin = Stroke::new(1.0_f32, accent.gamma_multiply(0.35));
    p.line_segment([Pos2::new(rect.left() + 8.0, rect.top() + 1.0), Pos2::new(rect.right() - 8.0, rect.top() + 1.0)], thin);
    p.line_segment([Pos2::new(rect.left() + 8.0, rect.bottom() - 1.0), Pos2::new(rect.right() - 8.0, rect.bottom() - 1.0)], s);
    p.line_segment([Pos2::new(rect.left() + 2.0, rect.bottom() - 6.0), Pos2::new(rect.left() + 8.0, rect.bottom() - 1.0)], s);
    p.line_segment([Pos2::new(rect.right() - 2.0, rect.bottom() - 6.0), Pos2::new(rect.right() - 8.0, rect.bottom() - 1.0)], s);

    rect.height().ceil().max(38.0)
}
