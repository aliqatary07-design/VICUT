import { describe, expect, it } from "vitest";
import {
  addAdjustmentClip,
  addClip,
  addMulticamAngle,
  addTrack,
  buildRenderPlan,
  createAdjustmentClip,
  createClip,
  createMotionTrack,
  createMulticamPayload,
  createProject,
  expandCompound,
  exportProjectJSON,
  hashRenderPlan,
  importProjectJSON,
  moveClip,
  packCompound,
  removeMulticamAngle,
  renderPlanToEDL,
  resolveMulticamSource,
  setAdjustment,
  setMulticam,
  splitClip,
  switchMulticamAngle,
  validateProject,
} from "../index.ts";
import { createEditorStore } from "../store.ts";
import { composeFrame } from "../compositor.ts";
import { resolveRenderFrame } from "../renderer.ts";
import { createMediaAsset } from "../media.ts";
import {
  attachProxy,
  detachProxy,
  resolveExportAssetId,
  resolvePlaybackAsset,
  setProxyStatus,
  setProxyUse,
} from "../proxy.ts";
import {
  packCompoundClips,
  splitCompoundChildren,
  trimCompoundChildrenEnd,
  trimCompoundChildrenStart,
  type CompoundChild,
} from "../compound.ts";
import {
  adjustmentEffectiveEffects,
  mergeAdjustmentEffects,
  scaleEffectByStrength,
} from "../adjustment.ts";
import { createRenderCache, renderCache } from "../render-cache.ts";
import { createPrerenderJob, planPrerender } from "../prerender.ts";
import { EditorValidationError } from "../types.ts";

function twoClipMain() {
  let p = createProject({ name: "Adv" });
  const mainId = p.tracks.main.id;
  p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 8000 }));
  p = addClip(p, createClip({ trackId: mainId, name: "b", start: 8000, duration: 8000 }));
  return { p, mainId };
}

function videoAsset(id: string, name = "v.mp4") {
  return createMediaAsset({ id, name, mimeType: "video/mp4", sizeBytes: 1000, durationTicks: 120000 });
}

function child(id: string, start: number, duration: number, extra?: Partial<CompoundChild>): CompoundChild {
  return { id, name: id, start, duration, sourceIn: 0, speed: 1, volume: 1, ...extra };
}

