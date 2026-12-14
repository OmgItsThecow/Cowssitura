import { invoke } from "@tauri-apps/api/core";
import {
  detectInitialLang,
  LANG_STORAGE_KEY,
  localizeArchetype,
  localizeExercise,
  tr,
  type Lang,
} from "./i18n";
import "./styles.css";

interface AudioDeviceInfo {
  name: string;
  is_default: boolean;
  is_input: boolean;
  default_sample_rate: number;
  channels: number;
}

interface AudioDeviceList {
  inputs: AudioDeviceInfo[];
  outputs: AudioDeviceInfo[];
}

interface CalibrationProfile {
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

interface NoiseFloorCalibration {
  median_dbfs: number;
  p95_dbfs: number;
  recommended_gate_dbfs: number;
}

interface BleedCheckResult {
  baseline_dbfs: number;
  active_playback_dbfs: number;
  bleed_delta_db: number;
  bleed_detected: boolean;
}

interface LatencyCalibration {
  rtt_samples: number;
  rtt_ms: number;
  confidence: number;
  dry_monitor_allowed: boolean;
  locked: boolean;
}

interface VocalProfile {
  speaking_midi: number;
  comfortable_low_midi: number;
  comfortable_high_midi: number;
  passaggio_low_midi: number;
  passaggio_high_midi: number;
  archetype: string;
}

interface TelemetrySnapshot {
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
  profiler_stage: "Idle" | "Speaking" | "LowRange" | "HighRange";
  profiler_speaking_samples: number;
  profiler_low_samples: number;
  profiler_high_samples: number;
  noise_floor_result: NoiseFloorCalibration | null;
  bleed_result: BleedCheckResult | null;
  latency_result: LatencyCalibration | null;
  vocal_profile: VocalProfile | null;
  monitoring_mode: "Off" | "ComfortReverbOnly" | "DryAndReverb";
  stream_error: string | null;
  drone_active: boolean;
  drone_root_midi: number;
}

interface TargetSegment {
  start_beat: number;
  duration_beats: number;
  start_semitone: number;
  end_semitone: number;
  label: string;
}

interface ExerciseSpec {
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

interface ChromaticStep {
  step_index: number;
  root_midi: number;
  key_name: string;
  touches_passaggio: boolean;
  use_v7_modulation: boolean;
}

interface PhrasePoint {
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

interface PhraseFeedback {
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

interface LessonStateSnapshot {
  stage: "Idle" | "Contextualize" | "AudiateBreathe" | "Sing" | "Review";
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

interface InspectorSnapshot {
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

interface ExercisePack {
  schema_version: number;
  id: string;
  name: string;
  author: string;
  description: string;
  exercises: ExerciseSpec[];
}

interface MelodyPhrase {
  id: string;
  title: string;
  default_bpm: number;
  beats_per_bar: number;
  total_bars: number;
  root_midi: number;
  notes: { start_beat: number; duration_beats: number; midi_note: number }[];
}

interface JournalEntry {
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

const STEP_META = [
  { groupKey: "step.group.soundcheck", labelKey: "step.0", optional: false },
  { groupKey: "step.group.soundcheck", labelKey: "step.1", optional: true },
  { groupKey: "step.group.soundcheck", labelKey: "step.2", optional: true },
  { groupKey: "step.group.soundcheck", labelKey: "step.3", optional: true },
  { groupKey: "step.group.profile", labelKey: "step.4", optional: false },
  { groupKey: "step.group.profile", labelKey: "step.5", optional: false },
  { groupKey: "step.group.profile", labelKey: "step.6", optional: false },
  { groupKey: "step.group.profile", labelKey: "step.7", optional: false },
];

const GUIDED_SEQUENCE = [
  "sovt-5-siren",
  "voc-13531-mum",
  "voc-54321-nay",
  "ear-chord-tones",
];

const TARGET_FRAMES = 20;
const NOTE_NAMES = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const EXP_STORAGE_KEY = "cowssitura_experience_mode";

function midiToName(midi: number): string {
  const m = Math.round(midi);
  const pc = ((m % 12) + 12) % 12;
  const oct = Math.floor(m / 12) - 1;
  return `${NOTE_NAMES[pc]}${oct}`;
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

// Language & Experience Mode
let currentLang: Lang = detectInitialLang();
let experienceMode: "beginner" | "studio" =
  localStorage.getItem(EXP_STORAGE_KEY) === "studio" ? "studio" : "beginner";

// App View & Setup State
let appMode: "setup" | "studio" | "looper" | "journal" = "setup";
let currentStep = 0;
let engineRunning = false;
let activeSampleRate = 48000;
let savedCalibration: CalibrationProfile | null = null;
let noiseGateDbfs = -52.0;
let dryMonitorAllowed = false;
let currentMonitorMode: "Off" | "ComfortReverbOnly" | "DryAndReverb" = "ComfortReverbOnly";
let latestProfile: VocalProfile | null = null;
let lastAppliedRtt = -1;
let lastNoiseFloorKey = "";
let lastLatencyKey = "";
let bleedTimerId: number | null = null;
let looperTimerId: number | null = null;
let lastPollMs = 0;
let dirtyStaticCanvas = true;
const completedSteps = new Set<number>();
let activeProfilerStage: "Idle" | "Speaking" | "LowRange" | "HighRange" = "Idle";

// Practice Studio State
let exercises: ExerciseSpec[] = [];
let selectedExercise: ExerciseSpec | null = null;
let chromaticPlan: ChromaticStep[] = [];
let planStepIdx = 0;
let studioBpm = 88;
let studioBreathBeats = 3;
let studioGuideLevel = 0.75;
let blindMode = false;
let autoMirror = true;
let lastLessonStage: LessonStateSnapshot["stage"] = "Idle";
let autoMirrorTriggeredForRun = false;
let latestFeedback: PhraseFeedback | null = null;
let guidedActive = false;
let guidedIdx = 0;

// Studio Inspector State
let inspectorOpen = false;
let inspectorResTab: "lpc" | "spec" = "lpc";
const spectrogramHistory: number[][] = [];

// Drone / Tanpura & Exercise Packs State
let droneEnabled = false;
let droneRootMidi = 48; // C3
let droneVoicing: "WarmFifth" | "Tanpura" | "OctaveRoot" = "WarmFifth";
let droneGain = 0.45;
const dronePitchHistory: (number | null)[] = [];
let exercisePacks: ExercisePack[] = [];

// MIDI Phrase Looper State
let melodyPhrases: MelodyPhrase[] = [];
let selectedMelody: MelodyPhrase | null = null;
let looperStartBar = 1;
let looperEndBar = 2;
let looperBpm = 84;
let looperTranspose = 0;
let looperGuideLevel = 1.0;
let looperContinuous = true;
let looperActiveSpec: ExerciseSpec | null = null;
let looperActiveRoot = 60;
let looperRunning = false;
let looperLastStage: LessonStateSnapshot["stage"] = "Idle";
let looperFeedback: PhraseFeedback | null = null;

const t = (key: string, vars?: Record<string, string | number>) => tr(currentLang, key, vars);
const isBeginner = () => experienceMode === "beginner";

function setStatus(msg: string) {
  $("status-message").textContent = msg;
}

function localizeHeadline(headline: string): string {
  if (currentLang === "en") return headline;
  const map: Record<string, string> = {
    "No take detected": "No se detectó voz en la toma",
    "Smooth, continuous glide": "Deslizamiento suave y continuo",
    "Good flow — tiny break mid-glide": "Buen flujo — pequeño corte a mitad del deslizamiento",
    "Keep airflow steady across the glide": "Mantén el flujo de aire constante al deslizar",
    "Locked into the pitch corridor": "¡Afinación bien centrada en el corredor!",
    "Solid center — listen back on Vocal Mirror": "Buen centro — escúchate en el Espejo Vocal",
    "Pause, audiate the piano chord, and try one more take": "Haz una pausa, escucha el acorde e intenta una toma más",
  };
  return map[headline] ?? headline;
}

function localizeDetail(detail: string): string {
  if (currentLang === "en") return detail;
  if (detail.startsWith("Very little voice")) {
    return "Se detectó muy poca voz durante la frase — revisa la distancia al micrófono e intenta de nuevo.";
  }
  if (detail.startsWith("Healthy vibrato recognized")) {
    return detail
      .replace("Healthy vibrato recognized", "Vibrato saludable reconocido")
      .replace("centered cleanly.", "centrado con naturalidad.");
  }
  if (detail.startsWith("Attack note:")) {
    return detail
      .replace("Attack note: scooped up", "Nota de ataque: deslizamiento ascendente de")
      .replace("Attack note: scooped down", "Nota de ataque: deslizamiento descendente de")
      .replace("cents into the vowel (excluded from grace window).", "cents al entrar a la vocal (sin penalización).");
  }
  if (detail.startsWith("Dynamic cue:")) {
    return "Dinámica: el volumen subió notablemente en las notas agudas — intenta aligerar el peso vocal al subir.";
  }
  return detail;
}

function prepareCanvas(canvas: HTMLCanvasElement): {
  ctx: CanvasRenderingContext2D;
  w: number;
  h: number;
} | null {
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  const dpr = Math.max(1, Math.min(3, window.devicePixelRatio || 1));
  const rect = canvas.getBoundingClientRect();
  const cssW = rect.width > 1 ? Math.round(rect.width) : canvas.width;
  const cssH = rect.height > 1 ? Math.round(rect.height) : canvas.height;
  const targetW = Math.round(cssW * dpr);
  const targetH = Math.round(cssH * dpr);
  if (canvas.width !== targetW || canvas.height !== targetH) {
    canvas.width = targetW;
    canvas.height = targetH;
  }
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, cssW, cssH);
  return { ctx, w: cssW, h: cssH };
}
async function setLanguage(lang: Lang) {
  currentLang = lang;
  localStorage.setItem(LANG_STORAGE_KEY, lang);
  document.documentElement.lang = lang;

  $("lang-en").classList.toggle("active", lang === "en");
  $("lang-es").classList.toggle("active", lang === "es");

  document.querySelectorAll<HTMLElement>("[data-i18n]").forEach((el) => {
    const key = el.getAttribute("data-i18n");
    if (key) el.textContent = t(key);
  });
  document.querySelectorAll<HTMLElement>("[data-i18n-html]").forEach((el) => {
    const key = el.getAttribute("data-i18n-html");
    if (key) el.innerHTML = t(key);
  });

  // Update dynamic status & views
  const setupBtn = $("btn-open-setup");
  setupBtn.textContent = engineRunning
    ? `${t("audio.ready")} · ${Math.round(activeSampleRate / 1000)} kHz`
    : t("audio.setup");
  $("btn-start-engine").textContent = engineRunning ? t("s1.reconnect") : t("s1.connect");

  buildStepper();
  updateStepperUI();
  updateMonitorButtons();
  updateQuickConnectBanner();
  updateProfilerButtons();
  if (latestProfile) renderProfileSummary(latestProfile);
  await setExperienceMode(experienceMode);
  updateGuidedUI();
  if (selectedMelody) {
    populateBarSelectors(selectedMelody.total_bars);
    updateLooperPreview();
  }
  if (appMode === "journal") {
    await refreshJournalUI();
  }
}

// =========================================================================
// BEGINNER / STUDIO EXPERIENCE MODE
// =========================================================================
async function setExperienceMode(mode: "beginner" | "studio") {
  experienceMode = mode;
  localStorage.setItem(EXP_STORAGE_KEY, mode);

  $("exp-beginner").classList.toggle("active", mode === "beginner");
  $("exp-studio").classList.toggle("active", mode === "studio");

  document.querySelectorAll<HTMLElement>(".studio-only").forEach((el) => {
    el.classList.toggle("hidden", mode === "beginner");
  });

  if (mode === "beginner") {
    if (inspectorOpen) await setInspectorOpen(false);
    if (appMode === "looper") await setAppMode("studio");
  }

  $("guided-session-card").classList.toggle("hidden", mode !== "beginner");

  const fold = $<HTMLDetailsElement>("customize-fold");
  fold.open = mode === "studio";
  $("customize-summary").textContent =
    mode === "beginner" ? t("ctrl.customize") : t("ctrl.lesson");

  $("loop-lbl-1").textContent = mode === "beginner" ? t("loop.b.1") : t("loop.s.1");
  $("loop-lbl-2").textContent = mode === "beginner" ? t("loop.b.2") : t("loop.s.2");
  $("loop-lbl-3").textContent = mode === "beginner" ? t("loop.b.3") : t("loop.s.3");
  $("loop-lbl-4").textContent = mode === "beginner" ? t("loop.b.4") : t("loop.s.4");

  $("btn-studio-play").innerHTML = `${mode === "beginner" ? t("tr.playB") : t("tr.playS")} <span class="kbd">Space</span>`;
  $("btn-studio-mirror").innerHTML = `${mode === "beginner" ? t("tr.mirrorB") : t("tr.mirrorS")} <span class="kbd">M</span>`;
  $("btn-key-prev").textContent = mode === "beginner" ? t("tr.prevB") : t("tr.prevS");
  $("btn-key-next").textContent = mode === "beginner" ? t("tr.nextB") : t("tr.nextS");
  $("lbl-auto-mirror").textContent =
    mode === "beginner" ? t("ctrl.autoMirrorB") : t("ctrl.autoMirrorS");

  $("fb-metrics-studio").classList.toggle("hidden", mode === "beginner");
  $("fb-badge-beginner").classList.toggle("hidden", mode !== "beginner" || !latestFeedback);

  renderExerciseSidebar();
  updateCueBanner();
  if (latestFeedback) renderFeedback(latestFeedback);
  else $("fb-headline").textContent = t("fb.idle");
  updateShortcutHint();
}

function updateShortcutHint() {
  if (currentLang === "es") {
    if (appMode === "setup") {
      $("shortcut-hint").textContent = "← / → Navegar · Espacio Piano · M Repetir Voz";
    } else if (appMode === "studio") {
      $("shortcut-hint").textContent = isBeginner()
        ? "Espacio Cantar · M Escúchate · ←/→ Cambiar Tono · Esc Detener"
        : "Espacio Iniciar · M Espejo Vocal · I Inspector · ←/→ Medio Tono · Esc Detener";
    } else if (appMode === "looper") {
      $("shortcut-hint").textContent = "Espacio Bucle · M Espejo Vocal · Esc Detener";
    } else {
      $("shortcut-hint").textContent = "Diario Vocal 100% Offline";
    }
    return;
  }
  if (appMode === "setup") {
    $("shortcut-hint").textContent = "← / → Navigate · Space Piano Chord · M Instant Replay";
  } else if (appMode === "studio") {
    $("shortcut-hint").textContent = isBeginner()
      ? "Space Sing · M Hear Yourself · ←/→ Change Key · Esc Stop"
      : "Space Start · M Vocal Mirror · I Inspector · ←/→ Half-Step · Esc Stop";
  } else if (appMode === "looper") {
    $("shortcut-hint").textContent = "Space Start Loop · M Vocal Mirror · Esc Stop";
  } else {
    $("shortcut-hint").textContent = "100% Offline Voice Journal";
  }
}

// =========================================================================
// WORKSPACE VIEW SWITCHING
// =========================================================================
async function setAppMode(mode: "setup" | "studio" | "looper" | "journal") {
  if (appMode !== mode && engineRunning && (appMode === "studio" || appMode === "looper")) {
    looperRunning = false;
    if (looperTimerId !== null) {
      clearTimeout(looperTimerId);
      looperTimerId = null;
    }
    await invoke("stop_exercise_step");
  }
  if (bleedTimerId !== null) {
    clearTimeout(bleedTimerId);
    bleedTimerId = null;
  }

  appMode = mode;
  dirtyStaticCanvas = true;
  $("mode-studio").classList.toggle("active", mode === "studio");
  $("mode-looper").classList.toggle("active", mode === "looper");
  $("mode-journal").classList.toggle("active", mode === "journal");

  $("screen-setup").classList.toggle("hidden", mode !== "setup");
  $("screen-studio").classList.toggle("hidden", mode !== "studio");
  $("screen-looper").classList.toggle("hidden", mode !== "looper");
  $("screen-journal").classList.toggle("hidden", mode !== "journal");
  $("step-stepper").classList.toggle("hidden", mode !== "setup");

  updateQuickConnectBanner();
  updateShortcutHint();

  if (mode === "studio") {
    if (exercises.length === 0) await loadExercises();
    else if (selectedExercise) await refreshChromaticPlan(selectedExercise);
  } else if (mode === "looper") {
    if (melodyPhrases.length === 0) await loadMelodyPhrases();
  } else if (mode === "journal") {
    await refreshJournalUI();
  }
}

function updateQuickConnectBanner() {
  const banner = $("quick-connect-banner");
  const show = appMode === "studio" && !engineRunning;
  banner.classList.toggle("hidden", !show);
  if (show && savedCalibration) {
    const mic = savedCalibration.input_device_name ?? t("s1.mic");
    const out = savedCalibration.output_device_name ?? t("s1.out");
    $("quick-connect-devices").textContent = t("qc.last", { mic, out });
  }
}

// =========================================================================
// SETUP WIZARD (8 STEPS)
// =========================================================================
function buildStepper() {
  const host = $("step-stepper");
  host.innerHTML = "";
  STEP_META.forEach((s, idx) => {
    if (idx === 4) {
      const sep = document.createElement("span");
      sep.className = "step-sep";
      host.appendChild(sep);
    }
    const btn = document.createElement("button");
    btn.className = "step-dot";
    btn.type = "button";
    btn.textContent = t(s.labelKey);
    btn.dataset.idx = String(idx);
    btn.addEventListener("click", () => {
      if (idx === 0 || engineRunning) goToStep(idx);
    });
    host.appendChild(btn);
  });
}

function updateStepperUI() {
  document.querySelectorAll<HTMLButtonElement>("#step-stepper .step-dot").forEach((btn) => {
    const idx = Number(btn.dataset.idx);
    btn.classList.toggle("active", idx === currentStep);
    btn.classList.toggle("done", idx !== currentStep && completedSteps.has(idx));
  });

  const def = STEP_META[currentStep];
  $("step-kicker").textContent = `${t(def.groupKey)} · ${t("step.of", { n: currentStep + 1, total: STEP_META.length })}`;
  document.querySelectorAll<HTMLElement>(".step-pane").forEach((pane) => {
    pane.classList.toggle("active", Number(pane.dataset.step) === currentStep);
  });

  $<HTMLButtonElement>("btn-prev").disabled = currentStep === 0;
  $("btn-skip").classList.toggle("hidden", !def.optional);

  const nextBtn = $<HTMLButtonElement>("btn-next");
  if (currentStep === STEP_META.length - 1) {
    nextBtn.textContent = t("nav.startPracticing");
    nextBtn.disabled = !engineRunning;
  } else {
    const nextLabel = t(STEP_META[currentStep + 1].labelKey).replace(/^\d+\.\s*/, "");
    nextBtn.textContent = t("nav.next", { label: nextLabel });
    nextBtn.disabled = currentStep === 0 && !engineRunning;
  }
}

async function goToStep(stepIdx: number) {
  const clamped = Math.max(0, Math.min(STEP_META.length - 1, stepIdx));
  if (bleedTimerId !== null) {
    clearTimeout(bleedTimerId);
    bleedTimerId = null;
  }
  if (engineRunning && activeProfilerStage !== "Idle") {
    await invoke("set_profiler_stage", { stage: "Idle" });
    activeProfilerStage = "Idle";
  }
  currentStep = clamped;
  updateStepperUI();

  if (currentStep === 7 && engineRunning) {
    await invoke("finalize_profiler");
  }
}

async function refreshDevices() {
  try {
    const list = await invoke<AudioDeviceList>("list_devices");
    const inSel = $<HTMLSelectElement>("select-input");
    const outSel = $<HTMLSelectElement>("select-output");
    inSel.innerHTML = "";
    outSel.innerHTML = "";

    const preferredIn = savedCalibration?.input_device_name ?? null;
    const preferredOut = savedCalibration?.output_device_name ?? null;

    for (const dev of list.inputs) {
      const opt = document.createElement("option");
      opt.value = dev.name;
      opt.textContent = `${dev.name}${dev.is_default ? " (Default)" : ""}`;
      if (preferredIn ? dev.name === preferredIn : dev.is_default) opt.selected = true;
      inSel.appendChild(opt);
    }
    for (const dev of list.outputs) {
      const opt = document.createElement("option");
      opt.value = dev.name;
      opt.textContent = `${dev.name}${dev.is_default ? " (Default)" : ""}`;
      if (preferredOut ? dev.name === preferredOut : dev.is_default) opt.selected = true;
      outSel.appendChild(opt);
    }
  } catch (err) {
    setStatus(`${err}`);
  }
}

async function startEngine(playWelcomeChord = true) {
  const inputDevice =
    $<HTMLSelectElement>("select-input").value || savedCalibration?.input_device_name || null;
  const outputDevice =
    $<HTMLSelectElement>("select-output").value || savedCalibration?.output_device_name || null;
  try {
    const sr = await invoke<number>("start_engine", {
      inputDevice,
      outputDevice,
      noiseGateDbfs,
    });
    engineRunning = true;
    activeSampleRate = sr;
    completedSteps.add(0);

    $("disconnect-banner").classList.add("hidden");
    const pill = $("btn-open-setup");
    pill.textContent = `${t("audio.ready")} · ${Math.round(sr / 1000)} kHz`;
    pill.className = "pill pill-btn pill-live";

    $("step1-meter-box").classList.remove("hidden");
    $("btn-start-engine").textContent = t("s1.reconnect");
    updateStepperUI();
    updateQuickConnectBanner();

    if (playWelcomeChord) {
      await invoke("play_i_chord", { rootMidi: 60, durationBeats: 2.0, bpm: 92.0 });
    }
  } catch (err) {
    engineRunning = false;
    setStatus(`${err}`);
  }
}

function updateMonitorButtons() {
  $<HTMLButtonElement>("btn-mode-dry").disabled = !dryMonitorAllowed;
  document.querySelectorAll("#monitor-mode-group .seg-btn").forEach((el) => {
    el.classList.toggle("active", el.getAttribute("data-mode") === currentMonitorMode);
  });
  $("monitor-safety-tag").textContent = dryMonitorAllowed ? t("s4.lowLat") : t("s4.safeMode");
}

async function setMonitoringMode(mode: "Off" | "ComfortReverbOnly" | "DryAndReverb") {
  if (!engineRunning) return;
  const actual = await invoke<"Off" | "ComfortReverbOnly" | "DryAndReverb">(
    "set_monitoring_mode",
    { mode }
  );
  currentMonitorMode = actual;
  updateMonitorButtons();
}

function drawMeter(canvasId: string, rmsDbfs: number, isVoiced: boolean, showGate: boolean) {
  const prep = prepareCanvas($<HTMLCanvasElement>(canvasId));
  if (!prep) return;
  const { ctx, w, h } = prep;

  const minDb = -72;
  const norm = Math.max(0, Math.min(1, (rmsDbfs - minDb) / -minDb));
  const gateNorm = Math.max(0, Math.min(1, (noiseGateDbfs - minDb) / -minDb));

  const grad = ctx.createLinearGradient(0, 0, w, 0);
  grad.addColorStop(0, isVoiced ? "#0284c7" : "#334155");
  grad.addColorStop(0.75, isVoiced ? "#34d399" : "#475569");
  grad.addColorStop(0.92, "#f59e0b");
  grad.addColorStop(1, "#f87171");
  ctx.fillStyle = grad;
  ctx.fillRect(0, 5, norm * w, h - 10);

  if (showGate) {
    const gx = gateNorm * w;
    ctx.strokeStyle = "#f59e0b";
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.moveTo(gx, 1);
    ctx.lineTo(gx, h - 1);
    ctx.stroke();
  }
}

function drawRangeMap(profile: VocalProfile | null, liveCenterMidi: number | null) {
  const prep = prepareCanvas($<HTMLCanvasElement>("range-map-canvas"));
  if (!prep) return;
  const { ctx, w, h } = prep;

  const minMidi = 36;
  const maxMidi = 88;
  const xFor = (m: number) => ((m - minMidi) / (maxMidi - minMidi)) * (w - 32) + 16;

  ctx.font = "11px monospace";
  ctx.textAlign = "center";
  for (let m = 36; m <= 84; m += 12) {
    const x = xFor(m);
    ctx.strokeStyle = "#1f2735";
    ctx.beginPath();
    ctx.moveTo(x, 14);
    ctx.lineTo(x, h - 24);
    ctx.stroke();
    ctx.fillStyle = "#64748b";
    ctx.fillText(midiToName(m), x, h - 8);
  }

  if (profile) {
    const lowX = xFor(profile.comfortable_low_midi);
    const highX = xFor(profile.comfortable_high_midi);
    const passLowX = xFor(profile.passaggio_low_midi);
    const passHighX = xFor(profile.passaggio_high_midi);
    const speakX = xFor(profile.speaking_midi);

    ctx.fillStyle = "rgba(56, 189, 248, 0.22)";
    ctx.fillRect(lowX, 34, Math.max(6, highX - lowX), 52);
    ctx.strokeStyle = "#38bdf8";
    ctx.strokeRect(lowX, 34, Math.max(6, highX - lowX), 52);

    ctx.fillStyle = "rgba(245, 158, 11, 0.28)";
    ctx.fillRect(passLowX, 26, Math.max(6, passHighX - passLowX), 68);
    ctx.strokeStyle = "#f59e0b";
    ctx.strokeRect(passLowX, 26, Math.max(6, passHighX - passLowX), 68);

    ctx.strokeStyle = "#34d399";
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.moveTo(speakX, 20);
    ctx.lineTo(speakX, 100);
    ctx.stroke();
    ctx.fillStyle = "#34d399";
    ctx.fillText(currentLang === "es" ? "HABLA" : "SPEAK", speakX, 15);
  } else {
    ctx.fillStyle = "#94a3b8";
    ctx.font = "13px sans-serif";
    ctx.fillText(t("s8.emptyMap"), w / 2, h / 2);
  }

  if (liveCenterMidi !== null && liveCenterMidi >= minMidi && liveCenterMidi <= maxMidi) {
    ctx.fillStyle = "#e6ebf2";
    ctx.beginPath();
    ctx.arc(xFor(liveCenterMidi), 60, 5, 0, Math.PI * 2);
    ctx.fill();
  }
}

function renderProfileSummary(p: VocalProfile) {
  completedSteps.add(7);
  $("prof-archetype").textContent = localizeArchetype(currentLang, p.archetype);
  $("stat-speaking").textContent = midiToName(p.speaking_midi);
  $("stat-range").textContent = `${midiToName(p.comfortable_low_midi)} – ${midiToName(p.comfortable_high_midi)}`;
  $("stat-bridge").textContent = `${midiToName(p.passaggio_low_midi)} – ${midiToName(p.passaggio_high_midi)}`;
  $<HTMLInputElement>("slider-pass-low").value = p.passaggio_low_midi.toFixed(1);
  $<HTMLInputElement>("slider-pass-high").value = p.passaggio_high_midi.toFixed(1);
  $("pass-low-val").textContent = midiToName(p.passaggio_low_midi);
  $("pass-high-val").textContent = midiToName(p.passaggio_high_midi);
  updateStepperUI();
}

async function toggleProfilerStage(stage: "Speaking" | "LowRange" | "HighRange") {
  if (!engineRunning) return;
  const next = activeProfilerStage === stage ? "Idle" : stage;
  activeProfilerStage = next;
  await invoke("set_profiler_stage", { stage: next });
}

function updateProfilerButtons() {
  const sBtn = $("btn-prof-speaking");
  sBtn.textContent = activeProfilerStage === "Speaking" ? t("prof.pause") : t("s5.btn");
  sBtn.classList.toggle("btn-recording", activeProfilerStage === "Speaking");

  const lBtn = $("btn-prof-low");
  lBtn.textContent = activeProfilerStage === "LowRange" ? t("prof.pause") : t("s6.btn");
  lBtn.classList.toggle("btn-recording", activeProfilerStage === "LowRange");

  const hBtn = $("btn-prof-high");
  hBtn.textContent = activeProfilerStage === "HighRange" ? t("prof.pause") : t("s7.btn");
  hBtn.classList.toggle("btn-recording", activeProfilerStage === "HighRange");
}

// =========================================================================
// SHARED WIDE-CORRIDOR PITCH CANVAS
// =========================================================================
function drawCorridorCanvas(
  canvasId: string,
  spec: ExerciseSpec | null,
  root: number,
  lesson: LessonStateSnapshot,
  liveCenterMidi: number | null,
  hideTraceNow: boolean
) {
  if (!spec) return;
  const prep = prepareCanvas($<HTMLCanvasElement>(canvasId));
  if (!prep) return;
  const { ctx, w, h } = prep;

  const totalBeats = Math.max(1, spec.sing_beats);

  let segLo = 0;
  let segHi = 7;
  for (const s of spec.segments) {
    segLo = Math.min(segLo, s.start_semitone, s.end_semitone);
    segHi = Math.max(segHi, s.start_semitone, s.end_semitone);
  }
  const minMidi = Math.floor(root + segLo - 2.5);
  const maxMidi = Math.ceil(root + segHi + 2.5);

  const padL = 48;
  const padR = 18;
  const padT = 20;
  const padB = 26;
  const plotW = w - padL - padR;
  const plotH = h - padT - padB;

  const xForBeat = (b: number) => padL + (b / totalBeats) * plotW;
  const yForMidi = (m: number) => padT + ((maxMidi - m) / (maxMidi - minMidi)) * plotH;

  if (latestProfile) {
    const pyTop = yForMidi(Math.min(maxMidi, latestProfile.passaggio_high_midi));
    const pyBot = yForMidi(Math.max(minMidi, latestProfile.passaggio_low_midi));
    if (pyBot > pyTop) {
      ctx.fillStyle = "rgba(245, 158, 11, 0.065)";
      ctx.fillRect(padL, pyTop, plotW, pyBot - pyTop);
    }
  }

  ctx.font = "10.5px monospace";
  ctx.textAlign = "right";
  ctx.textBaseline = "middle";
  for (let m = Math.ceil(minMidi); m <= Math.floor(maxMidi); m++) {
    const y = yForMidi(m);
    const isRoot = (m - root) % 12 === 0;
    ctx.strokeStyle = isRoot ? "#253245" : "#151b24";
    ctx.lineWidth = isRoot ? 1.2 : 1;
    ctx.beginPath();
    ctx.moveTo(padL, y);
    ctx.lineTo(w - padR, y);
    ctx.stroke();

    ctx.fillStyle = isRoot ? "#94a3b8" : "#4b586e";
    ctx.fillText(midiToName(m), padL - 8, y);
  }

  ctx.textAlign = "center";
  ctx.textBaseline = "top";
  for (let b = 0; b <= Math.ceil(totalBeats); b++) {
    const x = xForBeat(b);
    const isBar = b % 4 === 0;
    ctx.strokeStyle = isBar ? "#243041" : "#151c26";
    ctx.lineWidth = isBar ? 1.2 : 1;
    ctx.beginPath();
    ctx.moveTo(x, padT);
    ctx.lineTo(x, h - padB);
    ctx.stroke();
    if (totalBeats <= 10 || b % 2 === 0) {
      ctx.fillStyle = isBar ? "#94a3b8" : "#4b586e";
      ctx.fillText(`${b + 1}`, x, h - padB + 7);
    }
  }

  const isSingingThis = lesson.stage === "Sing" && lesson.exercise_id === spec.id;
  const halfSemi = spec.corridor_cents / 100.0;

  for (const seg of spec.segments) {
    const x0 = xForBeat(seg.start_beat);
    const x1 = xForBeat(seg.start_beat + seg.duration_beats);
    const m0 = root + seg.start_semitone;
    const m1 = root + seg.end_semitone;
    const isActive =
      isSingingThis &&
      lesson.sing_beat >= seg.start_beat &&
      lesson.sing_beat <= seg.start_beat + seg.duration_beats;

    ctx.beginPath();
    ctx.moveTo(x0, yForMidi(m0 + halfSemi));
    ctx.lineTo(x1, yForMidi(m1 + halfSemi));
    ctx.lineTo(x1, yForMidi(m1 - halfSemi));
    ctx.lineTo(x0, yForMidi(m0 - halfSemi));
    ctx.closePath();

    ctx.fillStyle = isActive ? "rgba(56, 189, 248, 0.32)" : "rgba(56, 189, 248, 0.14)";
    ctx.fill();
    ctx.strokeStyle = isActive ? "#7dd3fc" : "rgba(56, 189, 248, 0.45)";
    ctx.lineWidth = isActive ? 2.2 : 1.4;
    ctx.stroke();

    ctx.strokeStyle = isActive ? "rgba(186, 230, 253, 0.55)" : "rgba(56, 189, 248, 0.22)";
    ctx.setLineDash([4, 4]);
    ctx.beginPath();
    ctx.moveTo(x0, yForMidi(m0));
    ctx.lineTo(x1, yForMidi(m1));
    ctx.stroke();
    ctx.setLineDash([]);

    ctx.fillStyle = isActive ? "#ffffff" : "#bae6fd";
    ctx.font = isActive ? "bold 11.5px sans-serif" : "11px sans-serif";
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    if (x1 - x0 > 24) {
      ctx.fillText(seg.label, (x0 + x1) * 0.5, (yForMidi(m0) + yForMidi(m1)) * 0.5);
    }
  }

  if (!hideTraceNow && lesson.trace.length > 0 && lesson.exercise_id === spec.id) {
    ctx.lineWidth = 3.1;
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    let prevX: number | null = null;
    let prevY: number | null = null;

    for (const pt of lesson.trace) {
      const m = pt.center_midi ?? pt.raw_midi;
      if (m === null || m < minMidi - 1 || m > maxMidi + 1) {
        prevX = null;
        prevY = null;
        continue;
      }
      const x = xForBeat(pt.beat);
      const y = yForMidi(m);

      let stroke = "#34d399";
      if (pt.in_grace_window) {
        stroke = "#7dd3fc";
      } else {
        const seg = spec.segments.find(
          (s) => pt.beat >= s.start_beat && pt.beat <= s.start_beat + s.duration_beats
        );
        if (seg) {
          const frac = seg.duration_beats > 0 ? (pt.beat - seg.start_beat) / seg.duration_beats : 0;
          const target = root + seg.start_semitone + (seg.end_semitone - seg.start_semitone) * frac;
          if (Math.abs((m - target) * 100) > spec.corridor_cents) stroke = "#f59e0b";
        }
      }

      if (prevX !== null && prevY !== null && Math.abs(x - prevX) < 35) {
        ctx.strokeStyle = stroke;
        ctx.beginPath();
        ctx.moveTo(prevX, prevY);
        ctx.lineTo(x, y);
        ctx.stroke();
      }
      prevX = x;
      prevY = y;
    }
  }

  if (isSingingThis) {
    const px = xForBeat(Math.max(0, Math.min(totalBeats, lesson.sing_beat)));
    ctx.strokeStyle = "#e2e8f0";
    ctx.lineWidth = 1.8;
    ctx.beginPath();
    ctx.moveTo(px, padT);
    ctx.lineTo(px, h - padB);
    ctx.stroke();

    if (!hideTraceNow && liveCenterMidi !== null) {
      if (liveCenterMidi >= minMidi && liveCenterMidi <= maxMidi) {
        ctx.fillStyle = "#34d399";
        ctx.beginPath();
        ctx.arc(px, yForMidi(liveCenterMidi), 5.5, 0, Math.PI * 2);
        ctx.fill();
      } else {
        const tooLow = liveCenterMidi < minMidi;
        const label = tooLow ? t("canvas.higher") : t("canvas.lower");
        const pillW = 128;
        const pillH = 22;
        const clampedX = Math.max(padL + 6, Math.min(w - padR - pillW - 4, px - pillW / 2));
        const pillY = tooLow ? h - padB - pillH - 6 : padT + 4;

        ctx.fillStyle = "rgba(245, 158, 11, 0.22)";
        ctx.strokeStyle = "#f59e0b";
        ctx.lineWidth = 1.2;
        ctx.beginPath();
        ctx.roundRect(clampedX, pillY, pillW, pillH, 11);
        ctx.fill();
        ctx.stroke();

        ctx.fillStyle = "#fef3c7";
        ctx.font = "bold 11px sans-serif";
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.fillText(label, clampedX + pillW / 2, pillY + pillH / 2);
      }
    }
  }
}

// =========================================================================
// PRACTICE STUDIO & GUIDED SESSION
// =========================================================================
function exCopy(ex: ExerciseSpec) {
  return localizeExercise(
    currentLang,
    isBeginner(),
    ex.id,
    ex.title,
    ex.coaching_tip,
    ex.phonetic_prompt
  );
}

async function loadExercises() {
  const [builtins, packs] = await Promise.all([
    invoke<ExerciseSpec[]>("list_exercises"),
    invoke<ExercisePack[]>("list_exercise_packs").catch(() => [] as ExercisePack[]),
  ]);
  exercises = builtins;
  exercisePacks = packs;
  renderExerciseSidebar();
  const initial = exercises.find((e) => e.id === "sovt-5-siren") || exercises[0];
  if (initial) await selectExercise(initial);
}

function renderExerciseSidebar() {
  const container = $("exercise-list");
  container.innerHTML = "";

  const groups: { title: string; cats: ExerciseSpec["category"][] }[] = [
    {
      title: isBeginner() ? t("cat.b.warmup") : t("cat.s.warmup"),
      cats: ["SovtGlide"],
    },
    {
      title: isBeginner() ? t("cat.b.voice") : t("cat.s.voice"),
      cats: ["ChromaticVocalise"],
    },
    {
      title: isBeginner() ? t("cat.b.ear") : t("cat.s.ear"),
      cats: ["HarmonicEar", "CallAndResponse"],
    },
  ];

  for (const g of groups) {
    const items = exercises.filter((e) => g.cats.includes(e.category));
    if (items.length === 0) continue;
    const h = document.createElement("div");
    h.className = "ex-cat-header";
    h.textContent = g.title;
    container.appendChild(h);

    for (const ex of items) {
      const copy = exCopy(ex);
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `ex-item ${selectedExercise?.id === ex.id ? "active" : ""}`;
      btn.dataset.exId = ex.id;
      const titleSpan = document.createElement("span");
      titleSpan.className = "ex-item-title";
      titleSpan.textContent = copy.title;
      const subSpan = document.createElement("span");
      subSpan.className = "ex-item-sub";
      subSpan.textContent = copy.phonetic;
      btn.appendChild(titleSpan);
      btn.appendChild(subSpan);
      btn.addEventListener("click", () => {
        guidedActive = false;
        updateGuidedUI();
        selectExercise(ex);
      });
      container.appendChild(btn);
    }
  }

  if (!isBeginner() && exercisePacks.length > 0) {
    for (const pack of exercisePacks) {
      const hdrRow = document.createElement("div");
      hdrRow.className = "ex-cat-row";
      const h = document.createElement("div");
      h.className = "ex-cat-header";
      h.textContent = `PACK · ${pack.name}`;
      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "ex-del-btn";
      delBtn.title = t("pack.delete");
      delBtn.textContent = "✕";
      delBtn.addEventListener("click", async () => {
        await invoke("delete_exercise_pack", { packId: pack.id });
        await loadExercises();
      });
      hdrRow.appendChild(h);
      hdrRow.appendChild(delBtn);
      container.appendChild(hdrRow);

      for (const ex of pack.exercises) {
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = `ex-item ${selectedExercise?.id === ex.id ? "active" : ""}`;
        btn.dataset.exId = ex.id;
        const titleSpan = document.createElement("span");
        titleSpan.className = "ex-item-title";
        titleSpan.textContent = ex.title;
        const subSpan = document.createElement("span");
        subSpan.className = "ex-item-sub";
        subSpan.textContent = ex.phonetic_prompt;
        btn.appendChild(titleSpan);
        btn.appendChild(subSpan);
        btn.addEventListener("click", () => {
          guidedActive = false;
          updateGuidedUI();
          selectExercise(ex);
        });
        container.appendChild(btn);
      }
    }
  }
}

function updateGuidedUI() {
  const nextBtn = $("btn-guided-next");
  if (!guidedActive) {
    nextBtn.classList.add("hidden");
    $("guided-progress-pill").textContent = t("guided.count", { n: GUIDED_SEQUENCE.length });
    $("btn-guided-start").textContent = t("guided.start");
    return;
  }

  $("guided-progress-pill").textContent = t("guided.progress", {
    i: guidedIdx + 1,
    n: GUIDED_SEQUENCE.length,
  });
  $("btn-guided-start").textContent = t("guided.restart");
  const hasNext = guidedIdx < GUIDED_SEQUENCE.length - 1;
  nextBtn.classList.toggle("hidden", !hasNext);
  if (hasNext) {
    const nextEx = exercises.find((e) => e.id === GUIDED_SEQUENCE[guidedIdx + 1]);
    nextBtn.textContent = nextEx ? t("guided.next", { title: exCopy(nextEx).title }) : "→";
  }
}

async function startGuidedSession() {
  if (!engineRunning) {
    await startEngine(false);
    if (!engineRunning) return;
  }
  guidedActive = true;
  guidedIdx = 0;
  const ex = exercises.find((e) => e.id === GUIDED_SEQUENCE[0]);
  if (ex) {
    await selectExercise(ex);
    updateGuidedUI();
    await startActivePhrase(false);
  }
}

async function advanceGuidedExercise() {
  if (guidedIdx + 1 >= GUIDED_SEQUENCE.length) {
    guidedActive = false;
    updateGuidedUI();
    setStatus(t("guided.done"));
    return;
  }
  guidedIdx += 1;
  const ex = exercises.find((e) => e.id === GUIDED_SEQUENCE[guidedIdx]);
  if (ex) {
    await selectExercise(ex);
    updateGuidedUI();
    await startActivePhrase(false);
  }
}

async function selectExercise(ex: ExerciseSpec) {
  selectedExercise = ex;
  studioBpm = Math.round(ex.default_bpm);
  studioBreathBeats = ex.default_breath_beats;
  blindMode = isBeginner() ? false : ex.blind_mode_default;
  studioGuideLevel = ex.guide_melody_default ? 0.75 : 0.0;

  $<HTMLInputElement>("studio-bpm").value = String(studioBpm);
  $("studio-bpm-val").textContent = `${studioBpm} BPM`;
  $<HTMLInputElement>("studio-guide-fader").value = String(Math.round(studioGuideLevel * 100));
  $("studio-guide-val").textContent = `${Math.round(studioGuideLevel * 100)}%`;
  $<HTMLInputElement>("toggle-blind").checked = blindMode;

  document.querySelectorAll("#breath-seg .mini-seg-btn").forEach((b) => {
    b.classList.toggle("active", Number(b.getAttribute("data-beats")) === studioBreathBeats);
  });
  document.querySelectorAll("#exercise-list .ex-item").forEach((el) => {
    el.classList.toggle("active", el.getAttribute("data-ex-id") === ex.id);
  });

  await refreshChromaticPlan(ex);
  resetFeedbackUI();
  dirtyStaticCanvas = true;
  if (engineRunning) await invoke("stop_exercise_step");
}

async function refreshChromaticPlan(ex: ExerciseSpec) {
  chromaticPlan = await invoke<ChromaticStep[]>("get_chromatic_plan", {
    exerciseId: ex.id,
    customProfile: latestProfile,
  });
  planStepIdx = 0;
  updateCueBanner();
}

function activeChromaticStep(): ChromaticStep {
  return (
    chromaticPlan[planStepIdx] ?? {
      step_index: 0,
      root_midi: 60,
      key_name: "C4",
      touches_passaggio: false,
      use_v7_modulation: false,
    }
  );
}

function updateCueBanner() {
  if (!selectedExercise) return;
  const step = activeChromaticStep();
  const copy = exCopy(selectedExercise);
  $("studio-ex-title").textContent = copy.title;
  $("studio-ex-tip").textContent = step.touches_passaggio
    ? `${copy.tip}${t("cue.bridgeTip")}`
    : copy.tip;
  $("studio-key-label").textContent = `${step.key_name} · ${planStepIdx + 1} / ${Math.max(1, chromaticPlan.length)}`;
  $("studio-phonetic").textContent = `"${copy.phonetic}"`;
  $("studio-passaggio-badge").textContent = isBeginner() ? t("cue.bridgeB") : t("cue.bridgeS");
  $("studio-passaggio-badge").classList.toggle("hidden", !step.touches_passaggio);
}

function resetFeedbackUI() {
  latestFeedback = null;
  $("fb-headline").textContent = t("fb.idle");
  $("fb-primary-label").textContent =
    selectedExercise?.category === "SovtGlide" ? t("fb.smoothness") : t("fb.corridor");
  $("fb-primary-val").textContent = "--";
  $("fb-cents-val").textContent = "--";
  $("fb-vib-val").textContent = "--";
  $("fb-badge-beginner").classList.add("hidden");
  $("fb-details").innerHTML = "";
}

function renderFeedback(fb: PhraseFeedback) {
  latestFeedback = fb;
  const isGlide = selectedExercise?.category === "SovtGlide";
  $("fb-headline").textContent = localizeHeadline(fb.headline);
  $("fb-primary-label").textContent = isGlide ? t("fb.smoothness") : t("fb.corridor");
  $("fb-primary-val").textContent = `${Math.round(isGlide ? fb.smoothness_percent : fb.corridor_percent)}%`;
  $("fb-cents-val").textContent = fb.evaluated_frames > 0 ? `±${fb.mean_abs_cents.toFixed(0)} c` : "--";
  $("fb-vib-val").textContent = fb.healthy_vibrato_detected
    ? `${fb.avg_vibrato_rate_hz.toFixed(1)} Hz`
    : t("fb.steady");

  const bBadge = $("fb-badge-beginner");
  if (isBeginner()) {
    bBadge.classList.remove("hidden");
    const score = isGlide ? fb.smoothness_percent : fb.corridor_percent;
    if (fb.evaluated_frames < 4 && !isGlide) {
      bBadge.textContent = t("fb.b.louder");
      bBadge.className = "beginner-badge warm";
    } else if (score >= 80) {
      bBadge.textContent = isGlide ? t("fb.b.smooth") : t("fb.b.onPitch");
      bBadge.className = "beginner-badge";
    } else if (score >= 60) {
      bBadge.textContent = t("fb.b.close");
      bBadge.className = "beginner-badge";
    } else {
      bBadge.textContent = t("fb.b.retry");
      bBadge.className = "beginner-badge warm";
    }
  } else {
    bBadge.classList.add("hidden");
  }

  const ul = $("fb-details");
  ul.innerHTML = "";
  for (const line of fb.details) {
    const li = document.createElement("li");
    li.textContent = localizeDetail(line);
    ul.appendChild(li);
  }
}

async function startActivePhrase(useV7Override?: boolean) {
  if (!selectedExercise) return;
  if (!engineRunning) {
    await startEngine(false);
    if (!engineRunning) return;
  }
  const step = activeChromaticStep();
  autoMirrorTriggeredForRun = false;
  lastLessonStage = "Contextualize";
  resetFeedbackUI();

  await invoke("start_exercise_step", {
    exerciseId: selectedExercise.id,
    rootMidi: step.root_midi,
    bpm: studioBpm,
    breathBeats: studioBreathBeats,
    useV7Modulation: useV7Override ?? step.use_v7_modulation,
    guideLevel: studioGuideLevel,
  });
  setStatus(`${exCopy(selectedExercise).title} · ${step.key_name}`);
}

async function stepChromaticKey(delta: number) {
  if (!selectedExercise || chromaticPlan.length === 0) return;
  planStepIdx = (planStepIdx + delta + chromaticPlan.length) % chromaticPlan.length;
  updateCueBanner();
  await startActivePhrase(delta > 0);
}

function updateLoopBar(stage: LessonStateSnapshot["stage"]) {
  $("loop-step-1").classList.toggle("active", stage === "Contextualize");
  $("loop-step-2").classList.toggle("active", stage === "AudiateBreathe");
  $("loop-step-3").classList.toggle("active", stage === "Sing");
  $("loop-step-4").classList.toggle("active", stage === "Review");
}

// =========================================================================
// STUDIO INSPECTOR
// =========================================================================
async function setInspectorOpen(open: boolean) {
  inspectorOpen = open;
  $("inspector-drawer").classList.toggle("hidden", !open);
  $("btn-toggle-inspector").classList.toggle("active", open);
  if (engineRunning) {
    await invoke("set_inspector_enabled", { enabled: open });
  }
}

function drawHistogramCanvas(bins: number[], meanBias: number) {
  const prep = prepareCanvas($<HTMLCanvasElement>("hist-canvas"));
  if (!prep) return;
  const { ctx, w, h } = prep;

  const maxCount = Math.max(1, ...bins);
  const padB = 18;
  const padT = 8;
  const barW = (w - 16) / bins.length;

  for (let i = 0; i < bins.length; i++) {
    const norm = bins[i] / maxCount;
    const bh = norm * (h - padB - padT);
    const x = 8 + i * barW;
    const y = h - padB - bh;
    const isCenter = i >= 4 && i <= 6;
    ctx.fillStyle = isCenter ? "#34d399" : i >= 2 && i <= 8 ? "#38bdf8" : "#f59e0b";
    ctx.fillRect(x + 2, y, barW - 4, Math.max(2, bh));
  }

  ctx.fillStyle = "#64748b";
  ctx.font = "9.5px monospace";
  ctx.textAlign = "center";
  ctx.fillText("-50", 16, h - 5);
  ctx.fillText("0c", w / 2, h - 5);
  ctx.fillText("+50", w - 16, h - 5);

  const dirKey = meanBias > 2 ? "insp.dir.sharp" : meanBias < -2 ? "insp.dir.flat" : "insp.dir.centered";
  const valStr = `${meanBias >= 0 ? "+" : ""}${meanBias.toFixed(1)}`;
  $("insp-bias-label").textContent = t("insp.bias", { val: valStr, dir: t(dirKey) });
}

function drawFormantPad(ins: InspectorSnapshot) {
  const prep = prepareCanvas($<HTMLCanvasElement>("formant-canvas"));
  if (!prep) return;
  const { ctx, w, h } = prep;

  const xForF2 = (f2: number) => 16 + ((2600 - Math.max(700, Math.min(2600, f2))) / 1900) * (w - 32);
  const yForF1 = (f1: number) => 16 + ((Math.max(240, Math.min(920, f1)) - 240) / 680) * (h - 32);

  const landmarks: [string, number, number][] = [
    ["i", 300, 2250],
    ["e", 530, 1850],
    ["a", 740, 1220],
    ["o", 500, 900],
    ["u", 330, 820],
  ];

  ctx.strokeStyle = "#1f2937";
  ctx.lineWidth = 1;
  ctx.beginPath();
  landmarks.forEach(([, f1, f2], idx) => {
    const x = xForF2(f2);
    const y = yForF1(f1);
    if (idx === 0) ctx.moveTo(x, y);
    else ctx.lineTo(x, y);
  });
  ctx.closePath();
  ctx.stroke();

  ctx.font = "11px monospace";
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  for (const [label, f1, f2] of landmarks) {
    const x = xForF2(f2);
    const y = yForF1(f1);
    ctx.fillStyle = "rgba(56, 189, 248, 0.14)";
    ctx.beginPath();
    ctx.arc(x, y, 11, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = "#94a3b8";
    ctx.fillText(label, x, y);
  }

  if (ins.lpc_active && ins.f1_hz !== null && ins.f2_hz !== null) {
    const x = xForF2(ins.f2_hz);
    const y = yForF1(ins.f1_hz);
    ctx.fillStyle = "rgba(52, 211, 153, 0.3)";
    ctx.beginPath();
    ctx.arc(x, y, 12, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = "#34d399";
    ctx.beginPath();
    ctx.arc(x, y, 5, 0, Math.PI * 2);
    ctx.fill();
  }

  $("insp-vowel-tag").textContent = ins.nearest_vowel ?? "--";
  if (inspectorResTab === "lpc") {
    $("insp-lpc-status").textContent =
      ins.lpc_active && ins.f1_hz && ins.f2_hz
        ? `F1 ${ins.f1_hz.toFixed(0)} Hz · F2 ${ins.f2_hz.toFixed(0)} Hz`
        : currentLang === "es" && ins.lpc_status.startsWith("Paused")
          ? "Pausado arriba de 350 Hz (límite físico LPC)"
          : t("insp.lpcWait");
  } else {
    $("insp-lpc-status").textContent = t("insp.specStatus");
  }
}

function drawSpectrogramCanvas() {
  const prep = prepareCanvas($<HTMLCanvasElement>("spec-canvas"));
  if (!prep) return;
  const { ctx, w, h } = prep;

  const cols = spectrogramHistory.length;
  const maxCols = 120;
  const colW = w / maxCols;
  const startX = w - cols * colW;

  for (let c = 0; c < cols; c++) {
    const bins = spectrogramHistory[c];
    const rowH = h / bins.length;
    const x = startX + c * colW;
    for (let b = 0; b < bins.length; b++) {
      const v = bins[b] / 255;
      if (v < 0.04) continue;
      const y = h - (b + 1) * rowH;
      const r = Math.round(v > 0.72 ? 52 + (v - 0.72) * 580 : 12);
      const g = Math.round(v * 211);
      const bl = Math.round(140 + v * 115);
      ctx.fillStyle = `rgba(${Math.min(255, r)}, ${Math.min(255, g)}, ${Math.min(255, bl)}, ${0.2 + v * 0.8})`;
      ctx.fillRect(x, y, Math.ceil(colW), Math.ceil(rowH));
    }
  }

  // Subtle kHz guides (1k, 2k, 3k, 4k out of 5 kHz)
  ctx.strokeStyle = "rgba(148, 163, 184, 0.22)";
  ctx.setLineDash([3, 3]);
  ctx.font = "9px monospace";
  ctx.fillStyle = "rgba(148, 163, 184, 0.75)";
  ctx.textAlign = "left";
  ctx.textBaseline = "bottom";
  for (let khz = 1; khz <= 4; khz++) {
    const y = h - (khz / 5) * h;
    ctx.beginPath();
    ctx.moveTo(0, y);
    ctx.lineTo(w, y);
    ctx.stroke();
    ctx.fillText(`${khz}k`, 4, y - 1);
  }
  ctx.setLineDash([]);
}

function drawDroneCanvas(rootMidi: number, liveCenterMidi: number | null) {
  const prep = prepareCanvas($<HTMLCanvasElement>("pitch-canvas"));
  if (!prep) return;
  const { ctx, w, h } = prep;

  const minMidi = rootMidi - 2;
  const maxMidi = rootMidi + 14;
  const padL = 52;
  const padR = 16;
  const padT = 18;
  const padB = 22;
  const plotW = w - padL - padR;
  const plotH = h - padT - padB;
  const yFor = (m: number) => padT + ((maxMidi - m) / (maxMidi - minMidi)) * plotH;

  const degrees: [number, string, boolean][] = [
    [0, "1 Root", true],
    [3, "m3", false],
    [4, "3 Maj", false],
    [5, "4th", false],
    [7, "5th", true],
    [10, "m7", false],
    [12, "8 Oct", true],
  ];

  ctx.font = "11px monospace";
  ctx.textBaseline = "middle";
  for (const [semi, label, strong] of degrees) {
    const y = yFor(rootMidi + semi);
    ctx.strokeStyle = strong ? "rgba(56, 189, 248, 0.45)" : "rgba(148, 163, 184, 0.18)";
    ctx.lineWidth = strong ? 1.6 : 1;
    ctx.beginPath();
    ctx.moveTo(padL, y);
    ctx.lineTo(w - padR, y);
    ctx.stroke();

    ctx.fillStyle = strong ? "#bae6fd" : "#64748b";
    ctx.textAlign = "right";
    ctx.fillText(midiToName(rootMidi + semi), padL - 8, y);
    ctx.textAlign = "left";
    ctx.fillText(label, padL + 8, y - 8);
  }

  const maxPts = 180;
  ctx.lineWidth = 3;
  ctx.lineCap = "round";
  let prevX: number | null = null;
  let prevY: number | null = null;
  for (let i = 0; i < dronePitchHistory.length; i++) {
    const m = dronePitchHistory[i];
    if (m === null || m < minMidi || m > maxMidi) {
      prevX = null;
      prevY = null;
      continue;
    }
    const x = padL + (i / maxPts) * plotW;
    const y = yFor(m);
    if (prevX !== null && prevY !== null) {
      ctx.strokeStyle = "#34d399";
      ctx.beginPath();
      ctx.moveTo(prevX, prevY);
      ctx.lineTo(x, y);
      ctx.stroke();
    }
    prevX = x;
    prevY = y;
  }

  if (liveCenterMidi !== null && liveCenterMidi >= minMidi && liveCenterMidi <= maxMidi) {
    const x = padL + (Math.max(0, dronePitchHistory.length - 1) / maxPts) * plotW;
    ctx.fillStyle = "#34d399";
    ctx.beginPath();
    ctx.arc(x, yFor(liveCenterMidi), 6, 0, Math.PI * 2);
    ctx.fill();
  }
}

async function applyDroneConfig(enabled: boolean) {
  droneEnabled = enabled;
  $("drone-pill").textContent = enabled ? midiToName(droneRootMidi) : "OFF";
  $("drone-pill").style.color = enabled ? "var(--emerald)" : "";
  $("btn-drone-toggle").textContent = enabled ? t("drone.stop") : t("drone.start");
  $("btn-drone-toggle").classList.toggle("btn-recording", enabled);
  $("drone-root-val").textContent = midiToName(droneRootMidi);

  if (enabled && !engineRunning) {
    await startEngine(false);
  }
  if (engineRunning) {
    await invoke("set_drone_config", {
      enabled,
      rootMidi: droneRootMidi,
      voicing: droneVoicing,
      gain: droneGain,
    });
  }
  if (!enabled) updateCueBanner();
}

// =========================================================================
// MIDI MELODY PHRASE LOOPER
// =========================================================================
async function loadMelodyPhrases() {
  melodyPhrases = await invoke<MelodyPhrase[]>("list_melody_phrases");
  renderLooperPhraseList();
  if (!selectedMelody && melodyPhrases.length > 0) {
    await selectMelodyPhrase(melodyPhrases[0]);
  }
}

function renderLooperPhraseList() {
  const list = $("looper-phrase-list");
  list.innerHTML = "";
  for (const p of melodyPhrases) {
    const row = document.createElement("div");
    row.className = "ex-item-row";

    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `ex-item ${selectedMelody?.id === p.id ? "active" : ""}`;
    const titleSpan = document.createElement("span");
    titleSpan.className = "ex-item-title";
    titleSpan.textContent = p.title;
    const subSpan = document.createElement("span");
    subSpan.className = "ex-item-sub";
    subSpan.textContent = `${p.total_bars} · ${Math.round(p.default_bpm)} BPM`;
    btn.appendChild(titleSpan);
    btn.appendChild(subSpan);
    btn.addEventListener("click", () => selectMelodyPhrase(p));
    row.appendChild(btn);

    if (p.id.startsWith("custom-")) {
      const del = document.createElement("button");
      del.type = "button";
      del.className = "ex-del-btn";
      del.title = t("lp.deleteCustom");
      del.textContent = "✕";
      del.addEventListener("click", async () => {
        try {
          await invoke("delete_melody_phrase", { phraseId: p.id });
          if (selectedMelody?.id === p.id) selectedMelody = null;
          await loadMelodyPhrases();
        } catch (err) {
          setStatus(`${err}`);
        }
      });
      row.appendChild(del);
    }

    list.appendChild(row);
  }
}

async function selectMelodyPhrase(p: MelodyPhrase) {
  if (looperTimerId !== null) {
    clearTimeout(looperTimerId);
    looperTimerId = null;
  }
  looperRunning = false;
  selectedMelody = p;
  looperStartBar = 1;
  looperEndBar = Math.min(2, p.total_bars);
  looperBpm = Math.round(p.default_bpm);
  looperTranspose = 0;

  $<HTMLInputElement>("looper-bpm").value = String(looperBpm);
  $("looper-bpm-val").textContent = `${looperBpm} BPM`;
  $<HTMLInputElement>("looper-transpose").value = "0";
  $("looper-transpose-val").textContent = "0 st";

  populateBarSelectors(p.total_bars);
  renderLooperPhraseList();
  await updateLooperPreview();
}

function populateBarSelectors(totalBars: number) {
  const sSel = $<HTMLSelectElement>("loop-start-bar");
  const eSel = $<HTMLSelectElement>("loop-end-bar");
  sSel.innerHTML = "";
  eSel.innerHTML = "";

  for (let b = 1; b <= totalBars; b++) {
    const o1 = document.createElement("option");
    o1.value = String(b);
    o1.textContent = t("lp.bar", { n: b });
    if (b === looperStartBar) o1.selected = true;
    sSel.appendChild(o1);

    const o2 = document.createElement("option");
    o2.value = String(b);
    o2.textContent = t("lp.bar", { n: b });
    if (b === looperEndBar) o2.selected = true;
    eSel.appendChild(o2);
  }
}

async function updateLooperPreview() {
  if (!selectedMelody) return;
  looperEndBar = Math.max(looperStartBar, Math.min(looperStartBar + 3, looperEndBar));
  $<HTMLSelectElement>("loop-end-bar").value = String(looperEndBar);

  const [spec, root] = await invoke<[ExerciseSpec, number]>("preview_melody_slice", {
    phraseId: selectedMelody.id,
    startBar: looperStartBar,
    endBar: looperEndBar,
    transposeSemitones: looperTranspose,
  });
  looperActiveSpec = spec;
  looperActiveRoot = root;

  const rangeStr = t("lp.barsRange", { a: looperStartBar, b: looperEndBar });
  $("looper-title").textContent = selectedMelody.title;
  $("looper-sub").textContent = `${rangeStr} · ${t("lp.guideFader")}: ${Math.round(looperGuideLevel * 100)}%`;
  $("looper-range-badge").textContent = `${rangeStr} (${spec.sing_beats} · ${midiToName(root)})`;
}

async function triggerLooperRun() {
  if (!selectedMelody) return;
  if (!engineRunning) {
    await startEngine(false);
    if (!engineRunning) return;
  }
  looperRunning = true;
  looperLastStage = "Contextualize";
  const [spec, root] = await invoke<[ExerciseSpec, number]>("start_melody_loop", {
    phraseId: selectedMelody.id,
    startBar: looperStartBar,
    endBar: looperEndBar,
    transposeSemitones: looperTranspose,
    bpm: looperBpm,
    breathBeats: 2,
    guideLevel: looperGuideLevel,
  });
  looperActiveSpec = spec;
  looperActiveRoot = root;
}

// =========================================================================
// OFFLINE VOICE JOURNAL
// =========================================================================
async function saveCurrentTakeToJournal(source: "studio" | "looper") {
  if (!engineRunning) return;
  const spec = source === "studio" ? selectedExercise : looperActiveSpec;
  const fb = source === "studio" ? latestFeedback : looperFeedback;
  if (!spec) return;

  const bpm = source === "studio" ? studioBpm : looperBpm;
  const keyName =
    source === "studio" ? activeChromaticStep().key_name : midiToName(looperActiveRoot);
  const singSecs = (spec.sing_beats * 60.0) / bpm;

  const entry: JournalEntry = {
    id: "",
    timestamp_unix: 0,
    exercise_id: spec.id,
    exercise_title: exCopy(spec).title,
    key_name: keyName,
    bpm,
    corridor_percent: fb?.corridor_percent ?? 0,
    smoothness_percent: fb?.smoothness_percent ?? 0,
    mean_abs_cents: fb?.mean_abs_cents ?? 0,
    vibrato_rate_hz: fb?.avg_vibrato_rate_hz ?? 0,
    vibrato_extent_cents: fb?.avg_vibrato_extent_cents ?? 0,
    notes: "",
    wav_filename: null,
    duration_secs: singSecs,
  };

  try {
    const saved = await invoke<JournalEntry>("save_journal_take", {
      entry,
      durationSecs: Math.max(2.0, Math.min(25.0, singSecs + 0.3)),
    });
    setStatus(
      currentLang === "es"
        ? `Guardado "${saved.exercise_title}" (${saved.key_name}) en tu Diario local.`
        : `Saved "${saved.exercise_title}" (${saved.key_name}) to your offline Journal.`
    );
  } catch (err) {
    setStatus(`${err}`);
  }
}

async function refreshJournalUI() {
  try {
    const [dir, entries] = await Promise.all([
      invoke<string>("get_journal_dir"),
      invoke<JournalEntry[]>("list_journal_entries"),
    ]);
    $("journal-path-pill").textContent = `OFFLINE: ${dir}`;
    $("j-stat-count").textContent = String(entries.length);

    if (entries.length > 0) {
      const avgCorr = entries.reduce((acc, e) => acc + e.corridor_percent, 0) / entries.length;
      const avgCents = entries.reduce((acc, e) => acc + e.mean_abs_cents, 0) / entries.length;
      $("j-stat-corridor").textContent = `${Math.round(avgCorr)}%`;
      $("j-stat-cents").textContent = `±${avgCents.toFixed(1)} c`;
    } else {
      $("j-stat-corridor").textContent = "--";
      $("j-stat-cents").textContent = "--";
    }

    const list = $("journal-list");
    list.innerHTML = "";
    if (entries.length === 0) {
      list.innerHTML = `<div class="empty-state">${t("jn.empty")}</div>`;
      return;
    }

    for (const e of entries) {
      const card = document.createElement("div");
      card.className = "journal-entry";
      const dateStr = new Date(e.timestamp_unix * 1000).toLocaleString(
        currentLang === "es" ? "es-MX" : "en-US"
      );
      const vibText = e.vibrato_rate_hz > 0 ? ` · Vib ${e.vibrato_rate_hz.toFixed(1)} Hz` : "";

      const top = document.createElement("div");
      top.className = "journal-entry-top";

      const info = document.createElement("div");
      const titleEl = document.createElement("div");
      titleEl.className = "journal-entry-title";
      titleEl.textContent = e.exercise_title;
      const metaEl = document.createElement("div");
      metaEl.className = "journal-entry-meta mono";
      metaEl.textContent = `${dateStr} · ${e.key_name} · ${Math.round(e.bpm)} BPM · ${Math.round(e.corridor_percent)}%${vibText}`;
      info.appendChild(titleEl);
      info.appendChild(metaEl);

      const actions = document.createElement("div");
      actions.className = "journal-entry-actions";
      const playBtn = document.createElement("button");
      playBtn.className = "btn btn-secondary btn-play-take";
      playBtn.type = "button";
      playBtn.disabled = !e.wav_filename;
      playBtn.textContent = t("jn.play", { s: e.duration_secs.toFixed(1) });

      const delBtn = document.createElement("button");
      delBtn.className = "btn btn-ghost btn-del-take";
      delBtn.type = "button";
      delBtn.textContent = t("jn.delete");
      actions.appendChild(playBtn);
      actions.appendChild(delBtn);

      top.appendChild(info);
      top.appendChild(actions);

      const noteInput = document.createElement("input");
      noteInput.className = "journal-note-input";
      noteInput.type = "text";
      noteInput.placeholder = t("jn.notePlaceholder");
      noteInput.value = e.notes;

      card.appendChild(top);
      card.appendChild(noteInput);

      playBtn.addEventListener("click", async () => {
        try {
          if (!engineRunning) await startEngine(false);
          await invoke("play_journal_take", { id: e.id });
        } catch (err) {
          setStatus(`${err}`);
        }
      });

      delBtn.addEventListener("click", async () => {
        await invoke("delete_journal_entry", { id: e.id });
        await refreshJournalUI();
      });

      noteInput.addEventListener("change", async () => {
        await invoke("update_journal_notes", { id: e.id, notes: noteInput.value });
      });

      list.appendChild(card);
    }
  } catch (err) {
    setStatus(`${err}`);
  }
}

// =========================================================================
// 60 FPS POLLING LOOP
// =========================================================================
async function pollLoop(now = performance.now()) {
  if (document.hidden || now - lastPollMs < 16) {
    requestAnimationFrame(pollLoop);
    return;
  }
  lastPollMs = now;

  if (engineRunning && appMode !== "journal") {
    try {
      const tSnap = await invoke<TelemetrySnapshot>("get_telemetry");
      activeProfilerStage = tSnap.profiler_stage;

      if (tSnap.stream_error) {
        $("disconnect-banner").classList.remove("hidden");
        $("disconnect-detail").textContent = tSnap.stream_error;
        const pill = $("btn-open-setup");
        pill.className = "pill pill-btn pill-warn";
      }

      if (appMode === "setup") {
        updateProfilerButtons();
        const badge = $("step-live-badge");
        if (tSnap.is_voiced && tSnap.frequency_hz) {
          badge.classList.remove("hidden");
          badge.textContent = `${tSnap.note_name} · ${tSnap.frequency_hz.toFixed(0)} Hz`;
        } else {
          badge.classList.add("hidden");
        }

        if (currentStep === 0) {
          $("step1-dbfs").textContent = `${tSnap.rms_dbfs.toFixed(1)} dBFS`;
          $("step1-note-check").textContent = tSnap.is_voiced
            ? t("s1.heard", { note: tSnap.note_name })
            : t("s1.listening");
          drawMeter("meter-step1", tSnap.rms_dbfs, tSnap.is_voiced, false);
        }
        if (currentStep === 1) {
          $("step2-dbfs").textContent = `${tSnap.rms_dbfs.toFixed(1)} dBFS`;
          drawMeter("meter-step2", tSnap.rms_dbfs, tSnap.is_voiced, true);
        }
        if (tSnap.noise_floor_result) {
          const nf = tSnap.noise_floor_result;
          const nfKey = `${nf.p95_dbfs.toFixed(2)}:${nf.recommended_gate_dbfs.toFixed(2)}`;
          if (nfKey !== lastNoiseFloorKey) {
            lastNoiseFloorKey = nfKey;
            noiseGateDbfs = nf.recommended_gate_dbfs;
            $<HTMLInputElement>("slider-gate").value = nf.recommended_gate_dbfs.toFixed(1);
            $("gate-val").textContent = `${nf.recommended_gate_dbfs.toFixed(1)} dBFS`;
          }
          const el = $("res-noise");
          el.classList.remove("hidden");
          el.className = "result-banner ok";
          el.textContent = t("s2.done", {
            p95: nf.p95_dbfs.toFixed(1),
            gate: nf.recommended_gate_dbfs.toFixed(1),
          });
          if (!completedSteps.has(1)) {
            completedSteps.add(1);
            updateStepperUI();
          }
        }
        if (tSnap.bleed_result) {
          const bl = tSnap.bleed_result;
          const el = $("res-bleed");
          el.classList.remove("hidden");
          el.className = `result-banner ${bl.bleed_detected ? "warn" : "ok"}`;
          el.textContent = bl.bleed_detected
            ? t("s3.warn", { db: bl.bleed_delta_db.toFixed(1) })
            : t("s3.ok", { db: bl.bleed_delta_db.toFixed(1) });
          if (!completedSteps.has(2)) {
            completedSteps.add(2);
            updateStepperUI();
          }
        }
        if (tSnap.latency_result) {
          const lr = tSnap.latency_result;
          const latKey = `${lr.rtt_samples}:${lr.locked}:${lr.dry_monitor_allowed}`;
          const el = $("res-latency");
          el.classList.remove("hidden");
          if (lr.locked) {
            if (latKey !== lastLatencyKey) {
              lastLatencyKey = latKey;
              dryMonitorAllowed = lr.dry_monitor_allowed;
              updateMonitorButtons();
            }
            el.className = "result-banner ok";
            el.textContent = lr.dry_monitor_allowed
              ? t("s4.lockedDry", { ms: lr.rtt_ms.toFixed(1) })
              : t("s4.lockedSafe", { ms: lr.rtt_ms.toFixed(1) });
            if (lastAppliedRtt !== lr.rtt_samples) {
              lastAppliedRtt = lr.rtt_samples;
              await invoke("apply_latency_calibration", {
                rttSamples: lr.rtt_samples,
                rttMs: lr.rtt_ms,
                dryAllowed: lr.dry_monitor_allowed,
              });
            }
            if (!completedSteps.has(3)) {
              completedSteps.add(3);
              updateStepperUI();
            }
          } else {
            el.className = "result-banner warn";
            el.textContent = t("s4.retry");
          }
        }

        const spPct = Math.min(100, Math.round((tSnap.profiler_speaking_samples / TARGET_FRAMES) * 100));
        $("prog-speaking").style.width = `${spPct}%`;
        $("cnt-speaking").textContent =
          tSnap.profiler_speaking_samples >= TARGET_FRAMES
            ? t("prof.captured")
            : t("prof.frames", { n: tSnap.profiler_speaking_samples, target: TARGET_FRAMES });
        if (tSnap.profiler_speaking_samples >= TARGET_FRAMES && !completedSteps.has(4)) {
          completedSteps.add(4);
          if (activeProfilerStage === "Speaking") await invoke("set_profiler_stage", { stage: "Idle" });
          updateStepperUI();
        }
        if (currentStep === 4) {
          $("step5-note").textContent = tSnap.is_voiced ? tSnap.note_name : "--";
          $("step5-hz").textContent = tSnap.frequency_hz
            ? `${tSnap.frequency_hz.toFixed(1)} Hz`
            : activeProfilerStage === "Speaking"
              ? t("s5.active")
              : t("s5.prompt");
        }

        const lowPct = Math.min(100, Math.round((tSnap.profiler_low_samples / TARGET_FRAMES) * 100));
        $("prog-low").style.width = `${lowPct}%`;
        $("cnt-low").textContent =
          tSnap.profiler_low_samples >= TARGET_FRAMES
            ? t("prof.captured")
            : t("prof.frames", { n: tSnap.profiler_low_samples, target: TARGET_FRAMES });
        if (tSnap.profiler_low_samples >= TARGET_FRAMES && !completedSteps.has(5)) {
          completedSteps.add(5);
          if (activeProfilerStage === "LowRange") await invoke("set_profiler_stage", { stage: "Idle" });
          updateStepperUI();
        }
        if (currentStep === 5) {
          $("step6-note").textContent = tSnap.is_voiced ? tSnap.note_name : "--";
          $("step6-hz").textContent = tSnap.frequency_hz
            ? `${tSnap.frequency_hz.toFixed(1)} Hz`
            : activeProfilerStage === "LowRange"
              ? t("s6.active")
              : t("s6.prompt");
        }

        const highPct = Math.min(100, Math.round((tSnap.profiler_high_samples / TARGET_FRAMES) * 100));
        $("prog-high").style.width = `${highPct}%`;
        $("cnt-high").textContent =
          tSnap.profiler_high_samples >= TARGET_FRAMES
            ? t("prof.captured")
            : t("prof.frames", { n: tSnap.profiler_high_samples, target: TARGET_FRAMES });
        if (tSnap.profiler_high_samples >= TARGET_FRAMES && !completedSteps.has(6)) {
          completedSteps.add(6);
          if (activeProfilerStage === "HighRange") await invoke("set_profiler_stage", { stage: "Idle" });
          updateStepperUI();
        }
        if (currentStep === 6) {
          $("step7-note").textContent = tSnap.is_voiced ? tSnap.note_name : "--";
          $("step7-hz").textContent = tSnap.frequency_hz
            ? `${tSnap.frequency_hz.toFixed(1)} Hz`
            : activeProfilerStage === "HighRange"
              ? t("s7.active")
              : t("s7.prompt");
          $("step7-yell-warn").classList.toggle("hidden", !tSnap.yelling_reflex_flagged);
        }

        if (tSnap.vocal_profile && !latestProfile) {
          latestProfile = tSnap.vocal_profile;
          renderProfileSummary(latestProfile);
        }
        if (currentStep === 7) drawRangeMap(latestProfile, tSnap.center_midi);
      } else if (appMode === "studio") {
        const lesson = await invoke<LessonStateSnapshot>("get_lesson_state");
        updateLoopBar(lesson.stage);
        const step = activeChromaticStep();
        const hideTrace = blindMode && lesson.stage === "Sing";
        if (tSnap.drone_active && lesson.stage === "Idle") {
          dronePitchHistory.push(tSnap.center_midi);
          if (dronePitchHistory.length > 180) dronePitchHistory.shift();
          $("studio-ex-title").textContent = t("drone.canvasTitle");
          $("studio-ex-tip").textContent = t("drone.canvasTip");
          $("studio-key-label").textContent = `${midiToName(tSnap.drone_root_midi)} · ${droneVoicing}`;
          $("studio-phonetic").textContent = tSnap.is_voiced
            ? `${tSnap.note_name} (${tSnap.cents_from_nearest >= 0 ? "+" : ""}${tSnap.cents_from_nearest.toFixed(0)} c)`
            : "--";
          $("canvas-overlay").classList.add("hidden");
          drawDroneCanvas(tSnap.drone_root_midi, tSnap.center_midi);
        } else {
          if (droneEnabled && !tSnap.drone_active) {
            droneEnabled = false;
            $("drone-pill").textContent = "OFF";
            $("drone-pill").style.color = "";
            $("btn-drone-toggle").textContent = t("drone.start");
            $("btn-drone-toggle").classList.remove("btn-recording");
            updateCueBanner();
          }
          const root = lesson.stage === "Idle" ? step.root_midi : lesson.root_midi;
          drawCorridorCanvas("pitch-canvas", selectedExercise, root, lesson, tSnap.center_midi, hideTrace);
        }

        const overlay = $("canvas-overlay");
        if (lesson.stage === "Contextualize" && selectedExercise) {
          overlay.classList.remove("hidden");
          $("overlay-title").textContent =
            selectedExercise.category === "CallAndResponse"
              ? t("ov.listenMotif")
              : t("ov.listenChord");
          $("overlay-sub").textContent = t("ov.keySub", { key: step.key_name });
        } else if (lesson.stage === "AudiateBreathe") {
          overlay.classList.remove("hidden");
          $("overlay-title").textContent = isBeginner() ? t("ov.breatheB") : t("ov.breatheS");
          $("overlay-sub").textContent = t("ov.beatSub", {
            i: lesson.breath_beat_num,
            n: lesson.breath_beats,
          });
        } else if (hideTrace && selectedExercise) {
          overlay.classList.remove("hidden");
          $("overlay-title").textContent = `"${exCopy(selectedExercise).phonetic}"`;
          $("overlay-sub").textContent = t("ov.blindSub");
        } else {
          overlay.classList.add("hidden");
        }

        if (lesson.stage === "Review" && lastLessonStage !== "Review") {
          if (lesson.feedback) renderFeedback(lesson.feedback);
          if (autoMirror && !autoMirrorTriggeredForRun && selectedExercise) {
            autoMirrorTriggeredForRun = true;
            const singSecs = (selectedExercise.sing_beats * 60.0) / studioBpm;
            await invoke("replay_vocal_mirror", {
              durationSecs: Math.max(1.5, Math.min(20.0, singSecs + 0.3)),
              preferLastPhrase: true,
            });
          }
        }
        lastLessonStage = lesson.stage;

        if (inspectorOpen) {
          const ins = await invoke<InspectorSnapshot>("get_inspector_state");
          $("insp-vib-rate").textContent =
            ins.vibrato_rate_hz > 0 ? `${ins.vibrato_rate_hz.toFixed(1)} Hz` : "-- Hz";
          $("insp-vib-extent").textContent = `±${ins.vibrato_extent_cents.toFixed(0)} c`;
          $("insp-hnr-val").textContent = t("insp.clarity", { db: ins.relative_hnr_db.toFixed(1) });
          $("insp-hnr-bar").style.width = `${Math.min(100, (ins.relative_hnr_db / 28.0) * 100)}%`;
          drawHistogramCanvas(ins.cent_histogram, ins.mean_bias_cents);
          if (ins.spectrum_bins && ins.spectrum_bins.length > 0) {
            spectrogramHistory.push(ins.spectrum_bins);
            if (spectrogramHistory.length > 120) spectrogramHistory.shift();
          }
          if (inspectorResTab === "lpc") {
            drawFormantPad(ins);
          } else {
            drawSpectrogramCanvas();
            $("insp-lpc-status").textContent = t("insp.specStatus");
          }

          if (ins.onset_count > 0 && ins.last_onset_timing_ms !== null) {
            const lastMs = ins.last_onset_timing_ms;
            $("insp-timing-last").textContent = `${lastMs >= 0 ? "+" : ""}${lastMs.toFixed(0)} ms`;
            const pct = Math.max(4, Math.min(96, 50 + (lastMs / 150) * 46));
            $("insp-timing-dot").style.left = `${pct}%`;
            const meanMs = ins.mean_onset_timing_ms;
            const dirKey =
              meanMs < -12
                ? "insp.timingEarly"
                : meanMs > 18
                  ? "insp.timingLate"
                  : "insp.timingOnBeat";
            $("insp-timing-mean").textContent = t("insp.timingMean", {
              val: `${meanMs >= 0 ? "+" : ""}${meanMs.toFixed(0)}`,
              dir: t(dirKey),
              n: ins.onset_count,
            });
          } else {
            $("insp-timing-last").textContent = "-- ms";
            $("insp-timing-dot").style.left = "50%";
            $("insp-timing-mean").textContent = t("insp.timingIdle");
          }
        }
      } else if (appMode === "looper") {
        const lesson = await invoke<LessonStateSnapshot>("get_lesson_state");
        drawCorridorCanvas(
          "looper-canvas",
          looperActiveSpec,
          looperActiveRoot,
          lesson,
          tSnap.center_midi,
          false
        );

        const ov = $("looper-overlay");
        if (lesson.stage === "Contextualize") {
          ov.classList.remove("hidden");
          $("looper-overlay-title").textContent = t("ov.listenChord");
          $("looper-overlay-sub").textContent = t("ov.keySub", { key: midiToName(looperActiveRoot) });
        } else if (lesson.stage === "AudiateBreathe") {
          ov.classList.remove("hidden");
          $("looper-overlay-title").textContent = t("ov.breatheB");
          $("looper-overlay-sub").textContent = t("ov.beatSub", {
            i: lesson.breath_beat_num,
            n: lesson.breath_beats,
          });
        } else {
          ov.classList.add("hidden");
        }

        if (lesson.stage === "Review" && looperLastStage !== "Review") {
          if (lesson.feedback) {
            looperFeedback = lesson.feedback;
            $("looper-fb-headline").textContent = localizeHeadline(lesson.feedback.headline);
            $("looper-fb-corr").textContent = `${Math.round(lesson.feedback.corridor_percent)}%`;
            $("looper-fb-cents").textContent =
              lesson.feedback.evaluated_frames > 0
                ? `±${lesson.feedback.mean_abs_cents.toFixed(0)} c`
                : "--";
          }
          if (looperRunning && looperContinuous) {
            if (looperTimerId !== null) clearTimeout(looperTimerId);
            looperTimerId = window.setTimeout(() => {
              looperTimerId = null;
              if (appMode === "looper" && looperRunning) triggerLooperRun();
            }, 650);
          }
        }
        looperLastStage = lesson.stage;
      }
    } catch {
      // Ignore transient poll errors
    }
  } else if (!engineRunning && dirtyStaticCanvas) {
    dirtyStaticCanvas = false;
    if (appMode === "setup" && currentStep === 7) {
      drawRangeMap(latestProfile, null);
    } else if (appMode === "studio" && selectedExercise) {
      const emptyLesson: LessonStateSnapshot = {
        stage: "Idle",
        exercise_id: null,
        root_midi: activeChromaticStep().root_midi,
        bpm: studioBpm,
        context_beats: 2,
        breath_beats: studioBreathBeats,
        sing_beats: selectedExercise.sing_beats,
        elapsed_beats: 0,
        sing_beat: -4,
        breath_beat_num: 0,
        trace: [],
        feedback: null,
      };
      drawCorridorCanvas(
        "pitch-canvas",
        selectedExercise,
        activeChromaticStep().root_midi,
        emptyLesson,
        null,
        false
      );
    }
  }
  requestAnimationFrame(pollLoop);
}

// =========================================================================
// WIRE EVENTS
// =========================================================================
function wireEvents() {
  $("lang-en").addEventListener("click", () => setLanguage("en"));
  $("lang-es").addEventListener("click", () => setLanguage("es"));
  $("exp-beginner").addEventListener("click", () => setExperienceMode("beginner"));
  $("exp-studio").addEventListener("click", () => setExperienceMode("studio"));
  $("btn-open-setup").addEventListener("click", () => setAppMode("setup"));

  $("mode-studio").addEventListener("click", () => setAppMode("studio"));
  $("mode-looper").addEventListener("click", () => setAppMode("looper"));
  $("mode-journal").addEventListener("click", () => setAppMode("journal"));

  $("btn-quick-connect").addEventListener("click", () => startEngine(true));
  $("btn-quick-change").addEventListener("click", () => {
    setAppMode("setup");
    goToStep(0);
  });
  $("btn-disconnect-reconnect").addEventListener("click", async () => {
    await refreshDevices();
    await startEngine(false);
  });
  $("btn-disconnect-setup").addEventListener("click", async () => {
    await setAppMode("setup");
    await goToStep(0);
  });
  window.addEventListener("resize", () => {
    dirtyStaticCanvas = true;
  });

  $("btn-guided-start").addEventListener("click", startGuidedSession);
  $("btn-guided-next").addEventListener("click", advanceGuidedExercise);

  $("btn-refresh-devices").addEventListener("click", refreshDevices);
  $("btn-start-engine").addEventListener("click", () => startEngine(true));
  $("btn-step1-chord").addEventListener("click", () => {
    if (engineRunning) invoke("play_i_chord", { rootMidi: 60, durationBeats: 2.0, bpm: 92.0 });
  });

  $("btn-cal-noise").addEventListener("click", async () => {
    if (!engineRunning) return;
    lastNoiseFloorKey = "";
    const el = $("res-noise");
    el.classList.remove("hidden");
    el.className = "result-banner";
    el.textContent = t("s2.measuring");
    await invoke("start_noise_floor_calibration");
  });

  $<HTMLInputElement>("slider-gate").addEventListener("input", async (e) => {
    noiseGateDbfs = parseFloat((e.target as HTMLInputElement).value);
    $("gate-val").textContent = `${noiseGateDbfs.toFixed(1)} dBFS`;
    if (engineRunning) await invoke("set_noise_gate", { gateDbfs: noiseGateDbfs });
  });

  $("btn-cal-bleed").addEventListener("click", async () => {
    if (!engineRunning) return;
    if (bleedTimerId !== null) clearTimeout(bleedTimerId);
    const el = $("res-bleed");
    el.classList.remove("hidden");
    el.className = "result-banner";
    el.textContent = t("s3.p1");
    await invoke("start_bleed_baseline");
    bleedTimerId = window.setTimeout(async () => {
      bleedTimerId = null;
      if (!engineRunning || appMode !== "setup" || currentStep !== 2) return;
      el.textContent = t("s3.p2");
      await invoke("run_bleed_playback_test");
    }, 1150);
  });

  $("btn-cal-latency").addEventListener("click", async () => {
    if (!engineRunning) return;
    lastLatencyKey = "";
    const el = $("res-latency");
    el.classList.remove("hidden");
    el.className = "result-banner";
    el.textContent = t("s4.measuring");
    await invoke("start_latency_chirp_test");
  });

  $("btn-test-mirror").addEventListener("click", () => {
    if (engineRunning) {
      invoke("replay_vocal_mirror", { durationSecs: 4.0, preferLastPhrase: false });
    }
  });

  document.querySelectorAll("#monitor-mode-group .seg-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const mode = btn.getAttribute("data-mode") as "Off" | "ComfortReverbOnly" | "DryAndReverb";
      setMonitoringMode(mode);
    });
  });

