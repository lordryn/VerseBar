//! Native Win32 Interop: AppBar Desktop Work-Area Docking, Window Nudging, Focus Guard,
//! Monitor Enumeration, Toolhelp32 Process Snapshot, Input Injection, and GDI Screen Capture.

use std::collections::HashSet;
use std::mem::size_of;
use std::ptr;
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{BOOL, CloseHandle, HWND, INVALID_HANDLE_VALUE, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CLOAKED,
    DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, EnumDisplayMonitors,
    GetDC, GetDIBits, GetMonitorInfoW, MonitorFromRect, ReleaseDC, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HMONITOR, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
    SRCCOPY,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, SendInput, SetActiveWindow, SetFocus, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE,
    KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_WHEEL, MOUSEINPUT,
};
use windows_sys::Win32::UI::Shell::{
    SHAppBarMessage, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetClassNameW, GetCursorPos, GetForegroundWindow,
    GetLayeredWindowAttributes, GetWindowLongPtrW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsHungAppWindow, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
    SendMessageTimeoutW, SetCursorPos, SetForegroundWindow, SetLayeredWindowAttributes,
    SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, HWND_TOPMOST, LWA_ALPHA,
    SMTO_ABORTIFHUNG, SMTO_BLOCK, SWP_ASYNCWINDOWPOS, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, WM_NULL,
};

pub const WS_CHILD_BITS: isize = 0x4000_0000;
pub const WS_VISIBLE_BITS: isize = 0x1000_0000;
pub const WS_MAXIMIZE_BITS: isize = 0x0100_0000;
pub const WS_CAPTION_BITS: isize = 0x00C0_0000;
pub const WS_THICKFRAME_BITS: isize = 0x0004_0000;

pub const WS_EX_LAYERED_BITS: isize = 0x0008_0000;
pub const WS_EX_APPWINDOW_BITS: isize = 0x0004_0000;
pub const WS_EX_TRANSPARENT_BITS: isize = 0x0000_0020;
pub const WS_EX_TOOLWINDOW_BITS: isize = 0x0000_0080;
pub const WS_EX_NOACTIVATE_BITS: isize = 0x0800_0000;

pub const MOD_ALT_BITS: u32 = 0x0001;
pub const MOD_CONTROL_BITS: u32 = 0x0002;
pub const MOD_SHIFT_BITS: u32 = 0x0004;
pub const MOD_WIN_BITS: u32 = 0x0008;
pub const MOD_NOREPEAT_BITS: u32 = 0x4000;

pub const WM_HOTKEY_MSG: u32 = 0x0312;
pub const WM_QUIT_MSG: u32 = 0x0012;
pub const WM_APP_SYNC_BINDS: u32 = 0x8000 + 42;
pub const WM_APP_APPBAR_CALLBACK: u32 = 0x8000 + 88;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WinRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl WinRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn to_raw(self) -> RECT {
        RECT {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
        }
    }

    pub fn from_raw(r: RECT) -> Self {
        Self {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }
}

/// Verified 48-byte `#[repr(C)]` layout matching Win32 x64 `APPBARDATA`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AlignedAppBarData {
    pub cb_size: u32,
    pub hwnd: isize,
    pub u_callback_message: u32,
    pub u_edge: u32,
    pub rc: WinRect,
    pub l_param: isize,
}

