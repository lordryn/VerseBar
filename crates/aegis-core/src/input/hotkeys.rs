//! Dual-Engine Win32 Global Hotkey Manager:
//! 1. OS-level `RegisterHotKey` pump thread
//! 2. 60 Hz `GetAsyncKeyState` hardware poller (zero-hook, 100% EAC-safe in-game fallback)
//! 3. Live interactive shortcut capture (`begin_key_capture`).

use std::collections::{HashMap, HashSet};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU,
    VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMessageW, PeekMessageW, PostThreadMessageW, MSG,
};

use super::win32::{
    capture_external_foreground_window, MOD_ALT_BITS, MOD_CONTROL_BITS, MOD_NOREPEAT_BITS,
    MOD_SHIFT_BITS, MOD_WIN_BITS, WM_APP_SYNC_BINDS, WM_HOTKEY_MSG, WM_QUIT_MSG,
};

pub const SLOT_SCAN_NOW: i32 = 101;
pub const SLOT_TOGGLE_DRAWER: i32 = 102;
pub const SLOT_COMMAND_PALETTE: i32 = 103;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedHotkey {
    pub modifiers: u32,
    pub virtual_key: u32,
    pub canonical: String,
}

static KEY_TABLE: LazyLock<HashMap<String, (u32, String)>> = LazyLock::new(build_key_table);
static DISTINCT_CAPTURE_KEYS: LazyLock<Vec<(u32, String)>> = LazyLock::new(|| {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut entries: Vec<_> = KEY_TABLE.values().cloned().collect();
    entries.sort_by_key(|(vk, _)| *vk);
    for (vk, canon) in entries {
        if seen.insert(vk) {
            out.push((vk, canon));
        }
    }
    out
});

fn build_key_table() -> HashMap<String, (u32, String)> {
    let mut map = HashMap::new();
    fn ins(map: &mut HashMap<String, (u32, String)>, k: &str, vk: u32, canon: &str) {
        map.insert(k.to_ascii_uppercase(), (vk, canon.to_string()));
    }
    ins(&mut map, "SPACE", 0x20, "Space");
    ins(&mut map, "TAB", 0x09, "Tab");
    ins(&mut map, "ENTER", 0x0D, "Enter");
    ins(&mut map, "RETURN", 0x0D, "Enter");
    ins(&mut map, "TILDE", 0xC0, "`");
    ins(&mut map, "`", 0xC0, "`");
    ins(&mut map, "BACKQUOTE", 0xC0, "`");
    ins(&mut map, "BACKSLASH", 0xDC, "\\");
    ins(&mut map, "\\", 0xDC, "\\");
    ins(&mut map, "SLASH", 0xBF, "/");
    ins(&mut map, "/", 0xBF, "/");
    ins(&mut map, "MINUS", 0xBD, "-");
    ins(&mut map, "-", 0xBD, "-");
    ins(&mut map, "EQUALS", 0xBB, "=");
    ins(&mut map, "=", 0xBB, "=");
    ins(&mut map, "[", 0xDB, "[");
    ins(&mut map, "]", 0xDD, "]");
    ins(&mut map, ";", 0xBA, ";");
    ins(&mut map, "'", 0xDE, "'");
    ins(&mut map, ",", 0xBC, ",");
    ins(&mut map, ".", 0xBE, ".");
    ins(&mut map, "BACKSPACE", 0x08, "Backspace");
    ins(&mut map, "CAPSLOCK", 0x14, "CapsLock");
    ins(&mut map, "INSERT", 0x2D, "Insert");
    ins(&mut map, "INS", 0x2D, "Insert");
    ins(&mut map, "DELETE", 0x2E, "Delete");
    ins(&mut map, "DEL", 0x2E, "Delete");
    ins(&mut map, "HOME", 0x24, "Home");
    ins(&mut map, "END", 0x23, "End");
    ins(&mut map, "PAGEUP", 0x21, "PageUp");
    ins(&mut map, "PGUP", 0x21, "PageUp");
    ins(&mut map, "PAGEDOWN", 0x22, "PageDown");
    ins(&mut map, "PGDN", 0x22, "PageDown");
    ins(&mut map, "PAUSE", 0x13, "Pause");
    ins(&mut map, "SCROLLLOCK", 0x91, "ScrollLock");
    ins(&mut map, "UP", 0x26, "Up");
    ins(&mut map, "DOWN", 0x28, "Down");
    ins(&mut map, "LEFT", 0x25, "Left");
    ins(&mut map, "RIGHT", 0x27, "Right");

    for f in 1..=24u32 {
        let lbl = format!("F{}", f);
        map.insert(lbl.clone(), (0x70 + (f - 1), lbl));
    }
    for c in b'A'..=b'Z' {
        let s = (c as char).to_string();
        map.insert(s.clone(), (c as u32, s));
    }
    for d in b'0'..=b'9' {
        let s = (d as char).to_string();
        map.insert(s.clone(), (d as u32, s));
    }
    for n in 0..=9u32 {
        map.insert(format!("NUM{}", n), (0x60 + n, format!("Num{}", n)));
    }
    ins(&mut map, "NUM*", 0x6A, "Num*");
    ins(&mut map, "NUM+", 0x6B, "Num+");
    ins(&mut map, "NUM-", 0x6D, "Num-");
    ins(&mut map, "NUM.", 0x6E, "Num.");
    ins(&mut map, "NUM/", 0x6F, "Num/");
    map
}