  $("btn-prof-speaking").addEventListener("click", () => toggleProfilerStage("Speaking"));
  $("btn-prof-low").addEventListener("click", () => toggleProfilerStage("LowRange"));
  $("btn-prof-high").addEventListener("click", () => toggleProfilerStage("HighRange"));

  $("btn-prof-reset").addEventListener("click", async () => {
    latestProfile = null;
    completedSteps.delete(4);
    completedSteps.delete(5);
    completedSteps.delete(6);
    completedSteps.delete(7);
    $("prof-archetype").textContent = t("s8.unprofiled");
    $("stat-speaking").textContent = "--";
    $("stat-range").textContent = "--";
    $("stat-bridge").textContent = "--";
    if (engineRunning) await invoke("clear_profiler");
    goToStep(4);
  });

  $("btn-enter-studio").addEventListener("click", () => setAppMode("studio"));

  const onPassaggioChange = () => {
    const low = parseFloat($<HTMLInputElement>("slider-pass-low").value);
    const high = Math.max(low + 1.0, parseFloat($<HTMLInputElement>("slider-pass-high").value));
    $("pass-low-val").textContent = midiToName(low);
    $("pass-high-val").textContent = midiToName(high);
    if (latestProfile) {
      latestProfile.passaggio_low_midi = low;
      latestProfile.passaggio_high_midi = high;
      $("stat-bridge").textContent = `${midiToName(low)} – ${midiToName(high)}`;
      invoke("save_vocal_profile", { profile: latestProfile });
    }
  };
  $<HTMLInputElement>("slider-pass-low").addEventListener("input", onPassaggioChange);
  $<HTMLInputElement>("slider-pass-high").addEventListener("input", onPassaggioChange);

