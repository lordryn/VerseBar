//! Dynamic `SDL3.dll` VKB Gladiator EVO HOSAS (231D:0201 Left, 231D:0200 Right, 231D:011F T-Rudder)
//! chord watcher & Star Citizen `actionmaps.xml` conflict auditor.

use std::collections::{HashMap, HashSet};
use std::ffi::CStr;
use std::fs;
use std::os::raw::c_char;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use libloading::Library;
use regex::Regex;

use crate::security::dpapi::{local_app_data_dir, user_profile_dir};

pub const SDL_INIT_JOYSTICK: u32 = 0x0000_0200;

static RE_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(L|R|RUD|J[1-8])[:\-](?:B0*([1-9]\d?)|HAT_(UP|DOWN|LEFT|RIGHT))$").unwrap()
});
static RE_XXE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<!\s*(?:DOCTYPE|ENTITY)\b").unwrap());
static RE_XML_OPTIONS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)<options\b[^>]*type\s*=\s*"joystick"[^>]*instance\s*=\s*"(\d+)"[^>]*Product\s*=\s*"([^"]*)""#)
        .unwrap()
});
static RE_XML_ACTION_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<action\b[^>]*name\s*=\s*"([^"]+)"[^>]*>(.*?)</action>"#).unwrap()
});
static RE_XML_REBIND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)<rebind\b[^>]*input\s*=\s*"(js\d+)_(?:([a-z0-9_]+)\+)?(button\d+|hat1_[a-z]+)""#)
        .unwrap()
});

// =============================================================================
// Dynamic SDL3 FFI Loader
// =============================================================================

type SdlInitFn = unsafe extern "C" fn(u32) -> bool;
type SdlUpdateJoysticksFn = unsafe extern "C" fn();
type SdlGetJoysticksFn = unsafe extern "C" fn(*mut i32) -> *mut u32;
type SdlOpenJoystickFn = unsafe extern "C" fn(u32) -> *mut std::ffi::c_void;
type SdlCloseJoystickFn = unsafe extern "C" fn(*mut std::ffi::c_void);
type SdlGetJoystickNameFn = unsafe extern "C" fn(*mut std::ffi::c_void) -> *const c_char;
type SdlGetJoystickVendorFn = unsafe extern "C" fn(*mut std::ffi::c_void) -> u16;
type SdlGetJoystickProductFn = unsafe extern "C" fn(*mut std::ffi::c_void) -> u16;
type SdlGetNumButtonsFn = unsafe extern "C" fn(*mut std::ffi::c_void) -> i32;
type SdlGetButtonFn = unsafe extern "C" fn(*mut std::ffi::c_void, i32) -> bool;
type SdlGetNumHatsFn = unsafe extern "C" fn(*mut std::ffi::c_void) -> i32;
type SdlGetHatFn = unsafe extern "C" fn(*mut std::ffi::c_void, i32) -> u8;
type SdlFreeFn = unsafe extern "C" fn(*mut std::ffi::c_void);

pub struct Sdl3Library {
    _lib: Library,
    pub loaded_path: PathBuf,
    update_joysticks: SdlUpdateJoysticksFn,
    get_joysticks: SdlGetJoysticksFn,
    open_joystick: SdlOpenJoystickFn,
    close_joystick: SdlCloseJoystickFn,
    get_name: SdlGetJoystickNameFn,
    get_vendor: SdlGetJoystickVendorFn,
    get_product: SdlGetJoystickProductFn,
    get_num_buttons: SdlGetNumButtonsFn,
    get_button: SdlGetButtonFn,
    get_num_hats: SdlGetNumHatsFn,
    get_hat: SdlGetHatFn,
    sdl_free: Option<SdlFreeFn>,
}

