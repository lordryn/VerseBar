#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! VerseBar (Rust Edition) — Star Citizen Cockpit Top Bar, Slide-Down Drawer,
//! Translucent Auto-Sized Click-Through Floating HUD, Tactical Command Palette & System Tray.

mod advanced_hud;
mod command_palette;
mod drawer_tabs;
mod hud_renderer;
mod sc_server_clocks;
mod theme;
mod tray;
mod webview_child;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aegis_core::input::win32::{
    configure_translucent_overlay_hwnd, force_activate_window, foreground_window_is_own_process,
    get_physical_monitors, is_translucent_overlay_configured,
    is_valid_hwnd, nudge_all_windowed_apps_below_bar, register_or_update_top_appbar,
    restore_external_foreground_window, unregister_top_appbar, PhysicalMonitorInfo, WinRect,
};
use aegis_core::runtime::AegisRuntimeContext;
use aegis_core::sc::intel_hub::ScUiEvent;
use aegis_core::security::auth_store::AuthStore;
use aegis_core::security::dpapi::local_app_data_dir;
use chrono::{Local, Utc};
use command_palette::{CommandPaletteState, DrawerTab, PaletteUiCommand};
use drawer_tabs::SharedTabsUiState;
use egui::{
    Align, Color32, FontId, Layout, Pos2, Rect, RichText, Rounding, Sense, Stroke, UiBuilder,
    Vec2, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use theme::*;
use tray::{AegisSystemTray, TrayAction};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

const BAR_DIP_HEIGHT: f32 = 34.0;
const TOPBAR_GLASS_ALPHA: u8 = 198; // ~77.6% translucent dark obsidian cockpit glass
const TOPBAR_GHOST_ALPHA: u8 = 132; // ~51.8% sheer glass when Ghost click-through is enabled

fn app_prefs_path() -> PathBuf {
    local_app_data_dir().join("VerseBar").join("app_prefs.json")
}

fn load_reserve_screen_space_pref() -> bool {
    let Ok(raw) = std::fs::read_to_string(app_prefs_path()) else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(&raw)
        .ok()
        .and_then(|v| v.get("reserve_screen_space").and_then(|b| b.as_bool()))
        .unwrap_or(false)
}

fn save_reserve_screen_space_pref(val: bool) {
    let path = app_prefs_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let json = serde_json::json!({ "reserve_screen_space": val });
    let _ = std::fs::write(path, serde_json::to_string_pretty(&json).unwrap_or_default());
}

fn fallback_primary_monitor() -> PhysicalMonitorInfo {
    let (w, h) = unsafe {
        let cx = GetSystemMetrics(SM_CXSCREEN);
        let cy = GetSystemMetrics(SM_CYSCREEN);
        (cx.max(640), cy.max(480))
    };
    PhysicalMonitorInfo {
        index: 0,
        device: "DISPLAY1".to_string(),
        left: 0,
        top: 0,
        width: w,
        height: h,
        work_rect: WinRect::new(0, 0, w, h),
        is_primary: true,
        dpi_x: 96,
        dpi_y: 96,
    }
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let log_path = AuthStore::get_auth_dir().join("versebar_crash.log");
        if let Some(p) = log_path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let entry = format!("[{}] [PANIC] {}\n\n", Local::now().to_rfc3339(), info);
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, entry.as_bytes()));
    }));

    let args: Vec<String> = std::env::args().skip(1).collect();
    let start_in_tray_mode = args.iter().any(|a| a.eq_ignore_ascii_case("--tray"));

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("versebar-tokio")
        .build()
        .expect("Failed to start Tokio runtime");

    let ctx = rt.block_on(async {
        let c = AegisRuntimeContext::new();
        c.start_background_services();
        c
    });

    let monitors = get_physical_monitors();
    let mon0 = monitors
        .first()
        .cloned()
        .unwrap_or_else(fallback_primary_monitor);
    let scale = (mon0.dpi_x as f32 / 96.0).max(1.0);
    let logical_w = (mon0.width as f32) / scale;
    let logical_x = (mon0.left as f32) / scale;
    let logical_y = (mon0.top as f32) / scale;

    let native_options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("VerseBar Cockpit Top Bar")
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_position(Pos2::new(logical_x, logical_y))
            .with_inner_size(Vec2::new(logical_w, BAR_DIP_HEIGHT)),
        ..Default::default()
    };

    let ctx_for_app = Arc::clone(&ctx);
    let rt_handle = rt.handle().clone();

    let _ = eframe::run_native(
        "VerseBar Cockpit Top Bar",
        native_options,
        Box::new(move |cc| {
            install_cockpit_fonts_and_theme(&cc.egui_ctx);
            Ok(Box::new(AegisCockpitApp::new(
                cc,
                ctx_for_app,
                rt_handle,
                !start_in_tray_mode,
            )))
        }),
    );

    ctx.shutdown();
}

/// Cached Win32 layered/DWM overlay state per secondary viewport window title:
/// `(hwnd, alpha_u8, click_through, no_activate, round_corners)`
type OverlayStyleCache = HashMap<String, (isize, u8, bool, bool, bool)>;

struct AegisCockpitApp {
    ctx: Arc<AegisRuntimeContext>,
    rt: tokio::runtime::Handle,
    tray: AegisSystemTray,
    sc_events_rx: tokio::sync::broadcast::Receiver<ScUiEvent>,

    monitor_index: usize,
    root_hwnd: isize,
    root_applied_style: Option<(u8, bool)>,
    appbar_registered: bool,
    reserve_screen_space: Arc<AtomicBool>,
    ghost_click_through: bool,
    last_nudge_check: Instant,

    overlay_hwnd_cache: OverlayStyleCache,
    hud_box_heights: HashMap<String, f32>,
    qt_jump_total_meters: Option<f64>,
    qt_jump_dest: String,
    palette_height: f32,

    sc_tz_use_24h: bool,

    drawer_open: bool,
    drawer_tab: DrawerTab,
    drawer_wide: bool,
    drawer_pinned: bool,
    drawer_hwnd: Arc<std::sync::Mutex<isize>>,
    drawer_geom_sent: Option<(f32, f32, f32, f32)>,
    drawer_activated: bool,
    drawer_opened_at: Instant,
    drawer_unfocused_since: Option<Instant>,
    drawer_had_focus: bool,
    palette_activated: bool,

    hud_edit_mode: bool,
    new_pilot_chip_input: String,
    reset_hud_confirm: bool,

    palette_open: bool,
    palette_state: CommandPaletteState,
    control_center_open: bool,

    hud_toast: Option<(String, String, Instant)>,

    tabs_ui: SharedTabsUiState,
}

