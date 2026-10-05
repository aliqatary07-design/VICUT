import { describe, expect, it } from "vitest";
import { COMMAND_IDS, EDITOR_COMMANDS, formatShortcut } from "../commands.ts";
import { createHistory } from "../history.ts";
import {
  addClip,
  addMarker,
  createClip,
  createProject,
  getMarkers,
  nextMarker,
  prevMarker,
  removeMarker,
  renameMarker,
  validateProject,
} from "../project.ts";
import { editPoints, nextEditPoint, prevEditPoint } from "../timeline.ts";
import { createEditorStore } from "../store.ts";
import { EditorValidationError } from "../types.ts";

function twoClipStore() {
  const store = createEditorStore(null);
  store.newProject("Workflow");
  const mainId = store.getState().project?.tracks.main.id as string;
  store.addClip(createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  store.addClip(createClip({ trackId: mainId, name: "b", start: 8000, duration: 4000 }));
  const ids = (store.getState().project?.tracks.main.clips ?? []).map((c) => c.id);
  return { store, mainId, ids };
}

describe("clipboard", () => {
  it("copies lanes + offsets and pastes at the playhead", () => {
    const { store, mainId, ids } = twoClipStore();
    store.selectClips(ids);
    expect(store.copySelection()).toBe(2);
    expect(store.canPaste()).toBe(true);
    expect(store.clipboardCount()).toBe(2);
    store.setPlayhead(20000);
    store.pasteClipboard();
    const clips = store.getState().project?.tracks.main.clips ?? [];
    // Originals at 0/8000, pastes at 20000/28000 with fresh ids.
    expect(clips.map((c) => c.start).sort((a, b) => a - b)).toEqual([0, 8000, 20000, 28000]);
    const pasted = clips.filter((c) => c.start >= 20000);
    expect(new Set(pasted.map((c) => c.id)).size).toBe(2);
    expect(pasted.every((c) => !ids.includes(c.id))).toBe(true);
    expect(pasted.every((c) => c.assetId === undefined || typeof c.assetId === "string")).toBe(true);
    // Pasted clips become the selection; one undo removes both.
    expect(store.getDocSnapshot().selectedClipIds).toHaveLength(2);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(2);
    void mainId;
  });

  it("paste is all-or-nothing on blocked lanes", () => {
    const { store, mainId, ids } = twoClipStore();
    store.selectClips(ids);
    store.copySelection();
    // Wall off the paste target: fill 20000..28000 first.
    store.addClip(createClip({ trackId: mainId, name: "wall", start: 20000, duration: 8000 }));
    store.setPlayhead(20000);
    expect(() => store.pasteClipboard()).toThrow(EditorValidationError);
    // Nothing applied: still 3 clips (a, b, wall).
    expect(store.getState().project?.tracks.main.clips).toHaveLength(3);
  });

  it("falls back when the source lane is gone", () => {
    const store = createEditorStore(null);
    store.newProject("Lanes");
    store.addTrack({ kind: "overlay", name: "Ov" });
    const ovId = store.getState().project?.tracks.overlay[0].id as string;
    store.addClip(createClip({ trackId: ovId, name: "o", start: 0, duration: 4000 }));
    const oid = store.getState().project?.tracks.overlay[0].clips[0].id as string;
    store.selectClip(oid);
    store.copySelection();
    store.removeTrack(ovId);
    store.setPlayhead(12000);
    store.pasteClipboard();
    // Overlay is gone: video falls back to main.
    const main = store.getState().project?.tracks.main.clips ?? [];
    expect(main.map((c) => c.start)).toEqual([12000]);
  });

  it("cuts as copy plus single-entry delete", () => {
    const { store, ids } = twoClipStore();
    store.selectClips([ids[0]]);
    expect(store.cutSelection()).toBe(1);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(1);
    store.setPlayhead(20000);
    store.pasteClipboard();
    // Cut 1, pasted 1: back to 2 clips; the paste is the selection now.
    expect(store.getState().project?.tracks.main.clips).toHaveLength(2);
    expect(store.cutSelection()).toBe(1);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(1);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(2);
  });

  it("duplicates right after the selection end", () => {
    const { store, ids } = twoClipStore();
    store.selectClips(ids);
    store.duplicateSelection();
    const clips = store.getState().project?.tracks.main.clips ?? [];
    // Selection spans 0..12000: clones land at 12000/20000.
    expect(clips.map((c) => c.start).sort((a, b) => a - b)).toEqual([0, 8000, 12000, 20000]);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(2);
  });

  it("empty clipboard refuses, empty copy is a no-op", () => {
    const { store } = twoClipStore();
    store.clearSelection();
    expect(store.canPaste()).toBe(false);
    expect(store.copySelection()).toBe(0);
    expect(() => store.pasteClipboard()).toThrow(/empty/);
    expect(() => store.duplicateSelection()).toThrow(/nothing selected/);
  });
});

describe("markers", () => {
  it("adds/removes/renames with validation", () => {
    let p = createProject({ name: "Marks" });
    let added = addMarker(p, { time: 8000 });
    p = added.project;
    expect(getMarkers(p).map((m) => m.name)).toEqual(["Marker 1"]);
    // Blank names fall back to the auto-name (mirrors the Rust core).
    added = addMarker(p, { time: 2000, name: "  " });
    expect(added.id).toBeTruthy();
    p = added.project;
    expect(getMarkers(p).map((m) => m.time)).toEqual([2000, 8000]);
    expect(() => addMarker(p, { time: -1 })).toThrow(EditorValidationError);
    expect(() => addMarker(p, { time: 0, name: "x".repeat(121) })).toThrow(EditorValidationError);
    p = renameMarker(p, added.id, "Start");
    expect(getMarkers(p).find((m) => m.id === added.id)?.name).toBe("Start");
    expect(() => renameMarker(p, added.id, "  ")).toThrow(EditorValidationError);
    p = removeMarker(p, added.id);
    expect(getMarkers(p)).toHaveLength(1);
    expect(() => removeMarker(p, "ghost")).toThrow(EditorValidationError);
  });

  it("navigates prev/next strictly", () => {
    let p = createProject({ name: "Nav" });
    for (const t of [4000, 8000, 16000]) p = addMarker(p, { time: t }).project;
    expect(prevMarker(p, 8000)?.time).toBe(4000);
    expect(prevMarker(p, 4000)).toBeUndefined();
    expect(nextMarker(p, 8000)?.time).toBe(16000);
    expect(nextMarker(p, 16000)).toBeUndefined();
  });

  it("validates marker docs and round-trips", () => {
    let p = createProject({ name: "Doc" });
    p = addMarker(p, { time: 1000, name: "A" }).project;
    expect(validateProject(p)).toEqual([]);
    const bad = { ...p, markers: [{ id: "x", time: -5, name: "bad" }] };
    expect(validateProject(bad).some((i) => i.code === "INVALID_MARKER")).toBe(true);
    const dup = { ...p, markers: [...getMarkers(p), ...getMarkers(p)] };
    expect(validateProject(dup).some((i) => i.code === "DUPLICATE_ID")).toBe(true);
  });

  it("store marker ops are journaled", () => {
    const { store } = twoClipStore();
    const id = store.addMarker("Intro", 4000);
    expect(store.listMarkers().map((m) => m.id)).toEqual([id]);
    store.renameMarker(id, "Start");
    expect(store.listMarkers()[0].name).toBe("Start");
    expect(store.undo()).toBe(true);
    expect(store.listMarkers()[0].name).toBe("Intro");
    store.removeMarker(id);
    expect(store.listMarkers()).toEqual([]);
    expect(store.undo()).toBe(true);
    expect(store.listMarkers()).toHaveLength(1);
  });
});

describe("edit points", () => {
  it("finds nearest boundaries", () => {
    let p = createProject({ name: "Edits" });
    const mainId = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: mainId, name: "a", start: 4000, duration: 4000 }));
    p = addClip(p, createClip({ trackId: mainId, name: "b", start: 12000, duration: 4000 }));
    expect(editPoints(p)).toEqual([4000, 8000, 12000, 16000]);
    expect(prevEditPoint(p, 8000)).toBe(4000);
    expect(prevEditPoint(p, 4000)).toBeUndefined();
    expect(nextEditPoint(p, 8000)).toBe(12000);
    expect(nextEditPoint(p, 16000)).toBeUndefined();
    expect(editPoints(createProject({ name: "Empty" }))).toEqual([]);
  });
});

