/**
 * Mission 20 — pure audio DSP. Zero-dep + DOM-free (mirrors `fx-pipeline.ts`
 * for pixels: same inputs always yield the same bytes).
 *
 * Two consumers share every function here:
 * - the live engine (`audioengine.ts`) turns knot lists into Web Audio
 *   `setValueAtTime`/`linearRamp` automation and node params;
 * - the export mixdown (`export-audio.ts`) issues the identical calls on
 *   the offline context, so preview and export agree by construction.
 *
 * Conventions:
 * - Time is integer ticks at TICKS_PER_SECOND unless a signature says sec/ms.
 * - Gains are linear multipliers; dB helpers convert (`dbToLinear`).
 * - Sample processing is mono Float32Array in, new Float32Array out
 *   (callers map channels); -Inf dB (silence) is preserved, never NaN.
 */
import { TICKS_PER_SECOND, type GainPoint } from "./types.ts";
import { EditorValidationError } from "./types.ts";

/** dBFS → linear amplitude. */
export function dbToLinear(db: number): number {
  return 10 ** (db / 20);
}

/** Linear amplitude → dBFS (-Infinity for silence). */
export function linearToDb(linear: number): number {
  if (!(linear > 0)) return -Infinity;
  return 20 * Math.log10(linear);
}

// ---------------------------------------------------------------------------
// Gain envelopes + fades (automation math shared by both schedulers)
// ---------------------------------------------------------------------------

/** Linear gain at clip-relative `relTicks` (ends hold; empty = 1). */
export function evaluateEnvelope(points: readonly GainPoint[] | undefined, relTicks: number): number {
  if (!points || points.length === 0) return 1;
  const sorted = [...points].sort((a, b) => a.time - b.time);
  if (relTicks <= sorted[0].time) return sorted[0].gain;
  const last = sorted[sorted.length - 1];
  if (relTicks >= last.time) return last.gain;
  for (let i = 0; i < sorted.length - 1; i++) {
    const a = sorted[i];
    const b = sorted[i + 1];
    if (relTicks >= a.time && relTicks <= b.time) {
      const span = b.time - a.time;
      const t = span <= 0 ? 0 : (relTicks - a.time) / span;
      return a.gain + (b.gain - a.gain) * t;
    }
  }
  return last.gain;
}

/**
 * Fade multiplier at clip-relative `relTicks`: linear 0→1 over the head,
 * 1→0 over the tail, clamped to the clip window (mirrors the schedulers'
 * clamping exactly, including crossed fades when in+out exceed duration).
 */
export function fadeGainAt(
  fadeInTicks: number,
  fadeOutTicks: number,
  durationTicks: number,
  relTicks: number,
): number {
  const fadeIn = Math.min(Math.max(0, fadeInTicks), Math.max(0, durationTicks));
  const fadeOut = Math.min(Math.max(0, fadeOutTicks), Math.max(0, durationTicks));
  let gain = 1;
  if (fadeIn > 0 && relTicks < fadeIn) gain = Math.min(gain, Math.max(0, relTicks / fadeIn));
  const tailStart = Math.max(0, durationTicks - fadeOut);
  if (fadeOut > 0 && relTicks > tailStart) {
    gain = Math.min(gain, Math.max(0, (durationTicks - relTicks) / fadeOut));
  }
  return Math.min(1, Math.max(0, gain));
}

/** Full clip gain at `relTicks`: volume × fades × envelope × norm offset. */
export function clipGainAt(
  opts: {
    volume: number;
    fadeInTicks: number;
    fadeOutTicks: number;
    durationTicks: number;
    envelope?: readonly GainPoint[];
    normGainDb?: number;
  },
  relTicks: number,
): number {
  const fade = fadeGainAt(opts.fadeInTicks, opts.fadeOutTicks, opts.durationTicks, relTicks);
  const env = evaluateEnvelope(opts.envelope, relTicks);
  const norm = opts.normGainDb === undefined ? 1 : dbToLinear(opts.normGainDb);
  return Math.max(0, opts.volume * fade * env * norm);
}