impl AegisCockpitApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        ctx: Arc<AegisRuntimeContext>,
        rt: tokio::runtime::Handle,
        open_control_center_on_boot: bool,
    ) -> Self {
        let root_hwnd = extract_win32_hwnd(cc);
        let sc_cfg = ctx.sc_intel.get_settings();
        if root_hwnd != 0 {
            configure_translucent_overlay_hwnd(
                root_hwnd,
                TOPBAR_GLASS_ALPHA,
                false,
                true,
                true,
                false,
            );
        }

        let reserve_screen_space = Arc::new(AtomicBool::new(load_reserve_screen_space_pref()));
        let egui_ctx = cc.egui_ctx.clone();
        let tray = AegisSystemTray::spawn(
            sc_cfg.voice_cues.enabled,
            reserve_screen_space.load(Ordering::Relaxed),
            move || egui_ctx.request_repaint(),
        );

        let sc_events_rx = ctx.sc_intel.subscribe_events();
        let mut tabs_ui = SharedTabsUiState::new(&ctx, Arc::clone(&reserve_screen_space));
        tabs_ui.on_reserve_screen_space_changed = Some(Box::new(|val| {
            save_reserve_screen_space_pref(val);
        }));

        Self {
            ctx,
            rt,
            tray,
            sc_events_rx,
            monitor_index: 0,
            root_hwnd,
            root_applied_style: None,
            appbar_registered: false,
            reserve_screen_space,
            ghost_click_through: false,
            last_nudge_check: Instant::now() - Duration::from_secs(10),
            overlay_hwnd_cache: HashMap::new(),
            hud_box_heights: HashMap::new(),
            qt_jump_total_meters: None,
            qt_jump_dest: String::new(),
            palette_height: 112.0,
            sc_tz_use_24h: true,
            drawer_open: false,
            drawer_tab: DrawerTab::TelemetryPanels,
            drawer_wide: sc_cfg.drawer_wide_mfd,
            drawer_pinned: sc_cfg.drawer_pinned,
            drawer_hwnd: Arc::new(std::sync::Mutex::new(0)),
            drawer_geom_sent: None,
            drawer_activated: false,
            drawer_opened_at: Instant::now(),
            drawer_unfocused_since: None,
            drawer_had_focus: false,
            palette_activated: false,
            hud_edit_mode: false,
            new_pilot_chip_input: String::new(),
            reset_hud_confirm: false,
            palette_open: false,
            palette_state: CommandPaletteState::default(),
            control_center_open: open_control_center_on_boot,
            hud_toast: None,
            tabs_ui,
        }
    }

    fn sync_root_topbar_glass(&mut self) {
        if self.root_hwnd == 0 {
            return;
        }
        let target_alpha = if self.ghost_click_through {
            TOPBAR_GHOST_ALPHA
        } else {
            TOPBAR_GLASS_ALPHA
        };
        let target = (target_alpha, self.ghost_click_through);
        if self.root_applied_style != Some(target)
            || !is_translucent_overlay_configured(
                self.root_hwnd,
                target_alpha,
                self.ghost_click_through,
            )
        {
            configure_translucent_overlay_hwnd(
                self.root_hwnd,
                target_alpha,
                self.ghost_click_through,
                true,
                true,
                false,
            );
            self.root_applied_style = Some(target);
        }
    }

    fn sync_secondary_viewport_glass(
        &mut self,
        title: &str,
        alpha: u8,
        click_through: bool,
        no_activate: bool,
        round_corners: bool,
    ) -> isize {
        if let Some(&(hwnd, a, ct, na, rc)) = self.overlay_hwnd_cache.get(title) {
            if is_valid_hwnd(hwnd) {
                if a != alpha
                    || ct != click_through
                    || na != no_activate
                    || rc != round_corners
                    || !is_translucent_overlay_configured(hwnd, alpha, click_through)
                {
                    configure_translucent_overlay_hwnd(
                        hwnd,
                        alpha,
                        click_through,
                        no_activate,
                        true,
                        round_corners,
                    );
                    self.overlay_hwnd_cache.insert(
                        title.to_owned(),
                        (hwnd, alpha, click_through, no_activate, round_corners),
                    );
                }
                return hwnd;
            }
        }

        let hwnd = find_own_window_by_title(title);
        if hwnd != 0 {
            configure_translucent_overlay_hwnd(
                hwnd,
                alpha,
                click_through,
                no_activate,
                true,
                round_corners,
            );
            self.overlay_hwnd_cache.insert(
                title.to_owned(),
                (hwnd, alpha, click_through, no_activate, round_corners),
            );
        }
        hwnd
    }

    fn current_monitor(&self) -> PhysicalMonitorInfo {
        let mons = get_physical_monitors();
        mons.get(self.monitor_index)
            .cloned()
            .or_else(|| mons.into_iter().next())
            .unwrap_or_else(fallback_primary_monitor)
    }

    fn open_drawer_to(&mut self, tab: DrawerTab, auto_widen: bool) {
        self.drawer_tab = tab;
        if auto_widen {
            self.drawer_wide = true;
        }
        self.drawer_open = true;
    }

    fn close_drawer(&mut self) {
        self.close_drawer_ex(true);
    }

    fn close_drawer_ex(&mut self, restore_prev_foreground: bool) {
        self.drawer_open = false;
        self.drawer_geom_sent = None;
        self.drawer_activated = false;
        self.drawer_unfocused_since = None;
        self.drawer_had_focus = false;
        if let Ok(mut g) = self.drawer_hwnd.lock() {
            *g = 0;
        }
        self.overlay_hwnd_cache.remove("VerseBar Tactical Drawer");
        self.tabs_ui.webview_host.hide_or_suspend(true);
        if restore_prev_foreground {
            restore_external_foreground_window();
        }
    }

    fn sync_appbar_and_window_nudging(&mut self, mon: &PhysicalMonitorInfo) {
        if self.root_hwnd == 0 {
            return;
        }
        let scale = (mon.dpi_x as f32 / 96.0).max(1.0);
        let phys_bar_h = ((BAR_DIP_HEIGHT * scale).round() as i32).max(24);
        let mon_rect = WinRect::new(mon.left, mon.top, mon.left + mon.width, mon.top + mon.height);

        // Opt-in toggle (defaults to `false` for safer first-launch behavior on multi-monitor / multi-DPI setups).
        if self.reserve_screen_space.load(Ordering::Relaxed) && !self.ghost_click_through {
            if !self.appbar_registered {
                register_or_update_top_appbar(self.root_hwnd, mon_rect, phys_bar_h, true);
                self.appbar_registered = true;
            }
            if self.last_nudge_check.elapsed() >= Duration::from_millis(1800) {
                self.last_nudge_check = Instant::now();
                let bar_rect =
                    WinRect::new(mon.left, mon.top, mon.left + mon.width, mon.top + phys_bar_h);
                nudge_all_windowed_apps_below_bar(bar_rect, mon_rect, mon.work_rect);
            }
        } else if self.appbar_registered {
            unregister_top_appbar(self.root_hwnd);
            self.appbar_registered = false;
        }
    }

    fn process_events_and_tray(&mut self, egui_ctx: &egui::Context) {
        while let Ok(ev) = self.sc_events_rx.try_recv() {
            match ev {
                ScUiEvent::ToggleDrawerHotkey => {
                    if self.drawer_open {
                        self.close_drawer();
                    } else {
                        self.drawer_open = true;
                    }
                }
                ScUiEvent::CommandPaletteHotkey => {
                    self.palette_open = !self.palette_open;
                    if self.palette_open {
                        self.palette_activated = false;
                        self.palette_state.request_focus = true;
                    } else {
                        self.palette_activated = false;
                        self.overlay_hwnd_cache.remove("VerseBar Command Palette");
                        restore_external_foreground_window();
                    }
                }
                ScUiEvent::HudToast {
                    level,
                    text,
                    duration_ms,
                } => {
                    self.hud_toast = Some((
                        level,
                        sanitize_legacy_icons(&text),
                        Instant::now() + Duration::from_millis(duration_ms.max(900)),
                    ));
                }
                ScUiEvent::KillRecorded(_) | ScUiEvent::StateUpdated => {}
            }
        }

        for act in self.tray.drain_actions() {
            match act {
                TrayAction::OpenControlCenter => self.control_center_open = true,
                TrayAction::ToggleHudEdit => self.hud_edit_mode = !self.hud_edit_mode,
                TrayAction::OpenTelemetryPanels => {
                    self.open_drawer_to(DrawerTab::TelemetryPanels, false)
                }
                TrayAction::ToggleDrawer => {
                    if self.drawer_open {
                        self.close_drawer();
                    } else {
                        self.drawer_open = true;
                    }
                }
                TrayAction::OpenCommandPalette => {
                    self.palette_open = true;
                    self.palette_state.request_focus = true;
                }
                TrayAction::OpenVerseMfd => self.open_drawer_to(DrawerTab::VerseMfd, true),
                TrayAction::OpenPyamAndTimers => {
                    self.open_drawer_to(DrawerTab::PyamAndTimers, false)
                }
                TrayAction::OpenSettings => self.open_drawer_to(DrawerTab::Settings, false),
                TrayAction::ToggleVoiceWarnings => {
                    let next = !self.ctx.sc_intel.get_settings().voice_cues.enabled;
                    self.ctx.sc_intel.set_voice_cues_enabled(next);
                }
                TrayAction::ToggleDockTopBar => {
                    let next = !self.reserve_screen_space.load(Ordering::Relaxed);
                    self.reserve_screen_space.store(next, Ordering::Relaxed);
                    save_reserve_screen_space_pref(next);
                }
                TrayAction::DisableGhostClickThrough => {
                    self.ghost_click_through = false;
                    self.sync_root_topbar_glass();
                }
                TrayAction::Quit => {
                    if self.appbar_registered {
                        unregister_top_appbar(self.root_hwnd);
                    }
                    egui_ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }

        let sc_cfg = self.ctx.sc_intel.get_settings();
        self.tray.sync_checkmarks(
            sc_cfg.voice_cues.enabled,
            self.reserve_screen_space.load(Ordering::Relaxed),
        );
    }

    // =========================================================================
    // 3-ZONE PRECISION 34px COCKPIT TOP BAR (Datetime Pill Mathematically Centered!)
    // =========================================================================
    fn render_top_bar(&mut self, egui_ctx: &egui::Context, mon: &PhysicalMonitorInfo) {
        self.sync_root_topbar_glass();

        let scale = (mon.dpi_x as f32 / 96.0).max(1.0);
        let mon_x = (mon.left as f32) / scale;
        let mon_y = (mon.top as f32) / scale;
        let mon_w = (mon.width as f32) / scale;

        egui_ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(mon_x, mon_y)));
        egui_ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(mon_w, BAR_DIP_HEIGHT)));

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BG_TOPBAR_SOLID)
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(egui_ctx, |ui| {
                let full_rect = ui.max_rect();
                let cy = full_rect.center().y;

                // Top subtle glass edge highlight + crisp bottom cyan hairline border
                ui.painter().line_segment(
                    [
                        Pos2::new(full_rect.left(), full_rect.top() + 0.5),
                        Pos2::new(full_rect.right(), full_rect.top() + 0.5),
                    ],
                    Stroke::new(
                        1.0_f32,
                        Color32::from_rgba_unmultiplied(0x38, 0xBD, 0xF8, 28),
                    ),
                );
                ui.painter().line_segment(
                    [
                        Pos2::new(full_rect.left(), full_rect.bottom() - 0.6),
                        Pos2::new(full_rect.right(), full_rect.bottom() - 0.6),
                    ],
                    Stroke::new(1.2_f32, BORDER_CYAN),
                );

                // -------------------------------------------------------------
                // ZONE 2 (FIRST): TRUE SCREEN-CENTERED DATETIME & SUMMARY PILL
                // Anchored directly to `full_rect.center().x == mon_w * 0.5`!
                // -------------------------------------------------------------
                let kd = self.ctx.sc_intel.tailer.compute_session_kd();
                let seen_hi = self.ctx.sc_intel.latest_seen().total_high_confidence_count;
                let clock_str = Local::now().format("%a %b %d  %H:%M");
                let center_txt = format!(
                    "{} {}   ·   {} {}K/{}D   ·   {} {}",
                    ph::CLOCK,
                    clock_str,
                    ph::SWORD,
                    kd.kills_total,
                    kd.deaths,
                    ph::EYE,
                    seen_hi,
                );

                let center_galley = ui.painter().layout_no_wrap(
                    center_txt,
                    FontId::proportional(11.0),
                    TEXT_PRIMARY,
                );
                let center_w = (center_galley.size().x + 24.0).ceil();
                let center_rect = Rect::from_center_size(
                    Pos2::new(full_rect.center().x, cy),
                    Vec2::new(center_w, PILL_HEIGHT),
                );
                let center_resp =
                    ui.interact(center_rect, egui::Id::new("aegis_center_dt_pill"), Sense::click());
                {
                    let hov = center_resp.hovered();
                    let bg = if hov {
                        BG_PILL_HOVER
                    } else {
                        Color32::from_rgb(0x0E, 0x18, 0x2B)
                    };
                    let bd = if hov { ACCENT_CYAN } else { BORDER_CYAN };
                    ui.painter()
                        .rect_filled(center_rect, Rounding::same(12.0), bg);
                    ui.painter().rect_stroke(
                        center_rect,
                        Rounding::same(12.0),
                        Stroke::new(1.0_f32, bd),
                    );
                    ui.painter().galley(
                        Pos2::new(
                            center_rect.center().x - center_galley.size().x * 0.5,
                            center_rect.center().y - center_galley.size().y * 0.5,
                        ),
                        center_galley,
                        TEXT_PRIMARY,
                    );
                }
                if center_resp
                    .on_hover_text("Toggle Slide-Down Tactical Drawer (Alt+Space)")
                    .clicked()
                {
                    if self.drawer_open {
                        self.close_drawer();
                    } else {
                        self.open_drawer_to(DrawerTab::TelemetryPanels, false);
                    }
                }

                // Optional Active Timer Pill immediately to the right of the centered Datetime pill
                // (Datetime pill itself stays pinned dead-center on the screen!)
                let mut center_right_edge = center_rect.right();
                let timers = self.ctx.timers.get_timers(false);
                if let Some(first_t) = timers.first() {
                    let extra = if timers.len() > 1 {
                        format!(" (+{})", timers.len() - 1)
                    } else {
                        String::new()
                    };
                    let t_txt = format!(
                        "{} {}: {}{}",
                        ph::TIMER,
                        first_t.label,
                        first_t.remaining_text(),
                        extra
                    );
                    let tg = ui.painter().layout_no_wrap(
                        t_txt,
                        FontId::proportional(11.0),
                        ACCENT_CYAN,
                    );
                    let tw = (tg.size().x + 20.0).ceil();
                    let t_rect = Rect::from_min_size(
                        Pos2::new(center_rect.right() + 6.0, cy - PILL_HEIGHT * 0.5),
                        Vec2::new(tw, PILL_HEIGHT),
                    );
                    center_right_edge = t_rect.right();
                    let t_resp =
                        ui.interact(t_rect, egui::Id::new("aegis_active_timer_pill"), Sense::click());
                    let hov = t_resp.hovered();
                    ui.painter().rect_filled(
                        t_rect,
                        Rounding::same(12.0),
                        if hov { BG_PILL_HOVER } else { BG_PILL },
                    );
                    ui.painter().rect_stroke(
                        t_rect,
                        Rounding::same(12.0),
                        Stroke::new(1.0_f32, ACCENT_CYAN),
                    );
                    ui.painter().galley(
                        Pos2::new(
                            t_rect.center().x - tg.size().x * 0.5,
                            t_rect.center().y - tg.size().y * 0.5,
                        ),
                        tg,
                        ACCENT_CYAN,
                    );
                    if t_resp.clicked() {
                        self.open_drawer_to(DrawerTab::PyamAndTimers, false);
                    }
                }

                // -------------------------------------------------------------
                // ZONE 1: LEFT TELEMETRY STRIP (Vertically Centered in 0..34px)
                // -------------------------------------------------------------
                let left_rect = Rect::from_min_max(
                    Pos2::new(full_rect.left() + 10.0, full_rect.top()),
                    Pos2::new((center_rect.left() - 10.0).max(full_rect.left() + 40.0), full_rect.bottom()),
                );
                let mut left_ui = ui.new_child(
                    UiBuilder::new()
                        .max_rect(left_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                left_ui.set_clip_rect(left_rect);
                left_ui.spacing_mut().item_spacing.x = 5.0;

                // 1. Brand Trigger Pill
                let brand_resp = top_bar_pill_custom_bg(
                    &mut left_ui,
                    &format!("{} AEGIS", ph::SHIELD_CHECK),
                    ACCENT_CYAN,
                    BORDER_CYAN,
                    Color32::from_rgb(0x0B, 0x1A, 0x2E),
                )
                .on_hover_text("Left-click: Command Palette (Ctrl+Shift+Space)  ·  Right-click: Cycle Monitor");
                if brand_resp.clicked() {
                    self.palette_open = !self.palette_open;
                    if self.palette_open {
                        self.palette_activated = false;
                        self.palette_state.request_focus = true;
                    } else {
                        self.palette_activated = false;
                        self.overlay_hwnd_cache.remove("VerseBar Command Palette");
                        restore_external_foreground_window();
                    }
                }
                if brand_resp.secondary_clicked() {
                    let count = get_physical_monitors().len().max(1);
                    if self.appbar_registered {
                        unregister_top_appbar(self.root_hwnd);
                        self.appbar_registered = false;
                    }
                    self.monitor_index = (self.monitor_index + 1) % count;
                }

                // 2. SC Flight Pill
                let tel = self.ctx.sc_intel.latest_telemetry();
                let sc_txt = if !tel.pilot_handle.is_empty() || !tel.ship_name.is_empty() {
                    let short_ship: String = tel.ship_name.chars().take(19).collect();
                    format!("{} {} · {}", ph::ROCKET_LAUNCH, tel.pilot_handle, short_ship)
                } else {
                    format!("{} SC Standby", ph::ROCKET_LAUNCH)
                };
                if top_bar_pill(&mut left_ui, &sc_txt, ACCENT_CYAN, BORDER_CYAN)
                    .on_hover_text("Star Citizen Combat Feed, Seen Contacts & BOLO Watchlist")
                    .clicked()
                {
                    self.open_drawer_to(DrawerTab::ScIntel, false);
                }

                // 4. SC 5.0 Telemetry Panels Pill
                let sc5 = self.ctx.sc_intel.sc5_telemetry.latest_frame();
                let (pan_txt, pan_fg) = if sc5.is_connected {
                    (
                        format!(
                            "{} {} · SH {:.0}% · Srv {:.0}",
                            ph::BROADCAST,
                            sc5.master_mode,
                            sc5.shield_overall_pct.unwrap_or(0.0),
                            sc5.server_fps.unwrap_or(0.0)
                        ),
                        ACCENT_EMERALD_LIGHT,
                    )
                } else {
                    (format!("{} Panels", ph::BROADCAST), ACCENT_CYAN)
                };
                if top_bar_pill(&mut left_ui, &pan_txt, pan_fg, BORDER_CYAN)
                    .on_hover_text("Star Citizen 5.0 Live gRPC MFD Panels & Action Pad (:2942)")
                    .clicked()
                {
                    self.open_drawer_to(DrawerTab::TelemetryPanels, false);
                }

                // 4. PYAM 5-LED Vector Pill
                let sc_cfg = self.ctx.sc_intel.get_settings();
                if sc_cfg.show_pyam_topbar {
                    let pyam_opt = self
                        .ctx
                        .exec_hangar
                        .lock()
                        .ok()
                        .map(|eh| eh.compute_snapshot());
                    if let Some(pyam) = pyam_opt {
                        if top_bar_pyam_pill(
                            &mut left_ui,
                            &pyam.led_colors,
                            &pyam.countdown_text,
                            pyam.is_online,
                        )
                        .on_hover_text("PYAM Executive Hangar Live 5-LED Power Cycle")
                        .clicked()
                        {
                            self.open_drawer_to(DrawerTab::PyamAndTimers, false);
                        }
                    }
                }

                // -------------------------------------------------------------
                // ZONE 3: RIGHT CONTROLS STRIP (Vertically Centered in 0..34px)
                // -------------------------------------------------------------
                let right_rect = Rect::from_min_max(
                    Pos2::new(
                        (center_right_edge + 10.0).min(full_rect.right() - 40.0),
                        full_rect.top(),
                    ),
                    Pos2::new(full_rect.right() - 10.0, full_rect.bottom()),
                );
                let mut right_ui = ui.new_child(
                    UiBuilder::new()
                        .max_rect(right_rect)
                        .layout(Layout::right_to_left(Align::Center)),
                );
                right_ui.set_clip_rect(right_rect);
                right_ui.spacing_mut().item_spacing.x = 4.5;

                let chev = if self.drawer_open {
                    ph::CARET_UP
                } else {
                    ph::CARET_DOWN
                };
                if top_bar_pill(&mut right_ui, chev, ACCENT_CYAN, BORDER_CYAN)
                    .on_hover_text("Slide Tactical Drawer Open / Closed (Alt+Space)")
                    .clicked()
                {
                    if self.drawer_open {
                        self.close_drawer();
                    } else {
                        self.drawer_open = true;
                    }
                }

                if top_bar_pill(
                    &mut right_ui,
                    &format!("{} HQ", ph::DESKTOP),
                    TEXT_PRIMARY,
                    BORDER_PILL,
                )
                .on_hover_text("Open Full Desktop Control Center Window")
                .clicked()
                {
                    self.control_center_open = true;
                }

                if top_bar_pill(&mut right_ui, ph::GEAR, TEXT_SECONDARY, BORDER_PILL)
                    .on_hover_text("Keybinds, HOSAS Chords, Betty Voice & Updates")
                    .clicked()
                {
                    self.open_drawer_to(DrawerTab::Settings, false);
                }

                let ghost_fg = if self.ghost_click_through {
                    ACCENT_CYAN
                } else {
                    TEXT_SECONDARY
                };
                if top_bar_pill(&mut right_ui, ph::GHOST, ghost_fg, BORDER_PILL)
                    .on_hover_text("Toggle Ghost Click-Through Mode (restore from System Tray)")
                    .clicked()
                {
                    self.ghost_click_through = !self.ghost_click_through;
                    self.sync_root_topbar_glass();
                }

                let (edit_lbl, edit_fg, edit_bd) = if self.hud_edit_mode {
                    (
                        format!("{} Lock HUD", ph::LOCK),
                        ACCENT_AMBER_LIGHT,
                        ACCENT_AMBER,
                    )
                } else {
                    (
                        format!("{} Edit HUD", ph::ARROWS_OUT_CARDINAL),
                        ACCENT_CYAN,
                        BORDER_PILL,
                    )
                };
                if top_bar_pill(&mut right_ui, &edit_lbl, edit_fg, edit_bd)
                    .on_hover_text("Unlock floating HUD cards to drag, resize, stack & adjust glass opacity")
                    .clicked()
                {
                    self.hud_edit_mode = !self.hud_edit_mode;
                    if self.hud_edit_mode && !sc_cfg.hud_visible {
                        self.ctx.sc_intel.update_settings(|s| s.hud_visible = true);
                    }
                }

                let (hud_lbl, hud_fg) = if sc_cfg.hud_visible {
                    (format!("{} HUD ON", ph::TARGET), ACCENT_EMERALD_LIGHT)
                } else {
                    (format!("{} HUD OFF", ph::TARGET), TEXT_SECONDARY)
                };
                if top_bar_pill(&mut right_ui, &hud_lbl, hud_fg, BORDER_PILL)
                    .on_hover_text("Toggle Click-Through In-Game Floating HUD")
                    .clicked()
                {
                    let next = !sc_cfg.hud_visible;
                    if !next {
                        self.hud_edit_mode = false;
                    }
                    self.ctx.sc_intel.update_settings(|s| s.hud_visible = next);
                }

                let (betty_lbl, betty_fg) = if sc_cfg.voice_cues.enabled {
                    (format!("{} Betty", ph::SPEAKER_HIGH), ACCENT_EMERALD_LIGHT)
                } else {
                    (format!("{} Betty", ph::SPEAKER_SLASH), ACCENT_CRIMSON_LIGHT)
                };
                let betty_resp = top_bar_pill(&mut right_ui, &betty_lbl, betty_fg, BORDER_PILL)
                    .on_hover_text("Left-click: Toggle Cockpit Voice Warnings  ·  Right-click: Voice Settings");
                if betty_resp.clicked() {
                    self.ctx
                        .sc_intel
                        .set_voice_cues_enabled(!sc_cfg.voice_cues.enabled);
                }
                if betty_resp.secondary_clicked() {
                    self.open_drawer_to(DrawerTab::Settings, false);
                }

                if top_bar_pill(
                    &mut right_ui,
                    &format!("{} UEX", ph::COINS),
                    ACCENT_EMERALD_LIGHT,
                    BORDER_PILL,
                )
                .on_hover_text("Native UEX 2.0 Commodity & Ship Showroom Terminal")
                .clicked()
                {
                    self.open_drawer_to(DrawerTab::UexNative, false);
                }

                if top_bar_pill(
                    &mut right_ui,
                    &format!("{} Verse MFD", ph::GLOBE),
                    ACCENT_CYAN,
                    BORDER_CYAN,
                )
                .on_hover_text("Slide open Star Citizen Verse MFD Web Tools (Erkul, SCMDB, CStone, UEX)")
                .clicked()
                {
                    self.open_drawer_to(DrawerTab::VerseMfd, true);
                }

                let sc_clocks = sc_server_clocks::compute_all(Utc::now());
                if top_bar_sc_timezones_pill(&mut right_ui, &sc_clocks, self.sc_tz_use_24h)
                    .on_hover_text(sc_server_clocks::format_tooltip(&sc_clocks, self.sc_tz_use_24h))
                    .clicked()
                {
                    self.sc_tz_use_24h = !self.sc_tz_use_24h;
                    sc_server_clocks::set_use_24h(self.sc_tz_use_24h);
                }
            });
    }

    // =========================================================================
    // TRANSLUCENT SLIDE-DOWN TACTICAL DRAWER
    // =========================================================================
    fn render_slide_drawer_viewport(&mut self, egui_ctx: &egui::Context, mon: &PhysicalMonitorInfo) {
        if !self.drawer_open {
            return;
        }
        let sc_cfg = self.ctx.sc_intel.get_settings();
        let drawer_alpha = (sc_cfg.drawer_opacity.clamp(0.50, 1.0) * 244.0).round() as u8;

        let scale = (mon.dpi_x as f32 / 96.0).max(1.0);
        let mon_x = (mon.left as f32) / scale;
        let mon_y = (mon.top as f32) / scale;
        let mon_w = (mon.width as f32) / scale;
        let mon_h = (mon.height as f32) / scale;

        let drw_w = if self.drawer_wide { 1180.0f32 } else { 620.0f32 }.min(mon_w - 24.0);
        let drw_h = if self.drawer_wide { 700.0f32 } else { 560.0f32 }.min(mon_h - 54.0);
        let drw_x = mon_x + (mon_w - drw_w) * 0.5;
        let drw_y = mon_y + BAR_DIP_HEIGHT + 2.0;

        let title = "VerseBar Tactical Drawer";
        let vp_id = ViewportId::from_hash_of("aegis_slide_drawer");
        let builder = ViewportBuilder::default()
            .with_title(title)
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_position(Pos2::new(drw_x, drw_y))
            .with_inner_size(Vec2::new(drw_w, drw_h));

        let mut request_close = false;
        let drawer_hwnd_slot = Arc::clone(&self.drawer_hwnd);
        let geom = (drw_x, drw_y, drw_w, drw_h);
        let geom_changed = self.drawer_geom_sent != Some(geom);
        // The embedded WebView2 child only renders inside a NON-layered (opaque) parent window.
        let drawer_target_alpha = if self.drawer_tab == DrawerTab::VerseMfd {
            255
        } else {
            drawer_alpha
        };

        egui_ctx.show_viewport_immediate(vp_id, builder, |vp_ctx, _| {
            // Only push geometry when it actually changes (per-frame SetWindowPos fights
            // ComboBox popups, text selection drags and causes visible flicker).
            if geom_changed {
                vp_ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(drw_x, drw_y)));
                vp_ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(drw_w, drw_h)));
            }

            let cur_hwnd = self.sync_secondary_viewport_glass(
                title,
                drawer_target_alpha,
                false,
                false,
                true,
            );
            if cur_hwnd != 0 {
                if let Ok(mut g) = drawer_hwnd_slot.lock() {
                    *g = cur_hwnd;
                }
                // Pull keyboard focus away from Star Citizen once so typing works immediately
                // after the Alt+Space / HOSAS hotkey opens the drawer.
                if !self.drawer_activated {
                    self.drawer_activated = true;
                    self.drawer_opened_at = Instant::now();
                    force_activate_window(cur_hwnd);
                    vp_ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
            }

            if vp_ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                request_close = true;
            }

            egui::CentralPanel::default()
                .frame(
                    egui::Frame::none()
                        .fill(BG_DRAWER_SOLID)
                        .stroke(Stroke::new(1.4_f32, BORDER_CYAN))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(egui::Margin::same(10.0)),
                )
                .show(vp_ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let tabs = [
                            (
                                DrawerTab::TelemetryPanels,
                                format!("{} 5.0 Panels", ph::BROADCAST),
                            ),
                            (DrawerTab::ScIntel, format!("{} Intel & BOLO", ph::EYE)),
                            (DrawerTab::VerseMfd, format!("{} Verse MFD", ph::GLOBE)),
                            (DrawerTab::UexNative, format!("{} UEX 2.0", ph::COINS)),
                            (
                                DrawerTab::PyamAndTimers,
                                format!("{} PYAM & Timers", ph::BANK),
                            ),
                            (DrawerTab::Settings, format!("{} Settings", ph::GEAR)),
                        ];
                        for (t, lbl) in tabs {
                            let active = self.drawer_tab == t;
                            let txt = RichText::new(lbl).size(11.0).strong().color(if active {
                                ACCENT_CYAN
                            } else {
                                TEXT_SECONDARY
                            });
                            if ui.selectable_label(active, txt).clicked() {
                                self.drawer_tab = t;
                                if t == DrawerTab::VerseMfd && !self.drawer_wide {
                                    self.drawer_wide = true;
                                }
                            }
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Close").clicked() {
                                request_close = true;
                            }
                            let wide_lbl = if self.drawer_wide {
                                format!("{} Compact", ph::ARROWS_LEFT_RIGHT)
                            } else {
                                format!("{} Wide MFD", ph::ARROWS_LEFT_RIGHT)
                            };
                            if ui.small_button(wide_lbl).clicked() {
                                self.drawer_wide = !self.drawer_wide;
                                let w = self.drawer_wide;
                                self.ctx
                                    .sc_intel
                                    .update_settings(|s| s.drawer_wide_mfd = w);
                            }
                            let pin_lbl = if self.drawer_pinned {
                                format!("{} Pinned", ph::PUSH_PIN)
                            } else {
                                format!("{} Pin", ph::PUSH_PIN)
                            };
                            if ui.selectable_label(self.drawer_pinned, pin_lbl).clicked() {
                                self.drawer_pinned = !self.drawer_pinned;
                                let p = self.drawer_pinned;
                                self.ctx.sc_intel.update_settings(|s| s.drawer_pinned = p);
                            }
                        });
                    });
                    ui.separator();

                    let hwnd_opt = if cur_hwnd != 0 { Some(cur_hwnd) } else { None };
                    self.tabs_ui
                        .render_active_tab(ui, self.drawer_tab, &self.ctx, &self.rt, hwnd_opt);
                    if let Some(next_tab) = self.tabs_ui.pending_tab_switch.take() {
                        self.drawer_tab = next_tab;
                    }
                });
        });

        if request_close {
            self.close_drawer();
            return;
        }
        self.drawer_geom_sent = Some(geom);

        // Unpinned drawer auto-retracts when focus moves to another app (e.g. clicking back into
        // Star Citizen). Uses the Win32 foreground owner, so clicks inside the WebView2 child or
        // ComboBox popups never count as focus loss. 350ms debounce + 600ms open grace period.
        if !self.drawer_pinned && self.drawer_activated {
            let own_fg = foreground_window_is_own_process();
            if own_fg {
                self.drawer_had_focus = true;
            }
            // Only retract after the drawer has genuinely held focus once: if Windows refused
            // to hand focus over (fullscreen game foreground lock) the drawer must stay open.
            let grace_over = self.drawer_opened_at.elapsed() >= Duration::from_millis(600);
            if grace_over && self.drawer_had_focus && !own_fg {
                let since = *self.drawer_unfocused_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= Duration::from_millis(350) {
                    // User already moved focus elsewhere — do NOT yank it back.
                    self.close_drawer_ex(false);
                }
            } else {
                self.drawer_unfocused_since = None;
            }
        }
    }

    // =========================================================================
    // TRANSLUCENT AUTO-SIZED FLOATING HUD CARDS & TOASTS (ZERO BLACK BITS!)
    // =========================================================================
    fn render_floating_hud_viewports(&mut self, egui_ctx: &egui::Context, mon: &PhysicalMonitorInfo) {
        let sc_cfg = self.ctx.sc_intel.get_settings();
        let scale = (mon.dpi_x as f32 / 96.0).max(1.0);
        let mon_x = (mon.left as f32) / scale;
        let mon_y = (mon.top as f32) / scale;
        let mon_w = (mon.width as f32) / scale;
        let mon_h = (mon.height as f32) / scale;

        // 1. Transient Click-Through Scan Toast Banner
        if let Some((ref lvl, ref txt, until)) = self.hud_toast.clone() {
            if Instant::now() < until {
                let title = "VerseBar HUD Toast";
                let toast_id = ViewportId::from_hash_of("versebar_hud_toast");
                let bd = match lvl.as_str() {
                    "ok" => ACCENT_EMERALD,
                    "warn" => ACCENT_AMBER,
                    _ => ACCENT_CYAN,
                };
                let builder = ViewportBuilder::default()
                    .with_title(title)
                    .with_decorations(false)
                    .with_always_on_top()
                    .with_taskbar(false)
                    .with_active(false)
                    .with_position(Pos2::new(mon_x + mon_w - 384.0, mon_y + 42.0))
                    .with_inner_size(Vec2::new(370.0, 38.0));

                egui_ctx.show_viewport_immediate(toast_id, builder, |vp_ctx, _| {
                    self.sync_secondary_viewport_glass(title, 224, true, true, true);
                    egui::CentralPanel::default()
                        .frame(
                            egui::Frame::none()
                                .fill(BG_HUD_SOLID)
                                .stroke(Stroke::new(1.2_f32, bd))
                                .rounding(Rounding::same(8.0))
                                .inner_margin(egui::Margin::symmetric(10.0, 8.0)),
                        )
                        .show(vp_ctx, |ui| {
                            ui.label(RichText::new(txt).size(11.0).strong().color(Color32::WHITE));
                        });
                });
            } else {
                self.hud_toast = None;
                self.overlay_hwnd_cache.remove("VerseBar HUD Toast");
            }
        }

        if !sc_cfg.hud_visible && !self.hud_edit_mode {
            return;
        }

        // 2. `✥ Edit HUD` Top Layout Bar
        if self.hud_edit_mode {
            let title = "VerseBar HUD Layout Bar";
            let bar_id = ViewportId::from_hash_of("aegis_hud_layout_bar");
            let builder = ViewportBuilder::default()
                .with_title(title)
                .with_decorations(false)
                .with_always_on_top()
                .with_taskbar(false)
                .with_position(Pos2::new(mon_x + (mon_w - 780.0) * 0.5, mon_y + 40.0))
                .with_inner_size(Vec2::new(780.0, 42.0));

            egui_ctx.show_viewport_immediate(bar_id, builder, |vp_ctx, _| {
                self.sync_secondary_viewport_glass(title, 236, false, false, true);
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::none()
                            .fill(BG_DRAWER_SOLID)
                            .stroke(Stroke::new(1.4_f32, ACCENT_CYAN))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(egui::Margin::symmetric(12.0, 6.0)),
                    )
                    .show(vp_ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} HUD EDIT UNLOCKED",
                                    ph::ARROWS_OUT_CARDINAL
                                ))
                                .strong()
                                .color(ACCENT_AMBER_LIGHT),
                            );
                            if styled_btn(ui, "+ New HUD Panel", "PrimaryBtn").clicked() {
                                self.ctx
                                    .sc_intel
                                    .hud_panel_store
                                    .create_panel("ship_shields", "Custom Ship HUD");
                            }
                            ui.add_sized(
                                [120.0, 22.0],
                                egui::TextEdit::singleline(&mut self.new_pilot_chip_input)
                                    .hint_text("@Wingman..."),
                            );
                            if styled_btn(ui, "+ Named Pilot Box", "SecondaryBtn").clicked()
                                && !self.new_pilot_chip_input.trim().is_empty()
                            {
                                self.ctx
                                    .sc_intel
                                    .hud_panel_store
                                    .create_or_enable_pilot_chip_panel(
                                        &self.new_pilot_chip_input,
                                        false,
                                    );
                                self.new_pilot_chip_input.clear();
                            }
                            let rst_lbl = if self.reset_hud_confirm {
                                format!("{} Confirm Reset?", ph::WARNING)
                            } else {
                                format!("{} Reset Layout", ph::ARROW_COUNTER_CLOCKWISE)
                            };
                            if styled_btn(ui, &rst_lbl, "WarnBtn").clicked() {
                                if self.reset_hud_confirm {
                                    self.ctx.sc_intel.hud_panel_store.reset_to_defaults();
                                    self.hud_box_heights.clear();
                                    self.reset_hud_confirm = false;
                                } else {
                                    self.reset_hud_confirm = true;
                                }
                            }
                            if styled_btn(ui, &format!("{} Lock HUD", ph::LOCK), "EmeraldBtn")
                                .clicked()
                            {
                                self.hud_edit_mode = false;
                                self.reset_hud_confirm = false;
                                self.overlay_hwnd_cache.remove("VerseBar HUD Layout Bar");
                                restore_external_foreground_window();
                            }
                        });
                    });
            });
        }

        // 4. Auto-Sized Translucent Floating HUD Panel Windows
        let panels = self.ctx.sc_intel.hud_panel_store.get_panels();
        let is_edit = self.hud_edit_mode;
        for panel in panels {
            if panel.primary_widget() == aegis_core::sc::panels::HUD_ADVANCED_FLIGHT {
                self.render_advanced_hud_split_viewports(
                    egui_ctx, &panel, mon_x, mon_y, mon_w, mon_h, is_edit,
                );
                continue;
            }
            let win_title = format!("AegisHUD:{}", panel.id);
            if !hud_renderer::panel_has_active_content(&self.ctx, &panel, is_edit) {
                self.overlay_hwnd_cache.remove(&win_title);
                continue;
            }

            let box_w = (panel.width as f32).clamp(210.0, 960.0);
            let cur_h = self
                .hud_box_heights
                .get(&panel.id)
                .copied()
                .unwrap_or(if is_edit { 88.0 } else { 52.0 });

            let (px, py) = compute_hud_box_pos(
                mon_x,
                mon_y,
                mon_w,
                mon_h,
                &panel.anchor,
                panel.offset_x as f32,
                panel.offset_y as f32,
                box_w,
                cur_h,
            );

            // Scale panel.opacity (0.35..1.0) into translucent smoked cockpit glass (75..224/255)
            let glass_alpha = if is_edit {
                234
            } else {
                ((panel.opacity.clamp(0.30, 1.0) * 0.82) * 255.0)
                    .round()
                    .clamp(75.0, 224.0) as u8
            };

            let vp_id = ViewportId::from_hash_of(format!("hud_box_{}", panel.id));
            let builder = ViewportBuilder::default()
                .with_title(&win_title)
                .with_decorations(false)
                .with_always_on_top()
                .with_taskbar(false)
                .with_active(false)
                .with_resizable(false)
                .with_position(Pos2::new(px, py))
                .with_inner_size(Vec2::new(box_w, cur_h));

            let ctx_clone = Arc::clone(&self.ctx);
            let mut next_h = cur_h;
            egui_ctx.show_viewport_immediate(vp_id, builder, |vp_ctx, _| {
                self.sync_secondary_viewport_glass(
                    &win_title,
                    glass_alpha,
                    !is_edit,
                    !is_edit,
                    true,
                );

                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::none()
                            .fill(BG_HUD_SOLID)
                            .inner_margin(egui::Margin::ZERO),
                    )
                    .show(vp_ctx, |ui| {
                        let (exact_h, drag_delta) =
                            hud_renderer::render_hud_panel_box(ui, &ctx_clone, &panel, is_edit);
                        // Fit to content, bounded only by the monitor (below the top bar).
                        next_h = exact_h.min((mon_h - 48.0).max(64.0));

                        if let Some(delta) = drag_delta {
                            let new_x = (px + delta.x).clamp(mon_x, mon_x + mon_w - box_w);
                            let new_y =
                                (py + delta.y).clamp(mon_y + 36.0, mon_y + mon_h - next_h);
                            let (new_anc, ox, oy) = encode_hud_anchor(
                                mon_x, mon_y, mon_w, mon_h, new_x, new_y, box_w, next_h,
                            );
                            ctx_clone
                                .sc_intel
                                .hud_panel_store
                                .update_panel_position_and_size(
                                    &panel.id,
                                    new_anc,
                                    ox as f64,
                                    oy as f64,
                                    None,
                                );
                        }
                    });

                if (next_h - cur_h).abs() > 0.5 {
                    let (adj_x, adj_y) = compute_hud_box_pos(
                        mon_x,
                        mon_y,
                        mon_w,
                        mon_h,
                        &panel.anchor,
                        panel.offset_x as f32,
                        panel.offset_y as f32,
                        box_w,
                        next_h,
                    );
                    vp_ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(box_w, next_h)));
                    vp_ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(
                        adj_x, adj_y,
                    )));
                } else {
                    vp_ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(px, py)));
                }
            });

            self.hud_box_heights.insert(panel.id.clone(), next_h);
        }
    }

    // =========================================================================
    // TRANSLUCENT AUTO-SIZED TACTICAL COMMAND PALETTE
    // =========================================================================
    fn render_command_palette_viewport(
        &mut self,
        egui_ctx: &egui::Context,
        mon: &PhysicalMonitorInfo,
    ) {
        if !self.palette_open {
            self.palette_activated = false;
            return;
        }
        let scale = (mon.dpi_x as f32 / 96.0).max(1.0);
        let mon_x = (mon.left as f32) / scale;
        let mon_y = (mon.top as f32) / scale;
        let mon_w = (mon.width as f32) / scale;
        let mon_h = (mon.height as f32) / scale;

        let pal_w = 680.0f32;
        let cur_h = self.palette_height;
        let px = mon_x + (mon_w - pal_w) * 0.5;
        let py = mon_y + (mon_h * 0.18).max(86.0);

        let title = "VerseBar Command Palette";
        let vp_id = ViewportId::from_hash_of("aegis_command_palette");
        let builder = ViewportBuilder::default()
            .with_title(title)
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(true)
            .with_position(Pos2::new(px, py))
            .with_inner_size(Vec2::new(pal_w, cur_h));

        let mut cmd_out = None;
        let mut next_h = cur_h;
        egui_ctx.show_viewport_immediate(vp_id, builder, |vp_ctx, _| {
            let pal_hwnd = self.sync_secondary_viewport_glass(title, 236, false, false, true);
            if pal_hwnd != 0 && !self.palette_activated {
                self.palette_activated = true;
                self.palette_state.request_focus = true;
                force_activate_window(pal_hwnd);
                vp_ctx.send_viewport_cmd(ViewportCommand::Focus);
                vp_ctx.request_repaint();
            }

            egui::CentralPanel::default()
                .frame(
                    egui::Frame::none()
                        .fill(BG_DRAWER_SOLID)
                        .inner_margin(egui::Margin::ZERO),
                )
                .show(vp_ctx, |ui| {
                    let (cmd, measured) = self.palette_state.render(ui, &self.ctx, &self.rt);
                    cmd_out = cmd;
                    next_h = measured;
                });

            if (next_h - cur_h).abs() > 0.5 {
                vp_ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(pal_w, next_h)));
            }
        });
        self.palette_height = next_h;

        if let Some(cmd) = cmd_out {
            self.overlay_hwnd_cache.remove(title);
            match cmd {
                PaletteUiCommand::ClosePalette => {
                    self.palette_open = false;
                }
                PaletteUiCommand::ToggleHudEdit => {
                    self.palette_open = false;
                    self.hud_edit_mode = !self.hud_edit_mode;
                }
                PaletteUiCommand::OpenRsiLookup { handle } => {
                    self.palette_open = false;
                    self.tabs_ui.trigger_main_rsi_lookup(
                        &handle,
                        &self.ctx,
                        &self.rt,
                        false,
                        false,
                        Some(egui_ctx.clone()),
                    );
                    self.open_drawer_to(DrawerTab::ScIntel, false);
                }
                PaletteUiCommand::OpenDrawerTab {
                    tab,
                    widen,
                    verse_tool_and_query,
                } => {
                    self.palette_open = false;
                    if let Some((tool_id, query)) = verse_tool_and_query {
                        let tool = self.ctx.verse_registry.get_tool_or_default(&tool_id);
                        let q_opt = if query.is_empty() { None } else { Some(query) };
                        self.tabs_ui
                            .webview_host
                            .navigate_tool(&tool.id, &tool.url, q_opt);
                    }
                    self.open_drawer_to(tab, widen);
                }
            }
        }
    }

    // =========================================================================
    // FULL DESKTOP CONTROL CENTER WINDOW
    // =========================================================================
    fn render_control_center_viewport(&mut self, egui_ctx: &egui::Context) {
        if !self.control_center_open {
            return;
        }
        let vp_id = ViewportId::from_hash_of("aegis_control_center");
        let builder = ViewportBuilder::default()
            .with_title(concat!("VerseBar v", env!("CARGO_PKG_VERSION"), " — Star Citizen Cockpit Center"))
            .with_inner_size(Vec2::new(1220.0, 780.0))
            .with_min_inner_size(Vec2::new(940.0, 600.0));

        let mut close_hq = false;
        egui_ctx.show_viewport_immediate(vp_id, builder, |vp_ctx, class| {
            if class == ViewportClass::Embedded {
                return;
            }
            if vp_ctx.input(|i| i.viewport().close_requested()) {
                vp_ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                close_hq = true;
            }

            egui::SidePanel::left("hq_sidebar")
                .exact_width(230.0)
                .frame(
                    egui::Frame::none()
                        .fill(Color32::from_rgb(0x08, 0x0D, 0x18))
                        .inner_margin(egui::Margin::same(12.0)),
                )
                .show(vp_ctx, |ui| {
                    ui.label(
                        RichText::new(format!("{} VERSEBAR v{}", ph::SHIELD_CHECK, env!("CARGO_PKG_VERSION")))
                            .size(15.0)
                            .strong()
                            .color(ACCENT_CYAN),
                    );
                    ui.label(
                        RichText::new("Star Citizen Cockpit Bar")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                    ui.add_space(12.0);

                    for (tab, lbl) in [
                        (
                            DrawerTab::TelemetryPanels,
                            format!("{}  SC 5.0 MFD Panels", ph::BROADCAST),
                        ),
                        (
                            DrawerTab::ScIntel,
                            format!("{}  SC Intel & BOLO", ph::EYE),
                        ),
                        (
                            DrawerTab::UexNative,
                            format!("{}  UEX 2.0 Terminal", ph::COINS),
                        ),
                        (
                            DrawerTab::PyamAndTimers,
                            format!("{}  PYAM & Timers", ph::BANK),
                        ),
                        (
                            DrawerTab::Settings,
                            format!("{}  Settings & Updates", ph::GEAR),
                        ),
                    ] {
                        let active = self.drawer_tab == tab;
                        if ui
                            .add_sized(
                                [ui.available_width(), 32.0],
                                egui::SelectableLabel::new(
                                    active,
                                    RichText::new(lbl).size(12.5).strong(),
                                ),
                            )
                            .clicked()
                        {
                            self.drawer_tab = tab;
                        }
                        ui.add_space(3.0);
                    }
                    ui.separator();
                    if styled_btn(
                        ui,
                        &format!("{} Open Embedded Verse MFD Drawer", ph::GLOBE),
                        "PrimaryBtn",
                    )
                    .clicked()
                    {
                        self.open_drawer_to(DrawerTab::VerseMfd, true);
                    }
                });

            egui::CentralPanel::default()
                .frame(
                    egui::Frame::none()
                        .fill(BG_DEEP)
                        .inner_margin(egui::Margin::same(14.0)),
                )
                .show(vp_ctx, |ui| {
                    let tab = if self.drawer_tab == DrawerTab::VerseMfd {
                        DrawerTab::TelemetryPanels
                    } else {
                        self.drawer_tab
                    };
                    self.tabs_ui
                        .render_active_tab(ui, tab, &self.ctx, &self.rt, None);
                    if let Some(next_tab) = self.tabs_ui.pending_tab_switch.take() {
                        self.drawer_tab = next_tab;
                    }
                });
        });

        if close_hq {
            self.control_center_open = false;
        }
    }
}

