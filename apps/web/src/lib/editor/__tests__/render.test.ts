import { describe, expect, it } from "vitest";
import { addCue, createCue, cuesAt, getCaptions } from "../captions.ts";
import {
  composeFrame,
  resolveBackground,
  topmostLayer,
} from "../compositor.ts";
import { addEffect } from "../effects.ts";
import {
  buildRenderPlan,
  canonicalRenderPlanJson,
  hashRenderPlan,
  planFrameCount,
  planFrameTicks,
  renderPlanToEDL,
  resolveRenderFrame,
  topmostRenderedLayer,
  createRenderJob,
  canUseRenderWorker,
  runRenderJobOnWorker,
  COMMON_RATES,
  sourceTimeForPlayhead,
  ticksPerFrame,
} from "../index.ts";
import { upsertKeyframe } from "../keyframes.ts";
import { addClip, addTrack, createClip, createProject, setTrackFlags } from "../project.ts";
import type { Project } from "../index.ts";

/** Representative project: stacked video, speed, motion, filters, audio, captions. */
function representative(): Project {
  let p = createProject({ name: "Render", width: 1920, height: 1080, fps: COMMON_RATES.fps30 });
  p = addTrack(p, { kind: "overlay", name: "Ov1" });
  p = addTrack(p, { kind: "overlay", name: "Ov2" });
  p = addTrack(p, { kind: "audio", name: "Au" });
  const mainId = p.tracks.main.id;
  const [ov1, ov2] = p.tracks.overlay;
  const au = p.tracks.audio[0];

  let top = createClip({
    trackId: ov1.id,
    name: "top",
    start: 60_000,
    duration: 120_000,
    sourceIn: 5_000,
    speed: 2,
    volume: 1,
    assetId: "a-top",
  });
  top = upsertKeyframe(upsertKeyframe(top, "opacity", 0, 0), "opacity", 120_000, 1);
  top = upsertKeyframe(top, "x", 0, 40);
  top = upsertKeyframe(top, "scale", 0, 2);
  top = addEffect(top, "blur", 4);

  const card = upsertKeyframe(
    createClip({ trackId: ov2.id, name: "card", start: 120_000, duration: 120_000 }),
    "y",
    0,
    -30,
  );
  const base = createClip({
    trackId: mainId,
    name: "base",
    start: 0,
    duration: 240_000,
    assetId: "a-base",
  });
  const music = createClip({
    trackId: au.id,
    name: "music",
    start: 0,
    duration: 240_000,
    volume: 0.8,
    assetId: "a-music",
  });

  p = addClip(p, base);
  p = addClip(p, top);
  p = addClip(p, card);
  p = addClip(p, music);
  p = addCue(
    p,
    createCue({ id: "cue-1", start: 0, end: 120_000, text: "hello" }),
  );
  p = addCue(
    p,
    createCue({ id: "cue-2", start: 120_000, end: 240_000, text: "world" }),
  );
  return {
    ...p,
    background: { kind: "gradient", from: "#000000", to: "#ffffff", angle: 90 },
  };
}