  $("btn-audition-bridge").addEventListener("click", () => {
    if (!engineRunning) return;
    const low = Math.round(parseFloat($<HTMLInputElement>("slider-pass-low").value));
    const high = Math.round(parseFloat($<HTMLInputElement>("slider-pass-high").value));
    invoke("play_note_preview", { key: low });
    setTimeout(() => invoke("play_note_preview", { key: high }), 550);
  });

  $("btn-prev").addEventListener("click", () => goToStep(currentStep - 1));
  $("btn-skip").addEventListener("click", () => goToStep(currentStep + 1));
  $("btn-next").addEventListener("click", () => {
    if (currentStep < STEP_META.length - 1) goToStep(currentStep + 1);
    else setAppMode("studio");
  });

  $<HTMLInputElement>("studio-bpm").addEventListener("input", (e) => {
    studioBpm = parseInt((e.target as HTMLInputElement).value, 10);
    $("studio-bpm-val").textContent = `${studioBpm} BPM`;
  });

  $<HTMLInputElement>("studio-guide-fader").addEventListener("input", (e) => {
    const pct = parseInt((e.target as HTMLInputElement).value, 10);
    studioGuideLevel = pct / 100.0;
    $("studio-guide-val").textContent = `${pct}%`;
  });

  document.querySelectorAll("#breath-seg .mini-seg-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      studioBreathBeats = Number(btn.getAttribute("data-beats"));
      document.querySelectorAll("#breath-seg .mini-seg-btn").forEach((b) => {
        b.classList.toggle("active", b === btn);
      });
    });
  });