impl eframe::App for AegisCockpitApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [
            BG_TOPBAR_SOLID.r() as f32 / 255.0,
            BG_TOPBAR_SOLID.g() as f32 / 255.0,
            BG_TOPBAR_SOLID.b() as f32 / 255.0,
            1.0,
        ]
    }

    fn update(&mut self, egui_ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_events_and_tray(egui_ctx);

        let mon = self.current_monitor();
        self.sync_appbar_and_window_nudging(&mon);

        self.render_top_bar(egui_ctx, &mon);
        self.render_slide_drawer_viewport(egui_ctx, &mon);
        self.render_floating_hud_viewports(egui_ctx, &mon);
        self.render_command_palette_viewport(egui_ctx, &mon);
        self.render_control_center_viewport(egui_ctx);

        // Adaptive repaint cadence: smooth 10 Hz when actively flying a ship
        let in_vehicle = {
            let f = self.ctx.sc_intel.sc5_telemetry.latest_frame();
            f.is_connected && f.has_vehicle
        };
        let refresh_ms = if self.drawer_open || self.palette_open || self.hud_edit_mode {
            45
        } else if in_vehicle {
            100
        } else {
            500
        };
        egui_ctx.request_repaint_after(Duration::from_millis(refresh_ms));
    }
}

impl AegisCockpitApp {
    /// Renders `HUD_ADVANCED_FLIGHT` as TWO physically separate flanking wing viewports (`:L` & `:R`)
    /// plus an optional thin top-center heading compass & quantum ribbon (`:C`). This leaves the
    /// center crosshair gap 100% open game pixels with zero window or dimming over the reticle.
    #[allow(clippy::too_many_arguments)]
    fn render_advanced_hud_split_viewports(
        &mut self,
        egui_ctx: &egui::Context,
        panel: &aegis_core::sc::panels::ScHudPanelBox,
        mon_x: f32,
        mon_y: f32,
        mon_w: f32,
        mon_h: f32,
        is_edit: bool,
    ) {
        let left_title = format!("AegisHUD:{}:L", panel.id);
        let right_title = format!("AegisHUD:{}:R", panel.id);
        let center_title = format!("AegisHUD:{}:C", panel.id);
        let qt_title = format!("AegisHUD:{}:Q", panel.id);

        if !hud_renderer::panel_has_active_content(&self.ctx, panel, is_edit) {
            self.overlay_hwnd_cache.remove(&left_title);
            self.overlay_hwnd_cache.remove(&right_title);
            self.overlay_hwnd_cache.remove(&center_title);
            self.overlay_hwnd_cache.remove(&qt_title);
            return;
        }

        let cfg = &panel.advanced_hud;
        let wing_w = (cfg.wing_width_px as f32).clamp(180.0, 340.0);
        let gap_w = (cfg.wing_gap_px as f32)
            .clamp(240.0, (mon_w - wing_w * 2.0 - 24.0).max(240.0));

        let glass_alpha = if is_edit {
            234
        } else {
            ((panel.opacity.clamp(0.30, 1.0) * 0.86) * 255.0)
                .round()
                .clamp(92.0, 226.0) as u8
        };

        let left_key = format!("{}:L", panel.id);
        let right_key = format!("{}:R", panel.id);
        let center_key = format!("{}:C", panel.id);

        let left_h = self
            .hud_box_heights
            .get(&left_key)
            .copied()
            .unwrap_or(if is_edit { 260.0 } else { 150.0 });
        let right_h = self
            .hud_box_heights
            .get(&right_key)
            .copied()
            .unwrap_or(if is_edit { 210.0 } else { 165.0 });
        let center_h = self
            .hud_box_heights
            .get(&center_key)
            .copied()
            .unwrap_or(36.0);

        let pair_cx = mon_x + mon_w * 0.5 + panel.offset_x as f32;
        let pair_cy = if panel.anchor == "center" {
            mon_y + mon_h * 0.5 + panel.offset_y as f32
        } else if panel.anchor.starts_with("bottom") {
            mon_y + mon_h - left_h.max(right_h) * 0.5 - panel.offset_y as f32
        } else {
            mon_y + panel.offset_y as f32 + left_h.max(right_h) * 0.5
        };

        let left_x = (pair_cx - gap_w * 0.5 - wing_w).clamp(mon_x + 4.0, mon_x + mon_w - wing_w - 4.0);
        let left_y = (pair_cy - left_h * 0.5).clamp(mon_y + 38.0, mon_y + mon_h - left_h - 4.0);
        let right_x = (pair_cx + gap_w * 0.5).clamp(mon_x + 4.0, mon_x + mon_w - wing_w - 4.0);
        let right_y = (pair_cy - right_h * 0.5).clamp(mon_y + 38.0, mon_y + mon_h - right_h - 4.0);

        let mut next_left_h = left_h;
        let mut next_right_h = right_h;
        let mut drag_out: Option<Vec2> = None;

        // LEFT WING (`]` facing crosshair)
        let left_vp = ViewportId::from_hash_of(format!("hud_box_{}", left_key));
        let left_builder = ViewportBuilder::default()
            .with_title(&left_title)
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(false)
            .with_resizable(false)
            .with_position(Pos2::new(left_x, left_y))
            .with_inner_size(Vec2::new(wing_w, left_h));

        let ctx_l = Arc::clone(&self.ctx);
        let panel_l = panel.clone();
        egui_ctx.show_viewport_immediate(left_vp, left_builder, |vp_ctx, _| {
            self.sync_secondary_viewport_glass(&left_title, glass_alpha, !is_edit, !is_edit, true);
            egui::CentralPanel::default()
                .frame(egui::Frame::none().fill(advanced_hud::BG_HOLO_WING).inner_margin(egui::Margin::ZERO))
                .show(vp_ctx, |ui| {
                    let (h, d) = advanced_hud::render_advanced_hud_left_wing(ui, &ctx_l, &panel_l, is_edit);
                    next_left_h = h.min((mon_h - 60.0).max(80.0));
                    if d.is_some() {
                        drag_out = d;
                    }
                });
            if (next_left_h - left_h).abs() > 0.5 {
                let adj_y = (pair_cy - next_left_h * 0.5).clamp(mon_y + 38.0, mon_y + mon_h - next_left_h - 4.0);
                vp_ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(wing_w, next_left_h)));
                vp_ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(left_x, adj_y)));
            } else {
                vp_ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(left_x, left_y)));
            }
        });
        self.hud_box_heights.insert(left_key, next_left_h);

        // RIGHT WING (`[` facing crosshair)
        let right_vp = ViewportId::from_hash_of(format!("hud_box_{}", right_key));
        let right_builder = ViewportBuilder::default()
            .with_title(&right_title)
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(false)
            .with_resizable(false)
            .with_position(Pos2::new(right_x, right_y))
            .with_inner_size(Vec2::new(wing_w, right_h));

        let ctx_r = Arc::clone(&self.ctx);
        let panel_r = panel.clone();
        egui_ctx.show_viewport_immediate(right_vp, right_builder, |vp_ctx, _| {
            self.sync_secondary_viewport_glass(&right_title, glass_alpha, !is_edit, !is_edit, true);
            egui::CentralPanel::default()
                .frame(egui::Frame::none().fill(advanced_hud::BG_HOLO_WING).inner_margin(egui::Margin::ZERO))
                .show(vp_ctx, |ui| {
                    let (h, d) = advanced_hud::render_advanced_hud_right_wing(ui, &ctx_r, &panel_r, is_edit);
                    next_right_h = h.min((mon_h - 60.0).max(80.0));
                    if d.is_some() {
                        drag_out = d;
                    }
                });
            if (next_right_h - right_h).abs() > 0.5 {
                let adj_y = (pair_cy - next_right_h * 0.5).clamp(mon_y + 38.0, mon_y + mon_h - next_right_h - 4.0);
                vp_ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(wing_w, next_right_h)));
                vp_ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(right_x, adj_y)));
            } else {
                vp_ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(right_x, right_y)));
            }
        });
        self.hud_box_heights.insert(right_key, next_right_h);

        // Apply symmetric drag delta from either wing
        if let Some(delta) = drag_out {
            let new_ox = (panel.offset_x as f32 + delta.x).clamp(-mon_w * 0.35, mon_w * 0.35);
            let new_oy = (pair_cy + delta.y - (mon_y + mon_h * 0.5)).clamp(-mon_h * 0.38, mon_h * 0.38);
            self.ctx
                .sc_intel
                .hud_panel_store
                .update_panel_position_and_size(&panel.id, "center", new_ox as f64, new_oy as f64, None);
        }

        // OPTIONAL TOP-CENTER COMPASS RIBBON
        if advanced_hud::compass_ribbon_visible(panel, is_edit) {
            let ribbon_w = (gap_w - 24.0).clamp(300.0, 520.0);
            let ribbon_x = (pair_cx - ribbon_w * 0.5).clamp(mon_x + 8.0, mon_x + mon_w - ribbon_w - 8.0);
            let ribbon_y = (mon_y + 42.0).max(mon_y + 36.0);
            let mut next_center_h = center_h;

            let c_vp = ViewportId::from_hash_of(format!("hud_box_{}", center_key));
            let c_builder = ViewportBuilder::default()
                .with_title(&center_title)
                .with_decorations(false)
                .with_always_on_top()
                .with_taskbar(false)
                .with_active(false)
                .with_resizable(false)
                .with_position(Pos2::new(ribbon_x, ribbon_y))
                .with_inner_size(Vec2::new(ribbon_w, center_h));

            let ctx_c = Arc::clone(&self.ctx);
            let panel_c = panel.clone();
            egui_ctx.show_viewport_immediate(c_vp, c_builder, |vp_ctx, _| {
                self.sync_secondary_viewport_glass(&center_title, glass_alpha, true, true, true);
                egui::CentralPanel::default()
                    .frame(egui::Frame::none().fill(advanced_hud::BG_HOLO_WING).inner_margin(egui::Margin::ZERO))
                    .show(vp_ctx, |ui| {
                        next_center_h =
                            advanced_hud::render_advanced_hud_compass_ribbon(ui, &ctx_c, &panel_c, is_edit);
                    });
                if (next_center_h - center_h).abs() > 0.5 {
                    vp_ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(ribbon_w, next_center_h)));
                }
                vp_ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(ribbon_x, ribbon_y)));
            });
            self.hud_box_heights.insert(center_key, next_center_h);
        } else {
            self.overlay_hwnd_cache.remove(&center_title);
        }

        // OPTIONAL BOTTOM-CENTER QUANTUM JUMP BAR (destination, ETA, travel progress)
        let qt_key = format!("{}:Q", panel.id);
        let sc5_qt = self.ctx.sc_intel.sc5_telemetry.latest_frame();
        if sc5_qt.quantum_state == "TRAVELING" {
            if let Some(rem) = sc5_qt.quantum_remaining_meters.filter(|r| r.is_finite() && *r > 0.0) {
                let dest_changed = !sc5_qt.quantum_destination.is_empty()
                    && sc5_qt.quantum_destination != self.qt_jump_dest;
                if dest_changed || self.qt_jump_total_meters.is_none() {
                    self.qt_jump_total_meters = Some(rem);
                    self.qt_jump_dest = sc5_qt.quantum_destination.clone();
                } else if let Some(prev) = self.qt_jump_total_meters {
                    if rem > prev {
                        self.qt_jump_total_meters = Some(rem);
                    }
                }
            }
        } else {
            self.qt_jump_total_meters = None;
            self.qt_jump_dest.clear();
        }

        if advanced_hud::quantum_bar_visible(&self.ctx, panel, is_edit) {
            let qt_w = (gap_w - 20.0).clamp(320.0, 560.0);
            let qt_h = self.hud_box_heights.get(&qt_key).copied().unwrap_or(44.0);
            let qt_x = (pair_cx - qt_w * 0.5).clamp(mon_x + 8.0, mon_x + mon_w - qt_w - 8.0);
            let qt_y = (pair_cy + next_left_h.max(next_right_h) * 0.5 + 10.0)
                .clamp(mon_y + 60.0, mon_y + mon_h - qt_h - 14.0);
            let mut next_qt_h = qt_h;

            let q_vp = ViewportId::from_hash_of(format!("hud_box_{}", qt_key));
            let q_builder = ViewportBuilder::default()
                .with_title(&qt_title)
                .with_decorations(false)
                .with_always_on_top()
                .with_taskbar(false)
                .with_active(false)
                .with_resizable(false)
                .with_position(Pos2::new(qt_x, qt_y))
                .with_inner_size(Vec2::new(qt_w, qt_h));

            let ctx_q = Arc::clone(&self.ctx);
            let panel_q = panel.clone();
            let total_m = self.qt_jump_total_meters;
            egui_ctx.show_viewport_immediate(q_vp, q_builder, |vp_ctx, _| {
                self.sync_secondary_viewport_glass(&qt_title, glass_alpha, true, true, true);
                egui::CentralPanel::default()
                    .frame(egui::Frame::none().fill(advanced_hud::BG_HOLO_WING).inner_margin(egui::Margin::ZERO))
                    .show(vp_ctx, |ui| {
                        next_qt_h = advanced_hud::render_advanced_hud_quantum_bar(
                            ui, &ctx_q, &panel_q, is_edit, total_m,
                        );
                    });
                if (next_qt_h - qt_h).abs() > 0.5 {
                    vp_ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(qt_w, next_qt_h)));
                }
                vp_ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(qt_x, qt_y)));
            });
            self.hud_box_heights.insert(qt_key, next_qt_h);
        } else {
            self.overlay_hwnd_cache.remove(&qt_title);
        }
    }
}

