//! Latency-compensated "Vocal Mirror" lock-free ring-buffer recorder and instant replay mixer.
//!
//! Continuously buffers the singer's raw mic capture alongside the reference
//! piano accompaniment in an atomic circular buffer so both real-time 1-key replay
//! and non-RT WAV export read latency-aligned audio with zero RT heap allocations.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crate::error::{AudioEngineError, Result};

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
        self.vocal_mono
            .len()
            .min(self.ref_left.len())
            .min(self.ref_right.len())
    }

    pub fn duration_secs(&self) -> f32 {
        self.len_samples() as f32 / self.sample_rate.max(1) as f32
    }

    /// Export a gently mixed stereo WAV (vocal + softened reference piano) for offline progress review.
    /// Writes atomically via a temporary sibling file and `sync_all()`.
    pub fn export_wav(
        &self,
        path: impl AsRef<Path>,
        vocal_gain: f32,
        piano_gain: f32,
    ) -> Result<()> {
        let dest = path.as_ref();
        let vg = if vocal_gain.is_finite() {
            vocal_gain.clamp(0.0, 2.0)
        } else {
            1.0
        };
        let pg = if piano_gain.is_finite() {
            piano_gain.clamp(0.0, 2.0)
        } else {
            0.42
        };

        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: self.sample_rate.max(8_000),
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };

        static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(
            ".{}.{}.{}.tmp",
            dest.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("take.wav"),
            std::process::id(),
            seq
        );
        let tmp_path = dest.with_file_name(tmp_name);

        let write_result = (|| -> Result<()> {
            let file = std::fs::File::create(&tmp_path)?;
            let mut writer = hound::WavWriter::new(std::io::BufWriter::new(file), spec)
                .map_err(|e| AudioEngineError::Wav(e.to_string()))?;

            let n = self.len_samples();
            for i in 0..n {
                let v = sanitize_sample(self.vocal_mono[i]) * vg;
                let l = (v + sanitize_sample(self.ref_left[i]) * pg).clamp(-1.0, 1.0);
                let r = (v + sanitize_sample(self.ref_right[i]) * pg).clamp(-1.0, 1.0);
                writer
                    .write_sample((l * 32767.0) as i16)
                    .map_err(|e| AudioEngineError::Wav(e.to_string()))?;
                writer
                    .write_sample((r * 32767.0) as i16)
                    .map_err(|e| AudioEngineError::Wav(e.to_string()))?;
            }
            writer
                .finalize()
                .map_err(|e| AudioEngineError::Wav(e.to_string()))?;
            let synced = std::fs::OpenOptions::new().write(true).open(&tmp_path)?;
            synced.sync_all()?;
            Ok(())
        })();

        if let Err(e) = write_result {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(e);
        }

        if let Err(e) = std::fs::rename(&tmp_path, dest) {
            #[cfg(target_os = "windows")]
            {
                if dest.exists() {
                    let _ = std::fs::remove_file(dest);
                    if std::fs::rename(&tmp_path, dest).is_ok() {
                        return Ok(());
                    }
                }
            }
            let _ = std::fs::remove_file(&tmp_path);
            return Err(AudioEngineError::Io(e));
        }

        Ok(())
    }
}

/// Pre-allocated lock-free circular phrase recorder storing synchronized mic + reference piano streams.
///
/// Single-writer (RT audio output callback) / multi-reader (RT playback cursor + non-RT WAV exporter)
/// using atomic bit-packed `f32` slots and acquire/release `total_written` publication.
pub struct VocalMirrorRecorder {
    sample_rate: u32,
    capacity: usize,
    mic_ring: Vec<AtomicU32>,
    ref_l_ring: Vec<AtomicU32>,
    ref_r_ring: Vec<AtomicU32>,
    write_pos: AtomicUsize,
    total_written: AtomicU64,
    last_phrase_end: AtomicU64,
    last_phrase_len: AtomicUsize,
    phrase_pending: AtomicBool,
}

