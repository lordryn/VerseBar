//! VerseBar Core Parity & Regression Test Suite.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;
use std::time::Duration;

use aegis_core::input::hotkeys::parse_hotkey_spec;
use aegis_core::input::sdl3::{HosasConflictAuditor, Sdl3HosasWatcher};
use aegis_core::input::win32::{
    appbar_data_size_bytes, compute_window_dock_nudge, WinRect, MOD_ALT_BITS, MOD_CONTROL_BITS,
    MOD_SHIFT_BITS, WS_CAPTION_BITS, WS_EX_TOOLWINDOW_BITS, WS_THICKFRAME_BITS, WS_VISIBLE_BITS,
};
use aegis_core::sc::bolo::{BoloStanding, BoloWatchlistService};
use aegis_core::sc::intel_hub::ScIntelHubService;
use aegis_core::sc::log_tailer::ScGameLogTailer;
use aegis_core::sc::panels::{
    ScHudPanelStore, ScTelemetryPanelStore, HUD_ACTIVE_TIMERS, HUD_ADVANCED_FLIGHT,
    HUD_CONTACTS_SEEN, HUD_FLIGHT_QUANTUM, HUD_KILL_FEED, HUD_PYAM_HANGAR, HUD_SERVER_LOCATION,
    HUD_SHIP_SHIELDS, HUD_WEAPONS_CM, HUD_WYVERN_NOTIFS, HUD_WYVERN_RAID, WIDGET_ACTION_PAD,
    WIDGET_QUANTUM_DRIVE, WIDGET_SHIP_MASTER_MODE,
};
use aegis_core::sc::sc5_auth::{Sc5PassphraseRotator, Sc5TelemetryAuth, STATE_OK};
use aegis_core::sc::sc5_service::{
    Sc5ConnectionConfig, Sc5ContractStateLatch, Sc5LiveTelemetryFrame, Sc5TelemetryService,
};
use aegis_core::sc::ship_catalog::ShipCatalog;
use aegis_core::sc::voice_cues::{
    embedded_voice_cue_wav, try_build_composite_wav, ScVoiceCueService, ScVoiceCueSettings,
    ScWarningToneKind,
};
use aegis_core::security::auth_store::AuthStore;
use aegis_core::verse::exec_hangar::{ExecHangarPhase, ExecutiveHangarService};
use aegis_core::verse::timers::MissionTimerService;
use aegis_core::verse::uex::UexApiClient;
use aegis_proto::{decode_stream_response, read_next_grpc_frame_async, wrap_grpc_frame, ProtoWriter};
use chrono::{TimeDelta, TimeZone, Utc};
use rand::rngs::OsRng;
use rand::RngCore;

fn unique_temp_path(prefix: &str) -> PathBuf {
    let mut b = [0u8; 8];
    OsRng.fill_bytes(&mut b);
    std::env::temp_dir().join(format!("{}_{}", prefix, hex::encode(b)))
}

// 1. AuthStore
#[test]
fn auth_store_preserves_existing_256bit_secrets_and_verifies_constant_time() {
    let tmp_dir = unique_temp_path("aegis_rust_test_auth");
    let secret_path = tmp_dir.join("auth_secret.json");

    let created = AuthStore::load_or_create_secrets_at(&secret_path);
    assert!(created.pairing_token.len() >= 40);
    assert!(created.bridge_secret.len() >= 40);

    let reloaded = AuthStore::load_or_create_secrets_at(&secret_path);
    assert_eq!(created.pairing_token, reloaded.pairing_token);
    assert_eq!(created.bridge_secret, reloaded.bridge_secret);

    assert!(AuthStore::constant_time_equals(
        &created.pairing_token,
        &reloaded.pairing_token
    ));
    assert!(!AuthStore::constant_time_equals(
        &format!("{}x", created.pairing_token),
        &reloaded.pairing_token
    ));

    let _ = fs::remove_dir_all(&tmp_dir);
}

// 3. ScGameLogTailer
#[test]
fn sc_game_log_tailer_parses_kills_soft_death_cook_off_ac1v1_radar_and_comms_owners() {
    let tmp_geid = unique_temp_path("geid_rust_test").with_extension("json");
    let tailer = ScGameLogTailer::new(Some(tmp_geid.clone()), None);

    // Login
    tailer.process_single_line("<2026-12-13T11:00:00.000Z> [Notice] <AccountLoginCharacterStatus_Character> Character: createdAt 1 - updatedAt 1 - geid 100000000001 - accountId 999 - name Lordryn - state STATE_CURRENT");
    assert_eq!(Some("Lordryn".to_string()), tailer.local_handle());
    assert_eq!(Some("100000000001".to_string()), tailer.local_geid());

    // Active Ship detection
    tailer.process_single_line("<2026-12-13T11:00:05.000Z> <Vehicle Control Flow> CVehicleMovementBase::ClearDriver: Local client node [100000000001] releasing control token for 'ANVL_Hornet_F7A_Mk2_9988776655' [9988776655]");
    assert_eq!("Anvil F7A Hornet Mk II", tailer.local_ship());

    // AC 1v1 lobby -> destroy before opponent name known -> backfill when opponent discovered!
    tailer.process_single_line(
        "<2026-12-13T11:01:00.000Z> Sync Complete for CustomLobby Members, now 2 players",
    );
    let (ev1, _) = tailer.process_single_line("<2026-12-13T11:01:10.000Z> <Vehicle Destroyed> Vehicle 'AEGS_Gladius_5544332211' [5544332211] class 'AEGS_Gladius' (owner player [200000999], driver [0]) destroyed: reason [Combat] level [0] -> [1] killer 'Lordryn' [100000000001]");
    let ev1 = ev1.expect("soft death event");
    assert_eq!("SOFT DEATH", ev1.method_tag);
    assert_eq!("AC Opponent", ev1.victim);

    // Cook-off upgrade from level 1 -> 2 mutates existing event instead of duplicating
    let (ev_cook, mut_cook) = tailer.process_single_line("<2026-12-13T11:01:15.000Z> <Vehicle Destroyed> Vehicle 'AEGS_Gladius_5544332211' [5544332211] class 'AEGS_Gladius' (owner player [200000999], driver [0]) destroyed: reason [Combat] level [1] -> [2] killer 'Lordryn' [100000000001]");
    assert!(ev_cook.is_none());
    assert!(mut_cook);
    let hist = tailer.get_kill_history();
    assert_eq!(1, hist.len());
    assert_eq!("COOK-OFF", hist[0].method_tag);

    // Opponent handle discovered -> backfills "AC Opponent" -> "AceDuelist"
    tailer.process_single_line("<2026-12-13T11:01:18.000Z> Player 'AceDuelist' [100000000002]");
    let (_, mut_backfill) = tailer.process_single_line("<2026-12-13T11:01:19.000Z> <Get player instance info> Request instance info for player 100000000002");
    assert!(mut_backfill);
    assert_eq!("AceDuelist", tailer.get_kill_history()[0].victim);

    // Radar bubble ATC ship & comms channel ship owner
    let now_iso = Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
    tailer.process_single_line(&format!(
        "<{}> <ATC_Reset_VehiclesBeingStoredCleared> ATC 'RSI_Polaris_ShipATCDataManager_777888999111'",
        now_iso
    ));
    assert!(tailer
        .get_active_proximity_ships()
        .iter()
        .any(|s| s.ship_name == "RSI Polaris"));

    tailer.process_single_line(&format!(
        "<{}> You have joined channel 'Argo MOLE : KingRoomba'",
        now_iso
    ));
    assert!(tailer
        .get_recent_ship_owners(600)
        .iter()
        .any(|o| o.handle == "KingRoomba" && o.ship_name == "Argo MOLE"));

    let kd = tailer.compute_session_kd();
    assert_eq!(1, kd.kills_total);
    assert_eq!(1, kd.kills_pvp);
    assert_eq!(0, kd.deaths);

    let _ = fs::remove_file(&tmp_geid);
}