pub const fn appbar_data_size_bytes() -> usize {
    size_of::<AlignedAppBarData>()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhysicalMonitorInfo {
    pub index: usize,
    pub device: String,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub work_rect: WinRect,
    pub is_primary: bool,
    pub dpi_x: u32,
    pub dpi_y: u32,
}

static EXCLUDED_DOCK_CLASSES: LazyLock<HashSet<String>> = LazyLock::new(|| {
    [
        "progman",
        "workerw",
        "shell_traywnd",
        "shell_secondarytraywnd",
        "windows.ui.core.corewindow",
        "xamlexplorerhostislandwindow",
        "toplevelwindowforoverflowxamlisland",
        "cef-osc-widget",
        "edgeuiinputtopwndclass",
        "thumbnaildevicehelperwnd",
        "multitaskingviewframe",
        "xaml_windowedpopupclass",
        "popuphost",
    ]
    .into_iter()
    .map(String::from)
    .collect()
});

static LAST_EXTERNAL_FG_HWND: Mutex<isize> = Mutex::new(0);

/// Pure, deterministic check for whether an un-maximized general desktop window has its visible
/// top titlebar tucked under the 34px VerseBar Top Bar and should gently meet the bar.
pub fn compute_window_dock_nudge(
    window_rect: WinRect,
    visible_frame_rect: WinRect,
    bar_rect: WinRect,
    monitor_rect: WinRect,
    monitor_work_rect: WinRect,
    style: isize,
    ex_style: isize,
    is_maximized: bool,
    is_minimized: bool,
    is_cloaked: bool,
    class_name: Option<&str>,
) -> Option<WinRect> {
    if is_minimized || is_maximized || is_cloaked {
        return None;
    }
    if (style & WS_CHILD_BITS) != 0 || (style & WS_VISIBLE_BITS) == 0 {
        return None;
    }
    if (ex_style & (WS_EX_TOOLWINDOW_BITS | WS_EX_NOACTIVATE_BITS | WS_EX_TRANSPARENT_BITS)) != 0 {
        return None;
    }

    let has_caption = (style & WS_CAPTION_BITS) == WS_CAPTION_BITS;
    let is_resizable = (style & WS_THICKFRAME_BITS) != 0;
    if !has_caption && !is_resizable {
        return None;
    }

    if let Some(cls) = class_name {
        let trimmed = cls.trim();
        if !trimmed.is_empty() && EXCLUDED_DOCK_CLASSES.contains(&trimmed.to_ascii_lowercase()) {
            return None;
        }
    }

    let vis_w = visible_frame_rect.width();
    let vis_h = visible_frame_rect.height();
    let win_w = window_rect.width();
    let win_h = window_rect.height();
    let mon_w = monitor_rect.width();
    let mon_h = monitor_rect.height();

    if vis_w < 80 || vis_h < 40 || win_w < 80 || win_h < 40 {
        return None;
    }

    // Never touch fullscreen or borderless-fullscreen game windows covering the monitor
    if vis_w >= mon_w - 4 && vis_h >= mon_h - 4 {
        return None;
    }
    if win_w >= mon_w
        && win_h >= mon_h
        && visible_frame_rect.top <= monitor_rect.top
        && visible_frame_rect.bottom >= monitor_rect.bottom
    {
        return None;
    }

    // Must horizontally overlap the Top Bar
    let overlap_x = visible_frame_rect.right.min(bar_rect.right)
        - visible_frame_rect.left.max(bar_rect.left);
    if overlap_x < 24 {
        return None;
    }

    // Strictly inside [bar_rect.top, bar_rect.bottom) — ignores upper stacked monitors (< top)
    if visible_frame_rect.top < bar_rect.top || visible_frame_rect.top >= bar_rect.bottom {
        return None;
    }

    let delta_y = bar_rect.bottom - visible_frame_rect.top;
    let new_top = window_rect.top + delta_y;
    let mut new_height = win_h;

    if is_resizable
        && monitor_work_rect.bottom > bar_rect.bottom
        && visible_frame_rect.bottom <= monitor_work_rect.bottom
        && visible_frame_rect.bottom + delta_y > monitor_work_rect.bottom
    {
        let bottom_overflow = (visible_frame_rect.bottom + delta_y) - monitor_work_rect.bottom;
        if bottom_overflow > 0 && win_h - bottom_overflow >= 240 {
            new_height = win_h - bottom_overflow;
        }
    }

    Some(WinRect {
        left: window_rect.left,
        top: new_top,
        right: window_rect.left + win_w,
        bottom: new_top + new_height,
    })
}

/// Validated via `hwnd.is_null()` and `IsWindow(hwnd)` before any Win32 call.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn try_nudge_external_window_below_bar(
    hwnd: HWND,
    bar_rect: WinRect,
    monitor_rect: WinRect,
    monitor_work_rect: WinRect,
) -> bool {
    unsafe {
        if hwnd.is_null() || IsWindow(hwnd) == 0 || IsWindowVisible(hwnd) == 0 {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == std::process::id() {
            return false;
        }
        let is_min = IsIconic(hwnd) != 0;
        let is_max = IsZoomed(hwnd) != 0;
        if is_min || is_max {
            return false;
        }

        let mut cloaked = 0i32;
        let is_cloaked = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            &mut cloaked as *mut _ as *mut _,
            size_of::<i32>() as u32,
        ) == 0
            && cloaked != 0;
        if is_cloaked {
            return false;
        }

        let mut win_rc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(hwnd, &mut win_rc) == 0 {
            return false;
        }
        let mut dwm_rc = win_rc;
        let vis_rc = if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            &mut dwm_rc as *mut _ as *mut _,
            size_of::<RECT>() as u32,
        ) == 0
        {
            dwm_rc
        } else {
            win_rc
        };

        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let mut cls_buf = [0u16; 128];
        let cls_len = GetClassNameW(hwnd, cls_buf.as_mut_ptr(), cls_buf.len() as i32);
        let cls_name = if cls_len > 0 {
            String::from_utf16_lossy(&cls_buf[..cls_len as usize])
        } else {
            String::new()
        };

        let Some(target) = compute_window_dock_nudge(
            WinRect::from_raw(win_rc),
            WinRect::from_raw(vis_rc),
            bar_rect,
            monitor_rect,
            monitor_work_rect,
            style,
            ex_style,
            is_max,
            is_min,
            is_cloaked,
            Some(&cls_name),
        ) else {
            return false;
        };

        SetWindowPos(
            hwnd,
            ptr::null_mut(),
            target.left,
            target.top,
            target.width(),
            target.height(),
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
        ) != 0
    }
}