impl VocalMirrorRecorder {
    /// Allocate a fixed ring buffer capable of storing `max_seconds` of audio.
    pub fn new(sample_rate: u32, max_seconds: f32) -> Self {
        let sr = sample_rate.max(8_000);
        let secs = if max_seconds.is_finite() {
            max_seconds.clamp(1.0, 180.0)
        } else {
            60.0
        };
        let capacity = ((sr as f32 * secs).ceil() as usize).max(4096);
        let mk = || (0..capacity).map(|_| AtomicU32::new(0)).collect();
        Self {
            sample_rate: sr,
            capacity,
            mic_ring: mk(),
            ref_l_ring: mk(),
            ref_r_ring: mk(),
            write_pos: AtomicUsize::new(0),
            total_written: AtomicU64::new(0),
            last_phrase_end: AtomicU64::new(0),
            last_phrase_len: AtomicUsize::new(0),
            phrase_pending: AtomicBool::new(false),
        }
    }

    pub fn clear(&self) {
        for slot in &self.mic_ring {
            slot.store(0, Ordering::Relaxed);
        }
        for slot in &self.ref_l_ring {
            slot.store(0, Ordering::Relaxed);
        }
        for slot in &self.ref_r_ring {
            slot.store(0, Ordering::Relaxed);
        }
        self.write_pos.store(0, Ordering::Relaxed);
        self.last_phrase_end.store(0, Ordering::Relaxed);
        self.last_phrase_len.store(0, Ordering::Relaxed);
        self.phrase_pending.store(false, Ordering::Relaxed);
        self.total_written.store(0, Ordering::Release);
    }

    /// Push one synchronized frame of `(mic_mono, ref_piano_left, ref_piano_right)`.
    /// Single-writer only (RT audio callback). Zero heap allocations.
    #[inline]
    pub fn push_frame(&self, mic: f32, ref_l: f32, ref_r: f32) {
        let wp = self.write_pos.load(Ordering::Relaxed);
        self.mic_ring[wp].store(sanitize_sample(mic).to_bits(), Ordering::Relaxed);
        self.ref_l_ring[wp].store(sanitize_sample(ref_l).to_bits(), Ordering::Relaxed);
        self.ref_r_ring[wp].store(sanitize_sample(ref_r).to_bits(), Ordering::Relaxed);
        let next_wp = if wp + 1 >= self.capacity { 0 } else { wp + 1 };
        self.write_pos.store(next_wp, Ordering::Relaxed);
        let prev_total = self.total_written.load(Ordering::Relaxed);
        self.total_written.store(prev_total + 1, Ordering::Release);
    }

