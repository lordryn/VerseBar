//! Obsidian Cockpit Color Palette, Windows 11 + Phosphor Vector Icon Typography,
//! and Precision Top Bar / HUD Vector UI Components (`ObsidianTheme`).

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use aegis_core::sc::rsi::{format_member_count, RsiOrgSummary};
use aegis_core::security::dpapi::CREATE_NO_WINDOW_FLAG;

use egui::{
    Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Pos2, Response,
    RichText, Rounding, Sense, Stroke, Ui, Vec2, Visuals,
};
pub use egui_phosphor::regular as ph;

pub const BG_DEEP: Color32 = Color32::from_rgb(0x06, 0x0A, 0x13);
pub const BG_TOPBAR_SOLID: Color32 = Color32::from_rgb(0x07, 0x0C, 0x17);
pub const BG_DRAWER_SOLID: Color32 = Color32::from_rgb(0x08, 0x0D, 0x19);
pub const BG_HUD_SOLID: Color32 = Color32::from_rgb(0x08, 0x0E, 0x1B);
pub const BG_SURFACE: Color32 = Color32::from_rgb(0x0B, 0x11, 0x20);
pub const BG_CARD: Color32 = Color32::from_rgb(0x0D, 0x15, 0x27);
pub const BG_INPUT: Color32 = Color32::from_rgb(0x07, 0x0C, 0x17);
pub const BG_PILL: Color32 = Color32::from_rgb(0x11, 0x1B, 0x2E);
pub const BG_PILL_HOVER: Color32 = Color32::from_rgb(0x18, 0x27, 0x42);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(0x1E, 0x2E, 0x4A);
pub const BORDER_PILL: Color32 = Color32::from_rgb(0x26, 0x38, 0x59);
pub const BORDER_CYAN: Color32 = Color32::from_rgb(0x06, 0xB6, 0xD4);

pub const ACCENT_CYAN: Color32 = Color32::from_rgb(0x22, 0xD3, 0xEE);
pub const ACCENT_SKY: Color32 = Color32::from_rgb(0x38, 0xBD, 0xF8);
pub const ACCENT_BLUE: Color32 = Color32::from_rgb(0x02, 0x84, 0xC7);
pub const ACCENT_EMERALD: Color32 = Color32::from_rgb(0x10, 0xB9, 0x81);
pub const ACCENT_EMERALD_LIGHT: Color32 = Color32::from_rgb(0x34, 0xD3, 0x99);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(0xF5, 0x9E, 0x0B);
pub const ACCENT_AMBER_LIGHT: Color32 = Color32::from_rgb(0xFC, 0xD3, 0x4D);
pub const ACCENT_CRIMSON: Color32 = Color32::from_rgb(0xF4, 0x3F, 0x5E);
pub const ACCENT_CRIMSON_LIGHT: Color32 = Color32::from_rgb(0xFD, 0xA4, 0xAF);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xF1, 0xF5, 0xF9);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0x94, 0xA3, 0xB8);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x64, 0x74, 0x8B);

pub const PILL_HEIGHT: f32 = 24.0;