pub fn parse_hotkey_spec(spec: &str) -> Option<ParsedHotkey> {
    let raw = spec.trim();
    if raw.is_empty()
        || raw.eq_ignore_ascii_case("off")
        || raw.eq_ignore_ascii_case("none")
        || raw.eq_ignore_ascii_case("disabled")
    {
        return Some(ParsedHotkey {
            modifiers: 0,
            virtual_key: 0,
            canonical: "Off".to_string(),
        });
    }

    let parts: Vec<&str> = raw
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return None;
    }

    let mut mods = 0u32;
    let mut main_tok: Option<&str> = None;

    for p in parts {
        match p.to_ascii_uppercase().as_str() {
            "CTRL" | "CONTROL" => mods |= MOD_CONTROL_BITS,
            "ALT" => mods |= MOD_ALT_BITS,
            "SHIFT" => mods |= MOD_SHIFT_BITS,
            "WIN" | "WINDOWS" => mods |= MOD_WIN_BITS,
            _ => {
                if main_tok.is_some() {
                    return None;
                }
                main_tok = Some(p);
            }
        }
    }

    let key_str = main_tok?.to_ascii_uppercase();
    let (vk, canon_key) = KEY_TABLE.get(&key_str)?;

    let mut labels = Vec::new();
    if (mods & MOD_CONTROL_BITS) != 0 {
        labels.push("Ctrl");
    }
    if (mods & MOD_ALT_BITS) != 0 {
        labels.push("Alt");
    }
    if (mods & MOD_SHIFT_BITS) != 0 {
        labels.push("Shift");
    }
    if (mods & MOD_WIN_BITS) != 0 {
        labels.push("Win");
    }
    labels.push(canon_key.as_str());

    Some(ParsedHotkey {
        modifiers: mods,
        virtual_key: *vk,
        canonical: labels.join("+"),
    })
}

struct HotkeyShared {
    desired_specs: HashMap<i32, String>,
    active_parsed: HashMap<i32, ParsedHotkey>,
    statuses: HashMap<i32, (bool, String, String)>,
    callbacks: HashMap<i32, Arc<dyn Fn() + Send + Sync>>,
    last_fired: HashMap<i32, Instant>,
    poll_latched: HashMap<i32, bool>,
    thread_id: u32,
    suspended: bool,
    capturing_key: bool,
    capture_wait_clean_release: bool,
    capture_cb: Option<Box<dyn FnOnce(Option<String>) + Send>>,
}

pub struct GlobalHotkeyManager {
    shared: Arc<(Mutex<HotkeyShared>, Condvar)>,
    disposed: Arc<AtomicBool>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl Default for GlobalHotkeyManager {
    fn default() -> Self {
        Self::new()
    }
}

impl GlobalHotkeyManager {
    pub fn new() -> Self {
        Self {
            shared: Arc::new((
                Mutex::new(HotkeyShared {
                    desired_specs: HashMap::new(),
                    active_parsed: HashMap::new(),
                    statuses: HashMap::new(),
                    callbacks: HashMap::new(),
                    last_fired: HashMap::new(),
                    poll_latched: HashMap::new(),
                    thread_id: 0,
                    suspended: false,
                    capturing_key: false,
                    capture_wait_clean_release: false,
                    capture_cb: None,
                }),
                Condvar::new(),
            )),
            disposed: Arc::new(AtomicBool::new(false)),
            threads: Mutex::new(Vec::new()),
        }
    }

    pub fn parse_hotkey_spec(spec: &str) -> Option<ParsedHotkey> {
        parse_hotkey_spec(spec)
    }

