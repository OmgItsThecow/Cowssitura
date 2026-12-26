export type Lang = "en" | "es";

export const LANG_STORAGE_KEY = "cowssitura_lang";

export function safeStorageGet(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

export function safeStorageSet(key: string, value: string): void {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Ignore restricted WebView storage errors
  }
}

export function detectInitialLang(): Lang {
  const saved = safeStorageGet(LANG_STORAGE_KEY);
  if (saved === "en" || saved === "es") return saved;
  return navigator.language.toLowerCase().startsWith("es") ? "es" : "en";
}

export interface ExerciseCopy {
  beginnerTitle: string;
  studioTitle: string;
  tip: string;
  phonetic?: string;
}

const EXERCISE_ES: Record<string, ExerciseCopy> = {
  "sovt-5-siren": {
    beginnerTitle: "Sirena con Trino Labial (5 Notas)",
    studioTitle: "Sirena SOVT de 5 Tonos",
    tip: "Mantén un flujo de aire suave y constante en dos ondas completas, sin cortes ni empujar.",
    phonetic: "Brr (Trino labial) o Popote",
  },
  "sovt-octave-glide": {
    beginnerTitle: "Deslizamiento Suave de Octava",
    studioTitle: "Deslizamiento Bostezo-Suspiro de Octava",
    tip: "Relaja la mandíbula y deja que la voz se aligere suavemente al cruzar tu puente vocal.",
    phonetic: "Ng → Uu",
  },
  "voc-13531-mum": {
    beginnerTitle: "Tríada Relajada en \"Mam\"",
    studioTitle: "Tríada de 5 Tonos (1–3–5–3–1 ×2) en \"Mum\"",
    tip: "Mantén la laringe relajada al nivel del habla con la 'M', sin subir volumen en la 5.ª.",
  },
  "voc-54321-nay": {
    beginnerTitle: "Escala Brillante en \"Ney\"",
    studioTitle: "Escala Descendente (5–4–3–2–1 ×2) en \"Nay\"",
    tip: "Usa un enfoque brillante y ligero en 'Nay' para mantener la voz conectada en tu puente.",
  },
  "voc-octave-gug": {
    beginnerTitle: "Salto de Octava en \"Gug\"",
    studioTitle: "Arpegio de Octava (1–3–5–8–8–5–3–1) en \"Gug\"",
    tip: "El ataque suave de la 'G' equilibra las cuerdas al saltar la octava; deja la nota alta ligera.",
  },
  "voc-sustained-mah": {
    beginnerTitle: "Sostenido Suave en \"Mah\"",
    studioTitle: "Sostenido Resonante (1–3–5–3–1) en \"Mah\"",
    tip: "Canta en un solo flujo de aire continuo y permite vibrato natural en la 5.ª sostenida.",
    phonetic: "Mah (legato sostenido)",
  },
  "ear-chord-tones": {
    beginnerTitle: "Encontrar Notas en un Acorde",
    studioTitle: "Entonación Armónica de Tríada",
    tip: "Escucha el acorde primero, imagina la 3.ª y 5.ª en silencio y sostén cada nota con calma.",
  },
  "ear-dom7-resolve": {
    beginnerTitle: "Sentir el Acorde de 7.ª",
    studioTitle: "Anclaje Auditivo de 7.ª Dominante",
    tip: "Asienta cada nota del acorde y siente la tensión suave de la 7.ª menor sobre el V7.",
  },
  "ear-call-response": {
    beginnerTitle: "Repetir la Melodía del Piano",
    studioTitle: "Pregunta y Respuesta (1–3–5–4–2–1)",
    tip: "Escucha el motivo del piano sin tararear, respira 3 tiempos y repítelo de memoria.",
  },
};

const EXERCISE_EN: Record<string, Partial<ExerciseCopy>> = {
  "sovt-5-siren": { beginnerTitle: "Lip-Trill Siren (5-Note Wave)" },
  "sovt-octave-glide": { beginnerTitle: "Smooth Octave Glide" },
  "voc-13531-mum": { beginnerTitle: "Relaxed Triad on \"Mum\"" },
  "voc-54321-nay": { beginnerTitle: "Bright Scale on \"Nay\"" },
  "voc-octave-gug": { beginnerTitle: "Octave Jump on \"Gug\"" },
  "voc-sustained-mah": { beginnerTitle: "Smooth Sustain on \"Mah\"" },
  "ear-chord-tones": { beginnerTitle: "Match Notes in a Chord" },
  "ear-dom7-resolve": { beginnerTitle: "Hear the 7th Chord Pull" },
  "ear-call-response": { beginnerTitle: "Echo the Piano Melody" },
};

