//! Latency-compensated "Vocal Mirror" ring-buffer recorder and instant replay mixer.
//!
//! Continuously buffers the singer's raw mic capture alongside the reference
//! piano accompaniment so a 1-key or automatic replay plays back the singer's
//! external voice aligned to the exact sample against the piano.

use std::path::Path;

use crate::error::Result;

/// A latency-compensated recorded vocal phrase paired with its reference accompaniment.
#[derive(Debug, Clone)]
pub struct VocalMirrorTake {
    pub sample_rate: u32,
    /// Singer's mono vocal track, already time-shifted by `calibrated_rtt_samples`.
    pub vocal_mono: Vec<f32>,
    /// Reference piano accompaniment stereo channels aligned 1:1 with `vocal_mono`.
    pub ref_left: Vec<f32>,
    pub ref_right: Vec<f32>,
}

impl VocalMirrorTake {
    pub fn len_samples(&self) -> usize {
        self.vocal_mono.len()
    }

    pub fn duration_secs(&self) -> f32 {
        self.vocal_mono.len() as f32 / self.sample_rate as f32
    }

    /// Export a gently mixed stereo WAV (vocal + softened reference piano) for offline progress review.
    pub fn export_wav(
        &self,
        path: impl AsRef<Path>,
        vocal_gain: f32,
        piano_gain: f32,
    ) -> Result<()> {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: self.sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec)
            .map_err(|e| crate::error::AudioEngineError::Stream(e.to_string()))?;

        let n = self
            .vocal_mono
            .len()
            .min(self.ref_left.len())
            .min(self.ref_right.len());
        for i in 0..n {
            let v = self.vocal_mono[i] * vocal_gain;
            let l = (v + self.ref_left[i] * piano_gain).clamp(-1.0, 1.0);
            let r = (v + self.ref_right[i] * piano_gain).clamp(-1.0, 1.0);
            writer
                .write_sample((l * 32767.0) as i16)
                .map_err(|e| crate::error::AudioEngineError::Stream(e.to_string()))?;
            writer
                .write_sample((r * 32767.0) as i16)
                .map_err(|e| crate::error::AudioEngineError::Stream(e.to_string()))?;
        }
        writer
            .finalize()
            .map_err(|e| crate::error::AudioEngineError::Stream(e.to_string()))?;
        Ok(())
    }
}

/// Pre-allocated circular phrase recorder storing synchronized mic + reference piano streams.
pub struct VocalMirrorRecorder {
    sample_rate: u32,
    capacity: usize,
    mic_ring: Vec<f32>,
    ref_l_ring: Vec<f32>,
    ref_r_ring: Vec<f32>,
    write_pos: usize,
    total_written: u64,
}

impl VocalMirrorRecorder {
    /// Allocate a fixed ring buffer capable of storing `max_seconds` of audio.
    pub fn new(sample_rate: u32, max_seconds: f32) -> Self {
        let capacity = ((sample_rate as f32 * max_seconds).ceil() as usize).max(4096);
        Self {
            sample_rate,
            capacity,
            mic_ring: vec![0.0; capacity],
            ref_l_ring: vec![0.0; capacity],
            ref_r_ring: vec![0.0; capacity],
            write_pos: 0,
            total_written: 0,
        }
    }

    pub fn clear(&mut self) {
        self.mic_ring.fill(0.0);
        self.ref_l_ring.fill(0.0);
        self.ref_r_ring.fill(0.0);
        self.write_pos = 0;
        self.total_written = 0;
    }

    /// Push one synchronized frame of `(mic_mono, ref_piano_left, ref_piano_right)`.
    /// Zero heap allocations.
    #[inline]
    pub fn push_frame(&mut self, mic: f32, ref_l: f32, ref_r: f32) {
        self.mic_ring[self.write_pos] = mic;
        self.ref_l_ring[self.write_pos] = ref_l;
        self.ref_r_ring[self.write_pos] = ref_r;
        self.write_pos += 1;
        if self.write_pos >= self.capacity {
            self.write_pos = 0;
        }
        self.total_written += 1;
    }

    pub fn total_written(&self) -> u64 {
        self.total_written
    }

