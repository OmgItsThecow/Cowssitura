import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import {
  countSessionsThisWeek,
  detectInputDeviceChange,
  getLocalDateIso,
  getSuggestedGuidedDrill,
  hasCompletedGuidedSetup,
  loadGuidedProgress,
  recordCompletedGuidedSession,
  resolveStartupGuidedProgress,
  safeInvoke,
  saveGuidedProgress,
  setApiErrorReporter,
  type GuidedDrillSuggestion,
  type InputDeviceChangeCheck,
} from "./api";
import { drawCorridorCanvas, drawDroneCanvas } from "./canvas/corridor";
import { drawMeter, drawRangeMap, midiToName } from "./canvas/helpers";
import {
  drawFormantPad,
  drawHistogramCanvas,
  drawSpectrogramCanvas,
} from "./canvas/inspector";
import {
  detectInitialLang,
  LANG_STORAGE_KEY,
  localizeArchetype,
  localizeExercise,
  safeStorageGet,
  safeStorageSet,
  tr,
  type Lang,
} from "./i18n";
import "./styles.css";
import {
  GUIDED_STEP_ORDER,
  isDroneVoicing,
  isMonitoringMode,
  type AppMode,
  type AudioDeviceInfo,
  type AudioDeviceList,
  type CalibrationProfile,
  type ChromaticStep,
  type DroneVoicing,
  type ExercisePack,
  type ExerciseSpec,
  type ExperienceMode,
  type GuidedProgress,
  type GuidedRangePresetId,
  type GuidedStepId,
  type InspectorSnapshot,
  type JournalEntry,
  type LessonStage,
  type LessonStateSnapshot,
  type MelodyPhrase,
  type MonitoringMode,
  type PhraseFeedback,
  type ProfilerStage,
  type StepStatus,
  type TelemetrySnapshot,
  type VocalProfile,
} from "./types";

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
const EXP_STORAGE_KEY = "cowssitura_experience_mode";
const GUIDED_WARMUP_SECS = 45;
const SAFE_MONITOR_MAX_RTT_MS = 12;

const GUIDED_RANGE_PRESETS: Record<
  GuidedRangePresetId,
  {
    lowMidi: number;
    highMidi: number;
    speakingMidi: number;
    passaggioLow: number;
    passaggioHigh: number;
    archetype: string;
  }
> = {
  low: {
    lowMidi: 45,
    highMidi: 64,
    speakingMidi: 50,
    passaggioLow: 57,
    passaggioHigh: 62,
    archetype: "Baritone",
  },
  medium: {
    lowMidi: 50,
    highMidi: 69,
    speakingMidi: 55,
    passaggioLow: 62,
    passaggioHigh: 67,
    archetype: "Tenor",
  },
  high: {
    lowMidi: 55,
    highMidi: 74,
    speakingMidi: 60,
    passaggioLow: 65,
    passaggioHigh: 71,
    archetype: "MezzoSoprano",
  },
};

function $<T extends HTMLElement>(id: string): T {
  const el = document.getElementById(id);
  if (!el) {
    throw new Error(`Missing required DOM element #${id}`);
  }
  return el as T;
}

// Language & Experience Mode
let currentLang: Lang = detectInitialLang();
let experienceMode: ExperienceMode =
  safeStorageGet(EXP_STORAGE_KEY) === "studio" ? "studio" : "beginner";

// App View & Setup State
let appMode: AppMode = "setup";
let viewEpoch = 0;
let currentStep = 0;
let engineRunning = false;
let startEnginePromise: Promise<boolean> | null = null;
let lastStartEngineError: string | null = null;
let lastKnownInputDevices: AudioDeviceInfo[] = [];
let lastDeviceListError: string | null = null;
let activeSampleRate = 48000;
let savedCalibration: CalibrationProfile | null = null;
let noiseGateDbfs = -52.0;
let dryMonitorAllowed = false;
let currentMonitorMode: MonitoringMode = "ComfortReverbOnly";
let latestProfile: VocalProfile | null = null;
let lastAppliedRtt = -1;
let lastNoiseFloorKey = "";
let lastLatencyKey = "";
let bleedTimerId: number | null = null;
let looperTimerId: number | null = null;
let auditionTimerId: number | null = null;
let gatePersistTimer: number | null = null;
let passaggioPersistTimer: number | null = null;
let droneGainTimer: number | null = null;
let transposePreviewTimer: number | null = null;

// Polling / rAF scheduling (pauses completely when hidden or idle)
let rafId: number | null = null;
let lastPollMs = 0;
let dirtyStaticCanvas = true;

// Async request sequence tokens (prevent stale out-of-order responses)
let selectExSeq = 0;
let looperPreviewSeq = 0;

const completedSteps = new Set<number>();
let activeProfilerStage: ProfilerStage = "Idle";

// Practice Studio State
let exercises: ExerciseSpec[] = [];
let selectedExercise: ExerciseSpec | null = null;
let chromaticPlan: ChromaticStep[] = [];
let planStepIdx = 0;
let studioBpm = 88;
let studioBreathBeats = 3;
let studioGuideLevel = 0.85;
let userAdjustedGuideLevel = false;
let blindMode = false;
let autoMirror = true;
let lastLessonStage: LessonStage = "Idle";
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
let droneVoicing: DroneVoicing = "WarmFifth";
let droneGain = 0.80;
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
let looperLastStage: LessonStage = "Idle";
let looperFeedback: PhraseFeedback | null = null;

const t = (key: string, vars?: Record<string, string | number>) => tr(currentLang, key, vars);
const isBeginner = () => experienceMode === "beginner";

function setStatus(msg: string): void {
  $("status-message").textContent = msg;
}
setApiErrorReporter(setStatus);

function droneVoicingLabel(v: DroneVoicing): string {
  switch (v) {
    case "WarmFifth":
      return t("drone.v5");
    case "Tanpura":
      return t("drone.tanpura");
    case "OctaveRoot":
      return t("drone.root");
  }
}

function profilesDiffer(a: VocalProfile, b: VocalProfile): boolean {
  return (
    Math.abs(a.speaking_midi - b.speaking_midi) > 1e-3 ||
    Math.abs(a.comfortable_low_midi - b.comfortable_low_midi) > 1e-3 ||
    Math.abs(a.comfortable_high_midi - b.comfortable_high_midi) > 1e-3 ||
    Math.abs(a.passaggio_low_midi - b.passaggio_low_midi) > 1e-3 ||
    Math.abs(a.passaggio_high_midi - b.passaggio_high_midi) > 1e-3 ||
    a.archetype !== b.archetype
  );
}

function markStaticCanvasDirty(): void {
  dirtyStaticCanvas = true;
  schedulePoll();
}

function shouldKeepPolling(): boolean {
  if (document.hidden) return false;
  if (isBeginner()) {
    const step = guidedFlow.getCurrentStep();
    if (engineRunning && step !== "summary") return true;
    if (!engineRunning && dirtyStaticCanvas && (step === "warmup" || step === "exercise")) {
      return true;
    }
    return false;
  }
  if (engineRunning && appMode !== "journal") return true;
  if (!engineRunning && dirtyStaticCanvas && appMode !== "journal") return true;
  return false;
}

function schedulePoll(): void {
  if (rafId === null && shouldKeepPolling()) {
    rafId = requestAnimationFrame(pollLoop);
  }
}

function stopLooperTimer(): void {
  looperRunning = false;
  if (looperTimerId !== null) {
    clearTimeout(looperTimerId);
    looperTimerId = null;
  }
}

function cancelAuditionTimer(): void {
  if (auditionTimerId !== null) {
    clearTimeout(auditionTimerId);
    auditionTimerId = null;
  }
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
    "Pause, audiate the piano chord, and try one more take":
      "Haz una pausa, escucha el acorde e intenta una toma más",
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
      .replace(
        "cents into the vowel (excluded from grace window).",
        "cents al entrar a la vocal (sin penalización)."
      );
  }
  if (detail.startsWith("Dynamic cue:")) {
    return "Dinámica: el volumen subió notablemente en las notas agudas — intenta aligerar el peso vocal al subir.";
  }
  return detail;
}

async function setLanguage(lang: Lang): Promise<void> {
  currentLang = lang;
  safeStorageSet(LANG_STORAGE_KEY, lang);
  document.documentElement.lang = lang;

  $("lang-en").classList.toggle("active", lang === "en");
  $("lang-es").classList.toggle("active", lang === "es");
  $("lang-en").setAttribute("aria-pressed", String(lang === "en"));
  $("lang-es").setAttribute("aria-pressed", String(lang === "es"));

  document.querySelectorAll<HTMLElement>("[data-i18n]").forEach((el) => {
    const key = el.getAttribute("data-i18n");
    if (key) el.textContent = t(key);
  });
  document.querySelectorAll<HTMLElement>("[data-i18n-html]").forEach((el) => {
    const key = el.getAttribute("data-i18n-html");
    if (key) el.innerHTML = t(key);
  });
  document.querySelectorAll<HTMLElement>("[data-i18n-aria-label]").forEach((el) => {
    const key = el.getAttribute("data-i18n-aria-label");
    if (key) el.setAttribute("aria-label", t(key));
  });

  const defSuffix = t("s1.defaultSuffix");
  for (const selId of [
    "select-input",
    "select-output",
    "guided-select-input",
    "guided-select-output",
  ]) {
    const sel = document.getElementById(selId) as HTMLSelectElement | null;
    if (!sel) continue;
    for (const opt of Array.from(sel.options)) {
      const devName = opt.dataset.deviceName;
      if (!devName) continue;
      opt.textContent = opt.dataset.isDefault === "true" ? `${devName}${defSuffix}` : devName;
    }
  }

  const setupBtn = $("btn-open-setup");
  setupBtn.textContent = engineRunning
    ? `${t("audio.ready")} · ${Math.round(activeSampleRate / 1000)} kHz`
    : t("audio.setup");
  $("btn-start-engine").textContent = engineRunning ? t("s1.reconnect") : t("s1.connect");
  $("drone-pill").textContent = droneEnabled ? midiToName(droneRootMidi) : t("drone.off");
  $("btn-drone-toggle").textContent = droneEnabled ? t("drone.stop") : t("drone.start");

  buildStepper();
  updateStepperUI();
  updateMonitorButtons();
  updateQuickConnectBanner();
  updateProfilerButtons();
  renderProfileSummaryIfNeeded();
  applyExperienceModeUI(experienceMode);
  updateGuidedUI();
  guidedFlow.renderStepper();
  guidedFlow.refreshUI();
  if (selectedMelody) {
    populateBarSelectors(selectedMelody.total_bars);
    await updateLooperPreview();
  }
  if (appMode === "journal") {
    await refreshJournalUI();
  }
  markStaticCanvasDirty();
}

function renderProfileSummaryIfNeeded(): void {
  if (latestProfile) renderProfileSummary(latestProfile);
}

