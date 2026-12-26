import type { InspectorSnapshot } from "../types";
import { prepareCanvas } from "./helpers";

export function drawHistogramCanvas(
  canvas: HTMLCanvasElement,
  bins: number[]
): void {
  const prep = prepareCanvas(canvas);
  if (!prep) return;
  const { ctx, w, h } = prep;

  const maxCount = Math.max(1, ...bins);
  const padB = 18;
  const padT = 8;
  const barW = (w - 16) / Math.max(1, bins.length);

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
}

export function drawFormantPad(
  canvas: HTMLCanvasElement,
  ins: InspectorSnapshot
): void {
  const prep = prepareCanvas(canvas);
  if (!prep) return;
  const { ctx, w, h } = prep;

  const xForF2 = (f2: number) =>
    16 + ((2600 - Math.max(700, Math.min(2600, f2))) / 1900) * (w - 32);
  const yForF1 = (f1: number) =>
    16 + ((Math.max(240, Math.min(920, f1)) - 240) / 680) * (h - 32);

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
}

export function drawSpectrogramCanvas(
  canvas: HTMLCanvasElement,
  history: number[][]
): void {
  const prep = prepareCanvas(canvas);
  if (!prep) return;
  const { ctx, w, h } = prep;

  const cols = history.length;
  const maxCols = 120;
  const colW = w / maxCols;
  const startX = w - cols * colW;

  for (let c = 0; c < cols; c++) {
    const bins = history[c];
    const rowH = h / Math.max(1, bins.length);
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