/// Loads crisp Windows 11 Segoe UI Semibold / Consolas typography + embedded Phosphor Vector Icons
/// + Segoe UI Symbol fallback so ZERO `□` tofu glyphs can ever appear in any cockpit surface.
pub fn install_cockpit_fonts_and_theme(ctx: &Context) {
    let mut fonts = FontDefinitions::default();

    // 1. Primary Proportional UI Font: Windows 11 Segoe UI Semibold / Regular
    let segoe_paths = [
        r"C:\Windows\Fonts\seguisb.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
    ];
    for p in segoe_paths {
        if Path::new(p).is_file() {
            if let Ok(bytes) = fs::read(p) {
                fonts
                    .font_data
                    .insert("segoe_ui".to_owned(), FontData::from_owned(bytes));
                if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
                    fam.insert(0, "segoe_ui".to_owned());
                }
                break;
            }
        }
    }

    // 2. Primary Monospace Telemetry Font: Consolas
    let mono_path = r"C:\Windows\Fonts\consola.ttf";
    if Path::new(mono_path).is_file() {
        if let Ok(bytes) = fs::read(mono_path) {
            fonts
                .font_data
                .insert("consolas".to_owned(), FontData::from_owned(bytes));
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
                fam.insert(0, "consolas".to_owned());
            }
        }
    }

    // 3. Embedded Phosphor Vector Icons in BOTH Proportional and Monospace families
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    if let Some(mono_fam) = fonts.families.get_mut(&FontFamily::Monospace) {
        if !mono_fam.iter().any(|k| k == "phosphor") {
            mono_fam.insert(1.min(mono_fam.len()), "phosphor".to_owned());
        }
    }

    // 4. Windows Segoe UI Symbol fallback for geometric & technical symbols
    let sym_path = r"C:\Windows\Fonts\seguisym.ttf";
    if Path::new(sym_path).is_file() {
        if let Ok(bytes) = fs::read(sym_path) {
            fonts
                .font_data
                .insert("segoe_symbol".to_owned(), FontData::from_owned(bytes));
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
                fam.push("segoe_symbol".to_owned());
            }
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
                fam.push("segoe_symbol".to_owned());
            }
        }
    }

    // 5. Last-resort Segoe UI Emoji (monochrome glyf outlines) so emoji arriving from
    //    notifications, RSI orgs or user JSON never render as `□` tofu.
    let emoji_path = r"C:\Windows\Fonts\seguiemj.ttf";
    if Path::new(emoji_path).is_file() {
        if let Ok(bytes) = fs::read(emoji_path) {
            fonts
                .font_data
                .insert("segoe_emoji".to_owned(), FontData::from_owned(bytes));
            for fam_key in [FontFamily::Proportional, FontFamily::Monospace] {
                if let Some(fam) = fonts.families.get_mut(&fam_key) {
                    fam.push("segoe_emoji".to_owned());
                }
            }
        }
    }

    ctx.set_fonts(fonts);
    apply_obsidian_theme(ctx);
}
pub fn apply_obsidian_theme(ctx: &Context) {
    let mut style = (*ctx.style()).clone();
    style.spacing.button_padding = egui::vec2(9.0, 4.0);
    style.spacing.item_spacing = egui::vec2(6.0, 5.0);

    let mut vis = Visuals::dark();
    vis.panel_fill = BG_DEEP;
    vis.window_fill = BG_CARD;
    vis.extreme_bg_color = BG_INPUT;
    vis.faint_bg_color = BG_SURFACE;
    vis.override_text_color = Some(TEXT_PRIMARY);
    vis.widgets.noninteractive.bg_fill = BG_CARD;
    vis.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    vis.widgets.noninteractive.rounding = Rounding::same(6.0);
    vis.widgets.inactive.bg_fill = BG_PILL;
    vis.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_PILL);
    vis.widgets.inactive.rounding = Rounding::same(6.0);
    vis.widgets.hovered.bg_fill = BG_PILL_HOVER;
    vis.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT_CYAN);
    vis.widgets.hovered.rounding = Rounding::same(6.0);
    vis.widgets.active.bg_fill = ACCENT_BLUE;
    vis.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_SKY);
    vis.widgets.active.rounding = Rounding::same(6.0);
    vis.selection.bg_fill = Color32::from_rgba_unmultiplied(0x02, 0x84, 0xC7, 165);
    vis.selection.stroke = Stroke::new(1.0_f32, ACCENT_CYAN);

    style.visuals = vis;
    ctx.set_style(style);
}