struct NudgeCtx {
    bar: WinRect,
    mon: WinRect,
    work: WinRect,
    count: usize,
}

unsafe extern "system" fn enum_windows_nudge_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam as *mut NudgeCtx);
    if try_nudge_external_window_below_bar(hwnd, ctx.bar, ctx.mon, ctx.work) {
        ctx.count += 1;
    }
    1
}

pub fn nudge_all_windowed_apps_below_bar(
    bar_rect: WinRect,
    monitor_rect: WinRect,
    monitor_work_rect: WinRect,
) -> usize {
    let mut ctx = NudgeCtx {
        bar: bar_rect,
        mon: monitor_rect,
        work: monitor_work_rect,
        count: 0,
    };
    unsafe {
        EnumWindows(Some(enum_windows_nudge_cb), &mut ctx as *mut _ as LPARAM);
    }
    ctx.count
}

pub fn register_or_update_top_appbar(hwnd: isize, monitor_rect: WinRect, bar_height_px: i32, register_new: bool) -> WinRect {
    unsafe {
        let mut abd = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: hwnd as HWND,
            uCallbackMessage: WM_APP_APPBAR_CALLBACK,
            uEdge: ABE_TOP,
            rc: RECT {
                left: monitor_rect.left,
                top: monitor_rect.top,
                right: monitor_rect.right,
                bottom: monitor_rect.top + bar_height_px,
            },
            lParam: 0,
        };
        if register_new {
            SHAppBarMessage(ABM_NEW, &mut abd);
        }
        SHAppBarMessage(ABM_QUERYPOS, &mut abd);
        abd.rc.bottom = abd.rc.top + bar_height_px;
        SHAppBarMessage(ABM_SETPOS, &mut abd);
        WinRect::from_raw(abd.rc)
    }
}

