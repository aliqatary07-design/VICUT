import { describe, expect, it } from "vitest";
import {
  addClip,
  applyEasing,
  buildRenderPlan,
  COMMON_RATES,
  composeFrame,
  containFractions,
  createClip,
  createExportQueue,
  createProject,
  cubicBezierEasing,
  EASINGS,
  enqueueMp4Export,
  evaluateRemap,
  evaluateSpeedAt,
  integrateSpeed,
  layerTransformCss,
  planAudioPieces,
  renderPlanToEDL,
  resolveClipCrop,
  resolveClipFlip,
  resolveClipMotion,
  resolveRenderFrame,
  reversedSliceCopy,
  sampleCurve,
  scheduleAudioPieces,
  sourceOffsetFor,
  sourceTimeForPlayhead,
  splitClip,
  upsertKeyframe,
  upsertRemapKey,
  upsertSpeedKey,
  validateMp4Export,
  type Clip,
  type MediaTicks,
} from "../index.ts";
import { createEditorStore } from "../store.ts";
import { addTrack, rippleTrimStart, rollEdit, slipClip, trimClipEnd, trimClipStart } from "../project.ts";
import { moveRemapKeyTime, moveSpeedKeyTime, removeRemapKey, removeSpeedKey } from "../timemap.ts";
import { clipKeyframeMarks, resolveClipMotion as resolveMotionDirect } from "../motion.ts";

function videoClip(overrides: Partial<Clip> = {}): Clip {
  return {
    id: "c1",
    trackId: "t-main",
    name: "clip",
    start: 100_000,
    duration: 120_000,
    sourceIn: 5_000,
    speed: 1,
    volume: 1,
    ...overrides,
  };
}

describe("motion/easings", () => {
  it("shapes cubic, smooth, and linear curves", () => {
    expect(applyEasing(0.5, "easeInCubic")).toBeCloseTo(0.125, 9);
    expect(applyEasing(0.5, "easeOutCubic")).toBeCloseTo(0.875, 9);
    expect(applyEasing(0.5, "easeInOutCubic")).toBeCloseTo(0.5, 9);
    expect(applyEasing(0.25, "smooth")).toBeCloseTo(0.15625, 9);
    expect(applyEasing(0, "easeInCubic")).toBe(0);
    expect(applyEasing(1, "easeOutCubic")).toBe(1);
    expect(EASINGS).toContain("bezier");
    expect(EASINGS).toContain("smooth");
  });

  it("solves cubic-bezier like CSS (ease ≈ 0.802 at 0.5)", () => {
    const ease = { x1: 0.25, y1: 0.1, x2: 0.25, y2: 1 };
    expect(cubicBezierEasing(0.5, ease)).toBeCloseTo(0.802, 2);
    expect(cubicBezierEasing(0, ease)).toBe(0);
    expect(cubicBezierEasing(1, ease)).toBe(1);
    // Identity handles are linear (deterministic fast path).
    const id = { x1: 0, y1: 0, x2: 1, y2: 1 };
    expect(cubicBezierEasing(0.37, id)).toBeCloseTo(0.37, 9);
    expect(applyEasing(0.3, "bezier", ease)).toBe(cubicBezierEasing(0.3, ease));
    // Monotonicity across the range (bisection fallback keeps it sane).
    let prev = -1;
    for (let i = 0; i <= 20; i++) {
      const v = cubicBezierEasing(i / 20, ease);
      expect(v).toBeGreaterThanOrEqual(prev - 1e-9);
      prev = v;
    }
  });

  it("requires handles for bezier and rejects them elsewhere", () => {
    const clip = videoClip();
    expect(() => upsertKeyframe(clip, "x", 0, 5, "bezier")).toThrow(/handles/);
    expect(() =>
      upsertKeyframe(clip, "x", 0, 5, "linear", undefined, { x1: 0, y1: 0, x2: 1, y2: 1 }),
    ).toThrow(/only valid with bezier/);
    expect(() =>
      upsertKeyframe(clip, "x", 0, 5, "bezier", undefined, { x1: 2, y1: 0, x2: 0, y2: 0 }),
    ).toThrow(/x1\/x2/);
    const keyed = upsertKeyframe(clip, "x", 0, 5, "bezier", "k1", { x1: 0.25, y1: 0.1, x2: 0.25, y2: 1 });
    expect(keyed.keyframes?.["x"]?.[0].handles).toEqual({ x1: 0.25, y1: 0.1, x2: 0.25, y2: 1 });
  });
});