/// Translates any legacy Unicode emoji persisted in user JSON configs (`sc_telemetry_panels.json`,
/// `verse_tools.json`, action buttons) into crisp embedded Phosphor vector glyphs.
pub fn sanitize_legacy_icons(raw: &str) -> String {
    let replacements: &[(&str, &str)] = &[
        ("🛡️", ph::SHIELD_CHECK),
        ("🛡", ph::SHIELD_CHECK),
        ("🚀", ph::ROCKET_LAUNCH),
        ("✈️", ph::AIRPLANE_IN_FLIGHT),
        ("✈", ph::AIRPLANE_IN_FLIGHT),
        ("🌀", ph::COMPASS),
        ("🫀", ph::HEARTBEAT),
        ("❤️", ph::HEART),
        ("❤", ph::HEART),
        ("⚡", ph::LIGHTNING),
        ("📈", ph::CHART_BAR),
        ("📊", ph::CHART_BAR),
        ("🐉", ph::FLAME),
        ("🛞", ph::GAUGE),
        ("💡", ph::LIGHTNING),
        ("🔒", ph::LOCK),
        ("🔓", ph::LOCK_OPEN),
        ("🌐", ph::GLOBE),
        ("🔎", ph::MAGNIFYING_GLASS),
        ("💰", ph::COINS),
        ("💳", ph::CURRENCY_CIRCLE_DOLLAR),
        ("🏛️", ph::BANK),
        ("🏛", ph::BANK),
        ("🎯", ph::TARGET),
        ("📡", ph::BROADCAST),
        ("📶", ph::BROADCAST),
        ("⚔️", ph::SWORD),
        ("⚔", ph::SWORD),
        ("🔫", ph::CROSSHAIR),
        ("🚨", ph::SIREN),
        ("⚠️", ph::WARNING),
        ("⚠", ph::WARNING),
        ("🗺️", ph::MAP_PIN),
        ("📍", ph::MAP_PIN),
        ("📜", ph::SCROLL),
        ("⏱️", ph::TIMER),
        ("⏱", ph::TIMER),
        ("⏳", ph::CLOCK_COUNTDOWN),
        ("💥", ph::FIRE),
        ("🔥", ph::FLAME),
        ("🌫️", ph::CIRCLE_DASHED),
        ("👁️", ph::EYE),
        ("👁", ph::EYE),
        ("🔔", ph::BELL),
        ("📱", ph::DEVICE_MOBILE),
        ("📤", ph::UPLOAD_SIMPLE),
        ("👻", ph::GHOST),
        ("⚙️", ph::GEAR),
        ("⚙", ph::GEAR),
        ("🖥️", ph::DESKTOP),
        ("🖥", ph::DESKTOP),
        ("📌", ph::PUSH_PIN),
        ("🔊", ph::SPEAKER_HIGH),
        ("🔇", ph::SPEAKER_SLASH),
        ("🗣️", ph::SPEAKER_HIGH),
        ("🕹️", ph::GAME_CONTROLLER),
        ("🕹", ph::GAME_CONTROLLER),
        ("🧠", ph::BRAIN),
        ("🔄", ph::ARROW_COUNTER_CLOCKWISE),
        ("↺", ph::ARROW_COUNTER_CLOCKWISE),
        ("🗑️", ph::TRASH),
        ("🗑", ph::TRASH),
        ("💀", ph::SKULL),
        ("👤", ph::USER),
        ("💠", ph::SHIELD),
        ("🧲", ph::MAGNET),
        ("🛠️", ph::WRENCH),
        ("🛠", ph::WRENCH),
        ("⌨️", ph::KEYBOARD),
        ("🧭", ph::COMPASS),
        ("⛏️", ph::HAMMER),
        ("⛏", ph::HAMMER),
        ("🛬", ph::AIRPLANE_LANDING),
        ("🪖", ph::USER_CIRCLE),
        ("💧", ph::DROP),
        ("⌚", ph::WATCH),
        ("🎒", ph::BACKPACK),
        ("🌙", ph::MOON),
        ("🧪", ph::FLASK),
        ("♻️", ph::RECYCLE),
        ("♻", ph::RECYCLE),
        ("🔨", ph::HAMMER),
        ("🔍", ph::MAGNIFYING_GLASS),
        ("🚪", ph::DOOR),
        ("🚁", ph::AIRPLANE_TAKEOFF),
        ("📦", ph::PACKAGE),
        ("🔗", ph::LINK),
        ("🔦", ph::FLASHLIGHT),
        ("🗝️", ph::KEY),
        ("🗝", ph::KEY),
        ("🪐", ph::PLANET),
        ("✅", ph::CHECK_CIRCLE),
        ("✓", ph::CHECK),
        ("✔", ph::CHECK),
        ("✕", ph::X),
        ("✖", ph::X),
        ("❌", ph::X_CIRCLE),
        ("➔", ph::ARROW_RIGHT),
        ("→", ph::ARROW_RIGHT),
        ("▸", ph::CARET_RIGHT),
        ("▶", ph::PLAY),
        ("⏸", ph::PAUSE),
        ("💵", ph::CURRENCY_CIRCLE_DOLLAR),
        ("🪦", ph::SKULL),
    ];
    let mut s: String = raw
        .chars()
        // Strip emoji presentation selectors / ZWJ / skin tones that render as tofu in egui.
        .filter(|c| !matches!(*c, '\u{FE0E}' | '\u{FE0F}' | '\u{200D}' | '\u{20E3}' | '\u{1F3FB}'..='\u{1F3FF}'))
        .collect();
    for &(from, to) in replacements {
        let from_clean: String = from.chars().filter(|c| *c != '\u{FE0F}').collect();
        if s.contains(from_clean.as_str()) {
            s = s.replace(from_clean.as_str(), to);
        }
    }
    s
}