export interface GainKnot {
  /** Clip-relative ticks. */
  relTicks: number;
  gain: number;
}

/**
 * Automation knots for one clip window: fade corners + envelope points
 * inside `(0, duration)`, all sampled through `clipGainAt` (so fades,
 * envelopes, and normalization compose). Sorted, deduplicated, covering
 * `[fromRelTicks, duration]`. Schedulers emit `setValueAtTime` for the
 * first knot and for holds (value unchanged), `linearRamp` otherwise —
 * which reproduces the legacy fade-only call sequences exactly.
 */
export function gainKnots(
  opts: {
    volume: number;
    fadeInTicks: number;
    fadeOutTicks: number;
    durationTicks: number;
    envelope?: readonly GainPoint[];
    normGainDb?: number;
  },
  fromRelTicks = 0,
): GainKnot[] {
  const duration = Math.max(0, Math.round(opts.durationTicks));
  const from = Math.min(Math.max(0, Math.round(fromRelTicks)), duration);
  const fadeIn = Math.min(Math.max(0, Math.round(opts.fadeInTicks)), duration);
  const fadeOut = Math.min(Math.max(0, Math.round(opts.fadeOutTicks)), duration);
  const times = new Set<number>([0, duration]);
  if (fadeIn > 0 && fadeIn < duration) times.add(fadeIn);
  const tailStart = duration - fadeOut;
  if (fadeOut > 0 && tailStart > 0 && tailStart < duration) times.add(tailStart);
  for (const p of opts.envelope ?? []) {
    const t = Math.round(p.time);
    if (t > 0 && t < duration) times.add(t);
  }
  const sorted = [...times].sort((a, b) => a - b).filter((t) => t >= from);
  if (sorted.length === 0 || sorted[0] !== from) sorted.unshift(from);
  return sorted.map((relTicks) => ({ relTicks, gain: clipGainAt(opts, relTicks) }));
}

// ---------------------------------------------------------------------------
// 3-band EQ (RBJ cookbook biquads, Direct Form I)
// ---------------------------------------------------------------------------

export interface BiquadSection {
  b0: number;
  b1: number;
  b2: number;
  a1: number;
  a2: number;
}

function rbjNormalize(b0: number, b1: number, b2: number, a0: number, a1: number, a2: number): BiquadSection {
  return { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 };
}

/** Low shelf at `freq` Hz, `gainDb` dB (S = shelf slope, default 1). */
export function lowShelfCoeffs(sampleRate: number, freq: number, gainDb: number, slope = 1): BiquadSection {
  const a = 10 ** (gainDb / 40);
  const w0 = (2 * Math.PI * Math.max(1, freq)) / Math.max(1, sampleRate);
  const alpha = (Math.sin(w0) / 2) * Math.sqrt((a + 1 / a) * (1 / Math.max(1e-6, slope) - 1) + 2);
  const cosW = Math.cos(w0);
  const sqrtA = Math.sqrt(a);
  return rbjNormalize(
    a * (a + 1 - (a - 1) * cosW + 2 * sqrtA * alpha),
    2 * a * (a - 1 - (a + 1) * cosW),
    a * (a + 1 - (a - 1) * cosW - 2 * sqrtA * alpha),
    a + 1 + (a - 1) * cosW + 2 * sqrtA * alpha,
    -2 * (a - 1 + (a + 1) * cosW),
    a + 1 + (a - 1) * cosW - 2 * sqrtA * alpha,
  );
}

