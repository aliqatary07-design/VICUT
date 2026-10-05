/**
 * Phase 2 verification — plain Node 26, zero npm dependencies.
 * Run: node scripts/verify-phase2.mjs
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const types = await import(editorUrl("types.ts"));
const projectApi = await import(editorUrl("project.ts"));
const historyApi = await import(editorUrl("history.ts"));
const persistenceApi = await import(editorUrl("persistence.ts"));
const audioApi = await import(editorUrl("audio.ts"));
const animaticApi = await import(editorUrl("export-webm.ts"));
const storeApi = await import(editorUrl("store.ts"));

let passed = 0;
function check(name, fn) {
  fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

// --- cross-track moves ---
check("cross-track move video lanes", () => {
  let p = projectApi.createProject({ name: "X" });
  p = projectApi.addTrack(p, { kind: "overlay", name: "Overlay" });
  const mainId = p.tracks.main.id;
  const overlayId = p.tracks.overlay[0].id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  const clipId = p.tracks.main.clips[0].id;
  const next = projectApi.moveClipToTrack(p, mainId, clipId, overlayId);
  assert.equal(next.tracks.main.clips.length, 0);
  assert.equal(next.tracks.overlay[0].clips[0].trackId, overlayId);
});

check("cross-track rejects audio mixing", () => {
  let p = projectApi.createProject({ name: "X" });
  p = projectApi.addTrack(p, { kind: "audio", name: "Audio" });
  const mainId = p.tracks.main.id;
  const audioId = p.tracks.audio[0].id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  const clipId = p.tracks.main.clips[0].id;
  assert.throws(
    () => projectApi.moveClipToTrack(p, mainId, clipId, audioId),
    types.EditorValidationError,
  );
});

// --- undo/redo ---
check("history journal", () => {
  const h = historyApi.createHistory(0);
  h.commit(1);
  h.commit(2);
  assert.equal(h.undo(), 1);
  assert.equal(h.redo(), 2);
  h.commit(3);
  assert.equal(h.canRedo(), false);
});

check("store undo/redo", () => {
  const store = storeApi.createEditorStore(null);
  const p = store.newProject("U");
  store.addClip(projectApi.createClip({ trackId: p.tracks.main.id, name: "a", start: 0, duration: 4000 }));
  assert.equal(store.getState().project.tracks.main.clips.length, 1);
  assert.equal(store.undo(), true);
  assert.equal(store.getState().project.tracks.main.clips.length, 0);
  assert.equal(store.redo(), true);
  assert.equal(store.getState().project.tracks.main.clips.length, 1);
});

// --- persistence ---
check("indexedDB unavailable in Node, sync cache works", () => {
  assert.equal(persistenceApi.isIndexedDBAvailable(), false);
  persistenceApi.__clearMemoryBackend();
  const p = projectApi.createProject({ name: "P" });
  persistenceApi.saveProjectLocal(p);
  assert.equal(persistenceApi.loadProjectLocal(p.id).id, p.id);
});

check("asset meta drops blob urls", () => {
  const meta = persistenceApi.toStoredMeta({
    id: "a", name: "v.mp4", kind: "video", mimeType: "video/mp4",
    sizeBytes: 10, durationTicks: 0, objectUrl: "blob:xxx", createdAt: "t",
  });
  assert.ok(!("objectUrl" in meta));
});

// --- waveforms ---
check("waveform math", () => {
  assert.deepEqual(audioApi.computePeaks([], 3), [0, 0, 0]);
  assert.deepEqual(audioApi.normalizePeaks([0, 2, 4]), [0, 0.5, 1]);
  assert.deepEqual(audioApi.downsamplePeaks([0, 1, 0, 1], 2), [1, 1]);
  audioApi.setPeaks("a1", [0, 0.5]);
  assert.deepEqual(audioApi.getPeaks("a1"), [0, 1]);
});

// --- animatic ---
check("animatic frames", () => {
  let p = projectApi.createProject({ name: "Anim" });
  assert.equal(animaticApi.resolveAnimaticFrame(p, 0).empty, true);
  p = projectApi.addClip(p, projectApi.createClip({ trackId: p.tracks.main.id, name: "Intro", start: 0, duration: 120000 }));
  const f = animaticApi.resolveAnimaticFrame(p, 60000);
  assert.equal(f.label, "Intro");
  assert.equal(f.color, "#7c3aed");
});

// --- assetId link ---
check("placed clips link to asset", () => {
  const store = storeApi.createEditorStore(null);
  store.newProject("L");
  const asset = store.addAsset({ name: "v.mp4", mimeType: "video/mp4", sizeBytes: 100, durationTicks: 480_000 });
  store.placeAssetAtPlayhead(asset.id);
  assert.equal(store.getState().project.tracks.main.clips[0].assetId, asset.id);
});

console.log(`\nPhase 2 OK — ${passed} checks passed.`);
