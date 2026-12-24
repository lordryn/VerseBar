//! Native Win32 System Tray Icon (`Shell_NotifyIconW`) & Context Menu (`CreatePopupMenu`)
//! with procedural 32x32 Cyan Shield icon — zero external crate dependencies.

use std::mem::size_of;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow, TrackPopupMenu,
    TranslateMessage, HICON, ICONINFO, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE,
    WM_LBUTTONDBLCLK, WM_RBUTTONUP, WNDCLASSW,
};

const WM_TRAY_CALLBACK: u32 = WM_APP + 77;

const CMD_OPEN_HQ: usize = 1001;
const CMD_TOGGLE_HUD_EDIT: usize = 1002;
const CMD_OPEN_PANELS: usize = 1003;
const CMD_TOGGLE_DRAWER: usize = 1004;
const CMD_CMD_PALETTE: usize = 1005;
const CMD_OPEN_VERSE: usize = 1006;
const CMD_OPEN_PYAM: usize = 1007;
const CMD_OPEN_SETTINGS: usize = 1008;
const CMD_TOGGLE_VOICE: usize = 1011;
const CMD_TOGGLE_DOCK: usize = 1012;
const CMD_DISABLE_GHOST: usize = 1013;
const CMD_QUIT: usize = 1099;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenControlCenter,
    ToggleHudEdit,
    OpenTelemetryPanels,
    ToggleDrawer,
    OpenCommandPalette,
    OpenVerseMfd,
    OpenPyamAndTimers,
    OpenSettings,
    ToggleVoiceWarnings,
    ToggleDockTopBar,
    DisableGhostClickThrough,
    Quit,
}

#[derive(Default)]
struct TrayMenuFlags {
    pub voice_checked: bool,
    pub dock_checked: bool,
}

static TRAY_GLOBAL: Mutex<Option<TrayBridge>> = Mutex::new(None);

#[derive(Clone)]
struct TrayBridge {
    flags: Arc<Mutex<TrayMenuFlags>>,
    actions: Arc<Mutex<Vec<TrayAction>>>,
    repaint_cb: Arc<dyn Fn() + Send + Sync>,
}

pub struct AegisSystemTray {
    flags: Arc<Mutex<TrayMenuFlags>>,
    actions: Arc<Mutex<Vec<TrayAction>>>,
    hwnd: Arc<Mutex<isize>>,
    disposed: Arc<AtomicBool>,
}

impl AegisSystemTray {
    pub fn spawn<F>(initial_voice: bool, initial_dock: bool, repaint_cb: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        let flags = Arc::new(Mutex::new(TrayMenuFlags {
            voice_checked: initial_voice,
            dock_checked: initial_dock,
        }));
        let actions = Arc::new(Mutex::new(Vec::new()));
        let hwnd_slot = Arc::new(Mutex::new(0isize));
        let disposed = Arc::new(AtomicBool::new(false));

        let bridge = TrayBridge {
            flags: Arc::clone(&flags),
            actions: Arc::clone(&actions),
            repaint_cb: Arc::new(repaint_cb),
        };
        if let Ok(mut g) = TRAY_GLOBAL.lock() {
            *g = Some(bridge);
        }

        let hwnd_for_thread = Arc::clone(&hwnd_slot);
        let disp_for_thread = Arc::clone(&disposed);
        thread::Builder::new()
            .name("VerseBarTray".into())
            .spawn(move || unsafe { run_tray_thread(hwnd_for_thread, disp_for_thread) })
            .ok();

        Self {
            flags,
            actions,
            hwnd: hwnd_slot,
            disposed,
        }
    }

    pub fn sync_checkmarks(&self, voice_checked: bool, dock_checked: bool) {
        if let Ok(mut g) = self.flags.lock() {
            g.voice_checked = voice_checked;
            g.dock_checked = dock_checked;
        }
    }

    pub fn drain_actions(&self) -> Vec<TrayAction> {
        let Ok(mut g) = self.actions.lock() else {
            return Vec::new();
        };
        std::mem::take(&mut *g)
    }
}