pub fn parse_hex_color(hex: &str) -> Color32 {
    let s = hex.trim().trim_start_matches('#');
    match s.len() {
        6 => {
            let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(0x22);
            let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(0xD3);
            let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(0xEE);
            Color32::from_rgb(r, g, b)
        }
        8 => {
            let a = u8::from_str_radix(&s[0..2], 16).unwrap_or(0xFF);
            let r = u8::from_str_radix(&s[2..4], 16).unwrap_or(0x08);
            let g = u8::from_str_radix(&s[4..6], 16).unwrap_or(0x0D);
            let b = u8::from_str_radix(&s[6..8], 16).unwrap_or(0x18);
            Color32::from_rgba_unmultiplied(r, g, b, a)
        }
        _ => ACCENT_CYAN,
    }
}

/// Draws a glowing vector LED indicator dot with subtle halo ring.
pub fn paint_glowing_led(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32, lit: bool) {
    if lit {
        let halo = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 58);
        painter.circle_filled(center, radius + 2.0, halo);
        painter.circle_filled(center, radius, color);
    } else {
        painter.circle_filled(center, radius, Color32::from_rgb(0x1B, 0x26, 0x3B));
        painter.circle_stroke(
            center,
            radius,
            Stroke::new(1.0_f32, Color32::from_rgb(0x33, 0x45, 0x63)),
        );
    }
}

/// Uniform 24px stadium capsule pill for the 34px Top Bar with exact vertical centering & generous padding.
pub fn top_bar_pill(ui: &mut Ui, text: &str, fg: Color32, border: Color32) -> Response {
    top_bar_pill_custom_bg(ui, text, fg, border, BG_PILL)
}

pub fn top_bar_pill_custom_bg(
    ui: &mut Ui,
    text: &str,
    fg: Color32,
    border: Color32,
    bg_idle: Color32,
) -> Response {
    let font = FontId::proportional(11.0);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, fg);
    let pad_x = if text.chars().count() <= 2 { 8.5 } else { 10.5 };
    let desired = Vec2::new((galley.size().x + pad_x * 2.0).ceil().max(26.0), PILL_HEIGHT);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let bg = if resp.is_pointer_button_down_on() {
            ACCENT_BLUE
        } else if hovered {
            BG_PILL_HOVER
        } else {
            bg_idle
        };
        let bd = if hovered { ACCENT_CYAN } else { border };
        let painter = ui.painter();
        painter.rect_filled(rect, Rounding::same(12.0), bg);
        painter.rect_stroke(rect, Rounding::same(12.0), Stroke::new(1.0_f32, bd));

        let text_pos = Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        painter.galley(text_pos, galley, fg);
    }
    resp
}