impl Sdl3Library {
    pub fn candidate_paths() -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                out.push(dir.join("SDL3.dll"));
            }
        }
        out.push(local_app_data_dir().join("VerseBar").join("SDL3.dll"));
        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                out.push(dir.join("SDL3.dll"));
            }
        }
        out
    }

    pub fn try_load() -> Option<Self> {
        for cand in Self::candidate_paths() {
            if !cand.is_file() {
                continue;
            }
            unsafe {
                let Ok(lib) = Library::new(&cand) else {
                    continue;
                };
                if let Some(loaded) = Self::from_library(lib, cand) {
                    return Some(loaded);
                }
            }
        }
        None
    }

    unsafe fn from_library(lib: Library, path: PathBuf) -> Option<Self> {
        let init = *lib.get::<SdlInitFn>(b"SDL_Init\0").ok()?;
        let update_joysticks = *lib.get::<SdlUpdateJoysticksFn>(b"SDL_UpdateJoysticks\0").ok()?;
        let get_joysticks = *lib.get::<SdlGetJoysticksFn>(b"SDL_GetJoysticks\0").ok()?;
        let open_joystick = *lib.get::<SdlOpenJoystickFn>(b"SDL_OpenJoystick\0").ok()?;
        let close_joystick = *lib.get::<SdlCloseJoystickFn>(b"SDL_CloseJoystick\0").ok()?;
        let get_name = *lib.get::<SdlGetJoystickNameFn>(b"SDL_GetJoystickName\0").ok()?;
        let get_vendor = *lib.get::<SdlGetJoystickVendorFn>(b"SDL_GetJoystickVendor\0").ok()?;
        let get_product = *lib.get::<SdlGetJoystickProductFn>(b"SDL_GetJoystickProduct\0").ok()?;
        let get_num_buttons = *lib
            .get::<SdlGetNumButtonsFn>(b"SDL_GetNumJoystickButtons\0")
            .ok()?;
        let get_button = *lib
            .get::<SdlGetButtonFn>(b"SDL_GetJoystickButton\0")
            .ok()?;
        let get_num_hats = *lib
            .get::<SdlGetNumHatsFn>(b"SDL_GetNumJoystickHats\0")
            .ok()?;
        let get_hat = *lib.get::<SdlGetHatFn>(b"SDL_GetJoystickHat\0").ok()?;
        let sdl_free = lib.get::<SdlFreeFn>(b"SDL_free\0").ok().map(|s| *s);

        let _ = init(SDL_INIT_JOYSTICK);
        Some(Self {
            _lib: lib,
            loaded_path: path,
            update_joysticks,
            get_joysticks,
            open_joystick,
            close_joystick,
            get_name,
            get_vendor,
            get_product,
            get_num_buttons,
            get_button,
            get_num_hats,
            get_hat,
            sdl_free,
        })
    }

    pub fn close_all_handles(&self, handles: &mut Vec<(String, *mut std::ffi::c_void)>) {
        unsafe {
            for (_, ptr) in handles.drain(..) {
                if !ptr.is_null() {
                    (self.close_joystick)(ptr);
                }
            }
        }
    }

    pub fn poll_down_tokens(&self, handles: &mut Vec<(String, *mut std::ffi::c_void)>, rescan: bool) -> HashSet<String> {
        unsafe {
            (self.update_joysticks)();
            if rescan {
                for (_, ptr) in handles.drain(..) {
                    if !ptr.is_null() {
                        (self.close_joystick)(ptr);
                    }
                }
                let mut count = 0i32;
                let ids_ptr = (self.get_joysticks)(&mut count);
                if !ids_ptr.is_null() && count > 0 {
                    let ids = std::slice::from_raw_parts(ids_ptr, count as usize);
                    let mut generic_idx = 1usize;
                    for &id in ids {
                        let joy = (self.open_joystick)(id);
                        if joy.is_null() {
                            continue;
                        }
                        let vid = (self.get_vendor)(joy);
                        let pid = (self.get_product)(joy);
                        if vid == 0x214E {
                            // Ignore Swiftpoint Z3 gaming mouse joystick HID
                            (self.close_joystick)(joy);
                            continue;
                        }
                        let btns = (self.get_num_buttons)(joy);
                        let side = match (vid, pid) {
                            (0x231D, 0x0201) => Some("L".to_string()),
                            (0x231D, 0x0200) => Some("R".to_string()),
                            (0x231D, 0x011F) => Some("RUD".to_string()),
                            _ => {
                                let name_ptr = (self.get_name)(joy);
                                let name = if !name_ptr.is_null() {
                                    CStr::from_ptr(name_ptr).to_string_lossy().to_ascii_uppercase()
                                } else {
                                    String::new()
                                };
                                if name.contains("0201") || name.contains(" EVO L") || name.contains(" OT L") {
                                    Some("L".to_string())
                                } else if name.contains("0200") || name.contains(" EVO R") {
                                    Some("R".to_string())
                                } else if btns >= 8 && generic_idx <= 8 {
                                    let s = format!("J{}", generic_idx);
                                    generic_idx += 1;
                                    Some(s)
                                } else {
                                    None
                                }
                            }
                        };
                        if let Some(s) = side {
                            handles.push((s, joy));
                        } else {
                            (self.close_joystick)(joy);
                        }
                    }
                }
                if !ids_ptr.is_null() {
                    if let Some(free_fn) = self.sdl_free {
                        free_fn(ids_ptr as *mut _);
                    }
                }
            }

            let mut down = HashSet::new();
            for (side, joy) in handles.iter() {
                let n_btns = (self.get_num_buttons)(*joy).min(64);
                for b in 0..n_btns {
                    if (self.get_button)(*joy, b) {
                        down.insert(format!("{}:B{}", side, b + 1));
                    }
                }
                let n_hats = (self.get_num_hats)(*joy);
                if n_hats > 0 {
                    let mask = (self.get_hat)(*joy, 0);
                    if (mask & 0x01) != 0 {
                        down.insert(format!("{}:HAT_UP", side));
                    }
                    if (mask & 0x02) != 0 {
                        down.insert(format!("{}:HAT_RIGHT", side));
                    }
                    if (mask & 0x04) != 0 {
                        down.insert(format!("{}:HAT_DOWN", side));
                    }
                    if (mask & 0x08) != 0 {
                        down.insert(format!("{}:HAT_LEFT", side));
                    }
                }
            }
            down
        }
    }
}