function applyExperienceModeUI(mode: ExperienceMode): void {
  $("exp-beginner").classList.toggle("active", mode === "beginner");
  $("exp-studio").classList.toggle("active", mode === "studio");
  $("exp-beginner").setAttribute("aria-pressed", String(mode === "beginner"));
  $("exp-studio").setAttribute("aria-pressed", String(mode === "studio"));

  document.querySelectorAll<HTMLElement>(".studio-only").forEach((el) => {
    el.classList.toggle("hidden", mode === "beginner");
  });

  $("guided-session-card").classList.toggle("hidden", mode !== "beginner");

  const fold = $<HTMLDetailsElement>("customize-fold");
  fold.open = mode === "studio";
  $("customize-summary").textContent =
    mode === "beginner" ? t("ctrl.customize") : t("ctrl.lesson");

  $("loop-lbl-1").textContent = mode === "beginner" ? t("loop.b.1") : t("loop.s.1");
  $("loop-lbl-2").textContent = mode === "beginner" ? t("loop.b.2") : t("loop.s.2");
  $("loop-lbl-3").textContent = mode === "beginner" ? t("loop.b.3") : t("loop.s.3");
  $("loop-lbl-4").textContent = mode === "beginner" ? t("loop.b.4") : t("loop.s.4");

  $("btn-studio-play").innerHTML = `${
    mode === "beginner" ? t("tr.playB") : t("tr.playS")
  } <span class="kbd">Space</span>`;
  $("btn-studio-mirror").innerHTML = `${
    mode === "beginner" ? t("tr.mirrorB") : t("tr.mirrorS")
  } <span class="kbd">M</span>`;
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

// =========================================================================
// BEGINNER / STUDIO EXPERIENCE MODE & GUIDED FLOW CONTROLLER
// =========================================================================
async function setExperienceMode(mode: ExperienceMode): Promise<void> {
  const prev = experienceMode;
  experienceMode = mode;
  safeStorageSet(EXP_STORAGE_KEY, mode);

  if (prev === "beginner" && mode === "studio") {
    await guidedFlow.deactivate();
  } else if (prev === "studio" && mode === "beginner") {
    stopLooperTimer();
    if (engineRunning) {
      await safeInvoke("stop_exercise_step", undefined, { silent: true });
      if (droneEnabled) await applyDroneConfig(false);
      if (activeProfilerStage !== "Idle") {
        await safeInvoke("set_profiler_stage", { stage: "Idle" }, { silent: true });
        activeProfilerStage = "Idle";
        updateProfilerButtons();
      }
    }
    if (inspectorOpen) await setInspectorOpen(false);
    if (appMode === "looper") await setAppMode("studio");
  }

  applyExperienceModeUI(mode);

  if (mode === "beginner") {
    await guidedFlow.activate();
  } else {
    guidedFlow.syncDomAttributes();
    if (appMode === "journal") {
      await refreshJournalUI();
    }
    markStaticCanvasDirty();
    schedulePoll();
  }
}

function updateShortcutHint(): void {
  if (isBeginner()) {
    $("shortcut-hint").textContent = t("guided.shortcuts");
    return;
  }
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

function buildVocalProfileFromRange(
  lowMidi: number,
  highMidi: number,
  presetId?: GuidedRangePresetId
): VocalProfile {
  if (presetId) {
    const p = GUIDED_RANGE_PRESETS[presetId];
    return {
      speaking_midi: p.speakingMidi,
      comfortable_low_midi: p.lowMidi,
      comfortable_high_midi: p.highMidi,
      passaggio_low_midi: p.passaggioLow,
      passaggio_high_midi: p.passaggioHigh,
      archetype: p.archetype,
    };
  }
  const lo = Math.max(24, Math.min(96, lowMidi));
  const hi = Math.max(lo + 4, Math.min(108, highMidi));
  const speaking = Math.max(lo + 1, Math.min(hi - 4, lo + (hi - lo) * 0.28));
  const center = 0.5 * (lo + hi);
  const anchor = 0.6 * speaking + 0.4 * (center - 4.0);

  let archetype = "Tenor";
  let pLo = 62;
  let pHi = 67;
  if (anchor < 45.5) {
    archetype = "Bass";
    pLo = 57;
    pHi = 62;
  } else if (anchor < 49.5) {
    archetype = "Baritone";
    pLo = 59;
    pHi = 64;
  } else if (anchor < 53.5) {
    archetype = "Tenor";
    pLo = 62;
    pHi = 67;
  } else if (anchor < 56.5) {
    archetype = "Alto";
    pLo = 64;
    pHi = 69;
  } else if (anchor < 59.5) {
    archetype = "MezzoSoprano";
    pLo = 65;
    pHi = 71;
  } else {
    archetype = "Soprano";
    pLo = 67;
    pHi = 72;
  }
  const clampedLow = Math.max(lo, Math.min(hi - 1, pLo));
  const clampedHigh = Math.max(clampedLow + 1, Math.min(hi + 2, pHi));
  return {
    speaking_midi: speaking,
    comfortable_low_midi: lo,
    comfortable_high_midi: hi,
    passaggio_low_midi: clampedLow,
    passaggio_high_midi: clampedHigh,
    archetype,
  };
}

function percentileSorted(values: number[], q: number): number {
  const sorted = [...values].sort((a, b) => a - b);
  const idx = Math.round((sorted.length - 1) * Math.max(0, Math.min(1, q)));
  return sorted[idx];
}

function getActiveInputDeviceLabel(): string | null {
  const gSel = document.getElementById("guided-select-input") as HTMLSelectElement | null;
  if (gSel && gSel.value) return gSel.value;
  const sSel = document.getElementById("select-input") as HTMLSelectElement | null;
  if (sSel && sSel.value) return sSel.value;
  return savedCalibration?.input_device_name ?? null;
}

function getDefaultInputDeviceLabel(): string | null {
  return (
    lastKnownInputDevices.find((d) => d.is_default)?.name ??
    lastKnownInputDevices[0]?.name ??
    null
  );
}

function detectPlatformHintKey(): string {
  const ua = navigator.userAgent.toLowerCase();
  if (/iphone|ipad|ipod/.test(ua) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1)) {
    return "guided.s1.micHintIos";
  }
  if (ua.includes("mac")) return "guided.s1.micHintMac";
  if (ua.includes("win")) return "guided.s1.micHintWin";
  return "guided.s1.micHintLinux";
}

function initGuidedTooltips(): void {
  const supportsPopover = Object.hasOwn(HTMLElement.prototype, "popover");
  const supportsInterest = "interestForElement" in HTMLButtonElement.prototype;
  const supportsAnchorPos =
    typeof CSS !== "undefined" &&
    typeof CSS.supports === "function" &&
    CSS.supports("position-area: block-start");

  let supportsHintPopover = false;
  if (supportsPopover) {
    const probe = document.createElement("div") as HTMLElement & { popover?: string };
    probe.popover = "hint";
    supportsHintPopover = probe.popover === "hint";
  }

  const positionPopoverFallback = (pop: HTMLElement, trigger: HTMLElement | null): void => {
    if (supportsAnchorPos || !trigger) return;
    const rect = trigger.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const popW = Math.min(290, vw - 24);
    pop.style.maxWidth = `${popW}px`;
    const popH = pop.offsetHeight || 96;
    const margin = 12;

    let top = rect.top - popH - 8;
    if (top < margin) {
      top = Math.min(vh - popH - margin, rect.bottom + 8);
    }
    top = Math.max(margin, top);

    let left = rect.left + rect.width / 2 - popW / 2;
    left = Math.max(margin, Math.min(vw - popW - margin, left));

    pop.style.top = `${Math.round(top)}px`;
    pop.style.left = `${Math.round(left)}px`;
  };

  if (supportsPopover && !supportsHintPopover) {
    document.addEventListener(
      "beforetoggle",
      (ev: Event) => {
        const target = ev.target as (HTMLElement & { popover?: string }) | null;
        const toggleEv = ev as Event & { newState?: string };
        if (!target || !target.classList.contains("guided-tip-popover")) return;
        if (toggleEv.newState === "open" && target.getAttribute("popover") === "hint") {
          target.popover = "auto";
        }
      },
      true
    );
  }

  if (supportsPopover) {
    document.addEventListener(
      "toggle",
      (ev: Event) => {
        const target = ev.target as HTMLElement | null;
        if (!target || !target.id || !target.classList.contains("guided-tip-popover")) return;
        const toggleEv = ev as Event & { newState?: string };
        const isOpen = toggleEv.newState === "open";
        const trigger = document.querySelector<HTMLElement>(
          `.guided-tip-btn[popovertarget="${CSS.escape(target.id)}"]`
        );
        if (trigger) {
          trigger.setAttribute("aria-expanded", String(isOpen));
        }
        if (isOpen) {
          positionPopoverFallback(target, trigger);
        }
      },
      true
    );
  }

  const triggers = Array.from(document.querySelectorAll<HTMLButtonElement>(".guided-tip-btn"));
  for (const btn of triggers) {
    const targetId = btn.getAttribute("popovertarget") ?? btn.getAttribute("interestfor");
    if (!targetId) continue;
    const pop = document.getElementById(targetId) as
      | (HTMLElement & { showPopover?: () => void; hidePopover?: () => void })
      | null;
    if (!pop) continue;

    let openTimer: number | null = null;
    let closeTimer: number | null = null;

    const clearTimers = () => {
      if (openTimer !== null) {
        clearTimeout(openTimer);
        openTimer = null;
      }
      if (closeTimer !== null) {
        clearTimeout(closeTimer);
        closeTimer = null;
      }
    };

    const showTip = () => {
      if (supportsPopover && pop.showPopover) {
        try {
          if (!pop.matches(":popover-open")) {
            pop.showPopover();
          }
        } catch {
          pop.classList.add("is-open");
          btn.setAttribute("aria-expanded", "true");
          positionPopoverFallback(pop, btn);
        }
      } else {
        document.querySelectorAll<HTMLElement>(".guided-tip-popover.is-open").forEach((other) => {
          if (other !== pop) other.classList.remove("is-open");
        });
        pop.classList.add("is-open");
        btn.setAttribute("aria-expanded", "true");
        positionPopoverFallback(pop, btn);
      }
    };

    const hideTip = () => {
      if (supportsPopover && pop.hidePopover) {
        try {
          if (pop.matches(":popover-open")) {
            pop.hidePopover();
          }
        } catch {
          pop.classList.remove("is-open");
          btn.setAttribute("aria-expanded", "false");
        }
      } else {
        pop.classList.remove("is-open");
        btn.setAttribute("aria-expanded", "false");
      }
    };

    if (!supportsPopover) {
      btn.addEventListener("click", (e) => {
        e.stopPropagation();
        if (pop.classList.contains("is-open")) hideTip();
        else showTip();
      });
    }

    if (!supportsInterest) {
      const scheduleOpen = () => {
        clearTimers();
        const anyOpen = Boolean(
          document.querySelector(".guided-tip-popover:popover-open, .guided-tip-popover.is-open")
        );
        openTimer = window.setTimeout(showTip, anyOpen ? 0 : 180);
      };
      const scheduleClose = () => {
        clearTimers();
        closeTimer = window.setTimeout(hideTip, 120);
      };

      btn.addEventListener("pointerenter", scheduleOpen);
      btn.addEventListener("pointerleave", scheduleClose);
      btn.addEventListener("focus", showTip);
      btn.addEventListener("blur", scheduleClose);
      pop.addEventListener("pointerenter", clearTimers);
      pop.addEventListener("pointerleave", scheduleClose);
    }
  }

  document.addEventListener("keydown", (ev) => {
    if (ev.key !== "Escape") return;
    document.querySelectorAll<HTMLElement>(".guided-tip-popover").forEach((pop) => {
      const p = pop as HTMLElement & { hidePopover?: () => void };
      if (supportsPopover && p.hidePopover && pop.matches(":popover-open")) {
        try {
          p.hidePopover();
        } catch {
          pop.classList.remove("is-open");
        }
      } else if (pop.classList.contains("is-open")) {
        pop.classList.remove("is-open");
      }
    });
  });

  if (!supportsPopover) {
    document.addEventListener("click", (ev) => {
      const target = ev.target as Node | null;
      document.querySelectorAll<HTMLElement>(".guided-tip-popover.is-open").forEach((pop) => {
        if (target && (pop.contains(target) || (target as HTMLElement).closest?.(".guided-tip-btn"))) {
          return;
        }
        pop.classList.remove("is-open");
        const trigger = document.querySelector<HTMLElement>(
          `.guided-tip-btn[popovertarget="${CSS.escape(pop.id)}"]`
        );
        if (trigger) trigger.setAttribute("aria-expanded", "false");
      });
    });
  }
}

class GuidedFlowController {
  private progress: GuidedProgress = loadGuidedProgress();
  private active = false;
  private warmupRemainingSecs = GUIDED_WARMUP_SECS;
  private warmupTimerId: number | null = null;
  private guidedLowSamples: number[] = [];
  private guidedHighSamples: number[] = [];
  private lastExerciseFeedback: PhraseFeedback | null = null;
  private savedCurrentTake = false;
  private micRecoveryVisible = false;
  private micRecoveryError: string | null = null;
  private earTrainingOnly = false;
  private rttCheckState: "idle" | "checking" | "locked" | "retry" =
    this.progress.calibratedRttMs !== null ? "locked" : "idle";
  private deviceChangeInfo: InputDeviceChangeCheck | null = null;
  private webAudioCtx: AudioContext | null = null;
  private webAudioStopFn: (() => void) | null = null;
  private returnToPracticeStep: GuidedStepId | null = null;
  private setupUpdatedSinceReenter = false;
  private savingSession = false;
  private saveErrorMessage: string | null = null;
  private currentDrillSuggestion: GuidedDrillSuggestion = getSuggestedGuidedDrill(
    this.progress.completedSessionsCount
  );

  isEarTrainingOnly(): boolean {
    return this.earTrainingOnly;
  }

  isAudioCheckReady(): boolean {
    return (
      engineRunning &&
      this.rttCheckState === "locked" &&
      this.progress.calibratedRttMs !== null &&
      this.progress.steps["audio-check"] !== "stale" &&
      !this.deviceChangeInfo?.changed
    );
  }

  private ensureWebAudioContext(): AudioContext | null {
    const AudioCtx =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioCtx) return null;
    if (!this.webAudioCtx) {
      this.webAudioCtx = new AudioCtx();
    }
    if (this.webAudioCtx.state === "suspended") {
      void this.webAudioCtx.resume();
    }
    return this.webAudioCtx;
  }

  stopWebAudioFallback(): void {
    if (this.webAudioStopFn) {
      this.webAudioStopFn();
      this.webAudioStopFn = null;
    }
  }

  private startWebAudioDrone(rootMidi: number): boolean {
    const ctx = this.ensureWebAudioContext();
    if (!ctx) return false;
    this.stopWebAudioFallback();

    const now = ctx.currentTime;
    const master = ctx.createGain();
    const targetGain = Math.max(0.0001, 0.25 * droneGain);
    master.gain.setValueAtTime(0.0001, now);
    master.gain.exponentialRampToValueAtTime(targetGain, now + 0.18);
    master.connect(ctx.destination);

    const oscRoot = ctx.createOscillator();
    oscRoot.type = "sine";
    oscRoot.frequency.value = 440 * Math.pow(2, (rootMidi - 69) / 12);

    const oscFifth = ctx.createOscillator();
    oscFifth.type = "triangle";
    oscFifth.frequency.value = 440 * Math.pow(2, (rootMidi + 7 - 69) / 12);
    const fifthGain = ctx.createGain();
    fifthGain.gain.value = 0.25;

    oscRoot.connect(master);
    oscFifth.connect(fifthGain);
    fifthGain.connect(master);

    oscRoot.start(now);
    oscFifth.start(now);

    this.webAudioStopFn = () => {
      const tNow = ctx.currentTime;
      try {
        master.gain.cancelScheduledValues(tNow);
        master.gain.setValueAtTime(Math.max(0.0001, master.gain.value), tNow);
        master.gain.exponentialRampToValueAtTime(0.0001, tNow + 0.08);
        oscRoot.stop(tNow + 0.1);
        oscFifth.stop(tNow + 0.1);
      } catch {
        // Ignore already-stopped oscillators
      }
    };
    return true;
  }

  playWebAudioExercisePreview(spec: ExerciseSpec, rootMidi: number, bpm: number): boolean {
    const ctx = this.ensureWebAudioContext();
    if (!ctx) return false;
    this.stopWebAudioFallback();

    const beatSec = 60 / Math.max(40, bpm);
    const now = ctx.currentTime + 0.05;
    const master = ctx.createGain();
    master.gain.value = Math.max(0.0001, 0.28 * studioGuideLevel);
    master.connect(ctx.destination);

    const oscs: OscillatorNode[] = [];
    for (const seg of spec.segments) {
      const start = now + seg.start_beat * beatSec;
      const dur = Math.max(0.15, seg.duration_beats * beatSec);
      const osc = ctx.createOscillator();
      const g = ctx.createGain();
      osc.type = "sine";
      const f0 = 440 * Math.pow(2, (rootMidi + seg.start_semitone - 69) / 12);
      const f1 = 440 * Math.pow(2, (rootMidi + seg.end_semitone - 69) / 12);
      osc.frequency.setValueAtTime(f0, start);
      if (Math.abs(f1 - f0) > 0.1) {
        osc.frequency.linearRampToValueAtTime(f1, start + dur);
      }
      g.gain.setValueAtTime(0.0001, start);
      g.gain.exponentialRampToValueAtTime(0.85, start + 0.03);
      g.gain.setValueAtTime(0.85, Math.max(start + 0.04, start + dur - 0.05));
      g.gain.exponentialRampToValueAtTime(0.0001, start + dur);
      osc.connect(g);
      g.connect(master);
      osc.start(start);
      osc.stop(start + dur + 0.02);
      oscs.push(osc);
    }

    $("guided-ex-status").textContent = t("guided.s4.earOnlyPlaying");
    this.webAudioStopFn = () => {
      for (const osc of oscs) {
        try {
          osc.stop();
        } catch {
          // Ignore already-stopped oscillators
        }
      }
    };
    return true;
  }

  showMicRecovery(errorMessage?: string | null): void {
    this.micRecoveryVisible = true;
    this.micRecoveryError = errorMessage && errorMessage.trim().length > 0 ? errorMessage : null;
    this.refreshUI();
  }

  hideMicRecovery(): void {
    this.micRecoveryVisible = false;
    this.micRecoveryError = null;
    this.earTrainingOnly = false;
    this.refreshUI();
  }

  async enterEarTrainingOnlyMode(): Promise<void> {
    this.earTrainingOnly = true;
    this.micRecoveryVisible = false;
    this.micRecoveryError = null;
    currentMonitorMode = "Off";
    dryMonitorAllowed = false;
    updateMonitorButtons();
    if (engineRunning) {
      await setMonitoringMode("Off");
    }
    this.progress.steps["audio-check"] = "skipped";
    saveGuidedProgress(this.progress);
    await this.goToStep("range-check");
    $("guided-range-presets").classList.remove("hidden");
  }

  setRttCheckState(state: "idle" | "checking" | "locked" | "retry"): void {
    this.rttCheckState = state;
    this.refreshUI();
  }

  checkAudioDeviceChangeOnStartup(inputs: readonly AudioDeviceInfo[]): void {
    const check = detectInputDeviceChange(this.progress, inputs, getActiveInputDeviceLabel());
    if (!check.changed) return;

    this.progress.steps["audio-check"] = "stale";
    this.rttCheckState = "idle";
    saveGuidedProgress(this.progress);
    this.deviceChangeInfo = check;

    if (check.currentLabel && inputs.some((d) => d.name === check.currentLabel)) {
      $<HTMLSelectElement>("guided-select-input").value = check.currentLabel;
      $<HTMLSelectElement>("select-input").value = check.currentLabel;
    }
    this.refreshUI();
  }

  dismissDeviceChangeBanner(): void {
    this.deviceChangeInfo = null;
    this.refreshUI();
  }

  getProgress(): GuidedProgress {
    return this.progress;
  }

  getCurrentStep(): GuidedStepId {
    return this.progress.currentStep;
  }

  setProgress(next: GuidedProgress): void {
    this.progress = next;
    saveGuidedProgress(this.progress);
  }

  applyStartupRouting(): void {
    const { progress, bypassedToWarmup } = resolveStartupGuidedProgress(this.progress);
    this.progress = progress;
    if (bypassedToWarmup || (progress.currentStep === "warmup" && progress.steps.summary !== "completed")) {
      this.savedCurrentTake = false;
      this.saveErrorMessage = null;
    }
    saveGuidedProgress(this.progress);
    this.currentDrillSuggestion = getSuggestedGuidedDrill(this.progress.completedSessionsCount);
  }

  isReenteringSetup(): boolean {
    return (
      this.returnToPracticeStep !== null &&
      (this.progress.currentStep === "audio-check" || this.progress.currentStep === "range-check")
    );
  }

  markSetupUpdated(): void {
    if (this.isReenteringSetup()) {
      this.setupUpdatedSinceReenter = true;
      this.refreshUI();
    }
  }

  async returnToPractice(): Promise<void> {
    const target: GuidedStepId = this.returnToPracticeStep ?? "warmup";
    if (
      this.progress.currentStep === "audio-check" &&
      (this.setupUpdatedSinceReenter ||
        (engineRunning && this.progress.steps["audio-check"] === "stale"))
    ) {
      const activeIn = getActiveInputDeviceLabel();
      if (activeIn) this.progress.lastInputDeviceLabel = activeIn;
      const defaultIn = getDefaultInputDeviceLabel();
      if (defaultIn) this.progress.lastDefaultInputDeviceLabel = defaultIn;
      this.deviceChangeInfo = null;
      this.progress.steps["audio-check"] = "completed";
      saveGuidedProgress(this.progress);
    }
    this.returnToPracticeStep = null;
    this.setupUpdatedSinceReenter = false;
    await this.goToStep(target);
  }

  syncDomAttributes(): void {
    const mode = experienceMode;
    const daily = String(hasCompletedGuidedSetup(this.progress));
    document.documentElement.setAttribute("data-experience-mode", mode);
    document.documentElement.setAttribute("data-guided-step", this.progress.currentStep);
    document.documentElement.setAttribute("data-guided-daily", daily);
    const app = document.getElementById("app");
    if (app) {
      app.setAttribute("data-experience-mode", mode);
      app.setAttribute("data-guided-step", this.progress.currentStep);
      app.setAttribute("data-guided-daily", daily);
    }
  }

  async activate(): Promise<void> {
    this.active = true;
    this.syncDomAttributes();
    this.renderStepper();
    this.refreshUI();
    await this.onEnterStep(this.progress.currentStep);
    markStaticCanvasDirty();
    schedulePoll();
  }

  async deactivate(): Promise<void> {
    if (!this.active) return;
    this.stopWebAudioFallback();
    await this.onExitStep(this.progress.currentStep);
    this.active = false;
    this.syncDomAttributes();
  }

  renderStepper(): void {
    const host = $("guided-stepper");
    host.innerHTML = "";
    const labels: Record<GuidedStepId, string> = {
      "audio-check": t("guided.stepper.audioCheck"),
      "range-check": t("guided.stepper.rangeCheck"),
      warmup: t("guided.stepper.warmup"),
      exercise: t("guided.stepper.exercise"),
      summary: t("guided.stepper.summary"),
    };
    const statusLabels: Record<StepStatus, string | null> = {
      pending: null,
      completed: t("guided.stepper.statusCompleted"),
      skipped: t("guided.stepper.statusSkipped"),
      stale: t("guided.stepper.statusStale"),
    };
    GUIDED_STEP_ORDER.forEach((stepId, idx) => {
      const status: StepStatus = this.progress.steps[stepId];
      const isCurrent = this.progress.currentStep === stepId;
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `guided-step-pill ${status}${isCurrent ? " active" : ""}`;
      btn.dataset.guidedStepId = stepId;
      if (isCurrent) btn.setAttribute("aria-current", "step");

      const glyph =
        status === "completed"
          ? "✓"
          : status === "skipped"
            ? "–"
            : status === "stale"
              ? "!"
              : String(idx + 1);
      btn.textContent = `${glyph} ${labels[stepId]}`;
      const statusText = statusLabels[status] ?? (isCurrent ? t("guided.stepper.statusCurrent") : null);
      const accessibleLabel = statusText ? `${labels[stepId]} (${statusText})` : labels[stepId];
      btn.setAttribute("aria-label", accessibleLabel);
      btn.title = accessibleLabel;
      btn.addEventListener("click", () => void this.goToStep(stepId));
      host.appendChild(btn);
    });
  }

  refreshUI(): void {
    this.syncDomAttributes();
    this.renderStepper();

    const step = this.progress.currentStep;
    const idx = GUIDED_STEP_ORDER.indexOf(step);
    const dailyFlow = hasCompletedGuidedSetup(this.progress);
    const reentering = this.isReenteringSetup();

    $("guided-s3-kicker").textContent = t(
      dailyFlow ? "guided.daily.s3Kicker" : "guided.s3.kicker"
    );
    $("guided-s4-kicker").textContent = t(
      dailyFlow ? "guided.daily.s4Kicker" : "guided.s4.kicker"
    );
    $("guided-s5-kicker").textContent = t(
      dailyFlow ? "guided.daily.s5Kicker" : "guided.s5.kicker"
    );

    const backBtn = $<HTMLButtonElement>("btn-guided-back");
    backBtn.disabled = idx <= 0 || (dailyFlow && step === "warmup");
    backBtn.textContent = t("guided.nav.back");

    const skipBtn = $<HTMLButtonElement>("btn-guided-skip");
    skipBtn.classList.toggle("hidden", step !== "audio-check" && step !== "range-check");
    skipBtn.textContent = t("guided.nav.skip");

    const contBtn = $<HTMLButtonElement>("btn-guided-continue");
    const ctaKeys: Record<GuidedStepId, string> = {
      "audio-check": "guided.nav.continue",
      "range-check": "guided.nav.saveRange",
      warmup: "guided.nav.nextExercise",
      exercise: "guided.nav.seeSummary",
      summary: "guided.nav.done",
    };
    if (
      reentering &&
      ((step === "audio-check" && this.progress.steps["range-check"] === "completed") ||
        step === "range-check")
    ) {
      contBtn.textContent = t("guided.nav.returnToPractice");
      contBtn.disabled = step === "audio-check" ? !this.isAudioCheckReady() : false;
      contBtn.title =
        step === "audio-check" && !this.isAudioCheckReady()
          ? t("guided.s1.continueLockedHint")
          : "";
    } else if (step === "summary") {
      contBtn.textContent = this.savingSession
        ? t("guided.s5.saving")
        : this.savedCurrentTake
          ? t("guided.nav.done")
          : t("guided.nav.saveFinish");
      contBtn.disabled = this.savingSession;
      contBtn.title = "";
    } else if (step === "audio-check") {
      const ready = this.isAudioCheckReady();
      contBtn.textContent = t(ctaKeys[step]);
      contBtn.disabled = !ready;
      contBtn.title = ready ? "" : t("guided.s1.continueLockedHint");
    } else {
      contBtn.textContent = t(ctaKeys[step]);
      contBtn.disabled = false;
      contBtn.title = "";
    }

    // Re-entering setup bar
    const reenterBar = $("guided-reenter-bar");
    reenterBar.classList.toggle("hidden", !reentering);
    reenterBar.classList.toggle("updated", this.setupUpdatedSinceReenter);
    if (reentering) {
      $("guided-reenter-text").textContent = this.setupUpdatedSinceReenter
        ? t("guided.reenter.updated")
        : t("guided.reenter.hint");
      const retBtn = $<HTMLButtonElement>("btn-guided-return-practice");
      retBtn.className = this.setupUpdatedSinceReenter ? "btn btn-primary" : "btn btn-secondary";
      retBtn.textContent = this.setupUpdatedSinceReenter
        ? t("guided.reenter.returnReadyBtn")
        : t("guided.reenter.returnBtn");
    }

    // Device-changed non-blocking banner
    const devBanner = $("guided-device-changed-banner");
    if (this.deviceChangeInfo?.changed && this.deviceChangeInfo.previousLabel) {
      devBanner.classList.remove("hidden");
      $("guided-device-changed-text").textContent = this.deviceChangeInfo.currentLabel
        ? t("guided.s1.deviceChanged", {
            prev: this.deviceChangeInfo.previousLabel,
            curr: this.deviceChangeInfo.currentLabel,
          })
        : t("guided.s1.deviceChangedNoMic", {
            prev: this.deviceChangeInfo.previousLabel,
          });
    } else {
      devBanner.classList.add("hidden");
    }

    // Step 1: No-mic recovery card
    const recCard = $("guided-mic-recovery");
    recCard.classList.toggle("hidden", !this.micRecoveryVisible);
    if (this.micRecoveryVisible) {
      $("guided-mic-os-hint").textContent = t(detectPlatformHintKey());
      const errEl = $("guided-mic-error-detail");
      if (this.micRecoveryError) {
        errEl.textContent = this.micRecoveryError;
        errEl.classList.remove("hidden");
      } else {
        errEl.textContent = "";
        errEl.classList.add("hidden");
      }
    }

    // Step 1: High RTT (> 12 ms) safe-monitoring guard banner & RTT notice
    const rttMs = this.progress.calibratedRttMs;
    const isHighRtt = rttMs !== null && rttMs > SAFE_MONITOR_MAX_RTT_MS;
    const safeMonBanner = $("guided-safe-monitor-banner");
    if (isHighRtt && rttMs !== null) {
      safeMonBanner.classList.remove("hidden");
      $("guided-safe-monitor-title").textContent = t("guided.s1.safeMonTitle");
      $("guided-safe-monitor-body").textContent = t("guided.s1.safeMonBody", {
        ms: rttMs.toFixed(1),
      });
    } else {
      safeMonBanner.classList.add("hidden");
    }

    const rttNotice = $("guided-rtt-notice");
    if (this.rttCheckState === "checking") {
      rttNotice.className = "result-banner";
      rttNotice.textContent = t("guided.s1.checkingDelay");
    } else if (this.rttCheckState === "retry") {
      rttNotice.className = "result-banner warn";
      rttNotice.textContent = t("guided.s1.rttRetry");
    } else if (this.rttCheckState === "locked" && rttMs !== null && !isHighRtt) {
      rttNotice.className = "result-banner ok";
      rttNotice.textContent = t("s4.lockedDry", { ms: rttMs.toFixed(1) });
    } else {
      rttNotice.className = "result-banner hidden";
      rttNotice.textContent = "";
    }

    // Step 1 monitor badge & idle audio status
    const badge = $("guided-monitor-badge");
    if (this.earTrainingOnly && !engineRunning) {
      badge.className = "guided-monitor-badge warn";
      badge.textContent = t("guided.s1.earOnlyBadge");
    } else if (isHighRtt && currentMonitorMode === "Off") {
      badge.className = "guided-monitor-badge warn";
      badge.textContent = t("guided.s1.monMutedSafe");
    } else if (currentMonitorMode === "Off") {
      badge.className = "guided-monitor-badge muted";
      badge.textContent = t("guided.s1.monOff");
    } else if (dryMonitorAllowed && currentMonitorMode === "DryAndReverb") {
      badge.className = "guided-monitor-badge ok";
      badge.textContent = t("guided.s1.monLowLat");
    } else {
      badge.className = "guided-monitor-badge ok";
      badge.textContent = t("guided.s1.monSafe");
    }

    if (!engineRunning) {
      $("guided-audio-status").textContent = this.earTrainingOnly
        ? t("guided.s1.earOnlyStatus")
        : t("guided.s1.idle");
    }

    // Step 1 sequential checklist
    const micItem = $("guided-check-mic");
    const micBadge = $("guided-check-mic-badge");
    const micStateEl = $("guided-check-mic-state");
    const delayItem = $("guided-check-delay");
    const delayBadge = $("guided-check-delay-badge");
    const delayStateEl = $("guided-check-delay-state");

    const micDone = engineRunning;
    micItem.className = `guided-check-item ${micDone ? "is-done" : "is-active"}`;
    micBadge.textContent = micDone ? "✓" : "1";
    micStateEl.textContent = micDone ? t("guided.s1.statusConnected") : t("guided.s1.statusPending");

    const delayDone =
      micDone &&
      this.rttCheckState === "locked" &&
      rttMs !== null &&
      this.progress.steps["audio-check"] !== "stale" &&
      !this.deviceChangeInfo?.changed;
    const delayChecking = micDone && this.rttCheckState === "checking";
    const delayRetry = micDone && this.rttCheckState === "retry";

    delayItem.className = `guided-check-item ${
      delayDone
        ? "is-done"
        : delayChecking
          ? "is-checking"
          : delayRetry
            ? "is-warn"
            : micDone
              ? "is-active"
              : ""
    }`.trim();
    delayBadge.textContent = delayDone ? "✓" : "2";
    if (delayDone && rttMs !== null) {
      delayStateEl.textContent = t("guided.s1.statusDelayDone", { ms: rttMs.toFixed(1) });
    } else if (delayChecking) {
      delayStateEl.textContent = t("guided.s1.statusChecking");
    } else if (delayRetry) {
      delayStateEl.textContent = t("guided.s1.statusRetry");
    } else {
      delayStateEl.textContent = t("guided.s1.statusWaiting");
    }

    const connectBtn = $<HTMLButtonElement>("btn-guided-connect");
    const rttBtn = $<HTMLButtonElement>("btn-guided-rtt");
    connectBtn.textContent = engineRunning
      ? t("guided.s1.rerunSoundCheck")
      : t("guided.s1.runSoundCheck");
    connectBtn.disabled = this.rttCheckState === "checking";
    rttBtn.disabled = this.rttCheckState === "checking";

    // Step 2 ear-only hint, range summary & localized idle statuses
    $("guided-ear-only-banner").classList.toggle("hidden", !this.earTrainingOnly || engineRunning);
    this.updateRangeButtons();
    if (activeProfilerStage !== "LowRange") {
      $("guided-low-status").textContent =
        this.guidedLowSamples.length >= TARGET_FRAMES
          ? t("guided.s2.captured")
          : t("guided.s2.waiting");
    }
    if (activeProfilerStage !== "HighRange") {
      $("guided-high-status").textContent =
        this.guidedHighSamples.length >= TARGET_FRAMES
          ? t("guided.s2.captured")
          : t("guided.s2.waiting");
    }

    // Step 2 range summary
    const rangeEl = $("guided-range-summary");
    if (this.progress.detectedRange) {
      const r = this.progress.detectedRange;
      rangeEl.textContent = t("guided.s2.currentRange", {
        range: `${midiToName(r.lowMidi)} – ${midiToName(r.highMidi)}`,
      });
    } else if (latestProfile) {
      rangeEl.textContent = t("guided.s2.currentRange", {
        range: `${midiToName(latestProfile.comfortable_low_midi)} – ${midiToName(
          latestProfile.comfortable_high_midi
        )}`,
      });
    } else {
      rangeEl.textContent = t("guided.s2.notSet");
    }

    // Step 3 warmup timer & root
    $("guided-warmup-root").textContent = t("guided.s3.refTone", {
      note: midiToName(this.getWarmupRootMidi()),
    });
    this.updateWarmupTimerLabel();
    const wBtn = $("btn-guided-warmup-toggle");
    wBtn.textContent = droneEnabled ? t("guided.s3.pause") : t("guided.s3.start");
    wBtn.classList.toggle("btn-recording", droneEnabled);
    wBtn.setAttribute("aria-pressed", String(droneEnabled));

    $("guided-warmup-status").textContent =
      this.warmupRemainingSecs === 0 && this.progress.steps.warmup === "completed"
        ? t("guided.s3.complete")
        : "";

    // Step 4 exercise info
    const suggestion = this.currentDrillSuggestion;
    $("guided-ex-rotation").textContent = t("guided.s4.drillRotation", {
      i: suggestion.rotationIndex + 1,
      n: suggestion.rotationLength,
    });
    if (selectedExercise) {
      const copy = exCopy(selectedExercise);
      $("guided-ex-title").textContent = copy.title;
      $("guided-ex-key").textContent = activeChromaticStep().key_name;
      $("guided-ex-phonetic").textContent = `"${copy.phonetic}"`;
    }
    $("btn-guided-ex-start").textContent = this.lastExerciseFeedback
      ? t("guided.s4.tryAgain")
      : t("guided.s4.start");
    if (!this.earTrainingOnly || engineRunning) {
      $("guided-ex-status").textContent = this.lastExerciseFeedback
        ? localizeHeadline(this.lastExerciseFeedback.headline)
        : t("guided.s4.idle");
    }

    // Step 5 summary
    const saveBtn = $<HTMLButtonElement>("btn-guided-save-journal");
    saveBtn.disabled = this.savingSession || this.savedCurrentTake;
    saveBtn.textContent = this.savingSession
      ? t("guided.s5.saving")
      : this.savedCurrentTake
        ? t("guided.s5.savedBtn")
        : t("guided.s5.save");

    const saveEl = $("guided-save-status");
    if (this.savedCurrentTake) {
      saveEl.className = "result-banner ok";
      saveEl.textContent = t("guided.s5.saved");
    } else if (this.saveErrorMessage) {
      saveEl.className = "result-banner warn";
      saveEl.textContent = this.saveErrorMessage;
    } else {
      saveEl.className = "result-banner hidden";
      saveEl.textContent = "";
    }

    if (this.lastExerciseFeedback) {
      const fb = this.lastExerciseFeedback;
      const isGlide = selectedExercise?.category === "SovtGlide";
      $("guided-sum-target-val").textContent = `${Math.round(
        isGlide ? fb.smoothness_percent : fb.corridor_percent
      )}%`;
      $("guided-sum-flow-val").textContent =
        fb.evaluated_frames > 0 ? `±${fb.mean_abs_cents.toFixed(0)} c` : t("fb.steady");
    } else {
      $("guided-sum-target-val").textContent = "--";
      $("guided-sum-flow-val").textContent = "--";
    }
    const weeklyCount = countSessionsThisWeek(this.progress.sessionDatesIso);
    $("guided-weekly-pill").textContent =
      weeklyCount === 1
        ? t("guided.s5.weeklyOne")
        : t("guided.s5.weeklyMany", { n: weeklyCount });
    const totalCount = this.progress.completedSessionsCount;
    $("guided-sessions-pill").textContent =
      totalCount === 1
        ? t("guided.s5.totalOne")
        : t("guided.s5.totalMany", { n: totalCount });

    syncDroneVolumeControls();
    syncGuideVolumeControls();
  }

  getWarmupRootMidi(): number {
    const raw =
      this.progress.detectedRange?.centerMidi ??
      (latestProfile
        ? 0.5 * (latestProfile.comfortable_low_midi + latestProfile.comfortable_high_midi)
        : 48);
    return Math.max(36, Math.min(72, Math.round(raw)));
  }

  private updateWarmupTimerLabel(): void {
    const mins = Math.floor(this.warmupRemainingSecs / 60);
    const secs = this.warmupRemainingSecs % 60;
    $("guided-warmup-timer").textContent = `${mins}:${String(secs).padStart(2, "0")}`;
  }

  stopWarmupTimer(): void {
    if (this.warmupTimerId !== null) {
      clearInterval(this.warmupTimerId);
      this.warmupTimerId = null;
    }
  }

  async toggleWarmup(): Promise<void> {
    if (droneEnabled) {
      this.stopWarmupTimer();
      this.stopWebAudioFallback();
      await applyDroneConfig(false);
      this.refreshUI();
      return;
    }
    droneRootMidi = this.getWarmupRootMidi();
    droneVoicing = "WarmFifth";
    if (this.warmupRemainingSecs <= 0) {
      this.warmupRemainingSecs = GUIDED_WARMUP_SECS;
    }
    if (this.earTrainingOnly && !engineRunning) {
      if (this.startWebAudioDrone(droneRootMidi)) {
        droneEnabled = true;
      }
    } else {
      await applyDroneConfig(true);
      if (!droneEnabled && this.startWebAudioDrone(droneRootMidi)) {
        droneEnabled = true;
      }
    }
    if (droneEnabled) {
      $("guided-warmup-status").textContent = "";
      this.stopWarmupTimer();
      this.warmupTimerId = window.setInterval(() => {
        if (!this.active || this.progress.currentStep !== "warmup" || !droneEnabled) {
          this.stopWarmupTimer();
          return;
        }
        this.warmupRemainingSecs = Math.max(0, this.warmupRemainingSecs - 1);
        this.updateWarmupTimerLabel();
        if (this.warmupRemainingSecs === 0) {
          this.stopWarmupTimer();
          this.stopWebAudioFallback();
          void applyDroneConfig(false).then(() => {
            this.progress.steps.warmup = "completed";
            saveGuidedProgress(this.progress);
            $("guided-warmup-status").textContent = t("guided.s3.complete");
            this.refreshUI();
          });
        }
      }, 1000);
    }
    this.refreshUI();
  }

  resetWarmup(): void {
    this.stopWarmupTimer();
    this.stopWebAudioFallback();
    this.warmupRemainingSecs = GUIDED_WARMUP_SECS;
    $("guided-warmup-status").textContent = "";
    this.updateWarmupTimerLabel();
    if (droneEnabled) {
      void applyDroneConfig(false).then(() => this.refreshUI());
    }
  }

  async selectExerciseForCurrentSession(): Promise<ExerciseSpec | null> {
    if (exercises.length === 0) {
      await loadExercises();
    }
    const suggestion = getSuggestedGuidedDrill(this.progress.completedSessionsCount);
    this.currentDrillSuggestion = suggestion;
    const drill =
      exercises.find((e) => e.id === suggestion.exerciseId) ??
      exercises.find(
        (e) => e.id === GUIDED_SEQUENCE[suggestion.rotationIndex % GUIDED_SEQUENCE.length]
      ) ??
      exercises[0] ??
      null;
    if (drill) {
      if (selectedExercise?.id !== drill.id) {
        await selectExercise(drill);
      } else {
        await refreshChromaticPlan(drill);
      }
    }
    return drill;
  }

  async onEnterStep(step: GuidedStepId): Promise<void> {
    if (step === "audio-check") {
      if (!engineRunning && !this.earTrainingOnly && (lastKnownInputDevices.length === 0 || lastDeviceListError)) {
        this.showMicRecovery(lastDeviceListError);
      }
    } else if (step === "range-check") {
      if (this.earTrainingOnly && !this.progress.detectedRange) {
        $("guided-range-presets").classList.remove("hidden");
      }
    } else if (step === "warmup") {
      droneRootMidi = this.getWarmupRootMidi();
      this.warmupRemainingSecs = GUIDED_WARMUP_SECS;
      $("guided-warmup-status").textContent = "";
      this.refreshUI();
      markStaticCanvasDirty();
    } else if (step === "exercise") {
      await this.selectExerciseForCurrentSession();
      this.refreshUI();
      markStaticCanvasDirty();
    } else if (step === "summary") {
      this.saveErrorMessage = null;
      this.refreshUI();
    }
  }

  async onExitStep(step: GuidedStepId): Promise<void> {
    this.stopWarmupTimer();
    this.stopWebAudioFallback();
    if (step === "range-check") {
      if (engineRunning && activeProfilerStage !== "Idle") {
        await safeInvoke("set_profiler_stage", { stage: "Idle" }, { silent: true });
        activeProfilerStage = "Idle";
        this.updateRangeButtons();
      }
    } else if (step === "warmup") {
      if (droneEnabled) {
        await applyDroneConfig(false);
      }
    } else if (step === "exercise") {
      if (engineRunning) {
        await safeInvoke("stop_exercise_step", undefined, { silent: true });
      }
    }
  }

  async goToStep(step: GuidedStepId): Promise<void> {
    if (step === this.progress.currentStep && this.active) return;
    const prevStep = this.progress.currentStep;
    const isPracticeStep = (s: GuidedStepId) =>
      s === "warmup" || s === "exercise" || s === "summary";
    const isSetupStep = (s: GuidedStepId) => s === "audio-check" || s === "range-check";
    if (isPracticeStep(prevStep) && isSetupStep(step)) {
      this.returnToPracticeStep = prevStep;
      this.setupUpdatedSinceReenter = false;
    } else if (isPracticeStep(step)) {
      this.returnToPracticeStep = null;
      this.setupUpdatedSinceReenter = false;
    }

    await this.onExitStep(prevStep);
    this.progress.currentStep = step;
    this.progress.lastActiveDateIso = getLocalDateIso();
    saveGuidedProgress(this.progress);
    this.syncDomAttributes();
    this.renderStepper();
    this.refreshUI();
    await this.onEnterStep(step);
    markStaticCanvasDirty();
    schedulePoll();
  }

  async startNextDailySession(): Promise<void> {
    this.savedCurrentTake = false;
    this.saveErrorMessage = null;
    this.lastExerciseFeedback = null;
    latestFeedback = null;
    this.progress.steps.warmup = "pending";
    this.progress.steps.exercise = "pending";
    this.progress.steps.summary = "pending";
    this.progress.lastActiveDateIso = getLocalDateIso();
    saveGuidedProgress(this.progress);
    await this.goToStep("warmup");
  }

  async completeCurrentStep(): Promise<void> {
    const step = this.progress.currentStep;
    const idx = GUIDED_STEP_ORDER.indexOf(step);
    if (step === "audio-check") {
      if (!this.isAudioCheckReady()) {
        this.refreshUI();
        return;
      }
      const activeIn = getActiveInputDeviceLabel();
      if (activeIn) this.progress.lastInputDeviceLabel = activeIn;
      const defaultIn = getDefaultInputDeviceLabel();
      if (defaultIn) this.progress.lastDefaultInputDeviceLabel = defaultIn;
      this.deviceChangeInfo = null;
      this.progress.steps["audio-check"] = "completed";
      saveGuidedProgress(this.progress);
      if (
        this.returnToPracticeStep !== null &&
        this.progress.steps["range-check"] === "completed"
      ) {
        await this.returnToPractice();
        return;
      }
    } else if (step === "range-check") {
      if (!this.progress.detectedRange && !latestProfile) {
        await this.applyFallbackRangePreset("medium", false);
      } else {
        this.progress.steps["range-check"] = "completed";
        saveGuidedProgress(this.progress);
      }
      if (this.returnToPracticeStep !== null) {
        await this.returnToPractice();
        return;
      }
    } else if (step === "summary") {
      if (!this.savedCurrentTake) {
        await this.saveAndFinishSession();
        return;
      }
      await this.startNextDailySession();
      return;
    } else {
      this.progress.steps[step] = "completed";
      saveGuidedProgress(this.progress);
    }

    if (idx + 1 < GUIDED_STEP_ORDER.length) {
      await this.goToStep(GUIDED_STEP_ORDER[idx + 1]);
    } else {
      await this.goToStep("warmup");
    }
  }

  async skipCurrentStep(): Promise<void> {
    const step = this.progress.currentStep;
    if (step === "audio-check") {
      if (this.rttCheckState === "checking") {
        this.rttCheckState = "idle";
      }
      currentMonitorMode = "Off";
      dryMonitorAllowed = false;
      updateMonitorButtons();
      if (engineRunning) {
        await setMonitoringMode("Off");
      }
      this.progress.steps["audio-check"] = "skipped";
      saveGuidedProgress(this.progress);
      await this.goToStep("range-check");
      return;
    }
    if (step === "range-check") {
      const presetsEl = $("guided-range-presets");
      if (presetsEl.classList.contains("hidden") && !this.progress.detectedRange) {
        presetsEl.classList.remove("hidden");
        $("btn-preset-medium").focus();
        return;
      }
      this.progress.steps["range-check"] = "skipped";
      saveGuidedProgress(this.progress);
      await this.goToStep("warmup");
    }
  }

  async applyFallbackRangePreset(
    presetId: GuidedRangePresetId,
    advance = true
  ): Promise<void> {
    const preset = GUIDED_RANGE_PRESETS[presetId];
    const profile = buildVocalProfileFromRange(preset.lowMidi, preset.highMidi, presetId);
    latestProfile = profile;
    renderProfileSummary(profile);
    await safeInvoke("save_vocal_profile", { profile }, { silent: true });

    this.progress.detectedRange = {
      lowMidi: preset.lowMidi,
      highMidi: preset.highMidi,
      centerMidi: 0.5 * (preset.lowMidi + preset.highMidi),
      isFallback: true,
      presetId,
    };
    this.progress.steps["range-check"] = "skipped";
    if (this.isReenteringSetup()) {
      this.setupUpdatedSinceReenter = true;
    }
    saveGuidedProgress(this.progress);
    $("guided-range-presets").classList.add("hidden");
    this.refreshUI();
    if (advance) {
      if (this.returnToPracticeStep !== null) {
        await this.returnToPractice();
      } else {
        await this.goToStep("warmup");
      }
    }
  }

  async recordAudioCheckResult(rttMs: number, inputLabel: string | null): Promise<void> {
    this.progress.calibratedRttMs = rttMs;
    const resolvedLabel = inputLabel ?? getActiveInputDeviceLabel();
    if (resolvedLabel) this.progress.lastInputDeviceLabel = resolvedLabel;
    const defaultIn = getDefaultInputDeviceLabel();
    if (defaultIn) this.progress.lastDefaultInputDeviceLabel = defaultIn;
    this.deviceChangeInfo = null;
    this.rttCheckState = "locked";
    this.progress.steps["audio-check"] = "completed";

    if (rttMs > SAFE_MONITOR_MAX_RTT_MS) {
      dryMonitorAllowed = false;
      currentMonitorMode = "Off";
      updateMonitorButtons();
      if (engineRunning) {
        await setMonitoringMode("Off");
      }
    }

    saveGuidedProgress(this.progress);
    if (this.isReenteringSetup()) {
      this.setupUpdatedSinceReenter = true;
    }
    this.refreshUI();
  }

  updateRangeButtons(): void {
    const lowBtn = $("btn-guided-cap-low");
    const highBtn = $("btn-guided-cap-high");
    const lowActive = activeProfilerStage === "LowRange";
    const highActive = activeProfilerStage === "HighRange";
    lowBtn.classList.toggle("btn-recording", lowActive);
    highBtn.classList.toggle("btn-recording", highActive);
    lowBtn.setAttribute("aria-pressed", String(lowActive));
    highBtn.setAttribute("aria-pressed", String(highActive));
    lowBtn.textContent = lowActive ? t("prof.pause") : t("guided.s2.capLow");
    highBtn.textContent = highActive ? t("prof.pause") : t("guided.s2.capHigh");
  }

  async handleRangeTelemetry(tSnap: TelemetrySnapshot): Promise<void> {
    if (activeProfilerStage === "LowRange") {
      $("guided-low-note").textContent = tSnap.is_voiced ? tSnap.note_name : "--";
      $("guided-low-status").textContent = tSnap.is_voiced
        ? `${tSnap.note_name} · ${tSnap.frequency_hz?.toFixed(0) ?? "--"} Hz`
        : t("guided.s2.listening");
      if (
        tSnap.is_voiced &&
        tSnap.center_midi !== null &&
        tSnap.center_midi >= 33 &&
        tSnap.center_midi <= 84
      ) {
        this.guidedLowSamples.push(tSnap.center_midi);
        const pct = Math.min(100, Math.round((this.guidedLowSamples.length / TARGET_FRAMES) * 100));
        $("guided-low-prog").style.width = `${pct}%`;
        $("guided-low-prog").setAttribute("aria-valuenow", String(pct));
        if (this.guidedLowSamples.length >= TARGET_FRAMES) {
          await safeInvoke("set_profiler_stage", { stage: "Idle" }, { silent: true });
          activeProfilerStage = "Idle";
          $("guided-low-status").textContent = t("guided.s2.captured");
          this.updateRangeButtons();
          await this.tryFinalizeGuidedRange();
        }
      }
    } else if (activeProfilerStage === "HighRange") {
      $("guided-high-note").textContent = tSnap.is_voiced ? tSnap.note_name : "--";
      $("guided-high-yell").classList.toggle("hidden", !tSnap.yelling_reflex_flagged);
      $("guided-high-status").textContent = tSnap.is_voiced
        ? `${tSnap.note_name} · ${tSnap.frequency_hz?.toFixed(0) ?? "--"} Hz`
        : t("guided.s2.listening");
      if (
        tSnap.is_voiced &&
        tSnap.center_midi !== null &&
        tSnap.center_midi >= 45 &&
        tSnap.center_midi <= 96
      ) {
        this.guidedHighSamples.push(tSnap.center_midi);
        const pct = Math.min(
          100,
          Math.round((this.guidedHighSamples.length / TARGET_FRAMES) * 100)
        );
        $("guided-high-prog").style.width = `${pct}%`;
        $("guided-high-prog").setAttribute("aria-valuenow", String(pct));
        if (this.guidedHighSamples.length >= TARGET_FRAMES) {
          await safeInvoke("set_profiler_stage", { stage: "Idle" }, { silent: true });
          activeProfilerStage = "Idle";
          $("guided-high-status").textContent = t("guided.s2.captured");
          this.updateRangeButtons();
          await this.tryFinalizeGuidedRange();
        }
      }
    }
  }

  private async tryFinalizeGuidedRange(): Promise<void> {
    if (this.guidedLowSamples.length < 8 || this.guidedHighSamples.length < 8) return;
    const lowMidi = percentileSorted(this.guidedLowSamples, 0.1);
    const highMidi = percentileSorted(this.guidedHighSamples, 0.9);
    const profile = buildVocalProfileFromRange(lowMidi, highMidi);
    latestProfile = profile;
    renderProfileSummary(profile);
    await safeInvoke("save_vocal_profile", { profile }, { silent: true });

    this.progress.detectedRange = {
      lowMidi: profile.comfortable_low_midi,
      highMidi: profile.comfortable_high_midi,
      centerMidi: 0.5 * (profile.comfortable_low_midi + profile.comfortable_high_midi),
      isFallback: false,
    };
    this.progress.steps["range-check"] = "completed";
    if (this.isReenteringSetup()) {
      this.setupUpdatedSinceReenter = true;
    }
    saveGuidedProgress(this.progress);
    this.refreshUI();
  }

  resetLowCapture(): void {
    this.guidedLowSamples = [];
    $("guided-low-prog").style.width = "0%";
    $("guided-low-prog").setAttribute("aria-valuenow", "0");
  }

  resetHighCapture(): void {
    this.guidedHighSamples = [];
    $("guided-high-prog").style.width = "0%";
    $("guided-high-prog").setAttribute("aria-valuenow", "0");
  }

  recordExerciseTakeCompleted(fb: PhraseFeedback): void {
    this.lastExerciseFeedback = fb;
    latestFeedback = fb;
    this.savedCurrentTake = false;
    this.saveErrorMessage = null;
    this.progress.steps.exercise = "completed";
    saveGuidedProgress(this.progress);
    $("guided-ex-status").textContent = localizeHeadline(fb.headline);
    this.refreshUI();
  }

  async saveAndFinishSession(): Promise<boolean> {
    if (this.savingSession) return false;
    if (this.savedCurrentTake) return true;

    this.savingSession = true;
    this.saveErrorMessage = null;
    this.refreshUI();
    try {
      if (!selectedExercise) {
        await this.selectExerciseForCurrentSession();
      }
      if (!engineRunning && !this.earTrainingOnly) {
        await startEngine(false);
      }
      const saved = await saveCurrentTakeToJournal("studio", { allowWithoutEngine: true });
      if (saved) {
        this.savedCurrentTake = true;
        this.progress = recordCompletedGuidedSession(this.progress);
        saveGuidedProgress(this.progress);
        this.currentDrillSuggestion = getSuggestedGuidedDrill(
          this.progress.completedSessionsCount
        );
        return true;
      }
      this.saveErrorMessage = t("guided.s5.saveFailed");
      return false;
    } finally {
      this.savingSession = false;
      this.refreshUI();
    }
  }
}

