/**
 * Editing workflow verification — runs with plain Node 26, zero npm deps.
 *
 * Usage (from repo root):
 *   node scripts/verify-workflow.mjs
 *
 * Covers Mission 9: clipboard (copy/cut/paste/duplicate), markers, undo
 * grouping/coalescing, preview-vs-commit trims, edit-point navigation, and
 * the central command map.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const projectApi = await import(editorUrl("project.ts"));
const timelineApi = await import(editorUrl("timeline.ts"));
const storeApi = await import(editorUrl("store.ts"));
const historyApi = await import(editorUrl("history.ts"));
const commandsApi = await import(editorUrl("commands.ts"));
const typesApi = await import(editorUrl("types.ts"));

let passed = 0;
async function check(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

function twoClipStore() {
  const store = storeApi.createEditorStore(null);
  store.newProject("Workflow");
  const mainId = store.getState().project.tracks.main.id;
  store.addClip(projectApi.createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  store.addClip(projectApi.createClip({ trackId: mainId, name: "b", start: 8000, duration: 4000 }));
  const ids = store.getState().project.tracks.main.clips.map((c) => c.id);
  return { store, mainId, ids };
}

await check("copy/paste round-trips the formation", async () => {
  const { store, ids } = twoClipStore();
  store.selectClips(ids);
  assert.equal(store.copySelection(), 2);
  assert.ok(store.canPaste());
  store.setPlayhead(20000);
  store.pasteClipboard();
  const starts = store.getState().project.tracks.main.clips.map((c) => c.start).sort((a, b) => a - b);
  assert.deepEqual(starts, [0, 8000, 20000, 28000]);
  assert.ok(store.undo());
  assert.equal(store.getState().project.tracks.main.clips.length, 2);
});

await check("cut + duplicate are single journal entries", async () => {
  const cut = twoClipStore();
  cut.store.selectClips([cut.ids[0]]);
  assert.equal(cut.store.cutSelection(), 1);
  assert.equal(cut.store.getState().project.tracks.main.clips.length, 1);

  const dup = twoClipStore();
  dup.store.selectClips(dup.ids);
  dup.store.duplicateSelection();
  const starts = dup.store.getState().project.tracks.main.clips.map((c) => c.start).sort((a, b) => a - b);
  assert.deepEqual(starts, [0, 8000, 12000, 20000]);
  assert.ok(dup.store.undo());
  assert.equal(dup.store.getState().project.tracks.main.clips.length, 2);
});

await check("markers CRUD + navigation", async () => {
  let p = projectApi.createProject({ name: "Marks" });
  p = projectApi.addMarker(p, { time: 8000 }).project;
  p = projectApi.addMarker(p, { time: 2000, name: "Intro" }).project;
  assert.deepEqual(projectApi.getMarkers(p).map((m) => m.time), [2000, 8000]);
  assert.equal(projectApi.prevMarker(p, 8000).time, 4000 - 2000);
  assert.equal(projectApi.nextMarker(p, 2000).time, 8000);
  assert.equal(projectApi.prevMarker(p, 2000), undefined);
  assert.deepEqual(projectApi.validateProject(p), []);
  assert.throws(() => projectApi.addMarker(p, { time: -1 }), typesApi.EditorValidationError);
});

await check("coalescing groups slider-style bursts", async () => {
  let now = 1000;
  const h = historyApi.createHistory(0);
  h.commit(1, { coalesceKey: "fx", now: () => now });
  now += 100;
  h.commit(2, { coalesceKey: "fx", now: () => now });
  now += 100;
  h.commit(3, { coalesceKey: "fx", now: () => now });
  assert.equal(h.depth().past, 1);
  assert.equal(h.undo(), 0);
  assert.equal(h.redo(), 3);
});

await check("trim previews skip the journal; release journals once", async () => {
  const { store, mainId, ids } = twoClipStore();
  store.setSnap(false);
  store.trimClipStartRaw(mainId, ids[0], 1000);
  assert.equal(store.getState().project.tracks.main.clips[0].start, 1000);
  store.trimClipStart(mainId, ids[0], 2000);
  assert.ok(store.undo());
  assert.equal(store.getState().project.tracks.main.clips[0].start, 0);
});

await check("edit points navigate", async () => {
  let p = projectApi.createProject({ name: "Edits" });
  const mainId = p.tracks.main.id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "a", start: 4000, duration: 4000 }));
  assert.deepEqual(timelineApi.editPoints(p), [4000, 8000]);
  assert.equal(timelineApi.nextEditPoint(p, 0), 4000);
  assert.equal(timelineApi.prevEditPoint(p, 9000), 8000);
});

await check("command map covers the workflow", async () => {
  const ids = new Set(commandsApi.EDITOR_COMMANDS.map((c) => c.id));
  for (const required of ["play-pause", "step-back", "step-forward", "prev-edit", "next-edit",
    "delete-selection", "clear-selection", "select-all", "split-at-playhead", "copy", "cut",
    "paste", "duplicate", "add-marker", "prev-marker", "next-marker", "undo", "redo", "toggle-help"]) {
    assert.ok(ids.has(required), `missing command ${required}`);
  }
});

console.log(`\nWorkflow OK — ${passed} checks passed.`);
