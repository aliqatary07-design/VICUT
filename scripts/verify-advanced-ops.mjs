/**
 * Advanced timeline operations verification — plain Node 26, zero npm deps.
 *
 * Usage (from repo root):
 *   node scripts/verify-advanced-ops.mjs
 *
 * Covers Mission 10: ripple delete/trim, roll, slip, slide, locked-lane
 * enforcement, speed-scaled source shifts, and single-entry undo.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const projectApi = await import(editorUrl("project.ts"));
const storeApi = await import(editorUrl("store.ts"));
const typesApi = await import(editorUrl("types.ts"));

let passed = 0;
async function check(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

function lane() {
  let p = projectApi.createProject({ name: "Ops" });
  const mainId = p.tracks.main.id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "b", start: 8000, duration: 4000 }));
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "c", start: 16000, duration: 4000 }));
  return { p, mainId, ids: p.tracks.main.clips.map((c) => c.id) };
}

function lockedCode(fn) {
  try {
    fn();
  } catch (error) {
    assert.ok(error instanceof typesApi.EditorValidationError);
    assert.equal(error.code, "TRACK_LOCKED");
    return;
  }
  throw new Error("expected TRACK_LOCKED");
}

await check("ripple delete closes gaps per lane", async () => {
  const { p, mainId, ids } = lane();
  const next = projectApi.rippleDelete(p, mainId, ids[0]);
  assert.deepEqual(next.tracks.main.clips.map((c) => c.start), [4000, 12000]);
  assert.deepEqual(projectApi.validateProject(next), []);
});

await check("ripple trims shift downstream", async () => {
  const { p, mainId, ids } = lane();
  const grown = projectApi.rippleTrimEnd(p, mainId, ids[1], 14000);
  assert.deepEqual(grown.tracks.main.clips.map((c) => c.start), [0, 8000, 18000]);
  const cut = projectApi.rippleTrimStart(p, mainId, ids[0], 1000);
  assert.deepEqual(cut.tracks.main.clips.map((c) => c.start), [0, 7000, 15000]);
  assert.equal(cut.tracks.main.clips[0].sourceIn, 1000);
});

await check("roll/slip/slide with speed scaling", async () => {
  const { p, mainId, ids } = lane();
  const slipped = projectApi.slipClip(p, mainId, ids[1], 4000);
  const rolled = projectApi.rollEdit(slipped, mainId, ids[0], 6000);
  const b = rolled.tracks.main.clips[1];
  assert.deepEqual([b.start, b.duration, b.sourceIn], [6000, 6000, 2000]);
  assert.throws(() => projectApi.rollEdit(p, mainId, ids[0], 6000), typesApi.EditorValidationError);

  let fast = projectApi.createProject({ name: "Fast" });
  const fm = fast.tracks.main.id;
  fast = projectApi.addClip(fast, projectApi.createClip({ trackId: fm, name: "f", start: 0, duration: 4000, speed: 2 }));
  const fid = fast.tracks.main.clips[0].id;
  assert.equal(projectApi.slipClip(fast, fm, fid, 1000).tracks.main.clips[0].sourceIn, 2000);
});

await check("slide compensates adjacent neighbors", async () => {
  let p = projectApi.createProject({ name: "Slide" });
  const mainId = p.tracks.main.id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "b", start: 4000, duration: 4000 }));
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "c", start: 8000, duration: 4000 }));
  const bid = p.tracks.main.clips[1].id;
  const next = projectApi.slideClip(p, mainId, bid, 1000);
  const [a, b, c] = next.tracks.main.clips;
  assert.deepEqual([a.start, a.duration], [0, 5000]);
  assert.deepEqual([b.start, b.duration, b.sourceIn], [5000, 4000, 1000]);
  assert.deepEqual([c.start, c.duration], [9000, 3000]);
  assert.throws(() => projectApi.slideClip(next, mainId, bid, 3000), typesApi.EditorValidationError);
});

await check("locks reject every advanced op", async () => {
  const { p, mainId, ids } = lane();
  const locked = projectApi.setTrackFlags(p, mainId, { locked: true });
  lockedCode(() => projectApi.rippleDelete(locked, mainId, ids[0]));
  lockedCode(() => projectApi.rippleTrimEnd(locked, mainId, ids[0], 2000));
  lockedCode(() => projectApi.slipClip(locked, mainId, ids[0], 10));
  lockedCode(() => projectApi.rollEdit(locked, mainId, ids[0], 2000));
  lockedCode(() => projectApi.slideClip(locked, mainId, ids[1], 100));
});

await check("store wrappers journal once and prune selection", async () => {
  const store = storeApi.createEditorStore(null);
  store.newProject("Wrap");
  store.setSnap(false);
  const mainId = store.getState().project.tracks.main.id;
  store.addClip(projectApi.createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  store.addClip(projectApi.createClip({ trackId: mainId, name: "b", start: 8000, duration: 4000 }));
  const ids = store.getState().project.tracks.main.clips.map((c) => c.id);
  store.selectClips(ids);
  store.rippleDelete(mainId, ids[0]);
  assert.deepEqual(store.getState().project.tracks.main.clips.map((c) => c.start), [4000]);
  assert.ok(store.undo());
  assert.equal(store.getState().project.tracks.main.clips.length, 2);
  store.slipClip(mainId, ids[1], 250);
  assert.ok(store.undo());
  assert.equal(store.getState().project.tracks.main.clips[1].sourceIn, 0);
});

console.log(`\nAdvanced ops OK — ${passed} checks passed.`);