const guidedFlow = new GuidedFlowController();

// =========================================================================
// WORKSPACE VIEW SWITCHING
// =========================================================================
async function setAppMode(mode: AppMode): Promise<void> {
  const prevMode = appMode;
  cancelAuditionTimer();
  if (bleedTimerId !== null) {
    clearTimeout(bleedTimerId);
    bleedTimerId = null;
  }

  try {
    if (prevMode !== mode && engineRunning && (prevMode === "studio" || prevMode === "looper")) {
      stopLooperTimer();
      await safeInvoke("stop_exercise_step", undefined, { silent: true });
    }
  } finally {
    viewEpoch += 1;
    appMode = mode;

    $("mode-studio").classList.toggle("active", mode === "studio");
    $("mode-looper").classList.toggle("active", mode === "looper");
    $("mode-journal").classList.toggle("active", mode === "journal");
    $("mode-studio").setAttribute("aria-current", mode === "studio" ? "page" : "false");
    $("mode-looper").setAttribute("aria-current", mode === "looper" ? "page" : "false");
    $("mode-journal").setAttribute("aria-current", mode === "journal" ? "page" : "false");

    $("screen-setup").classList.toggle("hidden", mode !== "setup");
    $("screen-studio").classList.toggle("hidden", mode !== "studio");
    $("screen-looper").classList.toggle("hidden", mode !== "looper");
    $("screen-journal").classList.toggle("hidden", mode !== "journal");
    $("step-stepper").classList.toggle("hidden", mode !== "setup");

    updateQuickConnectBanner();
    updateShortcutHint();
    markStaticCanvasDirty();
  }

  if (mode === "studio") {
    if (exercises.length === 0) await loadExercises();
    else if (selectedExercise) await refreshChromaticPlan(selectedExercise);
  } else if (mode === "looper") {
    if (melodyPhrases.length === 0) await loadMelodyPhrases();
    else markStaticCanvasDirty();
  } else if (mode === "journal") {
    await refreshJournalUI();
  }
}

