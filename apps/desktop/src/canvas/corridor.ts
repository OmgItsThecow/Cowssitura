import type {
  CanvasRenderMode,
  ExerciseSpec,
  LessonStateSnapshot,
  VocalProfile,
} from "../types";
import { midiToName, prepareCanvas, roundedRectPath } from "./helpers";

const liveEmaByCanvas = new WeakMap<HTMLCanvasElement, number>();
const BEGINNER_LIVE_EMA_ALPHA = 0.28;
const BEGINNER_TRACE_EMA_ALPHA = 0.35;
const BEGINNER_DRONE_TOLERANCE_SEMI = 0.28; // ±28 cents
const NATURAL_PITCH_CLASSES = new Set([0, 2, 4, 5, 7, 9, 11]);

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
  renderMode?: CanvasRenderMode;
  axisLabels?: {
    noteAxis?: string;
    targetLane?: string;
  };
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
    renderMode = "studio",
    axisLabels,
  } = opts;
  if (!spec) return;
  const prep = prepareCanvas(canvas);
  if (!prep) return;
  const { ctx, w, h } = prep;
  const isBeginner = renderMode === "beginner";

  const totalBeats = Math.max(1, spec.sing_beats);

  let segLo = 0;
  let segHi = 7;
  for (const s of spec.segments) {
    segLo = Math.min(segLo, s.start_semitone, s.end_semitone);
    segHi = Math.max(segHi, s.start_semitone, s.end_semitone);
  }
  const minMidi = Math.floor(root + segLo - 2.5);
  const maxMidi = Math.ceil(root + segHi + 2.5);

  const padL = w < 420 ? 40 : 48;
  const padR = w < 420 ? 10 : 18;
  const padT = 20;
  const padB = 26;
  const plotW = w - padL - padR;
  const plotH = h - padT - padB;

  const xForBeat = (b: number) => padL + (b / totalBeats) * plotW;
  const yForMidi = (m: number) => padT + ((maxMidi - m) / (maxMidi - minMidi)) * plotH;

  if (profile && !isBeginner) {
    const pyTop = yForMidi(Math.min(maxMidi, profile.passaggio_high_midi));
    const pyBot = yForMidi(Math.max(minMidi, profile.passaggio_low_midi));
    if (pyBot > pyTop) {
      ctx.fillStyle = "rgba(245, 158, 11, 0.065)";
      ctx.fillRect(padL, pyTop, plotW, pyBot - pyTop);
    }
  }

  if (isBeginner) {
    if (axisLabels?.noteAxis) {
      ctx.font = "9.5px sans-serif";
      ctx.fillStyle = "#64748b";
      ctx.textAlign = "right";
      ctx.textBaseline = "middle";
      ctx.fillText(axisLabels.noteAxis, padL - 8, 10);
    }
    if (axisLabels?.targetLane) {
      ctx.font = "9.5px sans-serif";
      ctx.fillStyle = "#6ee7b7";
      ctx.textAlign = "right";
      ctx.textBaseline = "middle";
      ctx.fillText(axisLabels.targetLane, w - padR, 10);
    }
    const targetNotes = new Set<number>();
    for (const seg of spec.segments) {
      targetNotes.add(Math.round(root + seg.start_semitone));
      targetNotes.add(Math.round(root + seg.end_semitone));
    }
    ctx.font = "11.5px sans-serif";
    ctx.textAlign = "right";
    ctx.textBaseline = "middle";
    let lastLabelY = -Infinity;
    for (let m = Math.floor(maxMidi); m >= Math.ceil(minMidi); m--) {
      const pc = ((m % 12) + 12) % 12;
      const isTarget = targetNotes.has(m);
      const isNatural = NATURAL_PITCH_CLASSES.has(pc);
      if (!isTarget && !isNatural) continue;

      const y = yForMidi(m);
      const isRoot = (m - root) % 12 === 0;
      ctx.strokeStyle = isRoot
        ? "rgba(52, 211, 153, 0.28)"
        : "rgba(148, 163, 184, 0.12)";
      ctx.lineWidth = isRoot ? 1.3 : 1;
      ctx.beginPath();
      ctx.moveTo(padL, y);
      ctx.lineTo(w - padR, y);
      ctx.stroke();

      if (Math.abs(y - lastLabelY) >= 18) {
        ctx.fillStyle = isRoot || isTarget ? "#e2e8f0" : "#64748b";
        ctx.fillText(midiToName(m), padL - 8, y);
        lastLabelY = y;
      }
    }

    for (let b = 0; b <= Math.ceil(totalBeats); b++) {
      if (b % 4 !== 0) continue;
      const x = xForBeat(b);
      ctx.strokeStyle = "#192230";
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(x, padT);
      ctx.lineTo(x, h - padB);
      ctx.stroke();
    }
  } else {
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
  }

  const isSingingThis = lesson.stage === "Sing" && lesson.exercise_id === spec.id;
  const visualCorridorCents = isBeginner
    ? Math.min(60, Math.max(28, spec.corridor_cents) + 12)
    : spec.corridor_cents;
  const halfSemi = visualCorridorCents / 100.0;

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

    ctx.fillStyle = isBeginner
      ? isActive
        ? "rgba(52, 211, 153, 0.30)"
        : "rgba(52, 211, 153, 0.14)"
      : isActive
        ? "rgba(56, 189, 248, 0.32)"
        : "rgba(56, 189, 248, 0.14)";
    ctx.fill();
    ctx.strokeStyle = isBeginner
      ? isActive
        ? "#6ee7b7"
        : "rgba(52, 211, 153, 0.45)"
      : isActive
        ? "#7dd3fc"
        : "rgba(56, 189, 248, 0.45)";
    ctx.lineWidth = isActive ? 2.2 : 1.4;
    ctx.stroke();

    ctx.strokeStyle = isBeginner
      ? isActive
        ? "rgba(167, 243, 208, 0.55)"
        : "rgba(52, 211, 153, 0.22)"
      : isActive
        ? "rgba(186, 230, 253, 0.55)"
        : "rgba(56, 189, 248, 0.22)";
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
    if (x1 - x0 > 24 && ctx.measureText(seg.label).width + 8 < x1 - x0) {
      ctx.fillText(seg.label, (x0 + x1) * 0.5, (yForMidi(m0) + yForMidi(m1)) * 0.5);
    }
  }

  if (!hideTraceNow && lesson.trace.length > 0 && lesson.exercise_id === spec.id) {
    ctx.lineWidth = isBeginner ? 3.4 : 3.1;
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    let prevX: number | null = null;
    let prevY: number | null = null;
    let emaMidi: number | null = null;

    for (const pt of lesson.trace) {
      const m = pt.center_midi ?? pt.raw_midi;
      if (m === null || m < minMidi - 1 || m > maxMidi + 1) {
        prevX = null;
        prevY = null;
        emaMidi = null;
        continue;
      }
      const x = xForBeat(pt.beat);
      const isGap = prevX !== null && Math.abs(x - prevX) >= 35;
      if (isBeginner) {
        emaMidi =
          emaMidi === null || isGap || Math.abs(m - emaMidi) > 4
            ? m
            : emaMidi + BEGINNER_TRACE_EMA_ALPHA * (m - emaMidi);
      }
      const plotMidi = isBeginner && emaMidi !== null ? emaMidi : m;
      const y = yForMidi(plotMidi);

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
          if (Math.abs((m - target) * 100) > visualCorridorCents) {
            stroke = isBeginner ? "#fbbf24" : "#f59e0b";
          }
        }
      }

      if (prevX !== null && prevY !== null && !isGap) {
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
      let drawMidi = liveCenterMidi;
      if (isBeginner) {
        const prevLive = liveEmaByCanvas.get(canvas);
        drawMidi =
          prevLive === undefined || Math.abs(liveCenterMidi - prevLive) > 4
            ? liveCenterMidi
            : prevLive + BEGINNER_LIVE_EMA_ALPHA * (liveCenterMidi - prevLive);
        liveEmaByCanvas.set(canvas, drawMidi);
      }
      if (drawMidi >= minMidi && drawMidi <= maxMidi) {
        ctx.fillStyle = "#34d399";
        ctx.beginPath();
        ctx.arc(px, yForMidi(drawMidi), isBeginner ? 6 : 5.5, 0, Math.PI * 2);
        ctx.fill();
      } else {
        const tooLow = liveCenterMidi < minMidi;
        const label = tooLow ? higherLabel : lowerLabel;
        ctx.font = "bold 11px sans-serif";
        const pillW = Math.min(
          Math.max(40, plotW - 8),
          Math.max(96, Math.ceil(ctx.measureText(label).width + 22))
        );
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
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.fillText(label, clampedX + pillW / 2, pillY + pillH / 2);
      }
    } else if (isBeginner) {
      liveEmaByCanvas.delete(canvas);
    }
  } else if (isBeginner) {
    liveEmaByCanvas.delete(canvas);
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
  renderMode?: CanvasRenderMode;
  noteAxisLabel?: string;
}

