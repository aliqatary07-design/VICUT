import { describe, expect, it } from "vitest";
import {
  applyBiquads,
  applyCompressor,
  applyGainDb,
  applyNoiseGate,
  clipGainAt,
  dbToLinear,
  duckingKnots,
  effectiveRate,
  emitGainKnots,
  eq3Sections,
  evaluateEnvelope,
  fadeGainAt,
  gainKnots,
  gateKnotsFromPcm,
  highShelfCoeffs,
  linearToDb,
  lowShelfCoeffs,
  measureLoudness,
  mergeKnotGains,
  normalizationGainDb,
  peakingCoeffs,
  peakDb,
  pitchRate,
  removeGainPoint,
  sampleKnotGain,
  staticCurveGainDb,
  upsertGainPoint,
  varispeed,
} from "../audiodsp.ts";
import { EditorValidationError } from "../types.ts";

function sine(frames: number, freqHz: number, sampleRate: number, peak = 0.5): Float32Array {
  const out = new Float32Array(frames);
  for (let i = 0; i < frames; i++) {
    out[i] = peak * Math.sin((2 * Math.PI * freqHz * i) / sampleRate);
  }
  return out;
}

describe("dsp/fades", () => {
  it("ramps linearly and clamps to the window", () => {
    // 1s clip, 0.2s fades.
    expect(fadeGainAt(24000, 24000, 120000, 0)).toBe(0);
    expect(fadeGainAt(24000, 24000, 120000, 12000)).toBeCloseTo(0.5, 9);
    expect(fadeGainAt(24000, 24000, 120000, 24000)).toBe(1);
    expect(fadeGainAt(24000, 24000, 120000, 60000)).toBe(1);
    expect(fadeGainAt(24000, 24000, 120000, 96000)).toBe(1);
    expect(fadeGainAt(24000, 24000, 120000, 108000)).toBeCloseTo(0.5, 9);
    expect(fadeGainAt(24000, 24000, 120000, 120000)).toBe(0);
    expect(fadeGainAt(0, 0, 120000, 60000)).toBe(1);
    // Crossed fades (in + out > duration) meet in the middle.
    expect(fadeGainAt(100000, 100000, 120000, 60000)).toBeCloseTo(0.6, 9);
  });

  it("composes volume × fades × envelope × norm", () => {
    const base = { volume: 0.8, fadeInTicks: 0, fadeOutTicks: 0, durationTicks: 120000 };
    expect(clipGainAt(base, 60000)).toBeCloseTo(0.8, 9);
    expect(clipGainAt({ ...base, normGainDb: 6 }, 60000)).toBeCloseTo(0.8 * dbToLinear(6), 9);
    expect(
      clipGainAt({ ...base, envelope: [{ time: 0, gain: 0 }, { time: 120000, gain: 1 }] }, 60000),
    ).toBeCloseTo(0.4, 9);
  });

  it("builds knot series covering resume points", () => {
    const knots = gainKnots({ volume: 0.8, fadeInTicks: 24000, fadeOutTicks: 24000, durationTicks: 120000 });
    expect(knots.map((k) => k.relTicks)).toEqual([0, 24000, 96000, 120000]);
    expect(knots.map((k) => k.gain)).toEqual([0, 0.8, 0.8, 0]);
    // Mid-fade resume inserts the sampled boundary.
    const resumed = gainKnots(
      { volume: 0.8, fadeInTicks: 24000, fadeOutTicks: 24000, durationTicks: 120000 },
      12000,
    );
    expect(resumed[0]).toEqual({ relTicks: 12000, gain: 0.4 });
    // Envelope corners join the series.
    const env = gainKnots(
      { volume: 1, fadeInTicks: 0, fadeOutTicks: 0, durationTicks: 120000, envelope: [{ time: 60000, gain: 0.25 }] },
    );
    expect(env.map((k) => k.relTicks)).toEqual([0, 60000, 120000]);
    expect(env[1].gain).toBeCloseTo(0.25, 9);
  });
});

