export type AppMode = "setup" | "studio" | "looper" | "journal";
export type ExperienceMode = "beginner" | "studio";
export type GuidedStepId = "audio-check" | "range-check" | "warmup" | "exercise" | "summary";
export type StepStatus = "pending" | "completed" | "skipped" | "stale";
export type CanvasRenderMode = "beginner" | "studio";
export type GuidedRangePresetId = "low" | "medium" | "high";
export type MonitoringMode = "Off" | "ComfortReverbOnly" | "DryAndReverb";
export type ProfilerStage = "Idle" | "Speaking" | "LowRange" | "HighRange";
export type LessonStage = "Idle" | "Contextualize" | "AudiateBreathe" | "Sing" | "Review";
export type DroneVoicing = "WarmFifth" | "Tanpura" | "OctaveRoot";

export const GUIDED_STEP_ORDER: readonly GuidedStepId[] = [
  "audio-check",
  "range-check",
  "warmup",
  "exercise",
  "summary",
] as const;

export const GUIDED_EXERCISE_ROTATION = [
  "voc-sustained-mah",
  "ear-chord-tones",
  "voc-54321-nay",
  "voc-13531-mum",
] as const;

export type GuidedExerciseId = (typeof GUIDED_EXERCISE_ROTATION)[number];

export function isGuidedStepId(v: unknown): v is GuidedStepId {
  return (
    v === "audio-check" ||
    v === "range-check" ||
    v === "warmup" ||
    v === "exercise" ||
    v === "summary"
  );
}

export function isStepStatus(v: unknown): v is StepStatus {
  return v === "pending" || v === "completed" || v === "skipped" || v === "stale";
}

export function isGuidedRangePresetId(v: unknown): v is GuidedRangePresetId {
  return v === "low" || v === "medium" || v === "high";
}

export interface GuidedDetectedRange {
  lowMidi: number;
  highMidi: number;
  centerMidi: number;
  isFallback: boolean;
  presetId?: GuidedRangePresetId;
}

export interface GuidedProgress {
  version: 1;
  currentStep: GuidedStepId;
  steps: Record<GuidedStepId, StepStatus>;
  calibratedRttMs: number | null;
  lastInputDeviceLabel: string | null;
  lastDefaultInputDeviceLabel?: string | null;
  detectedRange: GuidedDetectedRange | null;
  completedSessionsCount: number;
  lastSessionDateIso: string | null;
  sessionDatesIso: string[];
  lastActiveDateIso?: string | null;
}

export function isMonitoringMode(v: string | null): v is MonitoringMode {
  return v === "Off" || v === "ComfortReverbOnly" || v === "DryAndReverb";
}

export function isDroneVoicing(v: string | null): v is DroneVoicing {
  return v === "WarmFifth" || v === "Tanpura" || v === "OctaveRoot";
}

export interface AudioDeviceInfo {
  name: string;
  is_default: boolean;
  is_input: boolean;
  default_sample_rate: number;
  channels: number;
}

export interface AudioDeviceList {
  inputs: AudioDeviceInfo[];
  outputs: AudioDeviceInfo[];
}

export interface CalibrationProfile {
  input_device_name: string | null;
  output_device_name: string | null;
  sample_rate: number;
  noise_gate_dbfs: number;
  bleed_detected: boolean;
  rtt_samples: number;
  rtt_ms: number;
  dry_monitor_allowed: boolean;
  comfort_reverb_enabled: boolean;
}

export interface NoiseFloorCalibration {
  median_dbfs: number;
  p95_dbfs: number;
  recommended_gate_dbfs: number;
}

export interface BleedCheckResult {
  baseline_dbfs: number;
  active_playback_dbfs: number;
  bleed_delta_db: number;
  bleed_detected: boolean;
}

export interface LatencyCalibration {
  rtt_samples: number;
  rtt_ms: number;
  confidence: number;
  dry_monitor_allowed: boolean;
  locked: boolean;
}

export interface VocalProfile {
  speaking_midi: number;
  comfortable_low_midi: number;
  comfortable_high_midi: number;
  passaggio_low_midi: number;
  passaggio_high_midi: number;
  archetype: string;
}

