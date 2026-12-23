# Cowssitura

[🇺🇸 English](README.md) | **🇪🇸 Español**

[![Release](https://img.shields.io/github/v/release/OmgItsThecow/Cowssitura?style=flat-square)](https://github.com/OmgItsThecow/Cowssitura/releases/latest)
[![Licencia: MIT](https://img.shields.io/badge/Licencia-MIT-blue.svg?style=flat-square)](LICENSE)
[![Plataformas](https://img.shields.io/badge/plataformas-Windows%20%7C%20Linux%20%7C%20macOS%20%7C%20iOS--ready-lightgrey?style=flat-square)](#empaquetado-de-versiones)
[![CI](https://github.com/OmgItsThecow/Cowssitura/actions/workflows/release.yml/badge.svg)](https://github.com/OmgItsThecow/Cowssitura/actions/workflows/release.yml)

**Cowssitura** es un estudio de pedagogía vocal y entrenamiento auditivo multiplataforma (**Windows, Linux, macOS** y preparado para **iOS**), diseñado para funcionar **100 % sin conexión (offline-first)**, combinando técnicas reales de coaching vocal con procesamiento DSP de audio determinista en tiempo real.

---

## Características

- **Detección de Afinación en Tiempo Real (MPM)**: Método de Pitch de McLeod con NSDF acelerado por FFT e interpolación parabólica (65–1200 Hz), puerta de claridad y seguimiento de energía RMS.
- **Análisis Consciente del Vibrato**: Separa el centro tonal real (media móvil de ~200 ms) de la oscilación natural del vibrato (4.5–7.5 Hz).
- **Detección de Inicio y "Scoop"**: Identifica el ataque vocálico con ventanas de tolerancia para no penalizar entradas expresivas.
- **Dinámica y Control de Reflejo de Grito**: Monitorea la relación volumen/tono (+dB/semitono) para fomentar un apoyo vocal saludable.
- **Asistente de Calibración de Audio**: Mide el piso de ruido ambiental, la fuga de altavoces y la latencia de ida y vuelta (RTT) mediante correlación cruzada de chirp.
- **Monitoreo Seguro y Reverb de Confort**: El paso directo (dry) solo se habilita si el RTT < 12 ms; de lo contrario se silencia y se ofrece una reverb Schroeder/Freeverb 100 % wet.
- **Perfilador de Rango Vocal**: Estima la voz hablada, el rango cómodo y la zona de passaggio.
- **Espejo Vocal Instantáneo (Vocal Mirror)**: Reproducción sin bloqueos (lock-free) de los últimos 4 segundos cantados, alineada por el reloj de muestras según el RTT calibrado.
- **Modo Drone / Tanpura**: Referencia armónica continua para entonación y entrenamiento auditivo.
- **Paquetes de Ejercicios (JSON) e Importación MusicXML**: Carga ejercicios personalizados y practica directamente desde partituras MusicXML.
- **MIDI Looper y SoundFont de Estudio Incluido**: Incluye `cowssitura_studio_piano.sf2` (Studio Piano, Warm Pad y Woodblock) mediante `rustysynth`, totalmente offline.
- **Espectrograma en Vivo y Diario de Práctica**: Retroalimentación visual en tiempo real y guardado atómico de sesiones.
- **Interfaz Bilingüe**: Disponible completamente en inglés y español (`EN` / `ES`).

---

## Descarga

Obtén los instaladores y paquetes más recientes en [GitHub Releases](https://github.com/OmgItsThecow/Cowssitura/releases/latest):

- **Windows**: Instalador NSIS (`.exe`)
- **Linux**: Paquete `.deb` y `AppImage`
- **macOS**: Instalador `.dmg` y paquete `.app`

---

## Estructura del Repositorio

```text
Cowssitura/
├── Cargo.toml                         # Workspace de Rust (dsp-core + audio-engine)
├── assets/soundfonts/
│   └── cowssitura_studio_piano.sf2    # SoundFont offline (Studio Piano, Warm Pad y Woodblock)
├── crates/
│   ├── dsp-core/                      # Núcleo DSP determinista puro + pruebas con señales sintéticas
│   └── audio-engine/                  # E/S cpal full-duplex lock-free, rustysynth SF2, Vocal Mirror, Diario
├── apps/desktop/                      # Interfaz de estudio Tauri v2 + TypeScript/Canvas en modo oscuro (EN/ES)
├── scripts/
│   ├── generate_studio_piano_sf2.py   # Generador reproducible del SoundFont 2.01 offline
│   ├── generate_icons.py              # Generador de íconos de la aplicación
│   └── release-windows-portable.ps1   # Empaquetador portátil ZIP para Windows
└── docs/architecture.md               # Pipeline en tiempo real e invariantes de seguridad
```

---

## Desarrollo

### Ejecutar Pruebas de DSP y Motor de Audio (100 % Offline)
```bash
cargo test --workspace
```

### Compilar el Frontend de Escritorio
```bash
cd apps/desktop
npm install
npm run build
```

### Ejecutar la Aplicación de Escritorio (Tauri v2)
```bash
cd apps/desktop
npm run tauri dev
```

*(En Windows, `stable-x86_64-pc-windows-gnu` compila sin Visual Studio Build Tools; en Linux, instala `libasound2-dev` y las librerías de sistema de WebKitGTK/Tauri.)*

---

## Empaquetado de Versiones

Mantén la versión sincronizada entre `Cargo.toml`, `apps/desktop/package.json` y `apps/desktop/src-tauri/tauri.conf.json`.

### Windows — ZIP portátil (offline)
```powershell
powershell -ExecutionPolicy Bypass -File scripts\release-windows-portable.ps1
```
Salida: `release\Cowssitura-<versión>-windows-x64-portable.zip`.

### Windows — Instalador NSIS
```powershell
cd apps\desktop
npm run release:windows
```
Salida: `apps\desktop\src-tauri\target\release\bundle\nsis\Cowssitura_<versión>_x64-setup.exe`.

### Linux — `.deb` y `AppImage`
```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf libasound2-dev
cd apps/desktop && npm ci && npm run release:linux
```
Salida: `apps/desktop/src-tauri/target/release/bundle/{deb,appimage}/`.

### macOS — `.dmg` y `.app`
```bash
cd apps/desktop && npm ci && npm run release:macos
```
Salida: `apps/desktop/src-tauri/target/release/bundle/{dmg,macos}/`.

### iOS — iPhone y iPad (requiere macOS + Xcode 15+)
Cowssitura está configurado para Tauri v2 iOS (`staticlib`, `app_data_dir` en sandbox, tamaño de búfer seguro para `AVAudioSession`/CoreAudio, CSS táctil con safe-area y permiso de micrófono en `Info.ios.plist`):
```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cd apps/desktop
npm ci
npm run ios:init
# Copia el permiso de micrófono de apps/desktop/src-tauri/Info.ios.plist al Info.plist generado por Xcode si es necesario
npm run ios:dev      # Ejecutar en el simulador de iOS o en un iPhone/iPad conectado
npm run ios:build    # Archivar .ipa firmado mediante Xcode
```

### CI/CD (Lanzamientos Automáticos en GitHub)
Al subir una etiqueta `v*`, `.github/workflows/release.yml` ejecuta `cargo test --workspace`, verifica el target `staticlib` de Rust para iOS y publica los paquetes de Windows, Linux y macOS directamente en un GitHub Release:
```bash
git tag v1.1.1 && git push origin v1.1.1
```

---

## Atajos de Teclado del Estudio

- `1` — Asistente de Calibración de Audio
- `2` — Perfilador de Rango Vocal
- `Espacio` — Reproducir acorde de referencia `I` en el Studio Piano
- `M` — Reproducción instantánea del Espejo Vocal (últimos 4 s, alineado por RTT)
- `R` — Activar/desactivar monitor con Reverb de Confort 100 % wet

---

## Parte de Cow Music Suite

Explora todas las aplicaciones y descargas directas en la [página principal de Cow Music Suite](https://omgitsthecow.github.io).

---

## Licencia

Distribuido bajo la [Licencia MIT](LICENSE).