#[test]
fn ship_catalog_and_location_resolution_preserve_canonical_names() {
    assert_eq!("Origin M80", ShipCatalog::friendly_name("ORIG_m80"));
    assert_eq!("Origin M60", ShipCatalog::friendly_name("ORIG_m60"));
    assert_eq!("Origin M50 Interceptor", ShipCatalog::friendly_name("ORIG_m50"));
    assert_eq!(
        "RSI Constellation Mk V Centaurus",
        ShipCatalog::friendly_name("rsi_constellation_mk5_centaurus")
    );
    assert_eq!(
        "RSI Aurora Mk I LX",
        ShipCatalog::friendly_name("RSI_Aurora_GS_LX")
    );
    assert_eq!(
        "Anvil F7 Hornet Mk II Wikelo",
        ShipCatalog::friendly_name("anvl_hornet_f7_mk2_collector_mod")
    );
    assert_eq!(
        "Anvil F7A Hornet Mk II PYAM Exec",
        ShipCatalog::friendly_name("anvl_hornet_f7a_mk2_exec_military")
    );
    assert_eq!(
        "Pyro Gateway (Stanton)",
        ShipCatalog::resolve_location_display_name("RR_JP_StantonPyro", "")
    );
    assert_eq!(
        "People's Service Station Alpha",
        ShipCatalog::resolve_location_display_name("AsteroidClusterBase_Nyx_Social_Keeger_001", "")
    );
    assert_eq!(
        "Lucky Wells",
        ShipCatalog::resolve_location_display_name(
            "cluster_ht_a_surveyance_s_003_low_beach (Lucky Wells)",
            ""
        )
    );
}

#[test]
fn kill_attribution_excludes_self_destruct_and_unattributed_collisions_from_pvp() {
    let tmp_geid = unique_temp_path("geid_live_regression").with_extension("json");
    let tailer = ScGameLogTailer::new(Some(tmp_geid.clone()), None);

    tailer.process_single_line("<2026-12-23T09:29:53.433Z> [Notice] <AccountLoginCharacterStatus_Character> Character: createdAt 1 - updatedAt 1 - geid 207671734037 - accountId 563317 - name Lord-Ryn - state STATE_CURRENT");

    // Self-destruct on another player's unoccupied ship must NOT count as PvP or kill
    let (ev_sd, _) = tailer.process_single_line("<2026-12-23T09:53:22.761Z> [Notice] <Vehicle Destroyed> Vehicle 'DRAK_Cutlass_Black_1014373710277' [1014373710277] class 'DRAK_Cutlass_Black' (owner player [344376052159], driver [0]) destroyed: reason [SelfDestruct] level [0] -> [2] flags [2022] killer 'Lord-Ryn' [207671734037] authority [0] [Team_CGP4][Vehicle]");
    let ev_sd = ev_sd.expect("self destruct event");
    assert_eq!("SELF-DESTRUCT", ev_sd.method_tag);
    assert!(!ev_sd.is_pvp);

    // Self-collision in ORIG_m80 resolves as Origin M80, CRASH, non-PvP, counts as 1 death
    let (ev_self, _) = tailer.process_single_line("<2026-12-23T10:06:18.987Z> [Notice] <Vehicle Destroyed> Vehicle 'ORIG_m80_1016830494744' [1016830494744] class 'ORIG_m80' (owner player [207671734037], driver [0]) destroyed: reason [Collision] level [0] -> [2] flags [4066] killer 'Lord-Ryn' [207671734037] authority [0] [Team_CGP4][Vehicle]");
    let ev_self = ev_self.expect("self crash event");
    assert_eq!("Origin M80", ev_self.ship_name);
    assert_eq!("CRASH", ev_self.method_tag);
    assert!(!ev_self.is_pvp);

    // Unattributed collision with killer 'none' [0] must be CRASH, non-PvP (never RAM)
    let (ev_none, _) = tailer.process_single_line("<2026-12-23T10:31:13.543Z> [Notice] <Vehicle Destroyed> Vehicle 'RSI_Aurora_Mk2_1019122750046' [1019122750046] class 'RSI_Aurora_Mk2' (owner player [932704336009], driver [0]) destroyed: reason [Collision] level [0] -> [2] flags [4066] killer 'none' [0] authority [0] [Team_CGP4][Vehicle]");
    let ev_none = ev_none.expect("unattributed crash event");
    assert_eq!("CRASH", ev_none.method_tag);
    assert!(!ev_none.is_pvp);

    // NPC PU_AI_CRIM kill counts as total kill (PvE), not PvP
    let (ev_npc, _) = tailer.process_single_line("<2026-12-23T10:16:54.752Z> [Notice] <Vehicle Destroyed> Vehicle 'RSI_Zeus_ES_PU_AI_CRIM_1020271945677' [1020271945677] class 'RSI_Zeus_ES_PU_AI_CRIM' (owner player [0], driver [0]) destroyed: reason [Combat] level [0] -> [2] flags [4066] killer 'Lord-Ryn' [207671734037] authority [0] [Team_CGP4][Vehicle]");
    let ev_npc = ev_npc.expect("npc kill event");
    assert!(ev_npc.is_ai);
    assert!(!ev_npc.is_pvp);
    assert_eq!("RSI Zeus Mk II ES", ev_npc.ship_name);

    let kd = tailer.compute_session_kd();
    assert_eq!(1, kd.kills_total);
    assert_eq!(0, kd.kills_pvp);
    assert_eq!(1, kd.deaths);

    let _ = fs::remove_file(&tmp_geid);
}

// 4. Sdl3HosasWatcher & HosasConflictAuditor
#[test]
fn sdl3_hosas_watcher_and_conflict_auditor_evaluate_chords_and_captures_accurately() {
    let watcher = Sdl3HosasWatcher::new();
    watcher.set_bind("L:B5+R:B5", false);

    let empty: HashSet<String> = HashSet::new();
    let r_only: HashSet<String> = ["R:B5".to_string()].into_iter().collect();
    let both: HashSet<String> = ["L:B5".to_string(), "R:B5".to_string()]
        .into_iter()
        .collect();

    // Symmetric pinkies: R:B5 held first, then L:B5 squeezed -> FIRES once and latches!
    assert!(!watcher.evaluate_step(&r_only, &empty).should_fire);
    assert!(watcher.evaluate_step(&both, &r_only).should_fire);
    assert!(!watcher.evaluate_step(&both, &both).should_fire);

    // Non-symmetric shift chord: L:B5+R:B29 requires L:B5 held BEFORE or WITH R:B29
    watcher.set_bind("L:B5+R:B29", false);
    let b29_only: HashSet<String> = ["R:B29".to_string()].into_iter().collect();
    let mod_and_29: HashSet<String> = ["L:B5".to_string(), "R:B29".to_string()]
        .into_iter()
        .collect();
    assert!(!watcher.evaluate_step(&b29_only, &empty).should_fire);
    assert!(!watcher.evaluate_step(&mod_and_29, &b29_only).should_fire); // wrong order suppressed!

    let l_only: HashSet<String> = ["L:B5".to_string()].into_iter().collect();
    assert!(!watcher.evaluate_step(&empty, &mod_and_29).should_fire);
    assert!(!watcher.evaluate_step(&l_only, &empty).should_fire);
    assert!(watcher.evaluate_step(&mod_and_29, &l_only).should_fire); // modifier first -> FIRES!

    // Interactive 2-button capture
    watcher.begin_capture(true);
    watcher.evaluate_step(&empty, &empty);
    let prog = watcher.evaluate_step(&l_only, &empty);
    assert_eq!(Some("L:B5 + ..."), prog.capture_progress_text.as_deref());
    let cap = watcher.evaluate_step(&mod_and_29, &l_only);
    assert_eq!(Some("L:B5+R:B29"), cap.captured_spec.as_deref());

    // ActionMaps XML Conflict Auditor
    let mut auditor = HosasConflictAuditor::new();
    auditor.load_action_maps_xml_for_test(
        r#"
        <ActionProfiles>
          <options type="joystick" instance="1" Product="VKBsim Gladiator EVO R (0200)"/>
          <options type="joystick" instance="2" Product="VKBsim Gladiator EVO OT L (0201)"/>
          <actionmap name="spaceship_weapons">
            <action name="v_attack1">
              <rebind input="js1_button1"/>
            </action>
            <action name="v_target_pin">
              <rebind input="js1_rctrl+button4"/>
            </action>
          </actionmap>
        </ActionProfiles>
        "#,
    );

    assert!(auditor.check_conflict("R:B1").has_conflict);
    assert!(auditor.check_conflict("L:B5+R:B1").has_conflict); // risky FIRE trigger warning
    assert!(auditor.check_conflict("L:B5+R:B4").has_conflict); // SC shift slot occupied
    assert!(!auditor.check_conflict("L:B5+R:B29").has_conflict); // conflict-free!
}