function updateQuickConnectBanner(): void {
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
function buildStepper(): void {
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
      if (idx === 0 || engineRunning) void goToStep(idx);
    });
    host.appendChild(btn);
  });
}

function updateStepperUI(): void {
  document.querySelectorAll<HTMLButtonElement>("#step-stepper .step-dot").forEach((btn) => {
    const idx = Number(btn.dataset.idx);
    const active = idx === currentStep;
    btn.classList.toggle("active", active);
    btn.classList.toggle("done", !active && completedSteps.has(idx));
    btn.setAttribute("aria-current", active ? "step" : "false");
  });

  const def = STEP_META[currentStep];
  $("step-kicker").textContent = `${t(def.groupKey)} · ${t("step.of", {
    n: currentStep + 1,
    total: STEP_META.length,
  })}`;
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

async function goToStep(stepIdx: number): Promise<void> {
  const clamped = Math.max(0, Math.min(STEP_META.length - 1, stepIdx));
  cancelAuditionTimer();
  if (bleedTimerId !== null) {
    clearTimeout(bleedTimerId);
    bleedTimerId = null;
  }
  if (engineRunning && activeProfilerStage !== "Idle") {
    await safeInvoke("set_profiler_stage", { stage: "Idle" });
    activeProfilerStage = "Idle";
  }
  currentStep = clamped;
  updateStepperUI();
  markStaticCanvasDirty();

  if (currentStep === 7 && engineRunning) {
    await safeInvoke("finalize_profiler");
  }
}

async function refreshDevices(): Promise<void> {
  const res = await safeInvoke<AudioDeviceList>("list_devices");
  if (!res.ok) {
    lastDeviceListError = res.error;
    lastKnownInputDevices = [];
    if (isBeginner()) {
      guidedFlow.showMicRecovery(res.error);
    }
    return;
  }
  lastDeviceListError = null;
  const list = res.data;
  lastKnownInputDevices = list.inputs;
  const inSel = $<HTMLSelectElement>("select-input");
  const outSel = $<HTMLSelectElement>("select-output");
  const gInSel = $<HTMLSelectElement>("guided-select-input");
  const gOutSel = $<HTMLSelectElement>("guided-select-output");
  inSel.innerHTML = "";
  outSel.innerHTML = "";
  gInSel.innerHTML = "";
  gOutSel.innerHTML = "";

  const preferredIn = savedCalibration?.input_device_name ?? null;
  const preferredOut = savedCalibration?.output_device_name ?? null;
  const hasPreferredIn = Boolean(preferredIn && list.inputs.some((d) => d.name === preferredIn));
  const hasPreferredOut = Boolean(preferredOut && list.outputs.some((d) => d.name === preferredOut));
  const defSuffix = t("s1.defaultSuffix");

  for (const dev of list.inputs) {
    const label = `${dev.name}${dev.is_default ? defSuffix : ""}`;
    const selected = hasPreferredIn ? dev.name === preferredIn : dev.is_default;
    const opt = document.createElement("option");
    opt.value = dev.name;
    opt.textContent = label;
    opt.dataset.deviceName = dev.name;
    opt.dataset.isDefault = String(dev.is_default);
    if (selected) opt.selected = true;
    inSel.appendChild(opt);

    const gOpt = document.createElement("option");
    gOpt.value = dev.name;
    gOpt.textContent = label;
    gOpt.dataset.deviceName = dev.name;
    gOpt.dataset.isDefault = String(dev.is_default);
    if (selected) gOpt.selected = true;
    gInSel.appendChild(gOpt);
  }
  for (const dev of list.outputs) {
    const label = `${dev.name}${dev.is_default ? defSuffix : ""}`;
    const selected = hasPreferredOut ? dev.name === preferredOut : dev.is_default;
    const opt = document.createElement("option");
    opt.value = dev.name;
    opt.textContent = label;
    opt.dataset.deviceName = dev.name;
    opt.dataset.isDefault = String(dev.is_default);
    if (selected) opt.selected = true;
    outSel.appendChild(opt);

    const gOpt = document.createElement("option");
    gOpt.value = dev.name;
    gOpt.textContent = label;
    gOpt.dataset.deviceName = dev.name;
    gOpt.dataset.isDefault = String(dev.is_default);
    if (selected) gOpt.selected = true;
    gOutSel.appendChild(gOpt);
  }

  if (list.inputs.length === 0 && isBeginner() && !guidedFlow.isEarTrainingOnly()) {
    guidedFlow.showMicRecovery(null);
  }
}

async function startEngine(playWelcomeChord = true): Promise<boolean> {
  if (startEnginePromise) {
    return startEnginePromise;
  }

  const startBtn = $<HTMLButtonElement>("btn-start-engine");
  const qcBtn = $<HTMLButtonElement>("btn-quick-connect");
  startBtn.disabled = true;
  qcBtn.disabled = true;

  lastStartEngineError = null;
  startEnginePromise = (async () => {
    const inputDevice =
      $<HTMLSelectElement>("select-input").value || savedCalibration?.input_device_name || null;
    const outputDevice =
      $<HTMLSelectElement>("select-output").value || savedCalibration?.output_device_name || null;

    const res = await safeInvoke<number>("start_engine", {
      inputDevice,
      outputDevice,
      noiseGateDbfs,
    });
    if (!res.ok) {
      engineRunning = false;
      lastStartEngineError = res.error;
      return false;
    }

    engineRunning = true;
    activeSampleRate = res.data;
    completedSteps.add(0);
    guidedFlow.hideMicRecovery();
    if (isBeginner() && guidedFlow.getCurrentStep() === "audio-check") {
      guidedFlow.markSetupUpdated();
    }

    const gProg = guidedFlow.getProgress();
    if (
      isBeginner() &&
      (gProg.steps["audio-check"] === "skipped" ||
        (gProg.calibratedRttMs !== null && gProg.calibratedRttMs > SAFE_MONITOR_MAX_RTT_MS))
    ) {
      dryMonitorAllowed = false;
      await setMonitoringMode("Off");
    }

    $("disconnect-banner").classList.add("hidden");
    const pill = $("btn-open-setup");
    pill.textContent = `${t("audio.ready")} · ${Math.round(res.data / 1000)} kHz`;
    pill.className = "pill pill-btn pill-live";

    $("step1-meter-box").classList.remove("hidden");
    startBtn.textContent = t("s1.reconnect");
    updateStepperUI();
    updateQuickConnectBanner();
    guidedFlow.refreshUI();
    schedulePoll();

    // Isolated so chord playback failure never marks the running engine as stopped.
    if (playWelcomeChord) {
      await safeInvoke(
        "play_i_chord",
        { rootMidi: 60, durationBeats: 2.0, bpm: 92.0 },
        { silent: true }
      );
    }
    return true;
  })().finally(() => {
    startEnginePromise = null;
    startBtn.disabled = false;
    qcBtn.disabled = false;
  });

  return startEnginePromise;
}

function updateMonitorButtons(): void {
  $<HTMLButtonElement>("btn-mode-dry").disabled = !dryMonitorAllowed;
  document.querySelectorAll("#monitor-mode-group .seg-btn").forEach((el) => {
    const active = el.getAttribute("data-mode") === currentMonitorMode;
    el.classList.toggle("active", active);
    el.setAttribute("aria-pressed", String(active));
  });
  $("monitor-safety-tag").textContent = dryMonitorAllowed ? t("s4.lowLat") : t("s4.safeMode");
}

async function setMonitoringMode(mode: MonitoringMode): Promise<void> {
  if (!engineRunning) return;
  const res = await safeInvoke<MonitoringMode>("set_monitoring_mode", { mode });
  if (res.ok) {
    currentMonitorMode = res.data;
    updateMonitorButtons();
  }
}

function renderProfileSummary(p: VocalProfile): void {
  completedSteps.add(7);
  $("prof-archetype").textContent = localizeArchetype(currentLang, p.archetype);
  $("stat-speaking").textContent = midiToName(p.speaking_midi);
  $("stat-range").textContent = `${midiToName(p.comfortable_low_midi)} – ${midiToName(
    p.comfortable_high_midi
  )}`;
  $("stat-bridge").textContent = `${midiToName(p.passaggio_low_midi)} – ${midiToName(
    p.passaggio_high_midi
  )}`;
  $<HTMLInputElement>("slider-pass-low").value = p.passaggio_low_midi.toFixed(1);
  $<HTMLInputElement>("slider-pass-high").value = p.passaggio_high_midi.toFixed(1);
  $("pass-low-val").textContent = midiToName(p.passaggio_low_midi);
  $("pass-high-val").textContent = midiToName(p.passaggio_high_midi);
  updateStepperUI();
  markStaticCanvasDirty();
}

async function toggleProfilerStage(stage: "Speaking" | "LowRange" | "HighRange"): Promise<void> {
  if (!engineRunning) return;
  const next: ProfilerStage = activeProfilerStage === stage ? "Idle" : stage;
  const res = await safeInvoke("set_profiler_stage", { stage: next });
  if (res.ok) {
    activeProfilerStage = next;
    updateProfilerButtons();
  }
}

function updateProfilerButtons(): void {
  const specs: [string, ProfilerStage, string][] = [
    ["btn-prof-speaking", "Speaking", "s5.btn"],
    ["btn-prof-low", "LowRange", "s6.btn"],
    ["btn-prof-high", "HighRange", "s7.btn"],
  ];
  for (const [id, stage, idleKey] of specs) {
    const btn = $(id);
    const active = activeProfilerStage === stage;
    const nextText = active ? t("prof.pause") : t(idleKey);
    if (btn.textContent !== nextText) btn.textContent = nextText;
    btn.classList.toggle("btn-recording", active);
    btn.setAttribute("aria-pressed", String(active));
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

async function loadExercises(): Promise<void> {
  const [builtinsRes, packsRes] = await Promise.all([
    safeInvoke<ExerciseSpec[]>("list_exercises"),
    safeInvoke<ExercisePack[]>("list_exercise_packs", undefined, { silent: true }),
  ]);
  if (!builtinsRes.ok) return;
  exercises = builtinsRes.data;
  exercisePacks = packsRes.ok ? packsRes.data : [];
  renderExerciseSidebar();
  const initial = exercises.find((e) => e.id === "sovt-5-siren") || exercises[0];
  if (initial) await selectExercise(initial);
}

function createExerciseButton(ex: ExerciseSpec, title: string, phonetic: string): HTMLButtonElement {
  const btn = document.createElement("button");
  btn.type = "button";
  const active = selectedExercise?.id === ex.id;
  btn.className = `ex-item ${active ? "active" : ""}`;
  btn.dataset.exId = ex.id;
  btn.setAttribute("aria-pressed", String(active));

  const titleSpan = document.createElement("span");
  titleSpan.className = "ex-item-title";
  titleSpan.textContent = title;
  const subSpan = document.createElement("span");
  subSpan.className = "ex-item-sub";
  subSpan.textContent = phonetic;
  btn.appendChild(titleSpan);
  btn.appendChild(subSpan);
  btn.addEventListener("click", () => {
    guidedActive = false;
    updateGuidedUI();
    void selectExercise(ex);
  });
  return btn;
}

function renderExerciseSidebar(): void {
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
      container.appendChild(createExerciseButton(ex, copy.title, copy.phonetic));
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
      delBtn.setAttribute("aria-label", `${t("pack.delete")}: ${pack.name}`);
      delBtn.textContent = "✕";
      delBtn.addEventListener("click", async () => {
        const delRes = await safeInvoke("delete_exercise_pack", { packId: pack.id });
        if (delRes.ok) await loadExercises();
      });
      hdrRow.appendChild(h);
      hdrRow.appendChild(delBtn);
      container.appendChild(hdrRow);

      for (const ex of pack.exercises) {
        container.appendChild(createExerciseButton(ex, ex.title, ex.phonetic_prompt));
      }
    }
  }
}

function updateGuidedUI(): void {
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

async function startGuidedSession(): Promise<void> {
  if (!engineRunning) {
    const ok = await startEngine(false);
    if (!ok) return;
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

async function advanceGuidedExercise(): Promise<void> {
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

async function selectExercise(ex: ExerciseSpec): Promise<void> {
  const mySeq = ++selectExSeq;
  selectedExercise = ex;
  spectrogramHistory.length = 0;
  studioBpm = Math.round(ex.default_bpm);
  studioBreathBeats = ex.default_breath_beats;
  blindMode = isBeginner() ? false : ex.blind_mode_default;
  if (!userAdjustedGuideLevel) {
    studioGuideLevel = isBeginner() || ex.guide_melody_default ? 0.85 : 0.0;
  }

  $<HTMLInputElement>("studio-bpm").value = String(studioBpm);
  $("studio-bpm-val").textContent = `${studioBpm} BPM`;
  syncGuideVolumeControls();
  $<HTMLInputElement>("toggle-blind").checked = blindMode;

  document.querySelectorAll("#breath-seg .mini-seg-btn").forEach((b) => {
    const active = Number(b.getAttribute("data-beats")) === studioBreathBeats;
    b.classList.toggle("active", active);
    b.setAttribute("aria-pressed", String(active));
  });
  document.querySelectorAll("#exercise-list .ex-item").forEach((el) => {
    const active = el.getAttribute("data-ex-id") === ex.id;
    el.classList.toggle("active", active);
    el.setAttribute("aria-pressed", String(active));
  });

  await refreshChromaticPlan(ex, mySeq);
  if (mySeq !== selectExSeq) return;
  resetFeedbackUI();
  markStaticCanvasDirty();
  if (engineRunning) {
    await safeInvoke("stop_exercise_step", undefined, { silent: true });
  }
}

async function refreshChromaticPlan(ex: ExerciseSpec, expectedSeq?: number): Promise<void> {
  const reqSeq = expectedSeq ?? ++selectExSeq;
  const res = await safeInvoke<ChromaticStep[]>("get_chromatic_plan", {
    exerciseId: ex.id,
    customProfile: latestProfile,
  });
  if (!res.ok || reqSeq !== selectExSeq) return;
  chromaticPlan = res.data;
  planStepIdx = 0;
  updateCueBanner();
  markStaticCanvasDirty();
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

function updateCueBanner(): void {
  if (!selectedExercise) return;
  const step = activeChromaticStep();
  const copy = exCopy(selectedExercise);
  $("studio-ex-title").textContent = copy.title;
  $("studio-ex-tip").textContent = step.touches_passaggio
    ? `${copy.tip}${t("cue.bridgeTip")}`
    : copy.tip;
  $("studio-key-label").textContent = `${step.key_name} · ${planStepIdx + 1} / ${Math.max(
    1,
    chromaticPlan.length
  )}`;
  $("studio-phonetic").textContent = `"${copy.phonetic}"`;
  $("studio-passaggio-badge").textContent = isBeginner() ? t("cue.bridgeB") : t("cue.bridgeS");
  $("studio-passaggio-badge").classList.toggle("hidden", !step.touches_passaggio);
}

function resetFeedbackUI(): void {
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

function renderFeedback(fb: PhraseFeedback): void {
  latestFeedback = fb;
  const isGlide = selectedExercise?.category === "SovtGlide";
  $("fb-headline").textContent = localizeHeadline(fb.headline);
  $("fb-primary-label").textContent = isGlide ? t("fb.smoothness") : t("fb.corridor");
  $("fb-primary-val").textContent = `${Math.round(
    isGlide ? fb.smoothness_percent : fb.corridor_percent
  )}%`;
  $("fb-cents-val").textContent =
    fb.evaluated_frames > 0 ? `±${fb.mean_abs_cents.toFixed(0)} c` : "--";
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

async function startActivePhrase(useV7Override?: boolean): Promise<void> {
  if (!selectedExercise) return;
  if (!engineRunning) {
    const ok = await startEngine(false);
    if (!ok) return;
  }
  const step = activeChromaticStep();
  autoMirrorTriggeredForRun = false;
  lastLessonStage = "Contextualize";
  resetFeedbackUI();

  const res = await safeInvoke("start_exercise_step", {
    exerciseId: selectedExercise.id,
    rootMidi: step.root_midi,
    bpm: studioBpm,
    breathBeats: studioBreathBeats,
    useV7Modulation: useV7Override ?? step.use_v7_modulation,
    guideLevel: studioGuideLevel,
  });
  if (res.ok) {
    setStatus(`${exCopy(selectedExercise).title} · ${step.key_name}`);
  }
}

async function stepChromaticKey(delta: number): Promise<void> {
  if (!selectedExercise || chromaticPlan.length === 0) return;
  planStepIdx = (planStepIdx + delta + chromaticPlan.length) % chromaticPlan.length;
  updateCueBanner();
  await startActivePhrase(delta > 0);
}

function updateLoopBar(stage: LessonStage): void {
  $("loop-step-1").classList.toggle("active", stage === "Contextualize");
  $("loop-step-2").classList.toggle("active", stage === "AudiateBreathe");
  $("loop-step-3").classList.toggle("active", stage === "Sing");
  $("loop-step-4").classList.toggle("active", stage === "Review");
}

// =========================================================================
// STUDIO INSPECTOR
// =========================================================================
async function setInspectorOpen(open: boolean): Promise<void> {
  inspectorOpen = open;
  if (!open) spectrogramHistory.length = 0;
  $("inspector-drawer").classList.toggle("hidden", !open);
  const toggleBtn = $("btn-toggle-inspector");
  toggleBtn.classList.toggle("active", open);
  toggleBtn.setAttribute("aria-expanded", String(open));
  if (engineRunning) {
    await safeInvoke("set_inspector_enabled", { enabled: open });
  }
  markStaticCanvasDirty();
}

// =========================================================================
// DRONE / TANPURA
// =========================================================================
function syncGuideVolumeControls(): void {
  const pct = Math.round(studioGuideLevel * 100);
  $<HTMLInputElement>("studio-guide-fader").value = String(pct);
  $("studio-guide-val").textContent = `${pct}%`;
  $<HTMLInputElement>("guided-ex-volume").value = String(pct);
  $("guided-ex-volume-val").textContent = `${pct}%`;
}

function syncDroneVolumeControls(): void {
  const pct = Math.round(droneGain * 100);
  $<HTMLInputElement>("drone-gain").value = String(pct);
  $("drone-gain-val").textContent = `${pct}%`;
  $<HTMLInputElement>("guided-warmup-volume").value = String(pct);
  $("guided-warmup-volume-val").textContent = `${pct}%`;
}

function syncDroneUI(): void {
  $("drone-pill").textContent = droneEnabled ? midiToName(droneRootMidi) : t("drone.off");
  $("drone-pill").style.color = droneEnabled ? "var(--emerald)" : "";
  const toggleBtn = $("btn-drone-toggle");
  toggleBtn.textContent = droneEnabled ? t("drone.stop") : t("drone.start");
  toggleBtn.classList.toggle("btn-recording", droneEnabled);
  toggleBtn.setAttribute("aria-pressed", String(droneEnabled));
  $("drone-root-val").textContent = midiToName(droneRootMidi);
}

async function applyDroneConfig(enabled: boolean): Promise<void> {
  if (enabled && !engineRunning) {
    const ok = await startEngine(false);
    if (!ok) {
      droneEnabled = false;
      syncDroneUI();
      return;
    }
  }
  if (!enabled) {
    dronePitchHistory.length = 0;
  }
  if (engineRunning) {
    const res = await safeInvoke("set_drone_config", {
      enabled,
      rootMidi: droneRootMidi,
      voicing: droneVoicing,
      gain: droneGain,
    });
    if (!res.ok) {
      syncDroneUI();
      return;
    }
  }
  droneEnabled = enabled;
  syncDroneUI();
  if (!enabled) updateCueBanner();
}

// =========================================================================
// MIDI MELODY PHRASE LOOPER
// =========================================================================
async function loadMelodyPhrases(): Promise<void> {
  const res = await safeInvoke<MelodyPhrase[]>("list_melody_phrases");
  if (!res.ok) return;
  melodyPhrases = res.data;
  renderLooperPhraseList();
  if (!selectedMelody && melodyPhrases.length > 0) {
    await selectMelodyPhrase(melodyPhrases[0]);
  }
}

function renderLooperPhraseList(): void {
  const list = $("looper-phrase-list");
  list.innerHTML = "";
  for (const p of melodyPhrases) {
    const row = document.createElement("div");
    row.className = "ex-item-row";

    const btn = document.createElement("button");
    btn.type = "button";
    const active = selectedMelody?.id === p.id;
    btn.className = `ex-item ${active ? "active" : ""}`;
    btn.setAttribute("aria-pressed", String(active));
    const titleSpan = document.createElement("span");
    titleSpan.className = "ex-item-title";
    titleSpan.textContent = p.title;
    const subSpan = document.createElement("span");
    subSpan.className = "ex-item-sub";
    subSpan.textContent = `${t("lp.barsCount", { n: p.total_bars })} · ${Math.round(
      p.default_bpm
    )} BPM`;
    btn.appendChild(titleSpan);
    btn.appendChild(subSpan);
    btn.addEventListener("click", () => void selectMelodyPhrase(p));
    row.appendChild(btn);

    if (p.id.startsWith("custom-")) {
      const del = document.createElement("button");
      del.type = "button";
      del.className = "ex-del-btn";
      del.title = t("lp.deleteCustom");
      del.setAttribute("aria-label", `${t("lp.deleteCustom")}: ${p.title}`);
      del.textContent = "✕";
      del.addEventListener("click", async () => {
        const res = await safeInvoke("delete_melody_phrase", { phraseId: p.id });
        if (res.ok) {
          if (selectedMelody?.id === p.id) selectedMelody = null;
          await loadMelodyPhrases();
        }
      });
      row.appendChild(del);
    }

    list.appendChild(row);
  }
}

async function selectMelodyPhrase(p: MelodyPhrase): Promise<void> {
  stopLooperTimer();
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

function populateBarSelectors(totalBars: number): void {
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

function updateLooperSubLabel(): void {
  const rangeStr = t("lp.barsRange", { a: looperStartBar, b: looperEndBar });
  $("looper-sub").textContent = `${rangeStr} · ${t("lp.guideFader")}: ${Math.round(
    looperGuideLevel * 100
  )}%`;
}

async function updateLooperPreview(): Promise<void> {
  if (!selectedMelody) return;
  const mySeq = ++looperPreviewSeq;
  const melody = selectedMelody;
  looperEndBar = Math.max(looperStartBar, Math.min(looperStartBar + 3, looperEndBar));
  $<HTMLSelectElement>("loop-end-bar").value = String(looperEndBar);

  const res = await safeInvoke<[ExerciseSpec, number]>("preview_melody_slice", {
    phraseId: melody.id,
    startBar: looperStartBar,
    endBar: looperEndBar,
    transposeSemitones: looperTranspose,
  });
  if (!res.ok || mySeq !== looperPreviewSeq) return;
  const [spec, root] = res.data;
  looperActiveSpec = spec;
  looperActiveRoot = root;

  const rangeStr = t("lp.barsRange", { a: looperStartBar, b: looperEndBar });
  $("looper-title").textContent = melody.title;
  updateLooperSubLabel();
  $("looper-range-badge").textContent = `${rangeStr} (${t("lp.beatsCount", {
    n: spec.sing_beats,
  })} · ${midiToName(root)})`;
  markStaticCanvasDirty();
}

async function triggerLooperRun(): Promise<void> {
  if (!selectedMelody) return;
  if (!engineRunning) {
    const ok = await startEngine(false);
    if (!ok) return;
  }
  looperRunning = true;
  looperLastStage = "Contextualize";
  const res = await safeInvoke<[ExerciseSpec, number]>("start_melody_loop", {
    phraseId: selectedMelody.id,
    startBar: looperStartBar,
    endBar: looperEndBar,
    transposeSemitones: looperTranspose,
    bpm: looperBpm,
    breathBeats: 2,
    guideLevel: looperGuideLevel,
  });
  if (!res.ok) {
    looperRunning = false;
    return;
  }
  const [spec, root] = res.data;
  looperActiveSpec = spec;
  looperActiveRoot = root;
}

// =========================================================================
// OFFLINE VOICE JOURNAL
// =========================================================================
async function replayMirrorForDuration(singBeats: number, bpm: number): Promise<void> {
  if (!engineRunning) return;
  const singSecs = (singBeats * 60.0) / Math.max(30, bpm);
  await safeInvoke("replay_vocal_mirror", {
    durationSecs: Math.max(1.5, Math.min(25.0, singSecs + 0.3)),
    preferLastPhrase: true,
  });
}

async function saveCurrentTakeToJournal(
  source: "studio" | "looper",
  options?: { allowWithoutEngine?: boolean }
): Promise<boolean> {
  if (!engineRunning && !options?.allowWithoutEngine) return false;
  const spec = source === "studio" ? selectedExercise : looperActiveSpec;
  const fb = source === "studio" ? latestFeedback : looperFeedback;
  if (!spec) return false;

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

  const res = await safeInvoke<JournalEntry>("save_journal_take", {
    entry,
    durationSecs: Math.max(2.0, Math.min(25.0, singSecs + 0.3)),
  });
  if (res.ok) {
    const saved = res.data;
    setStatus(
      currentLang === "es"
        ? `Guardado "${saved.exercise_title}" (${saved.key_name}) en tu Diario local.`
        : `Saved "${saved.exercise_title}" (${saved.key_name}) to your offline Journal.`
    );
    return true;
  }
  return false;
}

async function refreshJournalUI(): Promise<void> {
  const [dirRes, entriesRes] = await Promise.all([
    safeInvoke<string>("get_journal_dir"),
    safeInvoke<JournalEntry[]>("list_journal_entries"),
  ]);
  if (!dirRes.ok || !entriesRes.ok) return;
  const dir = dirRes.data;
  const entries = entriesRes.data;

  $("journal-path-pill").textContent = `${t("jn.offlinePrefix")}: ${dir}`;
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
    const empty = document.createElement("div");
    empty.className = "empty-state";
    empty.textContent = t("jn.empty");
    list.appendChild(empty);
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
    metaEl.textContent = `${dateStr} · ${e.key_name} · ${Math.round(e.bpm)} BPM · ${Math.round(
      e.corridor_percent
    )}%${vibText}`;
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
      if (!engineRunning) {
        const ok = await startEngine(false);
        if (!ok) return;
      }
      await safeInvoke("play_journal_take", { id: e.id });
    });

    delBtn.addEventListener("click", async () => {
      const delRes = await safeInvoke("delete_journal_entry", { id: e.id });
      if (delRes.ok) await refreshJournalUI();
    });

    noteInput.addEventListener("change", async () => {
      await safeInvoke("update_journal_notes", { id: e.id, notes: noteInput.value });
    });

    list.appendChild(card);
  }
}

// =========================================================================
// 60 FPS POLLING LOOP (IDLE-PAUSING & POST-AWAIT VIEW-EPOCH GUARDED)
// =========================================================================
async function updateProfilerStepProgress(
  samples: number,
  stepIdx: number,
  stage: ProfilerStage,
  progId: string,
  cntId: string,
  noteId: string,
  hzId: string,
  activeKey: string,
  promptKey: string,
  tSnap: TelemetrySnapshot
): Promise<void> {
  const pct = Math.min(100, Math.round((samples / TARGET_FRAMES) * 100));
  const progEl = $(progId);
  progEl.style.width = `${pct}%`;
  progEl.setAttribute("aria-valuenow", String(pct));

  const cntText =
    samples >= TARGET_FRAMES
      ? t("prof.captured")
      : t("prof.frames", { n: samples, target: TARGET_FRAMES });
  const cntEl = $(cntId);
  if (cntEl.textContent !== cntText) cntEl.textContent = cntText;

  if (samples >= TARGET_FRAMES && !completedSteps.has(stepIdx)) {
    completedSteps.add(stepIdx);
    if (activeProfilerStage === stage) {
      await safeInvoke("set_profiler_stage", { stage: "Idle" }, { silent: true });
    }
    updateStepperUI();
  }
  if (currentStep === stepIdx) {
    $(noteId).textContent = tSnap.is_voiced ? tSnap.note_name : "--";
    $(hzId).textContent = tSnap.frequency_hz
      ? `${tSnap.frequency_hz.toFixed(1)} Hz`
      : activeProfilerStage === stage
        ? t(activeKey)
        : t(promptKey);
  }
}

function makeEmptyLesson(rootMidi: number, bpm: number, breathBeats: number, singBeats: number): LessonStateSnapshot {
  return {
    stage: "Idle",
    exercise_id: null,
    root_midi: rootMidi,
    bpm,
    context_beats: 2,
    breath_beats: breathBeats,
    sing_beats: singBeats,
    elapsed_beats: 0,
    sing_beat: -4,
    breath_beat_num: 0,
    trace: [],
    feedback: null,
  };
}

async function pollLoop(now = performance.now()): Promise<void> {
  rafId = null;
  if (!shouldKeepPolling()) return;

  if (now - lastPollMs < 16) {
    schedulePoll();
    return;
  }
  lastPollMs = now;

  const epochAtStart = viewEpoch;
  const modeAtStart = appMode;
  const beginnerAtStart = isBeginner();

  if (engineRunning && (beginnerAtStart ? guidedFlow.getCurrentStep() !== "summary" : modeAtStart !== "journal")) {
    const tRes = await safeInvoke<TelemetrySnapshot>("get_telemetry", undefined, { silent: true });
    if (
      !tRes.ok ||
      !engineRunning ||
      viewEpoch !== epochAtStart ||
      (beginnerAtStart ? !isBeginner() : isBeginner() || appMode !== modeAtStart)
    ) {
      schedulePoll();
      return;
    }
    const tSnap = tRes.data;
    activeProfilerStage = tSnap.profiler_stage;

    // Update or clear disconnect banner cleanly on recovery
    if (tSnap.stream_error) {
      $("disconnect-banner").classList.remove("hidden");
      $("disconnect-detail").textContent = tSnap.stream_error;
      $("btn-open-setup").className = "pill pill-btn pill-warn";
    } else {
      $("disconnect-banner").classList.add("hidden");
      $("btn-open-setup").className = "pill pill-btn pill-live";
    }

    if (beginnerAtStart) {
      const gStep = guidedFlow.getCurrentStep();
      if (gStep === "audio-check") {
        if (tSnap.stream_error) {
          guidedFlow.showMicRecovery(tSnap.stream_error);
        }
        $("guided-audio-dbfs").textContent = `${tSnap.rms_dbfs.toFixed(1)} dBFS`;
        $("guided-audio-status").textContent = tSnap.is_voiced
          ? t("s1.heard", { note: tSnap.note_name })
          : t("guided.s1.connected");
        drawMeter(
          $<HTMLCanvasElement>("guided-meter-canvas"),
          tSnap.rms_dbfs,
          tSnap.is_voiced,
          false,
          noiseGateDbfs
        );
        if (tSnap.latency_result) {
          const lr = tSnap.latency_result;
          const latKey = `${lr.rtt_samples}:${lr.locked}:${lr.dry_monitor_allowed}`;
          if (latKey !== lastLatencyKey) {
            lastLatencyKey = latKey;
            if (lr.locked) {
              dryMonitorAllowed = lr.dry_monitor_allowed;
              updateMonitorButtons();
              if (lastAppliedRtt !== lr.rtt_samples) {
                lastAppliedRtt = lr.rtt_samples;
                await safeInvoke("apply_latency_calibration", {
                  rttSamples: lr.rtt_samples,
                  rttMs: lr.rtt_ms,
                  dryAllowed: lr.dry_monitor_allowed,
                });
              }
              await guidedFlow.recordAudioCheckResult(lr.rtt_ms, getActiveInputDeviceLabel());
            } else {
              guidedFlow.setRttCheckState("retry");
            }
          }
        }
      } else if (gStep === "range-check") {
        await guidedFlow.handleRangeTelemetry(tSnap);
      } else if (gStep === "warmup") {
        dronePitchHistory.push(tSnap.center_midi);
        if (dronePitchHistory.length > 180) dronePitchHistory.shift();
        drawDroneCanvas({
          canvas: $<HTMLCanvasElement>("guided-warmup-canvas"),
          rootMidi: guidedFlow.getWarmupRootMidi(),
          liveCenterMidi: tSnap.center_midi,
          history: dronePitchHistory,
          intervalLabels: {
            root: t("drone.iv.root"),
            maj3: t("drone.iv.maj3"),
            fourth: t("drone.iv.fourth"),
            fifth: t("drone.iv.fifth"),
            oct: t("drone.iv.oct"),
          },
          renderMode: "beginner",
          noteAxisLabel: t("guided.canvas.noteAxis"),
        });
      } else if (gStep === "exercise") {
        const lessonRes = await safeInvoke<LessonStateSnapshot>("get_lesson_state", undefined, {
          silent: true,
        });
        if (!lessonRes.ok || !engineRunning || !isBeginner() || guidedFlow.getCurrentStep() !== "exercise") {
          schedulePoll();
          return;
        }
        const lesson = lessonRes.data;
        const step = activeChromaticStep();
        const root = lesson.stage === "Idle" ? step.root_midi : lesson.root_midi;
        $("guided-loop-1").classList.toggle("active", lesson.stage === "Contextualize");
        $("guided-loop-2").classList.toggle("active", lesson.stage === "AudiateBreathe");
        $("guided-loop-3").classList.toggle("active", lesson.stage === "Sing");
        $("guided-loop-4").classList.toggle("active", lesson.stage === "Review");

        drawCorridorCanvas({
          canvas: $<HTMLCanvasElement>("guided-exercise-canvas"),
          spec: selectedExercise,
          root,
          lesson,
          liveCenterMidi: tSnap.center_midi,
          hideTraceNow: false,
          profile: latestProfile,
          higherLabel: t("canvas.higher"),
          lowerLabel: t("canvas.lower"),
          renderMode: "beginner",
          axisLabels: {
            noteAxis: t("guided.canvas.noteAxis"),
            targetLane: t("guided.canvas.targetLane"),
          },
        });

        const ov = $("guided-exercise-overlay");
        if (lesson.stage === "Contextualize" && selectedExercise) {
          ov.classList.remove("hidden");
          $("guided-overlay-title").textContent = t("ov.listenChord");
          $("guided-overlay-sub").textContent = t("ov.keySub", { key: step.key_name });
        } else if (lesson.stage === "AudiateBreathe") {
          ov.classList.remove("hidden");
          $("guided-overlay-title").textContent = t("ov.breatheB");
          $("guided-overlay-sub").textContent = t("ov.beatSub", {
            i: lesson.breath_beat_num,
            n: lesson.breath_beats,
          });
        } else {
          ov.classList.add("hidden");
        }

        if (lesson.stage === "Review" && lastLessonStage !== "Review") {
          if (lesson.feedback) {
            guidedFlow.recordExerciseTakeCompleted(lesson.feedback);
          }
          if (autoMirror && !autoMirrorTriggeredForRun && selectedExercise) {
            autoMirrorTriggeredForRun = true;
            await replayMirrorForDuration(selectedExercise.sing_beats, studioBpm);
          }
        }
        lastLessonStage = lesson.stage;
      }
    } else if (modeAtStart === "setup") {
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
        drawMeter(
          $<HTMLCanvasElement>("meter-step1"),
          tSnap.rms_dbfs,
          tSnap.is_voiced,
          false,
          noiseGateDbfs
        );
      }
      if (currentStep === 1) {
        $("step2-dbfs").textContent = `${tSnap.rms_dbfs.toFixed(1)} dBFS`;
        drawMeter(
          $<HTMLCanvasElement>("meter-step2"),
          tSnap.rms_dbfs,
          tSnap.is_voiced,
          true,
          noiseGateDbfs
        );
      }
      if (tSnap.noise_floor_result) {
        const nf = tSnap.noise_floor_result;
        const nfKey = `${nf.p95_dbfs.toFixed(2)}:${nf.recommended_gate_dbfs.toFixed(2)}`;
        if (nfKey !== lastNoiseFloorKey) {
          lastNoiseFloorKey = nfKey;
          noiseGateDbfs = nf.recommended_gate_dbfs;
          $<HTMLInputElement>("slider-gate").value = nf.recommended_gate_dbfs.toFixed(1);
          $("gate-val").textContent = `${nf.recommended_gate_dbfs.toFixed(1)} dBFS`;
          const el = $("res-noise");
          el.className = "result-banner ok";
          el.textContent = t("s2.done", {
            p95: nf.p95_dbfs.toFixed(1),
            gate: nf.recommended_gate_dbfs.toFixed(1),
          });
        }
        if (!completedSteps.has(1)) {
          completedSteps.add(1);
          updateStepperUI();
        }
      }
      if (tSnap.bleed_result && currentStep === 2) {
        const bl = tSnap.bleed_result;
        const el = $("res-bleed");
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
        if (latKey !== lastLatencyKey) {
          lastLatencyKey = latKey;
          const el = $("res-latency");
          if (lr.locked) {
            dryMonitorAllowed = lr.dry_monitor_allowed;
            updateMonitorButtons();
            el.className = "result-banner ok";
            el.textContent = lr.dry_monitor_allowed
              ? t("s4.lockedDry", { ms: lr.rtt_ms.toFixed(1) })
              : t("s4.lockedSafe", { ms: lr.rtt_ms.toFixed(1) });
            if (lastAppliedRtt !== lr.rtt_samples) {
              lastAppliedRtt = lr.rtt_samples;
              await safeInvoke("apply_latency_calibration", {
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
      }

      if (viewEpoch !== epochAtStart || appMode !== "setup") {
        schedulePoll();
        return;
      }

      await updateProfilerStepProgress(
        tSnap.profiler_speaking_samples,
        4,
        "Speaking",
        "prog-speaking",
        "cnt-speaking",
        "step5-note",
        "step5-hz",
        "s5.active",
        "s5.prompt",
        tSnap
      );
      await updateProfilerStepProgress(
        tSnap.profiler_low_samples,
        5,
        "LowRange",
        "prog-low",
        "cnt-low",
        "step6-note",
        "step6-hz",
        "s6.active",
        "s6.prompt",
        tSnap
      );
      await updateProfilerStepProgress(
        tSnap.profiler_high_samples,
        6,
        "HighRange",
        "prog-high",
        "cnt-high",
        "step7-note",
        "step7-hz",
        "s7.active",
        "s7.prompt",
        tSnap
      );
      if (currentStep === 6) {
        $("step7-yell-warn").classList.toggle("hidden", !tSnap.yelling_reflex_flagged);
      }

      // Accept newly finalized OR re-measured vocal profiles
      if (
        tSnap.vocal_profile &&
        (!latestProfile || profilesDiffer(latestProfile, tSnap.vocal_profile))
      ) {
        latestProfile = tSnap.vocal_profile;
        renderProfileSummary(latestProfile);
      }
      if (currentStep === 7 && viewEpoch === epochAtStart && appMode === "setup") {
        drawRangeMap(
          $<HTMLCanvasElement>("range-map-canvas"),
          latestProfile,
          tSnap.center_midi,
          currentLang,
          t("s8.emptyMap")
        );
      }
    } else if (modeAtStart === "studio") {
      const lessonRes = await safeInvoke<LessonStateSnapshot>("get_lesson_state", undefined, {
        silent: true,
      });
      if (!lessonRes.ok || !engineRunning || viewEpoch !== epochAtStart || appMode !== "studio") {
        schedulePoll();
        return;
      }
      const lesson = lessonRes.data;
      updateLoopBar(lesson.stage);
      const step = activeChromaticStep();
      const hideTrace = blindMode && lesson.stage === "Sing";

      if (tSnap.drone_active && lesson.stage === "Idle") {
        dronePitchHistory.push(tSnap.center_midi);
        if (dronePitchHistory.length > 180) dronePitchHistory.shift();
        $("studio-ex-title").textContent = t("drone.canvasTitle");
        $("studio-ex-tip").textContent = t("drone.canvasTip");
        $("studio-key-label").textContent = `${midiToName(
          tSnap.drone_root_midi
        )} · ${droneVoicingLabel(droneVoicing)}`;
        $("studio-phonetic").textContent = tSnap.is_voiced
          ? `${tSnap.note_name} (${
              tSnap.cents_from_nearest >= 0 ? "+" : ""
            }${tSnap.cents_from_nearest.toFixed(0)} c)`
          : "--";
        $("canvas-overlay").classList.add("hidden");
        drawDroneCanvas({
          canvas: $<HTMLCanvasElement>("pitch-canvas"),
          rootMidi: tSnap.drone_root_midi,
          liveCenterMidi: tSnap.center_midi,
          history: dronePitchHistory,
          intervalLabels: {
            root: t("drone.iv.root"),
            maj3: t("drone.iv.maj3"),
            fourth: t("drone.iv.fourth"),
            fifth: t("drone.iv.fifth"),
            oct: t("drone.iv.oct"),
          },
        });
      } else {
        if (droneEnabled && !tSnap.drone_active) {
          droneEnabled = false;
          dronePitchHistory.length = 0;
          syncDroneUI();
          updateCueBanner();
        }
        const root = lesson.stage === "Idle" ? step.root_midi : lesson.root_midi;
        drawCorridorCanvas({
          canvas: $<HTMLCanvasElement>("pitch-canvas"),
          spec: selectedExercise,
          root,
          lesson,
          liveCenterMidi: tSnap.center_midi,
          hideTraceNow: hideTrace,
          profile: latestProfile,
          higherLabel: t("canvas.higher"),
          lowerLabel: t("canvas.lower"),
        });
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
          await replayMirrorForDuration(selectedExercise.sing_beats, studioBpm);
        }
      }
      lastLessonStage = lesson.stage;

      if (inspectorOpen && viewEpoch === epochAtStart && appMode === "studio") {
        const insRes = await safeInvoke<InspectorSnapshot>("get_inspector_state", undefined, {
          silent: true,
        });
        if (
          insRes.ok &&
          inspectorOpen &&
          engineRunning &&
          viewEpoch === epochAtStart &&
          appMode === "studio"
        ) {
          const ins = insRes.data;
          $("insp-vib-rate").textContent =
            ins.vibrato_rate_hz > 0 ? `${ins.vibrato_rate_hz.toFixed(1)} Hz` : "-- Hz";
          $("insp-vib-extent").textContent = `±${ins.vibrato_extent_cents.toFixed(0)} c`;
          $("insp-hnr-val").textContent = t("insp.clarity", {
            db: ins.relative_hnr_db.toFixed(1),
          });
          $("insp-hnr-bar").style.width = `${Math.min(100, (ins.relative_hnr_db / 28.0) * 100)}%`;

          drawHistogramCanvas($<HTMLCanvasElement>("hist-canvas"), ins.cent_histogram);
          const dirKey =
            ins.mean_bias_cents > 2
              ? "insp.dir.sharp"
              : ins.mean_bias_cents < -2
                ? "insp.dir.flat"
                : "insp.dir.centered";
          const valStr = `${ins.mean_bias_cents >= 0 ? "+" : ""}${ins.mean_bias_cents.toFixed(1)}`;
          $("insp-bias-label").textContent = t("insp.bias", { val: valStr, dir: t(dirKey) });

          if (ins.spectrum_bins && ins.spectrum_bins.length > 0) {
            spectrogramHistory.push(ins.spectrum_bins);
            if (spectrogramHistory.length > 120) spectrogramHistory.shift();
          }
          if (inspectorResTab === "lpc") {
            drawFormantPad($<HTMLCanvasElement>("formant-canvas"), ins);
            $("insp-vowel-tag").textContent = ins.nearest_vowel ?? "--";
            $("insp-lpc-status").textContent =
              ins.lpc_active && ins.f1_hz && ins.f2_hz
                ? `F1 ${ins.f1_hz.toFixed(0)} Hz · F2 ${ins.f2_hz.toFixed(0)} Hz`
                : currentLang === "es" && ins.lpc_status.startsWith("Paused")
                  ? "Pausado arriba de 350 Hz (límite físico LPC)"
                  : t("insp.lpcWait");
          } else {
            drawSpectrogramCanvas($<HTMLCanvasElement>("spec-canvas"), spectrogramHistory);
            $("insp-lpc-status").textContent = t("insp.specStatus");
          }

          if (ins.onset_count > 0 && ins.last_onset_timing_ms !== null) {
            const lastMs = ins.last_onset_timing_ms;
            $("insp-timing-last").textContent = `${lastMs >= 0 ? "+" : ""}${lastMs.toFixed(0)} ms`;
            const pct = Math.max(4, Math.min(96, 50 + (lastMs / 150) * 46));
            $("insp-timing-dot").style.left = `${pct}%`;
            const meanMs = ins.mean_onset_timing_ms;
            const timingDirKey =
              meanMs < -12
                ? "insp.timingEarly"
                : meanMs > 18
                  ? "insp.timingLate"
                  : "insp.timingOnBeat";
            $("insp-timing-mean").textContent = t("insp.timingMean", {
              val: `${meanMs >= 0 ? "+" : ""}${meanMs.toFixed(0)}`,
              dir: t(timingDirKey),
              n: ins.onset_count,
            });
          } else {
            $("insp-timing-last").textContent = "-- ms";
            $("insp-timing-dot").style.left = "50%";
            $("insp-timing-mean").textContent = t("insp.timingIdle");
          }
        }
      }
    } else if (modeAtStart === "looper") {
      const lessonRes = await safeInvoke<LessonStateSnapshot>("get_lesson_state", undefined, {
        silent: true,
      });
      if (!lessonRes.ok || !engineRunning || viewEpoch !== epochAtStart || appMode !== "looper") {
        schedulePoll();
        return;
      }
      const lesson = lessonRes.data;
      drawCorridorCanvas({
        canvas: $<HTMLCanvasElement>("looper-canvas"),
        spec: looperActiveSpec,
        root: looperActiveRoot,
        lesson,
        liveCenterMidi: tSnap.center_midi,
        hideTraceNow: false,
        profile: latestProfile,
        higherLabel: t("canvas.higher"),
        lowerLabel: t("canvas.lower"),
      });

      const ov = $("looper-overlay");
      if (lesson.stage === "Contextualize") {
        ov.classList.remove("hidden");
        $("looper-overlay-title").textContent = t("ov.listenChord");
        $("looper-overlay-sub").textContent = t("ov.keySub", {
          key: midiToName(looperActiveRoot),
        });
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
            if (appMode === "looper" && looperRunning) void triggerLooperRun();
          }, 650);
        }
      }
      looperLastStage = lesson.stage;
    }
  } else if (!engineRunning && dirtyStaticCanvas) {
    dirtyStaticCanvas = false;
    if (beginnerAtStart) {
      const gStep = guidedFlow.getCurrentStep();
      if (gStep === "warmup") {
        drawDroneCanvas({
          canvas: $<HTMLCanvasElement>("guided-warmup-canvas"),
          rootMidi: guidedFlow.getWarmupRootMidi(),
          liveCenterMidi: null,
          history: [],
          intervalLabels: {
            root: t("drone.iv.root"),
            maj3: t("drone.iv.maj3"),
            fourth: t("drone.iv.fourth"),
            fifth: t("drone.iv.fifth"),
            oct: t("drone.iv.oct"),
          },
          renderMode: "beginner",
          noteAxisLabel: t("guided.canvas.noteAxis"),
        });
      } else if (gStep === "exercise" && selectedExercise) {
        const root = activeChromaticStep().root_midi;
        drawCorridorCanvas({
          canvas: $<HTMLCanvasElement>("guided-exercise-canvas"),
          spec: selectedExercise,
          root,
          lesson: makeEmptyLesson(root, studioBpm, studioBreathBeats, selectedExercise.sing_beats),
          liveCenterMidi: null,
          hideTraceNow: false,
          profile: latestProfile,
          higherLabel: t("canvas.higher"),
          lowerLabel: t("canvas.lower"),
          renderMode: "beginner",
          axisLabels: {
            noteAxis: t("guided.canvas.noteAxis"),
            targetLane: t("guided.canvas.targetLane"),
          },
        });
      }
    } else if (appMode === "setup" && currentStep === 7) {
      drawRangeMap(
        $<HTMLCanvasElement>("range-map-canvas"),
        latestProfile,
        null,
        currentLang,
        t("s8.emptyMap")
      );
    } else if (appMode === "studio" && selectedExercise) {
      const root = activeChromaticStep().root_midi;
      drawCorridorCanvas({
        canvas: $<HTMLCanvasElement>("pitch-canvas"),
        spec: selectedExercise,
        root,
        lesson: makeEmptyLesson(root, studioBpm, studioBreathBeats, selectedExercise.sing_beats),
        liveCenterMidi: null,
        hideTraceNow: false,
        profile: latestProfile,
        higherLabel: t("canvas.higher"),
        lowerLabel: t("canvas.lower"),
      });
    } else if (appMode === "looper" && looperActiveSpec) {
      drawCorridorCanvas({
        canvas: $<HTMLCanvasElement>("looper-canvas"),
        spec: looperActiveSpec,
        root: looperActiveRoot,
        lesson: makeEmptyLesson(looperActiveRoot, looperBpm, 2, looperActiveSpec.sing_beats),
        liveCenterMidi: null,
        hideTraceNow: false,
        profile: latestProfile,
        higherLabel: t("canvas.higher"),
        lowerLabel: t("canvas.lower"),
      });
    }
  }

  schedulePoll();
}

// =========================================================================
// WIRE EVENTS & RESIZE OBSERVER
// =========================================================================
function wireEvents(): void {
  $("lang-en").addEventListener("click", () => void setLanguage("en"));
  $("lang-es").addEventListener("click", () => void setLanguage("es"));
  $("exp-beginner").addEventListener("click", () => void setExperienceMode("beginner"));
  $("exp-studio").addEventListener("click", () => void setExperienceMode("studio"));
  $("btn-open-setup").addEventListener("click", () => void setAppMode("setup"));

  // Guided Beginner Flow (Phase 1)
  $("btn-guided-refresh-devices").addEventListener("click", () => void refreshDevices());
  $<HTMLSelectElement>("guided-select-input").addEventListener("change", (e) => {
    $<HTMLSelectElement>("select-input").value = (e.target as HTMLSelectElement).value;
  });
  $<HTMLSelectElement>("guided-select-output").addEventListener("change", (e) => {
    $<HTMLSelectElement>("select-output").value = (e.target as HTMLSelectElement).value;
  });
  $("btn-guided-connect").addEventListener("click", async () => {
    lastLatencyKey = "";
    guidedFlow.setRttCheckState("idle");
    const ok = await startEngine(false);
    if (!ok) {
      guidedFlow.showMicRecovery(lastStartEngineError);
      return;
    }
    guidedFlow.setRttCheckState("checking");
    window.setTimeout(() => {
      if (!engineRunning || !isBeginner() || guidedFlow.getCurrentStep() !== "audio-check") {
        return;
      }
      void safeInvoke("start_latency_chirp_test").then((res) => {
        if (!res.ok) {
          guidedFlow.setRttCheckState("retry");
        }
      });
    }, 250);
  });
  $("btn-guided-rtt").addEventListener("click", async () => {
    if (!engineRunning) {
      const ok = await startEngine(false);
      if (!ok) {
        guidedFlow.showMicRecovery(lastStartEngineError);
        return;
      }
    }
    lastLatencyKey = "";
    guidedFlow.setRttCheckState("checking");
    await safeInvoke("start_latency_chirp_test");
  });

  $("btn-guided-retry-mic").addEventListener("click", async () => {
    const btn = $<HTMLButtonElement>("btn-guided-retry-mic");
    btn.disabled = true;
    btn.textContent = t("guided.s1.retryingMic");
    try {
      await refreshDevices();
      const ok = await startEngine(true);
      if (!ok) {
        guidedFlow.showMicRecovery(lastStartEngineError ?? lastDeviceListError);
      }
    } finally {
      btn.disabled = false;
      btn.textContent = t("guided.s1.retryMic");
    }
  });
  $("btn-guided-ear-only").addEventListener("click", () => {
    void guidedFlow.enterEarTrainingOnlyMode();
  });
  $("btn-guided-recheck-audio").addEventListener("click", () => {
    void guidedFlow.goToStep("audio-check");
  });
  $("btn-guided-dismiss-device-banner").addEventListener("click", () => {
    guidedFlow.dismissDeviceChangeBanner();
  });
  $("btn-guided-return-practice").addEventListener("click", () => {
    void guidedFlow.returnToPractice();
  });

  $("btn-guided-cap-low").addEventListener("click", async () => {
    if (!engineRunning) {
      const ok = await startEngine(false);
      if (!ok) return;
    }
    if (activeProfilerStage !== "LowRange") guidedFlow.resetLowCapture();
    await toggleProfilerStage("LowRange");
    guidedFlow.updateRangeButtons();
  });
  $("btn-guided-cap-high").addEventListener("click", async () => {
    if (!engineRunning) {
      const ok = await startEngine(false);
      if (!ok) return;
    }
    if (activeProfilerStage !== "HighRange") guidedFlow.resetHighCapture();
    await toggleProfilerStage("HighRange");
    guidedFlow.updateRangeButtons();
  });
  $("btn-guided-toggle-presets").addEventListener("click", () => {
    $("guided-range-presets").classList.toggle("hidden");
  });
  document.querySelectorAll<HTMLButtonElement>("[data-range-preset]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const id = btn.dataset.rangePreset as GuidedRangePresetId | undefined;
      if (id) void guidedFlow.applyFallbackRangePreset(id, true);
    });
  });

  $("btn-guided-warmup-toggle").addEventListener("click", () => void guidedFlow.toggleWarmup());
  $("btn-guided-warmup-reset").addEventListener("click", () => guidedFlow.resetWarmup());

  const startGuidedExercise = async (): Promise<void> => {
    if (guidedFlow.isEarTrainingOnly() && !engineRunning) {
      if (!selectedExercise) {
        await guidedFlow.selectExerciseForCurrentSession();
      }
      if (selectedExercise) {
        guidedFlow.playWebAudioExercisePreview(
          selectedExercise,
          activeChromaticStep().root_midi,
          studioBpm
        );
      }
      return;
    }
    if (!selectedExercise) {
      await guidedFlow.selectExerciseForCurrentSession();
    }
    await startActivePhrase(false);
  };

  $("btn-guided-ex-start").addEventListener("click", () => void startGuidedExercise());
  $("btn-guided-ex-stop").addEventListener("click", () => {
    guidedFlow.stopWebAudioFallback();
    if (engineRunning) void safeInvoke("stop_exercise_step");
  });

  $("btn-guided-replay").addEventListener("click", () => {
    if (!engineRunning || !selectedExercise) return;
    void replayMirrorForDuration(selectedExercise.sing_beats, studioBpm);
  });
  $("btn-guided-save-journal").addEventListener("click", () => {
    void guidedFlow.saveAndFinishSession();
  });
  $("btn-guided-again").addEventListener("click", () => void guidedFlow.startNextDailySession());
  $("btn-guided-open-studio").addEventListener("click", async () => {
    await setExperienceMode("studio");
    await setAppMode("studio");
  });

  $("btn-guided-back").addEventListener("click", () => {
    const idx = GUIDED_STEP_ORDER.indexOf(guidedFlow.getCurrentStep());
    if (idx > 0) void guidedFlow.goToStep(GUIDED_STEP_ORDER[idx - 1]);
  });
  $("btn-guided-skip").addEventListener("click", () => void guidedFlow.skipCurrentStep());
  $("btn-guided-continue").addEventListener("click", () => void guidedFlow.completeCurrentStep());

  $("mode-studio").addEventListener("click", () => void setAppMode("studio"));
  $("mode-looper").addEventListener("click", () => void setAppMode("looper"));
  $("mode-journal").addEventListener("click", () => void setAppMode("journal"));

  $("btn-quick-connect").addEventListener("click", () => void startEngine(true));
  $("btn-quick-change").addEventListener("click", async () => {
    await setAppMode("setup");
    await goToStep(0);
  });
  $("btn-disconnect-reconnect").addEventListener("click", async () => {
    await refreshDevices();
    await startEngine(false);
  });
  $("btn-disconnect-setup").addEventListener("click", async () => {
    await setAppMode("setup");
    await goToStep(0);
  });

  window.addEventListener("resize", markStaticCanvasDirty);
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) schedulePoll();
  });

  if (typeof ResizeObserver !== "undefined") {
    const ro = new ResizeObserver(() => markStaticCanvasDirty());
    document.querySelectorAll(".canvas-shell").forEach((el) => ro.observe(el));
    ro.observe($("range-map-canvas"));
    ro.observe($("guided-warmup-canvas"));
    ro.observe($("guided-exercise-canvas"));
    ro.observe($("guided-meter-canvas"));
  }

  initGuidedTooltips();

  $("btn-guided-start").addEventListener("click", () => void startGuidedSession());
  $("btn-guided-next").addEventListener("click", () => void advanceGuidedExercise());

  $("btn-refresh-devices").addEventListener("click", () => void refreshDevices());
  $("btn-start-engine").addEventListener("click", () => void startEngine(true));
  $("btn-step1-chord").addEventListener("click", () => {
    if (engineRunning) {
      void safeInvoke("play_i_chord", { rootMidi: 60, durationBeats: 2.0, bpm: 92.0 });
    }
  });

  $("btn-cal-noise").addEventListener("click", async () => {
    if (!engineRunning) return;
    lastNoiseFloorKey = "";
    const el = $("res-noise");
    el.className = "result-banner";
    el.textContent = t("s2.measuring");
    await safeInvoke("start_noise_floor_calibration");
  });

  const persistNoiseGate = () => {
    if (gatePersistTimer !== null) {
      clearTimeout(gatePersistTimer);
      gatePersistTimer = null;
    }
    if (engineRunning) {
      void safeInvoke("set_noise_gate", { gateDbfs: noiseGateDbfs });
    }
  };
  const gateSlider = $<HTMLInputElement>("slider-gate");
  gateSlider.addEventListener("input", () => {
    noiseGateDbfs = parseFloat(gateSlider.value);
    $("gate-val").textContent = `${noiseGateDbfs.toFixed(1)} dBFS`;
    if (gatePersistTimer !== null) clearTimeout(gatePersistTimer);
    gatePersistTimer = window.setTimeout(persistNoiseGate, 150);
  });
  gateSlider.addEventListener("change", persistNoiseGate);

  $("btn-cal-bleed").addEventListener("click", async () => {
    if (!engineRunning) return;
    if (bleedTimerId !== null) clearTimeout(bleedTimerId);
    const el = $("res-bleed");
    el.className = "result-banner";
    el.textContent = t("s3.p1");
    const baseRes = await safeInvoke("start_bleed_baseline");
    if (!baseRes.ok) return;
    bleedTimerId = window.setTimeout(async () => {
      bleedTimerId = null;
      if (!engineRunning || appMode !== "setup" || currentStep !== 2) return;
      el.textContent = t("s3.p2");
      await safeInvoke("run_bleed_playback_test");
    }, 1150);
  });

  $("btn-cal-latency").addEventListener("click", async () => {
    if (!engineRunning) return;
    lastLatencyKey = "";
    const el = $("res-latency");
    el.className = "result-banner";
    el.textContent = t("s4.measuring");
    await safeInvoke("start_latency_chirp_test");
  });

  $("btn-test-mirror").addEventListener("click", () => {
    if (engineRunning) {
      void safeInvoke("replay_vocal_mirror", { durationSecs: 4.0, preferLastPhrase: false });
    }
  });

  document.querySelectorAll("#monitor-mode-group .seg-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const mode = btn.getAttribute("data-mode");
      if (isMonitoringMode(mode)) void setMonitoringMode(mode);
    });
  });

  $("btn-prof-speaking").addEventListener("click", () => void toggleProfilerStage("Speaking"));
  $("btn-prof-low").addEventListener("click", () => void toggleProfilerStage("LowRange"));
  $("btn-prof-high").addEventListener("click", () => void toggleProfilerStage("HighRange"));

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
    await safeInvoke("clear_profiler");
    await goToStep(4);
  });

  $("btn-enter-studio").addEventListener("click", () => void setAppMode("studio"));

  const persistPassaggio = () => {
    if (passaggioPersistTimer !== null) {
      clearTimeout(passaggioPersistTimer);
      passaggioPersistTimer = null;
    }
    if (latestProfile) {
      void safeInvoke("save_vocal_profile", { profile: latestProfile });
    }
  };
  const onPassaggioInput = () => {
    const lowSlider = $<HTMLInputElement>("slider-pass-low");
    const highSlider = $<HTMLInputElement>("slider-pass-high");
    const low = parseFloat(lowSlider.value);
    const high = Math.max(low + 1.0, parseFloat(highSlider.value));
    if (parseFloat(highSlider.value) < high) {
      highSlider.value = high.toFixed(1);
    }
    $("pass-low-val").textContent = midiToName(low);
    $("pass-high-val").textContent = midiToName(high);
    if (latestProfile) {
      latestProfile.passaggio_low_midi = low;
      latestProfile.passaggio_high_midi = high;
      $("stat-bridge").textContent = `${midiToName(low)} – ${midiToName(high)}`;
      markStaticCanvasDirty();
      if (passaggioPersistTimer !== null) clearTimeout(passaggioPersistTimer);
      passaggioPersistTimer = window.setTimeout(persistPassaggio, 150);
    }
  };
  $<HTMLInputElement>("slider-pass-low").addEventListener("input", onPassaggioInput);
  $<HTMLInputElement>("slider-pass-high").addEventListener("input", onPassaggioInput);
  $<HTMLInputElement>("slider-pass-low").addEventListener("change", persistPassaggio);
  $<HTMLInputElement>("slider-pass-high").addEventListener("change", persistPassaggio);

  $("btn-audition-bridge").addEventListener("click", () => {
    if (!engineRunning) return;
    cancelAuditionTimer();
    const low = Math.round(parseFloat($<HTMLInputElement>("slider-pass-low").value));
    const high = Math.round(parseFloat($<HTMLInputElement>("slider-pass-high").value));
    void safeInvoke("play_note_preview", { key: low });
    auditionTimerId = window.setTimeout(() => {
      auditionTimerId = null;
      if (engineRunning) void safeInvoke("play_note_preview", { key: high });
    }, 550);
  });

  $("btn-prev").addEventListener("click", () => void goToStep(currentStep - 1));
  $("btn-skip").addEventListener("click", () => void goToStep(currentStep + 1));
  $("btn-next").addEventListener("click", () => {
    if (currentStep < STEP_META.length - 1) void goToStep(currentStep + 1);
    else void setAppMode("studio");
  });

  $<HTMLInputElement>("studio-bpm").addEventListener("input", (e) => {
    studioBpm = parseInt((e.target as HTMLInputElement).value, 10);
    $("studio-bpm-val").textContent = `${studioBpm} BPM`;
  });

  const onGuideVolumeInput = (e: Event) => {
    const pct = parseInt((e.target as HTMLInputElement).value, 10);
    studioGuideLevel = pct / 100.0;
    userAdjustedGuideLevel = true;
    syncGuideVolumeControls();
  };
  $<HTMLInputElement>("studio-guide-fader").addEventListener("input", onGuideVolumeInput);
  $<HTMLInputElement>("guided-ex-volume").addEventListener("input", onGuideVolumeInput);

  document.querySelectorAll("#breath-seg .mini-seg-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      studioBreathBeats = Number(btn.getAttribute("data-beats"));
      document.querySelectorAll("#breath-seg .mini-seg-btn").forEach((b) => {
        const active = b === btn;
        b.classList.toggle("active", active);
        b.setAttribute("aria-pressed", String(active));
      });
    });
  });

  $<HTMLInputElement>("toggle-blind").addEventListener("change", (e) => {
    blindMode = (e.target as HTMLInputElement).checked;
  });
  $<HTMLInputElement>("toggle-auto-mirror").addEventListener("change", (e) => {
    autoMirror = (e.target as HTMLInputElement).checked;
  });

  $("btn-studio-play").addEventListener("click", () => void startActivePhrase(false));
  $("btn-studio-stop").addEventListener("click", () => {
    if (engineRunning) void safeInvoke("stop_exercise_step");
  });
  $("btn-studio-mirror").addEventListener("click", () => {
    if (!engineRunning || !selectedExercise) return;
    void replayMirrorForDuration(selectedExercise.sing_beats, studioBpm);
  });
  $("btn-studio-save-take").addEventListener("click", () => void saveCurrentTakeToJournal("studio"));
  $("btn-key-prev").addEventListener("click", () => void stepChromaticKey(-1));
  $("btn-key-next").addEventListener("click", () => void stepChromaticKey(1));

  $("btn-toggle-inspector").addEventListener("click", () => void setInspectorOpen(!inspectorOpen));
  $("btn-close-inspector").addEventListener("click", () => void setInspectorOpen(false));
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
    drawSpectrogramCanvas($<HTMLCanvasElement>("spec-canvas"), spectrogramHistory);
  });

  $("btn-drone-toggle").addEventListener("click", () => void applyDroneConfig(!droneEnabled));
  $("btn-drone-prev").addEventListener("click", () => {
    droneRootMidi = Math.max(36, droneRootMidi - 1);
    dronePitchHistory.length = 0;
    $("drone-root-val").textContent = midiToName(droneRootMidi);
    if (droneEnabled) void applyDroneConfig(true);
  });
  $("btn-drone-next").addEventListener("click", () => {
    droneRootMidi = Math.min(72, droneRootMidi + 1);
    dronePitchHistory.length = 0;
    $("drone-root-val").textContent = midiToName(droneRootMidi);
    if (droneEnabled) void applyDroneConfig(true);
  });
  document.querySelectorAll("#drone-voicing-seg .seg-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const v = btn.getAttribute("data-voicing");
      if (!isDroneVoicing(v)) return;
      droneVoicing = v;
      document.querySelectorAll("#drone-voicing-seg .seg-btn").forEach((b) => {
        const active = b === btn;
        b.classList.toggle("active", active);
        b.setAttribute("aria-pressed", String(active));
      });
      if (droneEnabled) void applyDroneConfig(true);
    });
  });

  const applyDroneGain = () => {
    if (droneGainTimer !== null) {
      clearTimeout(droneGainTimer);
      droneGainTimer = null;
    }
    if (droneEnabled) void applyDroneConfig(true);
  };
  const onDroneVolumeInput = (e: Event) => {
    const pct = parseInt((e.target as HTMLInputElement).value, 10);
    droneGain = pct / 100.0;
    syncDroneVolumeControls();
    if (droneEnabled) {
      if (droneGainTimer !== null) clearTimeout(droneGainTimer);
      droneGainTimer = window.setTimeout(applyDroneGain, 150);
    }
  };
  const droneGainSlider = $<HTMLInputElement>("drone-gain");
  const guidedWarmupVolSlider = $<HTMLInputElement>("guided-warmup-volume");
  droneGainSlider.addEventListener("input", onDroneVolumeInput);
  droneGainSlider.addEventListener("change", applyDroneGain);
  guidedWarmupVolSlider.addEventListener("input", onDroneVolumeInput);
  guidedWarmupVolSlider.addEventListener("change", applyDroneGain);

  $<HTMLInputElement>("input-pack-file").addEventListener("change", async (e) => {
    const input = e.target as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    try {
      const jsonText = await file.text();
      const res = await safeInvoke<ExercisePack>("import_exercise_pack", { jsonText });
      if (res.ok) {
        await loadExercises();
        setStatus(t("pack.loaded", { name: res.data.name, n: res.data.exercises.length }));
      }
    } catch (err) {
      setStatus(`${err}`);
    } finally {
      input.value = "";
    }
  });

  // Save pack template via Tauri backend (reliable in WKWebView/macOS/iOS/WebKitGTK)
  $("btn-pack-template").addEventListener("click", async () => {
    const res = await safeInvoke<string>("save_exercise_pack_template");
    if (res.ok) {
      setStatus(t("pack.templateSaved", { path: res.data }));
    }
  });

  $("btn-reset-hist").addEventListener("click", () => {
    if (engineRunning) void safeInvoke("reset_inspector_histogram");
  });

  $<HTMLInputElement>("input-midi-file").addEventListener("change", async (e) => {
    const input = e.target as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    try {
      const buf = new Uint8Array(await file.arrayBuffer());
      const ext = file.name.split(".").pop()?.toLowerCase() ?? "mid";
      const res = await safeInvoke<MelodyPhrase>("import_phrase_file", {
        title: file.name.replace(/\.(mid|midi|musicxml|xml)$/i, ""),
        ext,
        bytes: Array.from(buf),
      });
      if (res.ok) {
        await loadMelodyPhrases();
        await selectMelodyPhrase(res.data);
      }
    } catch (err) {
      setStatus(`${err}`);
    } finally {
      input.value = "";
    }
  });

  $<HTMLSelectElement>("loop-start-bar").addEventListener("change", (e) => {
    looperStartBar = Number((e.target as HTMLSelectElement).value);
    if (looperEndBar < looperStartBar) looperEndBar = looperStartBar;
    void updateLooperPreview();
  });
  $<HTMLSelectElement>("loop-end-bar").addEventListener("change", (e) => {
    looperEndBar = Number((e.target as HTMLSelectElement).value);
    void updateLooperPreview();
  });
  $<HTMLInputElement>("looper-guide-fader").addEventListener("input", (e) => {
    const pct = parseInt((e.target as HTMLInputElement).value, 10);
    looperGuideLevel = pct / 100.0;
    $("looper-guide-val").textContent = `${pct}%`;
    // Update label locally without firing a redundant backend preview_melody_slice call
    updateLooperSubLabel();
  });
  $<HTMLInputElement>("looper-bpm").addEventListener("input", (e) => {
    looperBpm = parseInt((e.target as HTMLInputElement).value, 10);
    $("looper-bpm-val").textContent = `${looperBpm} BPM`;
  });
  const transposeSlider = $<HTMLInputElement>("looper-transpose");
  const scheduleTransposePreview = () => {
    if (transposePreviewTimer !== null) clearTimeout(transposePreviewTimer);
    transposePreviewTimer = window.setTimeout(() => {
      transposePreviewTimer = null;
      void updateLooperPreview();
    }, 120);
  };
  transposeSlider.addEventListener("input", () => {
    looperTranspose = parseInt(transposeSlider.value, 10);
    $("looper-transpose-val").textContent = `${looperTranspose >= 0 ? "+" : ""}${looperTranspose} st`;
    scheduleTransposePreview();
  });
  transposeSlider.addEventListener("change", () => {
    if (transposePreviewTimer !== null) {
      clearTimeout(transposePreviewTimer);
      transposePreviewTimer = null;
    }
    void updateLooperPreview();
  });

  $<HTMLInputElement>("toggle-looper-repeat").addEventListener("change", (e) => {
    looperContinuous = (e.target as HTMLInputElement).checked;
  });

  $("btn-looper-play").addEventListener("click", () => void triggerLooperRun());
  $("btn-looper-stop").addEventListener("click", () => {
    stopLooperTimer();
    if (engineRunning) void safeInvoke("stop_exercise_step");
  });
  $("btn-looper-mirror").addEventListener("click", () => {
    if (!engineRunning || !looperActiveSpec) return;
    stopLooperTimer();
    void replayMirrorForDuration(looperActiveSpec.sing_beats, looperBpm);
  });
  $("btn-looper-save").addEventListener("click", () => void saveCurrentTakeToJournal("looper"));

  $("btn-journal-refresh").addEventListener("click", () => void refreshJournalUI());

  window.addEventListener("keydown", (e) => {
    if (
      e.target instanceof HTMLInputElement ||
      e.target instanceof HTMLSelectElement ||
      e.target instanceof HTMLTextAreaElement ||
      (e.target as HTMLElement | null)?.isContentEditable
    ) {
      return;
    }
    if (isBeginner()) {
      const gStep = guidedFlow.getCurrentStep();
      if (e.code === "Space") {
        e.preventDefault();
        if (gStep === "warmup") void guidedFlow.toggleWarmup();
        else if (gStep === "exercise") void startGuidedExercise();
        else if (gStep === "summary" && engineRunning && selectedExercise) {
          void replayMirrorForDuration(selectedExercise.sing_beats, studioBpm);
        }
      } else if (e.key === "Escape") {
        if (gStep === "warmup" && droneEnabled) void guidedFlow.toggleWarmup();
        else if (gStep === "exercise" && engineRunning) void safeInvoke("stop_exercise_step");
      }
      return;
    }
    if (appMode === "setup") {
      if (
        e.key === "ArrowRight" &&
        currentStep < STEP_META.length - 1 &&
        (currentStep > 0 || engineRunning)
      ) {
        void goToStep(currentStep + 1);
      } else if (e.key === "ArrowLeft" && currentStep > 0) {
        void goToStep(currentStep - 1);
      } else if (e.code === "Space" && engineRunning) {
        e.preventDefault();
        void safeInvoke("play_i_chord", { rootMidi: 60, durationBeats: 2.0, bpm: 92.0 });
      } else if (e.key.toLowerCase() === "m" && engineRunning) {
        void safeInvoke("replay_vocal_mirror", { durationSecs: 4.0, preferLastPhrase: false });
      }
    } else if (appMode === "studio") {
      if (e.code === "Space") {
        e.preventDefault();
        void startActivePhrase(false);
      } else if (e.key === "Escape" && engineRunning) {
        void safeInvoke("stop_exercise_step");
      } else if (e.key.toLowerCase() === "m") {
        $("btn-studio-mirror").click();
      } else if (e.key.toLowerCase() === "d") {
        void applyDroneConfig(!droneEnabled);
      } else if (e.key.toLowerCase() === "i" && !isBeginner()) {
        void setInspectorOpen(!inspectorOpen);
      } else if (e.key === "ArrowRight") {
        void stepChromaticKey(1);
      } else if (e.key === "ArrowLeft") {
        void stepChromaticKey(-1);
      }
    } else if (appMode === "looper") {
      if (e.code === "Space") {
        e.preventDefault();
        void triggerLooperRun();
      } else if (e.key === "Escape") {
        stopLooperTimer();
        if (engineRunning) void safeInvoke("stop_exercise_step");
      } else if (e.key.toLowerCase() === "m") {
        $("btn-looper-mirror").click();
      }
    }
  });
}

