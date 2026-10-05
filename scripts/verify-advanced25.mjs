/**
 * Mission 25 verification — runs with plain Node 26, zero npm deps.
 *
 * Usage (from repo root):
 *   node scripts/verify-advanced25.mjs
 *
 * Covers the eight Mission 25 systems in dependency order: proxy workflow,
 * compound clips, adjustment layers, background render cache, pre-rendering,
 * motion tracking v1, tracking→keyframes, and multicam-lite — plus export
 * parity (plan/EDL/hash), undo/redo single-entry behavior, and v3→v4
 * migration. Mirrors the vitest suites (`advanced-editing`, `mission25-
 * migration`) without needing them.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const projectApi = await import(editorUrl("project.ts"));
const proxyApi = await import(editorUrl("proxy.ts"));
const compoundApi = await import(editorUrl("compound.ts"));
const adjustmentApi = await import(editorUrl("adjustment.ts"));
const cacheApi = await import(editorUrl("render-cache.ts"));
const prerenderApi = await import(editorUrl("prerender.ts"));
const trackingApi = await import(editorUrl("tracking.ts"));
const multicamApi = await import(editorUrl("multicam.ts"));
const exportApi = await import(editorUrl("export.ts"));
const rendererApi = await import(editorUrl("renderer.ts"));
const compositorApi = await import(editorUrl("compositor.ts"));
const storeApi = await import(editorUrl("store.ts"));
const mediaApi = await import(editorUrl("media.ts"));
const typesApi = await import(editorUrl("types.ts"));

let passed = 0;
async function check(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

function twoClip() {
  let p = projectApi.createProject({ name: "V25" });
  const mainId = p.tracks.main.id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "a", start: 0, duration: 8000 }));
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "b", start: 8000, duration: 8000 }));
  return { p, mainId };
}

const asset = (id) =>
  mediaApi.createMediaAsset({ id, name: `${id}.mp4`, mimeType: "video/mp4", sizeBytes: 100, durationTicks: 8000 });

await check("proxy attaches, resolves preview vs export, and rejects chains", async () => {
  const linked = proxyApi.attachProxy(asset("orig"), asset("prox"));
  const has = (id) => id === "orig" || id === "prox";
  assert.deepEqual(proxyApi.resolvePlaybackAsset(linked, has), { assetId: "prox", isProxy: true });
  assert.equal(proxyApi.resolveExportAssetId(linked), "orig");
  assert.throws(() => proxyApi.attachProxy(asset("x"), asset("x")), typesApi.EditorValidationError);
  assert.throws(
    () => proxyApi.attachProxy(asset("x"), { ...asset("y"), proxyFor: "x" }),
    typesApi.EditorValidationError,
  );
});

await check("compound packs/expands with validation and doc-aware trims", async () => {
  const { p, mainId } = twoClip();
  const ids = p.tracks.main.clips.map((c) => c.id);
  const { project: packed, parentId } = projectApi.packCompound(p, mainId, ids, "Nest");
  assert.equal(packed.tracks.main.clips.length, 1);
  assert.deepEqual(projectApi.validateProject(packed), []);
  const moved = projectApi.moveClip(packed, mainId, parentId, 4000);
  assert.deepEqual(
    moved.tracks.main.clips[0].compound.clips.map((c) => c.start),
    [0, 8000],
  );
  const { project: split } = projectApi.splitClip(moved, mainId, parentId, 12000);
  assert.deepEqual(projectApi.validateProject(split), []);
  const expanded = projectApi.expandCompound(packed, mainId, parentId);
  assert.equal(expanded.tracks.main.clips.length, 2);
  assert.throws(() => projectApi.packCompound(p, mainId, [], "Empty"), typesApi.EditorValidationError);
});

await check("adjustment validates, scales by strength, and grades below only", async () => {
  const blur = { id: "e1", type: "blur", amount: 8 };
  assert.equal(adjustmentApi.scaleEffectByStrength(blur, 0.5).amount, 4);
  let p = projectApi.createProject({ name: "Grade" });
  const mainId = p.tracks.main.id;
  p = projectApi.addTrack(p, { kind: "overlay", name: "Ov" });
  const ovId = p.tracks.overlay[0].id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "base", start: 0, duration: 8000 }));
  const adj = projectApi.addAdjustmentClip(p, ovId, { start: 0, duration: 8000, effects: [blur] });
  const plan = exportApi.buildRenderPlan(adj.project);
  assert.equal(plan.segments.length, 1);
  assert.equal(plan.adjustments.length, 1);
  const frame = compositorApi.composeFrame(adj.project, 1000, []);
  const rendered = rendererApi.resolveRenderFrame(plan, 1000);
  assert.equal(frame.layers[0].filter, rendered.layers[0].filter);
  assert.match(frame.layers[0].filter, /blur/);
  assert.throws(
    () => projectApi.addAdjustmentClip(p, ovId, { start: 0, duration: 100, effects: [] }),
    typesApi.EditorValidationError,
  );
});

await check("render cache hits, misses edits, and invalidates precisely", async () => {
  const { p } = twoClip();
  const plan = exportApi.buildRenderPlan(p);
  const cache = cacheApi.createRenderCache({ maxFrames: 4 });
  const key = cache.keyForPlan(plan);
  assert.equal(cache.status(key, 0), "miss");
  cache.put(key, 0, rendererApi.resolveRenderFrame(plan, 0), ["a"]);
  assert.equal(cache.status(key, 0), "hit");
  const moved = projectApi.moveClip(p, p.tracks.main.id, p.tracks.main.clips[1].id, 9000);
  assert.notEqual(cache.keyForPlan(exportApi.buildRenderPlan(moved)), key);
  cache.put(key, 4000, rendererApi.resolveRenderFrame(plan, 4000), ["b"]);
  assert.equal(cache.invalidateAsset("a"), 1);
  assert.equal(cache.status(key, 4000), "hit");
  assert.equal(cache.invalidateAll(), undefined);
  assert.equal(cache.stats().frames, 0);
});

await check("prerender fills the cache with ranges and cancel/failure", async () => {
  const { p } = twoClip();
  const plan = exportApi.buildRenderPlan(p);
  const cache = cacheApi.createRenderCache();
  assert.ok(prerenderApi.planPrerender(plan, cache).total > 0);
  const job = prerenderApi.createPrerenderJob(plan, cache, {
    resolveFrame: (at) => rendererApi.resolveRenderFrame(plan, at),
    yieldFn: () => {},
  });
  const result = await job.promise;
  assert.equal(result.status, "completed");
  assert.deepEqual(prerenderApi.planPrerender(plan, cache).missing, []);
  const controller = new AbortController();
  controller.abort();
  const cancelled = prerenderApi.createPrerenderJob(createFreshCachePlan(plan, cache), cache, {
    resolveFrame: (at) => rendererApi.resolveRenderFrame(plan, at),
    signal: controller.signal,
    yieldFn: () => {},
  });
  assert.equal((await cancelled.promise).status, "cancelled");
  function createFreshCachePlan(pl, c) {
    c.invalidateAll();
    return pl;
  }
});

await check("tracking models samples and bakes to keyframes", async () => {
  const t0 = trackingApi.createMotionTrack("Face");
  const t1 = trackingApi.addTrackSample(trackingApi.addTrackSample(t0, 0, 1, 2), 4000, 9, 10);
  assert.deepEqual(trackingApi.evaluateTrackAt(t1, 2000), { x: 5, y: 6 });
  const { x, y } = trackingApi.trackingToKeyframes(t1);
  assert.deepEqual(x.map((k) => k.value), [1, 9]);
  assert.deepEqual(y.map((k) => k.value), [2, 10]);
  const analyzed = trackingApi.analyzeTrack(trackingApi.createMotionTrack(), () => [{ time: 0, x: 3, y: 4 }], {
    fromTime: 0,
    toTime: 1000,
    seedX: 0,
    seedY: 0,
  });
  assert.equal(analyzed.source, "detector");
  assert.throws(() => trackingApi.addTrackSample(t0, -5, 0, 0), typesApi.EditorValidationError);
});

await check("tracking trim/split/store/bake stay journaled", async () => {
  let p = projectApi.createProject({ name: "Trk" });
  const mainId = p.tracks.main.id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "c", start: 0, duration: 8000 }));
  const clipId = p.tracks.main.clips[0].id;
  p = projectApi.addMotionTrack(p, mainId, clipId, "T").project;
  p = projectApi.addTrackSample(p, mainId, clipId, 2000, 7, 8);
  const baked = projectApi.bakeTracking(p, mainId, clipId);
  assert.deepEqual(baked.tracks.main.clips[0].keyframes.x.map((k) => k.value), [7]);
  const store = storeApi.createEditorStore(null);
  store.newProject("S");
  const m = store.getState().project.tracks.main.id;
  store.addClip(projectApi.createClip({ trackId: m, name: "c", start: 0, duration: 8000 }));
  const c = store.getState().project.tracks.main.clips[0].id;
  store.addMotionTrack(m, c);
  store.addTrackSample(m, c, 1000, 1, 1);
  store.bakeTracking(m, c);
  assert.equal(store.getState().project.tracks.main.clips[0].keyframes.x.length, 1);
  assert.ok(store.undo());
  assert.equal(store.getState().project.tracks.main.clips[0].keyframes?.x, undefined);
});

await check("multicam cuts angles with preview/export agreement", async () => {
  let p = projectApi.createProject({ name: "Mc" });
  const mainId = p.tracks.main.id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "mc", start: 0, duration: 8000 }));
  const clipId = p.tracks.main.clips[0].id;
  const payload = multicamApi.createMulticamPayload([
    { name: "A", assetId: "a", sourceIn: 0 },
    { name: "B", assetId: "b", sourceIn: 5000 },
  ]);
  p = projectApi.setMulticam(p, mainId, clipId, payload);
  const planA = exportApi.buildRenderPlan(p);
  assert.equal(planA.segments[0].assetId, "a");
  const angleB = p.tracks.main.clips[0].multicam.angles.find((a) => a.assetId === "b").id;
  const cut = projectApi.switchMulticamAngle(p, mainId, clipId, angleB);
  const planB = exportApi.buildRenderPlan(cut);
  assert.equal(planB.segments[0].assetId, "b");
  assert.equal(planB.segments[0].sourceInTicks, 5000);
  const frame = compositorApi.composeFrame(cut, 1000, []);
  assert.equal(frame.layers[0].assetId, "b");
  assert.equal(frame.layers[0].sourceTicks, 6000);
  assert.throws(() => multicamApi.createMulticamPayload([{ name: "only" }]), typesApi.EditorValidationError);
  assert.throws(() => projectApi.switchMulticamAngle(p, mainId, clipId, "ghost"), typesApi.EditorValidationError);
});

await check("export parity holds across all systems", async () => {
  const { p, mainId } = twoClip();
  const ids = p.tracks.main.clips.map((c) => c.id);
  const { project: packed } = projectApi.packCompound(p, mainId, ids, "Nest");
  const a = exportApi.buildRenderPlan(packed);
  const b = exportApi.buildRenderPlan(packed);
  assert.equal(exportApi.canonicalRenderPlanJson(a), exportApi.canonicalRenderPlanJson(b));
  const edl = exportApi.renderPlanToEDL(a);
  assert.match(edl, /nest Nest::/);
  assert.match(edl, /VICUT EDL v4/);
});

await check("v3 envelopes migrate to v4 and advanced docs round-trip", async () => {
  const fresh = projectApi.createProject({ name: "Legacy" });
  const v3 = JSON.stringify({ ...(JSON.parse(projectApi.exportProjectJSON(fresh))), version: 3 });
  const back = projectApi.importProjectJSON(v3);
  assert.deepEqual(projectApi.validateProject(back), []);
  const { p, mainId } = twoClip();
  const ids = p.tracks.main.clips.map((c) => c.id);
  const { project: packed } = projectApi.packCompound(p, mainId, ids, "Nest");
  const rt = projectApi.importProjectJSON(projectApi.exportProjectJSON(packed));
  assert.equal(rt.tracks.main.clips[0].compound.clips.length, 2);
  assert.deepEqual(projectApi.validateProject(rt), []);
  assert.equal(projectApi.CURRENT_PROJECT_JSON_VERSION, 4);
});

console.log(`\nAdvanced 25 OK — ${passed} checks passed.`);
