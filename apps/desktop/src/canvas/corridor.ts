import type { ExerciseSpec, LessonStateSnapshot, VocalProfile } from "../types";
import { midiToName, prepareCanvas, roundedRectPath } from "./helpers";

export interface CorridorDrawOptions {
  canvas: HTMLCanvasElement;
  spec: ExerciseSpec | null;
  root: number;
  lesson: LessonStateSnapshot;
  liveCenterMidi: number | null;
  hideTraceNow: boolean;
  profile: VocalProfile | null;
  higherLabel: string;
  lowerLabel: string;
}

export function drawCorridorCanvas(opts: CorridorDrawOptions): void {
  const {
    canvas,
    spec,
    root,
    lesson,
    liveCenterMidi,
    hideTraceNow,
    profile,
    higherLabel,
    lowerLabel,
  } = opts;
  if (!spec) return;
  const prep = prepareCanvas(canvas);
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

  if (profile) {
    const pyTop = yForMidi(Math.min(maxMidi, profile.passaggio_high_midi));
    const pyBot = yForMidi(Math.max(minMidi, profile.passaggio_low_midi));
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
        const label = tooLow ? higherLabel : lowerLabel;
        const pillW = 128;
        const pillH = 22;
        const clampedX = Math.max(padL + 6, Math.min(w - padR - pillW - 4, px - pillW / 2));
        const pillY = tooLow ? h - padB - pillH - 6 : padT + 4;

        ctx.fillStyle = "rgba(245, 158, 11, 0.22)";
        ctx.strokeStyle = "#f59e0b";
        ctx.lineWidth = 1.2;
        roundedRectPath(ctx, clampedX, pillY, pillW, pillH, 11);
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

export interface DroneDrawOptions {
  canvas: HTMLCanvasElement;
  rootMidi: number;
  liveCenterMidi: number | null;
  history: (number | null)[];
  intervalLabels: {
    root: string;
    maj3: string;
    fourth: string;
    fifth: string;
    oct: string;
  };
}

export function drawDroneCanvas(opts: DroneDrawOptions): void {
  const { canvas, rootMidi, liveCenterMidi, history, intervalLabels } = opts;
  const prep = prepareCanvas(canvas);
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
    [0, intervalLabels.root, true],
    [3, "m3", false],
    [4, intervalLabels.maj3, false],
    [5, intervalLabels.fourth, false],
    [7, intervalLabels.fifth, true],
    [10, "m7", false],
    [12, intervalLabels.oct, true],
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
  for (let i = 0; i < history.length; i++) {
    const m = history[i];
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
    const x = padL + (Math.max(0, history.length - 1) / maxPts) * plotW;
    ctx.fillStyle = "#34d399";
    ctx.beginPath();
    ctx.arc(x, yFor(liveCenterMidi), 6, 0, Math.PI * 2);
    ctx.fill();
  }
}