describe("motion/static resolution", () => {
  it("reads static transform with zero keyframes", () => {
    const clip = videoClip({
      transform: { x: 30, y: -12, scale: 2, rotation: 45, anchorX: 0.25, opacity: 0.5,
        cropLeft: 0.1, flipH: true },
    });
    const m = resolveClipMotion(clip, 100_000);
    expect(m).toMatchObject({
      x: 30, y: -12, scale: 2, scaleX: 2, scaleY: 2,
      rotation: 45, anchorX: 0.25, anchorY: 0.5, opacity: 0.5,
    });
    expect(resolveClipCrop(clip)).toMatchObject({ left: 0.1, top: 0, right: 0, bottom: 0 });
    expect(resolveClipFlip(clip)).toEqual({ flipH: true, flipV: false });
  });

  it("composes uniform scale with per-axis scale", () => {
    const clip = videoClip({ transform: { scale: 2, scaleX: 0.5, scaleY: 3 } });
    const m = resolveClipMotion(clip, 0);
    expect(m.scale).toBe(2);
    expect(m.scaleX).toBeCloseTo(1, 9);
    expect(m.scaleY).toBeCloseTo(6, 9);
  });

  it("lets keys override the static base per prop", () => {
    let clip = videoClip({ transform: { x: 30, opacity: 0.5 } });
    clip = upsertKeyframe(clip, "x", 0, 100);
    clip = upsertKeyframe(clip, "x", 120_000, 200);
    const m = resolveClipMotion(clip, 100_000);
    expect(m.x).toBe(100);
    expect(m.opacity).toBe(0.5);
    expect(resolveMotionDirect(clip, 160_000).x).toBeCloseTo(150, 6);
  });

  it("builds the exact CSS transform + origin", () => {
    const css = layerTransformCss({
      x: 10, y: -5, scaleX: 2, scaleY: 0.5, scale: 2,
      rotation: 30, anchorX: 0.25, anchorY: 0.75, opacity: 1,
    });
    expect(css.transform).toBe("translate(10px, -5px) rotate(30deg) scale(2, 0.5)");
    expect(css.transformOrigin).toBe("25% 75%");
  });

  it("computes contain fractions like fitContain", () => {
    expect(containFractions(1920, 1080, 1920, 1080)).toEqual({ left: 0, top: 0, w: 1, h: 1 });
    const pillar = containFractions(1920, 1080, 1080, 1920);
    expect(pillar?.w).toBeCloseTo(1, 9);
    expect(pillar?.h).toBeCloseTo(607.5 / 1920, 9);
    expect(pillar?.left).toBeCloseTo(0, 9);
    expect(containFractions(0, 100, 100, 100)).toBeNull();
    expect(containFractions(NaN, 100, 100, 100)).toBeNull();
  });

  it("samples curves for the curve UI", () => {
    const clip = videoClip();
    const keyed = upsertKeyframe(upsertKeyframe(clip, "opacity", 0, 0), "opacity", 120_000, 1);
    const curve = sampleCurve(keyed.keyframes!["opacity"]!, 1, 120_000, 4);
    expect(curve).toHaveLength(5);
    expect(curve[0]).toBe(0);
    expect(curve[4]).toBe(1);
    expect(curve[2]).toBeCloseTo(0.5, 9);
  });
});