pub fn unregister_top_appbar(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let mut abd = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: hwnd as HWND,
            uCallbackMessage: WM_APP_APPBAR_CALLBACK,
            uEdge: ABE_TOP,
            rc: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            lParam: 0,
        };
        SHAppBarMessage(ABM_REMOVE, &mut abd);
    }
}

pub fn is_valid_hwnd(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe { IsWindow(hwnd as HWND) != 0 }
}

/// Fast in-process Win32 check verifying `winit` has not overwritten `WS_EX_LAYERED`,
/// `WS_EX_TRANSPARENT`, or `SetLayeredWindowAttributes` alpha on an overlay HWND.
pub fn is_translucent_overlay_configured(
    hwnd: isize,
    expected_alpha: u8,
    expected_click_through: bool,
) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe {
        let h = hwnd as HWND;
        if IsWindow(h) == 0 {
            return false;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let is_ct = (ex & WS_EX_TRANSPARENT_BITS) != 0;
        if is_ct != expected_click_through {
            return false;
        }
        if expected_alpha == 255 {
            // Opaque mode (hosting a WebView2 child) requires WS_EX_LAYERED to be CLEARED.
            return (ex & WS_EX_LAYERED_BITS) == 0;
        }
        if (ex & WS_EX_LAYERED_BITS) == 0 {
            return false;
        }
        let mut cr: u32 = 0;
        let mut actual_alpha: u8 = 0;
        let mut flags: u32 = 0;
        let ok = GetLayeredWindowAttributes(h, &mut cr, &mut actual_alpha, &mut flags);
        ok != 0 && (flags & LWA_ALPHA) != 0 && actual_alpha == expected_alpha.max(45)
    }
}

pub fn set_window_overlay_styles(hwnd: isize, click_through: bool, no_activate: bool, tool_window: bool) {
    configure_translucent_overlay_hwnd(hwnd, 224, click_through, no_activate, tool_window, false);
}

/// Configures a Win32 overlay HWND with true DWM layered glass translucency (`SetLayeredWindowAttributes`),
/// click-through passthrough (`WS_EX_TRANSPARENT`), non-focus-stealing (`WS_EX_NOACTIVATE`),
/// and Windows 11 hardware-antialiased rounded corner clipping (`DWMWA_WINDOW_CORNER_PREFERENCE`).
pub fn configure_translucent_overlay_hwnd(
    hwnd: isize,
    alpha: u8,
    click_through: bool,
    no_activate: bool,
    tool_window: bool,
    round_corners: bool,
) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let h = hwnd as HWND;
        if IsWindow(h) == 0 {
            return;
        }
        let mut ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        // alpha == 255 => fully opaque, NON-layered window. Required whenever the window hosts a
        // WebView2 child HWND: DirectComposition child surfaces do not render inside layered
        // (`WS_EX_LAYERED`) top-level windows and show up black / invisible.
        let opaque = alpha == 255;
        if opaque {
            ex &= !WS_EX_LAYERED_BITS;
        } else {
            ex |= WS_EX_LAYERED_BITS;
        }
        if tool_window {
            ex |= WS_EX_TOOLWINDOW_BITS;
            ex &= !WS_EX_APPWINDOW_BITS;
        }
        if click_through {
            ex |= WS_EX_TRANSPARENT_BITS;
        } else {
            ex &= !WS_EX_TRANSPARENT_BITS;
        }
        if no_activate {
            ex |= WS_EX_NOACTIVATE_BITS;
        } else {
            ex &= !WS_EX_NOACTIVATE_BITS;
        }
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex);
        if !opaque {
            SetLayeredWindowAttributes(h, 0, alpha.max(45), LWA_ALPHA);
        }

        // Windows 11 DWM corner clipping: DWMWCP_ROUND (2) vs DWMWCP_DONOTROUND (1)
        let corner_pref: u32 = if round_corners { 2 } else { 1 };
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &corner_pref as *const u32 as *const _,
            size_of::<u32>() as u32,
        );
        // Suppress Windows 11 default 1px grey OS window border halo (`DWMWA_COLOR_NONE = 0xFFFFFFFE`)
        let border_none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_BORDER_COLOR as u32,
            &border_none as *const u32 as *const _,
            size_of::<u32>() as u32,
        );

        SetWindowPos(
            h,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        );
    }
}