  $<HTMLInputElement>("toggle-blind").addEventListener("change", (e) => {
    blindMode = (e.target as HTMLInputElement).checked;
  });
  $<HTMLInputElement>("toggle-auto-mirror").addEventListener("change", (e) => {
    autoMirror = (e.target as HTMLInputElement).checked;
  });

  $("btn-studio-play").addEventListener("click", () => startActivePhrase(false));
  $("btn-studio-stop").addEventListener("click", async () => {
    if (engineRunning) await invoke("stop_exercise_step");
  });
  $("btn-studio-mirror").addEventListener("click", async () => {
    if (!engineRunning || !selectedExercise) return;
    const singSecs = (selectedExercise.sing_beats * 60.0) / studioBpm;
    await invoke("replay_vocal_mirror", {
      durationSecs: Math.max(2.0, Math.min(20.0, singSecs + 0.3)),
      preferLastPhrase: true,
    });
  });
  $("btn-studio-save-take").addEventListener("click", () => saveCurrentTakeToJournal("studio"));
  $("btn-key-prev").addEventListener("click", () => stepChromaticKey(-1));
  $("btn-key-next").addEventListener("click", () => stepChromaticKey(1));

  $("btn-toggle-inspector").addEventListener("click", () => setInspectorOpen(!inspectorOpen));
  $("btn-close-inspector").addEventListener("click", () => setInspectorOpen(false));
  $("btn-insp-tab-lpc").addEventListener("click", () => {
    inspectorResTab = "lpc";
    $("btn-insp-tab-lpc").classList.add("active");
    $("btn-insp-tab-spec").classList.remove("active");
    $("formant-canvas").classList.remove("hidden");
    $("spec-canvas").classList.add("hidden");
  });
  $("btn-insp-tab-spec").addEventListener("click", () => {
    inspectorResTab = "spec";
    $("btn-insp-tab-spec").classList.add("active");
    $("btn-insp-tab-lpc").classList.remove("active");
    $("spec-canvas").classList.remove("hidden");
    $("formant-canvas").classList.add("hidden");
    drawSpectrogramCanvas();
  });