describe("motion/leading-trim key rebasing", () => {
  function keyedProject() {
    let p = createProject({ name: "Trim", width: 640, height: 360 });
    const mainId = p.tracks.main.id;
    let clip = createClip({ trackId: mainId, name: "a", start: 0, duration: 120_000 });
    clip = upsertKeyframe(upsertKeyframe(clip, "x", 0, 0), "x", 120_000, 100);
    clip = upsertSpeedKey(clip, 60_000, 2);
    clip = upsertRemapKey(clip, 30_000, 10_000);
    p = addClip(p, clip);
    return { p, mainId, clipId: clip.id };
  }

  it("shifts keys with the cut head on leading trims", () => {
    const { p, mainId, clipId } = keyedProject();
    const next = trimClipStart(p, mainId, clipId, 30_000);
    const clip = next.tracks.main.clips[0];
    expect(clip.start).toBe(30_000);
    // Keys fired at absolute 0/120000 before; the head key is gone, the tail
    // key now fires at the same absolute time (rel 90000).
    expect(clip.keyframes?.["x"]?.map((k) => k.time)).toEqual([90_000]);
    expect(clip.keyframes?.["x"]?.[0].value).toBe(100);
    // Speed/remap keys ride along with the same convention.
    expect((clip.timeMap?.speedKeys ?? []).map((k) => k.time)).toEqual([30_000]);
    expect((clip.timeMap?.remapKeys ?? []).map((k) => k.time)).toEqual([0]);
  });

  it("prunes keys past the tail on trailing trims", () => {
    const { p, mainId, clipId } = keyedProject();
    const next = trimClipEnd(p, mainId, clipId, 60_000);
    const clip = next.tracks.main.clips[0];
    expect(clip.keyframes?.["x"]?.map((k) => k.time)).toEqual([0]);
    expect(clip.timeMap?.speedKeys?.map((k) => k.time)).toEqual([60_000]);
    expect(clip.timeMap?.remapKeys?.map((k) => k.time)).toEqual([30_000]);
  });

  it("splits keys with the media", () => {
    const { p, mainId, clipId } = keyedProject();
    const { project: next, firstId, secondId } = splitClip(p, mainId, clipId, 60_000);
    const first = next.tracks.main.clips.find((c) => c.id === firstId)!;
    const second = next.tracks.main.clips.find((c) => c.id === secondId)!;
    expect(first.keyframes?.["x"]?.map((k) => k.time)).toEqual([0]);
    expect(second.keyframes?.["x"]?.map((k) => k.time)).toEqual([60_000]);
    expect(second.timeMap?.speedKeys?.map((k) => k.time)).toEqual([0]);
    expect(second.timeMap?.remapKeys).toBeUndefined();
    expect(first.timeMap?.remapKeys?.map((k) => k.time)).toEqual([30_000]);
  });

  it("rolls, ripples, and slips consistently", () => {
    let p = createProject({ name: "Roll", width: 640, height: 360 });
    const mainId = p.tracks.main.id;
    let a = createClip({ trackId: mainId, name: "a", start: 0, duration: 60_000 });
    a = upsertKeyframe(a, "x", 50_000, 7);
    let b = createClip({ trackId: mainId, name: "b", start: 60_000, duration: 60_000 });
    b = upsertKeyframe(b, "x", 10_000, 3);
    p = addClip(p, a);
    p = addClip(p, b);
    const rolled = rollEdit(p, mainId, a.id, 70_000);
    const ra = rolled.tracks.main.clips.find((c) => c.id === a.id)!;
    const rb = rolled.tracks.main.clips.find((c) => c.id === b.id)!;
    // Left is a trailing trim (key at 50000 survives under 70000).
    expect(ra.keyframes?.["x"]?.map((k) => k.time)).toEqual([50_000]);
    // Right is a leading trim of its own head (+10000): key shifts to 0.
    expect(rb.keyframes?.["x"]?.map((k) => k.time)).toEqual([0]);

    const slipped = slipClip(p, mainId, b.id, 5_000);
    const sb = slipped.tracks.main.clips.find((c) => c.id === b.id)!;
    expect(sb.keyframes?.["x"]?.map((k) => k.time)).toEqual([5_000]);

    const rippled = rippleTrimStart(p, mainId, b.id, 65_000);
    const rp = rippled.tracks.main.clips.find((c) => c.id === b.id)!;
    expect(rp.keyframes?.["x"]?.map((k) => k.time)).toEqual([5_000]);
  });

  it("moves speed/remap keys and removes them", () => {
    let clip = videoClip();
    clip = upsertSpeedKey(clip, 10_000, 2);
    const id = clip.timeMap!.speedKeys![0].id;
    clip = moveSpeedKeyTime(clip, id, 20_000);
    expect(clip.timeMap!.speedKeys![0].time).toBe(20_000);
    clip = removeSpeedKey(clip, id);
    expect(clip.timeMap!.speedKeys).toBeUndefined();
    clip = upsertRemapKey(clip, 10_000, 5_000);
    const rid = clip.timeMap!.remapKeys![0].id;
    clip = moveRemapKeyTime(clip, rid, 30_000);
    expect(clip.timeMap!.remapKeys![0].time).toBe(30_000);
    clip = removeRemapKey(clip, rid);
    expect(clip.timeMap!.remapKeys).toBeUndefined();
  });
});

