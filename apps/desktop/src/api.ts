import { invoke } from "@tauri-apps/api/core";
import {
  GUIDED_EXERCISE_ROTATION,
  GUIDED_STEP_ORDER,
  isGuidedRangePresetId,
  isGuidedStepId,
  isStepStatus,
  type AudioDeviceInfo,
  type GuidedDetectedRange,
  type GuidedExerciseId,
  type GuidedProgress,
  type GuidedStepId,
  type StepStatus,
} from "./types";

export type InvokeResult<T> = { ok: true; data: T } | { ok: false; error: string };

export const GUIDED_PROGRESS_STORAGE_KEY = "cowssitura.guidedProgress.v1";

const ISO_DATE_RE = /^\d{4}-\d{2}-\d{2}$/;
const MAX_STORED_SESSION_DATES = 365;
const DAY_MS = 86_400_000;

export function getLocalDateIso(now: Date = new Date()): string {
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  const d = String(now.getDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

function parseIsoDateString(raw: unknown): string | null {
  return typeof raw === "string" && ISO_DATE_RE.test(raw) ? raw : null;
}

function parseSessionDates(
  raw: unknown,
  fallbackDate: string | null,
  completedCount: number
): string[] {
  if (Array.isArray(raw)) {
    return raw
      .filter((item): item is string => typeof item === "string" && ISO_DATE_RE.test(item))
      .slice(-MAX_STORED_SESSION_DATES);
  }
  if (completedCount > 0 && fallbackDate !== null) {
    return [fallbackDate];
  }
  return [];
}

let errorReporter: ((msg: string) => void) | null = null;

export function setApiErrorReporter(fn: (msg: string) => void): void {
  errorReporter = fn;
}

/**
 * Guarded wrapper around Tauri `invoke` so unhandled promise rejections never leak
 * and failures surface cleanly in the UI status bar unless `silent` is true.
 */
export async function safeInvoke<T>(
  cmd: string,
  args?: Record<string, unknown>,
  options?: { silent?: boolean }
): Promise<InvokeResult<T>> {
  try {
    const data = await invoke<T>(cmd, args);
    return { ok: true, data };
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    if (!options?.silent && errorReporter) {
      errorReporter(message);
    }
    return { ok: false, error: message };
  }
}

export function createDefaultGuidedProgress(): GuidedProgress {
  const steps = {} as Record<GuidedStepId, StepStatus>;
  for (const id of GUIDED_STEP_ORDER) {
    steps[id] = "pending";
  }
  return {
    version: 1,
    currentStep: "audio-check",
    steps,
    calibratedRttMs: null,
    lastInputDeviceLabel: null,
    lastDefaultInputDeviceLabel: null,
    detectedRange: null,
    completedSessionsCount: 0,
    lastSessionDateIso: null,
    sessionDatesIso: [],
    lastActiveDateIso: null,
  };
}

function parseDetectedRange(raw: unknown): GuidedDetectedRange | null {
  if (!raw || typeof raw !== "object") return null;
  const obj = raw as Record<string, unknown>;
  const low = obj.lowMidi;
  const high = obj.highMidi;
  const center = obj.centerMidi;
  if (
    typeof low !== "number" ||
    !Number.isFinite(low) ||
    typeof high !== "number" ||
    !Number.isFinite(high) ||
    typeof center !== "number" ||
    !Number.isFinite(center)
  ) {
    return null;
  }
  const clampedLow = Math.max(24, Math.min(96, low));
  const clampedHigh = Math.max(clampedLow, Math.min(108, high));
  const clampedCenter = Math.max(clampedLow, Math.min(clampedHigh, center));
  const result: GuidedDetectedRange = {
    lowMidi: clampedLow,
    highMidi: clampedHigh,
    centerMidi: clampedCenter,
    isFallback: Boolean(obj.isFallback),
  };
  if (isGuidedRangePresetId(obj.presetId)) {
    result.presetId = obj.presetId;
  }
  return result;
}

export function loadGuidedProgress(): GuidedProgress {
  const fallback = createDefaultGuidedProgress();
  try {
    const rawText = localStorage.getItem(GUIDED_PROGRESS_STORAGE_KEY);
    if (!rawText) return fallback;
    const parsed: unknown = JSON.parse(rawText);
    if (!parsed || typeof parsed !== "object") return fallback;
    const obj = parsed as Record<string, unknown>;

    const steps = { ...fallback.steps };
    if (obj.steps && typeof obj.steps === "object") {
      const rawSteps = obj.steps as Record<string, unknown>;
      for (const id of GUIDED_STEP_ORDER) {
        if (isStepStatus(rawSteps[id])) {
          steps[id] = rawSteps[id];
        }
      }
    }

    const calibratedRttMs =
      typeof obj.calibratedRttMs === "number" &&
      Number.isFinite(obj.calibratedRttMs) &&
      obj.calibratedRttMs >= 0
        ? obj.calibratedRttMs
        : null;

    const lastInputDeviceLabel =
      typeof obj.lastInputDeviceLabel === "string" && obj.lastInputDeviceLabel.length > 0
        ? obj.lastInputDeviceLabel
        : null;

    const lastDefaultInputDeviceLabel =
      typeof obj.lastDefaultInputDeviceLabel === "string" &&
      obj.lastDefaultInputDeviceLabel.length > 0
        ? obj.lastDefaultInputDeviceLabel
        : null;

    const completedSessionsCount =
      typeof obj.completedSessionsCount === "number" &&
      Number.isFinite(obj.completedSessionsCount) &&
      obj.completedSessionsCount >= 0
        ? Math.floor(obj.completedSessionsCount)
        : 0;

    const lastSessionDateIso = parseIsoDateString(obj.lastSessionDateIso);
    const lastActiveDateIso = parseIsoDateString(obj.lastActiveDateIso);
    const sessionDatesIso = parseSessionDates(
      obj.sessionDatesIso,
      lastSessionDateIso,
      completedSessionsCount
    );

    return {
      version: 1,
      currentStep: isGuidedStepId(obj.currentStep) ? obj.currentStep : "audio-check",
      steps,
      calibratedRttMs,
      lastInputDeviceLabel,
      lastDefaultInputDeviceLabel,
      detectedRange: parseDetectedRange(obj.detectedRange),
      completedSessionsCount,
      lastSessionDateIso,
      sessionDatesIso,
      lastActiveDateIso,
    };
  } catch {
    return fallback;
  }
}

export function saveGuidedProgress(progress: GuidedProgress): void {
  try {
    localStorage.setItem(GUIDED_PROGRESS_STORAGE_KEY, JSON.stringify(progress));
  } catch {
    // Ignore restricted WebView storage errors
  }
}

export interface InputDeviceChangeCheck {
  changed: boolean;
  previousLabel: string | null;
  currentLabel: string | null;
}

export function resolveCurrentInputDeviceLabel(
  inputs: readonly AudioDeviceInfo[],
  preferredName?: string | null
): string | null {
  if (preferredName && inputs.some((d) => d.name === preferredName)) {
    return preferredName;
  }
  return inputs.find((d) => d.is_default)?.name ?? inputs[0]?.name ?? null;
}

export function detectInputDeviceChange(
  progress: GuidedProgress,
  inputs: readonly AudioDeviceInfo[],
  selectedInputLabel?: string | null
): InputDeviceChangeCheck {
  const status = progress.steps["audio-check"];
  const prev = progress.lastInputDeviceLabel;
  if ((status !== "completed" && status !== "stale") || !prev) {
    return {
      changed: false,
      previousLabel: prev,
      currentLabel: resolveCurrentInputDeviceLabel(inputs, selectedInputLabel),
    };
  }

  const defaultInput = inputs.find((d) => d.is_default)?.name ?? inputs[0]?.name ?? null;
  const prevStillPresent = inputs.some((d) => d.name === prev);

  if (!prevStillPresent) {
    return { changed: true, previousLabel: prev, currentLabel: defaultInput };
  }
  if (
    defaultInput !== null &&
    progress.lastDefaultInputDeviceLabel &&
    defaultInput !== progress.lastDefaultInputDeviceLabel
  ) {
    return { changed: true, previousLabel: prev, currentLabel: defaultInput };
  }
  if (selectedInputLabel && selectedInputLabel !== prev) {
    return { changed: true, previousLabel: prev, currentLabel: selectedInputLabel };
  }

  return { changed: false, previousLabel: prev, currentLabel: prev };
}

export function hasCompletedGuidedSetup(progress: GuidedProgress): boolean {
  return (
    progress.steps["audio-check"] === "completed" &&
    progress.steps["range-check"] === "completed"
  );
}

export interface StartupGuidedRoutingResult {
  progress: GuidedProgress;
  bypassedToWarmup: boolean;
}

export function resolveStartupGuidedProgress(
  progress: GuidedProgress,
  now: Date = new Date()
): StartupGuidedRoutingResult {
  const todayIso = getLocalDateIso(now);
  if (!hasCompletedGuidedSetup(progress)) {
    return { progress, bypassedToWarmup: false };
  }

  if (
    progress.lastActiveDateIso === todayIso &&
    (progress.currentStep === "warmup" || progress.currentStep === "exercise") &&
    progress.steps.summary !== "completed"
  ) {
    return { progress, bypassedToWarmup: false };
  }

  return {
    bypassedToWarmup: true,
    progress: {
      ...progress,
      currentStep: "warmup",
      lastActiveDateIso: todayIso,
      steps: {
        ...progress.steps,
        warmup: "pending",
        exercise: "pending",
        summary: "pending",
      },
    },
  };
}

export interface GuidedDrillSuggestion {
  exerciseId: GuidedExerciseId;
  rotationIndex: number;
  rotationLength: number;
  sessionNumber: number;
}

export function getSuggestedGuidedDrill(completedSessionsCount: number): GuidedDrillSuggestion {
  const safeCount =
    Number.isFinite(completedSessionsCount) && completedSessionsCount > 0
      ? Math.floor(completedSessionsCount)
      : 0;
  const rotationLength = GUIDED_EXERCISE_ROTATION.length;
  const rotationIndex = safeCount % rotationLength;
  return {
    exerciseId: GUIDED_EXERCISE_ROTATION[rotationIndex],
    rotationIndex,
    rotationLength,
    sessionNumber: safeCount + 1,
  };
}

export function countSessionsThisWeek(
  sessionDatesIso: readonly string[],
  now: Date = new Date()
): number {
  const todayUtc = Date.UTC(now.getFullYear(), now.getMonth(), now.getDate());
  let count = 0;
  for (const dateIso of sessionDatesIso) {
    if (!ISO_DATE_RE.test(dateIso)) continue;
    const [yStr, mStr, dStr] = dateIso.split("-");
    const y = Number(yStr);
    const m = Number(mStr);
    const d = Number(dStr);
    const entryUtc = Date.UTC(y, m - 1, d);
    const diffDays = Math.round((todayUtc - entryUtc) / DAY_MS);
    if (diffDays >= 0 && diffDays < 7) {
      count += 1;
    }
  }
  return count;
}

export function recordCompletedGuidedSession(
  progress: GuidedProgress,
  now: Date = new Date()
): GuidedProgress {
  const todayIso = getLocalDateIso(now);
  return {
    ...progress,
    completedSessionsCount: progress.completedSessionsCount + 1,
    lastSessionDateIso: todayIso,
    lastActiveDateIso: todayIso,
    sessionDatesIso: [...progress.sessionDatesIso, todayIso].slice(-MAX_STORED_SESSION_DATES),
    steps: {
      ...progress.steps,
      summary: "completed",
    },
  };
}