// 5. ExecutiveHangar, MissionTimer, Bolo, Uex & GlobalHotkey
#[test]
fn executive_hangar_timers_bolo_and_uex_compute_exact_states() {
    let pyam = ExecutiveHangarService::default();
    let t0 = ExecutiveHangarService::default_initial_open_time();

    // T+1 min -> ONLINE (OPEN), all 5 LEDs green
    let s_open = pyam.compute_snapshot_at(t0 + TimeDelta::minutes(1));
    assert!(s_open.is_online);
    assert_eq!(ExecHangarPhase::OnlineOpen, s_open.phase);
    assert_eq!(
        ["green", "green", "green", "green", "green"],
        s_open.led_colors.iter().map(String::as_str).collect::<Vec<_>>()[..]
    );

    // T+62 min -> ONLINE (5m RESET WARNING), all 5 LEDs extinguished
    let s_warn = pyam.compute_snapshot_at(t0 + TimeDelta::minutes(62));
    assert!(s_warn.is_online);
    assert_eq!(ExecHangarPhase::OnlineBlackoutWarning, s_warn.phase);
    assert_eq!(
        ["empty", "empty", "empty", "empty", "empty"],
        s_warn.led_colors.iter().map(String::as_str).collect::<Vec<_>>()[..]
    );

    // T+70 min -> OFFLINE (CHARGING 0/5), all 5 LEDs red
    let s_red = pyam.compute_snapshot_at(t0 + TimeDelta::minutes(70));
    assert!(!s_red.is_online);
    assert_eq!(ExecHangarPhase::OfflineCharging, s_red.phase);
    assert_eq!(
        ["red", "red", "red", "red", "red"],
        s_red.led_colors.iter().map(String::as_str).collect::<Vec<_>>()[..]
    );

    // Quick Timer Parser
    let parsed_timer = MissionTimerService::try_parse_quick_timer_spec("14m Claim Hornet Mk II")
        .expect("parsed 14m timer");
    assert_eq!(Duration::from_secs(14 * 60), parsed_timer.0);
    assert_eq!("Claim Hornet Mk II", parsed_timer.1);

    // BOLO Watchlist evaluation
    let tmp_bolo = unique_temp_path("bolo_rust").with_extension("json");
    let bolo = BoloWatchlistService::new(Some(tmp_bolo.clone()));
    bolo.upsert("GRIEF", true, BoloStanding::Kos, "Pirate Org");
    let eval = bolo.evaluate("SomePilot", Some("GRIEF"), &[], false);
    assert_eq!(BoloStanding::Kos, eval.standing);
    assert!(eval.badge_text.contains("KOS ORG [GRIEF]"));
    let _ = fs::remove_file(&tmp_bolo);

    // UEX 2.0 JSON Parser (Commodities + 4-table Ship Dealership/Rental/Pledge Join)
    let parsed_uex = UexApiClient::parse_uex_prices_all_json(
        r#"{
          "status": "ok",
          "data": [
            { "commodity_code": "GOLD", "commodity_name": "Gold", "terminal_name": "SMO-18", "star_system_name": "Stanton", "price_buy": 6100, "price_sell": 0, "scu_buy": 400 },
            { "commodity_code": "GOLD", "commodity_name": "Gold", "terminal_name": "TDD Area18", "star_system_name": "Stanton", "price_buy": 0, "price_sell": 7950, "scu_sell_stock": 1500 }
          ]
        }"#,
    );
    assert_eq!(1, parsed_uex.len());
    assert_eq!(1850, parsed_uex[0].profit_per_scu);

    // Real live UEX 2.0 `/commodities_prices_all` rows have NO `commodity_code` (only
    // `id_commodity` + `commodity_name`) — they must still parse, grouped by name.
    let parsed_live_shape = UexApiClient::parse_uex_prices_all_json(
        r#"{"status":"ok","data":[
            {"id":2,"id_commodity":5,"id_terminal":12,"price_buy":0,"price_sell":3800,"scu_sell_stock":8,"commodity_name":"Aluminum","terminal_name":"TDD Area 18"},
            {"id":9,"id_commodity":5,"id_terminal":40,"price_buy":2900,"price_sell":0,"scu_buy":300,"commodity_name":"Aluminum","terminal_name":"Shubin SAL-2"},
            {"id":4,"id_commodity":1,"id_terminal":12,"price_buy":0,"price_sell":10000,"commodity_name":"Agricium","terminal_name":"TDD Area 18"}
        ]}"#,
    );
    assert_eq!(2, parsed_live_shape.len());
    let alu = parsed_live_shape.iter().find(|c| c.name == "Aluminum").expect("aluminum parsed");
    assert_eq!(900, alu.profit_per_scu);
    assert_eq!("Shubin SAL-2", alu.best_buy_terminals[0].terminal_name);

    let parsed_ships = UexApiClient::parse_uex_vehicles_json(
        r#"{
          "status": "ok",
          "data": [
            { "id": 52, "name": "Cutlass Black", "name_full": "Drake Cutlass Black", "scu": 46, "pad_type": "M", "crew": "3", "container_sizes": "1,2,4,8,16", "is_concept": 0 },
            { "id": 53, "name": "Cutlass Black Best In Show Edition", "name_full": "Drake Cutlass Black Best In Show Edition", "scu": 46, "pad_type": "M", "crew": "2", "is_concept": 0 }
          ]
        }"#,
        Some(
            r#"{
              "status": "ok",
              "data": [
                { "id_vehicle": 52, "vehicle_name": "Cutlass Black", "price_buy": 2010960, "terminal_name": "New Deal Lorville" }
              ]
            }"#,
        ),
        Some(
            r#"{
              "status": "ok",
              "data": [
                { "id_vehicle": 52, "vehicle_name": "Cutlass Black", "price_rent": 50274, "terminal_name": "Traveler Everus" }
              ]
            }"#,
        ),
        Some(
            r#"{
              "status": "ok",
              "data": [
                { "id_vehicle": 52, "price": 110, "date_modified": 1700000000 },
                { "id_vehicle": 53, "price": 110, "date_modified": 1700000000 }
              ]
            }"#,
        ),
    );
    assert_eq!(2, parsed_ships.len());
    let cutty = parsed_ships
        .iter()
        .find(|s| s.name == "Drake Cutlass Black")
        .unwrap();
    let bis = parsed_ships
        .iter()
        .find(|s| s.name.contains("Best In Show"))
        .unwrap();
    assert_eq!(2_010_960, cutty.buy_price_auec);
    assert_eq!("New Deal Lorville", cutty.showroom_location);
    assert_eq!(50_274, cutty.rent_price_per_day_auec);
    assert_eq!(110, cutty.pledge_usd);
    assert_eq!(0, bis.buy_price_auec);
    assert!(bis.showroom_location.contains("Special Variant"));

    let hk = parse_hotkey_spec("Alt+Space").unwrap();
    assert_eq!("Alt+Space", hk.canonical);
}

// 8. GlobalHotkeys & Drawer HOSAS Persistence
#[test]
fn global_hotkeys_and_drawer_hosas_stick_binds_parse_and_persist_cleanly() {
    let tmp_dir = unique_temp_path("aegis_rust_hk_test");
    fs::create_dir_all(&tmp_dir).unwrap();
    let settings_path = tmp_dir.join("sc_hud_settings.json");

    let intel = ScIntelHubService::new(None, Some(settings_path.clone()));

    let p_backquote = parse_hotkey_spec("Alt+`").unwrap();
    assert_eq!("Alt+`", p_backquote.canonical);
    assert_eq!(MOD_ALT_BITS, p_backquote.modifiers);

    let p_cmd = parse_hotkey_spec("ctrl + shift + space").unwrap();
    assert_eq!("Ctrl+Shift+Space", p_cmd.canonical);
    assert_eq!(MOD_CONTROL_BITS | MOD_SHIFT_BITS, p_cmd.modifiers);

    let (ok, _, _) = intel.set_drawer_hosas_bind("L:B5+R:B29");
    assert!(ok);
    assert_eq!("L:B5+R:B29", intel.get_settings().hotkeys.toggle_drawer_hosas);

    let reloaded = ScIntelHubService::new(None, Some(settings_path));
    assert_eq!(
        "L:B5+R:B29",
        reloaded.get_settings().hotkeys.toggle_drawer_hosas
    );
    assert!(!reloaded.get_settings().reserve_screen_space);

    let _ = fs::remove_dir_all(&tmp_dir);
}