describe("motion/time mapping", () => {
  const DUR = 120_000;
  function tmClip(timeMap: Clip["timeMap"]): Clip {
    return videoClip({ duration: DUR, timeMap });
  }

  it("freezes, reverses, and ramps source time", () => {
    // Freeze holds the offset (default 0 → sourceIn).
    expect(sourceTimeForPlayhead(tmClip({ freeze: true }), 100_000)).toBe(5_000);
    expect(sourceTimeForPlayhead(tmClip({ freeze: true, freezeOffset: 7_000 }), 199_999)).toBe(12_000);
    // Reverse mirrors: head shows the tail, tail shows sourceIn.
    expect(sourceTimeForPlayhead(tmClip({ reverse: true }), 100_000)).toBe(5_000 + 120_000);
    expect(sourceTimeForPlayhead(tmClip({ reverse: true }), 219_999)).toBe(5_000 + 1);
    // Linear ramp 1→3x consumes the trapezoid: t=60k → (1+2)/2*60k = 90k.
    const ramped = tmClip({
      speedKeys: [
        { id: "a", time: 0, speed: 1 },
        { id: "b", time: DUR, speed: 3 },
      ],
    });
    expect(sourceTimeForPlayhead(ramped, 100_000)).toBe(5_000);
    expect(sourceTimeForPlayhead(ramped, 160_000)).toBe(5_000 + 90_000);
    expect(sourceTimeForPlayhead(ramped, 219_999)).toBeLessThanOrEqual(5_000 + 240_000);
  });

  it("evaluates explicit remap keys and clamps ends", () => {
    const clip = tmClip({
      remapKeys: [
        { id: "a", time: 0, source: 10_000 },
        { id: "b", time: DUR, source: 10_000 },
      ],
    });
    // Held frame across the whole clip.
    expect(sourceTimeForPlayhead(clip, 100_000)).toBe(15_000);
    expect(sourceTimeForPlayhead(clip, 219_999)).toBe(15_000);
    // Backward slope plays in reverse.
    const back = tmClip({
      remapKeys: [
        { id: "a", time: 0, source: 100_000 },
        { id: "b", time: 100_000, source: 0 },
      ],
    });
    expect(sourceTimeForPlayhead(back, 100_000)).toBe(105_000);
    expect(sourceTimeForPlayhead(back, 150_000)).toBe(55_000);
  });

  it("applies freeze > remap > reverse precedence", () => {
    const clip = tmClip({
      freeze: true,
      freezeOffset: 1_000,
      reverse: true,
      remapKeys: [{ id: "a", time: 0, source: 50_000 }],
    });
    expect(sourceTimeForPlayhead(clip, 150_000)).toBe(6_000);
    const noFreeze = tmClip({
      reverse: true,
      remapKeys: [{ id: "a", time: 0, source: 50_000 }],
    });
    expect(sourceTimeForPlayhead(noFreeze, 150_000)).toBe(55_000);
  });

  it("integrates ramps exactly (trapezoid)", () => {
    const keys = [
      { id: "a", time: 0, speed: 1 },
      { id: "b", time: 1000, speed: 3 },
    ];
    expect(integrateSpeed({ speed: 1, duration: 1000, timeMap: { speedKeys: keys } }, 0, 1000)).toBeCloseTo(
      2000, 6,
    );
    expect(evaluateSpeedAt({ speed: 9, duration: 1000, timeMap: {} }, 500)).toBe(9);
    expect(evaluateRemap({ duration: 1000, timeMap: {} }, 400)).toBe(400);
    expect(sourceOffsetFor({ sourceIn: 0, speed: 1, duration: 1000 }, 250)).toBe(250);
  });
});