/// True when the current foreground window belongs to THIS process (drawer, its WebView2 child
/// host, palette, Control Center…). Used for unpinned drawer auto-retract on focus loss.
pub fn foreground_window_is_own_process() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, &mut pid);
        if pid == std::process::id() {
            return true;
        }
        // WebView2 renders in msedgewebview2.exe child processes; its focused HWND is still a
        // child of our drawer, so walk up to the root owner and compare that PID too.
        let root = windows_sys::Win32::UI::WindowsAndMessaging::GetAncestor(
            fg,
            windows_sys::Win32::UI::WindowsAndMessaging::GA_ROOTOWNER,
        );
        if !root.is_null() {
            let mut rpid = 0u32;
            GetWindowThreadProcessId(root, &mut rpid);
            return rpid == std::process::id();
        }
        false
    }
}

pub fn capture_external_foreground_window() -> isize {
    unsafe {
        let fg = GetForegroundWindow();
        if !fg.is_null() && IsWindow(fg) != 0 {
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, &mut pid);
            if pid != 0 && pid != std::process::id() {
                if let Ok(mut g) = LAST_EXTERNAL_FG_HWND.lock() {
                    *g = fg as isize;
                }
                return fg as isize;
            }
        }
        LAST_EXTERNAL_FG_HWND.lock().map(|g| *g).unwrap_or(0)
    }
}

unsafe fn is_window_responsive(hwnd: HWND) -> bool {
    if hwnd.is_null() || IsWindow(hwnd) == 0 {
        return false;
    }
    if IsHungAppWindow(hwnd) != 0 {
        return false;
    }
    // Probe with a short WM_NULL timeout so threads blocked in ProcessWait (such as
    // StarCitizen_Launcher.exe waiting on StarCitizen.exe) never deadlock our UI
    // thread via AttachThreadInput or synchronous SendMessage.
    let mut result = 0usize;
    SendMessageTimeoutW(
        hwnd,
        WM_NULL,
        0,
        0,
        SMTO_ABORTIFHUNG | SMTO_BLOCK,
        50,
        &mut result,
    ) != 0
}

pub fn force_activate_window(target_hwnd: isize) {
    if target_hwnd == 0 {
        return;
    }
    unsafe {
        let h = target_hwnd as HWND;
        if IsWindow(h) == 0 {
            return;
        }
        capture_external_foreground_window();

        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        if (ex & WS_EX_NOACTIVATE_BITS) != 0 {
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex & !WS_EX_NOACTIVATE_BITS);
        }

        let cur_fg = GetForegroundWindow();
        let cur_thread = GetCurrentThreadId();
        let fg_responsive = !cur_fg.is_null() && is_window_responsive(cur_fg);
        let fg_thread = if fg_responsive {
            GetWindowThreadProcessId(cur_fg, ptr::null_mut())
        } else {
            0
        };
        let target_thread = GetWindowThreadProcessId(h, ptr::null_mut());

        let attached_fg = fg_thread != 0
            && fg_thread != cur_thread
            && AttachThreadInput(fg_thread, cur_thread, 1) != 0;
        let attached_target = target_thread != 0
            && target_thread != cur_thread
            && target_thread != fg_thread
            && AttachThreadInput(target_thread, cur_thread, 1) != 0;

        keybd_event(0xFF, 0, KEYEVENTF_KEYUP, 0);
        SetWindowPos(
            h,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        BringWindowToTop(h);
        SetForegroundWindow(h);
        SetActiveWindow(h);
        SetFocus(h);

        if attached_target {
            AttachThreadInput(target_thread, cur_thread, 0);
        }
        if attached_fg {
            AttachThreadInput(fg_thread, cur_thread, 0);
        }
    }
}