export function localizeExercise(
  lang: Lang,
  beginner: boolean,
  id: string,
  fallbackTitle: string,
  fallbackTip: string,
  fallbackPhonetic: string
): { title: string; tip: string; phonetic: string } {
  if (lang === "es") {
    const es = EXERCISE_ES[id];
    if (es) {
      return {
        title: beginner ? es.beginnerTitle : es.studioTitle,
        tip: es.tip,
        phonetic: es.phonetic ?? fallbackPhonetic,
      };
    }
    return { title: fallbackTitle, tip: fallbackTip, phonetic: fallbackPhonetic };
  }
  const en = EXERCISE_EN[id];
  return {
    title: beginner && en?.beginnerTitle ? en.beginnerTitle : fallbackTitle,
    tip: fallbackTip,
    phonetic: fallbackPhonetic,
  };
}

export function localizeArchetype(lang: Lang, archetype: string): string {
  if (lang === "en") return archetype.toUpperCase();
  const map: Record<string, string> = {
    Bass: "BAJO",
    Baritone: "BARÍTONO",
    Tenor: "TENOR",
    Alto: "CONTRALTO",
    MezzoSoprano: "MEZZOSOPRANO",
    Soprano: "SOPRANO",
  };
  return map[archetype] ?? archetype.toUpperCase();
}

