//! Zero-allocation real-time harmonic Drone & Tanpura synthesizer.
//!
//! Provides a warm Just-Intonation root/fifth drone, a 4-string *Pa–Sa–Sa–Sa*
//! Tanpura cycle with subtle jawari shimmer, or a pure octave root drone for
//! free-interval and scale-degree ear training.

use std::f64::consts::TAU;

use serde::{Deserialize, Serialize};

use crate::midi_to_hz;

/// Harmonic voicing mode for the studio drone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DroneVoicing {
    WarmFifth,
    Tanpura,
    OctaveRoot,
}

/// Configuration for the real-time studio drone.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct DroneConfig {
    pub enabled: bool,
    pub root_midi: i32,
    pub voicing: DroneVoicing,
    pub gain: f32,
}

impl Default for DroneConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            root_midi: 48, // C3
            voicing: DroneVoicing::WarmFifth,
            gain: 0.45,
        }
    }
}

/// Zero-allocation stereo drone / Tanpura synthesizer.
pub struct DroneSynth {
    sample_rate: f32,
    config: DroneConfig,
    root_hz: f64,
    ramp_step: f32,
    tanpura_decay: f32,
    tanpura_attack_step: f32,
    lp_alpha: f32,
    env: f32,
    smoothed_gain: f32,
    phases: [f64; 4],
    lfo_phase: f64,
    tanpura_timer: f32,
    tanpura_step: usize,
    tanpura_envs: [f32; 4],
    tanpura_attacking: [bool; 4],
    lp_l: f32,
    lp_r: f32,
}

impl DroneSynth {
    pub fn new(sample_rate: f32) -> Self {
        let sr = if sample_rate.is_finite() && sample_rate >= 8_000.0 {
            sample_rate.min(384_000.0)
        } else {
            48_000.0
        };
        let cfg = DroneConfig::default();
        let dt = 1.0 / sr;
        let mut s = Self {
            sample_rate: sr,
            config: cfg,
            root_hz: midi_to_hz(cfg.root_midi as f32) as f64,
            ramp_step: 1.0 / (0.15 * sr),
            tanpura_decay: (-dt / 2.2).exp(),
            tanpura_attack_step: 1.0 / (0.020 * sr), // 20 ms click-free pluck attack
            lp_alpha: 0.15,
            env: 0.0,
            smoothed_gain: cfg.gain,
            phases: [0.0; 4],
            lfo_phase: 0.0,
            tanpura_timer: 0.0,
            tanpura_step: 0,
            tanpura_envs: [1.0, 0.7, 0.5, 0.35],
            tanpura_attacking: [false; 4],
            lp_l: 0.0,
            lp_r: 0.0,
        };
        s.update_cached_params();
        s
    }

    fn update_cached_params(&mut self) {
        self.root_hz = midi_to_hz(self.config.root_midi as f32) as f64;
        let cutoff_hz = match self.config.voicing {
            DroneVoicing::OctaveRoot => 1300.0_f32,
            DroneVoicing::WarmFifth => 1350.0_f32,
            DroneVoicing::Tanpura => 2600.0_f32,
        };
        self.lp_alpha = (1.0 - (-(TAU as f32) * cutoff_hz / self.sample_rate).exp()).clamp(0.005, 0.99);
    }

    pub fn set_config(&mut self, mut cfg: DroneConfig) {
        cfg.root_midi = cfg.root_midi.clamp(36, 72);
        cfg.gain = if cfg.gain.is_finite() {
            cfg.gain.clamp(0.0, 1.0)
        } else {
            self.config.gain
        };
        self.config = cfg;
        self.update_cached_params();
    }

    pub fn config(&self) -> DroneConfig {
        self.config
    }

    pub fn is_active(&self) -> bool {
        self.config.enabled || self.env > 1.0e-4
    }