// =============================================================================
// Chord Normalization & Sdl3HosasWatcher
// =============================================================================

pub fn normalize_hosas_token(tok: &str) -> Option<String> {
    let caps = RE_TOKEN.captures(tok.trim())?;
    let side = caps.get(1)?.as_str().to_ascii_uppercase();
    if let Some(btn_m) = caps.get(2) {
        let n: u32 = btn_m.as_str().parse().ok()?;
        if !(1..=64).contains(&n) {
            return None;
        }
        Some(format!("{}:B{}", side, n))
    } else if let Some(hat_m) = caps.get(3) {
        Some(format!("{}:HAT_{}", side, hat_m.as_str().to_ascii_uppercase()))
    } else {
        None
    }
}

pub fn parse_hosas_bind_spec(spec: &str) -> Result<Vec<String>, String> {
    let raw = spec.trim();
    if raw.is_empty()
        || raw.eq_ignore_ascii_case("off")
        || raw.eq_ignore_ascii_case("none")
        || raw.eq_ignore_ascii_case("disabled")
        || raw.eq_ignore_ascii_case("unbound")
    {
        return Ok(Vec::new()); // Canonical "Off"
    }
    let parts: Vec<&str> = raw.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() || parts.len() > 2 {
        return Err(format!("Invalid HOSAS chord '{}'", spec));
    }
    let mut out = Vec::with_capacity(parts.len());
    for p in parts {
        let norm = normalize_hosas_token(p).ok_or_else(|| format!("Invalid stick button '{}'", p))?;
        if out.contains(&norm) {
            return Err("Duplicate button in HOSAS chord".to_string());
        }
        out.push(norm);
    }
    Ok(out)
}

pub fn canonicalize_hosas_bind(spec: &str) -> Result<String, String> {
    let toks = parse_hosas_bind_spec(spec)?;
    if toks.is_empty() {
        Ok("Off".to_string())
    } else {
        Ok(toks.join("+"))
    }
}