export interface TelemetrySnapshot {
  sample_clock: number;
  frequency_hz: number | null;
  raw_midi: number | null;
  center_midi: number | null;
  note_name: string;
  cents_from_nearest: number;
  clarity: number;
  rms_dbfs: number;
  is_voiced: boolean;
  in_grace_window: boolean;
  is_vibrato_active: boolean;
  vibrato_rate_hz: number;
  vibrato_extent_cents: number;
  last_scoop_cents: number | null;
  db_per_semitone: number;
  yelling_reflex_flagged: boolean;
  profiler_stage: ProfilerStage;
  profiler_speaking_samples: number;
  profiler_low_samples: number;
  profiler_high_samples: number;
  noise_floor_result: NoiseFloorCalibration | null;
  bleed_result: BleedCheckResult | null;
  latency_result: LatencyCalibration | null;
  vocal_profile: VocalProfile | null;
  monitoring_mode: MonitoringMode;
  stream_error: string | null;
  drone_active: boolean;
  drone_root_midi: number;
}

export interface TargetSegment {
  start_beat: number;
  duration_beats: number;
  start_semitone: number;
  end_semitone: number;
  label: string;
}

export interface ExerciseSpec {
  id: string;
  title: string;
  category: "SovtGlide" | "HarmonicEar" | "CallAndResponse" | "ChromaticVocalise";
  phonetic_prompt: string;
  coaching_tip: string;
  default_bpm: number;
  context_beats: number;
  default_breath_beats: number;
  sing_beats: number;
  corridor_cents: number;
  guide_melody_default: boolean;
  blind_mode_default: boolean;
  segments: TargetSegment[];
}

export interface ChromaticStep {
  step_index: number;
  root_midi: number;
  key_name: string;
  touches_passaggio: boolean;
  use_v7_modulation: boolean;
}

export interface PhrasePoint {
  beat: number;
  raw_midi: number | null;
  center_midi: number | null;
  clarity: number;
  rms_dbfs: number;
  in_grace_window: boolean;
  is_vibrato_active: boolean;
  vibrato_rate_hz: number;
  vibrato_extent_cents: number;
}

export interface PhraseFeedback {
  corridor_percent: number;
  mean_abs_cents: number;
  smoothness_percent: number;
  healthy_vibrato_detected: boolean;
  avg_vibrato_rate_hz: number;
  avg_vibrato_extent_cents: number;
  volume_push_flagged: boolean;
  evaluated_frames: number;
  headline: string;
  details: string[];
}

export interface LessonStateSnapshot {
  stage: LessonStage;
  exercise_id: string | null;
  root_midi: number;
  bpm: number;
  context_beats: number;
  breath_beats: number;
  sing_beats: number;
  elapsed_beats: number;
  sing_beat: number;
  breath_beat_num: number;
  trace: PhrasePoint[];
  feedback: PhraseFeedback | null;
}

export interface InspectorSnapshot {
  lpc_active: boolean;
  lpc_status: string;
  f1_hz: number | null;
  f2_hz: number | null;
  nearest_vowel: string | null;
  relative_hnr_db: number;
  vibrato_rate_hz: number;
  vibrato_extent_cents: number;
  cent_histogram: number[];
  mean_bias_cents: number;
  last_onset_timing_ms: number | null;
  mean_onset_timing_ms: number;
  onset_count: number;
  spectrum_bins: number[];
}

export interface ExercisePack {
  schema_version: number;
  id: string;
  name: string;
  author: string;
  description: string;
  exercises: ExerciseSpec[];
}

export interface MelodyPhrase {
  id: string;
  title: string;
  default_bpm: number;
  beats_per_bar: number;
  total_bars: number;
  root_midi: number;
  notes: { start_beat: number; duration_beats: number; midi_note: number }[];
}

export interface JournalEntry {
  id: string;
  timestamp_unix: number;
  exercise_id: string;
  exercise_title: string;
  key_name: string;
  bpm: number;
  corridor_percent: number;
  smoothness_percent: number;
  mean_abs_cents: number;
  vibrato_rate_hz: number;
  vibrato_extent_cents: number;
  notes: string;
  wav_filename: string | null;
  duration_secs: number;
}