  $("btn-drone-toggle").addEventListener("click", () => applyDroneConfig(!droneEnabled));
  $("btn-drone-prev").addEventListener("click", () => {
    droneRootMidi = Math.max(36, droneRootMidi - 1);
    $("drone-root-val").textContent = midiToName(droneRootMidi);
    if (droneEnabled) applyDroneConfig(true);
  });
  $("btn-drone-next").addEventListener("click", () => {
    droneRootMidi = Math.min(72, droneRootMidi + 1);
    $("drone-root-val").textContent = midiToName(droneRootMidi);
    if (droneEnabled) applyDroneConfig(true);
  });
  document.querySelectorAll("#drone-voicing-seg .seg-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      droneVoicing = btn.getAttribute("data-voicing") as "WarmFifth" | "Tanpura" | "OctaveRoot";
      document.querySelectorAll("#drone-voicing-seg .seg-btn").forEach((b) => {
        b.classList.toggle("active", b === btn);
      });
      if (droneEnabled) applyDroneConfig(true);
    });
  });
  $<HTMLInputElement>("drone-gain").addEventListener("input", (e) => {
    const pct = parseInt((e.target as HTMLInputElement).value, 10);
    droneGain = pct / 100.0;
    $("drone-gain-val").textContent = `${pct}%`;
    if (droneEnabled) applyDroneConfig(true);
  });