impl Drop for AegisSystemTray {
    fn drop(&mut self) {
        self.disposed.store(true, Ordering::SeqCst);
        let h = self.hwnd.lock().map(|g| *g).unwrap_or(0);
        if h != 0 {
            unsafe {
                PostMessageW(h as HWND, WM_CLOSE, 0, 0);
            }
        }
        // Clear global bridge so the Arc callbacks and queues are released on shutdown.
        if let Ok(mut g) = TRAY_GLOBAL.lock() {
            *g = None;
        }
    }
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn create_aegis_shield_hicon() -> HICON {
    let w = 32i32;
    let h = 32i32;
    let mut bgra = vec![0u32; (w * h) as usize];

    for y in 0..h {
        for x in 0..w {
            let fx = (x as f32) - 15.5;
            let fy = (y as f32) - 15.5;
            // Hexagonal tactical shield silhouette + dark core
            let in_shield = y >= 2
                && y <= 29
                && (fx.abs() <= 13.5 - ((y - 7).max(0) as f32) * 0.48)
                && (y >= 6 || fx.abs() <= 4.0 + (y as f32) * 2.1);
            if in_shield {
                let r2 = fx * fx + (fy + 0.5) * (fy + 0.5);
                let pixel = if r2 <= 34.0 {
                    0xFF09_0F1Eu32 // inner dark obsidian core
                } else {
                    0xFF06_B6D4u32 // cyan shield border
                };
                bgra[(y * w + x) as usize] = pixel;
            }
        }
    }

    let color_bmp = CreateBitmap(w, h, 1, 32, bgra.as_ptr() as *const _);
    let mask_bits = vec![0u8; ((w * h) / 8) as usize];
    let mask_bmp = CreateBitmap(w, h, 1, 1, mask_bits.as_ptr() as *const _);

    let ii = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask_bmp,
        hbmColor: color_bmp,
    };
    let icon = CreateIconIndirect(&ii);
    if !color_bmp.is_null() {
        DeleteObject(color_bmp);
    }
    if !mask_bmp.is_null() {
        DeleteObject(mask_bmp);
    }
    icon
}

