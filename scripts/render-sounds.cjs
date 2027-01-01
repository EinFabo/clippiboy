// Renders ClippiBoy's notification sounds into src-tauri/assets/sounds.
//
// Every one is synthesised with Web Audio, so this file carries the synthesis itself and
// renders it offline.
//
//   npm i --no-save node-web-audio-api
//   node scripts/render-sounds.cjs
//
// Change PICKS or TUNING and run it again to replace the WAVs.
const fs = require("fs");
const path = require("path");
const { OfflineAudioContext } = require("node-web-audio-api");

const OUT = path.join(__dirname, "..", "src-tauri", "assets", "sounds");
/** Event → sound family (g04 Marimba, g06 Soft-Chip, g07 Tap). */
const PICKS = { clip: "g06", shot: "g07", recStart: "g06", recStop: "g06", bufOn: "g06", bufOff: "g06", friend: "g06", received: "g06", error: "g04" };
/** The tuning: room %, warmth, semitones, length %. */
const TUNING = { room: 5, warm: 22, pitch: -4, len: 60 };
const FILES = {
  clip: "clip-saved.wav", shot: "screenshot.wav", recStart: "recording-started.wav", recStop: "recording-saved.wav",
  bufOn: "buffer-on.wav", bufOff: "buffer-off.wav", friend: "friend-online.wav", received: "clip-received.wav", error: "error.wav",
};