pub fn restore_external_foreground_window() {
    let target = LAST_EXTERNAL_FG_HWND.lock().map(|g| *g).unwrap_or(0);
    if target == 0 {
        return;
    }
    unsafe {
        let h = target as HWND;
        if IsWindow(h) == 0 || IsIconic(h) != 0 {
            return;
        }
        let cur_fg = GetForegroundWindow();
        if cur_fg == h {
            return;
        }
        if !cur_fg.is_null() {
            let mut cur_pid = 0u32;
            GetWindowThreadProcessId(cur_fg, &mut cur_pid);
            if cur_pid != 0 && cur_pid != std::process::id() {
                return;
            }
        }
        if !is_window_responsive(h) {
            return;
        }
        let cur_thread = GetCurrentThreadId();
        let target_thread = GetWindowThreadProcessId(h, ptr::null_mut());
        let attached = target_thread != 0
            && target_thread != cur_thread
            && AttachThreadInput(cur_thread, target_thread, 1) != 0;

        keybd_event(0xFF, 0, KEYEVENTF_KEYUP, 0);
        BringWindowToTop(h);
        SetForegroundWindow(h);

        if attached {
            AttachThreadInput(cur_thread, target_thread, 0);
        }
    }
}

pub fn get_foreground_window_title() -> String {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 512];
        let len = GetWindowTextW(fg, buf.as_mut_ptr(), buf.len() as i32);
        if len > 0 {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }
}

struct RawMonItem {
    rect: WinRect,
    work: WinRect,
    primary: bool,
    device: String,
    dpi_x: u32,
    dpi_y: u32,
}

unsafe extern "system" fn enum_monitors_cb(
    hmon: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let vec = &mut *(data as *mut Vec<RawMonItem>);
    let mut info: MONITORINFOEXW = std::mem::zeroed();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut info as *mut _ as *mut _) != 0 {
        let end = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let dev = String::from_utf16_lossy(&info.szDevice[..end]);
        let mut dx = 96u32;
        let mut dy = 96u32;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        vec.push(RawMonItem {
            rect: WinRect::from_raw(info.monitorInfo.rcMonitor),
            work: WinRect::from_raw(info.monitorInfo.rcWork),
            primary: (info.monitorInfo.dwFlags & 1) != 0,
            device: if dev.is_empty() {
                "DISPLAY".to_string()
            } else {
                dev
            },
            dpi_x: if dx > 0 { dx } else { 96 },
            dpi_y: if dy > 0 { dy } else { 96 },
        });
    }
    1
}

pub fn get_physical_monitors() -> Vec<PhysicalMonitorInfo> {
    let mut raw: Vec<RawMonItem> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(enum_monitors_cb),
            &mut raw as *mut _ as LPARAM,
        );
    }
    raw.sort_by(|a, b| {
        let pa = if a.primary { 0 } else { 1 };
        let pb = if b.primary { 0 } else { 1 };
        pa.cmp(&pb).then_with(|| a.rect.left.cmp(&b.rect.left))
    });
    raw.into_iter()
        .enumerate()
        .map(|(index, m)| PhysicalMonitorInfo {
            index,
            device: m.device,
            left: m.rect.left,
            top: m.rect.top,
            width: m.rect.width(),
            height: m.rect.height(),
            work_rect: m.work,
            is_primary: m.primary,
            dpi_x: m.dpi_x,
            dpi_y: m.dpi_y,
        })
        .collect()
}

pub fn get_effective_dpi_for_rect(rect: WinRect) -> (u32, u32) {
    unsafe {
        let raw = rect.to_raw();
        let hmon = MonitorFromRect(&raw, MONITOR_DEFAULTTONEAREST);
        if !hmon.is_null() {
            let mut dx = 96u32;
            let mut dy = 96u32;
            if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) == 0 && dx > 0 && dy > 0
            {
                return (dx, dy);
            }
        }
    }
    (96, 96)
}