#[derive(Debug, Clone, Default)]
pub struct HosasStepEval {
    pub should_fire: bool,
    pub capture_progress_text: Option<String>,
    pub captured_spec: Option<String>,
}

struct WatcherState {
    tokens: Vec<String>,
    canonical: String,
    latched: bool,
    wrong_order_suppressed: bool,
    capturing: bool,
    capture_two_buttons: bool,
    capture_wait_clean: bool,
    capture_first: Option<String>,
}

pub struct Sdl3HosasWatcher {
    state: Arc<Mutex<WatcherState>>,
    disposed: Arc<AtomicBool>,
    callback: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>,
    sdl_status: Arc<Mutex<String>>,
    poll_handle: Mutex<Option<thread::JoinHandle<()>>>,
}

impl Default for Sdl3HosasWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Sdl3HosasWatcher {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(WatcherState {
                tokens: Vec::new(),
                canonical: "Off".to_string(),
                latched: false,
                wrong_order_suppressed: false,
                capturing: false,
                capture_two_buttons: false,
                capture_wait_clean: false,
                capture_first: None,
            })),
            disposed: Arc::new(AtomicBool::new(false)),
            callback: Arc::new(Mutex::new(None)),
            sdl_status: Arc::new(Mutex::new("Idle".to_string())),
            poll_handle: Mutex::new(None),
        }
    }

    pub fn sdl_status(&self) -> String {
        self.sdl_status
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "Unknown".to_string())
    }

    pub fn set_on_triggered<F: Fn() + Send + Sync + 'static>(&self, cb: F) {
        if let Ok(mut g) = self.callback.lock() {
            *g = Some(Arc::new(cb));
        }
    }

    pub fn set_bind(&self, spec: &str, _emit: bool) -> (bool, String, String) {
        match parse_hosas_bind_spec(spec) {
            Ok(toks) => {
                let canon = if toks.is_empty() {
                    "Off".to_string()
                } else {
                    toks.join("+")
                };
                if let Ok(mut g) = self.state.lock() {
                    g.tokens = toks;
                    g.canonical = canon.clone();
                    g.latched = false;
                    g.wrong_order_suppressed = false;
                }
                (true, canon.clone(), format!("HOSAS bind set to {}", canon))
            }
            Err(e) => (false, spec.to_string(), e),
        }
    }

    pub fn canonical_bind(&self) -> String {
        self.state
            .lock()
            .map(|g| g.canonical.clone())
            .unwrap_or_else(|_| "Off".to_string())
    }

    pub fn begin_capture(&self, two_buttons: bool) {
        if let Ok(mut g) = self.state.lock() {
            g.capturing = true;
            g.capture_two_buttons = two_buttons;
            g.capture_wait_clean = true;
            g.capture_first = None;
        }
    }

    pub fn cancel_capture(&self) {
        if let Ok(mut g) = self.state.lock() {
            g.capturing = false;
            g.capture_first = None;
        }
    }

    /// Pure deterministic step evaluator tested directly by unit tests and driven by the 50 Hz SDL3 thread.
    pub fn evaluate_step(&self, cur_down: &HashSet<String>, prev_down: &HashSet<String>) -> HosasStepEval {
        let Ok(mut g) = self.state.lock() else {
            return HosasStepEval::default();
        };

        if g.capturing {
            if g.capture_wait_clean {
                if cur_down.is_empty() {
                    g.capture_wait_clean = false;
                }
                if cur_down.is_empty() {
                    return HosasStepEval::default();
                }
            }

            let mut newly_pressed: Vec<String> = cur_down.difference(prev_down).cloned().collect();
            newly_pressed.sort();

            if !g.capture_two_buttons {
                if let Some(tok) = newly_pressed.first() {
                    g.capturing = false;
                    g.latched = true;
                    return HosasStepEval {
                        should_fire: false,
                        capture_progress_text: None,
                        captured_spec: Some(tok.clone()),
                    };
                }
                return HosasStepEval::default();
            }

            if g.capture_first.is_none() {
                if let Some(first) = newly_pressed.first() {
                    g.capture_first = Some(first.clone());
                    return HosasStepEval {
                        should_fire: false,
                        capture_progress_text: Some(format!("{} + ...", first)),
                        captured_spec: None,
                    };
                }
            } else if let Some(first) = g.capture_first.clone() {
                if let Some(second) = newly_pressed.iter().find(|t| *t != &first) {
                    let spec = if second == "L:B5" && first != "L:B5" {
                        format!("L:B5+{}", first)
                    } else {
                        format!("{}+{}", first, second)
                    };
                    g.capturing = false;
                    g.capture_first = None;
                    g.latched = true;
                    return HosasStepEval {
                        should_fire: false,
                        capture_progress_text: None,
                        captured_spec: Some(spec),
                    };
                }
                if !cur_down.contains(&first) {
                    g.capture_first = None;
                }
            }
            return HosasStepEval::default();
        }

        if g.tokens.is_empty() {
            return HosasStepEval::default();
        }

        if g.tokens.len() == 1 {
            let tok = &g.tokens[0];
            let is_down = cur_down.contains(tok);
            let was_down = prev_down.contains(tok);
            if is_down && !was_down && !g.latched {
                g.latched = true;
                return HosasStepEval {
                    should_fire: true,
                    ..Default::default()
                };
            }
            if !is_down {
                g.latched = false;
            }
            return HosasStepEval::default();
        }

        // 2-token chord
        let mod_tok = g.tokens[0].clone();
        let trig_tok = g.tokens[1].clone();
        let mod_down = cur_down.contains(&mod_tok);
        let trig_down = cur_down.contains(&trig_tok);
        let both_down = mod_down && trig_down;

        if !mod_down && !trig_down {
            g.latched = false;
            g.wrong_order_suppressed = false;
            return HosasStepEval::default();
        }
        if !both_down {
            g.latched = false;
        }

        let is_symmetric_pinkies = (mod_tok == "L:B5" && trig_tok == "R:B5")
            || (mod_tok == "R:B5" && trig_tok == "L:B5");

        if is_symmetric_pinkies {
            let newly_any = !prev_down.contains(&mod_tok) || !prev_down.contains(&trig_tok);
            if both_down && newly_any && !g.latched {
                g.latched = true;
                return HosasStepEval {
                    should_fire: true,
                    ..Default::default()
                };
            }
        } else {
            // Modifier-first strict rule: if trigger was pressed BEFORE modifier, suppress until clean release!
            if trig_down && !mod_down && !prev_down.contains(&mod_tok) {
                g.wrong_order_suppressed = true;
            }
            if !trig_down {
                g.wrong_order_suppressed = false;
            }

            let trig_newly_pressed = trig_down && !prev_down.contains(&trig_tok);
            if both_down && trig_newly_pressed && !g.wrong_order_suppressed && !g.latched {
                g.latched = true;
                return HosasStepEval {
                    should_fire: true,
                    ..Default::default()
                };
            }
        }

        HosasStepEval::default()
    }

    pub fn start_polling(&self) {
        let Ok(mut slot) = self.poll_handle.lock() else {
            return;
        };
        if slot.is_some() {
            return;
        }
        self.disposed.store(false, Ordering::SeqCst);

        let state = Arc::clone(&self.state);
        let disposed = Arc::clone(&self.disposed);
        let cb_slot = Arc::clone(&self.callback);
        let status_slot = Arc::clone(&self.sdl_status);
        let watcher_clone = Self {
            state,
            disposed: Arc::clone(&disposed),
            callback: cb_slot,
            sdl_status: Arc::clone(&status_slot),
            poll_handle: Mutex::new(None),
        };

        match thread::Builder::new()
            .name("VerseBarSdl3HosasPoller".into())
            .spawn(move || {
                let Some(sdl) = Sdl3Library::try_load() else {
                    if let Ok(mut s) = status_slot.lock() {
                        *s = "SDL3.dll not found (place beside versebar.exe, in %LOCALAPPDATA%\\VerseBar, or on PATH)".to_string();
                    }
                    eprintln!("[VerseBar][SDL3] SDL3.dll not found; HOSAS polling disabled");
                    return;
                };
                if let Ok(mut s) = status_slot.lock() {
                    *s = format!("Loaded: {}", sdl.loaded_path.display());
                }
                let mut handles = Vec::new();
                let mut prev_down = HashSet::new();
                let mut last_scan = Instant::now() - Duration::from_secs(60);

                while !disposed.load(Ordering::Relaxed) {
                    let has_lr = handles.iter().any(|(s, _)| s == "L")
                        && handles.iter().any(|(s, _)| s == "R");
                    let scan_interval = if has_lr {
                        Duration::from_secs(15)
                    } else {
                        Duration::from_secs(3)
                    };
                    let rescan = last_scan.elapsed() >= scan_interval;
                    if rescan {
                        last_scan = Instant::now();
                    }

                    let cur_down = sdl.poll_down_tokens(&mut handles, rescan);
                    let res = watcher_clone.evaluate_step(&cur_down, &prev_down);
                    prev_down = cur_down;

                    if res.should_fire {
                        if let Ok(g) = watcher_clone.callback.lock() {
                            if let Some(cb) = g.as_ref() {
                                cb();
                            }
                        }
                    }
                    thread::sleep(Duration::from_millis(20));
                }

                sdl.close_all_handles(&mut handles);
            }) {
            Ok(handle) => {
                *slot = Some(handle);
            }
            Err(e) => {
                if let Ok(mut s) = self.sdl_status.lock() {
                    *s = format!("Failed to spawn SDL3 poller: {}", e);
                }
                eprintln!("[VerseBar][SDL3] Failed to spawn poller thread: {}", e);
            }
        }
    }
}

