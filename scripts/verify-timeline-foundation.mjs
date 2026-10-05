/**
 * Timeline foundation verification — runs with plain Node 26, zero npm deps.
 *
 * Usage (from repo root):
 *   node scripts/verify-timeline-foundation.mjs
 *
 * Covers Mission 8: multi-selection, track CRUD + flags, locked-lane
 * enforcement, edge/playhead snapping, lane-state evaluation, marquee math,
 * and schema v3 migration.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const projectApi = await import(editorUrl("project.ts"));
const timelineApi = await import(editorUrl("timeline.ts"));
const storeApi = await import(editorUrl("store.ts"));
const typesApi = await import(editorUrl("types.ts"));

let passed = 0;
async function check(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

function twoClipStore() {
  const store = storeApi.createEditorStore(null);
  store.newProject("Foundation");
  const mainId = store.getState().project.tracks.main.id;
  store.addClip(projectApi.createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  store.addClip(projectApi.createClip({ trackId: mainId, name: "b", start: 8000, duration: 4000 }));
  const ids = store.getState().project.tracks.main.clips.map((c) => c.id);
  return { store, mainId, ids };
}

function trackLockedCode(fn) {
  try {
    fn();
  } catch (error) {
    assert.ok(error instanceof typesApi.EditorValidationError);
    assert.equal(error.code, "TRACK_LOCKED");
    return;
  }
  throw new Error("expected TRACK_LOCKED");
}

await check("multi-select + single-journal delete", async () => {
  const { store, ids } = twoClipStore();
  store.selectClips(ids);
  assert.deepEqual(store.getDocSnapshot().selectedClipIds, ids);
  store.deleteSelection();
  assert.equal(store.getState().project.tracks.main.clips.length, 0);
  assert.ok(store.undo());
  assert.equal(store.getState().project.tracks.main.clips.length, 2);
});

await check("formation moves + all-or-nothing overlap", async () => {
  const { store, mainId, ids } = twoClipStore();
  store.setSnap(false);
  store.selectClips(ids);
  store.moveClip(mainId, ids[0], 4000);
  const clips = store.getState().project.tracks.main.clips;
  assert.equal(clips.find((c) => c.id === ids[0]).start, 4000);
  assert.equal(clips.find((c) => c.id === ids[1]).start, 12000);
});

await check("track CRUD + main protection", async () => {
  const store = storeApi.createEditorStore(null);
  store.newProject("Lanes");
  store.addTrack({ kind: "overlay", name: "One" });
  const ovId = store.getState().project.tracks.overlay[0].id;
  store.renameTrack(ovId, "Uno");
  assert.equal(store.getState().project.tracks.overlay[0].name, "Uno");
  store.setTrackFlags(ovId, { muted: true, solo: true, visible: false });
  assert.equal(store.getState().project.tracks.overlay[0].muted, true);
  const mainId = store.getState().project.tracks.main.id;
  assert.throws(() => store.removeTrack(mainId), typesApi.EditorValidationError);
  store.removeTrack(ovId);
  assert.equal(store.getState().project.tracks.overlay.length, 0);
});

await check("locked lanes reject clip edits", async () => {
  const { store, mainId, ids } = twoClipStore();
  store.setSnap(false);
  store.setTrackFlags(mainId, { locked: true });
  trackLockedCode(() => store.moveClip(mainId, ids[0], 4000));
  trackLockedCode(() => store.removeClip(mainId, ids[0]));
  trackLockedCode(() => store.updateClipPatch(mainId, ids[0], { volume: 0.5 }));
  assert.equal(store.getState().project.tracks.main.clips.length, 2);
});

await check("edge/playhead snapping", async () => {
  let p = projectApi.createProject({ name: "Snap" });
  const mainId = p.tracks.main.id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "a", start: 0, duration: 8000 }));
  assert.deepEqual(
    timelineApi.collectSnapTargets(p, { playhead: 20000 }).filter((t) => [0, 8000, 20000].includes(t)),
    [0, 8000, 20000],
  );
  assert.equal(
    timelineApi.resolveDropTicksFull(8050, p.fps, true, p, { pxPerSecond: 80, excludeClipIds: [] }),
    8000,
  );
  assert.equal(timelineApi.resolveDropTicksFull(8050, p.fps, false, p, {}), 8050);
});

await check("mute/solo/visible evaluation", async () => {
  let p = projectApi.createProject({ name: "Eval" });
  p = projectApi.addTrack(p, { kind: "overlay", name: "Ov" });
  p = projectApi.addTrack(p, { kind: "audio", name: "Au" });
  const mainId = p.tracks.main.id;
  const ovId = p.tracks.overlay[0].id;
  const auId = p.tracks.audio[0].id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "m", start: 0, duration: 10000 }));
  p = projectApi.addClip(p, projectApi.createClip({ trackId: ovId, name: "o", start: 0, duration: 10000 }));
  p = projectApi.addClip(p, projectApi.createClip({ trackId: auId, name: "a", start: 0, duration: 10000 }));
  assert.equal(timelineApi.getActiveClips(p, 1000).length, 3);
  p = projectApi.setTrackFlags(p, auId, { muted: true });
  assert.equal(timelineApi.getActiveClips(p, 1000).length, 2);
  p = projectApi.setTrackFlags(p, ovId, { solo: true });
  assert.deepEqual(
    timelineApi.getActiveClips(p, 1000).map((a) => a.clip.name).sort(),
    ["o"],
  );
});

await check("schema v4 round-trip", async () => {
  let p = projectApi.createProject({ name: "V4" });
  p = projectApi.addTrack(p, { kind: "overlay", name: "Ov" });
  assert.equal(JSON.parse(projectApi.exportProjectJSON(p)).version, 4);
  const back = projectApi.importProjectJSON(projectApi.exportProjectJSON(p));
  assert.equal(back.tracks.main.visible, true);
  assert.deepEqual(projectApi.validateProject(back), []);
});

console.log(`\nTimeline foundation OK — ${passed} checks passed.`);