unsafe fn run_tray_thread(hwnd_slot: Arc<Mutex<isize>>, disposed: Arc<AtomicBool>) {
    let hinst = GetModuleHandleW(ptr::null());
    let cls_name = wide_null("VerseBarTrayWnd");
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(tray_wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: ptr::null_mut(),
        hCursor: ptr::null_mut(),
        hbrBackground: ptr::null_mut(),
        lpszMenuName: ptr::null(),
        lpszClassName: cls_name.as_ptr(),
    };
    RegisterClassW(&wc);

    let hwnd = CreateWindowExW(
        0,
        cls_name.as_ptr(),
        cls_name.as_ptr(),
        0,
        0,
        0,
        0,
        0,
        ptr::null_mut(),
        ptr::null_mut(),
        hinst,
        ptr::null(),
    );
    if hwnd.is_null() {
        return;
    }
    if let Ok(mut g) = hwnd_slot.lock() {
        *g = hwnd as isize;
    }

    let hicon = create_aegis_shield_hicon();
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY_CALLBACK;
    nid.hIcon = hicon;

    let tip = wide_null(concat!(
        "VerseBar v",
        env!("CARGO_PKG_VERSION"),
        " — Star Citizen Cockpit Bar"
    ));
    let copy_len = tip.len().min(nid.szTip.len() - 1);
    nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);

    Shell_NotifyIconW(NIM_ADD, &nid);

    let mut msg: MSG = std::mem::zeroed();
    while !disposed.load(Ordering::Relaxed) && GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    Shell_NotifyIconW(NIM_DELETE, &nid);
    if !hicon.is_null() {
        DestroyIcon(hicon);
    }
    DestroyWindow(hwnd);
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLOSE {
        PostQuitMessage(0);
        return 0;
    }
    if msg == WM_TRAY_CALLBACK {
        let ev = (lparam as u32) & 0xFFFF;
        if ev == WM_LBUTTONDBLCLK {
            push_tray_action(TrayAction::OpenControlCenter);
            return 0;
        } else if ev == WM_RBUTTONUP {
            show_tray_popup_menu(hwnd);
            return 0;
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn show_tray_popup_menu(hwnd: HWND) {
    let (voice_on, dock_on) = TRAY_GLOBAL
        .lock()
        .ok()
        .and_then(|g| g.as_ref().cloned())
        .and_then(|b| b.flags.lock().ok().map(|f| (f.voice_checked, f.dock_checked)))
        .unwrap_or((true, true));

    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }

    let add_item = |id: usize, label: &str, checked: Option<bool>| {
        let w = wide_null(label);
        let flags = MF_STRING
            | match checked {
                Some(true) => MF_CHECKED,
                Some(false) => MF_UNCHECKED,
                None => 0,
            };
        AppendMenuW(menu, flags, id, w.as_ptr());
    };

    add_item(CMD_OPEN_HQ, "🖥 Open VerseBar Control Center", None);
    add_item(CMD_TOGGLE_HUD_EDIT, "✥ Unlock / Move Floating HUD Panels", None);
    add_item(CMD_OPEN_PANELS, "📡 Open SC 5.0 HUD Panels & Custom MFD", None);
    add_item(CMD_TOGGLE_DRAWER, "▾ Slide Tactical Drawer (Alt+Space)", None);
    add_item(CMD_CMD_PALETTE, "⚡ Tactical Command Palette (Ctrl+Shift+Space)", None);
    add_item(CMD_OPEN_VERSE, "🌐 Open Verse Tools (SCMDB / CStone / UEX)", None);
    add_item(CMD_OPEN_PYAM, "🏛 Open PYAM Executive Hangar & Timers", None);
    add_item(CMD_OPEN_SETTINGS, "⚙️ Open Keybinds, Voice & Settings", None);
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    add_item(
        CMD_TOGGLE_VOICE,
        "🗣️ Cockpit Voice Warnings (Bitchin' Betty)",
        Some(voice_on),
    );
    add_item(
        CMD_TOGGLE_DOCK,
        "🧲 Dock Top Bar (Windowed Apps Meet Bar)",
        Some(dock_on),
    );
    add_item(CMD_DISABLE_GHOST, "👻 Disable Ghost Click-Through", None);
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    add_item(CMD_QUIT, "✕ Quit VerseBar", None);

    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let selected = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        ptr::null(),
    ) as usize;
    DestroyMenu(menu);

    let action = match selected {
        CMD_OPEN_HQ => Some(TrayAction::OpenControlCenter),
        CMD_TOGGLE_HUD_EDIT => Some(TrayAction::ToggleHudEdit),
        CMD_OPEN_PANELS => Some(TrayAction::OpenTelemetryPanels),
        CMD_TOGGLE_DRAWER => Some(TrayAction::ToggleDrawer),
        CMD_CMD_PALETTE => Some(TrayAction::OpenCommandPalette),
        CMD_OPEN_VERSE => Some(TrayAction::OpenVerseMfd),
        CMD_OPEN_PYAM => Some(TrayAction::OpenPyamAndTimers),
        CMD_OPEN_SETTINGS => Some(TrayAction::OpenSettings),
        CMD_TOGGLE_VOICE => Some(TrayAction::ToggleVoiceWarnings),
        CMD_TOGGLE_DOCK => Some(TrayAction::ToggleDockTopBar),
        CMD_DISABLE_GHOST => Some(TrayAction::DisableGhostClickThrough),
        CMD_QUIT => Some(TrayAction::Quit),
        _ => None,
    };
    if let Some(act) = action {
        push_tray_action(act);
    }
}

fn push_tray_action(act: TrayAction) {
    if let Ok(g) = TRAY_GLOBAL.lock() {
        if let Some(ref b) = *g {
            if let Ok(mut q) = b.actions.lock() {
                q.push(act);
            }
            (b.repaint_cb)();
        }
    }
}