/// Top Bar pill with a real vector glowing status LED dot on the left.
#[allow(dead_code)]
pub fn top_bar_status_dot_pill(
    ui: &mut Ui,
    dot_color: Color32,
    dot_lit: bool,
    text: &str,
    fg: Color32,
    border: Color32,
) -> Response {
    let font = FontId::proportional(11.0);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, fg);
    let dot_space = 13.0;
    let pad_x = 10.5;
    let desired = Vec2::new(
        (pad_x * 2.0 + dot_space + galley.size().x).ceil(),
        PILL_HEIGHT,
    );
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let bg = if resp.is_pointer_button_down_on() {
            ACCENT_BLUE
        } else if hovered {
            BG_PILL_HOVER
        } else {
            BG_PILL
        };
        let bd = if hovered { ACCENT_CYAN } else { border };
        let painter = ui.painter();
        painter.rect_filled(rect, Rounding::same(12.0), bg);
        painter.rect_stroke(rect, Rounding::same(12.0), Stroke::new(1.0_f32, bd));

        let dot_center = Pos2::new(rect.left() + pad_x + 3.5, rect.center().y);
        paint_glowing_led(painter, dot_center, 3.6, dot_color, dot_lit);

        let text_pos = Pos2::new(
            rect.left() + pad_x + dot_space,
            rect.center().y - galley.size().y * 0.5,
        );
        painter.galley(text_pos, galley, fg);
    }
    resp
}

/// Precision vector 5-LED PYAM Executive Hangar Top Bar pill (`[🏛 PYAM  ● ● ● ● ●  13:55]`).
pub fn top_bar_pyam_pill(
    ui: &mut Ui,
    led_colors: &[String; 5],
    countdown: &str,
    is_online: bool,
) -> Response {
    let prefix = format!("{} PYAM", ph::BANK);
    let fg = if is_online {
        ACCENT_EMERALD_LIGHT
    } else {
        TEXT_PRIMARY
    };
    let border = if is_online { ACCENT_EMERALD } else { BORDER_PILL };
    let font_lbl = FontId::proportional(11.0);
    let font_num = FontId::monospace(10.8);

    let g_pre = ui.painter().layout_no_wrap(prefix, font_lbl, fg);
    let g_num = ui
        .painter()
        .layout_no_wrap(countdown.to_owned(), font_num, fg);

    let pad_x = 10.5;
    let leds_width = 5.0 * 9.5 + 4.0;
    let desired = Vec2::new(
        (pad_x * 2.0 + g_pre.size().x + 8.0 + leds_width + 6.0 + g_num.size().x).ceil(),
        PILL_HEIGHT,
    );
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let bg = if resp.is_pointer_button_down_on() {
            ACCENT_BLUE
        } else if hovered {
            BG_PILL_HOVER
        } else {
            BG_PILL
        };
        let bd = if hovered { ACCENT_CYAN } else { border };
        let painter = ui.painter();
        painter.rect_filled(rect, Rounding::same(12.0), bg);
        painter.rect_stroke(rect, Rounding::same(12.0), Stroke::new(1.0_f32, bd));

        let mut cur_x = rect.left() + pad_x;
        painter.galley(
            Pos2::new(cur_x, rect.center().y - g_pre.size().y * 0.5),
            g_pre,
            fg,
        );
        cur_x += (ui
            .painter()
            .layout_no_wrap(format!("{} PYAM", ph::BANK), FontId::proportional(11.0), fg)
            .size()
            .x)
            + 8.0;

        for led in led_colors {
            let (col, lit) = match led.as_str() {
                "green" => (ACCENT_EMERALD, true),
                "red" => (ACCENT_CRIMSON, true),
                _ => (TEXT_MUTED, false),
            };
            paint_glowing_led(
                painter,
                Pos2::new(cur_x + 3.5, rect.center().y),
                3.3,
                col,
                lit,
            );
            cur_x += 9.5;
        }

        cur_x += 4.0;
        painter.galley(
            Pos2::new(cur_x, rect.center().y - g_num.size().y * 0.5),
            g_num,
            fg,
        );
    }
    resp
}