pub fn get_running_process_names() -> HashSet<String> {
    let mut names = HashSet::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return names;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let mut exe = String::from_utf16_lossy(&entry.szExeFile[..end]).to_ascii_lowercase();
                if let Some(stripped) = exe.strip_suffix(".exe") {
                    exe = stripped.to_string();
                }
                if !exe.trim().is_empty() {
                    names.insert(exe);
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    names
}

/// Captures a monitor via passive GDI `BitBlt` into a top-down RGBA buffer + optional relative cursor position.
pub fn capture_monitor_rgba(monitor_index: usize) -> Option<(Vec<u8>, u32, u32, Option<(i32, i32)>)> {
    let monitors = get_physical_monitors();
    if monitors.is_empty() {
        return None;
    }
    let mon = monitors
        .get(monitor_index)
        .unwrap_or(&monitors[0]);
    let w = mon.width;
    let h = mon.height;
    if w <= 0 || h <= 0 {
        return None;
    }

    unsafe {
        let screen_dc = GetDC(ptr::null_mut());
        if screen_dc.is_null() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(ptr::null_mut(), screen_dc);
            return None;
        }
        let bmp = CreateCompatibleBitmap(screen_dc, w, h);
        if bmp.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(ptr::null_mut(), screen_dc);
            return None;
        }
        let old = SelectObject(mem_dc, bmp);
        let ok = BitBlt(mem_dc, 0, 0, w, h, screen_dc, mon.left, mon.top, SRCCOPY);
        if ok == 0 {
            SelectObject(mem_dc, old);
            DeleteObject(bmp);
            DeleteDC(mem_dc);
            ReleaseDC(ptr::null_mut(), screen_dc);
            return None;
        }

        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
        let lines = GetDIBits(
            mem_dc,
            bmp,
            0,
            h as u32,
            buf.as_mut_ptr() as *mut _,
            &mut bmi,
            DIB_RGB_COLORS,
        );

        SelectObject(mem_dc, old);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
        ReleaseDC(ptr::null_mut(), screen_dc);

        if lines == 0 {
            return None;
        }

        // Convert BGRA -> RGBA in-place (auto-vectorized by LLVM)
        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }

        let mut pt = POINT { x: 0, y: 0 };
        let cursor = if GetCursorPos(&mut pt) != 0 {
            let rx = pt.x - mon.left;
            let ry = pt.y - mon.top;
            if rx >= 0 && rx < w && ry >= 0 && ry < h {
                Some((rx, ry))
            } else {
                None
            }
        } else {
            None
        };

        Some((buf, w as u32, h as u32, cursor))
    }
}

pub fn set_cursor_pos(x: i32, y: i32) {
    unsafe {
        SetCursorPos(x, y);
    }
}

pub fn inject_mouse_button(button: &str) {
    let (down, up) = match button {
        "right" => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        "middle" => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
    };
    unsafe {
        let inputs = [
            INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: 0,
                        dwFlags: down,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: 0,
                        dwFlags: up,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        SendInput(2, inputs.as_ptr(), size_of::<INPUT>() as i32);
    }
}

pub fn inject_mouse_wheel(delta: i32) {
    unsafe {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: delta as u32,
                    dwFlags: MOUSEEVENTF_WHEEL,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        SendInput(1, &input, size_of::<INPUT>() as i32);
    }
}

pub fn inject_virtual_key(vk: u16) {
    unsafe {
        let inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: 0,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        SendInput(2, inputs.as_ptr(), size_of::<INPUT>() as i32);
    }
}

pub fn inject_unicode_text(text: &str) {
    unsafe {
        let mut inputs = Vec::new();
        for unit in text.encode_utf16() {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        if !inputs.is_empty() {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            );
        }
    }
}
