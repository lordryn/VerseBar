# VELOPACK_SIGNPATH.md

## Overview
VerseBar distributes `versebar.exe` via **Velopack** (a cross-platform installer and auto-update framework with Rust runtime support) and **GitHub Releases**, eliminating the need for PowerShell hot-swap scripts. Releases include signed/unsigned builds, with optional Authenticode signing through [SignPath Foundation](https://signpath.org/foundation/).

---

## Applying for SignPath Foundation (free OSS Authenticode signing)

### Prerequisites
- Public GitHub repo with OSI-approved MIT license
- Transparent CI builds from GitHub Actions (no obfuscation/packed malware patterns)
- Reproducible/auditable release workflow

### Step-by-step Checklist
1. Apply at [https://signpath.org/foundation/](https://signpath.org/foundation/)
2. Link repo and `LICENSE` file during application
3. Configure:
   - Organization slug
   - Project slug
   - Signing policy
   - Artifact configuration slug
4. Set credentials in GitHub Actions:
   - Secret: `SIGNPATH_API_TOKEN`
   - Repository variable: `SIGNPATH_ORGANIZATION_ID`
5. Uncomment the SignPath step in `.github/workflows/release.yml`
6. Verify signature with:
   ```bash
   signtool verify /pa /v versebar.exe
   # or
   Get-AuthenticodeSignature versebar.exe
   ```

---

## Day-1 Fallback (while SignPath approval is pending)

- **Clean unsigned MSVC `x86_64-pc-windows-msvc` release build**
- **Embedded PE `VERSIONINFO` metadata** and Windows `app.manifest` (use `crates/aegis-app/build.rs`):
  - `asInvoker`
  - `PerMonitorV2`
  - UTF-8 code page
  - Win 10/11 compatibility GUID
- **Velopack `vpk pack`** packaging + `SHA256SUMS.txt` published with GitHub Releases
- **Clear SmartScreen notice** in release notes for first-time users
- **Submit false-positive detections** to Microsoft Security Intelligence WDSI:
  - [https://www.microsoft.com/en-us/wdsi/filesubmission](https://www.microsoft.com/en-us/wdsi/filesubmission)
  - Choose "Software developer"
  - Upload clean release artifact
  - Link public GitHub release & source

---

## Future Minor Release: Adding Velopack Runtime Update Check/Apply

### Implementation
- Add `velopack` crate in `aegis-app`:
  ```rust
  VelopackApp::build().run()
  ```
  - `UpdateManager` points to GitHub Releases source
- **UI Flow**:
  - Settings → Updates
  - Check for updates
  - Download delta/full package
  - Prompt user to restart & apply
  - **No PowerShell hot-swap scripts or custom local ECDSA daemons**
- **Test update flow locally**:
  - Stage two versions (e.g., `1.0.0`, `1.0.1`) into a local directory with `vpk pack`
  - Point `UpdateManager` at the local feed to verify check, download, and restart-to-apply before publishing to GitHub Releases