// 9. TopBarDocking (48-byte APPBARDATA + 6 window nudging cases)
#[test]
fn top_bar_docking_nudges_windowed_apps_below_bar_while_preserving_games_popups_and_stacked_monitors() {
    if std::mem::size_of::<usize>() == 8 {
        assert_eq!(48, appbar_data_size_bytes());
    }

    let mon_rect = WinRect::new(0, 0, 3440, 1440);
    let bar_rect = WinRect::new(0, 0, 3440, 34);
    let work_rect = WinRect::new(0, 34, 3440, 1392);
    let standard_style = WS_VISIBLE_BITS | WS_CAPTION_BITS | WS_THICKFRAME_BITS;

    // 1. Un-maximized general desktop window whose titlebar sits under the 34px bar
    let win_rect = WinRect::new(193, 8, 1407, 907);
    let vis_rect = WinRect::new(200, 8, 1400, 900);
    let nudged = compute_window_dock_nudge(
        win_rect,
        vis_rect,
        bar_rect,
        mon_rect,
        work_rect,
        standard_style,
        0,
        false,
        false,
        false,
        Some("Chrome_WidgetWin_1"),
    )
    .expect("should nudge Chrome window");
    assert_eq!(34, nudged.top);
    assert_eq!(193, nudged.left);
    assert_eq!(win_rect.height(), nudged.height());

    // 2. Tall resizable window fitting right above taskbar shrinks slightly by 23px
    let tall_win = WinRect::new(93, 4, 1307, 1392);
    let tall_vis = WinRect::new(100, 4, 1300, 1385);
    let tall_nudged = compute_window_dock_nudge(
        tall_win,
        tall_vis,
        bar_rect,
        mon_rect,
        work_rect,
        standard_style,
        0,
        false,
        false,
        false,
        Some("Zed::Window"),
    )
    .expect("should nudge Zed window");
    assert_eq!(34, tall_nudged.top);
    assert_eq!(tall_win.height() - 23, tall_nudged.height());

    // 3. Borderless fullscreen game (Star Citizen 0,0..3440,1440) MUST NEVER be nudged
    let game_rect = WinRect::new(0, 0, 3440, 1440);
    assert!(compute_window_dock_nudge(
        game_rect,
        game_rect,
        bar_rect,
        mon_rect,
        work_rect,
        WS_VISIBLE_BITS,
        0,
        false,
        false,
        false,
        Some("CryENGINE"),
    )
    .is_none());
    assert!(compute_window_dock_nudge(
        game_rect,
        game_rect,
        bar_rect,
        mon_rect,
        work_rect,
        standard_style,
        0,
        false,
        false,
        false,
        Some("CryENGINE"),
    )
    .is_none());

    // 4. Pure borderless popup menu / toolwindow MUST NEVER be nudged
    let popup_rect = WinRect::new(300, 10, 620, 420);
    assert!(compute_window_dock_nudge(
        popup_rect,
        popup_rect,
        bar_rect,
        mon_rect,
        work_rect,
        WS_VISIBLE_BITS,
        0,
        false,
        false,
        false,
        Some("CustomPopup"),
    )
    .is_none());
    assert!(compute_window_dock_nudge(
        win_rect,
        vis_rect,
        bar_rect,
        mon_rect,
        work_rect,
        standard_style,
        WS_EX_TOOLWINDOW_BITS,
        false,
        false,
        false,
        Some("ToolOverlay"),
    )
    .is_none());

    // 5. Window spanning from vertically-stacked upper monitor (top < 0) MUST NEVER be nudged
    let upper_span = WinRect::new(500, -240, 1500, 400);
    assert!(compute_window_dock_nudge(
        upper_span,
        upper_span,
        bar_rect,
        mon_rect,
        work_rect,
        standard_style,
        0,
        false,
        false,
        false,
        Some("CabinetWClass"),
    )
    .is_none());

    // 6. Window already meeting or below 34px Top Bar MUST NEVER be nudged
    let already_docked = WinRect::new(200, 34, 1200, 800);
    assert!(compute_window_dock_nudge(
        already_docked,
        already_docked,
        bar_rect,
        mon_rect,
        work_rect,
        standard_style,
        0,
        false,
        false,
        false,
        Some("CabinetWClass"),
    )
    .is_none());
}

// 13. Sc5TelemetryWireCodec & Normalizer + Contract Revision Latch + 191 Actions
#[tokio::test]
async fn sc5_telemetry_wire_codec_and_normalizer_decodes_proto3_frames_and_latches_contracts() {
    let mut root = ProtoWriter::new();
    root.write_submessage(1, |hdr| {
        hdr.write_varint(1, 42);
        hdr.write_varint(2, 1797600000000);
    });
    root.write_submessage(3, |vf| {
        vf.write_submessage(2, |vs| {
            vs.write_string(2, "ANVL_Hornet_F7A_Mk2");
            vs.write_bool(5, true);
            vs.write_submessage(8, |fl| {
                fl.write_submessage(1, |st| {
                    st.write_bool(1, false);
                    st.write_varint(2, 1); // GEAR UP
                });
                fl.write_submessage(3, |inst| {
                    inst.write_float(1, 215.2778); // ~775.0 km/h
                    inst.write_float(2, 0.84); // 84% H2
                    inst.write_float(3, 0.62); // 62% QT
                    inst.write_float(6, 2_500_000.0); // Space sentinel >= 1,000,000 -> None!
                    inst.write_float(10, 182.4);
                });
            });
            vs.write_submessage(10, |sh| {
                sh.write_float(1, 0.75);
                sh.write_float(2, 1.0);
                sh.write_float(2, 0.5);
                sh.write_float(2, 0.75);
                sh.write_float(2, 0.75);
            });
            vs.write_float(11, 0.91);
            vs.write_submessage(12, |mm| {
                mm.write_varint(1, 0); // UNSPECIFIED while present -> "SMP"
                mm.write_bool(2, true);
            });
        });
    });
    root.write_submessage(6, |af| {
        af.write_submessage(1, |vt| {
            vt.write_submessage(1, |g| {
                g.write_float(1, 96.0);
                g.write_float(2, 100.0);
            });
            vt.write_submessage(2, |g| {
                g.write_float(1, 0.98);
                g.write_float(2, 1.0);
            });
        });
        af.write_submessage(2, |st| {
            st.write_varint(1, 3); // SEATED
            st.write_varint(2, 1); // PILOT
            st.write_varint(4, 0); // 0 aUEC == unknown sentinel -> None!
            st.write_submessage(6, |loc| {
                loc.write_submessage(1, |h| h.write_string(2, "Pyro"));
                loc.write_submessage(1, |h| h.write_string(1, "RR_P5_L2"));
            });
            st.write_submessage(7, |tc| {
                tc.write_varint(1, 7);
                tc.write_submessage(2, |det| {
                    det.write_string(1, "cnt_headhunters_01");
                    det.write_string(2, "Eliminate Rival Patrol");
                    det.write_string(3, "Headhunters");
                    det.write_submessage(4, |obj| {
                        obj.write_string(1, "Destroy targets near Gaslight (2/3)");
                    });
                    det.write_varint(5, 2);
                    det.write_varint(6, 3);
                });
            });
            st.write_string(9, "Lordryn");
        });
    });
    root.write_submessage(9, |gf| {
        gf.write_varint(1, 3); // IN_GAME
        gf.write_submessage(5, |dbg| {
            dbg.write_float(1, 118.4);
            dbg.write_submessage(7, |net| net.write_float(1, 38.2));
            dbg.write_submessage(8, |srv| srv.write_float(1, 29.7));
            dbg.write_string(10, "pub_use1a_999");
        });
    });

    let grpc_wrapped = wrap_grpc_frame(&root.into_bytes());
    let mut cursor = Cursor::new(grpc_wrapped);
    let unpacked = read_next_grpc_frame_async(&mut cursor)
        .await
        .unwrap()
        .expect("unpacked gRPC frame");

    let latch = Sc5ContractStateLatch::new();
    let raw1 = decode_stream_response(&unpacked).unwrap();
    let norm1 = Sc5TelemetryService::normalize_frame(&raw1, &latch);

    assert_eq!("IN_GAME", norm1.game_state);
    assert_eq!("Anvil F7A Hornet Mk II", norm1.vehicle_name);
    assert_eq!("SMP", norm1.master_mode);
    assert!((norm1.speed_kmh - 775.0).abs() < 0.2);
    assert!(norm1.altitude_meters.is_none());
    assert!(norm1.uec_balance.is_none());
    assert_eq!(Some(98.0), norm1.actor_oxygen_pct);
    assert_eq!(Some(75.0), norm1.shield_overall_pct);
    assert_eq!(4, norm1.shield_faces_pct.len());
    assert_eq!("Gaslight (P5-L2)", norm1.local_location);
    assert!((norm1.server_fps.unwrap() - 29.7).abs() < 0.1);
    assert_eq!(
        "Eliminate Rival Patrol",
        norm1.tracked_contract.as_ref().unwrap().title
    );

    // Frame 2: sends only ActorContract.revision = 7 without repeating details -> latch retains details!
    let mut root2 = ProtoWriter::new();
    root2.write_submessage(6, |af| {
        af.write_submessage(2, |st| {
            st.write_submessage(7, |tc| tc.write_varint(1, 7));
        });
    });
    let raw2 = decode_stream_response(&root2.into_bytes()).unwrap();
    let norm2 = Sc5TelemetryService::normalize_frame(&raw2, &latch);
    let tc2 = norm2.tracked_contract.expect("latched contract");
    assert_eq!("Eliminate Rival Patrol", tc2.title);
    assert!(!tc2.pending_details);

    // Verify 191 embedded allowlisted actions load & lock guard works
    let svc = Sc5TelemetryService::new(|| Sc5ConnectionConfig {
        actions_enabled: false,
        ..Default::default()
    });
    assert_eq!(191, svc.get_allowlisted_actions().len());
    let locked_res = svc.trigger_game_action("v_flightready", None).await;
    assert!(!locked_res.ok);
    assert_eq!("DISABLED", locked_res.status_name);
}