function isNewerSemver(latest: string, current: string): boolean {
  const parse = (v: string) =>
    v
      .trim()
      .replace(/^v/i, "")
      .split("-")[0]
      .split(".")
      .map((n) => parseInt(n, 10) || 0);
  const a = parse(latest);
  const b = parse(current);
  const len = Math.max(a.length, b.length);
  for (let i = 0; i < len; i++) {
    const av = a[i] ?? 0;
    const bv = b[i] ?? 0;
    if (av !== bv) return av > bv;
  }
  return false;
}

let latestUpdateUrl: string | null = null;
let pendingUpdate: Update | null = null;
let updateInstalling = false;

async function checkForUpdates(): Promise<void> {
  // 1. Try native in-app signed updater first (requires configured pubkey & latest.json).
  try {
    const update = await check();
    if (update) {
      pendingUpdate = update;
      $("update-banner-text").textContent = ` · v${update.version} is ready to install`;
      $("btn-update-download").textContent = "Install & Restart";
      $("update-banner").classList.remove("hidden");
      return;
    }
    return;
  } catch {
    // Plugin unavailable (iOS/dev build) or pubkey not configured yet — fall back to release check.
  }

  // 2. Fallback: check GitHub releases API and link to the release page.
  const verRes = await safeInvoke<string>("get_app_version", undefined, { silent: true });
  if (!verRes.ok) return;
  try {
    const resp = await fetch(
      "https://api.github.com/repos/OmgItsThecow/Cowssitura/releases/latest",
      { headers: { Accept: "application/vnd.github+json" } }
    );
    if (!resp.ok) return;
    const data = (await resp.json()) as { tag_name?: string; html_url?: string };
    const tag = data.tag_name;
    const url = data.html_url;
    if (!tag || !url) return;
    if (isNewerSemver(tag, verRes.data)) {
      latestUpdateUrl = url;
      $("update-banner-text").textContent = ` · ${tag} is ready (you have v${verRes.data})`;
      $("btn-update-download").textContent = "Download Update";
      $("update-banner").classList.remove("hidden");
    }
  } catch {
    // Offline or rate-limited — stay silent.
  }
}

