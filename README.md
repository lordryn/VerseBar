# VerseBar

**Single-machine Star Citizen cockpit top bar, tactical drawer, and SC 5.0 telemetry HUD for Windows.**

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Platform: Windows 10/11](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6.svg)](#requirements)
[![Version: 1.0.2](https://img.shields.io/badge/Version-1.0.2-informational.svg)](CHANGELOG.md)

VerseBar is a lightweight, local-only Rust desktop companion for Star Citizen. It docks cleanly to the top edge of your monitor, provides a collapsible tactical drawer, renders customizable floating HUD/MFD panels over gameplay, and plays crisp cockpit voice cues—with **zero telemetry** and no external servers required.

## Screenshots

### Docked Top Bar & Slide-Down Tactical Drawer
![VerseBar Cockpit Top Bar and Tactical Drawer](docs/screenshots/cockpit-topbar-drawer.png)

### Intel, RSI Dossier Lookup & BOLO Watchlist
![VerseBar Intel and BOLO Watchlist with RSI Lookup and Org Member Counts](docs/screenshots/intel-bolo-lookup.png)

### Tactical Command Palette (`@handle` RSI Lookup)
![VerseBar Command Palette inline RSI Dossier lookup](docs/screenshots/command-palette-lookup.png)

### Desktop Cockpit Center
![VerseBar Cockpit Center SC 5.0 MFD Panels](docs/screenshots/control-center.png)

## Features

- **Cockpit Top Bar & Tactical Drawer** — Low-footprint docked Windows AppBar with quick access to server clocks, timers, intel, trade tools, and settings.
- **Star Citizen 5.0 Telemetry HUD** — Connects to the local SC 5.0 loopback gRPC telemetry stream for live ship, shield, hull, power, quantum, and contract state.
- **Modular HUD & MFD Panels** — Create, position, and toggle floating overlay panels tailored to your cockpit layout.
- **Cockpit Voice Cues** — 40 built-in tactical audio callouts (missile lock, shields down, pull up, quantum spooled, low fuel/O2, and more) played locally through Windows audio.
- **Local `Game.log` Tailer, RSI Dossier & Watchlist** — Tracks local session events, combat/sighting logs, and a personal JSON BOLO/KOS watchlist with full RSI citizen + organization lookups (main & affiliated orgs, member counts, clickable RSI citizen/org links, and Spectrum moniker autocomplete).
- **Verse Utilities** — Integrated UEX 2.0 trade/market lookups, mission and executive hangar timers, command palette, and embedded WebView2 reference tools.
- **Hotkeys & Optional HOSAS Support** — Configurable global keyboard shortcuts plus optional SDL3 joystick/HOSAS button chord bindings.
- **Zero Telemetry** — No analytics, no crash uploads, no accounts, and no inbound network listeners. Everything runs locally on your machine.

## Requirements

- **Windows 10 or Windows 11** (64-bit)
- **Microsoft Edge WebView2 Runtime** (preinstalled on Windows 11; available from Microsoft for Windows 10)
- **Optional:** `SDL3.dll` placed alongside the VerseBar executable to enable HOSAS button chord bindings

## Installation & Updates

Planned official distribution uses a per-user **Velopack** installer published via GitHub Releases with clean delta updates and no UAC prompts required.

## Code signing policy

Free code signing is planned to be provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/), once the project meets program eligibility and builds reputation through initial public releases.

In the meantime, official releases are built reproducibly on GitHub Actions (`x86_64-pc-windows-msvc`) and published with `SHA256SUMS.txt` checksums.

### Team Roles

- **Committers and Reviewers:** [@lordryn](https://github.com/lordryn)
- **Approvers:** [@lordryn](https://github.com/lordryn)

### Privacy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.

- Local configuration, `Game.log` events, SC 5.0 loopback telemetry, and watchlists stay on your machine.
- Optional lookups initiated by the user (e.g., public RSI dossier queries, UEX 2.0 market lookups, embedded WebView2 reference tools, and update checks) connect directly to those respective services.

## Building from Source

Install the Rust stable toolchain targeting `x86_64-pc-windows-msvc`, then run:

```powershell
cargo build --release
```

To run the workspace tests:

```powershell
cargo test --workspace
```

## Privacy & Disclaimer

- VerseBar collects **zero telemetry**. All configuration files and watchlists stay on your local disk.
- VerseBar is an unofficial fan-made utility and is not affiliated with Cloud Imperium Games or Roberts Space Industries.

## Contributing

Contributions are welcome! Please read [CONTRIBUTING.md](CONTRIBUTING.md) and our [Code of Conduct](CODE_OF_CONDUCT.md). For security issues, see [SECURITY.md](SECURITY.md).

## License

Licensed under the [MIT License](LICENSE) — © 2026 VerseBar Contributors.