// ---- the synthesis ----
const SYNTH = String.raw`
let ctx = null, voiceIn, lowpass, wet, dry, master, bed = null, bedGain = null;
const T = { room: 18, warm: 45, pitch: 0, len: 100 };
const DEFAULT_T = { ...T };
const m = (n) => 440 * Math.pow(2, (n + T.pitch - 69) / 12);
const L = (s) => s * T.len / 100;
const warmHz = () => 12000 * Math.pow(2600 / 12000, T.warm / 100); // 0 → 12 kHz, 100 → 2.6 kHz

function impulse(seconds = 1.3, decay = 3.2) {
  const rate = ctx.sampleRate, len = Math.floor(rate * seconds), ir = ctx.createBuffer(2, len, rate);
  const pre = Math.floor(rate * 0.012);
  for (let c = 0; c < 2; c++) {
    const d = ir.getChannelData(c); let lp = 0;
    for (let i = pre; i < len; i++) {
      // filtered noise: the highs die away faster than the mids — like a real room
      const k = 0.25 + 0.6 * (i / len);
      lp += k * ((Math.random() * 2 - 1) - lp);
      d[i] = lp * Math.pow(1 - (i - pre) / (len - pre), decay);
    }
  }
  return ir;
}
function audio() {
  if (!ctx) {
    ctx = makeCtx();
    voiceIn = ctx.createGain();
    const hp = ctx.createBiquadFilter(); hp.type = "highpass"; hp.frequency.value = 170; hp.Q.value = 0.6;
    lowpass = ctx.createBiquadFilter(); lowpass.type = "lowpass"; lowpass.Q.value = 0.5; lowpass.frequency.value = warmHz();
    const sat = ctx.createWaveShaper(); const curve = new Float32Array(1024);
    for (let i = 0; i < 1024; i++) { const x = i / 511.5 - 1; curve[i] = Math.tanh(1.4 * x) / Math.tanh(1.4); }
    sat.curve = curve; sat.oversample = "4x";
    const verb = ctx.createConvolver(); verb.buffer = impulse();
    dry = ctx.createGain(); wet = ctx.createGain();
    master = ctx.createGain(); master.gain.value = vol.value / 100;
    const comp = ctx.createDynamicsCompressor();
    comp.threshold.value = -16; comp.knee.value = 12; comp.ratio.value = 3; comp.attack.value = 0.003; comp.release.value = 0.15;
    voiceIn.connect(hp).connect(lowpass).connect(sat);
    sat.connect(dry).connect(master);
    sat.connect(verb).connect(wet).connect(master);
    master.connect(comp).connect(ctx.destination);
    applyTune();
  }
  
  return ctx;
}
function applyTune() {
  if (!ctx) return;
  wet.gain.value = T.room / 100 * 1.6;
  dry.gain.value = 1 - T.room / 100 * 0.5;
  lowpass.frequency.value = warmHz();
}

// ---------- building blocks ----------
/** One partial: sine (or triangle), soft attack, natural exponential decay. */
function partial(t, f, { g = 0.2, a = 0.004, d = 0.3, type = "sine", pan = 0, glide = 0 } = {}) {
  const o = ctx.createOscillator(); o.type = type;
  if (glide) { o.frequency.setValueAtTime(f * (1 + glide), t); o.frequency.exponentialRampToValueAtTime(f, t + 0.025); }
  else o.frequency.value = f;
  const v = ctx.createGain(); d = L(d);
  v.gain.setValueAtTime(0, t);
  v.gain.linearRampToValueAtTime(g, t + a);
  v.gain.setTargetAtTime(0, t + a, d / 3.2);
  let node = o.connect(v);
  if (pan && ctx.createStereoPanner) { const p = ctx.createStereoPanner(); p.pan.value = pan; node = node.connect(p); }
  node.connect(voiceIn);
  o.start(t); o.stop(t + a + d * 2.2 + 0.05);
}
let tickBuf = null;
/** A tiny strike (≈ 8 ms of decaying noise, band-passed) — gives the tone an outline without sounding like noise. */
function tick(t, { f = 4500, q = 2.5, g = 0.12 } = {}) {
  if (!tickBuf) {
    tickBuf = ctx.createBuffer(1, Math.floor(ctx.sampleRate * 0.03), ctx.sampleRate);
    const d = tickBuf.getChannelData(0);
    for (let i = 0; i < d.length; i++) d[i] = (Math.random() * 2 - 1) * Math.exp(-i / (ctx.sampleRate * 0.0018));
  }
  const s = ctx.createBufferSource(); s.buffer = tickBuf;
  const bp = ctx.createBiquadFilter(); bp.type = "bandpass"; bp.frequency.value = f; bp.Q.value = q;
  const v = ctx.createGain(); v.gain.value = g;
  s.connect(bp).connect(v).connect(voiceIn); s.start(t);
}
/** FM voice with decaying modulation depth — for Rhodes and marimba. */
function fm(t, f, { g = 0.2, ratio = 1, index = 1, idxDecay = 0.25, d = 0.6, a = 0.003 } = {}) {
  const c = ctx.createOscillator(), mo = ctx.createOscillator(), mg = ctx.createGain(), v = ctx.createGain();
  c.frequency.value = f; mo.frequency.value = f * ratio; d = L(d);
  mg.gain.setValueAtTime(f * index, t);
  mg.gain.setTargetAtTime(0, t, idxDecay / 3);
  mo.connect(mg).connect(c.frequency);
  v.gain.setValueAtTime(0, t); v.gain.linearRampToValueAtTime(g, t + a); v.gain.setTargetAtTime(0, t + a, d / 3.2);
  c.connect(v).connect(voiceIn);
  c.start(t); mo.start(t); c.stop(t + d * 2.2 + 0.05); mo.stop(t + d * 2.2 + 0.05);
}

// ---------- instruments: (time, MIDI note, strength 0..1) ----------
const INSTR = {
  // Glass: fundamental, octave, quiet 3rd partial; a second fundamental +4 cents on the right → width instead of edge
  glass: (t, n, v = 1) => {
    const f = m(n);
    partial(t, f, { g: 0.2 * v, d: 0.65, pan: -0.25 });
    partial(t, f * 1.0023, { g: 0.12 * v, d: 0.6, pan: 0.3 });
    partial(t, f * 2, { g: 0.06 * v, d: 0.3 });
    partial(t, f * 3, { g: 0.018 * v, d: 0.12 });
    tick(t, { f: 6000, g: 0.05 * v });
  },
  // Crystal: almost a pure sine, long soft decay
  crystal: (t, n, v = 1) => {
    const f = m(n);
    partial(t, f, { g: 0.24 * v, a: 0.008, d: 0.9, pan: -0.15 });
    partial(t, f * 2.001, { g: 0.035 * v, a: 0.008, d: 0.5, pan: 0.2 });
  },
  // Kalimba: plucked tongue — a short pitch slide from above, overtone at ~5.9×, a small wooden strike
  kalimba: (t, n, v = 1) => {
    const f = m(n);
    partial(t, f, { g: 0.24 * v, a: 0.002, d: 0.5, glide: 0.012 });
    partial(t, f * 5.9, { g: 0.03 * v, a: 0.001, d: 0.06 });
    tick(t, { f: 1400, q: 1.2, g: 0.07 * v });
  },
  // Marimba: fundamental plus a short 4th partial, soft
  marimba: (t, n, v = 1) => {
    const f = m(n - 12);
    fm(t, f, { g: 0.26 * v, ratio: 4, index: 0.9, idxDecay: 0.05, d: 0.42, a: 0.002 });
    partial(t, f * 2, { g: 0.05 * v, d: 0.2 });
    tick(t, { f: 2200, q: 1.5, g: 0.04 * v });
  },
  // Rhodes: electric piano — FM 1:1, the modulation (the bite) decays fast, the body stays warm
  rhodes: (t, n, v = 1) => {
    const f = m(n - 12);
    fm(t, f, { g: 0.22 * v, ratio: 1, index: 1.6, idxDecay: 0.18, d: 0.7 });
    partial(t, f * 2, { g: 0.04 * v, d: 0.35, pan: 0.2 });
    tick(t, { f: 3000, q: 2, g: 0.03 * v });
  },
  // Soft-Chip: 8-bit melody, but triangle instead of square and kept short — round instead of scratchy
  chip: (t, n, v = 1) => {
    const f = m(n);
    partial(t, f, { g: 0.22 * v, a: 0.003, d: 0.22, type: "triangle" });
    partial(t, f * 2, { g: 0.04 * v, a: 0.003, d: 0.1, type: "triangle", pan: 0.2 });
  },
  // Tap: round click — a tiny strike plus a very short sine dab
  tap: (t, n, v = 1) => {
    const f = m(n);
    tick(t, { f: 3800, q: 3, g: 0.14 * v });
    partial(t, f, { g: 0.2 * v, a: 0.002, d: 0.09 });
    partial(t, f / 2, { g: 0.08 * v, a: 0.002, d: 0.06 });
  },
};

// ---------- motifs (the same for every family) ----------
// D major pentatonic around D5: 74 D · 76 E · 78 F# · 81 A · 83 B · 86 D' · 88 E' · 90 F#' · 93 A'
const seq = (notes, step, vel = 1) => (play, t) =>
  notes.forEach((n, i) => [].concat(n).forEach((k) => play(t + i * step, k, Array.isArray(vel) ? vel[i] : vel)));
const MOTIF = {
  clip: seq([81, 86], 0.075),
  recStart: seq([74, 78, 81], 0.07),
  recStop: seq([86, 81, 74], 0.08, [0.8, 0.85, 1]),
  bufOn: seq([74, 81], 0.075),
  bufOff: seq([81, 74], 0.085, 0.75),
  friend: seq([88, 93], 0.12, 0.85),
  received: seq([86, 90, 93, 98], 0.05, [0.7, 0.75, 0.8, 0.9]),
  // Error: lower, a close interval and a step down — serious but not shrill
  error: seq([[69, 70], 66], 0.14, [0.75, 0.9]),
};
// Screenshot: a shutter — two round strikes, the second lower, plus a bright tone
function shutter(play, t) {
  tick(t, { f: 5200, q: 3, g: 0.16 });
  tick(t + 0.055, { f: 3000, q: 3, g: 0.13 });
  play(t + 0.055, 90, 0.55);
}

const EVENTS = [
  ["clip", "Clip", "clip saved"],
  ["shot", "Screenshot", "picture taken"],
  ["recStart", "Rec ●", "recording starts"],
  ["recStop", "Rec ■", "recording saved"],
  ["bufOn", "Buffer on", "buffer runs"],
  ["bufOff", "Buffer off", "buffer stopped"],
  ["friend", "Friend", "comes online"],
  ["received", "Received", "clip from a friend"],
  ["error", "Error", "something went wrong"],
];
const FAMILIES = [
  { id: "g01", name: "Glass", instr: "glass" },
  { id: "g02", name: "Crystal", instr: "crystal" },
  { id: "g03", name: "Kalimba", instr: "kalimba" },
  { id: "g04", name: "Marimba", instr: "marimba" },
  { id: "g05", name: "Rhodes", instr: "rhodes" },
  { id: "g06", name: "Soft-Chip", instr: "chip" },
  { id: "g07", name: "Tap", instr: "tap" },
];
const playEvent = (fam, ev, t) => {
  const p = INSTR[fam.instr];
  if (ev === "shot") shutter(p, t); else MOTIF[ev](p, t);
};

`;
// ---- end of the synthesis ----