    pub fn total_written(&self) -> u64 {
        self.total_written.load(Ordering::Acquire)
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn set_phrase_pending(&self, pending: bool) {
        self.phrase_pending.store(pending, Ordering::Release);
    }

    pub fn is_phrase_pending(&self) -> bool {
        self.phrase_pending.load(Ordering::Acquire)
    }

    pub fn set_last_phrase_bookmark(&self, end_written: u64, len_samples: usize) {
        // Store len first, then end with Release so readers seeing non-zero end observe valid len.
        self.last_phrase_len.store(len_samples, Ordering::Relaxed);
        self.last_phrase_end.store(end_written, Ordering::Release);
        self.phrase_pending.store(false, Ordering::Release);
    }

    pub fn clear_last_phrase_bookmark(&self) {
        self.last_phrase_end.store(0, Ordering::Release);
        self.last_phrase_len.store(0, Ordering::Relaxed);
    }

    pub fn last_phrase_bookmark(&self) -> Option<(u64, usize)> {
        let end = self.last_phrase_end.load(Ordering::Acquire);
        let len = self.last_phrase_len.load(Ordering::Relaxed);
        if end > 0 && len >= 64 {
            Some((end, len))
        } else {
            None
        }
    }

    #[inline]
    pub fn read_frame(&self, ref_idx: usize, mic_idx: usize) -> (f32, f32, f32) {
        (
            f32::from_bits(self.mic_ring[mic_idx].load(Ordering::Relaxed)),
            f32::from_bits(self.ref_l_ring[ref_idx].load(Ordering::Relaxed)),
            f32::from_bits(self.ref_r_ring[ref_idx].load(Ordering::Relaxed)),
        )
    }

    /// Resolve `(ref_start_idx, mic_start_idx, len)` for a latency-aligned window
    /// ending at `end_written` (in absolute written frames). Returns `None` if insufficient
    /// valid data remains in the ring buffer.
    pub fn resolve_aligned_window(
        &self,
        end_written: u64,
        duration_samples: usize,
        rtt_samples: usize,
    ) -> Option<(usize, usize, usize)> {
        let (ref_start_abs, mic_start_abs, len) =
            self.resolve_aligned_abs(self.total_written(), end_written, duration_samples, rtt_samples)?;
        let cap = self.capacity as u64;
        Some((
            (ref_start_abs % cap) as usize,
            (mic_start_abs % cap) as usize,
            len,
        ))
    }

    /// Internal absolute-index resolver: returns `(ref_start_abs, mic_start_abs, len)`.
    fn resolve_aligned_abs(
        &self,
        total_written: u64,
        end_written: u64,
        duration_samples: usize,
        rtt_samples: usize,
    ) -> Option<(u64, u64, usize)> {
        let cap = self.capacity as u64;
        let clamped_end = end_written.min(total_written);
        let oldest_valid = total_written.saturating_sub(cap);
        let min_required = oldest_valid
            .saturating_add(rtt_samples as u64)
            .saturating_add(64);
        if clamped_end < min_required {
            return None;
        }
        let max_aligned = (clamped_end - oldest_valid - rtt_samples as u64) as usize;
        let len = duration_samples.min(max_aligned);
        if len < 64 {
            return None;
        }
        let mic_start_abs = clamped_end - len as u64;
        let ref_start_abs = mic_start_abs - rtt_samples as u64;
        Some((ref_start_abs, mic_start_abs, len))
    }

    /// Extract the most recent `duration_samples` as a latency-compensated `VocalMirrorTake`.
    pub fn extract_aligned_take(
        &self,
        duration_samples: usize,
        rtt_samples: usize,
    ) -> VocalMirrorTake {
        self.extract_aligned_take_at(self.total_written(), duration_samples, rtt_samples)
    }

    /// Extract a latency-compensated `VocalMirrorTake` ending at a specific `end_written`
    /// ring-buffer bookmark. Safe to call off the RT thread while the RT writer is active;
    /// validates `total_written` before and after copying to guard against wraparound torn reads.
    pub fn extract_aligned_take_at(
        &self,
        end_written: u64,
        duration_samples: usize,
        rtt_samples: usize,
    ) -> VocalMirrorTake {
        let cap = self.capacity as u64;

        for _attempt in 0..2 {
            let total_before = self.total_written();
            let Some((ref_start_abs, mic_start_abs, len)) =
                self.resolve_aligned_abs(total_before, end_written, duration_samples, rtt_samples)
            else {
                return VocalMirrorTake {
                    sample_rate: self.sample_rate,
                    vocal_mono: Vec::new(),
                    ref_left: Vec::new(),
                    ref_right: Vec::new(),
                };
            };

            let ref_start = (ref_start_abs % cap) as usize;
            let mic_start = (mic_start_abs % cap) as usize;

            let mut vocal_mono = Vec::with_capacity(len);
            let mut ref_left = Vec::with_capacity(len);
            let mut ref_right = Vec::with_capacity(len);

            for i in 0..len {
                let r_idx = (ref_start + i) % self.capacity;
                let m_idx = (mic_start + i) % self.capacity;
                let (m, rl, rr) = self.read_frame(r_idx, m_idx);
                vocal_mono.push(m);
                ref_left.push(rl);
                ref_right.push(rr);
            }

            // Confirm the RT writer has not wrapped around and overwritten our read window.
            let total_after = self.total_written();
            if ref_start_abs < total_after.saturating_sub(cap) {
                continue;
            }

            apply_cosine_fades(&mut vocal_mono, &mut ref_left, &mut ref_right, self.sample_rate);

            return VocalMirrorTake {
                sample_rate: self.sample_rate,
                vocal_mono,
                ref_left,
                ref_right,
            };
        }

        VocalMirrorTake {
            sample_rate: self.sample_rate,
            vocal_mono: Vec::new(),
            ref_left: Vec::new(),
            ref_right: Vec::new(),
        }
    }
}

fn apply_cosine_fades(
    vocal_mono: &mut [f32],
    ref_left: &mut [f32],
    ref_right: &mut [f32],
    sample_rate: u32,
) {
    let len = vocal_mono.len().min(ref_left.len()).min(ref_right.len());
    let fade = ((0.010 * sample_rate as f32) as usize).min(len / 4);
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
}

#[inline]
fn sanitize_sample(x: f32) -> f32 {
    if x.is_finite() {
        x
    } else {
        0.0
    }
}

enum PlaybackSource {
    Idle,
    RingWindow {
        ref_start: usize,
        mic_start: usize,
        ref_start_abs: u64,
        len: usize,
        fade: usize,
        capacity: usize,
    },
    External {
        take: VocalMirrorTake,
        phase: f64,
        step: f64,
        fade_samples: usize,
    },
}

/// Zero-allocation real-time playback cursor for both ring-buffer Vocal Mirror
/// replays and saved `VocalMirrorTake` WAVs.
pub struct MirrorPlaybackCursor {
    source: PlaybackSource,
    output_sample_rate: u32,
    pos: usize,
    vocal_gain: f32,
    piano_gain: f32,
}

impl MirrorPlaybackCursor {
    pub fn new() -> Self {
        Self {
            source: PlaybackSource::Idle,
            output_sample_rate: 48_000,
            pos: 0,
            vocal_gain: 1.0,
            piano_gain: 0.42,
        }
    }