    pub fn register_slot<F: Fn() + Send + Sync + 'static>(
        &self,
        slot_id: i32,
        initial_spec: &str,
        on_triggered: F,
    ) {
        if let Ok(mut g) = self.shared.0.lock() {
            g.callbacks.insert(slot_id, Arc::new(on_triggered));
            let parsed = parse_hotkey_spec(initial_spec);
            g.desired_specs.insert(
                slot_id,
                parsed
                    .as_ref()
                    .map(|p| p.canonical.clone())
                    .unwrap_or_else(|| initial_spec.to_string()),
            );
            if let Some(p) = parsed {
                g.active_parsed.insert(slot_id, p);
            }
        }
        self.request_sync();
    }

    pub fn set_slot_hotkey(&self, slot_id: i32, spec: &str) -> (bool, String, String) {
        let Some(parsed) = parse_hotkey_spec(spec) else {
            let err = (
                false,
                spec.to_string(),
                format!("Invalid hotkey '{}'", spec),
            );
            if let Ok(mut g) = self.shared.0.lock() {
                g.statuses.insert(slot_id, err.clone());
            }
            return err;
        };

        if let Ok(mut g) = self.shared.0.lock() {
            g.desired_specs.insert(slot_id, parsed.canonical.clone());
            g.active_parsed.insert(slot_id, parsed.clone());
            g.poll_latched.insert(slot_id, true);
            g.statuses
                .entry(slot_id)
                .or_insert_with(|| (true, parsed.canonical.clone(), "Configured".to_string()));
        }
        self.request_sync();
        self.get_slot_status(slot_id)
    }

    pub fn get_slot_status(&self, slot_id: i32) -> (bool, String, String) {
        self.shared
            .0
            .lock()
            .ok()
            .and_then(|g| g.statuses.get(&slot_id).cloned())
            .unwrap_or_else(|| (false, "Off".to_string(), "Uninitialized".to_string()))
    }

    pub fn begin_key_capture<F: FnOnce(Option<String>) + Send + 'static>(&self, on_captured: Option<F>) {
        if let Ok(mut g) = self.shared.0.lock() {
            match on_captured {
                None => {
                    g.capturing_key = false;
                    g.capture_cb = None;
                    g.suspended = false;
                }
                Some(cb) => {
                    g.capturing_key = true;
                    g.capture_wait_clean_release = true;
                    g.capture_cb = Some(Box::new(cb));
                    g.suspended = true;
                }
            }
        }
        self.request_sync();
    }

    pub fn start(&self) {
        let Ok(mut th) = self.threads.lock() else {
            eprintln!("[VerseBar][Hotkeys] threads mutex poisoned; cannot start");
            return;
        };
        if !th.is_empty() {
            return;
        }
        self.disposed.store(false, Ordering::SeqCst);

        let shared_pump = Arc::clone(&self.shared);
        let disp_pump = Arc::clone(&self.disposed);
        let pump_handle = match thread::Builder::new()
            .name("VerseBarWin32Hotkeys".into())
            .spawn(move || message_pump_loop(shared_pump, disp_pump))
        {
            Ok(h) => h,
            Err(e) => {
                eprintln!("[VerseBar][Hotkeys] failed to spawn hotkey pump thread: {}", e);
                return;
            }
        };

        // Wait up to 1.5s for pump thread_id
        if let Ok(guard) = self.shared.0.lock() {
            let _ = self
                .shared
                .1
                .wait_timeout_while(guard, Duration::from_millis(1500), |s| s.thread_id == 0);
        }

        let shared_poll = Arc::clone(&self.shared);
        let disp_poll = Arc::clone(&self.disposed);
        let poll_handle = match thread::Builder::new()
            .name("VerseBarAsyncKeyPoller".into())
            .spawn(move || hardware_key_poll_loop(shared_poll, disp_poll))
        {
            Ok(h) => h,
            Err(e) => {
                eprintln!("[VerseBar][Hotkeys] failed to spawn hotkey poll thread: {}", e);
                th.push(pump_handle);
                return;
            }
        };

        th.push(pump_handle);
        th.push(poll_handle);
        drop(th);
        self.request_sync();
    }

    fn request_sync(&self) {
        let tid = self
            .shared
            .0
            .lock()
            .map(|g| g.thread_id)
            .unwrap_or(0);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_APP_SYNC_BINDS, 0, 0);
            }
        }
    }
}

impl Drop for GlobalHotkeyManager {
    fn drop(&mut self) {
        self.disposed.store(true, Ordering::SeqCst);
        let tid = self
            .shared
            .0
            .lock()
            .map(|g| g.thread_id)
            .unwrap_or(0);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_QUIT_MSG, 0, 0);
            }
        }
        if let Ok(mut th) = self.threads.lock() {
            for handle in th.drain(..) {
                let _ = handle.join();
            }
        }
    }
}