/** Peaking bell at `freq` Hz, `gainDb` dB, Q factor. */
export function peakingCoeffs(sampleRate: number, freq: number, gainDb: number, q = 1): BiquadSection {
  const a = 10 ** (gainDb / 40);
  const w0 = (2 * Math.PI * Math.max(1, freq)) / Math.max(1, sampleRate);
  const alpha = Math.sin(w0) / (2 * Math.max(1e-6, q));
  const cosW = Math.cos(w0);
  return rbjNormalize(
    1 + alpha * a,
    -2 * cosW,
    1 - alpha * a,
    1 + alpha / a,
    -2 * cosW,
    1 - alpha / a,
  );
}

/** High shelf at `freq` Hz, `gainDb` dB (S = shelf slope, default 1). */
export function highShelfCoeffs(sampleRate: number, freq: number, gainDb: number, slope = 1): BiquadSection {
  const a = 10 ** (gainDb / 40);
  const w0 = (2 * Math.PI * Math.max(1, freq)) / Math.max(1, sampleRate);
  const alpha = (Math.sin(w0) / 2) * Math.sqrt((a + 1 / a) * (1 / Math.max(1e-6, slope) - 1) + 2);
  const cosW = Math.cos(w0);
  const sqrtA = Math.sqrt(a);
  return rbjNormalize(
    a * (a + 1 + (a - 1) * cosW + 2 * sqrtA * alpha),
    -2 * a * (a - 1 + (a + 1) * cosW),
    a * (a + 1 + (a - 1) * cosW - 2 * sqrtA * alpha),
    a + 1 - (a - 1) * cosW + 2 * sqrtA * alpha,
    2 * (a - 1 - (a + 1) * cosW),
    a + 1 - (a - 1) * cosW - 2 * sqrtA * alpha,
  );
}

/**
 * Fixed 3-band chain: low shelf 200 Hz, peaking 1 kHz (Q 1), high shelf
 * 4 kHz. Returns fresh sections (empty = all bands 0 dB, bit-transparent).
 */
export function eq3Sections(
  sampleRate: number,
  eq: { lowDb: number; midDb: number; highDb: number },
): BiquadSection[] {
  const sections: BiquadSection[] = [];
  if (eq.lowDb !== 0) sections.push(lowShelfCoeffs(sampleRate, 200, eq.lowDb));
  if (eq.midDb !== 0) sections.push(peakingCoeffs(sampleRate, 1000, eq.midDb, 1));
  if (eq.highDb !== 0) sections.push(highShelfCoeffs(sampleRate, 4000, eq.highDb));
  return sections;
}

/** Run biquad sections in series (new array; state resets per call). */
export function applyBiquads(
  samples: Float32Array,
  sections: readonly BiquadSection[],
): Float32Array {
  const out = new Float32Array(samples.length);
  out.set(samples);
  for (const s of sections) {
    let x1 = 0;
    let x2 = 0;
    let y1 = 0;
    let y2 = 0;
    for (let n = 0; n < out.length; n++) {
      const x0 = out[n];
      const y0 = s.b0 * x0 + s.b1 * x1 + s.b2 * x2 - s.a1 * y1 - s.a2 * y2;
      x2 = x1;
      x1 = x0;
      y2 = y1;
      y1 = y0;
      out[n] = y0;
    }
  }
  return out;
}

// ---------------------------------------------------------------------------
// Compressor (peak detector + soft-knee static curve)
// ---------------------------------------------------------------------------

export interface CompSettings {
  thresholdDb: number;
  ratio: number;
  attackMs: number;
  releaseMs: number;
  kneeDb?: number;
  makeupDb?: number;
}

/** Static-curve reduction in dB for an input level (0 below the knee). */
export function staticCurveGainDb(inputDb: number, settings: CompSettings): number {
  const knee = Math.max(0, settings.kneeDb ?? 0);
  const over = inputDb - settings.thresholdDb;
  if (over <= -knee / 2) return 0;
  if (over >= knee / 2 || knee <= 0) {
    return over * (1 - 1 / Math.max(1, settings.ratio));
  }
  const x = over + knee / 2;
  return ((1 / Math.max(1, settings.ratio) - 1) * x * x) / (2 * knee);
}