  $<HTMLInputElement>("input-pack-file").addEventListener("change", async (e) => {
    const file = (e.target as HTMLInputElement).files?.[0];
    if (!file) return;
    try {
      const jsonText = await file.text();
      const pack = await invoke<ExercisePack>("import_exercise_pack", { jsonText });
      await loadExercises();
      setStatus(t("pack.loaded", { name: pack.name, n: pack.exercises.length }));
    } catch (err) {
      setStatus(`${err}`);
    } finally {
      (e.target as HTMLInputElement).value = "";
    }
  });
  $("btn-pack-template").addEventListener("click", async () => {
    const json = await invoke<string>("get_exercise_pack_template");
    const blob = new Blob([json], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = "cowssitura-pack-template.json";
    a.click();
    URL.revokeObjectURL(url);
  });
  $("btn-reset-hist").addEventListener("click", async () => {
    if (engineRunning) await invoke("reset_inspector_histogram");
  });

  $<HTMLInputElement>("input-midi-file").addEventListener("change", async (e) => {
    const file = (e.target as HTMLInputElement).files?.[0];
    if (!file) return;
    try {
      const buf = new Uint8Array(await file.arrayBuffer());
      const ext = file.name.split(".").pop()?.toLowerCase() ?? "mid";
      const imported = await invoke<MelodyPhrase>("import_phrase_file", {
        title: file.name.replace(/\.(mid|midi|musicxml|xml)$/i, ""),
        ext,
        bytes: Array.from(buf),
      });
      await loadMelodyPhrases();
      await selectMelodyPhrase(imported);
    } catch (err) {
      setStatus(`${err}`);
    } finally {
      (e.target as HTMLInputElement).value = "";
    }
  });

  $<HTMLSelectElement>("loop-start-bar").addEventListener("change", (e) => {
    looperStartBar = Number((e.target as HTMLSelectElement).value);
    if (looperEndBar < looperStartBar) looperEndBar = looperStartBar;
    updateLooperPreview();
  });
  $<HTMLSelectElement>("loop-end-bar").addEventListener("change", (e) => {
    looperEndBar = Number((e.target as HTMLSelectElement).value);
    updateLooperPreview();
  });
  $<HTMLInputElement>("looper-guide-fader").addEventListener("input", (e) => {
    const pct = parseInt((e.target as HTMLInputElement).value, 10);
    looperGuideLevel = pct / 100.0;
    $("looper-guide-val").textContent = `${pct}%`;
    updateLooperPreview();
  });
  $<HTMLInputElement>("looper-bpm").addEventListener("input", (e) => {
    looperBpm = parseInt((e.target as HTMLInputElement).value, 10);
    $("looper-bpm-val").textContent = `${looperBpm} BPM`;
  });
  $<HTMLInputElement>("looper-transpose").addEventListener("input", (e) => {
    looperTranspose = parseInt((e.target as HTMLInputElement).value, 10);
    $("looper-transpose-val").textContent = `${looperTranspose >= 0 ? "+" : ""}${looperTranspose} st`;
    updateLooperPreview();
  });
  $<HTMLInputElement>("toggle-looper-repeat").addEventListener("change", (e) => {
    looperContinuous = (e.target as HTMLInputElement).checked;
  });

  $("btn-looper-play").addEventListener("click", triggerLooperRun);
  $("btn-looper-stop").addEventListener("click", async () => {
    looperRunning = false;
    if (looperTimerId !== null) {
      clearTimeout(looperTimerId);
      looperTimerId = null;
    }
    if (engineRunning) await invoke("stop_exercise_step");
  });
  $("btn-looper-mirror").addEventListener("click", async () => {
    if (!engineRunning || !looperActiveSpec) return;
    looperRunning = false;
    if (looperTimerId !== null) {
      clearTimeout(looperTimerId);
      looperTimerId = null;
    }
    const singSecs = (looperActiveSpec.sing_beats * 60.0) / looperBpm;
    await invoke("replay_vocal_mirror", {
      durationSecs: Math.max(2.0, Math.min(25.0, singSecs + 0.3)),
      preferLastPhrase: true,
    });
  });
  $("btn-looper-save").addEventListener("click", () => saveCurrentTakeToJournal("looper"));

  $("btn-journal-refresh").addEventListener("click", refreshJournalUI);

  window.addEventListener("keydown", (e) => {
    if (
      e.target instanceof HTMLInputElement ||
      e.target instanceof HTMLSelectElement ||
      e.target instanceof HTMLTextAreaElement ||
      (e.target as HTMLElement | null)?.isContentEditable
    ) {
      return;
    }
    if (appMode === "setup") {
      if (e.key === "ArrowRight" && currentStep < STEP_META.length - 1 && (currentStep > 0 || engineRunning)) {
        goToStep(currentStep + 1);
      } else if (e.key === "ArrowLeft" && currentStep > 0) {
        goToStep(currentStep - 1);
      } else if (e.code === "Space" && engineRunning) {
        e.preventDefault();
        invoke("play_i_chord", { rootMidi: 60, durationBeats: 2.0, bpm: 92.0 });
      } else if (e.key.toLowerCase() === "m" && engineRunning) {
        invoke("replay_vocal_mirror", { durationSecs: 4.0, preferLastPhrase: false });
      }
    } else if (appMode === "studio") {
      if (e.code === "Space") {
        e.preventDefault();
        startActivePhrase(false);
      } else if (e.key === "Escape" && engineRunning) {
        invoke("stop_exercise_step");
      } else if (e.key.toLowerCase() === "m") {
        $("btn-studio-mirror").click();
      } else if (e.key.toLowerCase() === "d") {
        applyDroneConfig(!droneEnabled);
      } else if (e.key.toLowerCase() === "i" && !isBeginner()) {
        setInspectorOpen(!inspectorOpen);
      } else if (e.key === "ArrowRight") {
        stepChromaticKey(1);
      } else if (e.key === "ArrowLeft") {
        stepChromaticKey(-1);
      }
    } else if (appMode === "looper") {
      if (e.code === "Space") {
        e.preventDefault();
        triggerLooperRun();
      } else if (e.key === "Escape") {
        looperRunning = false;
        if (looperTimerId !== null) {
          clearTimeout(looperTimerId);
          looperTimerId = null;
        }
        if (engineRunning) invoke("stop_exercise_step");
      } else if (e.key.toLowerCase() === "m") {
        $("btn-looper-mirror").click();
      }
    }
  });
}

window.addEventListener("DOMContentLoaded", async () => {
  wireEvents();

  try {
    const [savedCal, savedProf] = await Promise.all([
      invoke<CalibrationProfile | null>("load_saved_calibration"),
      invoke<VocalProfile | null>("load_saved_profile"),
    ]);
    if (savedCal) {
      savedCalibration = savedCal;
      noiseGateDbfs = savedCal.noise_gate_dbfs;
      dryMonitorAllowed = savedCal.dry_monitor_allowed;
      currentMonitorMode = savedCal.comfort_reverb_enabled ? "ComfortReverbOnly" : "Off";
      $<HTMLInputElement>("slider-gate").value = noiseGateDbfs.toFixed(1);
      $("gate-val").textContent = `${noiseGateDbfs.toFixed(1)} dBFS`;
    }
    if (savedProf) {
      latestProfile = savedProf;
    }
  } catch {
    // First-time launch
  }

  await refreshDevices();
  await setLanguage(currentLang);

  if (latestProfile || savedCalibration) {
    await setAppMode("studio");
  } else {
    await setAppMode("setup");
  }

  requestAnimationFrame(pollLoop);
});