// 14. Sc5TelemetryAuth Discovery & Rate-Limit-Safe Rotator
#[test]
fn sc5_telemetry_auth_discovers_passphrases_read_only_and_rotates_at_rate_limit_safe_pace() {
    let tmp_root = unique_temp_path("aegis_rust_sc5_auth");
    let ptu_profile_dir = tmp_root
        .join("PTU")
        .join("USER")
        .join("Client")
        .join("0")
        .join("Profiles")
        .join("default");
    let live_dir = tmp_root.join("LIVE");
    fs::create_dir_all(&ptu_profile_dir).unwrap();
    fs::create_dir_all(&live_dir).unwrap();

    fs::write(tmp_root.join("PTU").join("Game.log"), b"active").unwrap();
    fs::write(
        ptu_profile_dir.join("attributes.xml"),
        r#"<Profile><Attr name="GameTelemetryPassphrase" value="alpha-bravo-504" /></Profile>"#,
    )
    .unwrap();
    fs::write(
        live_dir.join("user.cfg"),
        "r_DisplayInfo = 1\nserver.game.telemetry.passphrase = \"live-cfg-token\"\n",
    )
    .unwrap();

    let channels = Sc5TelemetryAuth::discover_channels(&tmp_root);
    let cands = Sc5TelemetryAuth::resolve_candidates(&channels, "", "PTU");

    assert_eq!("profile:PTU", cands[0].source_label);
    assert_eq!("alpha-bravo-504", cands[0].passphrase);
    assert!(cands
        .iter()
        .any(|c| c.source_label == "user.cfg:LIVE" && c.passphrase == "live-cfg-token"));
    assert_eq!(
        Some("Bearer alpha-bravo-504".to_string()),
        Sc5TelemetryAuth::format_bearer_header_value(&cands[0].passphrase)
    );

    let mut rotator = Sc5PassphraseRotator::new(1.5, 15.0);
    rotator.refresh(cands);
    let wait1 = rotator.on_auth_failure();
    assert!(wait1 >= 1.25);
    assert_eq!("user.cfg:LIVE", rotator.current().source_label);
    rotator.on_success();
    assert_eq!(STATE_OK, rotator.auth_state);

    let _ = fs::remove_dir_all(&tmp_root);
}

// 15. ScTelemetryPanelStore
#[test]
fn sc_telemetry_panel_store_seeds_default_panels_supports_create_swap_action_edit_and_persistence() {
    let tmp_file = unique_temp_path("aegis_rust_panels").with_extension("json");
    let store = ScTelemetryPanelStore::new(Some(tmp_file.clone()));
    let defaults = store.get_panels();
    assert_eq!(6, defaults.len());
    assert_eq!("default_flight_combat", store.active_panel_id());
    assert!(defaults.iter().any(|p| p.id == "default_wyvern_raid"));

    let custom = store.create_panel(
        "Bounty Hunter Deck",
        "🎯",
        2,
        &[WIDGET_SHIP_MASTER_MODE, WIDGET_ACTION_PAD],
    );
    assert_eq!(custom.id, store.active_panel_id());
    assert_eq!(7, store.get_panels().len());

    let first_slot_id = &custom.slots[0].slot_id;
    assert!(store.swap_widget_in_slot(&custom.id, first_slot_id, WIDGET_QUANTUM_DRIVE));
    assert_eq!(
        WIDGET_QUANTUM_DRIVE,
        store.get_active_panel().slots[0].widget_kind
    );

    let action_slot_id = &custom.slots[1].slot_id;
    assert!(store.add_or_swap_action_button(
        &custom.id,
        action_slot_id,
        "v_invoke_ping",
        "📶 Charged Ping",
        "PrimaryBtn",
        Some(1800),
    ));
    assert!(store.get_active_panel().slots[1]
        .actions
        .iter()
        .any(|a| a.action_name == "v_invoke_ping" && a.hold_ms == Some(1800)));

    let reloaded = ScTelemetryPanelStore::new(Some(tmp_file.clone()));
    assert_eq!(7, reloaded.get_panels().len());
    assert_eq!(custom.id, reloaded.active_panel_id());
    assert_eq!(
        WIDGET_QUANTUM_DRIVE,
        reloaded.get_active_panel().slots[0].widget_kind
    );

    reloaded.reset_to_default_panels();
    assert_eq!(6, reloaded.get_panels().len());

    let _ = fs::remove_file(&tmp_file);
}

// 16. ScHudPanelStore
#[test]
fn sc_hud_panel_store_seeds_individual_hud_boxes_supports_move_resize_swap_stack_and_persistence() {
    let tmp_hud_file = unique_temp_path("aegis_rust_hud_items").with_extension("json");
    let store = ScHudPanelStore::new(Some(tmp_hud_file.clone()));
    let defaults = store.get_panels();
    assert_eq!(11, defaults.len());
    for expected in [
        HUD_CONTACTS_SEEN,
        HUD_KILL_FEED,
        HUD_SHIP_SHIELDS,
        HUD_FLIGHT_QUANTUM,
        HUD_SERVER_LOCATION,
        HUD_WYVERN_RAID,
        HUD_WYVERN_NOTIFS,
        HUD_ADVANCED_FLIGHT,
    ] {
        assert!(defaults
            .iter()
            .any(|p| p.primary_widget() == expected && p.enabled));
    }

    let created = store.create_panel(HUD_WEAPONS_CM, "Guns & Warnings HUD");
    assert!(store.update_panel_position_and_size(
        &created.id,
        "bottom-left",
        84.5,
        112.0,
        Some(410.0),
    ));
    assert!(store.swap_panel_widget(&created.id, HUD_PYAM_HANGAR, 0, false));
    assert!(store.add_stacked_widget_to_panel(&created.id, HUD_ACTIVE_TIMERS));

    let reloaded = ScHudPanelStore::new(Some(tmp_hud_file.clone()));
    let saved = reloaded.get_panel(&created.id).expect("saved HUD panel");
    assert_eq!("Guns & Warnings HUD", saved.title);
    assert_eq!("bottom-left", saved.anchor);
    assert_eq!(84.5, saved.offset_x);
    assert_eq!(112.0, saved.offset_y);
    assert_eq!(410.0, saved.width);
    assert_eq!(vec![HUD_PYAM_HANGAR, HUD_ACTIVE_TIMERS], saved.widgets);

    reloaded.reset_to_defaults();
    assert_eq!(11, reloaded.get_panels().len());

    let _ = fs::remove_file(&tmp_hud_file);
}