    pub fn set_output_sample_rate(&mut self, sr: u32) {
        self.output_sample_rate = sr.max(8_000);
    }

    /// Extract any currently owned `External` take so the RT thread can hand it to a
    /// non-RT reclamation queue rather than dropping heap memory inside the audio callback.
    pub fn take_external(&mut self) -> Option<VocalMirrorTake> {
        if matches!(self.source, PlaybackSource::External { .. }) {
            let old = std::mem::replace(&mut self.source, PlaybackSource::Idle);
            self.pos = 0;
            if let PlaybackSource::External { take, .. } = old {
                return Some(take);
            }
        }
        None
    }

    /// Start zero-allocation playback directly from `recorder`'s circular buffer.
    pub fn start_ring_window(
        &mut self,
        recorder: &VocalMirrorRecorder,
        end_written: u64,
        duration_samples: usize,
        rtt_samples: usize,
        vocal_gain: f32,
        piano_gain: f32,
    ) -> bool {
        let total = recorder.total_written();
        let Some((ref_start_abs, mic_start_abs, len)) =
            recorder.resolve_aligned_abs(total, end_written, duration_samples, rtt_samples)
        else {
            self.stop();
            return false;
        };
        let cap = recorder.capacity() as u64;
        let fade = ((0.010 * recorder.sample_rate() as f32) as usize).min(len / 4);
        self.source = PlaybackSource::RingWindow {
            ref_start: (ref_start_abs % cap) as usize,
            mic_start: (mic_start_abs % cap) as usize,
            ref_start_abs,
            len,
            fade,
            capacity: recorder.capacity(),
        };
        self.pos = 0;
        self.vocal_gain = if vocal_gain.is_finite() {
            vocal_gain.clamp(0.0, 2.0)
        } else {
            1.0
        };
        self.piano_gain = if piano_gain.is_finite() {
            piano_gain.clamp(0.0, 2.0)
        } else {
            0.42
        };
        true
    }