describe("render plan completeness", () => {
  it("carries asset identity, source windows, speed, volume, fades", () => {
    const p = representative();
    const plan = buildRenderPlan(p);
    expect(plan.version).toBe(4);
    const top = plan.segments.find((s) => s.clipName === "top");
    expect(top?.assetId).toBe("a-top");
    expect(top?.speed).toBe(2);
    expect(top?.sourceInTicks).toBe(5_000);
    // sourceOut = sourceIn + round(duration * speed).
    expect(top?.sourceOutTicks).toBe(5_000 + 120_000 * 2);
    expect(top?.startTicks).toBe(60_000);
    expect(top?.endTicks).toBe(180_000);
    expect(top?.durationTicks).toBe(120_000);
    const music = plan.segments.find((s) => s.clipName === "music");
    expect(music?.volume).toBe(0.8);
    expect(music?.fadeInTicks).toBe(0);
    // Hand-made clips carry no assetId (rendered as cards downstream).
    expect(plan.segments.find((s) => s.clipName === "card")?.assetId).toBeUndefined();
  });

  it("carries sorted keyframes, effects, track state, background, captions", () => {
    const p = representative();
    const plan = buildRenderPlan(p);
    const top = plan.segments.find((s) => s.clipName === "top");
    expect(top?.keyframes["opacity"]?.map((k) => [k.time, k.value])).toEqual([
      [0, 0],
      [120_000, 1],
    ]);
    expect(top?.effects.map((e) => [e.type, e.amount])).toEqual([["blur", 4]]);
    // Track snapshot: paint order main(0) < overlays, flags default to visible.
    const orders = new Map(plan.tracks.map((t) => [t.kind, t.order]));
    expect(plan.tracks.find((t) => t.kind === "main")?.order).toBe(0);
    expect(plan.tracks.every((t) => t.visible && !t.muted && !t.solo)).toBe(true);
    void orders;
    expect(plan.background).toEqual({
      kind: "gradient",
      from: "#000000",
      to: "#ffffff",
      angle: 90,
    });
    expect(plan.captions.map((c) => c.text)).toEqual(["hello", "world"]);
    // Flag mutations land in the plan.
    const hidden = buildRenderPlan(setTrackFlags(p, p.tracks.overlay[0].id, { muted: true }));
    expect(hidden.tracks.find((t) => t.id === p.tracks.overlay[0].id)?.muted).toBe(true);
  });

  it("is deterministic: sorted segments, stable canonical JSON + hash", () => {
    // Same project document → byte-identical plan (ids are project-assigned,
    // so two `representative()` builds intentionally differ in ids only).
    const project = representative();
    const a = buildRenderPlan(project);
    const b = buildRenderPlan(project);
    expect(canonicalRenderPlanJson(a)).toBe(canonicalRenderPlanJson(b));
    expect(hashRenderPlan(a)).toBe(hashRenderPlan(b));
    const starts = a.segments.map((s) => s.startTicks);
    expect([...starts].sort((x, y) => x - y)).toEqual(starts);
    // Mutating the plan never aliases project state (deep copies).
    const clipKeys = a.segments.find((s) => s.clipName === "top")?.keyframes["opacity"];
    expect(clipKeys).toBeDefined();
    clipKeys?.push({ id: "hack", time: 1, value: 1, easing: "linear" });
    expect(
      buildRenderPlan(representative()).segments.find((s) => s.clipName === "top")?.keyframes[
        "opacity"
      ],
    ).toHaveLength(2);
  });

  it("EDL prints lanes, source windows, assets, motion, fx, background, captions", () => {
    const edl = renderPlanToEDL(buildRenderPlan(representative()));
    expect(edl).toContain("VICUT EDL v4");
    expect(edl).toContain("timeline 0.000→2.000s");
    expect(edl).toContain("timeline 0.500→1.500s");
    expect(edl).toContain("asset a-top");
    expect(edl).toContain("blur");
    expect(edl).toContain("keys 4");
    expect(edl).toContain("# background gradient");
    expect(edl).toContain("# captions");
    expect(edl).toContain("hello");
  });
});

describe("frame renderer matches preview", () => {
  const TIMES = [0, 30_000, 60_000, 119_999, 120_000, 179_999, 180_000, 239_999];

  function expectParity(project: Project): void {
    const plan = buildRenderPlan(project);
    for (const at of TIMES) {
      const preview = composeFrame(project, at, []);
      const frame = resolveRenderFrame(plan, at);
      expect(frame.width).toBe(preview.width);
      expect(frame.height).toBe(preview.height);
      expect(frame.background.css).toBe(resolveBackground(project).css);
      expect(frame.layers.map((l) => l.clipId)).toEqual(
        preview.layers.map((l) => l.clipId),
      );
      expect(frame.layers.map((l) => l.order)).toEqual(preview.layers.map((l) => l.order));
      for (let i = 0; i < frame.layers.length; i++) {
        const rendered = frame.layers[i];
        const composed = preview.layers[i];
        expect(rendered.assetId).toBe(composed.assetId);
        expect(rendered.label).toBe(composed.label);
        expect(rendered.opacity).toBeCloseTo(composed.opacity, 9);
        expect(rendered.x).toBeCloseTo(composed.x, 9);
        expect(rendered.y).toBeCloseTo(composed.y, 9);
        expect(rendered.scale).toBeCloseTo(composed.scale, 9);
        expect(rendered.filter).toBe(composed.filter);
        const clip = project.tracks.overlay
          .concat([project.tracks.main])
          .flatMap((t) => t.clips)
          .find((c) => c.id === rendered.clipId);
        expect(clip).toBeDefined();
        expect(rendered.sourceTicks).toBe(sourceTimeForPlayhead(clip!, at));
      }
      expect(frame.empty).toBe(preview.layers.length === 0);
      expect(frame.captions.map((c) => c.text)).toEqual(
        cuesAt(getCaptions(project), at).map((c) => c.text),
      );
      expect(topmostRenderedLayer(frame)?.clipId).toBe(topmostLayer(preview)?.clipId);
    }
  }

  it("matches composeFrame on a representative project", () => {
    expectParity(representative());
  });

  it("matches under mute, hide, and solo lane states", () => {
    const p = representative();
    expectParity(setTrackFlags(p, p.tracks.overlay[0].id, { muted: true }));
    expectParity(setTrackFlags(p, p.tracks.overlay[1].id, { visible: false }));
    expectParity(setTrackFlags(p, p.tracks.overlay[0].id, { solo: true }));
  });

  it("resolves empty timelines and caption-only stretches", () => {
    const empty = createProject({ name: "Empty" });
    const plan = buildRenderPlan(empty);
    expect(planFrameCount(plan)).toBe(0);
    expect(planFrameTicks(plan)).toEqual([]);
    const frame = resolveRenderFrame(plan, 0);
    expect(frame.empty).toBe(true);
    expect(frame.layers).toEqual([]);
    expect(composeFrame(empty, 0, []).layers).toEqual([]);
  });
});

