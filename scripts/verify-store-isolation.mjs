/**
 * Store isolation verification — runs with plain Node 26, zero npm dependencies.
 *
 * Usage (from repo root):
 *   node scripts/verify-store-isolation.mjs
 *
 * Proves Mission 2: high-frequency transport updates (scrubTo/setPlaying)
 * notify transport subscribers only — doc/bin/view panels stay silent —
 * while legacy full-state subscribers keep working. Also runs a small
 * transport burst benchmark.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const storeApi = await import(editorUrl("store.ts"));
const projectApi = await import(editorUrl("project.ts"));

let passed = 0;
function check(name, fn) {
  fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

check("transport burst notifies transport only", () => {
  const store = storeApi.createEditorStore(null);
  store.newProject("Bench");
  store.__resetNotifyCounts();
  const N = 600; // 10s of 60fps playback ticks
  const t0 = performance.now();
  for (let i = 0; i < N; i++) store.scrubTo(i * 2000);
  const dt = performance.now() - t0;
  const c = store.__getNotifyCounts();
  // Mission 23 — same-position scrubs are no-ops (first tick re-scrubs 0).
  assert.equal(c.transport, N - 1);
  assert.equal(c.doc, 0);
  assert.equal(c.bin, 0);
  assert.equal(c.view, 0);
  assert.equal(c.all, N - 1);
  console.log(
    `    transport burst: ${N} ticks in ${dt.toFixed(1)}ms (${Math.round((N / Math.max(dt, 0.01)) * 1000)} ticks/s), doc/bin/view = 0`,
  );
});

check("doc snapshot ref stable across transport ticks", () => {
  const store = storeApi.createEditorStore(null);
  store.newProject("Stable");
  const before = store.getDocSnapshot();
  for (let i = 0; i < 120; i++) store.scrubTo(i * 1000);
  assert.equal(store.getDocSnapshot() === before, true);
  assert.equal(store.getTransportSnapshot().playhead, 119000);
});

check("doc commits do not touch transport", () => {
  const store = storeApi.createEditorStore(null);
  const p = store.newProject("Doc");
  store.__resetNotifyCounts();
  const mainId = p.tracks.main.id;
  store.addClip(projectApi.createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  store.selectClip(null); // addClip selected the clip; deselecting changes doc again
  const c = store.__getNotifyCounts();
  assert.equal(c.doc, 2);
  assert.equal(c.transport, 0);
  assert.equal(c.bin, 0);
  assert.equal(c.view, 0);
});

check("bin/view updates are isolated", () => {
  const store = storeApi.createEditorStore(null);
  store.newProject("Slices");
  store.__resetNotifyCounts();
  store.addAsset({ name: "a.mp4", mimeType: "video/mp4", sizeBytes: 10 });
  store.setZoom(160);
  store.setSnap(false);
  const c = store.__getNotifyCounts();
  assert.equal(c.bin, 1);
  assert.equal(c.view, 2);
  assert.equal(c.doc, 0);
  assert.equal(c.transport, 0);
});

check("transport churn does not journal; undo still restores doc", () => {
  const store = storeApi.createEditorStore(null);
  const p = store.newProject("Journal");
  const mainId = p.tracks.main.id;
  store.addClip(projectApi.createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  for (let i = 0; i < 50; i++) store.scrubTo(i * 500);
  assert.equal(store.undo(), true);
  assert.equal(store.getState().project.tracks.main.clips.length, 0);
  assert.equal(store.redo(), true);
  assert.equal(store.getState().project.tracks.main.clips.length, 1);
});

console.log(`\nStore isolation OK — ${passed} checks passed.`);