/** Feed-forward peak compressor (new array). Silence stays silent. */
export function applyCompressor(
  samples: Float32Array,
  sampleRate: number,
  settings: CompSettings,
): Float32Array {
  const out = new Float32Array(samples.length);
  const rate = Math.max(1, sampleRate);
  const attackCoef = Math.exp(-1 / Math.max(1e-6, (settings.attackMs / 1000) * rate));
  const releaseCoef = Math.exp(-1 / Math.max(1e-6, (settings.releaseMs / 1000) * rate));
  const makeup = dbToLinear(settings.makeupDb ?? 0);
  // Floored at −120 dB so the one-pole follower starts finite and silence
  // (which maps to −Inf) can never poison it.
  let envDb = -120;
  for (let n = 0; n < samples.length; n++) {
    const peakDb = Math.max(-120, linearToDb(Math.abs(samples[n])));
    if (peakDb > envDb) {
      envDb = attackCoef * envDb + (1 - attackCoef) * peakDb;
      if (envDb > peakDb) envDb = peakDb;
    } else {
      envDb = releaseCoef * envDb + (1 - releaseCoef) * peakDb;
    }
    const reductionDb = staticCurveGainDb(envDb, settings);
    out[n] = samples[n] * dbToLinear(-reductionDb) * makeup;
  }
  return out;
}

// ---------------------------------------------------------------------------
// Normalization + pitch (varispeed) + noise gate v1
// ---------------------------------------------------------------------------

/** Peak level in dBFS (-Infinity for all-silence). */
export function peakDb(samples: Float32Array): number {
  let peak = 0;
  for (let i = 0; i < samples.length; i++) {
    const v = Math.abs(samples[i]);
    if (v > peak) peak = v;
  }
  return linearToDb(peak);
}

/**
 * Offset in dB that brings the peak to `targetDb` (null when silent —
 * nothing to normalize, and callers must not apply +Inf).
 */
export function normalizationGainDb(samples: Float32Array, targetDb: number): number | null {
  const peak = peakDb(samples);
  if (!Number.isFinite(peak)) return null;
  return targetDb - peak;
}

/** Apply a static dB offset (new array). */
export function applyGainDb(samples: Float32Array, gainDb: number): Float32Array {
  const mult = dbToLinear(gainDb);
  const out = new Float32Array(samples.length);
  for (let i = 0; i < samples.length; i++) out[i] = samples[i] * mult;
  return out;
}

/** Playback-rate multiplier for a semitone shift (varispeed). */
export function pitchRate(semitones: number): number {
  return 2 ** (semitones / 12);
}

/** Effective playback rate incl. varispeed pitch (tempo follows pitch). */
export function effectiveRate(speed: number, pitchSt?: number): number {
  return speed * pitchRate(pitchSt ?? 0);
}

/**
 * Varispeed resample (tempo follows pitch — documented): output length is
 * `round(N / rate)` via linear interpolation. Identity (empty rate 1)
 * reproduces the input exactly.
 */
export function varispeed(samples: Float32Array, semitones: number): Float32Array {
  const rate = pitchRate(semitones);
  if (rate === 1) return new Float32Array(samples);
  const outLen = Math.max(1, Math.round(samples.length / rate));
  const out = new Float32Array(outLen);
  for (let i = 0; i < outLen; i++) {
    const pos = i * rate;
    const i0 = Math.min(samples.length - 1, Math.floor(pos));
    const i1 = Math.min(samples.length - 1, i0 + 1);
    const frac = pos - Math.floor(pos);
    out[i] = samples[i0] + (samples[i1] - samples[i0]) * frac;
  }
  return out;
}

export interface GateSettings {
  thresholdDb: number;
  attackMs?: number;
  releaseMs?: number;
}

/**
 * Noise gate v1 (new array): below-threshold regions ramp to silence with
 * attack/release ballistics; above-threshold passes untouched. Hysteresis-
 * free by design (v1); threshold crossings are sample-exact and gated gain
 * never exceeds 1.
 */
