//! Unified dependency container & cross-service event router for VerseBar (`AegisRuntimeContext`).

use std::sync::{Arc, Mutex};

use crate::sc::bolo::BoloWatchlistService;
use crate::sc::intel_hub::ScIntelHubService;
use crate::verse::exec_hangar::ExecutiveHangarService;
use crate::verse::registry::VerseToolRegistry;
use crate::verse::timers::{MissionTimerService, TimerEvent};
use crate::verse::uex::UexApiClient;

pub struct AegisRuntimeContext {
    pub bolo: Arc<BoloWatchlistService>,
    pub sc_intel: Arc<ScIntelHubService>,
    pub verse_registry: Arc<VerseToolRegistry>,
    pub exec_hangar: Arc<Mutex<ExecutiveHangarService>>,
    pub timers: Arc<MissionTimerService>,
    pub uex: Arc<UexApiClient>,
}

impl AegisRuntimeContext {
    pub fn new() -> Arc<Self> {
        let bolo = Arc::new(BoloWatchlistService::new(None));
        let sc_intel = ScIntelHubService::new(Some(Arc::clone(&bolo)), None);
        let verse_registry = Arc::new(VerseToolRegistry::new(None));
        let verse_cfg = verse_registry.get_settings();

        let mut eh = ExecutiveHangarService::default();
        if verse_cfg.pyam_offset_seconds != 0.0 {
            eh.manual_offset_seconds = verse_cfg.pyam_offset_seconds;
        }
        let exec_hangar = Arc::new(Mutex::new(eh));

        let timers = MissionTimerService::new(Arc::clone(&exec_hangar));
        timers.set_alert_5m_before_pyam(verse_cfg.alert_5m_before_pyam);

        let uex = Arc::new(UexApiClient::new(Some(&verse_cfg.uex_bearer_token), None));

        Arc::new(Self {
            bolo,
            sc_intel,
            verse_registry,
            exec_hangar,
            timers,
            uex,
        })
    }

    pub fn app_version() -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    pub fn start_background_services(self: &Arc<Self>) {
        self.sc_intel.start();
        self.timers.start_background_ticker();

        // Wire Timer & PYAM events -> Betty Voice Cues
        let mut timer_rx = self.timers.subscribe();
        let ctx_timers = Arc::clone(self);
        tokio::spawn(async move {
            while let Ok(ev) = timer_rx.recv().await {
                match ev {
                    TimerEvent::Completed(t) => {
                        ctx_timers.sc_intel.voice_cues.notify_timer_completed(&t.label);
                    }
                    TimerEvent::PyamAlert { title, .. } => {
                        ctx_timers
                            .sc_intel
                            .voice_cues
                            .notify_pyam_window_opening(&title);
                    }
                    TimerEvent::Updated => {}
                }
            }
        });

        let uex = Arc::clone(&self.uex);
        tokio::spawn(async move {
            uex.refresh_live_market_data_if_stale(false).await;
        });
    }

    pub fn shutdown(&self) {
        self.sc_intel.stop();
    }
}
