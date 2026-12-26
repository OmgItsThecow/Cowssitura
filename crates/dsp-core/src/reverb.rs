//! Lightweight 100%-wet studio comfort reverb for safe vocal monitoring.
//!
//! When hardware round-trip latency is >= 12 ms, dry mic pass-through causes
//! distracting comb-filtering in the singer's headphones. Instead, dry monitor is
//! locked OFF and this zero-allocation Schroeder/Freeverb-style 100%-wet reverb
//! lets the 20–35 ms round-trip latency act as a natural studio room pre-delay.

use serde::{Deserialize, Serialize};

/// Tunable parameters for the comfort reverb.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ComfortReverbParams {
    /// Decay/room size in `[0.0, 1.0]` (default `0.68` -> natural vocal booth/small hall).
    pub room_size: f32,
    /// High-frequency damping in `[0.0, 1.0]` (default `0.45` -> warm vocal tail).
    pub damping: f32,
    /// Output wet gain in `[0.0, 1.0]` (default `0.35`).
    pub wet_gain: f32,
    /// Stereo width in `[0.0, 1.0]` (default `0.85`).
    pub width: f32,
}

impl Default for ComfortReverbParams {
    fn default() -> Self {
        Self {
            room_size: 0.68,
            damping: 0.45,
            wet_gain: 0.35,
            width: 0.85,
        }
    }
}

struct CombFilter {
    buf: Vec<f32>,
    idx: usize,
    filter_store: f32,
}

impl CombFilter {
    fn new(delay_samples: usize) -> Self {
        Self {
            buf: vec![0.0; delay_samples.max(1)],
            idx: 0,
            filter_store: 0.0,
        }
    }

    fn clear(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
        self.filter_store = 0.0;
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damp1: f32, damp2: f32) -> f32 {
        let output = self.buf[self.idx];
        // Prevent subnormal floats on quiet tails.
        let output = if output.abs() < 1.0e-18 { 0.0 } else { output };
        self.filter_store = output * damp2 + self.filter_store * damp1;
        if self.filter_store.abs() < 1.0e-18 {
            self.filter_store = 0.0;
        }
        self.buf[self.idx] = input + self.filter_store * feedback;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        output
    }
}

struct AllpassFilter {
    buf: Vec<f32>,
    idx: usize,
}

impl AllpassFilter {
    fn new(delay_samples: usize) -> Self {
        Self {
            buf: vec![0.0; delay_samples.max(1)],
            idx: 0,
        }
    }

    fn clear(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let buf_out = self.buf[self.idx];
        let buf_out = if buf_out.abs() < 1.0e-18 { 0.0 } else { buf_out };
        let output = -input + buf_out;
        self.buf[self.idx] = input + buf_out * 0.5;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        output
    }
}

/// Zero-allocation (after construction) stereo 100%-wet comfort reverb.
pub struct ComfortReverb {
    combs_l: [CombFilter; 8],
    combs_r: [CombFilter; 8],
    allpasses_l: [AllpassFilter; 4],
    allpasses_r: [AllpassFilter; 4],
    /// One-pole high-pass (~150 Hz) to keep low vocal proximity mud out of the tail.
    hp_alpha: f32,
    hp_prev_in: f32,
    hp_prev_out: f32,
    params: ComfortReverbParams,
}