    /// Extract the most recent `duration_samples` as a latency-compensated `VocalMirrorTake`.
    ///
    /// Because the singer heard the reference piano delayed by the output latency and their
    /// mic arrived delayed by the input latency, the mic sample recorded at `t + rtt_samples`
    /// corresponds to the reference piano sample rendered at `t`.
    pub fn extract_aligned_take(
        &self,
        duration_samples: usize,
        rtt_samples: usize,
    ) -> VocalMirrorTake {
        let available = (self.total_written as usize).min(self.capacity);
        if available <= rtt_samples + 64 {
            return VocalMirrorTake {
                sample_rate: self.sample_rate,
                vocal_mono: Vec::new(),
                ref_left: Vec::new(),
                ref_right: Vec::new(),
            };
        }

        let max_aligned = available - rtt_samples;
        let len = duration_samples.min(max_aligned);

        // Reference window ends `rtt_samples` before `write_pos` so every reference sample `i`
        // has its matching delayed mic sample at `i + rtt_samples`.
        let ref_end = (self.write_pos + self.capacity - (rtt_samples % self.capacity)) % self.capacity;
        let ref_start = (ref_end + self.capacity - (len % self.capacity)) % self.capacity;
        let mic_start = (ref_start + rtt_samples) % self.capacity;

        let mut vocal_mono = Vec::with_capacity(len);
        let mut ref_left = Vec::with_capacity(len);
        let mut ref_right = Vec::with_capacity(len);

        for i in 0..len {
            let r_idx = (ref_start + i) % self.capacity;
            let m_idx = (mic_start + i) % self.capacity;
            vocal_mono.push(self.mic_ring[m_idx]);
            ref_left.push(self.ref_l_ring[r_idx]);
            ref_right.push(self.ref_r_ring[r_idx]);
        }

        // Apply gentle 10 ms click-free cosine fade-in/out on both ends.
        let fade = ((0.010 * self.sample_rate as f32) as usize).min(len / 4);
        for i in 0..fade {
            let g = 0.5 * (1.0 - (std::f32::consts::PI * i as f32 / fade as f32).cos());
            vocal_mono[i] *= g;
            ref_left[i] *= g;
            ref_right[i] *= g;

            let tail = len - 1 - i;
            vocal_mono[tail] *= g;
            ref_left[tail] *= g;
            ref_right[tail] *= g;
        }

        VocalMirrorTake {
            sample_rate: self.sample_rate,
            vocal_mono,
            ref_left,
            ref_right,
        }
    }
}

/// Zero-allocation real-time playback cursor for a `VocalMirrorTake`.
pub struct MirrorPlaybackCursor {
    take: Option<VocalMirrorTake>,
    pos: usize,
    vocal_gain: f32,
    piano_gain: f32,
}

impl MirrorPlaybackCursor {
    pub fn new() -> Self {
        Self {
            take: None,
            pos: 0,
            vocal_gain: 1.0,
            piano_gain: 0.42,
        }
    }

    pub fn start(&mut self, take: VocalMirrorTake, vocal_gain: f32, piano_gain: f32) {
        self.take = Some(take);
        self.pos = 0;
        self.vocal_gain = vocal_gain;
        self.piano_gain = piano_gain;
    }

    pub fn stop(&mut self) {
        self.take = None;
        self.pos = 0;
    }

    pub fn is_playing(&self) -> bool {
        self.take
            .as_ref()
            .map(|t| self.pos < t.len_samples())
            .unwrap_or(false)
    }

    /// Mix the next stereo sample into `(left, right)`. Zero allocations.
    #[inline]
    pub fn next_stereo(&mut self) -> (f32, f32) {
        let Some(ref take) = self.take else {
            return (0.0, 0.0);
        };
        if self.pos >= take.len_samples() {
            self.take = None;
            return (0.0, 0.0);
        }
        let i = self.pos;
        self.pos += 1;
        let v = take.vocal_mono[i] * self.vocal_gain;
        let l = v + take.ref_left[i] * self.piano_gain;
        let r = v + take.ref_right[i] * self.piano_gain;
        (l, r)
    }
}

impl Default for MirrorPlaybackCursor {
    fn default() -> Self {
        Self::new()
    }
}