export const STRINGS: Record<Lang, Record<string, string>> = {
  en: {
    // Header
    "nav.practice": "Practice",
    "nav.looper": "Phrase Looper",
    "nav.journal": "Journal",
    "exp.beginner": "Beginner",
    "exp.studio": "Studio",
    "audio.setup": "Audio Setup",
    "audio.ready": "Audio Ready",

    // Setup Stepper
    "step.group.soundcheck": "SOUNDCHECK",
    "step.group.profile": "VOICE PROFILE",
    "step.0": "1. Audio",
    "step.1": "2. Silence",
    "step.2": "3. Headphones",
    "step.3": "4. Timing",
    "step.4": "5. Speaking",
    "step.5": "6. Low",
    "step.6": "7. High",
    "step.7": "8. Summary",
    "step.of": "STEP {n} OF {total}",

    // Setup Step 1
    "s1.title": "Connect your microphone & headphones",
    "s1.lead": "Choose the microphone you'll sing into and the headphones you'll listen through. We'll play a gentle piano chord so you can confirm both work right away.",
    "s1.mic": "Microphone",
    "s1.refresh": "Refresh list",
    "s1.out": "Headphones / Output",
    "s1.connect": "Connect Audio & Play Test Chord",
    "s1.reconnect": "Reconnect Audio",
    "s1.verify": "Speak or hum to verify your microphone",
    "s1.chordAgain": "Play Piano Chord Again",
    "s1.listening": "Speak or hum to test...",
    "s1.heard": "Heard voice: {note}",

    // Setup Step 2
    "s2.title": "Measure your room silence",
    "s2.lead": "Stay quiet for 2 seconds. Cowssitura will measure background hum (like fans or AC) so it never mistakes room noise for your voice.",
    "s2.meter": "Live Room Level & Gate Line",
    "s2.btn": "Listen to Room Silence (2 s)",
    "s2.manual": "Adjust noise gate manually",
    "s2.gate": "Noise Gate Threshold",
    "s2.measuring": "Listening to 2 seconds of room silence...",
    "s2.done": "Done! Room silence measured at {p95} dBFS. Noise gate set automatically to {gate} dBFS.",

    // Setup Step 3
    "s3.title": "Check for speaker bleed",
    "s3.lead": "Put your headphones on as you normally would. We'll stay silent for 1 second, then play a piano chord to verify the piano isn't leaking back into your microphone.",
    "s3.why": "<strong>Why this matters:</strong> If open speakers leak into your mic, the pitch tracker can confuse the piano with your voice. Closed headphones give the cleanest results.",
    "s3.btn": "Run Headphone Check (2 s)",
    "s3.p1": "Step 1 of 2: Listening to silence...",
    "s3.p2": "Step 2 of 2: Playing piano chord to check for bleed...",
    "s3.warn": "Piano sound leaked into your mic (+{db} dB). Lower headphone volume or use closed headphones.",
    "s3.ok": "Clean isolation! Your headphones kept the piano out of your mic (+{db} dB).",

    // Setup Step 4
    "s4.title": "Sync timing & headphone comfort",
    "s4.lead": "Hold one headphone earcup close to your microphone and click Measure. This aligns your <strong>Vocal Mirror</strong> instant replay to the exact beat of the piano.",
    "s4.btn": "Measure Timing Chirp",
    "s4.mirror": "Test Instant Replay (Last 4 s)",
    "s4.monLabel": "HEADPHONE VOICE MONITORING",
    "s4.safeMode": "COMFORT REVERB SAFE MODE",
    "s4.lowLat": "LOW LATENCY (< 12 ms)",
    "s4.off": "Off",
    "s4.reverb": "Comfort Reverb",
    "s4.dry": "Dry + Reverb (< 12 ms)",
    "s4.hint": "Unless your audio interface measures under 12 ms round-trip, dry mic monitoring stays off to prevent echo — Comfort Reverb adds a natural studio room feel instead.",
    "s4.measuring": "Playing swept chirp and measuring timing...",
    "s4.lockedDry": "Synced! Measured {ms} ms round-trip delay. Ultra-low latency detected — dry monitoring is unlocked.",
    "s4.lockedSafe": "Synced! Measured {ms} ms round-trip delay. Instant replay is aligned to the beat, and Comfort Reverb is active.",
    "s4.retry": "Could not hear the chirp clearly. Hold one earcup close to the mic and try again (or skip to use 25 ms default).",

    // Setup Steps 5–7
    "s5.title": "Find your natural speaking pitch",
    "s5.lead": "Click Start, then count slowly <em>\"one, two, three, four, five\"</em> in your relaxed, everyday speaking voice.",
    "s5.btn": "Start Recording Speaking Voice",
    "s5.prompt": "Click Start and count 1 to 5",
    "s5.active": "Listening — speak naturally...",

    "s6.title": "Find your easy lowest note",
    "s6.lead": "Click Start and hum or sing a relaxed <em>\"mah\"</em> gliding gently down to your lowest comfortable, resonant note — no forcing or vocal fry needed.",
    "s6.btn": "Start Capturing Low Range",
    "s6.prompt": "Click Start and hum down gently",
    "s6.active": "Listening — glide gently down...",

    "s7.title": "Find your easy highest note",
    "s7.lead": "Click Start and glide gently upward on <em>\"oo\"</em> or <em>\"nay\"</em> to your highest comfortable note without shouting or pushing volume.",
    "s7.btn": "Start Capturing High Range",
    "s7.prompt": "Click Start and glide upward lightly",
    "s7.active": "Listening — glide lightly upward...",
    "s7.yell": "Easy on the volume — try keeping effort light as you go higher",

    "prof.pause": "Listening... (Click to Pause)",
    "prof.frames": "{n} / {target} stable voice frames",
    "prof.captured": "Captured! Click Next when ready.",

    // Setup Step 8
    "s8.title": "Your vocal map is ready",
    "s8.lead": "Saved offline automatically. Exercises stay comfortably inside your range and guide you smoothly across your vocal bridge.",
    "s8.speaking": "SPEAKING PITCH",
    "s8.range": "COMFORTABLE RANGE",
    "s8.bridge": "VOCAL BRIDGE ZONE",
    "s8.finetune": "FINE-TUNE YOUR VOCAL BRIDGE (OPTIONAL)",
    "s8.hearBridge": "Hear Bridge on Piano",
    "s8.lowerBridge": "Lower Bridge",
    "s8.upperBridge": "Upper Bridge",
    "s8.remeasure": "Re-measure Voice (Steps 5–7)",
    "s8.enter": "Start Practicing →",
    "s8.unprofiled": "UNPROFILED",
    "s8.emptyMap": "Complete Steps 5, 6, and 7 to map your vocal range",

    // Wizard Nav
    "nav.back": "← Back",
    "nav.skip": "Skip for now",
    "nav.next": "Next: {label} →",
    "nav.startPracticing": "Start Practicing →",

    // Practice Studio
    "guided.kicker": "GUIDED SESSION",
    "guided.count": "{n} exercises",
    "guided.progress": "Exercise {i} / {n}",
    "guided.desc": "Not sure where to start? Follow a calm Warmup → Voice → Ear sequence tailored to your range.",
    "guided.start": "▶ Start Guided Warmup",
    "guided.restart": "Restart Guided Warmup",
    "guided.next": "Next: {title} →",
    "guided.done": "Guided warmup complete! Great session.",

    "cat.b.warmup": "Step 1 · Warmup",
    "cat.b.voice": "Step 2 · Build Voice",
    "cat.b.ear": "Step 3 · Train Ear",
    "cat.s.warmup": "1. Warmups · SOVT Glides",
    "cat.s.voice": "2. Chromatic Vocalises",
    "cat.s.ear": "3. Harmonic Ear Training",

    "ctrl.customize": "Customize tempo & guide",
    "ctrl.lesson": "Lesson Controls",
    "ctrl.tempo": "Tempo",
    "ctrl.guideVol": "Piano Guide Volume",
    "ctrl.breath": "Breath Count-In",
    "ctrl.blindTitle": "Blind / Delayed Reveal",
    "ctrl.blindSub": "Hide live pitch line while singing",
    "ctrl.autoMirrorB": "Auto Hear Yourself Back",
    "ctrl.autoMirrorS": "Auto Vocal Mirror",
    "ctrl.autoMirrorSub": "Replay your voice after each take",

    "qc.paused": "Audio is paused.",
    "qc.last": "Last used: {mic} → {out}",
    "qc.connect": "Connect Audio",
    "qc.change": "Change Devices",
    "disc.title": "Audio device disconnected",
    "disc.reconnect": "Reconnect Audio",

    "loop.b.1": "Listen",
    "loop.b.2": "Breathe",
    "loop.b.3": "Sing",
    "loop.b.4": "Hear Yourself",
    "loop.s.1": "Contextualize",
    "loop.s.2": "Audiate & Breathe",
    "loop.s.3": "Sing",
    "loop.s.4": "Vocal Mirror",

    "cue.keySound": "KEY & SOUND",
    "cue.bridgeB": "HIGHER ZONE",
    "cue.bridgeS": "BRIDGE ZONE",
    "cue.bridgeTip": " (Higher bridge zone: stay light and relaxed.)",

    "ov.listenMotif": "Listen to the Piano Melody",
    "ov.listenChord": "Listen to the Starting Chord",
    "ov.keySub": "Key of {key} · Hear the note in your head first",
    "ov.breatheB": "Take a Calm Breath",
    "ov.breatheS": "Audiate & Breathe",
    "ov.beatSub": "Beat {i} of {n}",
    "ov.blindSub": "Blind Mode — trust your ear, trace reveals when you finish",
    "canvas.higher": "↑ Sing higher",
    "canvas.lower": "↓ Sing lower",

    "tr.playB": "▶ Sing Phrase",
    "tr.playS": "▶ Start Phrase",
    "tr.stop": "■ Stop",
    "tr.mirrorB": "↻ Hear Yourself",
    "tr.mirrorS": "↻ Vocal Mirror",
    "tr.save": "+ Save Take",
    "tr.prevB": "← Lower Key",
    "tr.prevS": "← Prev Key",
    "tr.nextB": "Step Up a Key →",
    "tr.nextS": "Next Half-Step (V7 → I) →",

    "fb.kicker": "COACH FEEDBACK",
    "fb.idle": "Press Space to hear the piano chord, take a calm breath, and sing.",
    "fb.corridor": "CORRIDOR",
    "fb.smoothness": "SMOOTHNESS",
    "fb.centerAvg": "CENTER AVG",
    "fb.vibrato": "VIBRATO",
    "fb.steady": "Steady",
    "fb.b.louder": "Try a little louder",
    "fb.b.smooth": "Smooth & steady",
    "fb.b.onPitch": "Right on pitch",
    "fb.b.close": "Close — getting steady",
    "fb.b.retry": "Listen & try once more",

    // Studio Inspector
    "insp.btn": "Studio Inspector",
    "insp.title": "STUDIO INSPECTOR",
    "insp.note": "Informational only · Never graded",
    "insp.vibTitle": "VIBRATO (HEALTHY 4.5–7.5 HZ)",
    "insp.clarity": "Clarity: {db} dB",
    "insp.histTitle": "CENT BIAS HISTOGRAM",
    "insp.reset": "Reset",
    "insp.bias": "Mean bias: {val} c ({dir})",
    "insp.dir.sharp": "sharp",
    "insp.dir.flat": "flat",
    "insp.dir.centered": "centered",
    "insp.lpcWait": "Sing a sustained vowel (< 350 Hz)",
    "insp.tabLpc": "Vowel Pad",
    "insp.tabSpec": "Spectrogram",
    "insp.specStatus": "0–5 kHz Harmonic Spectrum",
    "s1.defaultSuffix": " (Default)",
    "prof.waiting": "Waiting for voice...",
    "status.ready": "Ready — connect your microphone and headphones to begin.",
    "drone.off": "OFF",
    "drone.title": "Drone / Tanpura",
    "drone.start": "▶ Start Drone",
    "drone.stop": "■ Stop Drone",
    "drone.v5": "Warm 1+5",
    "drone.tanpura": "Tanpura",
    "drone.root": "Root",
    "drone.vol": "Drone Level",
    "drone.canvasTitle": "Free Interval & Drone Practice",
    "drone.canvasTip": "Sing intervals freely over the sustained drone to lock intonation by ear.",
    "drone.iv.root": "1 Root",
    "drone.iv.maj3": "3 Maj",
    "drone.iv.fourth": "4th",
    "drone.iv.fifth": "5th",
    "drone.iv.oct": "8 Oct",
    "pack.header": "EXERCISES & PACKS",
    "pack.import": "+ Pack",
    "pack.template": "Template",
    "pack.templateSaved": "Saved pack template to: {path}",
    "pack.delete": "Remove Exercise Pack",
    "pack.loaded": "Loaded pack \"{name}\" ({n} exercises).",
    "lp.barsCount": "{n} bars",
    "lp.beatsCount": "{n} beats",
    "jn.offlinePrefix": "OFFLINE",
    "insp.timingTitle": "VOWEL ON-THE-BEAT TIMING",
    "insp.timingIdle": "Sing a phrase to measure onset timing",
    "insp.timingMean": "Avg: {val} ms ({dir}) · {n} notes",
    "insp.timingEarly": "early",
    "insp.timingLate": "late",
    "insp.timingOnBeat": "on beat",

    // Phrase Looper
    "lp.phrases": "MELODY PHRASES",
    "lp.import": "+ Import .mid / .xml",
    "lp.controls": "LOOP & FADER CONTROLS",
    "lp.startBar": "Start Bar",
    "lp.endBar": "End Bar",
    "lp.guideFader": "Guide Melody Fader",
    "lp.guideHint": "Fade smoothly from 100% piano guide down to 0% independent singing.",
    "lp.transpose": "Transpose",
    "lp.repeatTitle": "Continuous Loop",
    "lp.repeatSub": "Automatically repeat selected bars",
    "lp.rangeLabel": "LOOP RANGE",
    "lp.start": "▶ Start Loop",
    "lp.save": "+ Save to Journal",
    "lp.takeaway": "PHRASE LOOP TAKEAWAY",
    "lp.idle": "Select 2–4 bars and press Space to practice your phrase loop.",
    "lp.bar": "Bar {n}",
    "lp.barsRange": "Bars {a}–{b}",
    "lp.deleteCustom": "Delete imported MIDI",

    // Journal
    "jn.title": "Offline Voice Journal",
    "jn.lead": "Saved takes and latency-aligned audio snippets stored 100% locally so you can hear your progress over time.",
    "jn.refresh": "Refresh",
    "jn.savedTakes": "SAVED TAKES",
    "jn.avgStab": "AVG PITCH STABILITY",
    "jn.avgOff": "AVG CENTER OFFSET",
    "jn.empty": "No saved takes yet. Finish a phrase and click <strong>+ Save Take</strong> to keep a local recording in your Voice Journal.",
    "jn.play": "▶ Play Take ({s}s)",
    "jn.delete": "Delete",
    "jn.notePlaceholder": "Add a quick note (e.g., easy breath on top note)...",
  },

  es: {
    // Header
    "nav.practice": "Práctica",
    "nav.looper": "Bucle de Frases",
    "nav.journal": "Diario",
    "exp.beginner": "Principiante",
    "exp.studio": "Estudio",
    "audio.setup": "Configurar Audio",
    "audio.ready": "Audio Listo",

    // Setup Stepper
    "step.group.soundcheck": "PRUEBA DE SONIDO",
    "step.group.profile": "PERFIL VOCAL",
    "step.0": "1. Audio",
    "step.1": "2. Silencio",
    "step.2": "3. Audífonos",
    "step.3": "4. Tiempo",
    "step.4": "5. Habla",
    "step.5": "6. Grave",
    "step.6": "7. Agudo",
    "step.7": "8. Resumen",
    "step.of": "PASO {n} DE {total}",

    // Setup Step 1
    "s1.title": "Conecta tu micrófono y audífonos",
    "s1.lead": "Elige el micrófono con el que cantarás y los audífonos donde escucharás. Tocaremos un acorde suave de piano para confirmar que ambos funcionan.",
    "s1.mic": "Micrófono",
    "s1.refresh": "Actualizar lista",
    "s1.out": "Audífonos / Salida",
    "s1.connect": "Conectar Audio y Probar Piano",
    "s1.reconnect": "Reconectar Audio",
    "s1.verify": "Habla o tararea para comprobar tu micrófono",
    "s1.chordAgain": "Tocar Acorde de Nuevo",
    "s1.listening": "Habla o tararea para probar...",
    "s1.heard": "Voz detectada: {note}",

    // Setup Step 2
    "s2.title": "Mide el silencio de tu habitación",
    "s2.lead": "Guarda silencio durante 2 segundos. Cowssitura medirá el ruido de fondo (como ventiladores) para no confundirlo con tu voz.",
    "s2.meter": "Nivel de Sala y Línea de Puerta",
    "s2.btn": "Escuchar Silencio (2 s)",
    "s2.manual": "Ajustar puerta de ruido manualmente",
    "s2.gate": "Umbral de Puerta de Ruido",
    "s2.measuring": "Escuchando 2 segundos de silencio...",
    "s2.done": "¡Listo! Silencio medido en {p95} dBFS. Puerta de ruido ajustada automáticamente a {gate} dBFS.",

    // Setup Step 3
    "s3.title": "Verifica aislamiento de audífonos",
    "s3.lead": "Ponte los audífonos como de costumbre. Escucharemos 1 segundo de silencio y luego un acorde de piano para confirmar que el piano no se cuela al micrófono.",
    "s3.why": "<strong>Por qué importa:</strong> Si usas bocinas abiertas, el afinador puede confundir el piano con tu voz. Los audífonos cerrados dan la mejor precisión.",
    "s3.btn": "Probar Audífonos (2 s)",
    "s3.p1": "Paso 1 de 2: Escuchando silencio...",
    "s3.p2": "Paso 2 de 2: Tocando acorde de piano para verificar fugas...",
    "s3.warn": "El piano se filtró al micrófono (+{db} dB). Baja el volumen o usa audífonos cerrados.",
    "s3.ok": "¡Buen aislamiento! Tus audífonos mantuvieron el piano fuera del micrófono (+{db} dB).",

    // Setup Step 4
    "s4.title": "Sincroniza el tiempo y tu monitoreo",
    "s4.lead": "Acerca un auricular al micrófono y haz clic en Medir. Esto alinea tu <strong>Espejo Vocal</strong> al pulso exacto del piano.",
    "s4.btn": "Medir Sincronización",
    "s4.mirror": "Probar Repetición (Últimos 4 s)",
    "s4.monLabel": "MONITOREO DE VOZ EN AUDÍFONOS",
    "s4.safeMode": "MODO SEGURO (REVERB DE SALA)",
    "s4.lowLat": "BAJA LATENCIA (< 12 ms)",
    "s4.off": "Apagado",
    "s4.reverb": "Reverb de Sala",
    "s4.dry": "Voz Seca + Reverb (< 12 ms)",
    "s4.hint": "A menos que tu interfaz mida menos de 12 ms, la voz seca se mantiene apagada para evitar eco molesto; la Reverb de Sala te da un ambiente cómodo de estudio.",
    "s4.measuring": "Emitiendo barrido de prueba y midiendo latencia...",
    "s4.lockedDry": "¡Sincronizado! Latencia medida: {ms} ms. Latencia ultrabaja detectada: voz seca desbloqueada.",
    "s4.lockedSafe": "¡Sincronizado! Latencia medida: {ms} ms. El Espejo Vocal quedó alineado y la Reverb de Sala está activa.",
    "s4.retry": "No se escuchó el barrido con claridad. Acerca un auricular al micrófono e intenta de nuevo (o continúa con 25 ms por defecto).",

    // Setup Steps 5–7
    "s5.title": "Encuentra tu tono natural al hablar",
    "s5.lead": "Haz clic en Empezar y cuenta despacio <em>\"uno, dos, tres, cuatro, cinco\"</em> con tu voz hablada normal y relajada.",
    "s5.btn": "Empezar a Grabar Voz Hablada",
    "s5.prompt": "Haz clic en Empezar y cuenta del 1 al 5",
    "s5.active": "Escuchando — habla con naturalidad...",

    "s6.title": "Encuentra tu nota grave cómoda",
    "s6.lead": "Haz clic en Empezar y canta o tararea un <em>\"mah\"</em> relajado bajando hasta tu nota más grave cómoda, sin forzar ni raspar.",
    "s6.btn": "Capturar Registro Grave",
    "s6.prompt": "Haz clic en Empezar y baja suavemente",
    "s6.active": "Escuchando — desliza suavemente hacia abajo...",

    "s7.title": "Encuentra tu nota aguda cómoda",
    "s7.lead": "Haz clic en Empezar y desliza suavemente hacia arriba en <em>\"uu\"</em> o <em>\"ney\"</em> hasta tu nota aguda cómoda, sin gritar ni empujar volumen.",
    "s7.btn": "Capturar Registro Agudo",
    "s7.prompt": "Haz clic en Empezar y sube con ligereza",
    "s7.active": "Escuchando — sube ligero hacia arriba...",
    "s7.yell": "Cuidado con el volumen — intenta mantener la voz ligera al subir",

    "prof.pause": "Escuchando... (Clic para Pausar)",
    "prof.frames": "{n} / {target} muestras estables de voz",
    "prof.captured": "¡Capturado! Haz clic en Siguiente.",

    // Setup Step 8
    "s8.title": "Tu mapa vocal está listo",
    "s8.lead": "Guardado localmente sin internet. Los ejercicios se adaptan automáticamente a tu rango cómodo y te guían por tu puente vocal.",
    "s8.speaking": "TONO HABLADO",
    "s8.range": "RANGO CÓMODO",
    "s8.bridge": "ZONA DE PUENTE VOCAL",
    "s8.finetune": "AJUSTAR TU PUENTE VOCAL (OPCIONAL)",
    "s8.hearBridge": "Escuchar Puente en Piano",
    "s8.lowerBridge": "Puente Inferior",
    "s8.upperBridge": "Puente Superior",
    "s8.remeasure": "Volver a Medir Voz (Pasos 5–7)",
    "s8.enter": "Comenzar a Practicar →",
    "s8.unprofiled": "SIN PERFIL",
    "s8.emptyMap": "Completa los Pasos 5, 6 y 7 para trazar tu mapa vocal",

    // Wizard Nav
    "nav.back": "← Atrás",
    "nav.skip": "Omitir por ahora",
    "nav.next": "Siguiente: {label} →",
    "nav.startPracticing": "Comenzar a Practicar →",

    // Practice Studio
    "guided.kicker": "SESIÓN GUIADA",
    "guided.count": "{n} ejercicios",
    "guided.progress": "Ejercicio {i} / {n}",
    "guided.desc": "¿No sabes por dónde empezar? Sigue una secuencia tranquila de Calentamiento → Voz → Oído adaptada a tu rango.",
    "guided.start": "▶ Iniciar Calentamiento Guiado",
    "guided.restart": "Reiniciar Calentamiento",
    "guided.next": "Siguiente: {title} →",
    "guided.done": "¡Calentamiento guiado completado! Excelente sesión.",

    "cat.b.warmup": "Paso 1 · Calentamiento",
    "cat.b.voice": "Paso 2 · Construir Voz",
    "cat.b.ear": "Paso 3 · Entrenar Oído",
    "cat.s.warmup": "1. Calentamiento · Deslizamientos SOVT",
    "cat.s.voice": "2. Vocalizaciones Cromáticas",
    "cat.s.ear": "3. Entrenamiento Auditivo Armónico",

    "ctrl.customize": "Ajustar tiempo y guía",
    "ctrl.lesson": "Controles de Lección",
    "ctrl.tempo": "Tempo",
    "ctrl.guideVol": "Volumen de Guía (Piano)",
    "ctrl.breath": "Conteo de Respiración",
    "ctrl.blindTitle": "Modo Ciego / Revelado al Final",
    "ctrl.blindSub": "Oculta la línea en vivo mientras cantas",
    "ctrl.autoMirrorB": "Escucharte al Terminar",
    "ctrl.autoMirrorS": "Espejo Vocal Automático",
    "ctrl.autoMirrorSub": "Reproduce tu voz después de cada toma",

    "qc.paused": "Audio en pausa.",
    "qc.last": "Último equipo: {mic} → {out}",
    "qc.connect": "Conectar Audio",
    "qc.change": "Cambiar Dispositivos",
    "disc.title": "Dispositivo de audio desconectado",
    "disc.reconnect": "Reconectar Audio",

    "loop.b.1": "Escucha",
    "loop.b.2": "Respira",
    "loop.b.3": "Canta",
    "loop.b.4": "Escúchate",
    "loop.s.1": "Contextualiza",
    "loop.s.2": "Audia y Respira",
    "loop.s.3": "Canta",
    "loop.s.4": "Espejo Vocal",

    "cue.keySound": "TONO Y SONIDO",
    "cue.bridgeB": "ZONA AGUDA",
    "cue.bridgeS": "ZONA DE PASSAGGIO",
    "cue.bridgeTip": " (Zona de puente vocal: mantén la voz ligera y sin empuje.)",

    "ov.listenMotif": "Escucha la Melodía del Piano",
    "ov.listenChord": "Escucha el Acorde Inicial",
    "ov.keySub": "Tonalidad de {key} · Escucha la nota en tu mente primero",
    "ov.breatheB": "Respira con Calma",
    "ov.breatheS": "Audia y Respira",
    "ov.beatSub": "Tiempo {i} de {n}",
    "ov.blindSub": "Modo Ciego — confía en tu oído, verás tu trazo al terminar",
    "canvas.higher": "↑ Canta más agudo",
    "canvas.lower": "↓ Canta más grave",

    "tr.playB": "▶ Cantar Frase",
    "tr.playS": "▶ Iniciar Frase",
    "tr.stop": "■ Detener",
    "tr.mirrorB": "↻ Escúchate",
    "tr.mirrorS": "↻ Espejo Vocal",
    "tr.save": "+ Guardar Toma",
    "tr.prevB": "← Tono Más Grave",
    "tr.prevS": "← Tono Anterior",
    "tr.nextB": "Subir Medio Tono →",
    "tr.nextS": "Subir Medio Tono (V7 → I) →",

    "fb.kicker": "GUÍA DEL COACH",
    "fb.idle": "Presiona Espacio para escuchar el acorde, respirar con calma y cantar.",
    "fb.corridor": "CORREDOR",
    "fb.smoothness": "FLUIDEZ",
    "fb.centerAvg": "PROMEDIO",
    "fb.vibrato": "VIBRATO",
    "fb.steady": "Estable",
    "fb.b.louder": "Intenta un poco más fuerte",
    "fb.b.smooth": "Fluido y estable",
    "fb.b.onPitch": "Afinación centrada",
    "fb.b.close": "Muy cerca — tomando estabilidad",
    "fb.b.retry": "Escucha e intenta otra vez",

    // Studio Inspector
    "insp.btn": "Inspector de Estudio",
    "insp.title": "INSPECTOR DE ESTUDIO",
    "insp.note": "Solo informativo · No califica",
    "insp.vibTitle": "VIBRATO (SALUDABLE 4.5–7.5 HZ)",
    "insp.clarity": "Claridad: {db} dB",
    "insp.histTitle": "HISTOGRAMA DE AFINACIÓN",
    "insp.reset": "Reiniciar",
    "insp.bias": "Tendencia media: {val} c ({dir})",
    "insp.dir.sharp": "alta",
    "insp.dir.flat": "baja",
    "insp.dir.centered": "centrada",
    "insp.lpcWait": "Canta una vocal sostenida (< 350 Hz)",
    "insp.tabLpc": "Mapa LPC",
    "insp.tabSpec": "Espectrograma",
    "insp.specStatus": "Espectro Armónico 0–5 kHz",
    "s1.defaultSuffix": " (Predeterminado)",
    "prof.waiting": "Esperando tu voz...",
    "status.ready": "Listo — conecta tu micrófono y audífonos para comenzar.",
    "drone.off": "APAGADO",
    "drone.title": "Bordón / Tanpura",
    "drone.start": "▶ Activar Bordón",
    "drone.stop": "■ Detener Bordón",
    "drone.v5": "1+5 Cálido",
    "drone.tanpura": "Tanpura",
    "drone.root": "Tónica",
    "drone.vol": "Nivel del Bordón",
    "drone.canvasTitle": "Práctica Libre de Intervalos (Bordón)",
    "drone.canvasTip": "Canta intervalos libremente sobre el bordón continuo para afinar de oído.",
    "drone.iv.root": "1 Tónica",
    "drone.iv.maj3": "3 Mayor",
    "drone.iv.fourth": "4ª",
    "drone.iv.fifth": "5ª",
    "drone.iv.oct": "8ª Oct",
    "pack.header": "EJERCICIOS Y PACKS",
    "pack.import": "+ Pack",
    "pack.template": "Plantilla",
    "pack.templateSaved": "Plantilla guardada en: {path}",
    "pack.delete": "Eliminar Pack de Ejercicios",
    "pack.loaded": "Pack \"{name}\" cargado ({n} ejercicios).",
    "lp.barsCount": "{n} compases",
    "lp.beatsCount": "{n} tiempos",
    "jn.offlinePrefix": "SIN CONEXIÓN",
    "insp.timingTitle": "PRECISIÓN RÍTMICA DE VOCAL",
    "insp.timingIdle": "Canta una frase para medir ataques",
    "insp.timingMean": "Prom: {val} ms ({dir}) · {n} notas",
    "insp.timingEarly": "adelantado",
    "insp.timingLate": "atrasado",
    "insp.timingOnBeat": "a tiempo",

    // Phrase Looper
    "lp.phrases": "FRASES MELÓDICAS",
    "lp.import": "+ Importar .mid / .xml",
    "lp.controls": "CONTROLES DE BUCLE Y GUÍA",
    "lp.startBar": "Compás Inicial",
    "lp.endBar": "Compás Final",
    "lp.guideFader": "Fader de Melodía Guía",
    "lp.guideHint": "Baja suavemente del 100% de piano guía al 0% para cantar de forma independiente.",
    "lp.transpose": "Transponer",
    "lp.repeatTitle": "Bucle Continuo",
    "lp.repeatSub": "Repite automáticamente los compases elegidos",
    "lp.rangeLabel": "RANGO DEL BUCLE",
    "lp.start": "▶ Iniciar Bucle",
    "lp.save": "+ Guardar en Diario",
    "lp.takeaway": "RESUMEN DEL BUCLE",
    "lp.idle": "Elige 2–4 compases y presiona Espacio para practicar tu frase.",
    "lp.bar": "Compás {n}",
    "lp.barsRange": "Compases {a}–{b}",
    "lp.deleteCustom": "Eliminar MIDI importado",

    // Journal
    "jn.title": "Diario Vocal Offline",
    "jn.lead": "Tomas guardadas y audios alineados 100% en tu equipo para escuchar tu progreso con el tiempo.",
    "jn.refresh": "Actualizar",
    "jn.savedTakes": "TOMAS GUARDADAS",
    "jn.avgStab": "ESTABILIDAD PROMEDIO",
    "jn.avgOff": "DESVIACIÓN PROMEDIO",
    "jn.empty": "Aún no hay tomas guardadas. Termina una frase y haz clic en <strong>+ Guardar Toma</strong> para guardar un audio local en tu Diario.",
    "jn.play": "▶ Escuchar ({s}s)",
    "jn.delete": "Eliminar",
    "jn.notePlaceholder": "Agrega una nota rápida (ej. respiración ligera en la nota aguda)...",
  },
};

export function tr(lang: Lang, key: string, vars?: Record<string, string | number>): string {
  let out = STRINGS[lang][key] ?? STRINGS.en[key] ?? key;
  if (vars) {
    for (const [k, v] of Object.entries(vars)) {
      out = out.replaceAll(`{${k}}`, String(v));
    }
  }
  return out;
}