impl ComfortReverb {
    /// Standard Freeverb tunings at 44.1 kHz scaled cleanly to `sample_rate`.
    pub fn new(sample_rate: f32, params: ComfortReverbParams) -> Self {
        const COMB_TUNING_44100: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
        const ALLPASS_TUNING_44100: [usize; 4] = [556, 441, 341, 225];
        const STEREO_SPREAD_44100: usize = 23;

        let sample_rate = if sample_rate.is_finite() && sample_rate >= 8_000.0 {
            sample_rate.min(384_000.0)
        } else {
            48_000.0
        };
        let params = sanitize_params(params);
        let scale = sample_rate / 44_100.0;
        let scaled = |n: usize| ((n as f32 * scale).round() as usize).max(1);
        let spread = scaled(STEREO_SPREAD_44100);

        let combs_l = COMB_TUNING_44100.map(|n| CombFilter::new(scaled(n)));
        let combs_r = COMB_TUNING_44100.map(|n| CombFilter::new(scaled(n) + spread));
        let allpasses_l = ALLPASS_TUNING_44100.map(|n| AllpassFilter::new(scaled(n)));
        let allpasses_r = ALLPASS_TUNING_44100.map(|n| AllpassFilter::new(scaled(n) + spread));

        // 150 Hz one-pole HPF coefficient.
        let rc = 1.0 / (2.0 * std::f32::consts::PI * 150.0);
        let dt = 1.0 / sample_rate;
        let hp_alpha = rc / (rc + dt);

        Self {
            combs_l,
            combs_r,
            allpasses_l,
            allpasses_r,
            hp_alpha,
            hp_prev_in: 0.0,
            hp_prev_out: 0.0,
            params,
        }
    }

    pub fn set_params(&mut self, params: ComfortReverbParams) {
        self.params = sanitize_params(params);
    }

    pub fn clear(&mut self) {
        for c in &mut self.combs_l {
            c.clear();
        }
        for c in &mut self.combs_r {
            c.clear();
        }
        for a in &mut self.allpasses_l {
            a.clear();
        }
        for a in &mut self.allpasses_r {
            a.clear();
        }
        self.hp_prev_in = 0.0;
        self.hp_prev_out = 0.0;
    }

    /// Process a single mono microphone sample into a 100%-wet stereo `(left, right)` pair.
    /// Zero heap allocations; safe to call inside the real-time audio callback.
    #[inline]
    pub fn process_mono_to_stereo(&mut self, mono_in: f32) -> (f32, f32) {
        let mono_in = if mono_in.is_finite() { mono_in } else { 0.0 };
        // High-pass filter input to remove low-end rumble from the reverb tank.
        let mut hp_out = self.hp_alpha * (self.hp_prev_out + mono_in - self.hp_prev_in);
        if hp_out.abs() < 1.0e-18 {
            hp_out = 0.0;
        }
        self.hp_prev_in = mono_in;
        self.hp_prev_out = hp_out;

        let input = hp_out * 0.015;
        let feedback = 0.70 + self.params.room_size.clamp(0.0, 1.0) * 0.28;
        let damp1 = self.params.damping.clamp(0.0, 1.0) * 0.45;
        let damp2 = 1.0 - damp1;

        let mut out_l = 0.0_f32;
        let mut out_r = 0.0_f32;
        for i in 0..8 {
            out_l += self.combs_l[i].process(input, feedback, damp1, damp2);
            out_r += self.combs_r[i].process(input, feedback, damp1, damp2);
        }

        for i in 0..4 {
            out_l = self.allpasses_l[i].process(out_l);
            out_r = self.allpasses_r[i].process(out_r);
        }

        let wet1 = self.params.wet_gain * (0.5 * self.params.width + 0.5);
        let wet2 = self.params.wet_gain * (0.5 - 0.5 * self.params.width);

        (out_l * wet1 + out_r * wet2, out_r * wet1 + out_l * wet2)
    }
}

fn sanitize_params(p: ComfortReverbParams) -> ComfortReverbParams {
    let d = ComfortReverbParams::default();
    let finite_clamp = |v: f32, default: f32, lo: f32, hi: f32| {
        if v.is_finite() {
            v.clamp(lo, hi)
        } else {
            default
        }
    };
    ComfortReverbParams {
        room_size: finite_clamp(p.room_size, d.room_size, 0.0, 1.0),
        damping: finite_clamp(p.damping, d.damping, 0.0, 1.0),
        width: finite_clamp(p.width, d.width, 0.0, 1.0),
        wet_gain: finite_clamp(p.wet_gain, d.wet_gain, 0.0, 1.0),
    }
}