/// Dedicated Top Bar pill showing live Star Citizen server region times (`US | EU | AS | AU`).
pub fn top_bar_sc_timezones_pill(
    ui: &mut Ui,
    entries: &[crate::sc_server_clocks::ScServerClockEntry; 4],
    use_24h: bool,
) -> Response {
    let icon_font = FontId::proportional(11.0);
    let lbl_font = FontId::proportional(9.8);
    let num_font = FontId::monospace(10.4);

    let g_icon = ui
        .painter()
        .layout_no_wrap(ph::CLOCK.to_owned(), icon_font, ACCENT_CYAN);

    let mut segments = Vec::with_capacity(entries.len());
    let mut inner_w = g_icon.size().x + 7.0;
    for (i, e) in entries.iter().enumerate() {
        let g_lbl = ui
            .painter()
            .layout_no_wrap(e.short_code.to_owned(), lbl_font.clone(), TEXT_SECONDARY);
        let g_num = ui
            .painter()
            .layout_no_wrap(e.format_time_short(use_24h), num_font.clone(), TEXT_PRIMARY);
        if i > 0 {
            inner_w += 11.0; // separator spacing + 1px hairline
        }
        inner_w += g_lbl.size().x + 3.0 + g_num.size().x;
        segments.push((g_lbl, g_num));
    }

    let pad_x = 9.5;
    let desired = Vec2::new((pad_x * 2.0 + inner_w).ceil(), PILL_HEIGHT);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let bg = if resp.is_pointer_button_down_on() {
            ACCENT_BLUE
        } else if hovered {
            BG_PILL_HOVER
        } else {
            BG_PILL
        };
        let bd = if hovered { ACCENT_CYAN } else { BORDER_PILL };
        let painter = ui.painter();
        painter.rect_filled(rect, Rounding::same(12.0), bg);
        painter.rect_stroke(rect, Rounding::same(12.0), Stroke::new(1.0_f32, bd));

        let mut cur_x = rect.left() + pad_x;
        let icon_w = g_icon.size().x;
        painter.galley(
            Pos2::new(cur_x, rect.center().y - g_icon.size().y * 0.5),
            g_icon,
            ACCENT_CYAN,
        );
        cur_x += icon_w + 7.0;

        for (i, (g_lbl, g_num)) in segments.into_iter().enumerate() {
            if i > 0 {
                let div_x = cur_x + 5.0;
                painter.line_segment(
                    [
                        Pos2::new(div_x, rect.center().y - 5.5),
                        Pos2::new(div_x, rect.center().y + 5.5),
                    ],
                    Stroke::new(1.0_f32, BORDER_SUBTLE),
                );
                cur_x += 11.0;
            }
            let lbl_w = g_lbl.size().x;
            let lbl_h = g_lbl.size().y;
            painter.galley(
                Pos2::new(cur_x, rect.center().y - lbl_h * 0.5),
                g_lbl,
                TEXT_SECONDARY,
            );
            cur_x += lbl_w + 3.0;

            let num_w = g_num.size().x;
            let num_h = g_num.size().y;
            painter.galley(
                Pos2::new(cur_x, rect.center().y - num_h * 0.5),
                g_num,
                TEXT_PRIMARY,
            );
            cur_x += num_w;
        }
    }
    resp
}

pub fn styled_btn(ui: &mut Ui, label: &str, style: &str) -> Response {
    let clean_lbl = sanitize_legacy_icons(label);
    let (bg, border, fg) = match style {
        "PrimaryBtn" => (ACCENT_BLUE, ACCENT_SKY, Color32::WHITE),
        "EmeraldBtn" => (
            Color32::from_rgb(0x06, 0x4E, 0x3B),
            ACCENT_EMERALD,
            Color32::from_rgb(0x6E, 0xE7, 0xB7),
        ),
        "WarnBtn" => (
            Color32::from_rgb(0x3B, 0x25, 0x06),
            ACCENT_AMBER,
            ACCENT_AMBER_LIGHT,
        ),
        "DangerBtn" => (
            Color32::from_rgb(0x3B, 0x0D, 0x1C),
            ACCENT_CRIMSON,
            ACCENT_CRIMSON_LIGHT,
        ),
        _ => (
            Color32::from_rgb(0x14, 0x1E, 0x33),
            Color32::from_rgb(0x28, 0x37, 0x56),
            Color32::from_rgb(0xCB, 0xD5, 0xE1),
        ),
    };
    let btn = egui::Button::new(RichText::new(clean_lbl).size(11.5).strong().color(fg))
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .rounding(Rounding::same(6.0));
    ui.add(btn)
}

