import type { Lang } from "../i18n";
import type { VocalProfile } from "../types";

const NOTE_NAMES = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

export function midiToName(midi: number): string {
  const m = Math.round(midi);
  const pc = ((m % 12) + 12) % 12;
  const oct = Math.floor(m / 12) - 1;
  return `${NOTE_NAMES[pc]}${oct}`;
}

/**
 * Prepare a HiDPI canvas for drawing.
 * Returns `null` when the canvas is hidden (`rect.width < 1 || rect.height < 1`)
 * so `canvas.width`/`canvas.height` can never compound exponentially by `dpr`.
 */
export function prepareCanvas(canvas: HTMLCanvasElement): {
  ctx: CanvasRenderingContext2D;
  w: number;
  h: number;
} | null {
  const rect = canvas.getBoundingClientRect();
  if (rect.width < 1 || rect.height < 1) return null;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;

  const dpr = Math.max(1, Math.min(3, window.devicePixelRatio || 1));
  const cssW = Math.round(rect.width);
  const cssH = Math.round(rect.height);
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

/** Cross-WebView rounded rectangle path (safe on iOS 15.0–15.3 / older WebKitGTK). */
export function roundedRectPath(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number
): void {
  const radius = Math.min(r, w / 2, h / 2);
  ctx.beginPath();
  ctx.moveTo(x + radius, y);
  ctx.arcTo(x + w, y, x + w, y + h, radius);
  ctx.arcTo(x + w, y + h, x, y + h, radius);
  ctx.arcTo(x, y + h, x, y, radius);
  ctx.arcTo(x, y, x + w, y, radius);
  ctx.closePath();
}

export function drawMeter(
  canvas: HTMLCanvasElement,
  rmsDbfs: number,
  isVoiced: boolean,
  showGate: boolean,
  noiseGateDbfs: number
): void {
  const prep = prepareCanvas(canvas);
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

export function drawRangeMap(
  canvas: HTMLCanvasElement,
  profile: VocalProfile | null,
  liveCenterMidi: number | null,
  lang: Lang,
  emptyLabel: string
): void {
  const prep = prepareCanvas(canvas);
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
    ctx.fillText(lang === "es" ? "HABLA" : "SPEAK", speakX, 15);
  } else {
    ctx.fillStyle = "#94a3b8";
    ctx.font = "13px sans-serif";
    ctx.fillText(emptyLabel, w / 2, h / 2);
  }

  if (liveCenterMidi !== null && liveCenterMidi >= minMidi && liveCenterMidi <= maxMidi) {
    ctx.fillStyle = "#e6ebf2";
    ctx.beginPath();
    ctx.arc(xFor(liveCenterMidi), 60, 5, 0, Math.PI * 2);
    ctx.fill();
  }
}
