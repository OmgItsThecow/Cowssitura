# Cowssitura

**🇺🇸 English** | [🇪🇸 Español](README.es.md)

[![Release](https://img.shields.io/github/v/release/OmgItsThecow/Cowssitura?style=flat-square)](https://github.com/OmgItsThecow/Cowssitura/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg?style=flat-square)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS%20%7C%20iOS--ready-lightgrey?style=flat-square)](#packaging-a-release)
[![CI](https://github.com/OmgItsThecow/Cowssitura/actions/workflows/release.yml/badge.svg)](https://github.com/OmgItsThecow/Cowssitura/actions/workflows/release.yml)

**Cowssitura** is an offline-first, cross-platform (**Windows, Linux, macOS**, and **iOS-ready**) vocal pedagogy and ear-training studio combining authentic studio vocal coaching with deterministic real-time audio DSP.

---

## Features

- **Real-Time Pitch Detection (MPM)**: McLeod Pitch Method with FFT-accelerated NSDF and parabolic peak interpolation (65–1200 Hz), clarity gating, and RMS energy tracking.
- **Vibrato-Aware Analysis**: Separates true pitch center (~200 ms moving average) from natural vibrato oscillation (4.5–7.5 Hz).
- **Onset & Scoop Tracking**: Vowel onset detection with grace windows to avoid penalizing expressive entrances.
- **Dynamics & Yelling Reflex Guardrail**: Tracks volume-vs-pitch coupling (+dB/semitone) to encourage healthy vocal support.
- **Audio Calibration Wizard**: Measures ambient noise floor, speaker bleed, and round-trip latency (RTT) via chirp cross-correlation.
- **Safe Monitoring & Comfort Reverb**: Dry software pass-through is only enabled when RTT < 12 ms; otherwise dry is muted with a toggleable 100%-wet Schroeder/Freeverb comfort reverb.
- **Vocal Range Profiler**: Estimates speaking pitch, comfortable range, and passaggio zone.
- **Instant Vocal Mirror**: Lock-free sample-clock-aligned replay of the last 4 seconds of singing, compensated by calibrated RTT.
- **Drone / Tanpura Mode**: Continuous harmonic reference drone for intonation and ear training.
- **Exercise Packs (JSON) & MusicXML Import**: Load custom vocal exercises and practice directly from MusicXML scores.
- **MIDI Looper & Bundled Studio SoundFont**: Built-in `cowssitura_studio_piano.sf2` (Studio Piano, Warm Pad, Woodblock) via `rustysynth`—100% offline.
- **Live Spectrogram & Practice Journal**: Real-time visual feedback and atomic session journaling.
- **Bilingual UI**: Full English and Spanish (`EN` / `ES`) interface built in.

---

## Download

Grab the latest pre-built installers and packages from [GitHub Releases](https://github.com/OmgItsThecow/Cowssitura/releases/latest):

- **Windows**: NSIS installer (`.exe`)
- **Linux**: `.deb` package & `AppImage`
- **macOS**: `.dmg` installer & `.app` bundle

---

## Workspace Layout

```text
Cowssitura/
├── Cargo.toml                         # Rust workspace (dsp-core + audio-engine)
├── assets/soundfonts/
│   └── cowssitura_studio_piano.sf2    # Bundled 100% offline Studio Piano, Warm Pad & Woodblock SF2
├── crates/
│   ├── dsp-core/                      # Pure deterministic DSP core + synthetic signal tests
│   └── audio-engine/                  # Lock-free full-duplex cpal I/O, rustysynth SF2, Vocal Mirror, Journal
├── apps/desktop/                      # Tauri v2 + TypeScript/Canvas dark-mode studio interface (EN/ES)
├── scripts/
│   ├── generate_studio_piano_sf2.py   # Reproducible offline SoundFont 2.01 generator
│   ├── generate_icons.py              # App icon generator
│   └── release-windows-portable.ps1   # Windows portable zip packager
└── docs/architecture.md               # Real-time pipeline & safety invariants
```

---

## Development

### Run DSP & Audio Engine Tests (100% Offline)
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

---

## Packaging a Release

Keep the version in sync across `Cargo.toml`, `apps/desktop/package.json`, and `apps/desktop/src-tauri/tauri.conf.json`.

### Windows — portable zip (offline)
```powershell
powershell -ExecutionPolicy Bypass -File scripts\release-windows-portable.ps1
```
Output: `release\Cowssitura-<version>-windows-x64-portable.zip`.

### Windows — NSIS installer
```powershell
cd apps\desktop
npm run release:windows
```
Output: `apps\desktop\src-tauri\target\release\bundle\nsis\Cowssitura_<version>_x64-setup.exe`.

### Linux — `.deb` & `AppImage`
```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf libasound2-dev
cd apps/desktop && npm ci && npm run release:linux
```
Output: `apps/desktop/src-tauri/target/release/bundle/{deb,appimage}/`.

### macOS — `.dmg` & `.app`
```bash
cd apps/desktop && npm ci && npm run release:macos
```
Output: `apps/desktop/src-tauri/target/release/bundle/{dmg,macos}/`.

### iOS — iPhone & iPad (requires macOS + Xcode 15+)
Cowssitura is configured for Tauri v2 iOS (`staticlib`, sandboxed `app_data_dir`, CoreAudio `AVAudioSession`-safe buffer sizing, safe-area touch CSS, and `Info.ios.plist` microphone permission):
```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cd apps/desktop
npm ci
npm run ios:init
# Copy microphone permission from apps/desktop/src-tauri/Info.ios.plist into the generated Xcode Info.plist if needed
npm run ios:dev      # Run on iOS Simulator or connected iPhone/iPad
npm run ios:build    # Archive signed .ipa via Xcode
```

### CI/CD (Automated GitHub Releases)
Push a `v*` tag to trigger `.github/workflows/release.yml`, which runs `cargo test --workspace`, verifies the iOS Rust `staticlib` target, and publishes Windows, Linux, and macOS packages directly to a GitHub Release:
```bash
git tag v1.1.1 && git push origin v1.1.1
```

---

## Studio Keyboard Shortcuts

- `1` — Audio Calibration Wizard
- `2` — Vocal Range Profiler
- `Space` — Play Studio Piano `I` reference chord
- `M` — Instant Vocal Mirror replay (last 4 s, RTT latency-aligned)
- `R` — Toggle 100%-wet Comfort Reverb monitor

---

## Part of the Cow Music Suite

Explore all apps and direct downloads on the [Cow Music Suite landing page](https://omgitsthecow.github.io).

---

## License

Licensed under the [MIT License](LICENSE).