describe("proxy workflow", () => {
  it("attaches, resolves, toggles, and detaches", () => {
    const original = videoAsset("orig");
    const proxy = videoAsset("prox");
    const linked = attachProxy(original, proxy);
    expect(linked.proxy?.proxyAssetId).toBe("prox");
    expect(linked.proxy?.useProxy).toBe(true);
    const has = (id: string) => id === "orig" || id === "prox";
    expect(resolvePlaybackAsset(linked, has)).toEqual({ assetId: "prox", isProxy: true });
    expect(resolvePlaybackAsset(setProxyUse(linked, false), has)).toEqual({ assetId: "orig", isProxy: false });
    expect(resolvePlaybackAsset(linked, (id) => id === "orig")).toEqual({ assetId: "orig", isProxy: false });
    expect(resolveExportAssetId(linked)).toBe("orig");
    expect(detachProxy(linked).proxy).toBeUndefined();
    expect(detachProxy(original)).toBe(original);
  });

  it("rejects self-links, chains, and bad shapes", () => {
    const original = videoAsset("orig");
    expect(() => attachProxy(original, original)).toThrow(EditorValidationError);
    const chained = { ...videoAsset("mid"), proxyFor: "orig" };
    expect(() => attachProxy(original, chained)).toThrow(EditorValidationError);
    expect(() => setProxyUse(original, true)).toThrow(EditorValidationError);
    expect(() => setProxyStatus(original, "ready")).toThrow(EditorValidationError);
    expect(() => setProxyStatus(attachProxy(original, videoAsset("p")), "bogus" as never)).toThrow(
      EditorValidationError,
    );
  });

  it("carries proxy provenance in the plan only with a bin", () => {
    const { p, mainId } = twoClipMain();
    const withAsset = addClip(
      p,
      createClip({ trackId: mainId, name: "c", start: 16000, duration: 4000, assetId: "orig" }),
    );
    const bare = buildRenderPlan(withAsset);
    expect(bare.segments.every((s) => s.proxyAssetId === undefined)).toBe(true);
    const linked = attachProxy(videoAsset("orig"), videoAsset("prox"));
    const withBin = buildRenderPlan(withAsset, { assets: [linked, videoAsset("prox")] });
    const seg = withBin.segments.find((s) => s.clipName === "c");
    expect(seg?.proxyAssetId).toBe("prox");
    expect(seg?.proxyStatus).toBe("ready");
    expect(seg?.proxyActive).toBe(true);
    // Export still decodes the original.
    expect(seg?.assetId).toBe("orig");
    expect(renderPlanToEDL(withBin)).toContain("proxy prox(ready)[active]");
    // Hash covers the link: toggling use flips the digest.
    const off = buildRenderPlan(withAsset, { assets: [setProxyUse(linked, false), videoAsset("prox")] });
    expect(hashRenderPlan(withBin)).not.toBe(hashRenderPlan(off));
  });

  it("resolves proxies in preview but keeps missing status honest", () => {
    let p = createProject({ name: "ProxyPrev" });
    const mainId = p.tracks.main.id;
    const linked = attachProxy(videoAsset("orig"), { ...videoAsset("prox"), objectUrl: "blob:proxy" });
    p = addClip(p, createClip({ trackId: mainId, name: "c", start: 0, duration: 8000, assetId: "orig" }));
    const frame = composeFrame(p, 1000, [{ ...linked }, { ...videoAsset("prox"), objectUrl: "blob:proxy" }]);
    expect(frame.layers[0]?.isProxy).toBe(true);
    expect(frame.layers[0]?.url).toBe("blob:proxy");
    expect(frame.layers[0]?.assetId).toBe("orig");
    // Proxy gone from the bin: falls back to the original (missing here).
    const fallback = composeFrame(p, 1000, [{ ...linked }]);
    expect(fallback.layers[0]?.isProxy).not.toBe(true);
    expect(fallback.layers[0]?.status).toBe("missing");
  });

  it("links/unlinks through the store without journaling the doc", () => {
    const store = createEditorStore(null);
    store.newProject("ProxyStore");
    store.addAsset({ name: "o.mp4", mimeType: "video/mp4", sizeBytes: 100, durationTicks: 1000 });
    store.addAsset({ name: "p.mp4", mimeType: "video/mp4", sizeBytes: 10, durationTicks: 1000 });
    const [orig, prox] = store.getState().assets;
    const linked = store.linkProxy(orig.id, prox.id);
    expect(linked.proxy?.proxyAssetId).toBe(prox.id);
    expect(store.getState().assets.find((a) => a.id === prox.id)?.proxyFor).toBe(orig.id);
    expect(store.canUndo()).toBe(false);
    store.setProxyUse(orig.id, false);
    expect(store.getState().assets.find((a) => a.id === orig.id)?.proxy?.useProxy).toBe(false);
    store.unlinkProxy(orig.id);
    expect(store.getState().assets.find((a) => a.id === orig.id)?.proxy).toBeUndefined();
  });
});