export function applyNoiseGate(
  samples: Float32Array,
  sampleRate: number,
  settings: GateSettings,
): Float32Array {
  const out = new Float32Array(samples.length);
  const rate = Math.max(1, sampleRate);
  const attackCoef = Math.exp(-1 / Math.max(1e-6, ((settings.attackMs ?? 1) / 1000) * rate));
  const releaseCoef = Math.exp(-1 / Math.max(1e-6, ((settings.releaseMs ?? 100) / 1000) * rate));
  const thresh = dbToLinear(settings.thresholdDb);
  let gain = 1;
  for (let n = 0; n < samples.length; n++) {
    const open = Math.abs(samples[n]) >= thresh ? 1 : 0;
    const coef = open === 1 ? attackCoef : releaseCoef;
    gain = coef * gain + (1 - coef) * open;
    out[n] = samples[n] * Math.min(1, Math.max(0, gain));
  }
  return out;
}

// ---------------------------------------------------------------------------
// Sidechain ducking (timeline-driven: dialogue windows duck music)
// ---------------------------------------------------------------------------

export interface DuckingRule {
  depthDb: number;
  attackTicks: number;
  releaseTicks: number;
}

export interface DuckKnot {
  /** Absolute timeline ticks. */
  atTicks: number;
  /** Linear gain multiplier (1 = open, duck = attenuated). */
  gain: number;
}

/**
 * Ducking automation over a music window `[musicStart, musicEnd)`: while any
 * dialogue `[start, end)` plays, gain drops to the depth with attack ramps
 * opening early and release tails closing late (both clipped to the music
 * window). Overlapping dialogue merges by minimum gain. Sorted, unique
 * times, always covering both window edges.
 */
export function duckingKnots(
  musicStart: number,
  musicEnd: number,
  dialogues: ReadonlyArray<{ start: number; end: number }>,
  rule: DuckingRule,
): DuckKnot[] {
  const start = Math.round(musicStart);
  const end = Math.max(start, Math.round(musicEnd));
  const duck = dbToLinear(-Math.max(0, rule.depthDb));
  const attack = Math.max(0, Math.round(rule.attackTicks));
  const release = Math.max(0, Math.round(rule.releaseTicks));
  const times = new Set<number>([start, end]);
  const windows: Array<{ openAt: number; holdAt: number; closeAt: number; shutAt: number }> = [];
  for (const d of dialogues) {
    const s = Math.round(d.start);
    const e = Math.round(d.end);
    if (e <= start || s >= end || e <= s) continue;
    const openAt = Math.max(start, s - attack);
    const holdAt = Math.min(end, Math.max(start, s));
    const closeAt = Math.min(end, Math.max(start, e));
    const shutAt = Math.min(end, e + release);
    windows.push({ openAt, holdAt, closeAt, shutAt });
    times.add(openAt);
    times.add(holdAt);
    times.add(closeAt);
    times.add(shutAt);
  }
  const gainAt = (t: number): number => {
    let gain = 1;
    for (const w of windows) {
      let g = 1;
      if (t < w.openAt || t > w.shutAt) {
        g = 1;
      } else if (t < w.holdAt) {
        const span = Math.max(1, w.holdAt - w.openAt);
        g = 1 + (duck - 1) * ((t - w.openAt) / span);
      } else if (t <= w.closeAt) {
        g = duck;
      } else {
        const span = Math.max(1, w.shutAt - w.closeAt);
        g = duck + (1 - duck) * ((t - w.closeAt) / span);
      }
      if (g < gain) gain = g;
    }
    return gain;
  };
  // Zero-length edges are instant: duplicate-time knots pin the hold on one
  // side and the duck on the other, so schedulers emit a set + a
  // same-timestamp ramp (an instant step) instead of a long false ramp.
  // Values sample the true curve a tick away, so overlaps stay minimums.
  const ordered: Array<{ at: number; gain: number; ord: number }> = [...times]
    .sort((a, b) => a - b)
    .map((at) => ({ at, gain: gainAt(at), ord: 0 }));
  if (attack === 0) {
    for (const w of windows) {
      if (w.holdAt > start) ordered.push({ at: w.holdAt, gain: gainAt(w.holdAt - 1), ord: -1 });
    }
  }
  if (release === 0) {
    for (const w of windows) {
      if (w.closeAt < end) ordered.push({ at: w.closeAt, gain: gainAt(w.closeAt + 1), ord: 1 });
    }
  }
  ordered.sort((a, b) => a.at - b.at || a.ord - b.ord);
  return ordered.map(({ at, gain }) => ({ atTicks: at, gain }));
}

