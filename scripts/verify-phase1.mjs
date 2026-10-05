/**
 * Phase 1 verification — plain Node 26, zero npm dependencies.
 * Run: node scripts/verify-phase1.mjs
 * (Run scripts/verify-phase0.mjs too — Phase 0 API must stay green.)
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const types = await import(editorUrl("types.ts"));
const projectApi = await import(editorUrl("project.ts"));
const mediaApi = await import(editorUrl("media.ts"));
const timelineApi = await import(editorUrl("timeline.ts"));
const playbackApi = await import(editorUrl("playback.ts"));
const exportApi = await import(editorUrl("export.ts"));
const storeApi = await import(editorUrl("store.ts"));

let passed = 0;
function check(name, fn) {
  fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

// --- project editing ---
check("move ok + overlap rejected", () => {
  let p = projectApi.createProject({ name: "P1" });
  const m = p.tracks.main.id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: m, name: "a", start: 0, duration: 8000 }));
  p = projectApi.addClip(p, projectApi.createClip({ trackId: m, name: "b", start: 12000, duration: 8000 }));
  const moved = projectApi.moveClip(p, m, p.tracks.main.clips[1].id, 8000);
  assert.equal(moved.tracks.main.clips[1].start, 8000);
  assert.throws(
    () => projectApi.moveClip(p, m, p.tracks.main.clips[0].id, 10000),
    types.EditorValidationError,
  );
});

check("trim adjusts sourceIn", () => {
  let p = projectApi.createProject({ name: "P1" });
  const m = p.tracks.main.id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: m, name: "a", start: 0, duration: 8000 }));
  const id = p.tracks.main.clips[0].id;
  const t = projectApi.trimClipStart(p, m, id, 2000);
  const c = t.tracks.main.clips[0];
  assert.equal(c.start, 2000);
  assert.equal(c.duration, 6000);
  assert.equal(c.sourceIn, 2000);
});

check("split creates halves", () => {
  let p = projectApi.createProject({ name: "P1" });
  const m = p.tracks.main.id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: m, name: "a", start: 0, duration: 8000 }));
  const { project: next, secondId } = projectApi.splitClip(p, m, p.tracks.main.clips[0].id, 3000);
  assert.equal(next.tracks.main.clips.length, 2);
  const s = next.tracks.main.clips.find((c) => c.id === secondId);
  assert.equal(s.start, 3000);
  assert.equal(s.duration, 5000);
});

check("updateClip validates", () => {
  let p = projectApi.createProject({ name: "P1" });
  const m = p.tracks.main.id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: m, name: "a", start: 0, duration: 8000 }));
  const id = p.tracks.main.clips[0].id;
  const next = projectApi.updateClip(p, m, id, { volume: 0.5 });
  assert.equal(next.tracks.main.clips[0].volume, 0.5);
  assert.throws(() => projectApi.updateClip(p, m, id, { volume: 9 }), types.EditorValidationError);
});

// --- media ---
check("media assets", () => {
  assert.equal(mediaApi.inferKind("video/mp4", "a.mp4"), "video");
  const img = mediaApi.createMediaAsset({ name: "p.png", mimeType: "image/png", sizeBytes: 10 });
  assert.equal(mediaApi.placementDuration(img), mediaApi.STILL_HOLD_TICKS);
  assert.equal(mediaApi.preferredLane(img), "main");
  assert.throws(
    () => mediaApi.createMediaAsset({ name: "a.zip", mimeType: "application/zip", sizeBytes: 5 }),
    types.EditorValidationError,
  );
});

// --- timeline ---
check("timeline scale + hit-test", () => {
  assert.equal(timelineApi.ticksToPx(120000, { pxPerSecond: 80 }), 80);
  assert.equal(timelineApi.pxToTicks(80, { pxPerSecond: 80 }), 120000);
  let p = projectApi.createProject({ name: "T" });
  p = projectApi.addClip(p, projectApi.createClip({ trackId: p.tracks.main.id, name: "a", start: 0, duration: 8000 }));
  assert.equal(timelineApi.getClipAtTime(p.tracks.main, 4000)?.name, "a");
  assert.equal(timelineApi.getActiveClips(p, 4000).length, 1);
});

// --- playback + export ---
check("playback math", () => {
  assert.equal(playbackApi.clampPlayhead(-5, 100), 0);
  assert.equal(playbackApi.stepFrame(0, types.COMMON_RATES.fps30, 1), 4000);
  assert.equal(playbackApi.advancePlayhead(0, 0.5), 60000);
});

check("render plan + EDL", () => {
  let p = projectApi.createProject({ name: "EDL" });
  p = projectApi.addClip(p, projectApi.createClip({ trackId: p.tracks.main.id, name: "a", start: 0, duration: 4000 }));
  const plan = exportApi.buildRenderPlan(p);
  assert.equal(plan.segments.length, 1);
  assert.ok(exportApi.renderPlanToEDL(plan).includes("VICUT EDL"));
});

// --- store phase 1 ---
check("store transport + assets + editing", () => {
  const store = storeApi.createEditorStore(null);
  const p = store.newProject("Story");
  assert.equal(store.getState().playhead, 0);
  store.setPlayhead(60000);
  assert.equal(store.getState().playhead, 60000);
  const asset = store.addAsset({ name: "v.mp4", mimeType: "video/mp4", sizeBytes: 100, durationTicks: 480_000 });
  store.placeAssetAtPlayhead(asset.id);
  const after = store.getState().project;
  assert.equal(after.tracks.main.clips.length, 1);
  const clipId = after.tracks.main.clips[0].id;
  store.moveClip(after.tracks.main.id, clipId, 0);
  store.splitClipAt(after.tracks.main.id, clipId, 240000);
  assert.equal(store.getState().project.tracks.main.clips.length, 2);
  store.setZoom(200);
  assert.equal(store.getState().pxPerSecond, 200);
});

console.log(`\nPhase 1 OK — ${passed} checks passed.`);