pub fn draw_card<R>(
    ui: &mut Ui,
    border_color: Color32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    egui::Frame::none()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, border_color))
        .rounding(Rounding::same(8.0))
        .inner_margin(egui::Margin::same(10.0))
        .show(ui, add_contents)
        .inner
}

pub fn draw_telemetry_bar(ui: &mut Ui, label: &str, pct: f64, fill_color: Color32) {
    let clamped = (pct / 100.0).clamp(0.0, 1.0) as f32;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{:<5}", label))
                .font(FontId::monospace(10.0))
                .color(TEXT_SECONDARY),
        );
        let desired = egui::vec2((ui.available_width() - 44.0).max(40.0), 7.0);
        let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
        ui.painter()
            .rect_filled(rect, 3.5, Color32::from_rgb(0x13, 0x1E, 0x33));
        if clamped > 0.005 {
            let mut fill_rect = rect;
            fill_rect.set_width(rect.width() * clamped);
            ui.painter().rect_filled(fill_rect, 3.5, fill_color);
        }
        ui.label(
            RichText::new(format!("{:>3.0}%", pct))
                .font(FontId::monospace(10.0))
                .strong()
                .color(Color32::WHITE),
        );
    });
}

/// Safely opens an `http://` or `https://` URL in the default desktop browser without a console flash.
pub fn open_external_url(url: &str) {
    let trimmed = url.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let _ = Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", trimmed])
            .creation_flags(CREATE_NO_WINDOW_FLAG)
            .spawn();
    }
}

/// Compact clickable chip button for inline sightings, kill logs, pilot links and RSI org badges.
pub fn compact_link_chip(
    ui: &mut Ui,
    label: &str,
    fg: Color32,
    border: Color32,
    bg: Color32,
    tooltip: &str,
) -> Response {
    let clean = sanitize_legacy_icons(label);
    let btn = egui::Button::new(RichText::new(clean).size(10.5).strong().color(fg))
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .rounding(Rounding::same(5.0))
        .min_size(Vec2::new(0.0, 17.0));
    let resp = ui
        .scope(|ui| {
            ui.spacing_mut().button_padding = Vec2::new(5.0, 1.5);
            ui.add(btn)
        })
        .inner;
    if !tooltip.is_empty() {
        resp.on_hover_text(tooltip)
    } else {
        resp
    }
}

/// Renders a clickable RSI organization chip (`[SID · N]`) that opens the RSI org page.
pub fn render_org_link_chip(ui: &mut Ui, org: &RsiOrgSummary, show_name: bool) {
    if org.redacted {
        ui.label(RichText::new("[REDACTED]").size(10.5).color(TEXT_MUTED));
        return;
    }
    let label = if show_name {
        format!("{} {} {}", ph::USERS, org.detail_label(), ph::ARROW_SQUARE_OUT)
    } else if org.members > 0 {
        format!(
            "[{} {} {}] {}",
            org.sid,
            ph::USERS,
            format_member_count(org.members),
            ph::ARROW_SQUARE_OUT
        )
    } else {
        format!("[{}] {}", org.sid, ph::ARROW_SQUARE_OUT)
    };
    let mut tip_parts = Vec::new();
    if !org.name.is_empty() && !org.name.eq_ignore_ascii_case(&org.sid) {
        tip_parts.push(format!("[{}] {}", org.sid, org.name));
    } else if !org.sid.is_empty() {
        tip_parts.push(format!("[{}]", org.sid));
    }
    if !org.rank.is_empty() {
        tip_parts.push(format!("Rank: {}", org.rank));
    }
    if org.members > 0 {
        tip_parts.push(format!("{} members", format_member_count(org.members)));
    }
    if let Some(url) = org.effective_url() {
        tip_parts.push(format!("Open {}", url));
        let tip = tip_parts.join(" · ");
        if compact_link_chip(
            ui,
            &label,
            ACCENT_SKY,
            BORDER_PILL,
            Color32::from_rgb(0x0B, 0x18, 0x2D),
            &tip,
        )
        .clicked()
        {
            open_external_url(&url);
        }
    } else {
        ui.label(RichText::new(org.compact_chip_label()).size(10.5).color(TEXT_SECONDARY));
    }
}