export function drawDroneCanvas(opts: DroneDrawOptions): void {
  const {
    canvas,
    rootMidi,
    liveCenterMidi,
    history,
    intervalLabels,
    renderMode = "studio",
    noteAxisLabel,
  } = opts;
  const prep = prepareCanvas(canvas);
  if (!prep) return;
  const { ctx, w, h } = prep;
  const isBeginner = renderMode === "beginner";

  const minMidi = rootMidi - 2;
  const maxMidi = rootMidi + 14;
  const padL = w < 420 ? 44 : 52;
  const padR = w < 420 ? 10 : 16;
  const padT = 18;
  const padB = 22;
  const plotW = w - padL - padR;
  const plotH = h - padT - padB;
  const yFor = (m: number) => padT + ((maxMidi - m) / (maxMidi - minMidi)) * plotH;

  const degrees: [number, string, boolean][] = isBeginner
    ? [
        [0, intervalLabels.root, true],
        [7, intervalLabels.fifth, true],
        [12, intervalLabels.oct, true],
      ]
    : [
        [0, intervalLabels.root, true],
        [3, "m3", false],
        [4, intervalLabels.maj3, false],
        [5, intervalLabels.fourth, false],
        [7, intervalLabels.fifth, true],
        [10, "m7", false],
        [12, intervalLabels.oct, true],
      ];

  if (isBeginner) {
    for (const [semi] of degrees) {
      const yTop = yFor(rootMidi + semi + BEGINNER_DRONE_TOLERANCE_SEMI);
      const yBot = yFor(rootMidi + semi - BEGINNER_DRONE_TOLERANCE_SEMI);
      ctx.fillStyle =
        semi === 0 ? "rgba(52, 211, 153, 0.16)" : "rgba(52, 211, 153, 0.08)";
      ctx.fillRect(padL, yTop, plotW, Math.max(4, yBot - yTop));
    }
  }

  if (isBeginner && noteAxisLabel) {
    ctx.font = "9.5px sans-serif";
    ctx.fillStyle = "#64748b";
    ctx.textAlign = "right";
    ctx.textBaseline = "middle";
    ctx.fillText(noteAxisLabel, padL - 8, 9);
  }

  ctx.font = isBeginner ? "11.5px sans-serif" : "11px monospace";
  ctx.textBaseline = "middle";
  for (const [semi, label, strong] of degrees) {
    const y = yFor(rootMidi + semi);
    ctx.strokeStyle = isBeginner
      ? semi === 0
        ? "rgba(52, 211, 153, 0.65)"
        : "rgba(52, 211, 153, 0.28)"
      : strong
        ? "rgba(56, 189, 248, 0.45)"
        : "rgba(148, 163, 184, 0.18)";
    ctx.lineWidth = strong ? 1.6 : 1;
    ctx.beginPath();
    ctx.moveTo(padL, y);
    ctx.lineTo(w - padR, y);
    ctx.stroke();

    ctx.fillStyle = strong ? (isBeginner ? "#e2e8f0" : "#bae6fd") : "#64748b";
    ctx.textAlign = "right";
    ctx.fillText(midiToName(rootMidi + semi), padL - 8, y);
    if (!isBeginner || strong) {
      ctx.textAlign = "left";
      ctx.fillText(label, padL + 8, Math.max(padT + 8, y - 8));
    }
  }

  const maxPts = 180;
  ctx.lineWidth = isBeginner ? 3.4 : 3;
  ctx.lineCap = "round";
  let prevX: number | null = null;
  let prevY: number | null = null;
  let emaMidi: number | null = null;
  for (let i = 0; i < history.length; i++) {
    const m = history[i];
    if (m === null || m < minMidi || m > maxMidi) {
      prevX = null;
      prevY = null;
      emaMidi = null;
      continue;
    }
    if (isBeginner) {
      emaMidi =
        emaMidi === null || Math.abs(m - emaMidi) > 4
          ? m
          : emaMidi + BEGINNER_TRACE_EMA_ALPHA * (m - emaMidi);
    }
    const plotMidi = isBeginner && emaMidi !== null ? emaMidi : m;
    const x = padL + (i / maxPts) * plotW;
    const y = yFor(plotMidi);
    if (prevX !== null && prevY !== null) {
      let stroke = "#34d399";
      if (isBeginner) {
        const nearestDist = Math.min(
          Math.abs(plotMidi - rootMidi),
          Math.abs(plotMidi - (rootMidi + 7)),
          Math.abs(plotMidi - (rootMidi + 12))
        );
        if (nearestDist > BEGINNER_DRONE_TOLERANCE_SEMI) {
          stroke = "#fbbf24";
        }
      }
      ctx.strokeStyle = stroke;
      ctx.beginPath();
      ctx.moveTo(prevX, prevY);
      ctx.lineTo(x, y);
      ctx.stroke();
    }
    prevX = x;
    prevY = y;
  }

  if (liveCenterMidi !== null && liveCenterMidi >= minMidi && liveCenterMidi <= maxMidi) {
    let drawMidi = liveCenterMidi;
    if (isBeginner) {
      const prevLive = liveEmaByCanvas.get(canvas);
      drawMidi =
        prevLive === undefined || Math.abs(liveCenterMidi - prevLive) > 4
          ? liveCenterMidi
          : prevLive + BEGINNER_LIVE_EMA_ALPHA * (liveCenterMidi - prevLive);
      liveEmaByCanvas.set(canvas, drawMidi);
    }
    const x = padL + (Math.max(0, history.length - 1) / maxPts) * plotW;
    ctx.fillStyle = "#34d399";
    ctx.beginPath();
    ctx.arc(x, yFor(drawMidi), 6, 0, Math.PI * 2);
    ctx.fill();
  } else if (isBeginner) {
    liveEmaByCanvas.delete(canvas);
  }
}