describe("compound clips", () => {
  it("packs and expands round-trip with ids preserved", () => {
    const { p, mainId } = twoClipMain();
    const ids = p.tracks.main.clips.map((c) => c.id);
    const { project: packed, parentId } = packCompound(p, mainId, ids, "Nest");
    expect(packed.tracks.main.clips).toHaveLength(1);
    expect(packed.tracks.main.clips[0]?.id).toBe(parentId);
    expect(validateProject(packed)).toEqual([]);
    const expanded = expandCompound(packed, mainId, parentId);
    expect(expanded.tracks.main.clips.map((c) => c.start)).toEqual([0, 8000]);
    expect(new Set(expanded.tracks.main.clips.map((c) => c.id))).toEqual(new Set(ids));
    expect(validateProject(expanded)).toEqual([]);
  });

  it("rejects bad packs loudly", () => {
    const { p, mainId } = twoClipMain();
    const ids = p.tracks.main.clips.map((c) => c.id);
    expect(() => packCompound(p, mainId, [], "Empty")).toThrow(EditorValidationError);
    expect(() => packCompound(p, mainId, ids, "  ")).toThrow(EditorValidationError);
    expect(() => packCompoundClips({ name: "x", trackKind: "audio", clips: p.tracks.main.clips })).toThrow(
      EditorValidationError,
    );
    // Overlapping children (hand-built doc) fail document validation.
    const overlappingParent = {
      ...p.tracks.main.clips[0],
      compound: { clips: [child("c1", 0, 5000), child("c2", 4000, 5000)] },
    };
    const overlappingDoc = {
      ...p,
      tracks: { ...p.tracks, main: { ...p.tracks.main, clips: [overlappingParent] } },
    };
    expect(validateProject(overlappingDoc).some((i) => i.code === "INVALID_COMPOUND")).toBe(true);
    // Advanced clips never nest: packing an adjustment layer throws.
    const adj = addAdjustmentClip(p, mainId, {
      start: 16000,
      duration: 4000,
      effects: [{ id: "e9", type: "blur" as const, amount: 2 }],
    });
    const withAdj = adj.project.tracks.main.clips;
    expect(() =>
      packCompoundClips({ name: "x", trackKind: "main", clips: withAdj as never }),
    ).toThrow(EditorValidationError);
  });

  it("trims adjust children and splits partition them", () => {
    const children = [child("c1", 0, 8000), child("c2", 8000, 8000, { sourceIn: 1000 })];
    expect(trimCompoundChildrenStart(children, 2000)).toEqual([
      { ...child("c1", 2000, 6000), sourceIn: 2000 },
      children[1],
    ]);
    expect(trimCompoundChildrenEnd(children, 10000)).toEqual([
      children[0],
      { ...child("c2", 8000, 2000), sourceIn: 1000 },
    ]);
    const split = splitCompoundChildren(children, 8000);
    expect(split.left.map((c) => c.id)).toEqual(["c1"]);
    expect(split.right.map((c) => c.id)).toEqual(["c2"]);
    // Spanning child splits with source preserved under the cut.
    const span = splitCompoundChildren([child("s", 0, 8000, { sourceIn: 500, speed: 2 })], 3000);
    expect(span.left[0]?.duration).toBe(3000);
    expect(span.right[0]?.start).toBe(3000);
    expect(span.right[0]?.sourceIn).toBe(500 + 3000 * 2);
  });

  it("trims/splits/moves a packed parent through the doc", () => {
    const { p, mainId } = twoClipMain();
    const ids = p.tracks.main.clips.map((c) => c.id);
    const { project: packed, parentId } = packCompound(p, mainId, ids, "Nest");
    // Move keeps relatives.
    const moved = moveClip(packed, mainId, parentId, 4000);
    expect(moved.tracks.main.clips[0]?.compound?.clips.map((c) => c.start)).toEqual([0, 8000]);
    expect(moved.tracks.main.clips[0]?.start).toBe(4000);
    // Split partitions children; both halves validate.
    const parent = moved.tracks.main.clips[0];
    const at = (parent?.start ?? 0) + 8000;
    const { project: split, secondId } = splitClip(moved, mainId, parentId, at);
    expect(validateProject(split)).toEqual([]);
    expect(split.tracks.main.clips).toHaveLength(2);
    expect(split.tracks.main.clips.find((c) => c.id === secondId)?.compound?.clips).toHaveLength(1);
  });

  it("flattens identically in plan and preview with provenance", () => {
    const { p, mainId } = twoClipMain();
    const ids = p.tracks.main.clips.map((c) => c.id);
    const { project: packed, parentId } = packCompound(p, mainId, ids, "Nest");
    const plan = buildRenderPlan(packed);
    expect(plan.segments).toHaveLength(2);
    expect(plan.segments.every((s) => s.compoundId === parentId)).toBe(true);
    expect(renderPlanToEDL(plan)).toContain("nest Nest::");
    const frame = composeFrame(packed, 9000, []);
    expect(frame.layers).toHaveLength(1);
    expect(frame.layers[0]?.clipId).toBe(ids[1]);
    const rendered = resolveRenderFrame(plan, 9000);
    expect(rendered.layers).toHaveLength(1);
    expect(rendered.layers[0]?.clipId).toBe(ids[1]);
  });

  it("packs/expands as single journal entries", () => {
    const store = createEditorStore(null);
    store.newProject("CompoundStore");
    const mainId = store.getState().project?.tracks.main.id as string;
    store.addClip(createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
    store.addClip(createClip({ trackId: mainId, name: "b", start: 4000, duration: 4000 }));
    const ids = store.getState().project?.tracks.main.clips.map((c) => c.id) as string[];
    store.packCompound(mainId, ids, "Nest");
    expect(store.getState().project?.tracks.main.clips).toHaveLength(1);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(2);
    expect(store.redo()).toBe(true);
    const parentId = store.getState().project?.tracks.main.clips[0]?.id as string;
    store.expandCompound(mainId, parentId);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(2);
  });
});

describe("adjustment layers", () => {
  const blur = { id: "e1", type: "blur" as const, amount: 8 };

  it("validates shape, exclusivity, and lanes", () => {
    expect(() => createAdjustmentClip({ trackId: "t", name: "A", start: 0, duration: 100, effects: [] })).toThrow(
      EditorValidationError,
    );
    const ok = createAdjustmentClip({ trackId: "t", name: "A", start: 0, duration: 100, effects: [blur] });
    expect(ok.adjustment?.effects).toHaveLength(1);
    let p = createProject({ name: "Adj" });
    const mainId = p.tracks.main.id;
    expect(() => addAdjustmentClip(p, "nope", { start: 0, duration: 100, effects: [blur] })).toThrow(
      EditorValidationError,
    );
    p = addTrack(p, { kind: "audio", name: "Au" });
    const audioId = p.tracks.audio[0]?.id as string;
    expect(() => addAdjustmentClip(p, audioId, { start: 0, duration: 100, effects: [blur] })).toThrow(
      EditorValidationError,
    );
    const added = addAdjustmentClip(p, mainId, { start: 0, duration: 100, effects: [blur] });
    expect(validateProject(added.project)).toEqual([]);
    // Stack replacement works; clearing restores a plain clip.
    const replaced = setAdjustment(added.project, mainId, added.clipId, {
      effects: [{ id: "e2", type: "grayscale" as const, amount: 1 }],
    });
    expect(replaced.tracks.main.clips[0]?.adjustment?.effects[0]?.type).toBe("grayscale");
    const cleared = setAdjustment(replaced, mainId, added.clipId, undefined);
    expect(cleared.tracks.main.clips[0]?.adjustment).toBeUndefined();
  });

  it("scales effect amounts toward identity by strength", () => {
    expect(scaleEffectByStrength(blur, 1)).toBe(blur);
    expect(scaleEffectByStrength({ id: "b", type: "brightness", amount: 1.5 }, 0.5).amount).toBeCloseTo(1.25);
    expect(scaleEffectByStrength(blur, 0).amount).toBe(0);
    expect(adjustmentEffectiveEffects({ effects: [blur], strength: 0.5 })[0]?.amount).toBe(4);
    expect(
      mergeAdjustmentEffects([{ id: "o", type: "contrast" as const, amount: 1.2 }], []).map((e) => e.type),
    ).toEqual(["contrast"]);
  });

  it("grades layers below only, in plan and preview alike", () => {
    let p = createProject({ name: "Grade" });
    const mainId = p.tracks.main.id;
    p = addTrack(p, { kind: "overlay", name: "Ov" });
    const ovId = p.tracks.overlay[0]?.id as string;
    p = addClip(p, createClip({ trackId: mainId, name: "base", start: 0, duration: 8000, assetId: "a" }));
    // Grades occupy lane space: the middle lane holds the grade, so the base
    // below is graded while the top lane above it is untouched.
    const adj = addAdjustmentClip(p, ovId, { start: 0, duration: 8000, effects: [blur] });
    p = adj.project;
    p = addTrack(p, { kind: "overlay", name: "Top" });
    const topId = p.tracks.overlay[1]?.id as string;
    p = addClip(p, createClip({ trackId: topId, name: "top", start: 0, duration: 8000, assetId: "b" }));
    const plan = buildRenderPlan(p);
    expect(plan.segments).toHaveLength(2);
    expect(plan.adjustments).toHaveLength(1);
    expect(plan.adjustments[0]?.effects.map((e) => e.type)).toEqual(["blur"]);
    expect(renderPlanToEDL(plan)).toContain("# adjustments");
    const at = 4000;
    const frame = composeFrame(p, at, []);
    const rendered = resolveRenderFrame(plan, at);
    const baseId = plan.segments.find((s) => s.clipName === "base")?.clipId;
    const baseFilter = frame.layers.find((l) => l.clipId === baseId)?.filter;
    const renderedBase = rendered.layers.find((l) => l.clipId === baseId)?.filter;
    expect(baseFilter).toContain("blur(8px)");
    expect(renderedBase).toBe(baseFilter);
    // The lane above the grade keeps its own (empty) filter.
    const topClipId = plan.segments.find((s) => s.clipName === "top")?.clipId;
    expect(frame.layers.find((l) => l.clipId === topClipId)?.filter).toBe("none");
    expect(rendered.layers.find((l) => l.clipId === topClipId)?.filter).toBe("none");
  });

  it("is a single journal entry with undo", () => {
    const store = createEditorStore(null);
    store.newProject("AdjStore");
    const mainId = store.getState().project?.tracks.main.id as string;
    store.addAdjustmentClip(mainId, { start: 0, duration: 4000, effects: [blur] });
    expect(store.getState().project?.tracks.main.clips).toHaveLength(1);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(0);
  });
});

describe("background render cache", () => {
  it("hits exact plans and misses edits", () => {
    const { p } = twoClipMain();
    const plan = buildRenderPlan(p);
    const cache = createRenderCache({ maxFrames: 4 });
    const key = cache.keyForPlan(plan);
    expect(cache.status(key, 0)).toBe("miss");
    expect(cache.get(key, 0)).toBeUndefined();
    cache.put(key, 0, resolveRenderFrame(plan, 0), ["a"]);
    expect(cache.status(key, 0)).toBe("hit");
    expect(cache.get(key, 0)?.layers).toBeDefined();
    // Any doc edit changes the digest → natural miss.
    const secondId = p.tracks.main.clips[1]?.id as string;
    const moved = moveClip(p, p.tracks.main.id, secondId, 9000);
    const key2 = cache.keyForPlan(buildRenderPlan(moved));
    expect(key2).not.toBe(key);
    expect(cache.status(key2, 0)).toBe("miss");
    expect(cache.stats().hits).toBe(1);
    expect(cache.stats().misses).toBe(1);
  });

  it("invalidates precisely by plan, asset, and liveness", () => {
    const { p } = twoClipMain();
    const plan = buildRenderPlan(p);
    const cache = createRenderCache({ maxFrames: 10 });
    const key = cache.keyForPlan(plan);
    cache.put(key, 0, resolveRenderFrame(plan, 0), ["a"]);
    cache.put(key, 4000, resolveRenderFrame(plan, 4000), ["b"]);
    expect(cache.invalidateAsset("a")).toBe(1);
    expect(cache.status(key, 0)).toBe("miss");
    expect(cache.status(key, 4000)).toBe("hit");
    expect(cache.invalidatePlan(key)).toBe(1);
    cache.put(key, 0, resolveRenderFrame(plan, 0), ["a"]);
    expect(cache.noteLiveHashes(["other-hash"])).toBe(1);
    expect(cache.stats().frames).toBe(0);
    cache.put(key, 0, resolveRenderFrame(plan, 0), ["a"]);
    cache.invalidateAll();
    expect(cache.stats().frames).toBe(0);
  });

  it("evicts LRU past capacity", () => {
    const { p } = twoClipMain();
    const plan = buildRenderPlan(p);
    const cache = createRenderCache({ maxFrames: 2 });
    const key = cache.keyForPlan(plan);
    cache.put(key, 0, resolveRenderFrame(plan, 0));
    cache.put(key, 1000, resolveRenderFrame(plan, 1000));
    cache.put(key, 2000, resolveRenderFrame(plan, 2000));
    expect(cache.stats().frames).toBe(2);
    expect(cache.stats().evictions).toBe(1);
    expect(cache.status(key, 0)).toBe("miss");
  });

  it("store bin mutations retire affected frames", () => {
    try {
      const store = createEditorStore(null);
      store.newProject("CacheStore");
      store.addAsset({ name: "o.mp4", mimeType: "video/mp4", sizeBytes: 100, durationTicks: 8000 });
      const id = store.getState().assets[0]?.id as string;
      const { p } = twoClipMain();
      const key = renderCache.keyForPlan(buildRenderPlan(p));
      renderCache.put(key, 0, resolveRenderFrame(buildRenderPlan(p), 0), [id]);
      expect(renderCache.status(key, 0)).toBe("hit");
      store.updateAsset(id, { codec: "h264" });
      expect(renderCache.status(key, 0)).toBe("miss");
      renderCache.put(key, 0, resolveRenderFrame(buildRenderPlan(p), 0), [id]);
      store.removeAsset(id);
      expect(renderCache.status(key, 0)).toBe("miss");
    } finally {
      renderCache.invalidateAll();
    }
  });
});

describe("pre-rendering", () => {
  it("plans missing frames and fills them with a job", async () => {
    const { p } = twoClipMain();
    const plan = buildRenderPlan(p);
    const cache = createRenderCache();
    const first = planPrerender(plan, cache);
    expect(first.total).toBeGreaterThan(0);
    expect(first.missing.length).toBe(first.total);
    const job = createPrerenderJob(plan, cache, {
      resolveFrame: (at) => resolveRenderFrame(plan, at),
      yieldFn: () => {},
    });
    const result = await job.promise;
    expect(result.status).toBe("completed");
    expect(result.done).toBe(first.total);
    expect(planPrerender(plan, cache).missing).toEqual([]);
    expect(cache.stats().frames).toBe(first.total);
  });

  it("honors ranges, cancellation, and failures", async () => {
    const { p } = twoClipMain();
    const plan = buildRenderPlan(p);
    const cache = createRenderCache();
    const ranged = planPrerender(plan, cache, { from: 0, to: 4000 });
    expect(ranged.total).toBeLessThan(planPrerender(plan, cache).total);
    const controller = new AbortController();
    controller.abort();
    const cancelled = createPrerenderJob(plan, cache, {
      resolveFrame: (at) => resolveRenderFrame(plan, at),
      signal: controller.signal,
      yieldFn: () => {},
    });
    expect((await cancelled.promise).status).toBe("cancelled");
    const failing = createPrerenderJob(plan, cache, {
      resolveFrame: () => {
        throw new Error("decode boom");
      },
      yieldFn: () => {},
    });
    const failed = await failing.promise;
    expect(failed.status).toBe("failed");
    expect(failed.error).toContain("decode boom");
  });
});

describe("multicam-lite", () => {
  function multicamProject() {
    let p = createProject({ name: "Multi" });
    const mainId = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: mainId, name: "mc", start: 0, duration: 8000 }));
    const clipId = p.tracks.main.clips[0]?.id as string;
    const payload = createMulticamPayload([
      { name: "Cam A", assetId: "a", sourceIn: 0 },
      { name: "Cam B", assetId: "b", sourceIn: 5000 },
    ]);
    p = setMulticam(p, mainId, clipId, payload);
    const activeB = p.tracks.main.clips[0]?.multicam?.angles.find((a) => a.assetId === "b")?.id as string;
    return { p, mainId, clipId, activeB };
  }

  it("validates angles and exclusivity", () => {
    expect(() => createMulticamPayload([{ name: "only" }])).toThrow(EditorValidationError);
    // Duplicate angle ids fail even when hand-built (bypassing the factory).
    const dup = {
      angles: [
        { id: "same", name: "a", sourceIn: 0 },
        { id: "same", name: "b", sourceIn: 0 },
      ],
      activeAngleId: "same",
    };
    let p = createProject({ name: "x" });
    const m = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: m, name: "c", start: 0, duration: 100 }));
    const clipId = p.tracks.main.clips[0]?.id as string;
    expect(() => setMulticam(p, m, clipId, dup)).toThrow(EditorValidationError);
    expect(resolveMulticamSource({ assetId: "z", sourceIn: 7, multicam: undefined })).toEqual({
      angleId: "",
      angleName: "",
      assetId: "z",
      sourceIn: 7,
    });
  });

  it("cuts angles with identical timing and preview agreement", () => {
    const { p, mainId, clipId, activeB } = multicamProject();
    expect(validateProject(p)).toEqual([]);
    const planA = buildRenderPlan(p);
    expect(planA.segments[0]?.assetId).toBe("a");
    const cut = switchMulticamAngle(p, mainId, clipId, activeB);
    const planB = buildRenderPlan(cut);
    expect(planB.segments[0]?.assetId).toBe("b");
    expect(planB.segments[0]?.startTicks).toBe(planA.segments[0]?.startTicks);
    expect(planB.segments[0]?.sourceInTicks).toBe(5000);
    expect(planB.segments[0]?.multicam?.angleCount).toBe(2);
    expect(renderPlanToEDL(planB)).toContain("cam Cam B");
    expect(hashRenderPlan(planA)).not.toBe(hashRenderPlan(planB));
    // Preview agrees: same layer, angle bytes, angle source time.
    const frame = composeFrame(cut, 1000, []);
    expect(frame.layers[0]?.assetId).toBe("b");
    expect(frame.layers[0]?.sourceTicks).toBe(5000 + 1000);
    const rendered = resolveRenderFrame(planB, 1000);
    expect(rendered.layers[0]?.assetId).toBe("b");
    expect(rendered.layers[0]?.sourceTicks).toBe(frame.layers[0]?.sourceTicks);
  });

  it("manages angles and rejects bad operations", () => {
    const { p, mainId, clipId } = multicamProject();
    expect(() => switchMulticamAngle(p, mainId, clipId, "ghost")).toThrow(EditorValidationError);
    const { project: added, angleId } = addMulticamAngle(p, mainId, clipId, { name: "Cam C" });
    expect(added.tracks.main.clips[0]?.multicam?.angles).toHaveLength(3);
    const removed = removeMulticamAngle(added, mainId, clipId, angleId);
    expect(removed.tracks.main.clips[0]?.multicam?.angles).toHaveLength(2);
    // Cannot drop below two angles.
    const two = removed.tracks.main.clips[0]?.multicam?.angles.map((a) => a.id) as string[];
    expect(() => removeMulticamAngle(removed, mainId, clipId, two[0] as string)).toThrow(EditorValidationError);
    // Audio lanes refuse multicam.
    const withAudio = addTrack(removed, { kind: "audio", name: "Au" });
    const audioId = withAudio.tracks.audio[0]?.id as string;
    const withAudioClip = addClip(
      withAudio,
      createClip({ trackId: audioId, name: "snd", start: 0, duration: 4000 }),
    );
    const audioClipId = withAudioClip.tracks.audio[0]?.clips[0]?.id as string;
    expect(() =>
      setMulticam(withAudioClip, audioId, audioClipId, createMulticamPayload([{ name: "a" }, { name: "b" }])),
    ).toThrow(EditorValidationError);
  });

  it("switches through the store with undo", () => {
    const store = createEditorStore(null);
    store.newProject("McStore");
    const mainId = store.getState().project?.tracks.main.id as string;
    store.addClip(createClip({ trackId: mainId, name: "mc", start: 0, duration: 8000 }));
    const clipId = store.getState().project?.tracks.main.clips[0]?.id as string;
    const payload = createMulticamPayload([
      { name: "A", assetId: "a" },
      { name: "B", assetId: "b" },
    ]);
    store.setMulticam(mainId, clipId, payload);
    const activeB = store.getState().project?.tracks.main.clips[0]?.multicam?.angles[1]?.id as string;
    store.switchMulticamAngle(mainId, clipId, activeB);
    expect(store.getState().project?.tracks.main.clips[0]?.multicam?.activeAngleId).toBe(activeB);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips[0]?.multicam?.activeAngleId).not.toBe(activeB);
  });

  it("round-trips through JSON with migration", () => {
    const { p } = multicamProject();
    const back = importProjectJSON(exportProjectJSON(p));
    expect(back.tracks.main.clips[0]?.multicam?.angles).toHaveLength(2);
    expect(validateProject(back)).toEqual([]);
  });
});