fn try_dispatch_slot(shared: &Arc<(Mutex<HotkeyShared>, Condvar)>, disposed: &AtomicBool, slot_id: i32) {
    if disposed.load(Ordering::Relaxed) {
        return;
    }
    let cb = {
        let Ok(mut g) = shared.0.lock() else { return };
        if g.suspended || g.capturing_key {
            return;
        }
        let now = Instant::now();
        if let Some(prev) = g.last_fired.get(&slot_id) {
            if now.duration_since(*prev) < Duration::from_millis(280) {
                return;
            }
        }
        g.last_fired.insert(slot_id, now);
        g.poll_latched.insert(slot_id, true);
        g.callbacks.get(&slot_id).cloned()
    };
    if let Some(cb) = cb {
        capture_external_foreground_window();
        cb();
    }
}

fn read_current_modifiers() -> u32 {
    unsafe {
        let mut mods = 0u32;
        if (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0 {
            mods |= MOD_CONTROL_BITS;
        }
        if (GetAsyncKeyState(VK_MENU as i32) as u16 & 0x8000) != 0 {
            mods |= MOD_ALT_BITS;
        }
        if (GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0 {
            mods |= MOD_SHIFT_BITS;
        }
        if (((GetAsyncKeyState(VK_LWIN as i32) | GetAsyncKeyState(VK_RWIN as i32)) as u16) & 0x8000)
            != 0
        {
            mods |= MOD_WIN_BITS;
        }
        mods
    }
}

fn hardware_key_poll_loop(shared: Arc<(Mutex<HotkeyShared>, Condvar)>, disposed: Arc<AtomicBool>) {
    while !disposed.load(Ordering::Relaxed) {
        let is_capturing = shared
            .0
            .lock()
            .map(|g| g.capturing_key)
            .unwrap_or(false);

        if is_capturing {
            poll_capture_step(&shared);
        } else {
            poll_active_slots_step(&shared, &disposed);
        }
        thread::sleep(Duration::from_millis(16));
    }
}

fn poll_capture_step(shared: &Arc<(Mutex<HotkeyShared>, Condvar)>) {
    unsafe {
        if (GetAsyncKeyState(VK_ESCAPE as i32) as u16 & 0x8000) != 0 {
            let cb = if let Ok(mut g) = shared.0.lock() {
                g.capturing_key = false;
                g.suspended = false;
                let tid = g.thread_id;
                let cb = g.capture_cb.take();
                if tid != 0 {
                    PostThreadMessageW(tid, WM_APP_SYNC_BINDS, 0, 0);
                }
                cb
            } else {
                None
            };
            if let Some(cb) = cb {
                cb(None);
            }
            return;
        }

        let mods = read_current_modifiers();
        let mut hit_key: Option<(u32, String)> = None;
        for (vk, canon) in DISTINCT_CAPTURE_KEYS.iter() {
            if (GetAsyncKeyState(*vk as i32) as u16 & 0x8000) != 0 {
                hit_key = Some((*vk, canon.clone()));
                break;
            }
        }

        if let Ok(mut g) = shared.0.lock() {
            if g.capture_wait_clean_release {
                if hit_key.is_none() && mods == 0 {
                    g.capture_wait_clean_release = false;
                }
                return;
            }
        }

        let Some((_, canon_key)) = hit_key else {
            return;
        };

        let mut parts = Vec::new();
        if (mods & MOD_CONTROL_BITS) != 0 {
            parts.push("Ctrl");
        }
        if (mods & MOD_ALT_BITS) != 0 {
            parts.push("Alt");
        }
        if (mods & MOD_SHIFT_BITS) != 0 {
            parts.push("Shift");
        }
        if (mods & MOD_WIN_BITS) != 0 {
            parts.push("Win");
        }
        parts.push(canon_key.as_str());
        let captured = parts.join("+");

        let cb = if let Ok(mut g) = shared.0.lock() {
            g.capturing_key = false;
            g.suspended = false;
            let keys: Vec<i32> = g.active_parsed.keys().copied().collect();
            for k in keys {
                g.poll_latched.insert(k, true);
            }
            let tid = g.thread_id;
            if tid != 0 {
                PostThreadMessageW(tid, WM_APP_SYNC_BINDS, 0, 0);
            }
            g.capture_cb.take()
        } else {
            None
        };
        if let Some(cb) = cb {
            cb(Some(captured));
        }
    }
}

fn poll_active_slots_step(shared: &Arc<(Mutex<HotkeyShared>, Condvar)>, disposed: &AtomicBool) {
    let snapshot: Vec<(i32, ParsedHotkey)> = {
        let Ok(g) = shared.0.lock() else { return };
        if g.suspended || g.active_parsed.is_empty() {
            return;
        }
        g.active_parsed
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect()
    };

    let current_mods = read_current_modifiers();
    let mut to_fire = Vec::new();

    for (slot_id, parsed) in snapshot {
        if parsed.virtual_key == 0 || parsed.canonical == "Off" {
            continue;
        }
        let main_down = unsafe { (GetAsyncKeyState(parsed.virtual_key as i32) as u16 & 0x8000) != 0 };
        let exact_chord = main_down && (current_mods == parsed.modifiers);

        if let Ok(mut g) = shared.0.lock() {
            let was_latched = g.poll_latched.get(&slot_id).copied().unwrap_or(false);
            if exact_chord {
                if !was_latched {
                    g.poll_latched.insert(slot_id, true);
                    to_fire.push(slot_id);
                }
            } else if !main_down {
                g.poll_latched.insert(slot_id, false);
            }
        }
    }

    for slot_id in to_fire {
        try_dispatch_slot(shared, disposed, slot_id);
    }
}

fn message_pump_loop(shared: Arc<(Mutex<HotkeyShared>, Condvar)>, disposed: Arc<AtomicBool>) {
    unsafe {
        let mut dummy: MSG = std::mem::zeroed();
        PeekMessageW(&mut dummy, ptr::null_mut(), 0, 0, 0);
        if let Ok(mut g) = shared.0.lock() {
            g.thread_id = GetCurrentThreadId();
            shared.1.notify_all();
        }

        let mut bound = HashSet::new();
        apply_binds_on_pump_thread(&shared, &mut bound);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_HOTKEY_MSG {
                try_dispatch_slot(&shared, &disposed, msg.wParam as i32);
            } else if msg.message == WM_APP_SYNC_BINDS {
                apply_binds_on_pump_thread(&shared, &mut bound);
            }
        }

        for id in bound {
            UnregisterHotKey(ptr::null_mut(), id);
        }
        if let Ok(mut g) = shared.0.lock() {
            g.thread_id = 0;
        }
    }
}

unsafe fn apply_binds_on_pump_thread(
    shared: &Arc<(Mutex<HotkeyShared>, Condvar)>,
    currently_bound: &mut HashSet<i32>,
) {
    let (desired, suspended) = {
        let Ok(g) = shared.0.lock() else { return };
        (g.desired_specs.clone(), g.suspended)
    };

    for id in currently_bound.drain() {
        UnregisterHotKey(ptr::null_mut(), id);
    }

    for (slot_id, spec) in desired {
        if suspended {
            if let Ok(mut g) = shared.0.lock() {
                g.statuses
                    .insert(slot_id, (true, spec, "Recording key...".to_string()));
            }
            continue;
        }

        let Some(parsed) = parse_hotkey_spec(&spec) else {
            if let Ok(mut g) = shared.0.lock() {
                g.statuses.insert(
                    slot_id,
                    (false, spec.clone(), format!("Invalid hotkey '{}'", spec)),
                );
                g.active_parsed.remove(&slot_id);
            }
            continue;
        };

        if let Ok(mut g) = shared.0.lock() {
            g.active_parsed.insert(slot_id, parsed.clone());
        }

        if parsed.virtual_key == 0 || parsed.canonical == "Off" {
            if let Ok(mut g) = shared.0.lock() {
                g.statuses
                    .insert(slot_id, (true, "Off".to_string(), "Off".to_string()));
            }
            continue;
        }

        let ok = RegisterHotKey(
            ptr::null_mut(),
            slot_id,
            parsed.modifiers | MOD_NOREPEAT_BITS,
            parsed.virtual_key,
        ) != 0;

        if ok {
            currently_bound.insert(slot_id);
            if let Ok(mut g) = shared.0.lock() {
                g.statuses.insert(
                    slot_id,
                    (
                        true,
                        parsed.canonical.clone(),
                        format!("{} active (Win32 + DirectInGame)", parsed.canonical),
                    ),
                );
            }
        } else {
            let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            let detail = if err == 1409 {
                "DirectInGame active (shared key)".to_string()
            } else {
                format!("DirectInGame fallback (Win32 {})", err)
            };
            if let Ok(mut g) = shared.0.lock() {
                g.statuses.insert(
                    slot_id,
                    (
                        true,
                        parsed.canonical.clone(),
                        format!("{} — {}", parsed.canonical, detail),
                    ),
                );
            }
        }
    }
}