    pub fn start(&mut self, take: VocalMirrorTake, vocal_gain: f32, piano_gain: f32) {
        let len = take.len_samples();
        let in_sr = take.sample_rate.max(8_000);
        let step = in_sr as f64 / self.output_sample_rate.max(8_000) as f64;
        let fade_samples = ((0.005 * in_sr as f32) as usize).min(len / 4);
        self.source = PlaybackSource::External {
            take,
            phase: 0.0,
            step,
            fade_samples,
        };
        self.pos = 0;
        self.vocal_gain = if vocal_gain.is_finite() {
            vocal_gain.clamp(0.0, 2.0)
        } else {
            1.0
        };
        self.piano_gain = if piano_gain.is_finite() {
            piano_gain.clamp(0.0, 2.0)
        } else {
            0.42
        };
    }

    pub fn stop(&mut self) {
        self.source = PlaybackSource::Idle;
        self.pos = 0;
    }

    pub fn is_playing(&self) -> bool {
        match &self.source {
            PlaybackSource::Idle => false,
            PlaybackSource::RingWindow { len, .. } => self.pos < *len,
            PlaybackSource::External { take, phase, .. } => (*phase as usize) < take.len_samples(),
        }
    }

    /// Mix the next stereo sample into `(left, right)`. Zero heap allocations.
    #[inline]
    pub fn next_stereo(&mut self, recorder: &VocalMirrorRecorder) -> (f32, f32) {
        match &mut self.source {
            PlaybackSource::Idle => (0.0, 0.0),
            PlaybackSource::RingWindow {
                ref_start,
                mic_start,
                ref_start_abs,
                len,
                fade,
                capacity,
            } => {
                if self.pos >= *len {
                    return (0.0, 0.0);
                }
                let i = self.pos;
                // Guard against live ring writes overtaking the read position mid-playback.
                let oldest_valid = recorder.total_written().saturating_sub(*capacity as u64);
                if *ref_start_abs + (i as u64) < oldest_valid {
                    self.pos = *len;
                    return (0.0, 0.0);
                }
                self.pos += 1;
                let r_idx = (*ref_start + i) % *capacity;
                let m_idx = (*mic_start + i) % *capacity;
                let (mic, rl, rr) = recorder.read_frame(r_idx, m_idx);

                let fade_gain = if *fade > 0 && i < *fade {
                    0.5 * (1.0 - (std::f32::consts::PI * i as f32 / *fade as f32).cos())
                } else if *fade > 0 && i >= *len - *fade {
                    let k = *len - 1 - i;
                    0.5 * (1.0 - (std::f32::consts::PI * k as f32 / *fade as f32).cos())
                } else {
                    1.0
                };

                let v = mic * self.vocal_gain * fade_gain;
                let pg = self.piano_gain * fade_gain;
                (v + rl * pg, v + rr * pg)
            }
            PlaybackSource::External {
                take,
                phase,
                step,
                fade_samples,
            } => {
                let len = take.len_samples();
                let idx = *phase as usize;
                if idx >= len || len == 0 {
                    return (0.0, 0.0);
                }
                let frac = (*phase - idx as f64) as f32;
                let next_idx = (idx + 1).min(len - 1);
                *phase += *step;

                let sample_at = |buf: &[f32]| -> f32 {
                    let a = sanitize_sample(buf.get(idx).copied().unwrap_or(0.0));
                    let b = sanitize_sample(buf.get(next_idx).copied().unwrap_or(a));
                    a + (b - a) * frac
                };

                let fade_gain = if *fade_samples > 0 && idx < *fade_samples {
                    0.5 * (1.0 - (std::f32::consts::PI * idx as f32 / *fade_samples as f32).cos())
                } else if *fade_samples > 0 && idx >= len - *fade_samples {
                    let k = len - 1 - idx;
                    0.5 * (1.0 - (std::f32::consts::PI * k as f32 / *fade_samples as f32).cos())
                } else {
                    1.0
                };

                let v = sample_at(&take.vocal_mono) * self.vocal_gain * fade_gain;
                let pg = self.piano_gain * fade_gain;
                (
                    v + sample_at(&take.ref_left) * pg,
                    v + sample_at(&take.ref_right) * pg,
                )
            }
        }
    }
}

impl Default for MirrorPlaybackCursor {
    fn default() -> Self {
        Self::new()
    }
}