describe("dsp/envelope-points", () => {
  it("upserts with same-time replace + sort, removes by time", () => {
    let points = upsertGainPoint(undefined, 60000, 0.5, 120000);
    expect(points).toEqual([{ time: 60000, gain: 0.5 }]);
    points = upsertGainPoint(points, 0, 1, 120000);
    points = upsertGainPoint(points, 60000, 0.25, 120000);
    expect(points).toEqual([
      { time: 0, gain: 1 },
      { time: 60000, gain: 0.25 },
    ]);
    expect(evaluateEnvelope(points, 30000)).toBeCloseTo(0.625, 9);
    expect(evaluateEnvelope(points, -100)).toBe(1);
    expect(evaluateEnvelope(points, 999999)).toBe(0.25);
    expect(evaluateEnvelope(undefined, 500)).toBe(1);
    const pruned = removeGainPoint(points, 0);
    expect(pruned).toEqual([{ time: 60000, gain: 0.25 }]);
    expect(() => removeGainPoint(pruned, 5)).toThrow(EditorValidationError);
    expect(() => upsertGainPoint(points, 0, 9, 120000)).toThrow(EditorValidationError);
  });
});

describe("dsp/eq", () => {
  it("is bit-transparent with flat bands", () => {
    const px = sine(256, 440, 48000);
    expect([...applyBiquads(px, [])]).toEqual([...px]);
    expect([...applyBiquads(px, eq3Sections(48000, { lowDb: 0, midDb: 0, highDb: 0 }))]).toEqual([...px]);
  });

  it("boosts lows with a low shelf and cuts highs", () => {
    const sr = 48000;
    // DC-ish content: +6 dB low shelf ≈ ×2.
    const dc = new Float32Array(4096).fill(0.25);
    const boosted = applyBiquads(dc, eq3Sections(sr, { lowDb: 6, midDb: 0, highDb: 0 }));
    const tail = [...boosted.slice(-512)].reduce((a, v) => a + v, 0) / 512;
    expect(tail).toBeCloseTo(0.5, 2);
    // +6 dB high shelf on a 10 kHz tone ≈ ×2 once settled.
    const hiss = sine(8192, 10000, sr, 0.25);
    const bright = applyBiquads(hiss, eq3Sections(sr, { lowDb: 0, midDb: 0, highDb: 6 }));
    const peak = Math.max(...[...bright.slice(-1024)].map(Math.abs));
    expect(peak).toBeCloseTo(0.5, 1);
    // Coefficients stay finite.
    for (const section of [lowShelfCoeffs(sr, 200, -3), peakingCoeffs(sr, 1000, 3, 1), highShelfCoeffs(sr, 4000, 3)]) {
      for (const v of [section.b0, section.b1, section.b2, section.a1, section.a2]) {
        expect(Number.isFinite(v)).toBe(true);
      }
    }
  });
});

describe("dsp/compressor", () => {
  it("holds silence and follows the static curve at steady state", () => {
    const sr = 48000;
    expect([...applyCompressor(new Float32Array(64), sr, { thresholdDb: -24, ratio: 4, attackMs: 1, releaseMs: 50 })]).toEqual(
      new Array(64).fill(0),
    );
    expect(staticCurveGainDb(-30, { thresholdDb: -24, ratio: 4, attackMs: 1, releaseMs: 50 })).toBe(0);
    expect(staticCurveGainDb(-12, { thresholdDb: -24, ratio: 4, attackMs: 1, releaseMs: 50 })).toBeCloseTo(9, 9);
    // Steady tone at −6 dBFS, threshold −24, ratio 4 → ~13.5 dB reduction
    // once the detector parks on the peaks (fast attack, slow release).
    const tone = sine(sr, 440, sr, dbToLinear(-6));
    const out = applyCompressor(tone, sr, { thresholdDb: -24, ratio: 4, attackMs: 0.1, releaseMs: 500 });
    const tailPeak = Math.max(...[...out.slice(-sr / 10)].map(Math.abs));
    expect(linearToDb(tailPeak)).toBeCloseTo(-6 - 13.5, 0.3);
    // Makeup restores level.
    const made = applyCompressor(tone, sr, { thresholdDb: -24, ratio: 4, attackMs: 0.1, releaseMs: 500, makeupDb: 13.5 });
    expect(linearToDb(Math.max(...[...made.slice(-sr / 10)].map(Math.abs)))).toBeCloseTo(-6, 0.3);
  });
});