impl Drop for Sdl3HosasWatcher {
    fn drop(&mut self) {
        self.disposed.store(true, Ordering::SeqCst);
        if let Ok(mut slot) = self.poll_handle.lock() {
            if let Some(handle) = slot.take() {
                let _ = handle.join();
            }
        }
    }
}

// =============================================================================
// Star Citizen ActionMaps XML Conflict Auditor
// =============================================================================

#[derive(Debug, Clone)]
pub struct HosasConflictResult {
    pub has_conflict: bool,
    pub summary: String,
}

#[derive(Default)]
pub struct HosasConflictAuditor {
    /// Key: `(side, shift_layer, input_token)` e.g. `("R", "base", "B1")` or `("R", "rctrl", "B4")` -> action names
    binds: HashMap<(String, String, String), Vec<String>>,
}

impl HosasConflictAuditor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn load_default_rig_profiles(&mut self, sc_root: Option<&Path>) {
        let root = sc_root
            .map(Path::to_path_buf)
            .unwrap_or_else(crate::sc::sc5_auth::Sc5TelemetryAuth::default_sc_root);
        let actionmaps = root
            .join("LIVE")
            .join("user")
            .join("client")
            .join("0")
            .join("Profiles")
            .join("default")
            .join("actionmaps.xml");
        if actionmaps.is_file() {
            if let Ok(xml) = fs::read_to_string(&actionmaps) {
                self.load_action_maps_xml_for_test(&xml);
            }
        }
        let _ = user_profile_dir();
    }

    pub fn load_action_maps_xml_for_test(&mut self, xml: &str) {
        if xml.len() > 10 * 1024 * 1024 || RE_XXE.is_match(xml) {
            return;
        }
        let mut js_to_side: HashMap<String, String> = HashMap::new();
        for caps in RE_XML_OPTIONS.captures_iter(xml) {
            let inst = &caps[1];
            let prod = caps[2].to_ascii_uppercase();
            let side = if prod.contains("0201") || prod.contains(" EVO L") || prod.contains(" OT L") {
                Some("L")
            } else if prod.contains("0200") || prod.contains(" EVO R") {
                Some("R")
            } else if prod.contains("011F") || prod.contains("RUDDER") {
                Some("RUD")
            } else {
                None
            };
            if let Some(s) = side {
                js_to_side.insert(format!("js{}", inst), s.to_string());
            }
        }

        for act_caps in RE_XML_ACTION_BLOCK.captures_iter(xml) {
            let action_name = act_caps[1].trim().to_string();
            let body = &act_caps[2];
            for rb_caps in RE_XML_REBIND.captures_iter(body) {
                let js = rb_caps[1].to_ascii_lowercase();
                let Some(side) = js_to_side.get(&js) else {
                    continue;
                };
                let layer = rb_caps
                    .get(2)
                    .map(|m| m.as_str().to_ascii_lowercase())
                    .unwrap_or_else(|| "base".to_string());
                let raw_btn = rb_caps[3].to_ascii_lowercase();
                let norm_btn = if let Some(num) = raw_btn.strip_prefix("button") {
                    format!("B{}", num)
                } else if let Some(dir) = raw_btn.strip_prefix("hat1_") {
                    format!("HAT_{}", dir.to_ascii_uppercase())
                } else {
                    continue;
                };
                self.binds
                    .entry((side.clone(), layer, norm_btn))
                    .or_default()
                    .push(action_name.clone());
            }
        }
    }

    pub fn check_conflict(&self, spec: &str) -> HosasConflictResult {
        let Ok(toks) = parse_hosas_bind_spec(spec) else {
            return HosasConflictResult {
                has_conflict: false,
                summary: "Unbound".to_string(),
            };
        };
        if toks.is_empty() {
            return HosasConflictResult {
                has_conflict: false,
                summary: "Off".to_string(),
            };
        }

        for t in &toks {
            if t == "L:B30" || t == "R:B30" {
                return HosasConflictResult {
                    has_conflict: true,
                    summary: format!("{} conflicts with VKB A1 uStick hardware mode switch", t),
                };
            }
        }

        if toks.len() == 1 {
            if let Some((side, btn)) = toks[0].split_once(':') {
                if let Some(acts) = self.binds.get(&(side.to_string(), "base".to_string(), btn.to_string())) {
                    return HosasConflictResult {
                        has_conflict: true,
                        summary: format!("Conflicts with SC base bind: {}", acts.join(", ")),
                    };
                }
            }
            return HosasConflictResult {
                has_conflict: false,
                summary: "No Star Citizen bind conflict".to_string(),
            };
        }

        // 2-button chord
        let mod_tok = &toks[0];
        let trig_tok = &toks[1];
        if mod_tok == "L:B5" {
            if let Some((side, btn)) = trig_tok.split_once(':') {
                if let Some(shifted) =
                    self.binds
                        .get(&(side.to_string(), "rctrl".to_string(), btn.to_string()))
                {
                    return HosasConflictResult {
                        has_conflict: true,
                        summary: format!(
                            "SC RCtrl shift layer occupied on {}: {}",
                            trig_tok,
                            shifted.join(", ")
                        ),
                    };
                }
                if let Some(base_acts) =
                    self.binds
                        .get(&(side.to_string(), "base".to_string(), btn.to_string()))
                {
                    let risky = base_acts.iter().any(|a| {
                        let up = a.to_ascii_uppercase();
                        [
                            "ATTACK",
                            "FIRE",
                            "BOOST",
                            "AFTERBURNER",
                            "POWER",
                            "SHIELD",
                            "EJECT",
                            "DESTRUCT",
                        ]
                        .iter()
                        .any(|kw| up.contains(kw))
                    });
                    if risky {
                        return HosasConflictResult {
                            has_conflict: true,
                            summary: format!(
                                "Risky combat trigger on {} base layer ({})",
                                trig_tok,
                                base_acts.join(", ")
                            ),
                        };
                    }
                }
            }
        }

        HosasConflictResult {
            has_conflict: false,
            summary: "Clean shifted HOSAS chord".to_string(),
        }
    }
}