describe("motion/audio pieces", () => {
  function reversedChannels(n: number): Float32Array[] {
    const ch = new Float32Array(n);
    for (let i = 0; i < n; i++) ch[i] = i;
    return [ch];
  }

  it("reverses PCM slices purely", () => {
    const out = reversedSliceCopy(reversedChannels(5), 1, 3);
    expect([...out[0]]).toEqual([3, 2, 1]);
    expect(reversedSliceCopy(reversedChannels(5), 10, 4)[0]).toHaveLength(0);
  });

  it("plans forward, reversed, ramped, and remap pieces", () => {
    const plain = planAudioPieces({ sourceIn: 0, speed: 2, duration: 1000 });
    expect(plain).toHaveLength(1);
    expect(plain[0]).toMatchObject({ kind: "forward", rate: 2, reversed: false });

    const frozen = planAudioPieces({ sourceIn: 0, speed: 1, duration: 1000, timeMap: { freeze: true } });
    expect(frozen).toEqual([]);

    const reversed = planAudioPieces({ sourceIn: 0, speed: 1, duration: 1000, timeMap: { reverse: true } });
    expect(reversed).toHaveLength(1);
    expect(reversed[0]).toMatchObject({ kind: "reversed", reversed: true, sourceSpan: 1000 });

    const ramped = planAudioPieces({
      sourceIn: 0, speed: 1, duration: 1000,
      timeMap: { speedKeys: [{ id: "a", time: 0, speed: 1 }, { id: "b", time: 1000, speed: 3 }] },
    });
    expect(ramped).toHaveLength(1);
    expect(ramped[0]).toMatchObject({ kind: "ramped", rate: 1, endRate: 3 });

    const remapped = planAudioPieces({
      sourceIn: 0, speed: 1, duration: 1000,
      timeMap: {
        remapKeys: [
          { id: "a", time: 0, source: 0 },
          { id: "b", time: 500, source: 1000 },
          { id: "c", time: 800, source: 1000 },
          { id: "d", time: 1000, source: 0 },
        ],
      },
    });
    // Forward 2x, hold (silence gap), then backward.
    expect(remapped.map((p) => p.kind)).toEqual(["forward", "reversed"]);
    expect(remapped[0]).toMatchObject({ rate: 2, sourceSpan: 1000 });
    expect(remapped[1]).toMatchObject({ reversed: true, sourceSpan: 1000 });
  });

  it("schedules legacy-identical calls for plain clips", () => {
    const starts: number[][] = [];
    const rates: Array<{ v: number; t: number; ramp?: number }> = [];
    const ctx = {
      createBufferSource: () => ({
        playbackRate: {
          setValueAtTime: (v: number, t: number) => rates.push({ v, t }),
          linearRampToValueAtTime: (v: number) => rates.push({ v, t: -1, ramp: v }),
        },
        buffer: null as unknown,
        connect: () => {},
        start: (when: number, offset: number, duration: number) => {
          starts.push([when, offset, duration]);
        },
      }),
    };
    const buffer = {
      sampleRate: 48_000,
      numberOfChannels: 1,
      length: 480_000,
      duration: 10,
      getChannelData: (ch: number) => new Float32Array(480_000).fill(ch),
    };
    const res = scheduleAudioPieces(
      ctx,
      { sourceIn: 2_400, speed: 2, duration: 120_000 },
      buffer,
      {},
      { clipStartCtx: 10, fromRelTicks: 0, destination: {} },
    );
    expect(res.sources).toHaveLength(1);
    expect(res.skipped).toEqual([]);
    // Legacy engine call shape: when, sourceIn offset, timeline remainder.
    expect(starts).toEqual([[10, 0.02, 1]]);
    expect(rates).toEqual([{ v: 2, t: 10 }]);
  });

  it("schedules reversed slices and ramp automation", () => {
    const starts: number[][] = [];
    const rateCalls: string[] = [];
    const created: number[] = [];
    const ctx = {
      createBufferSource: () => ({
        playbackRate: {
          setValueAtTime: (v: number, t: number) => rateCalls.push(`set ${v}@${t}`),
          linearRampToValueAtTime: (v: number, t: number) => rateCalls.push(`ramp ${v}@${t}`),
        },
        buffer: null as unknown,
        connect: () => {},
        start: (when: number, offset: number, duration: number) => {
          starts.push([when, offset, duration]);
        },
      }),
      createBuffer: (channels: number, length: number, sampleRate: number) => {
        created.push(length);
        const chans: Float32Array[] = [];
        for (let c = 0; c < channels; c++) chans.push(new Float32Array(length));
        return {
          sampleRate,
          numberOfChannels: channels,
          length,
          duration: length / sampleRate,
          getChannelData: (ch: number) => chans[ch],
        };
      },
    };
    const buffer = {
      sampleRate: 48_000,
      numberOfChannels: 1,
      length: 480_000,
      duration: 10,
      getChannelData: () => {
        const ch = new Float32Array(480_000);
        for (let i = 0; i < ch.length; i++) ch[i] = i;
        return ch;
      },
    };
    // Reverse a 1s clip: one reversed piece over [0, 48000).
    const res = scheduleAudioPieces(
      ctx,
      { sourceIn: 0, speed: 1, duration: 120_000, timeMap: { reverse: true } },
      buffer,
      {},
      { clipStartCtx: 5, fromRelTicks: 0, destination: {} },
    );
    expect(res.sources).toHaveLength(1);
    expect(created).toEqual([48_000]);
    expect(starts).toEqual([[5, 0, 1]]);
    // Resume mid-piece advances into the reversed slice.
    starts.length = 0;
    const res2 = scheduleAudioPieces(
      ctx,
      { sourceIn: 0, speed: 1, duration: 120_000, timeMap: { reverse: true } },
      buffer,
      {},
      { clipStartCtx: 5, fromRelTicks: 60_000, destination: {} },
    );
    expect(res2.sources).toHaveLength(1);
    expect(starts[0][0]).toBe(5);
    expect(starts[0][1]).toBeCloseTo(0.5, 6);
    // Ramps automate playbackRate.
    scheduleAudioPieces(
      ctx,
      {
        sourceIn: 0, speed: 1, duration: 120_000,
        timeMap: { speedKeys: [{ id: "a", time: 0, speed: 1 }, { id: "b", time: 120_000, speed: 3 }] },
      },
      buffer,
      {},
      { clipStartCtx: 0, fromRelTicks: 0, destination: {} },
    );
    expect(rateCalls).toContain("set 1@0");
    expect(rateCalls).toContain("ramp 3@1");
  });

  it("skips reversal without PCM access", () => {
    const ctx = {
      createBufferSource: () => {
        throw new Error("must not create sources when nothing is schedulable");
      },
    };
    const res = scheduleAudioPieces(
      ctx,
      { sourceIn: 0, speed: 1, duration: 120_000, timeMap: { reverse: true } },
      { sampleRate: 48_000, numberOfChannels: 1, duration: 10 },
      {},
      { clipStartCtx: 0, fromRelTicks: 0, destination: {} },
    );
    expect(res.sources).toEqual([]);
    expect(res.skipped).toEqual(["reverse-unsupported"]);
  });
});