// 17. ScVoiceCueService Embedded WAVs & Composite Fighter-Jet Tone Synthesis
#[test]
fn sc_voice_cue_service_embeds_all_40_neural_betty_wavs_and_synthesizes_composite_buffers() {
    let catalog = ScVoiceCueService::get_catalog();
    assert_eq!(40, catalog.len());

    for def in catalog {
        let wav_bytes = embedded_voice_cue_wav(def.id)
            .unwrap_or_else(|| panic!("missing embedded WAV for {}", def.id));
        assert!(
            wav_bytes.len() > 10_000,
            "Expected non-trivial PCM WAV for {}, got {} bytes",
            def.id,
            wav_bytes.len()
        );

        let voice_only =
            try_build_composite_wav(wav_bytes, ScWarningToneKind::None, 80).expect("voice only");
        assert_eq!(wav_bytes.len(), voice_only.len());

        if def.tone != ScWarningToneKind::None {
            let with_tone =
                try_build_composite_wav(wav_bytes, def.tone, 85).expect("composite tone + voice");
            assert!(
                with_tone.len() > voice_only.len() + 4000,
                "Expected prepended cockpit tone for {}",
                def.id
            );
        }
    }
}

// 18. ScVoiceCueService Hysteresis Engine (GPWS, NAV Shield Guard, Boost, Combat, BOLO 45s)
#[test]
fn sc_voice_cue_service_evaluates_gpws_altitude_boost_nav_shield_guard_combat_and_bolo_hysteresis() {
    let svc = ScVoiceCueService::new(ScVoiceCueSettings::default, false);
    let t0 = Utc.with_ymd_and_hms(2026, 12, 19, 23, 0, 0).unwrap();

    #[allow(clippy::too_many_arguments)]
    fn make_frame(
        alt: Option<f64>,
        r_alt: Option<f64>,
        vsi: f64,
        spd: f64,
        atmo: f64,
        gear: &str,
        landed: bool,
        mm: &str,
        shields: Option<f64>,
        hull: Option<f64>,
        boost: Option<f64>,
        boost_on: bool,
        boost_crit: bool,
        misl_ann: &str,
        decoys: i32,
        h2: Option<f64>,
        qf: Option<f64>,
        g_cur: Option<f64>,
        oxy: Option<f64>,
    ) -> Sc5LiveTelemetryFrame {
        let mut ann = HashMap::new();
        ann.insert("misl".to_string(), misl_ann.to_string());
        Sc5LiveTelemetryFrame {
            is_connected: true,
            game_state: "IN_GAME".to_string(),
            has_actor: true,
            crew_role: "PILOT".to_string(),
            actor_oxygen_pct: oxy,
            has_vehicle: true,
            vehicle_class_name: "ANVL_Hornet_F7A_Mk2".to_string(),
            vehicle_name: "Anvil F7A Hornet Mk II".to_string(),
            vehicle_type: "SPACESHIP".to_string(),
            master_mode: mm.to_string(),
            shield_overall_pct: shields,
            hull_pct: hull,
            is_landed: landed,
            gear_state: gear.to_string(),
            speed_mps: spd,
            altitude_meters: alt,
            radar_altitude_meters: r_alt,
            vertical_speed_mps: vsi,
            atmospheric_density: atmo,
            boost_reserves_pct: boost,
            boost_engaged: boost_on,
            boost_critical: boost_crit,
            annunciators: ann,
            has_weapons: true,
            decoy_count: decoys,
            hydrogen_fuel_pct: h2,
            quantum_fuel_pct: qf,
            g_current: g_cur,
            ..Default::default()
        }
    }

    let base_frame = || {
        make_frame(
            Some(600.0),
            Some(600.0),
            0.0,
            120.0,
            0.85,
            "UP",
            false,
            "SCM",
            Some(100.0),
            Some(100.0),
            Some(100.0),
            false,
            false,
            "NOMINAL",
            12,
            Some(85.0),
            Some(90.0),
            Some(1.2),
            Some(100.0),
        )
    };

    // 1. Nominal high-altitude baseline arms sensors without firing any warnings
    assert!(svc.process_telemetry_frame(&base_frame(), t0).is_empty());

    // 2. Switching to NAV mode (shields drop to 0%) MUST NOT false-alarm "shields_down"
    let mut f_nav = base_frame();
    f_nav.master_mode = "NAV".to_string();
    f_nav.shield_overall_pct = Some(0.0);
    let nav_fired = svc.process_telemetry_frame(&f_nav, t0 + TimeDelta::seconds(1));
    assert!(!nav_fired.iter().any(|c| c.definition.id == "shields_down"));
    assert!(nav_fired.iter().any(|c| c.definition.id == "mode_nav_warning"));

    // Returning to SCM while shields are still at 4% recharging MUST NOT false-alarm until >= 20%
    let mut f_scm_low = base_frame();
    f_scm_low.shield_overall_pct = Some(4.0);
    let scm_low_fired = svc.process_telemetry_frame(&f_scm_low, t0 + TimeDelta::seconds(2));
    assert!(!scm_low_fired.iter().any(|c| c.definition.id == "shields_down"));
    assert!(scm_low_fired.iter().any(|c| c.definition.id == "mode_scm_ready"));

    let mut f_scm_rearm = base_frame();
    f_scm_rearm.shield_overall_pct = Some(65.0);
    assert!(svc
        .process_telemetry_frame(&f_scm_rearm, t0 + TimeDelta::seconds(3))
        .is_empty());

    let mut f_scm_drop = base_frame();
    f_scm_drop.shield_overall_pct = Some(2.0);
    let sh_drop = svc.process_telemetry_frame(&f_scm_drop, t0 + TimeDelta::seconds(4));
    assert!(sh_drop.iter().any(|c| c.definition.id == "shields_down"));

    // 3. Afterburner / Boost Low -> Critical -> Depleted progression & latch suppression
    let mut f_bst_low = base_frame();
    f_bst_low.boost_reserves_pct = Some(22.0);
    f_bst_low.boost_engaged = true;
    let bst_low = svc.process_telemetry_frame(&f_bst_low, t0 + TimeDelta::seconds(6));
    assert_eq!(1, bst_low.len());
    assert_eq!("boost_low", bst_low[0].definition.id);

    f_bst_low.boost_reserves_pct = Some(20.0);
    assert!(svc
        .process_telemetry_frame(&f_bst_low, t0 + TimeDelta::seconds(18))
        .is_empty());

    let mut f_bst_crit = base_frame();
    f_bst_crit.boost_reserves_pct = Some(8.0);
    f_bst_crit.boost_engaged = true;
    f_bst_crit.boost_critical = true;
    let bst_crit = svc.process_telemetry_frame(&f_bst_crit, t0 + TimeDelta::seconds(19));
    assert_eq!(1, bst_crit.len());
    assert_eq!("boost_critical", bst_crit[0].definition.id);

    let mut f_bst_dep = base_frame();
    f_bst_dep.boost_reserves_pct = Some(0.5);
    f_bst_dep.boost_engaged = true;
    let bst_dep = svc.process_telemetry_frame(&f_bst_dep, t0 + TimeDelta::seconds(20));
    assert_eq!(1, bst_dep.len());
    assert_eq!("boost_depleted", bst_dep[0].definition.id);

    // 4. Deep-space 0-G dogfight near asteroid MUST NOT false-alarm GPWS
    let mut f_space = base_frame();
    f_space.altitude_meters = None;
    f_space.radar_altitude_meters = Some(90.0);
    f_space.atmospheric_density = 0.0;
    f_space.vertical_speed_mps = -40.0;
    assert!(svc
        .process_telemetry_frame(&f_space, t0 + TimeDelta::seconds(22))
        .is_empty());

    // 5. Planetary low-altitude descent -> "altitude_low", steep dive -> "pull_up", gear-up approach -> "landing_gear"
    let mut f_low_alt = base_frame();
    f_low_alt.altitude_meters = Some(190.0);
    f_low_alt.radar_altitude_meters = Some(190.0);
    f_low_alt.vertical_speed_mps = -12.0;
    f_low_alt.speed_mps = 95.0;
    let low_alt = svc.process_telemetry_frame(&f_low_alt, t0 + TimeDelta::seconds(25));
    assert!(low_alt.iter().any(|c| c.definition.id == "altitude_low"));

    let mut f_pull_up = base_frame();
    f_pull_up.altitude_meters = Some(140.0);
    f_pull_up.radar_altitude_meters = Some(140.0);
    f_pull_up.vertical_speed_mps = -55.0;
    f_pull_up.speed_mps = 180.0;
    let pull_up = svc.process_telemetry_frame(&f_pull_up, t0 + TimeDelta::seconds(30));
    assert!(pull_up.iter().any(|c| c.definition.id == "pull_up"));

    let mut f_climb = base_frame();
    f_climb.altitude_meters = Some(420.0);
    f_climb.radar_altitude_meters = Some(420.0);
    f_climb.vertical_speed_mps = 15.0;
    f_climb.speed_mps = 80.0;
    assert!(svc
        .process_telemetry_frame(&f_climb, t0 + TimeDelta::seconds(35))
        .is_empty());

    let mut f_gear = base_frame();
    f_gear.altitude_meters = Some(55.0);
    f_gear.radar_altitude_meters = Some(55.0);
    f_gear.vertical_speed_mps = -6.0;
    f_gear.speed_mps = 24.0;
    f_gear.gear_state = "UP".to_string();
    let gear_up = svc.process_telemetry_frame(&f_gear, t0 + TimeDelta::seconds(46));
    assert!(gear_up.iter().any(|c| c.definition.id == "landing_gear"));

    // 6. Missile Lock -> Missile Inbound, Bingo Decoys, Bingo Fuel, Over-G, Oxygen Low & BOLO KOS
    let mut f_combat = base_frame();
    f_combat
        .annunciators
        .insert("misl".to_string(), "WARN".to_string());
    f_combat.hull_pct = Some(24.0);
    f_combat.decoy_count = 2;
    f_combat.hydrogen_fuel_pct = Some(11.0);
    f_combat.g_current = Some(9.4);
    f_combat.actor_oxygen_pct = Some(18.0);
    let combat = svc.process_telemetry_frame(&f_combat, t0 + TimeDelta::seconds(60));
    let combat_ids: HashSet<&str> = combat.iter().map(|c| c.definition.id).collect();
    for expected in [
        "missile_lock",
        "hull_critical",
        "bingo_decoys",
        "bingo_fuel",
        "high_g",
        "oxygen_low",
    ] {
        assert!(combat_ids.contains(expected), "missing {}", expected);
    }

    f_combat
        .annunciators
        .insert("misl".to_string(), "CRIT".to_string());
    let misl_crit = svc.process_telemetry_frame(&f_combat, t0 + TimeDelta::seconds(62));
    assert_eq!(1, misl_crit.len());
    assert_eq!("missile_inbound", misl_crit[0].definition.id);

    // BOLO KOS deduplicates per handle within 45s window
    assert!(svc.notify_bolo_kos_detected("GriefLord", t0 + TimeDelta::seconds(70)));
    assert!(!svc.notify_bolo_kos_detected("GriefLord", t0 + TimeDelta::seconds(85)));
    assert!(svc.notify_bolo_kos_detected("GriefLord", t0 + TimeDelta::seconds(120)));
}

