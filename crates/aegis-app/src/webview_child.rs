//! On-Demand Lazy `wry` (`WebView2`) Child Browser Host (`VerseWebViewHost`).
//! Spawned ONLY when the user opens the external `Verse MFD` web-tools tab inside the Slide-Down
//! Drawer, sharing `%LOCALAPPDATA%\VerseBar\WebView2Profile` (preserving Erkul/UEX logins),
//! and hidden/suspended immediately when retracted so Star Citizen flight stays at 0% overhead.

use std::num::NonZeroIsize;
use std::os::windows::process::CommandExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use aegis_core::security::dpapi::{local_app_data_dir, CREATE_NO_WINDOW_FLAG};
use aegis_core::verse::registry::VerseToolRegistry;
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::{PageLoadEvent, Rect as WryRect, WebContext, WebView, WebViewBuilder};

pub const WEBVIEW2_RUNTIME_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

struct Win32HwndWrapper(NonZeroIsize);

impl HasWindowHandle for Win32HwndWrapper {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = Win32WindowHandle::new(self.0);
        let raw = RawWindowHandle::Win32(handle);
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

pub struct VerseWebViewHost {
    web_context: WebContext,
    webview: Option<WebView>,
    parent_hwnd: isize,
    active_tool_id: String,
    current_url: String,
    last_bounds: Option<(f64, f64, f64, f64)>,
    visible: bool,
    pending_search_query: Option<String>,
    page_loaded: Arc<AtomicBool>,
    last_error: Option<String>,
}

impl VerseWebViewHost {
    pub fn new(initial_tool_id: &str, initial_url: &str) -> Self {
        let profile_dir = local_app_data_dir()
            .join("VerseBar")
            .join("WebView2Profile");
        if let Err(e) = std::fs::create_dir_all(&profile_dir) {
            eprintln!("[VerseBar][WebView2] failed to create profile dir: {e}");
        }

        Self {
            web_context: WebContext::new(Some(profile_dir)),
            webview: None,
            parent_hwnd: 0,
            active_tool_id: initial_tool_id.to_string(),
            current_url: initial_url.to_string(),
            last_bounds: None,
            visible: false,
            pending_search_query: None,
            page_loaded: Arc::new(AtomicBool::new(false)),
            last_error: None,
        }
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn clear_error(&mut self) {
        self.last_error = None;
    }

    pub fn active_tool_id(&self) -> &str {
        &self.active_tool_id
    }

    #[allow(dead_code)]
    pub fn current_url(&self) -> &str {
        &self.current_url
    }

    pub fn navigate_tool(
        &mut self,
        tool_id: &str,
        url: &str,
        pending_search: Option<String>,
    ) {
        self.active_tool_id = tool_id.to_string();
        self.current_url = url.to_string();
        self.pending_search_query = pending_search;

        if let Some(ref wv) = self.webview {
            // Search is injected by `sync_in_drawer` AFTER the new page finishes loading;
            // evaluating it right after `load_url` ran against the OLD document and was lost.
            self.page_loaded.store(false, Ordering::SeqCst);
            if let Err(e) = wv.load_url(url) {
                eprintln!("[VerseBar][WebView2] load_url({url}) failed: {e}");
                self.last_error = Some(format!("Navigation failed for {url}: {e}"));
            }
        }
    }

    pub fn navigate_custom_url(&mut self, url: &str) {
        self.current_url = url.to_string();
        if let Some(ref wv) = self.webview {
            self.page_loaded.store(false, Ordering::SeqCst);
            if let Err(e) = wv.load_url(url) {
                eprintln!("[VerseBar][WebView2] load_url({url}) failed: {e}");
                self.last_error = Some(format!("Navigation failed for {url}: {e}"));
            }
        }
    }

    pub fn inject_search(&mut self, query: &str) {
        match self.webview {
            Some(ref wv) if self.page_loaded.load(Ordering::SeqCst) => {
                let js = VerseToolRegistry::build_spa_search_injection_script(query);
                if let Err(e) = wv.evaluate_script(&js) {
                    eprintln!("[VerseBar][WebView2] search script failed: {e}");
                }
            }
            _ => self.pending_search_query = Some(query.to_string()),
        }
    }

    /// Opens the page currently shown in the MFD in the user's default desktop browser.
    pub fn open_external(&self) {
        let url = self
            .webview
            .as_ref()
            .and_then(|wv| wv.url().ok())
            .filter(|u| u.starts_with("http"))
            .unwrap_or_else(|| self.current_url.clone());
        Self::open_url_in_default_browser(&url);
    }

    pub fn open_url_in_default_browser(url: &str) {
        if url.starts_with("http://") || url.starts_with("https://") {
            if let Err(e) = std::process::Command::new("rundll32.exe")
                .args(["url.dll,FileProtocolHandler", url])
                .creation_flags(CREATE_NO_WINDOW_FLAG)
                .spawn()
            {
                eprintln!("[VerseBar][WebView2] failed to open external URL {url}: {e}");
            }
        }
    }

    pub fn go_back(&self) {
        if let Some(ref wv) = self.webview {
            if let Err(e) = wv.evaluate_script("history.back();") {
                eprintln!("[VerseBar][WebView2] history.back() failed: {e}");
            }
        }
    }

    pub fn go_forward(&self) {
        if let Some(ref wv) = self.webview {
            if let Err(e) = wv.evaluate_script("history.forward();") {
                eprintln!("[VerseBar][WebView2] history.forward() failed: {e}");
            }
        }
    }

    pub fn reload(&self) {
        if let Some(ref wv) = self.webview {
            if let Err(e) = wv.evaluate_script("location.reload();") {
                eprintln!("[VerseBar][WebView2] location.reload() failed: {e}");
            }
        }
    }

    /// Ensures the child WebView2 exists on `parent_hwnd` and tracks `logical_rect` inside the Drawer.
    pub fn sync_in_drawer(
        &mut self,
        parent_hwnd: isize,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    ) {
        let Some(nz_hwnd) = NonZeroIsize::new(parent_hwnd) else {
            return;
        };
        if w < 40.0 || h < 40.0 {
            return;
        }
        // Don't retry creating a broken WebView2 every frame once initialization fails.
        if self.webview.is_none() && self.last_error.is_some() && self.parent_hwnd == parent_hwnd {
            return;
        }

        let bounds = WryRect {
            position: LogicalPosition::new(x, y).into(),
            size: LogicalSize::new(w, h).into(),
        };

        if self.webview.is_none() || self.parent_hwnd != parent_hwnd {
            self.webview = None;
            self.parent_hwnd = parent_hwnd;

            let wrapper = Win32HwndWrapper(nz_hwnd);
            let init_js = VerseToolRegistry::build_cockpit_scrollbar_css_script();

            let built = WebViewBuilder::with_web_context(&mut self.web_context)
                .with_url(&self.current_url)
                .with_bounds(bounds)
                .with_initialization_script(&init_js)
                .with_on_page_load_handler({
                    let flag = Arc::clone(&self.page_loaded);
                    move |ev, _url| match ev {
                        PageLoadEvent::Started => flag.store(false, Ordering::SeqCst),
                        PageLoadEvent::Finished => flag.store(true, Ordering::SeqCst),
                    }
                })
                .build_as_child(&wrapper);

            self.page_loaded.store(false, Ordering::SeqCst);
            match built {
                Ok(wv) => {
                    self.webview = Some(wv);
                    self.visible = true;
                    self.last_bounds = Some((x, y, w, h));
                    self.last_error = None;
                }
                Err(e) => {
                    let msg = format!(
                        "Embedded WebView2 failed to start ({e}). Install Microsoft Edge WebView2 Evergreen Runtime from {WEBVIEW2_RUNTIME_URL} or open this tool in your browser."
                    );
                    eprintln!("[VerseBar][WebView2] build_as_child failed: {e}");
                    self.last_error = Some(msg);
                }
            }
            return;
        }

        if let Some(ref wv) = self.webview {
            if !self.visible {
                if let Err(e) = wv.set_visible(true) {
                    eprintln!("[VerseBar][WebView2] set_visible(true) failed: {e}");
                }
                self.visible = true;
            }
            let tup = (x, y, w, h);
            let changed = self
                .last_bounds
                .map(|(lx, ly, lw, lh)| {
                    (lx - x).abs() > 0.5
                        || (ly - y).abs() > 0.5
                        || (lw - w).abs() > 0.5
                        || (lh - h).abs() > 0.5
                })
                .unwrap_or(true);
            if changed {
                if let Err(e) = wv.set_bounds(bounds) {
                    eprintln!("[VerseBar][WebView2] set_bounds failed: {e}");
                }
                self.last_bounds = Some(tup);
            }
            if self.page_loaded.load(Ordering::SeqCst) {
                if let Some(q) = self.pending_search_query.take() {
                    let js = VerseToolRegistry::build_spa_search_injection_script(&q);
                    if let Err(e) = wv.evaluate_script(&js) {
                        eprintln!("[VerseBar][WebView2] pending search script failed: {e}");
                    }
                }
            }
        }
    }

    /// Hides the child WebView2 when switching to a native tab, and optionally drops the renderer
    /// completely when the Drawer retracts to reclaim 100% of Chromium CPU/RAM during flight.
    pub fn hide_or_suspend(&mut self, drop_renderer: bool) {
        if drop_renderer {
            self.webview = None;
            self.visible = false;
            self.last_bounds = None;
            self.page_loaded.store(false, Ordering::SeqCst);
            return;
        }
        if self.visible {
            if let Some(ref wv) = self.webview {
                if let Err(e) = wv.set_visible(false) {
                    eprintln!("[VerseBar][WebView2] set_visible(false) failed: {e}");
                }
            }
            self.visible = false;
        }
    }
}