fn extract_win32_hwnd(cc: &eframe::CreationContext<'_>) -> isize {
    if let Ok(wh) = cc.window_handle() {
        if let RawWindowHandle::Win32(h) = wh.as_raw() {
            return h.hwnd.get();
        }
    }
    0
}

fn find_own_window_by_title(title: &str) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let hwnd = FindWindowW(std::ptr::null(), wide.as_ptr());
        if !hwnd.is_null() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == std::process::id() {
                return hwnd as isize;
            }
        }
    }
    0
}

fn compute_hud_box_pos(
    mon_x: f32,
    mon_y: f32,
    mon_w: f32,
    mon_h: f32,
    anchor: &str,
    ox: f32,
    oy: f32,
    box_w: f32,
    box_h: f32,
) -> (f32, f32) {
    let x = if anchor == "center" || anchor.ends_with("center") {
        mon_x + (mon_w - box_w) * 0.5 + ox
    } else if anchor.ends_with("right") {
        mon_x + mon_w - box_w - ox
    } else {
        mon_x + ox
    };
    let y = if anchor == "center" {
        mon_y + (mon_h - box_h) * 0.5 + oy
    } else if anchor.starts_with("bottom") {
        mon_y + mon_h - box_h - oy
    } else {
        (mon_y + oy).max(mon_y + 36.0)
    };
    (x, y)
}