// 18b. ScVoiceCueService Extended Cues (Shield Face, Hull Step, Noise, Faults, QT, Mode, Door, Vitals, Combat Suppression, Squad, Legacy JSON Compat)
#[test]
fn sc_voice_cue_service_extended_cues_combat_suppression_history_and_compat() {
    // Legacy JSON lacking new fields deserializes cleanly with defaults
    let legacy_json = r#"{ "enabled": true, "volume_percent": 77 }"#;
    let parsed: ScVoiceCueSettings = serde_json::from_str(legacy_json).expect("legacy parse");
    assert!(parsed.ship_systems_enabled);
    assert!(parsed.flight_ops_enabled);
    assert!(parsed.squad_events_enabled);
    assert!(parsed.suppress_info_in_combat);
    assert!(!parsed.kill_confirm_enabled);
    assert!(!parsed.sustenance_warnings_enabled);
    assert_eq!(77, parsed.volume_percent);

    let svc = ScVoiceCueService::new(ScVoiceCueSettings::default, false);
    let t0 = Utc.with_ymd_and_hms(2026, 12, 23, 18, 0, 0).unwrap();

    // Baseline frame to arm shields, noise, hull, health, sustenance, QT, SCM
    let mut base = Sc5LiveTelemetryFrame {
        is_connected: true,
        game_state: "IN_GAME".to_string(),
        has_actor: true,
        crew_role: "PILOT".to_string(),
        actor_health_pct: Some(100.0),
        actor_hunger_pct: Some(80.0),
        actor_thirst_pct: Some(80.0),
        actor_body_temp_c: Some(37.0),
        radiation_rate: Some(0.0),
        has_vehicle: true,
        vehicle_class_name: "ANVL_Hornet_F7A_Mk2".to_string(),
        vehicle_name: "F7A".to_string(),
        vehicle_type: "SPACESHIP".to_string(),
        master_mode: "SCM".to_string(),
        quantum_state: "IDLE".to_string(),
        shield_overall_pct: Some(100.0),
        shield_faces_pct: vec![100.0, 100.0, 100.0, 100.0],
        hull_pct: Some(100.0),
        has_weapons: true,
        noise_count: 6,
        door_open_state: "CLOSED".to_string(),
        door_lock_state: "LOCKED".to_string(),
        altitude_meters: Some(120.0),
        radar_altitude_meters: Some(120.0),
        is_landed: false,
        ..Default::default()
    };
    base.power.shield_generators = true;
    base.annunciators.insert("thr".to_string(), "NOMINAL".to_string());
    base.annunciators.insert("pwr".to_string(), "NOMINAL".to_string());
    base.annunciators.insert("cool".to_string(), "NOMINAL".to_string());
    base.annunciators.insert("wpn".to_string(), "NOMINAL".to_string());
    base.annunciators.insert("misl".to_string(), "NOMINAL".to_string());
    assert!(svc.process_telemetry_frame(&base, t0).is_empty());

    // Trigger shield face breach, hull compromised, noise bingo, thruster fault, door open, health crit, radiation, temp, crimestat
    let mut f = base.clone();
    f.shield_faces_pct = vec![0.0, 90.0, 95.0, 80.0];
    f.hull_pct = Some(50.0);
    f.noise_count = 1;
    f.annunciators.insert("thr".to_string(), "WARN".to_string());
    f.door_open_state = "OPEN".to_string();
    f.actor_health_pct = Some(30.0);
    f.radiation_rate = Some(2.5);
    f.actor_body_temp_c = Some(42.0);
    f.crime_stat = 2;
    let fired: HashSet<&str> = svc
        .process_telemetry_frame(&f, t0 + TimeDelta::seconds(5))
        .into_iter()
        .map(|c| c.definition.id)
        .collect();
    for expected in [
        "shield_face_down",
        "hull_warning",
        "bingo_noise",
        "sys_fault_thrusters",
        "door_unsecured",
        "health_critical",
        "radiation_high",
        "temp_extreme",
        "crimestat_active",
    ] {
        assert!(fired.contains(expected), "missing {}", expected);
    }

    // Recent cue log is populated & capped at 12
    assert!(!svc.recent_triggered_cues().is_empty());
    assert!(svc.recent_triggered_cues().len() <= 12);

    // Master mode transition & Quantum exit + spool
    let mut qt_align = base.clone();
    qt_align.master_mode = "NAV".to_string();
    qt_align.quantum_state = "ALIGNING".to_string();
    qt_align.quantum_spool_pct = 100.0;
    qt_align.quantum_calibration_pct = 100.0;
    qt_align.quantum_destination = "MicroTech".to_string();
    let align_ids: HashSet<&str> = svc
        .process_telemetry_frame(&qt_align, t0 + TimeDelta::seconds(20))
        .into_iter()
        .map(|c| c.definition.id)
        .collect();
    assert!(align_ids.contains("mode_nav_warning"));
    assert!(align_ids.contains("quantum_spooled"));

    let mut qt_trav = qt_align.clone();
    qt_trav.quantum_state = "TRAVELING".to_string();
    let _ = svc.process_telemetry_frame(&qt_trav, t0 + TimeDelta::seconds(25));

    let mut qt_done = qt_trav.clone();
    qt_done.quantum_state = "COOLDOWN".to_string();
    let exit_ids: HashSet<&str> = svc
        .process_telemetry_frame(&qt_done, t0 + TimeDelta::seconds(35))
        .into_iter()
        .map(|c| c.definition.id)
        .collect();
    assert!(exit_ids.contains("quantum_exit"));

    // Door unsecured does NOT fire when landed OR when closed+unlocked
    let mut landed_open = base.clone();
    landed_open.is_landed = true;
    landed_open.radar_altitude_meters = Some(2.0);
    landed_open.altitude_meters = Some(2.0);
    landed_open.door_open_state = "OPEN".to_string();
    let landed_ids: HashSet<&str> = svc
        .process_telemetry_frame(&landed_open, t0 + TimeDelta::seconds(45))
        .into_iter()
        .map(|c| c.definition.id)
        .collect();
    assert!(!landed_ids.contains("door_unsecured"));

    let mut closed_unlocked = base.clone();
    closed_unlocked.door_open_state = "CLOSED".to_string();
    closed_unlocked.door_lock_state = "UNLOCKED".to_string();
    let cu_ids: HashSet<&str> = svc
        .process_telemetry_frame(&closed_unlocked, t0 + TimeDelta::seconds(46))
        .into_iter()
        .map(|c| c.definition.id)
        .collect();
    assert!(!cu_ids.contains("door_unsecured"));

    // Combat suppression silences Info cues during RWR CRIT window
    let mut crit = base.clone();
    crit.annunciators.insert("misl".to_string(), "CRIT".to_string());
    let crit_fired = svc.process_telemetry_frame(&crit, t0 + TimeDelta::seconds(60));
    assert!(crit_fired.iter().any(|c| c.definition.id == "missile_inbound"));
    assert!(svc
        .trigger_cue_by_id("pyam_opening", "Suppressed", t0 + TimeDelta::seconds(62), false)
        .is_none());
    // Allowed again after 8s window expires
    assert!(svc
        .trigger_cue_by_id("pyam_opening", "After combat", t0 + TimeDelta::seconds(70), false)
        .is_some());

    // Optional kill confirm is disabled by default; squad casualty cues are enabled
    assert!(!svc.notify_kill_confirmed("Bandit", "Gladius"));
    assert!(svc.notify_squad_casualty("downed", "Wingman1"));
    assert!(svc.notify_squad_casualty("dead", "Wingman1"));
}