describe("plan frame schedule", () => {
  it("enumerates exact frame times at the plan fps", () => {
    const plan = buildRenderPlan(representative());
    const tpf = ticksPerFrame(plan.fps);
    expect(tpf).toBe(4_000);
    expect(planFrameCount(plan)).toBe(Math.ceil(240_000 / tpf));
    const times = planFrameTicks(plan);
    expect(times).toHaveLength(60);
    expect(times[0]).toBe(0);
    for (let i = 1; i < times.length; i++) expect(times[i] - times[i - 1]).toBe(tpf);
    expect(times[times.length - 1]).toBeLessThan(plan.durationTicks);
  });
});

describe("render job", () => {
  it("runs to completion with ordered frames and terminal progress", async () => {
    const plan = buildRenderPlan(representative());
    const seen: number[] = [];
    const progress: Array<[number, number]> = [];
    const job = createRenderJob(plan, {
      yieldFn: () => Promise.resolve(),
      onFrame: (frame) => {
        seen.push(frame.frameIndex);
      },
      onProgress: (done, total) => {
        progress.push([done, total]);
      },
    });
    // Jobs start immediately: the observable post-creation state is running.
    expect(job.status).toBe("running");
    const result = await job.promise;
    expect(result.status).toBe("completed");
    expect(job.status).toBe("completed");
    expect(result.done).toBe(result.total);
    expect(result.total).toBe(planFrameCount(plan));
    expect(seen).toEqual(planFrameTicks(plan).map((_, i) => i));
    expect(progress[progress.length - 1]).toEqual([result.total, result.total]);
  });

  it("cancels cooperatively and keeps delivered frames", async () => {
    const plan = buildRenderPlan(representative());
    let delivered = 0;
    const job = createRenderJob(plan, {
      chunkFrames: 1,
      yieldFn: () => Promise.resolve(),
      onFrame: () => {
        delivered += 1;
        if (delivered === 3) job.cancel();
      },
    });
    const result = await job.promise;
    expect(result.status).toBe("cancelled");
    expect(result.done).toBeLessThan(result.total);
    expect(delivered).toBe(3);
  });

  it("surfaces sink errors as failed with the message", async () => {
    const plan = buildRenderPlan(representative());
    const job = createRenderJob(plan, {
      yieldFn: () => Promise.resolve(),
      onFrame: (frame) => {
        if (frame.frameIndex === 2) throw new Error("paint blew up");
      },
    });
    const result = await job.promise;
    expect(result.status).toBe("failed");
    expect(result.error).toBe("paint blew up");
    expect(job.error).toBe("paint blew up");
  });

  it("accepts a replaceable backend sink", async () => {
    const plan = buildRenderPlan(representative());
    const painted: string[] = [];
    const result = await createRenderJob(plan, {
      yieldFn: () => Promise.resolve(),
      backend: {
        name: "test-backend",
        drawFrame: (_ctx, frame) => {
          painted.push(`${frame.frameIndex}:${frame.layers.length}`);
        },
      },
      ctx: {} as unknown as CanvasRenderingContext2D,
    }).promise;
    expect(result.status).toBe("completed");
    expect(painted).toHaveLength(result.total);
    expect(painted[0].split(":")[0]).toBe("0");
  });

  it("falls back to null when Workers are unavailable (Node)", () => {
    expect(canUseRenderWorker()).toBe(false);
    expect(runRenderJobOnWorker(buildRenderPlan(representative()), {})).toBeNull();
  });
});
