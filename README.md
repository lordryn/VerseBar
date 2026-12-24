# VerseBar

**Single-machine Star Citizen cockpit top bar, tactical drawer, and SC 5.0 telemetry HUD for Windows.**

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Platform: Windows 10/11](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6.svg)](#requirements)
[![Version: 1.0.0](https://img.shields.io/badge/Version-1.0.0-informational.svg)](CHANGELOG.md)

VerseBar is a lightweight, local-only Rust desktop companion for Star Citizen. It docks cleanly to the top edge of your monitor, provides a collapsible tactical drawer, renders customizable floating HUD/MFD panels over gameplay, and plays crisp cockpit voice cues—with **zero telemetry** and no external servers required.

## Features

- **Cockpit Top Bar & Tactical Drawer** — Low-footprint docked Windows AppBar with quick access to server clocks, timers, intel, trade tools, and settings.
- **Star Citizen 5.0 Telemetry HUD** — Connects to the local SC 5.0 loopback gRPC telemetry stream for live ship, shield, hull, power, quantum, and contract state.
- **Modular HUD & MFD Panels** — Create, position, and toggle floating overlay panels tailored to your cockpit layout.
- **Cockpit Voice Cues** — 40 built-in tactical audio callouts (missile lock, shields down, pull up, quantum spooled, low fuel/O2, and more) played locally through Windows audio.
- **Local `Game.log` Tailer & Watchlist** — Tracks local session events, ship catalog data, public RSI dossier lookups, and a personal JSON BOLO/KOS watchlist.
- **Verse Utilities** — Integrated UEX 2.0 trade/market lookups, mission and executive hangar timers, command palette, and embedded WebView2 reference tools.
- **Hotkeys & Optional HOSAS Support** — Configurable global keyboard shortcuts plus optional SDL3 joystick/HOSAS button chord bindings.
- **Zero Telemetry** — No analytics, no crash uploads, no accounts, and no inbound network listeners. Everything runs locally on your machine.

## Requirements

- **Windows 10 or Windows 11** (64-bit)
- **Microsoft Edge WebView2 Runtime** (preinstalled on Windows 11; available from Microsoft for Windows 10)
- **Optional:** `SDL3.dll` placed alongside the VerseBar executable to enable HOSAS button chord bindings

## Installation & Updates

Planned official distribution uses a per-user **Velopack** installer published via GitHub Releases with clean delta updates and no UAC prompts required.

### Code Signing Roadmap

Official Windows binaries and installers are planned to be Authenticode-signed through the **SignPath Foundation** open-source code signing program once public releases begin.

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