const RATE = 48000, SECONDS = 2.5;

const api = new Function("makeCtx", "vol", SYNTH + `
  return { T, FAMILIES, playEvent, audio, applyTune, reset: () => { ctx = null; tickBuf = null; } };
`);

(async () => {
  for (const [ev, famId] of Object.entries(PICKS)) {
    let off;
    const lab = api(() => (off = new OfflineAudioContext(2, RATE * SECONDS, RATE)), { value: 70 });
    Object.assign(lab.T, TUNING);
    lab.audio();
    lab.applyTune();
    lab.playEvent(lab.FAMILIES.find((f) => f.id === famId), ev, 0.01);
    const buf = await off.startRendering();
    const l = buf.getChannelData(0), r = buf.getChannelData(1);
    // The end: until the level stays below -70 dB, plus 20 ms of fade-out
    let top = 0;
    for (let i = 0; i < l.length; i++) top = Math.max(top, Math.abs(l[i]), Math.abs(r[i]));
    // End: where the tail stays 48 dB below the peak — past that it is room nobody hears
    const floor = top * Math.pow(10, -48 / 20);
    let end = l.length;
    while (end > 0 && Math.abs(l[end - 1]) < floor && Math.abs(r[end - 1]) < floor) end--;
    end = Math.min(l.length, end + Math.floor(RATE * 0.02));
    let peak = 0, sum = 0;
    for (let i = 0; i < end; i++) { peak = Math.max(peak, Math.abs(l[i]), Math.abs(r[i])); sum += l[i] * l[i] + r[i] * r[i]; }
    const rms = Math.sqrt(sum / (2 * end));
    // Even out the loudness: RMS to -20 dBFS, peak at most -1 dBFS
    const gain = Math.min(0.1 / rms, 0.89 / peak);
    const pcm = Buffer.alloc(44 + end * 4);
    pcm.write("RIFF", 0); pcm.writeUInt32LE(36 + end * 4, 4); pcm.write("WAVE", 8);
    pcm.write("fmt ", 12); pcm.writeUInt32LE(16, 16); pcm.writeUInt16LE(1, 20); pcm.writeUInt16LE(2, 22);
    pcm.writeUInt32LE(RATE, 24); pcm.writeUInt32LE(RATE * 4, 28); pcm.writeUInt16LE(4, 32); pcm.writeUInt16LE(16, 34);
    pcm.write("data", 36); pcm.writeUInt32LE(end * 4, 40);
    const fade = Math.floor(RATE * 0.02);
    for (let i = 0; i < end; i++) {
      const f = i > end - fade ? (end - i) / fade : 1;
      pcm.writeInt16LE(Math.round(Math.max(-1, Math.min(1, l[i] * gain * f)) * 32767), 44 + i * 4);
      pcm.writeInt16LE(Math.round(Math.max(-1, Math.min(1, r[i] * gain * f)) * 32767), 46 + i * 4);
    }
    fs.writeFileSync(path.join(OUT, FILES[ev]), pcm);
    console.log(ev, famId, `${(end / RATE * 1000).toFixed(0)} ms`, `peak ${(20 * Math.log10(peak)).toFixed(1)} dB`, `gain ${(20 * Math.log10(gain)).toFixed(1)} dB`);
  }
})();