// ---------------------------------------------------------------------------
// Loudness metering (peak / RMS / K-weighted momentary)
// ---------------------------------------------------------------------------

export interface LoudnessReport {
  peakDbFS: number;
  rmsDbFS: number;
  /** K-weighted momentary loudness in LUFS (full-buffer window). */
  momentaryLufs: number;
}

/**
 * BS.1770-style K-weighting: +4 dB high shelf at 1680 Hz followed by a
 * 60 Hz second-order high-pass. Deterministic biquad cascade.
 */
export function kWeight(samples: Float32Array, sampleRate: number): Float32Array {
  const shelf = highShelfK(sampleRate);
  const hp = highPassK(sampleRate);
  return applyBiquads(applyBiquads(samples, [shelf]), [hp]);
}

function highShelfK(sampleRate: number): BiquadSection {
  // +4 dB shelf, f0 = 1680 Hz (BS.1770 pre-filter coefficients).
  const f0 = 1680;
  const gainDb = 4;
  const a = 10 ** (gainDb / 40);
  const w0 = (2 * Math.PI * f0) / Math.max(1, sampleRate);
  const alpha = Math.sin(w0) / 2 / Math.sqrt(a);
  const cosW = Math.cos(w0);
  const b0 = a * (a + 1 + (a - 1) * cosW + 2 * Math.sqrt(a) * alpha);
  const b1 = -2 * a * (a - 1 + (a + 1) * cosW);
  const b2 = a * (a + 1 + (a - 1) * cosW - 2 * Math.sqrt(a) * alpha);
  const a0 = a + 1 - (a - 1) * cosW + 2 * Math.sqrt(a) * alpha;
  const a1 = 2 * (a - 1 - (a + 1) * cosW);
  const a2 = a + 1 - (a - 1) * cosW - 2 * Math.sqrt(a) * alpha;
  return { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 };
}

function highPassK(sampleRate: number): BiquadSection {
  const f0 = 60;
  const w0 = (2 * Math.PI * f0) / Math.max(1, sampleRate);
  const q = 0.7071;
  const alpha = Math.sin(w0) / (2 * q);
  const cosW = Math.cos(w0);
  const b0 = (1 + cosW) / 2;
  const b1 = -(1 + cosW);
  const b2 = (1 + cosW) / 2;
  const a0 = 1 + alpha;
  const a1 = -2 * cosW;
  const a2 = 1 - alpha;
  return { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 };
}

/**
 * Loudness of a mono block: true peak, RMS, and K-weighted momentary
 * LUFS over the whole buffer (documented window: full input, not the
 * 400 ms sliding window — meter blocks are ~2 s, export measures whole).
 * Silence reports -Infinity peak/RMS and -Infinity LUFS (never NaN).
 */