describe("motion tracking v1", () => {
  it("manages samples with validation", () => {
    const store = createEditorStore(null);
    store.newProject("TrackStore");
    const mainId = store.getState().project?.tracks.main.id as string;
    store.addClip(createClip({ trackId: mainId, name: "c", start: 0, duration: 8000 }));
    const clipId = store.getState().project?.tracks.main.clips[0]?.id as string;
    store.addMotionTrack(mainId, clipId, "Face");
    // Absolute ticks in, clip-relative storage.
    store.addTrackSample(mainId, clipId, 1000, 10, 20);
    store.addTrackSample(mainId, clipId, 3000, 30, 40);
    const clip = store.getState().project?.tracks.main.clips[0];
    expect(clip?.tracking?.samples.map((s) => s.time)).toEqual([1000, 3000]);
    expect(clip?.tracking?.source).toBe("manual");
    store.removeTrackSample(mainId, clipId, 1000);
    expect(store.getState().project?.tracks.main.clips[0]?.tracking?.samples).toHaveLength(1);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips[0]?.tracking?.samples).toHaveLength(2);
  });

  it("bakes samples to x/y keyframes in one entry", () => {
    const store = createEditorStore(null);
    store.newProject("BakeStore");
    const mainId = store.getState().project?.tracks.main.id as string;
    store.addClip(createClip({ trackId: mainId, name: "c", start: 0, duration: 8000 }));
    const clipId = store.getState().project?.tracks.main.clips[0]?.id as string;
    store.addMotionTrack(mainId, clipId);
    store.addTrackSample(mainId, clipId, 0, 5, 6);
    store.addTrackSample(mainId, clipId, 4000, 15, 16);
    store.bakeTracking(mainId, clipId);
    const clip = store.getState().project?.tracks.main.clips[0];
    expect(clip?.keyframes?.x?.map((k) => k.value)).toEqual([5, 15]);
    expect(clip?.keyframes?.y?.map((k) => k.value)).toEqual([6, 16]);
    expect(clip?.tracking?.samples).toHaveLength(2);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips[0]?.keyframes?.x).toBeUndefined();
  });

  it("creates tracks with defaults", () => {
    expect(createMotionTrack().source).toBe("manual");
    expect(createMotionTrack("  ").name).toBe("Track 1");
  });
});