describe("motion/preview-export parity", () => {
  function projectWithMotion() {
    let p = createProject({ name: "Motion", width: 1280, height: 720, fps: COMMON_RATES.fps30 });
    p = addTrack(p, { kind: "overlay", name: "Ov" });
    const mainId = p.tracks.main.id;
    const ovId = p.tracks.overlay[0].id;
    let base = createClip({ trackId: mainId, name: "base", start: 0, duration: 240_000, assetId: "a-base" });
    base = { ...base, transform: { x: 40, rotation: 15, scaleX: 1.5, cropLeft: 0.1, flipH: true } };
    let top = createClip({ trackId: ovId, name: "top", start: 0, duration: 240_000, assetId: "a-top" });
    top = upsertKeyframe(upsertKeyframe(top, "rotation", 0, 0), "rotation", 240_000, 90);
    top = upsertKeyframe(top, "anchorX", 0, 0.25);
    p = addClip(p, base);
    p = addClip(p, top);
    return p;
  }

  it("compositor and plan renderer agree on the full motion state", () => {
    const p = projectWithMotion();
    const plan = buildRenderPlan(p);
    expect(plan.version).toBe(4);
    const seg = plan.segments.find((s) => s.clipName === "base")!;
    expect(seg.transform).toMatchObject({ x: 40, rotation: 15 });
    for (const at of [0, 60_000, 120_000, 239_999]) {
      const preview = composeFrame(p, at, []);
      const frame = resolveRenderFrame(plan, at);
      expect(frame.layers.map((l) => l.clipId)).toEqual(preview.layers.map((l) => l.clipId));
      for (let i = 0; i < frame.layers.length; i++) {
        const rendered = frame.layers[i];
        const composed = preview.layers[i];
        for (const prop of ["opacity", "x", "y", "scale", "rotation", "anchorX", "anchorY", "scaleX", "scaleY"] as const) {
          expect(rendered[prop]).toBeCloseTo(composed[prop], 9);
        }
        expect(rendered.crop).toEqual(composed.crop);
        expect(rendered.flip).toEqual(composed.flip);
        expect(rendered.sourceTicks).toBe(composed.clip ? sourceTimeForPlayhead(composed.clip, at) : rendered.sourceTicks);
      }
    }
    // Static base at t=0: rotation 15 on base, keyframed rotation 0 on top.
    expect(resolveRenderFrame(plan, 0).layers[0].rotation).toBe(15);
    expect(resolveRenderFrame(plan, 0).layers[1].rotation).toBe(0);
    expect(resolveRenderFrame(plan, 240_000 - 1).layers[1].rotation).toBeCloseTo(90, 3);
  });

  it("marks keyframes across props and time keys", () => {
    const p = projectWithMotion();
    const top = p.tracks.overlay[0].clips[0];
    const marks = clipKeyframeMarks(top);
    expect(marks.map((m) => `${m.prop}@${m.time}`).sort()).toEqual(
      ["anchorX@0", "rotation@0", "rotation@240000"].sort(),
    );
  });

  it("prints transform and timemap markers in the EDL", () => {
    let p = projectWithMotion();
    const mainId = p.tracks.main.id;
    const frozen = createClip({
      trackId: mainId, name: "still", start: 240_000, duration: 60_000,
      timeMap: { freeze: true },
    });
    p = addClip(p, frozen);
    const edl = renderPlanToEDL(buildRenderPlan(p));
    expect(edl).toContain("VICUT EDL v4");
    expect(edl).toContain("static x=40");
    expect(edl).toContain("rotation=15");
    expect(edl).toContain("time freeze");
  });

  it("validates MP4 exports with mapped clips", () => {
    const p = projectWithMotion();
    const issues = validateMp4Export(buildRenderPlan(p), {
      resolution: "source", fps: 30, quality: "medium", audio: false, audioBitsPerSecond: 128_000,
    }, ["a-base", "a-top"]);
    expect(issues.filter((i) => i.level === "error")).toEqual([]);
  });
});