describe("dsp/normalize-pitch", () => {
  it("measures peaks and offsets to target", () => {
    expect(peakDb(new Float32Array([0, -0.5, 0.25]))).toBeCloseTo(linearToDb(0.5), 9);
    expect(peakDb(new Float32Array(8))).toBe(-Infinity);
    expect(normalizationGainDb(new Float32Array(8), -1)).toBeNull();
    expect(normalizationGainDb(new Float32Array([0.5]), -1)).toBeCloseTo(-1 - linearToDb(0.5), 9);
    const normed = applyGainDb(new Float32Array([0.25, -0.5]), 6);
    expect(normed[0]).toBeCloseTo(0.25 * dbToLinear(6), 6);
    expect(normed[1]).toBeCloseTo(-0.5 * dbToLinear(6), 6);
  });

  it("varispeeds pitch with tempo following", () => {
    expect(pitchRate(0)).toBe(1);
    expect(pitchRate(12)).toBeCloseTo(2, 9);
    expect(pitchRate(-12)).toBeCloseTo(0.5, 9);
    expect(effectiveRate(1.5, 12)).toBeCloseTo(3, 9);
    const px = new Float32Array([0, 1, 2, 3, 4, 5, 6, 7]);
    expect([...varispeed(px, 0)]).toEqual([...px]);
    expect(varispeed(px, 12)).toHaveLength(4);
    expect(varispeed(px, -12)).toHaveLength(16);
  });
});

describe("dsp/gate", () => {
  it("passes loud signals and silences the floor", () => {
    const sr = 48000;
    const loud = sine(sr, 440, sr, 0.5);
    const open = applyNoiseGate(loud, sr, { thresholdDb: -40 });
    const tailRatio = [...open.slice(-1000)].reduce((a, v, i) => a + Math.abs(v - loud.slice(-1000)[i]), 0) / 1000;
    expect(tailRatio).toBeLessThan(1e-3);
    // Quiet bed under the threshold collapses (after release settles).
    const bed = sine(sr * 2, 440, sr, 0.001);
    const shut = applyNoiseGate(bed, sr, { thresholdDb: -40, releaseMs: 10 });
    expect(Math.max(...[...shut.slice(-sr)].map(Math.abs))).toBeLessThan(1e-4);
  });

  it("derives timeline knots from decoded PCM", () => {
    const sr = 48000;
    // 2s buffer: loud first second, near-silent second.
    const channel = new Float32Array(sr * 2);
    channel.set(sine(sr, 440, sr, 0.5), 0);
    channel.set(sine(sr, 440, sr, 0.0005), sr);
    const knots = gateKnotsFromPcm(channel, sr, 0, 1, 240000, 0, { thresholdDb: -40 });
    expect(knots.length).toBeGreaterThanOrEqual(2);
    expect(knots[0].relTicks).toBe(0);
    expect(knots[knots.length - 1].gain).toBeLessThan(0.05);
    expect(knots[0].gain).toBeGreaterThan(0.9);
  });
});