window.addEventListener("DOMContentLoaded", async () => {
  wireEvents();

  $("btn-update-download").addEventListener("click", async () => {
    if (pendingUpdate && !updateInstalling) {
      updateInstalling = true;
      const btn = $("btn-update-download") as HTMLButtonElement;
      btn.disabled = true;
      btn.textContent = "Downloading…";
      let downloaded = 0;
      let contentLength = 0;
      try {
        await pendingUpdate.downloadAndInstall((event) => {
          if (event.event === "Started") {
            contentLength = event.data.contentLength ?? 0;
            $("update-banner-text").textContent = " · Downloading update…";
          } else if (event.event === "Progress") {
            downloaded += event.data.chunkLength;
            if (contentLength > 0) {
              const pct = Math.min(100, Math.round((downloaded / contentLength) * 100));
              $("update-banner-text").textContent = ` · Downloading… ${pct}%`;
            }
          } else if (event.event === "Finished") {
            $("update-banner-text").textContent = " · Installing and restarting…";
          }
        });
        await relaunch();
      } catch (err) {
        updateInstalling = false;
        btn.disabled = false;
        btn.textContent = "Retry Update";
        $("update-banner-text").textContent = ` · Update failed: ${String(err)}`;
      }
      return;
    }
    if (latestUpdateUrl) {
      void safeInvoke("open_external_url", { url: latestUpdateUrl });
    }
  });
  $("btn-update-dismiss").addEventListener("click", () => {
    $("update-banner").classList.add("hidden");
  });

  const [calRes, profRes] = await Promise.all([
    safeInvoke<CalibrationProfile | null>("load_saved_calibration", undefined, { silent: true }),
    safeInvoke<VocalProfile | null>("load_saved_profile", undefined, { silent: true }),
  ]);
  if (calRes.ok && calRes.data) {
    savedCalibration = calRes.data;
    noiseGateDbfs = calRes.data.noise_gate_dbfs;
    dryMonitorAllowed = calRes.data.dry_monitor_allowed;
    currentMonitorMode = calRes.data.comfort_reverb_enabled ? "ComfortReverbOnly" : "Off";
    $<HTMLInputElement>("slider-gate").value = noiseGateDbfs.toFixed(1);
    $("gate-val").textContent = `${noiseGateDbfs.toFixed(1)} dBFS`;
  }
  if (profRes.ok && profRes.data) {
    latestProfile = profRes.data;
  } else {
    const savedRange = guidedFlow.getProgress().detectedRange;
    if (savedRange) {
      latestProfile = buildVocalProfileFromRange(
        savedRange.lowMidi,
        savedRange.highMidi,
        savedRange.presetId
      );
    }
  }

  await refreshDevices();
  await setLanguage(currentLang);
  guidedFlow.checkAudioDeviceChangeOnStartup(lastKnownInputDevices);
  guidedFlow.applyStartupRouting();

  if (latestProfile || savedCalibration) {
    await setAppMode("studio");
  } else {
    await setAppMode("setup");
  }

  if (isBeginner()) {
    await guidedFlow.activate();
  } else {
    guidedFlow.syncDomAttributes();
  }

  schedulePoll();
  void checkForUpdates();
});