#[test]
fn rsi_dossier_parser_location_comma_and_org_member_formatting_work_end_to_end() {
    use aegis_core::sc::rsi::{
        citizen_profile_url, format_member_count, org_profile_url, parse_citizen_and_orgs_html,
        parse_org_page_summary_html,
    };

    // 1. Affiliated-only citizen (Nagata): no main org on overview, affiliated org + member count on /organizations
    let nagata_main = r#"
      <p class="entry citizen-record">
        <span class="label">UEE Citizen Record</span>
        <strong class="value">#3916217</strong>
      </p>
      <div class="profile left-col">
        <div class="info">
          <p class="entry"><strong class="value">Nagata</strong></p>
          <p class="entry"><span class="label">Handle name</span><strong class="value">Nagata</strong></p>
        </div>
      </div>
      <div class="main-org right-col visibility-">
        <span class="title">Main organization </span>
        <div class="inner clearfix"><div class="empty">NO MAIN ORG FOUND IN PUBLIC RECORDS</div></div>
        <span class="deco-separator top"></span>
      </div>
      <div class="left-col"><div class="inner">
        <p class="entry"><span class="label">Enlisted</span><strong class="value">Jun 13, 2024</strong></p>
        <p class="entry"><span class="label">Location</span><strong class="value">United States <span>,</span> Vermont</strong></p>
        <p class="entry"><span class="label">Fluency</span><strong class="value">English</strong></p>
      </div></div>
    "#;
    let nagata_orgs = r#"
      <div class="box-content org affiliation  visibility-V ">
        <div class="thumb">
          <a href="/orgs/ACTIVEE"><img src="/media/ACTIVEE-Logo.png" /></a>
          <span class="members">841 members</span>
        </div>
        <div class="info">
          <p class="entry orgtitle"><a href="/orgs/ACTIVEE" class="value data15">Believe Nation</a></p>
          <p class="entry"><span class="label data11">Spectrum Identification (SID)</span><strong class="value data1">ACTIVEE</strong></p>
          <p class="entry"><span class="label data7">Organization rank</span><strong class="value data13">Recruit</strong></p>
        </div>
      </div>
    "#;
    let prof_n = parse_citizen_and_orgs_html("nagata", nagata_main, Some(nagata_orgs), None);
    assert!(prof_n.ok);
    assert_eq!("Nagata", prof_n.handle);
    assert_eq!("#3916217", prof_n.uee_record);
    assert_eq!("Jun 13, 2024", prof_n.enlisted);
    assert_eq!("United States, Vermont", prof_n.location);
    assert_eq!("English", prof_n.fluency);
    assert!(prof_n.main_org.is_none());
    assert_eq!(1, prof_n.affiliated_orgs.len());
    let aff = &prof_n.affiliated_orgs[0];
    assert_eq!("ACTIVEE", aff.sid);
    assert_eq!("Believe Nation", aff.name);
    assert_eq!("Recruit", aff.rank);
    assert_eq!(841, aff.members);
    assert_eq!("https://robertsspaceindustries.com/en/orgs/ACTIVEE", aff.url);
    assert!(prof_n.orgs_summary.contains("841 members"));
    assert_eq!("[ACTIVEE · 841]", aff.compact_chip_label());
    assert_eq!(
        "https://robertsspaceindustries.com/en/citizens/Nagata",
        citizen_profile_url("Nagata")
    );
    assert_eq!(
        "https://robertsspaceindustries.com/en/orgs/WVN",
        org_profile_url("[wvn]")
    );
    assert_eq!("1,234", format_member_count(1234));

    // 2. Redacted org with &nbsp; entities must resolve to REDACTED without leaking "&nbsp;"
    let redacted_main = r#"
      <p class="entry citizen-record"><span class="label">UEE Citizen Record</span><strong class="value">#652884</strong></p>
      <div class="profile left-col"><div class="info">
        <p class="entry"><span class="label">Handle name</span><strong class="value">Zyloh-CIG</strong></p>
      </div></div>
      <div class="main-org right-col visibility-R">
        <span class="title">Main organization </span>
        <div class="inner clearfix"><div class="info">
          <p class="entry"><span class="label data6">&nbsp;&nbsp;&nbsp;</span><strong class="value data6">&nbsp;&nbsp;&nbsp;</strong></p>
        </div></div>
        <span class="deco-separator top"></span>
      </div>
      <div class="left-col"><div class="inner">
        <p class="entry"><span class="label">Enlisted</span><strong class="value">Nov 17, 2014</strong></p>
      </div></div>
    "#;
    let redacted_orgs = r#"
      <div class="box-content org main visibility-R">
        <div class="restriction-r restriction"></div>
        <div class="info"><p class="entry"><strong class="value data4">&nbsp;&nbsp;&nbsp;&nbsp;</strong></p></div>
      </div>
    "#;
    let prof_z = parse_citizen_and_orgs_html("Zyloh-CIG", redacted_main, Some(redacted_orgs), None);
    let m_red = prof_z.main_org.expect("redacted main org");
    assert!(m_red.redacted);
    assert_eq!("REDACTED", m_red.sid);
    assert!(m_red.effective_url().is_none());
    assert!(!prof_z.orgs_summary.contains("nbsp"));

    // 3. Org page summary fallback parses member count & org title
    let org_page = r#"<span class="count">1,234 members</span><h1>Star Fleet / <span class="symbol">FLT</span></h1>"#;
    let (cnt, oname) = parse_org_page_summary_html(org_page);
    assert_eq!(1234, cnt);
    assert_eq!(Some("Star Fleet".to_string()), oname);
}