    /// Render the next stereo sample `(left, right)`. Zero heap allocations.
    #[inline]
    pub fn next_stereo(&mut self) -> (f32, f32) {
        if self.config.enabled {
            self.env = (self.env + self.ramp_step).min(1.0);
        } else {
            self.env = (self.env - self.ramp_step).max(0.0);
        }

        // Smooth gain changes to avoid zipper noise or step clicks.
        self.smoothed_gain += 0.005 * (self.config.gain - self.smoothed_gain);

        if self.env <= 1.0e-5 {
            return (0.0, 0.0);
        }

        let sr = self.sample_rate as f64;
        let root_hz = self.root_hz;

        self.lfo_phase = (self.lfo_phase + TAU * 0.25 / sr) % TAU;
        let shimmer = (self.lfo_phase.sin() * 0.06) as f32;

        let (raw_l, raw_r) = match self.config.voicing {
            DroneVoicing::OctaveRoot => {
                let freqs = [root_hz, root_hz * 0.5, root_hz * 2.0, root_hz * 1.0015];
                for i in 0..4 {
                    self.phases[i] = (self.phases[i] + TAU * freqs[i] / sr) % TAU;
                }
                let s0 = (self.phases[0].sin() * 0.48 + (2.0 * self.phases[0]).sin() * 0.14) as f32;
                let s1 = (self.phases[1].sin() * 0.36) as f32;
                let s2 = (self.phases[2].sin() * 0.14) as f32;
                let s3 = (self.phases[3].sin() * 0.22) as f32;
                (s0 + s1 + s2 + s3 * (0.5 + shimmer), s0 + s1 + s2 + s3 * (0.5 - shimmer))
            }
            DroneVoicing::WarmFifth => {
                // Just-Intonation 3:2 fifth (zero beating) + subtle stereo detuned chorus
                let freqs = [root_hz, root_hz * 0.5, root_hz * 1.5, root_hz * 1.5012];
                for i in 0..4 {
                    self.phases[i] = (self.phases[i] + TAU * freqs[i] / sr) % TAU;
                }
                let root = (self.phases[0].sin() * 0.42 + (2.0 * self.phases[0]).sin() * 0.10) as f32;
                let sub = (self.phases[1].sin() * 0.32) as f32;
                let fifth_l = (self.phases[2].sin() * 0.30 + (2.0 * self.phases[2]).sin() * 0.06) as f32;
                let fifth_r = (self.phases[3].sin() * 0.30 + (2.0 * self.phases[3]).sin() * 0.06) as f32;
                (
                    root + sub + fifth_l * (0.75 + shimmer) + fifth_r * 0.25,
                    root + sub + fifth_r * (0.75 - shimmer) + fifth_l * 0.25,
                )
            }
            DroneVoicing::Tanpura => {
                // 4-string Pa–Sa'–Sa'–Sa cycle triggered every ~1.05 s with click-free attack ramp
                let dt = 1.0 / self.sample_rate;
                self.tanpura_timer += dt;
                if self.tanpura_timer >= 1.05 {
                    self.tanpura_timer -= 1.05;
                    self.tanpura_step = (self.tanpura_step + 1) % 4;
                    self.tanpura_attacking[self.tanpura_step] = true;
                }
                for i in 0..4 {
                    if self.tanpura_attacking[i] {
                        self.tanpura_envs[i] = (self.tanpura_envs[i] + self.tanpura_attack_step).min(1.0);
                        if self.tanpura_envs[i] >= 1.0 {
                            self.tanpura_attacking[i] = false;
                        }
                    } else {
                        self.tanpura_envs[i] = (self.tanpura_envs[i] * self.tanpura_decay).max(0.18);
                    }
                }

                let freqs = [
                    root_hz * 1.5,   // Pa
                    root_hz * 2.0,   // Sa'
                    root_hz * 2.002, // Sa' jawari detune
                    root_hz,         // Low Sa
                ];
                let mut l_acc = 0.0_f32;
                let mut r_acc = 0.0_f32;
                let pans = [(0.7_f32, 0.3_f32), (0.4, 0.6), (0.6, 0.4), (0.5, 0.5)];
                for i in 0..4 {
                    self.phases[i] = (self.phases[i] + TAU * freqs[i] / sr) % TAU;
                    let p = self.phases[i];
                    // Rich jawari overtone series
                    let tone = (p.sin()
                        + 0.45 * (2.0 * p).sin()
                        + 0.28 * (3.0 * p).sin()
                        + 0.16 * (4.0 * p).sin()
                        + 0.10 * (5.0 * p).sin()) as f32
                        * 0.22
                        * self.tanpura_envs[i];
                    l_acc += tone * pans[i].0;
                    r_acc += tone * pans[i].1;
                }
                (l_acc, r_acc)
            }
        };

        // 1-pole warm studio lowpass with precomputed exact exponential alpha
        self.lp_l += self.lp_alpha * (raw_l - self.lp_l);
        self.lp_r += self.lp_alpha * (raw_r - self.lp_r);
        if self.lp_l.abs() < 1.0e-18 {
            self.lp_l = 0.0;
        }
        if self.lp_r.abs() < 1.0e-18 {
            self.lp_r = 0.0;
        }

        let master = self.env * self.smoothed_gain * 0.26;
        (self.lp_l * master, self.lp_r * master)
    }
}