fn encode_hud_anchor(
    mon_x: f32,
    mon_y: f32,
    mon_w: f32,
    mon_h: f32,
    px: f32,
    py: f32,
    box_w: f32,
    box_h: f32,
) -> (&'static str, f32, f32) {
    let center_x = px + box_w * 0.5 - mon_x;
    let center_y = py + box_h * 0.5 - mon_y;
    let near_mid_x = (center_x - mon_w * 0.5).abs() < mon_w * 0.14;
    let is_right = center_x > mon_w * 0.5;
    let is_bottom = center_y > mon_h * 0.62;

    if near_mid_x {
        let ox = center_x - mon_w * 0.5;
        let oy = if is_bottom {
            (mon_y + mon_h - (py + box_h)).max(0.0)
        } else {
            (py - mon_y).max(36.0)
        };
        let anchor = if is_bottom {
            "bottom-center"
        } else {
            "top-center"
        };
        return (anchor, ox, oy);
    }

    let ox = if is_right {
        (mon_x + mon_w - (px + box_w)).max(0.0)
    } else {
        (px - mon_x).max(0.0)
    };
    let oy = if is_bottom {
        (mon_y + mon_h - (py + box_h)).max(0.0)
    } else {
        (py - mon_y).max(36.0)
    };

    let anchor = match (is_bottom, is_right) {
        (false, false) => "top-left",
        (false, true) => "top-right",
        (true, false) => "bottom-left",
        (true, true) => "bottom-right",
    };
    (anchor, ox, oy)
}
