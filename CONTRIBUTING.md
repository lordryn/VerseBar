# Contributing to VerseBar

Thank you for your interest in contributing to VerseBar!

## Getting Started

### Prerequisites

- **OS:** Windows 10 or Windows 11 (x64)
- **Toolchain:** Rust stable (`x86_64-pc-windows-msvc` recommended)
- **Runtime:** Microsoft Edge WebView2 Runtime (preinstalled on Windows 11)
- **Optional:** `SDL3.dll` placed next to the executable for HOSAS button chord bindings

### Building Locally

```powershell
cargo check --workspace
cargo test --workspace
cargo build --release
```

## Making Changes

1. Fork the repository and create a branch from `main`.
2. Keep changes focused and minimal—avoid unrelated refactoring.
3. Do not commit personal file paths, API keys, tokens, private LAN addresses, or local build artifacts.
4. Run `cargo test --workspace` before opening a pull request.
5. Describe what you changed, how you tested it, and include screenshots for UI or HUD changes.

## Project Architecture

- `crates/aegis-proto` — Star Citizen 5.0 gRPC/proto3 telemetry wire codec.
- `crates/aegis-core` — Local `Game.log` tailer, SC 5.0 telemetry client, HUD panel store, voice cues, Verse utilities, and Windows input/hotkey helpers.
- `crates/aegis-app` — Native `eframe`/`egui` desktop shell, top bar, tactical drawer, HUD overlay renderer, system tray, and WebView2 host.

## Code Style & Licensing

By contributing to VerseBar, you agree that your contributions will be licensed under the [MIT License](LICENSE).
