# Changelog

All notable changes to VerseBar will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.0.2] - 2026-12-29

### Added
- **Overhauled RSI Dossier & Spectrum Lookup**: fetches `/en/citizens/<handle>/organizations` alongside Citizen Overview and Spectrum member autocomplete (including moniker-to-handle resolution, suggestions when not found, redacted org `&nbsp;` cleanup, and fallback `/en/orgs/<SID>` member count enrichment).
- **Main Lookup, RSI Citizen & Org Link Chips + Member Counts**: clickable Main Lookup (`Lookup` / magnifying-glass chip), direct RSI citizen links, and clickable RSI org badges with member counts (`[SID 👥 N] ↗`) across the RSI Dossier card, Command Palette (`@handle`), Seen Contacts, `Game.log` Comms Ship Owners, BOLO Watchlist, Session Combat Log, `Kills & Seen Mini` MFD widget, Settings Muted Pilots & Recent Cue Log, and `HUD_CONTACTS_SEEN` / `HUD_KILL_FEED` overlays.
- Screenshot documentation in `README.md`.

### Fixed
- Affiliated-only RSI accounts without a primary organization now populate full affiliated org lists, member counts, and org-based BOLO matches.
- Normalized HTML location commas (`United States , Vermont` -> `United States, Vermont`).

## [1.0.1] - 2026-12-27

### Added
- **Auto (Pilot/Turret) / Always On toggle** in the Advanced Flight HUD edit controls (`AUTO (PILOT/TURRET)` hides split wings, compass ribbon, and quantum bar when outside a pilot or turret seat; `ALWAYS ON` keeps them visible).
- `Sc5LiveTelemetryFrame::is_in_pilot_or_turret_seat()` and `ScHudPanelStore::update_panel_auto_hide()` with unit tests.
- **Transition-phase flashing** for landing gear (`DEP`/`RET`), VTOL, doors (`OPN`/`CLS`), locks (`LCK`/`ULK`), transformations, spooled master mode transitions, quantum `ALIGNING`/`COOLDOWN`, boost critical, and `CRIT` annunciators.

### Changed
- **Advanced Flight HUD visibility pass**: enlarged elevation/altitude readout (`R-ALT` / `MSL`) to `15.5pt` bold with low-altitude color warnings, increased typography sizes and contrast across both wings, compass ribbon, and quantum bar, thickened bracket spines, and raised the non-edit glass alpha floor for readability over bright terrain.

### Fixed
- Guarded `force_activate_window` and `restore_external_foreground_window` with a short `WM_NULL` responsiveness probe to avoid deadlocking the UI thread on hung/blocked windows (such as `StarCitizen_Launcher.exe`).
- Cleared the `:Q` quantum bar HWND cache entry when hiding the Advanced Flight HUD.

## [1.0.0] - 2026-12-24

### Added
- Initial public release layout for **VerseBar**, a single-machine Star Citizen cockpit top bar, tactical drawer, and SC 5.0 telemetry HUD for Windows 10/11.
- Star Citizen 5.0 local gRPC telemetry client and proto3 wire codec.
- Modular floating HUD and telemetry MFD panel system with customizable layouts.
- Embedded cockpit voice cue callouts played locally via WASAPI.
- Local `Game.log` tailer, ship catalog, RSI dossier lookup, and local BOLO/KOS watchlist.
- Built-in Verse utilities (UEX 2.0 market/trade client, executive hangar & mission timers, server clocks, and curated reference tools via WebView2).
- Global hotkey support and optional SDL3 HOSAS chord bindings.
- MIT license, contributor guide, security policy, and code of conduct.