describe("dsp/ducking", () => {
  it("opens, holds, and releases around dialogue", () => {
    // 10s music, 2s dialogue at [4s, 6s), depth 12 dB, instant ramps.
    const knots = duckingKnots(0, 1_200_000, [{ start: 480000, end: 720000 }], {
      depthDb: 12,
      attackTicks: 0,
      releaseTicks: 0,
    });
    const duck12 = dbToLinear(-12);
    // Instant edges pin hold + duck at the same tick (schedulers emit an
    // instant step, never a long false ramp).
    expect(knots.map((k) => k.atTicks)).toEqual([0, 480000, 480000, 720000, 720000, 1_200_000]);
    expect(knots.map((k) => k.gain)).toEqual([1, 1, duck12, duck12, 1, 1]);
    // Attack/release ramps slope across the edges (knots land exactly on
    // the window corners; the ramps between them are linear by definition).
    const soft = duckingKnots(0, 1_200_000, [{ start: 480000, end: 720000 }], {
      depthDb: 6,
      attackTicks: 120000,
      releaseTicks: 120000,
    });
    expect(soft.map((k) => k.atTicks)).toEqual([0, 360000, 480000, 720000, 840000, 1_200_000]);
    const duck = dbToLinear(-6);
    expect(soft.map((k) => k.gain)).toEqual([1, 1, duck, duck, 1, 1]);
    // The midpoint of a linear attack ramp is the average of its ends.
    expect((soft[1].gain + soft[2].gain) / 2).toBeCloseTo((1 + duck) / 2, 9);
  });

  it("merges overlaps by minimum and clips to the window", () => {
    const knots = duckingKnots(0, 600000, [
      { start: 120000, end: 360000 },
      { start: 240000, end: 480000 },
    ], { depthDb: 6, attackTicks: 0, releaseTicks: 0 });
    expect(knots.map((k) => k.atTicks)).toEqual([0, 120000, 120000, 240000, 240000, 360000, 360000, 480000, 480000, 600000]);
    // Union holds the duck across the merged span (240000 sits inside both).
    const duck = dbToLinear(-6);
    expect(knots.map((k) => k.gain)).toEqual([1, 1, duck, duck, duck, duck, duck, duck, 1, 1]);
    // Outside dialogue is untouched; depth 0 is flat.
    expect(knots[0].gain).toBe(1);
    expect(knots[knots.length - 1].gain).toBe(1);
    const flat = duckingKnots(0, 600000, [{ start: 120000, end: 360000 }], {
      depthDb: 0, attackTicks: 0, releaseTicks: 0,
    });
    expect(flat.every((k) => k.gain === 1)).toBe(true);
  });
});

describe("dsp/loudness", () => {
  it("reads peak/RMS off a sine and silence sanely", () => {
    const sr = 48000;
    const tone = sine(sr, 1000, sr, 0.5);
    const report = measureLoudness(tone, sr);
    expect(report.peakDbFS).toBeCloseTo(linearToDb(0.5), 1);
    // Sine RMS is peak/√2.
    expect(report.rmsDbFS).toBeCloseTo(linearToDb(0.5 / Math.SQRT2), 1);
    expect(Number.isFinite(report.momentaryLufs)).toBe(true);
    const silent = measureLoudness(new Float32Array(1024), sr);
    expect(silent.peakDbFS).toBe(-Infinity);
    expect(silent.rmsDbFS).toBe(-Infinity);
    expect(silent.momentaryLufs).toBe(-Infinity);
    expect(measureLoudness(new Float32Array(0), sr).rmsDbFS).toBe(-Infinity);
  });
});

describe("dsp/knot-utils", () => {
  it("emits sets for holds and ramps for moves", () => {
    const calls: Array<{ method: string; args: number[] }> = [];
    const gain = {
      setValueAtTime: (v: number, t: number): void => {
        calls.push({ method: "set", args: [v, t] });
      },
      linearRampToValueAtTime: (v: number, t: number): void => {
        calls.push({ method: "ramp", args: [v, t] });
      },
    };
    emitGainKnots(gain, [
      { atSec: 0, gain: 0 },
      { atSec: 0.2, gain: 0.8 },
      { atSec: 1.8, gain: 0.8 },
      { atSec: 2, gain: 0 },
    ]);
    expect(calls).toEqual([
      { method: "set", args: [0, 0] },
      { method: "ramp", args: [0.8, 0.2] },
      { method: "set", args: [0.8, 1.8] },
      { method: "ramp", args: [0, 2] },
    ]);
    expect(sampleKnotGain([], 999)).toBe(1);
    expect(sampleKnotGain([{ relTicks: 10, gain: 0.5 }], 0)).toBe(0.5);
    expect(sampleKnotGain([{ relTicks: 0, gain: 0 }, { relTicks: 100, gain: 1 }], 25)).toBeCloseTo(0.25, 9);
    expect(
      mergeKnotGains(
        [{ relTicks: 0, gain: 1 }],
        [{ relTicks: 0, gain: 0.5 }],
      ),
    ).toEqual([{ relTicks: 0, gain: 0.5 }]);
  });
});
