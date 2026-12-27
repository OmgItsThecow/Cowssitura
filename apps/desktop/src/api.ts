import { invoke } from "@tauri-apps/api/core";
import {
  GUIDED_STEP_ORDER,
  isGuidedRangePresetId,
  isGuidedStepId,
  isStepStatus,
  type AudioDeviceInfo,
  type GuidedDetectedRange,
  type GuidedProgress,
  type GuidedStepId,
  type StepStatus,
} from "./types";

export type InvokeResult<T> = { ok: true; data: T } | { ok: false; error: string };

export const GUIDED_PROGRESS_STORAGE_KEY = "cowssitura.guidedProgress.v1";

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

    const lastSessionDateIso =
      typeof obj.lastSessionDateIso === "string" && obj.lastSessionDateIso.length > 0
        ? obj.lastSessionDateIso
        : null;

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
