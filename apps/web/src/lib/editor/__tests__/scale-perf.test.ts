/**
 * Mission 23 — scale + performance hardening (correctness pins).
 *
 * Every optimization here must preserve exact legacy semantics:
 * binary-search evaluation/lookup, the renderer frame index, adaptive peak
 * chunking, waveform LOD memoization, asset indexing, scrub coalescing, and
 * timeline virtualization helpers. Timing is covered by
 * `scripts/bench-scale.mjs` (before/after medians); these tests pin
 * behavior so the speedups can never silently drift.
 */
import { describe, expect, it } from "vitest";
import {
  computePeaks,
  computePeaksChunked,
  computePeaksInWorker,
  downsamplePeaks,
  downsamplePeaksMemo,
  normalizePeaks,
} from "../audio.ts";
import { composeFrame } from "../compositor.ts";
import { buildRenderPlan } from "../export.ts";
import { evaluateClipProp, evaluateKeyframes, upsertKeyframe } from "../keyframes.ts";
import { assetIndexFor, findAssetForClip, findAssetForClipIndexed } from "../media.ts";
import { peekThumbUrlClean, __resetMediacacheForTests } from "../mediacache.ts";
import { addClip, createClip, createProject } from "../project.ts";
import { resolveRenderFrame } from "../renderer.ts";
import { createEditorStore } from "../store.ts";
import {
  getClipAtTime,
  snapTicksToTargets,
  visibleLayoutRange,
  waveformBarCount,
} from "../timeline.ts";
import type { Clip } from "../types.ts";

function laneWithClips(count: number, gapEvery = 0) {
  let p = createProject({ name: "scale-pin" });
  const trackId = p.tracks.main.id;
  let cursor = 0;
  for (let i = 0; i < count; i++) {
    p = addClip(p, createClip({ trackId, name: `c${i}`, start: cursor, duration: 4000 }));
    cursor += 4000;
    if (gapEvery > 0 && i % gapEvery === gapEvery - 1) cursor += 4000;
  }
  return p.tracks.main;
}

describe("mission 23 — keyframe evaluation without per-eval sort", () => {
  function keyedClip(keys: number): Clip {
    let clip = createClip({ trackId: "t", name: "k", start: 1000, duration: 480000 });
    for (let k = 0; k < keys; k++) {
      clip = upsertKeyframe(clip, "x", k * 2400, k);
    }
    return clip;
  }

  it("matches segment interpolation at boundaries and midpoints", () => {
    const clip = keyedClip(200);
    expect(evaluateClipProp(clip, "x", 1000)).toBe(0);
    expect(evaluateClipProp(clip, "x", 1000 + 199 * 2400)).toBe(199);
    // Clamp outside the outer keys (legacy hold behavior).
    expect(evaluateClipProp(clip, "x", 0)).toBe(0);
    expect(evaluateClipProp(clip, "x", 1000 + 480000 + 50000)).toBe(199);
    // Midpoint of a linear segment interpolates linearly.
    expect(evaluateClipProp(clip, "x", 1000 + 1200)).toBeCloseTo(0.5, 9);
  });

  it("handles unsorted key arrays exactly like the legacy copy+sort", () => {
    const sorted = keyedClip(10).keyframes?.x ?? [];
    const reversed = [...sorted].reverse();
    for (const at of [0, 1, 5000, 12000, 21600, 100000]) {
      expect(evaluateKeyframes(reversed, at)).toBe(evaluateKeyframes(sorted, at));
    }
  });

  it("returns defaults when a prop has no keys", () => {
    const clip = createClip({ trackId: "t", name: "plain", start: 0, duration: 4000 });
    expect(evaluateClipProp(clip, "opacity", 2000)).toBe(1);
    expect(evaluateClipProp(clip, "x", 2000)).toBe(0);
  });
});