export function measureLoudness(samples: Float32Array, sampleRate: number): LoudnessReport {
  let peak = 0;
  let sumSq = 0;
  for (let i = 0; i < samples.length; i++) {
    const v = Math.abs(samples[i]);
    if (v > peak) peak = v;
    sumSq += samples[i] * samples[i];
  }
  const peakDbFS = linearToDb(peak);
  const rmsDbFS = samples.length === 0 ? -Infinity : linearToDb(Math.sqrt(sumSq / samples.length));
  const weighted = kWeight(samples, sampleRate);
  let wSumSq = 0;
  for (let i = 0; i < weighted.length; i++) wSumSq += weighted[i] * weighted[i];
  const meanSq = weighted.length === 0 ? 0 : wSumSq / weighted.length;
  const momentaryLufs = meanSq <= 0 ? -Infinity : -0.691 + 10 * Math.log10(meanSq);
  return { peakDbFS, rmsDbFS, momentaryLufs };
}

/** Ticks → seconds (scheduling helper; exact integer math upstream). */
export function ticksToSec(ticks: number): number {
  return ticks / TICKS_PER_SECOND;
}

// ---------------------------------------------------------------------------
// Envelope point ops (same-time replaces, sorted, deterministic)
// ---------------------------------------------------------------------------

function assertEnvelopePoint(time: number, gain: number, durationTicks: number): void {
  if (!Number.isInteger(time) || time < 0 || time > Math.max(0, durationTicks)) {
    throw new EditorValidationError("INVALID_VOLUME", "envelope time must be 0..duration");
  }
  if (!Number.isFinite(gain) || gain < 0 || gain > 2) {
    throw new EditorValidationError("INVALID_VOLUME", "envelope gain must be 0..2");
  }
}

/** Insert or replace the point at `time` (clamped to the clip span). */
export function upsertGainPoint(
  points: readonly GainPoint[] | undefined,
  time: number,
  gain: number,
  durationTicks: number,
): GainPoint[] {
  const t = Math.min(Math.max(0, Math.round(time)), Math.max(0, Math.round(durationTicks)));
  assertEnvelopePoint(t, gain, durationTicks);
  const rest = [...(points ?? [])].filter((p) => Math.round(p.time) !== t);
  return [...rest, { time: t, gain }].sort((a, b) => a.time - b.time);
}

/** Remove the point at `time` (throws when absent). */
export function removeGainPoint(
  points: readonly GainPoint[] | undefined,
  time: number,
): GainPoint[] {
  const t = Math.round(time);
  const list = [...(points ?? [])];
  if (!list.some((p) => Math.round(p.time) === t)) {
    throw new EditorValidationError("INVALID_VOLUME", `envelope point not found at ${t}`);
  }
  return list.filter((p) => Math.round(p.time) !== t);
}

// ---------------------------------------------------------------------------
// Gate knots from decoded PCM (shared by live + offline scheduling)
// ---------------------------------------------------------------------------

/**
 * Gate gain series for a clip window from decoded PCM (linear source
 * mapping; time-mapped clips approximate — documented v1 limit). Runs the
 * same follower as the offline gate over the audible source slice,
 * decimates to ≤ `maxKnots`, and maps source seconds back to clip-relative
 * ticks covering `[fromRelTicks, durationTicks]`.
 */