describe("undo grouping", () => {
  it("coalesces same-key commits inside the window", () => {
    let now = 1000;
    const h = createHistory<number>(0);
    h.commit(1, { coalesceKey: "fx", now: () => now });
    now += 200;
    h.commit(2, { coalesceKey: "fx", now: () => now });
    now += 200;
    h.commit(3, { coalesceKey: "fx", now: () => now });
    expect(h.depth().past).toBe(1);
    expect(h.undo()).toBe(0);
    expect(h.redo()).toBe(3);
  });

  it("separates keys and expires windows", () => {
    let now = 0;
    const h = createHistory<number>(0);
    h.commit(1, { coalesceKey: "a", now: () => now });
    h.commit(2, { coalesceKey: "b", now: () => now });
    expect(h.depth().past).toBe(2);
    now += 5000;
    h.commit(3, { coalesceKey: "b", coalesceWindowMs: 1000, now: () => now });
    expect(h.depth().past).toBe(3);
    // Plain commits still push and reset coalescing.
    h.commit(4, { now: () => now });
    expect(h.depth().past).toBe(4);
  });

  it("clears redo on coalesced edits", () => {
    let now = 0;
    const h = createHistory<number>(0);
    h.commit(1, { coalesceKey: "fx", now: () => now });
    h.undo();
    now += 10;
    h.commit(2, { coalesceKey: "fx", now: () => now });
    expect(h.canRedo()).toBe(false);
    // MISSION 38 — coalescing never spans an undo boundary: the post-undo
    // commit is a fresh entry (past=[0]), so undo returns to the undone state
    // instead of staying stuck at the coalesced value.
    expect(h.undo()).toBe(0);
  });

  it("slider drags undo in one step", () => {
    const { store, mainId, ids } = twoClipStore();
    store.addEffect(mainId, ids[0], "blur");
    const effectId = store.getState().project?.tracks.main.clips[0].effects?.[0].id as string;
    store.setEffectAmount(mainId, ids[0], effectId, 4);
    store.setEffectAmount(mainId, ids[0], effectId, 8);
    store.setEffectAmount(mainId, ids[0], effectId, 12);
    expect(store.undo()).toBe(true);
    const amount = store.getState().project?.tracks.main.clips[0].effects?.[0].amount;
    expect(amount).toBe(0);
    expect(store.redo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips[0].effects?.[0].amount).toBe(12);
  });

  it("trim previews do not journal; release journals once", () => {
    const { store, mainId, ids } = twoClipStore();
    // Snap off: this test covers journaling, not snap targeting.
    store.setSnap(false);
    store.trimClipStartRaw(mainId, ids[0], 1000);
    store.trimClipStartRaw(mainId, ids[0], 2000);
    const clips = () => store.getState().project?.tracks.main.clips ?? [];
    expect(clips()[0].start).toBe(2000);
    store.trimClipStart(mainId, ids[0], 3000);
    expect(clips()[0].start).toBe(3000);
    expect(store.undo()).toBe(true);
    // One undo returns past the committed trim AND the raw previews.
    expect(clips()[0].start).toBe(0);
  });
});

