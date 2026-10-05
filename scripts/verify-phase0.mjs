/**
 * Phase 0 verification — runs with plain Node 26, zero npm dependencies.
 *
 * Usage (from repo root):
 *   node scripts/verify-phase0.mjs
 *
 * It imports the TS Editor API directly via Node type-stripping
 * and asserts the same invariants as the Rust tests + vitest tests.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const types = await import(editorUrl("types.ts"));
const time = await import(editorUrl("time.ts"));
const projectApi = await import(editorUrl("project.ts"));
const storeApi = await import(editorUrl("store.ts"));
const persistenceApi = await import(editorUrl("persistence.ts"));

let passed = 0;
function check(name, fn) {
  fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

// --- time ---
check("ticks-per-frame matches Rust", () => {
  const R = types.COMMON_RATES;
  assert.equal(time.ticksPerFrame(R.fps30), 4000);
  assert.equal(time.ticksPerFrame(R.fps29_97), 4004);
  assert.equal(time.ticksPerFrame(R.fps23_976), 5005);
  assert.equal(time.ticksPerFrame(R.fps24), 5000);
  assert.equal(time.ticksPerFrame(R.fps25), 4800);
  assert.equal(time.ticksPerFrame(R.fps60), 2000);
});

check("seconds <-> ticks", () => {
  assert.equal(time.secondsToTicks(1.5), 180000);
  assert.ok(Math.abs(time.ticksToSeconds(180000) - 1.5) < 1e-9);
});

check("snap + timecode", () => {
  const R = types.COMMON_RATES;
  assert.equal(time.snapToFrame(4001, R.fps30), 4000);
  assert.equal(time.formatTimecode(0, R.fps30), "00:00:00:00");
  assert.equal(time.formatTimecode(time.framesToTicks(90, R.fps30), R.fps30), "00:00:03:00");
});

// --- project ---
check("create project", () => {
  const p = projectApi.createProject({ name: "Demo" });
  assert.equal(p.name, "Demo");
  assert.equal(p.tracks.main.kind, "main");
  assert.equal(projectApi.getProjectDuration(p), 0);
});

check("reject empty name", () => {
  assert.throws(() => projectApi.createProject({ name: "  " }), types.EditorValidationError);
});

check("clips sorted + overlap rejected", () => {
  let p = projectApi.createProject({ name: "Demo" });
  const mainId = p.tracks.main.id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "c2", start: 4000, duration: 4000 }));
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "c1", start: 0, duration: 4000 }));
  assert.equal(p.tracks.main.clips[0].name, "c1");
  assert.throws(
    () => projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "c3", start: 2000, duration: 4000 })),
    types.EditorValidationError,
  );
});

check("JSON round-trip", () => {
  let p = projectApi.createProject({ name: "Demo" });
  p = projectApi.addClip(p, projectApi.createClip({ trackId: p.tracks.main.id, name: "a", start: 0, duration: 4000 }));
  const back = projectApi.importProjectJSON(projectApi.exportProjectJSON(p));
  assert.equal(back.id, p.id);
  assert.equal(back.tracks.main.clips.length, 1);
  assert.deepEqual(projectApi.validateProject(back), []);
});

// --- store ---
check("store notifies + add/remove", () => {
  const store = storeApi.createEditorStore(null);
  let n = 0;
  store.subscribe(() => n++);
  const p = store.newProject("Hello");
  assert.equal(store.getState().project.id, p.id);
  assert.ok(n > 0);
  store.addClip(projectApi.createClip({ trackId: p.tracks.main.id, name: "a", start: 0, duration: 4000 }));
  assert.equal(store.getState().project.tracks.main.clips.length, 1);
});

// --- persistence (memory fallback in Node) ---
check("persistence save/load", () => {
  persistenceApi.__clearMemoryBackend();
  const p = projectApi.createProject({ name: "Saved" });
  persistenceApi.saveProjectLocal(p);
  const loaded = persistenceApi.loadProjectLocal(p.id);
  assert.ok(loaded);
  assert.equal(loaded.id, p.id);
  assert.ok(persistenceApi.listProjectIds().includes(p.id));
});

console.log(`\nPhase 0 OK — ${passed} checks passed.`);