export function gateKnotsFromPcm(
  channel: Float32Array,
  sampleRate: number,
  sourceInTicks: number,
  speedRatio: number,
  durationTicks: number,
  fromRelTicks: number,
  gate: { thresholdDb: number; attackMs?: number; releaseMs?: number },
  maxKnots = 48,
): Array<{ relTicks: number; gain: number }> {
  const rate = Math.max(1, sampleRate);
  const ratio = speedRatio > 0 ? speedRatio : 1;
  const duration = Math.max(0, Math.round(durationTicks));
  const from = Math.min(Math.max(0, Math.round(fromRelTicks)), duration);
  const srcStartSec = (sourceInTicks + from * ratio) / TICKS_PER_SECOND;
  const startSample = Math.max(0, Math.floor(srcStartSec * rate));
  const spanSamples = Math.max(1, Math.floor(((duration - from) * ratio * rate) / TICKS_PER_SECOND));
  const endSample = Math.min(channel.length, startSample + spanSamples);
  if (endSample <= startSample) return [{ relTicks: from, gain: 1 }];
  const slice = channel.subarray(startSample, endSample);
  const gated = applyNoiseGate(slice, rate, gate);
  const knots: Array<{ relTicks: number; gain: number }> = [];
  const count = Math.max(2, Math.min(maxKnots, 8 + Math.floor(slice.length / rate)));
  for (let k = 0; k < count; k++) {
    const idx = Math.min(slice.length - 1, Math.floor((k / (count - 1)) * (slice.length - 1)));
    const src = slice[idx];
    const out = gated[idx];
    const gain = Math.abs(src) < 1e-9 ? (Math.abs(out) < 1e-9 ? 1 : 0) : Math.min(1, Math.abs(out / src));
    const relTicks = Math.min(
      duration,
      Math.max(from, Math.round(from + (((startSample + idx) / rate - srcStartSec) * TICKS_PER_SECOND) / ratio)),
    );
    knots.push({ relTicks, gain });
  }
  const merged: Array<{ relTicks: number; gain: number }> = [];
  for (const knot of knots) {
    const prev = merged[merged.length - 1];
    if (prev && prev.relTicks === knot.relTicks) {
      if (knot.gain < prev.gain) prev.gain = knot.gain;
    } else {
      merged.push({ ...knot });
    }
  }
  return merged;
}

// ---------------------------------------------------------------------------
// Shared automation emitter shape (live + offline call the same shapes)
// ---------------------------------------------------------------------------

/**
 * Emit a gain-knot series: `setValueAtTime` for the first knot and for
 * holds (value unchanged), `linearRamp` otherwise. With fade-only knots
 * this reproduces the legacy call sequences exactly.
 */
export function emitGainKnots(
  gain: {
    setValueAtTime(value: number, time: number): void;
    linearRampToValueAtTime(value: number, time: number): void;
  },
  knots: ReadonlyArray<{ atSec: number; gain: number }>,
): void {
  knots.forEach((knot, i) => {
    if (i === 0 || knot.gain === knots[i - 1].gain) {
      gain.setValueAtTime(knot.gain, knot.atSec);
    } else {
      gain.linearRampToValueAtTime(knot.gain, knot.atSec);
    }
  });
}

/** Sample a knot series at `rel` (linear interp, ends hold, empty = 1). */
export function sampleKnotGain(
  knots: ReadonlyArray<{ relTicks: number; gain: number }>,
  rel: number,
): number {
  if (knots.length === 0) return 1;
  const sorted = [...knots].sort((a, b) => a.relTicks - b.relTicks);
  if (rel <= sorted[0].relTicks) return sorted[0].gain;
  const last = sorted[sorted.length - 1];
  if (rel >= last.relTicks) return last.gain;
  for (let i = 0; i < sorted.length - 1; i++) {
    const a = sorted[i];
    const b = sorted[i + 1];
    if (rel >= a.relTicks && rel <= b.relTicks) {
      const span = b.relTicks - a.relTicks;
      const t = span <= 0 ? 0 : (rel - a.relTicks) / span;
      return a.gain + (b.gain - a.gain) * t;
    }
  }
  return last.gain;
}

/** Multiply two knot series over their union of times (sorted, deduped). */
export function mergeKnotGains(
  base: ReadonlyArray<{ relTicks: number; gain: number }>,
  extra: ReadonlyArray<{ relTicks: number; gain: number }>,
): Array<{ relTicks: number; gain: number }> {
  const times = new Set<number>();
  for (const k of base) times.add(Math.round(k.relTicks));
  for (const k of extra) times.add(Math.round(k.relTicks));
  return [...times]
    .sort((a, b) => a - b)
    .map((relTicks) => ({ relTicks, gain: sampleKnotGain(base, relTicks) * sampleKnotGain(extra, relTicks) }));
}