describe("command map", () => {
  it("documents every workflow feature", () => {
    const ids = new Set(EDITOR_COMMANDS.map((c) => c.id));
    for (const required of [
      "play-pause",
      "step-back",
      "step-forward",
      "prev-edit",
      "next-edit",
      "delete-selection",
      "clear-selection",
      "select-all",
      "split-at-playhead",
      "copy",
      "cut",
      "paste",
      "duplicate",
      "add-marker",
      "prev-marker",
      "next-marker",
      "undo",
      "redo",
      "toggle-help",
    ] as const) {
      expect(ids.has(required)).toBe(true);
    }
    // Mission 24: palette/menu-only commands use keys: [] and stay
    // keyboard-operable via the palette (Ctrl+K).
    expect(EDITOR_COMMANDS.every((c) => Array.isArray(c.keys) && c.title && c.hint)).toBe(true);
    expect(EDITOR_COMMANDS.some((c) => c.keys.length === 0)).toBe(true);
    expect(formatShortcut(["Ctrl", "C"])).toBe("Ctrl + C");
    // No duplicate ids.
    expect(EDITOR_COMMANDS.length).toBe(ids.size);
    expect(COMMAND_IDS.has("paste")).toBe(true);
  });
});

describe("effects on locked lanes still guard", () => {
  it("rejects effect edits on locked tracks", () => {
    const { store, mainId, ids } = twoClipStore();
    store.addEffect(mainId, ids[0], "blur");
    store.setTrackFlags(mainId, { locked: true });
    const effectId = store.getState().project?.tracks.main.clips[0].effects?.[0].id as string;
    expect(() => store.setEffectAmount(mainId, ids[0], effectId, 5)).toThrow(EditorValidationError);
    expect(() => store.addEffect(mainId, ids[0], "blur")).toThrow(EditorValidationError);
  });
});
