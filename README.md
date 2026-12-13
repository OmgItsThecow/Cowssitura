# Cowssitura

Offline-first, cross-platform (Windows & Linux) desktop singing & ear-training studio combining authentic studio vocal pedagogy with deterministic real-time audio DSP.

## Workspace Layout

```text
Cowssitura/
├── Cargo.toml                         # Rust workspace (dsp-core + audio-engine)
├── assets/soundfonts/
│   └── cowssitura_studio_piano.sf2    # Bundled 100% offline Studio Piano, Warm Pad & Woodblock SF2
├── crates/
│   ├── dsp-core/                      # Pure deterministic DSP core + synthetic signal tests
│   └── audio-engine/                  # Lock-free full-duplex cpal I/O, rustysynth SF2, Vocal Mirror
├── apps/desktop/                      # Tauri v2 + TypeScript/Canvas dark-mode studio interface
├── scripts/
│   └── generate_studio_piano_sf2.py   # Reproducible offline SoundFont 2.01 generator
└── docs/architecture.md               # Real-time pipeline & safety invariants
```

## Phase 1 Commands

### Run DSP & Audio Engine Unit Tests (100% Offline)
```bash
cargo test --workspace
```

### Build Desktop Frontend
```bash
cd apps/desktop
npm install
npm run build
```

### Run Desktop Studio App (Tauri v2)
```bash
cd apps/desktop
npm run tauri dev
```

*(On Windows, `stable-x86_64-pc-windows-gnu` builds without Visual Studio Build Tools; on Linux, install `libasound2-dev` and WebKitGTK/Tauri system libraries.)*

## Packaging a Release

The version lives in `apps/desktop/src-tauri/tauri.conf.json` (keep `package.json` and the Cargo manifests in sync).

### Windows — portable zip (no installer, fully offline)
```powershell
powershell -ExecutionPolicy Bypass -File scripts\release-windows-portable.ps1
```
Output: `release\Cowssitura-<version>-windows-x64-portable.zip` (`Cowssitura.exe` + `WebView2Loader.dll` on GNU builds).

### Windows — NSIS installer
```powershell
cd apps\desktop
npm run release:windows
```
Output: `apps\desktop\src-tauri\target\release\bundle\nsis\Cowssitura_<version>_x64-setup.exe`.
The first run downloads the NSIS toolchain and the WebView2 bootstrapper, so it needs internet access.

### Linux — `.deb` and AppImage (must be built on Linux)
```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf libasound2-dev
cd apps/desktop && npm ci && npm run release:linux
```
Output: `apps/desktop/src-tauri/target/release/bundle/{deb,appimage}/`.

### iOS — iPhone & iPad (requires macOS + Xcode 15+)
Cowssitura is configured for Tauri v2 iOS (`staticlib`, sandboxed `app_data_dir`, CoreAudio `AVAudioSession`-safe default buffer sizing, safe-area touch CSS, and `Info.ios.plist` microphone permission). On a Mac with Xcode installed:
```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cd apps/desktop
npm ci
npm run ios:init
# Copy microphone permission into the generated Xcode Info.plist if needed:
# see apps/desktop/src-tauri/Info.ios.plist
npm run ios:dev      # Run on iOS Simulator or connected iPhone/iPad
npm run ios:build    # Archive signed .ipa via Xcode
```

### CI (both platforms)
Push a version tag to GitHub and `.github/workflows/release.yml` runs the test suite, then builds the Windows installer and Linux packages into a draft GitHub Release:
```bash
git tag v0.1.0 && git push origin v0.1.0
```

## Studio Keyboard Shortcuts (Phase 1)
- `1` — Audio Calibration Wizard
- `2` — Vocal Range Profiler
- `Space` — Play Studio Piano `I` reference chord
- `M` — Instant Vocal Mirror replay (last 4 s, RTT latency-aligned)
- `R` — Toggle 100%-wet Comfort Reverb monitor