describe("mission 23 — binary clip lookup and snap targets", () => {
  it("getClipAtTime matches linear semantics across edges and gaps", () => {
    const track = laneWithClips(200, 7);
    const naive = (at: number) => track.clips.find((c) => at >= c.start && at < c.start + c.duration);
    const probes = [0, 1, 3999, 4000, 4001, 7999, 12000, 200000, 799999, 800000, -5];
    for (let i = 0; i < 200; i++) probes.push(i * 4000, i * 4000 + 2000);
    for (const at of probes) {
      expect(getClipAtTime(track, at)?.id).toBe(naive(at)?.id);
    }
  });

  it("snapTicksToTargets matches the linear scan on sorted and unsorted inputs", () => {
    const sorted = [0, 4000, 8000, 12000, 24000, 100000];
    const unsorted = [12000, 0, 100000, 4000, 24000, 8000];
    for (const raw of [0, 1, 3990, 4005, 11999, 50000, 200000]) {
      const expected = (() => {
        let best = raw;
        let bestDist = 1000 + 1;
        for (const t of sorted) {
          const dist = Math.abs(t - raw);
          if (dist < bestDist) {
            bestDist = dist;
            best = t;
          }
        }
        return best;
      })();
      expect(snapTicksToTargets(raw, sorted, 1000)).toBe(expected);
      // Unsorted falls back to the scan (same winner, tie order irrelevant here).
      expect(snapTicksToTargets(raw, unsorted, 1000)).toBe(expected);
    }
  });
});

describe("mission 23 — timeline virtualization helpers", () => {
  it("visibleLayoutRange renders everything without a viewport", () => {
    const track = laneWithClips(50);
    const layouts = track.clips.map((clip, i) => ({ clip, leftPx: i * 40, widthPx: 40 }));
    expect(visibleLayoutRange(layouts, 0, 0)).toEqual({ start: 0, end: 50 });
    expect(visibleLayoutRange([], 0, 800)).toEqual({ start: 0, end: 0 });
  });

  it("windows to the viewport with overscan and keeps absolute positions", () => {
    const track = laneWithClips(100);
    const layouts = track.clips.map((clip, i) => ({ clip, leftPx: i * 40, widthPx: 40 }));
    const { start, end } = visibleLayoutRange(layouts, 400, 800, 200);
    expect(start).toBeLessThan(10);
    expect(end).toBeGreaterThan(20);
    expect(end - start).toBeLessThan(100);
    // Every visible layout still carries absolute lane coordinates.
    for (const l of layouts.slice(start, end)) {
      expect(l.leftPx).toBeGreaterThanOrEqual(0);
    }
    // Far window excludes the head of the lane.
    const far = visibleLayoutRange(layouts, 3000, 3400, 0);
    expect(far.start).toBeGreaterThan(50);
  });

  it("waveformBarCount stays bounded and grows with clip width", () => {
    expect(waveformBarCount(0)).toBe(24);
    expect(waveformBarCount(-5)).toBe(24);
    expect(waveformBarCount(30)).toBeGreaterThanOrEqual(8);
    expect(waveformBarCount(30)).toBeLessThanOrEqual(waveformBarCount(300));
    expect(waveformBarCount(100000)).toBe(96);
  });

  it("downsamplePeaksMemo equals the pure downsample and memoizes hits", () => {
    const peaks = normalizePeaks(computePeaks(Float32Array.from({ length: 4096 }, (_, i) => Math.sin(i)), 512));
    const a = downsamplePeaksMemo(peaks, 48);
    expect(a).toEqual(downsamplePeaks(peaks, 48));
    expect(downsamplePeaksMemo(peaks, 48)).toBe(a);
    expect(downsamplePeaksMemo(peaks, 24)).toEqual(downsamplePeaks(peaks, 24));
  });
});

