# Cowssitura Architecture (Phase 1)

Cowssitura is an offline-first, cross-platform (Windows & Linux) desktop vocal pedagogy and ear-training studio built on a strict real-time DSP core (`dsp-core`), a lock-free full-duplex audio engine (`audio-engine`), and a dark-mode Tauri v2 desktop interface (`apps/desktop`).

## Real-Time Audio & DSP Pipeline

```text
[Mic Input @ 48 kHz, 128–256 frames]
   │
   ├──(rtrb SPSC mic_to_dsp)──────► [DSP Worker Thread]
   │                                   ├─ 2048-sample sliding ring, 256-sample hop (5.33 ms)
   │                                   ├─ McLeod Pitch Method (FFT NSDF + parabolic peak interp, 65–1200 Hz)
   │                                   ├─ Clarity gating (> 0.85) + short-term RMS
   │                                   ├─ Vibrato-aware pitch center (~200 ms MA vs 4.5–7.5 Hz oscillation)
   │                                   ├─ Vowel onset detection + 80–120 ms onset grace & scoop tracking
   │                                   ├─ Volume-vs-pitch coupling (+dB/semitone yelling reflex detector)
   │                                   ├─ Calibration analyzer (noise floor, speaker bleed, chirp RTT latency)
   │                                   └─ Vocal Range Profiler (speaking pitch, low/high, passaggio zone)
   │                                         │
   │                                         └──► [60–120 fps Telemetry Snapshot to UI]
   │
   ├──(rtrb SPSC mic_to_mirror)───► [Vocal Mirror Recorder] (sample-clock aligned by calibrated RTT offset)
   │
   └──(Safe Monitor Path)─────────► Dry pass-through ONLY if calibrated RTT < 12 ms
                                    Otherwise: dry muted + toggleable 100%-wet comfort reverb
                                         │
[Sample-Accurate MIDI + .sf2 Synth] ─────┴──► [Soft Limiter / Master Mix] ──► [Audio Output]
```

## Real-Time Safety Invariants

1. **Zero heap allocations** inside the audio callback (`callback.rs`). All buffers, synth render slabs, reverb delay lines, and ring buffers are pre-allocated at engine startup.
2. **Zero mutexes or blocking syscalls** inside the audio callback. Control messages (`EngineCommand`) cross into the callback via an `rtrb` SPSC ring buffer; audio frames and clock counters flow out via `rtrb` SPSC ring buffers and atomics.
3. **Deterministic DSP core**: `crates/dsp-core` has zero OS audio or UI dependencies so every pitch, vibrato, onset, dynamics, reverb, calibration, and profiler algorithm is unit-tested against synthetic signals offline.
4. **Pro-audio guardrails**:
   - Requests raw/unprocessed mic capture where supported (WASAPI raw mode on Windows; unprocessed ALSA/PipeWire capture on Linux).
   - Ambient noise floor gate, speaker bleed check, and round-trip latency calibration via swept-sine/chirp cross-correlation.
   - Safe monitoring: dry software pass-through is hard-locked OFF when round-trip latency >= 12 ms; a lightweight Schroeder/Freeverb 100%-wet comfort reverb uses natural latency as acoustic pre-delay.