describe("motion/store journaling", () => {
  function setup() {
    const store = createEditorStore(null);
    const p = store.newProject("Motion");
    const mainId = p.tracks.main.id;
    store.addClip(createClip({ trackId: mainId, name: "a", start: 0, duration: 120_000 }) as never);
    const clipId = store.getState().project!.tracks.main.clips[0].id;
    return { store, mainId, clipId };
  }

  it("journals transform and timemap edits with undo", () => {
    const { store, mainId, clipId } = setup();
    store.setTransformPatch(mainId, clipId, { x: 25, rotation: 10 });
    expect(store.getState().project!.tracks.main.clips[0].transform).toMatchObject({ x: 25, rotation: 10 });
    store.setTimeMapPatch(mainId, clipId, { reverse: true });
    expect(store.getState().project!.tracks.main.clips[0].timeMap?.reverse).toBe(true);
    store.upsertSpeedKey(mainId, clipId, 60_000, 0.5);
    expect(store.getState().project!.tracks.main.clips[0].timeMap?.speedKeys).toHaveLength(1);
    expect(store.undo()).toBe(true);
    expect(store.getState().project!.tracks.main.clips[0].timeMap?.speedKeys).toBeUndefined();
    expect(store.undo()).toBe(true);
    expect(store.getState().project!.tracks.main.clips[0].timeMap).toBeUndefined();
    store.resetTransform(mainId, clipId);
    expect(store.getState().project!.tracks.main.clips[0].transform).toBeUndefined();
  });

  it("rejects invalid motion through the store", () => {
    const { store, mainId, clipId } = setup();
    expect(() => store.setTransformPatch(mainId, clipId, { opacity: 5 })).toThrow();
    expect(() => store.setTimeMapPatch(mainId, clipId, { freezeOffset: -1 })).toThrow();
    expect(() => store.upsertSpeedKey(mainId, clipId, 10_000, 0)).toThrow();
    expect(() => store.upsertRemapKey(mainId, clipId, 10_000, -5 as MediaTicks)).not.toThrow();
  });
});

describe("motion/queue gate", () => {
  it("rejects invalid motion before queueing", async () => {
    const queue = createExportQueue();
    const empty = buildRenderPlan(createProject({ name: "Empty" }));
    const rejected = enqueueMp4Export(queue, {
      name: "bad",
      plan: empty,
      settings: { resolution: "source", fps: 30, quality: "medium", audio: false, audioBitsPerSecond: 128_000 },
      assetIds: new Set(),
      deps: { resolver: { getSource: async () => null } },
    });
    expect(rejected.accepted).toBe(false);
    expect(queue.getSnapshot().jobs).toHaveLength(0);
  });
});