describe("mission 23 — adaptive peak chunking and worker fallback", () => {
  it("chunked output is identical to sync output (default and explicit slices)", () => {
    const samples = Float32Array.from({ length: 20000 }, (_, i) => Math.sin(i * 0.05));
    const expected = computePeaks(samples, 64);
    return Promise.all([
      computePeaksChunked(samples, 64).then((got) => expect(got).toEqual(expected)),
      computePeaksChunked(samples, 64, 16).then((got) => expect(got).toEqual(expected)),
    ]);
  });

  it("default chunking yields a handful of times, not per-32-buckets", async () => {
    const samples = Float32Array.from({ length: 5000 }, (_, i) => Math.sin(i));
    let yields = 0;
    const got = await computePeaksChunked(samples, 512, undefined, () => {
      yields += 1;
    });
    expect(got).toHaveLength(512);
    expect(yields).toBeLessThanOrEqual(8);
  });

  it("worker peaks resolve null-or-correct (Node has no module worker for .ts)", async () => {
    const samples = Float32Array.from({ length: 1000 }, (_, i) => Math.sin(i * 0.1));
    const result = await computePeaksInWorker(samples, 16);
    if (result !== null) {
      expect(result).toEqual(normalizePeaks(computePeaks(samples, 16)));
    } else {
      // Fallback path stays exact.
      expect(await computePeaksChunked(samples, 16)).toEqual(computePeaks(samples, 16));
    }
  });
});

describe("mission 23 — asset index and thumb peek", () => {
  it("indexed lookup matches the linear scan and reuses the index", () => {
    const assets = Array.from({ length: 100 }, (_, i) => ({
      id: `a-${i}`,
      name: `${i}.mp4`,
      kind: "video" as const,
      mimeType: "video/mp4",
      sizeBytes: 10,
      durationTicks: 4000,
      createdAt: "2026-01-01T00:00:00.000Z",
      objectUrl: `blob:${i}`,
    }));
    const index = assetIndexFor(assets);
    expect(assetIndexFor(assets)).toBe(index);
    for (const clip of [{ assetId: "a-0" }, { assetId: "a-99" }, { assetId: "missing" }, {}]) {
      expect(findAssetForClipIndexed(index, clip)).toEqual(
        findAssetForClip(assets, clip as Clip),
      );
    }
  });

  it("clean thumb peek reads without touching (Node has no object URLs)", () => {
    __resetMediacacheForTests();
    expect(peekThumbUrlClean("nope")).toBeUndefined();
  });
});

describe("mission 23 — renderer frame index parity at scale", () => {
  function scaleProject() {
    let p = createProject({ name: "parity" });
    p = addClip(p, createClip({ trackId: p.tracks.main.id, name: "base", start: 0, duration: 480000 }));
    return p;
  }

  it("matches the compositor layer stack across a scrub sweep", () => {
    const p = scaleProject();
    const plan = buildRenderPlan(p);
    for (const at of [0, 1, 120000, 239999, 479999, 480000]) {
      const preview = composeFrame(p, at, []);
      const frame = resolveRenderFrame(plan, at);
      expect(frame.layers.map((l) => l.clipId)).toEqual(preview.layers.map((l) => l.clipId));
      expect(frame.empty).toBe(preview.layers.length === 0);
    }
  });

  it("repeated frames are value-equal and never mutate the plan", () => {
    const p = scaleProject();
    const plan = buildRenderPlan(p);
    const before = JSON.stringify(plan.segments);
    const a = resolveRenderFrame(plan, 60000, 3);
    const b = resolveRenderFrame(plan, 60000, 3);
    expect(a).toEqual(b);
    expect(JSON.stringify(plan.segments)).toBe(before);
    // Mutating a returned frame must not corrupt later frames.
    a.layers[0].effects.push({ id: "hack", type: "blur", amount: 99 } as never);
    const c = resolveRenderFrame(plan, 60000, 3);
    expect(c.layers[0].effects).toHaveLength(0);
  });
});

describe("mission 23 — scrub coalescing and no-op dedup", () => {
  it("same-position scrubs are no-ops; requestScrub falls back inline in Node", () => {
    const store = createEditorStore(null);
    store.newProject("Scrub");
    store.__resetNotifyCounts();
    store.scrubTo(0);
    expect(store.__getNotifyCounts().transport).toBe(0);
    expect(store.requestScrub(4000)).toBe(false);
    expect(store.getTransportSnapshot().playhead).toBe(4000);
    store.scrubTo(4000);
    expect(store.__getNotifyCounts().transport).toBe(1);
  });
});
