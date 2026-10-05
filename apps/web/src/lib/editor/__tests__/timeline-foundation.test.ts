import { describe, expect, it } from "vitest";
import {
  addClip,
  addTrack,
  createClip,
  createProject,
  CURRENT_PROJECT_JSON_VERSION,
  exportProjectJSON,
  importProjectJSON,
  moveClips,
  removeClips,
  setTrackFlags,
  validateProject,
} from "../project.ts";
import {
  collectSnapTargets,
  getActiveClips,
  layoutTrack,
  resolveDropTicksFull,
  selectClipIdsInRange,
  snapTicksToTargets,
} from "../timeline.ts";
import { createEditorStore } from "../store.ts";
import { EditorValidationError } from "../types.ts";

function twoClipStore() {
  const store = createEditorStore(null);
  store.newProject("Foundation");
  const mainId = store.getState().project?.tracks.main.id as string;
  store.addClip(createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  store.addClip(createClip({ trackId: mainId, name: "b", start: 8000, duration: 4000 }));
  const clips = store.getState().project?.tracks.main.clips ?? [];
  return { store, mainId, ids: clips.map((c) => c.id) };
}

describe("selection model", () => {
  it("single / toggle / replace / clear with primary-last semantics", () => {
    const { store, ids } = twoClipStore();
    store.selectClip(ids[0]);
    expect(store.getState().selectedClipId).toBe(ids[0]);
    expect(store.getDocSnapshot().selectedClipIds).toEqual([ids[0]]);
    // Re-selecting the same id is a no-op for subscribers (covered by isolation).
    store.toggleClipSelection(ids[1]);
    expect(store.getDocSnapshot().selectedClipIds).toEqual([ids[0], ids[1]]);
    expect(store.getState().selectedClipId).toBe(ids[1]);
    store.toggleClipSelection(ids[0]);
    expect(store.getDocSnapshot().selectedClipIds).toEqual([ids[1]]);
    store.selectClips([ids[1], ids[0], ids[1]]);
    expect(store.getDocSnapshot().selectedClipIds).toEqual([ids[1], ids[0]]);
    store.clearSelection();
    expect(store.getDocSnapshot().selectedClipIds).toEqual([]);
    expect(store.getState().selectedClipId).toBeNull();
  });

  it("deletes the whole selection as one journal entry", () => {
    const { store, mainId, ids } = twoClipStore();
    store.selectClips(ids);
    store.deleteSelection();
    expect(store.getState().project?.tracks.main.clips).toHaveLength(0);
    expect(store.getDocSnapshot().selectedClipIds).toEqual([]);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(2);
    expect(store.redo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(0);
    void mainId;
  });

  it("delete with empty selection is a no-op", () => {
    const { store } = twoClipStore();
    store.clearSelection();
    const before = store.getState().project;
    store.deleteSelection();
    expect(store.getState().project).toBe(before);
  });
});

describe("formation moves", () => {
  it("moves multi-selections rigidly via the store", () => {
    const { store, mainId, ids } = twoClipStore();
    // Snap off: this test covers formation rigidity, not snap targeting.
    store.setSnap(false);
    store.selectClips(ids);
    // Grab "a" (at 0) and drag to 4000: both shift by +4000.
    store.moveClip(mainId, ids[0], 4000);
    const clips = store.getState().project?.tracks.main.clips ?? [];
    expect(clips.find((c) => c.id === ids[0])?.start).toBe(4000);
    expect(clips.find((c) => c.id === ids[1])?.start).toBe(12000);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips.find((c) => c.id === ids[1])?.start).toBe(8000);
  });

  it("rejects overlapping formations all-or-nothing", () => {
    let p = createProject({ name: "Formation" });
    const mainId = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
    p = addClip(p, createClip({ trackId: mainId, name: "b", start: 8000, duration: 4000 }));
    p = addClip(p, createClip({ trackId: mainId, name: "wall", start: 14000, duration: 4000 }));
    const [a, b] = p.tracks.main.clips;
    // Moving a→12000 shoves a (12000..16000) into the wall: nothing may apply.
    expect(() =>
      moveClips(p, [
        { trackId: mainId, clipId: a.id, newStart: 12000 },
        { trackId: mainId, clipId: b.id, newStart: 20000 },
      ]),
    ).toThrow(EditorValidationError);
    expect(p.tracks.main.clips[0].start).toBe(0);
    // Abutting is legal: a→4000, b→8000 keeps the formation clear of the wall.
    const next = moveClips(p, [
      { trackId: mainId, clipId: a.id, newStart: 4000 },
      { trackId: mainId, clipId: b.id, newStart: 8000 },
    ]);
    expect(next.tracks.main.clips.map((c) => c.start)).toEqual([4000, 8000, 14000]);
  });

  it("removes batches atomically", () => {
    let p = createProject({ name: "Batch" });
    const mainId = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
    const id = p.tracks.main.clips[0].id;
    expect(() =>
      removeClips(p, [
        { trackId: mainId, clipId: id },
        { trackId: mainId, clipId: "ghost" },
      ]),
    ).toThrow(EditorValidationError);
    expect(p.tracks.main.clips).toHaveLength(1);
  });
});

describe("track CRUD + flags", () => {
  it("adds, renames, reorders, and removes lanes", () => {
    const store = createEditorStore(null);
    store.newProject("Lanes");
    store.addTrack({ kind: "overlay", name: "One" });
    store.addTrack({ kind: "overlay", name: "Two" });
    const overlay = () => store.getState().project?.tracks.overlay ?? [];
    expect(overlay().map((t) => t.name)).toEqual(["One", "Two"]);
    store.renameTrack(overlay()[0].id, "Uno");
    expect(overlay()[0].name).toBe("Uno");
    expect(() => store.renameTrack(overlay()[0].id, "  ")).toThrow(EditorValidationError);
    store.moveTrack(overlay()[0].id, 1);
    expect(store.getState().project?.tracks.overlay.map((t) => t.name)).toEqual(["Two", "Uno"]);
    store.removeTrack(overlay()[1].id);
    expect(store.getState().project?.tracks.overlay).toHaveLength(1);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.overlay).toHaveLength(2);
  });

  it("protects the main track", () => {
    const store = createEditorStore(null);
    store.newProject("Main");
    const mainId = store.getState().project?.tracks.main.id as string;
    expect(() => store.removeTrack(mainId)).toThrow(EditorValidationError);
    expect(() => store.moveTrack(mainId, 1)).toThrow(EditorValidationError);
  });

  it("toggles mute/solo/lock/visibility", () => {
    const store = createEditorStore(null);
    store.newProject("Flags");
    store.addTrack({ kind: "audio", name: "Audio" });
    const audioId = store.getState().project?.tracks.audio[0].id as string;
    store.setTrackFlags(audioId, { muted: true, solo: true });
    const track = store.getState().project?.tracks.audio[0];
    expect(track?.muted).toBe(true);
    expect(track?.solo).toBe(true);
    store.setTrackFlags(audioId, { visible: false });
    expect(store.getState().project?.tracks.audio[0].visible).toBe(false);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.audio[0].visible).toBe(true);
  });
});

describe("locked lanes", () => {
  function expectTrackLocked(fn: () => unknown): void {
    try {
      fn();
    } catch (error) {
      expect(error).toBeInstanceOf(EditorValidationError);
      expect((error as EditorValidationError).code).toBe("TRACK_LOCKED");
      return;
    }
    expect.unreachable("expected TRACK_LOCKED");
  }

  it("rejects clip mutations with TRACK_LOCKED", () => {
    const { store, mainId, ids } = twoClipStore();
    // Snap off: lock enforcement is orthogonal to snap targeting.
    store.setSnap(false);
    store.setTrackFlags(mainId, { locked: true });
    expect(store.getState().project?.tracks.main.locked).toBe(true);
    expectTrackLocked(() => store.moveClip(mainId, ids[0], 4000));
    expectTrackLocked(() => store.trimClipEnd(mainId, ids[0], 2000));
    expectTrackLocked(() => store.splitClipAt(mainId, ids[0], 2000));
    expectTrackLocked(() => store.removeClip(mainId, ids[0]));
    expectTrackLocked(() => store.updateClipPatch(mainId, ids[0], { volume: 0.5 }));
    expect(store.getState().project?.tracks.main.clips).toHaveLength(2);
    // Non-destructive lane ops still work on locked tracks.
    store.renameTrack(mainId, "Main (locked)");
    expect(store.getState().project?.tracks.main.name).toBe("Main (locked)");
    store.setTrackFlags(mainId, { locked: false });
    store.moveClip(mainId, ids[0], 4000);
    expect(store.getState().project?.tracks.main.clips[0].start).toBe(4000);
  });

  it("locked lanes reject removal", () => {
    const store = createEditorStore(null);
    store.newProject("Lock");
    store.addTrack({ kind: "overlay", name: "Ov" });
    const ovId = store.getState().project?.tracks.overlay[0].id as string;
    store.setTrackFlags(ovId, { locked: true });
    expectTrackLocked(() => store.removeTrack(ovId));
  });
});

describe("snapping", () => {
  it("collects edges, zero, and playhead; honors excludes", () => {
    let p = createProject({ name: "Snap" });
    const mainId = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: mainId, name: "a", start: 4000, duration: 4000 }));
    p = addClip(p, createClip({ trackId: mainId, name: "b", start: 12000, duration: 4000 }));
    const targets = collectSnapTargets(p, { playhead: 20000 });
    expect(targets).toContain(0);
    expect(targets).toContain(4000);
    expect(targets).toContain(8000);
    expect(targets).toContain(12000);
    expect(targets).toContain(16000);
    expect(targets).toContain(20000);
    const clipId = p.tracks.main.clips[0].id;
    const pruned = collectSnapTargets(p, { excludeClipIds: [clipId] });
    expect(pruned).not.toContain(4000);
    expect(pruned).not.toContain(8000);
    expect(pruned).toContain(12000);
  });

  it("snaps within the radius, keeps raw outside", () => {
    expect(snapTicksToTargets(4050, [4000, 8000], 100)).toBe(4000);
    expect(snapTicksToTargets(4300, [4000, 8000], 100)).toBe(4300);
    expect(snapTicksToTargets(4000, [4000], 0)).toBe(4000);
  });

  it("full resolver prefers edges, falls back to frames, honors off", () => {
    let p = createProject({ name: "Full" });
    const mainId = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 8000 }));
    // 8050 is within the 8px radius at 80px/s (12000 ticks) of edge 8000.
    expect(
      resolveDropTicksFull(8050, p.fps, true, p, { pxPerSecond: 80, excludeClipIds: [] }),
    ).toBe(8000);
    // Open space falls back to the frame grid (30fps → 4000/tick).
    expect(
      resolveDropTicksFull(50000, p.fps, true, p, { pxPerSecond: 80, excludeClipIds: [] }),
    ).toBe(48000);
    // Snap off → raw.
    expect(resolveDropTicksFull(8050, p.fps, false, p, {})).toBe(8050);
    // Playhead is a target too.
    expect(
      resolveDropTicksFull(19900, p.fps, true, p, { pxPerSecond: 80, playhead: 20000 }),
    ).toBe(20000);
  });
});

describe("lane-state evaluation", () => {
  function evalProject() {
    let p = createProject({ name: "Eval" });
    p = addTrack(p, { kind: "overlay", name: "Ov" });
    p = addTrack(p, { kind: "audio", name: "Au" });
    const mainId = p.tracks.main.id;
    const ovId = p.tracks.overlay[0].id;
    const auId = p.tracks.audio[0].id;
    p = addClip(p, createClip({ trackId: mainId, name: "m", start: 0, duration: 10000 }));
    p = addClip(p, createClip({ trackId: ovId, name: "o", start: 0, duration: 10000 }));
    p = addClip(p, createClip({ trackId: auId, name: "a", start: 0, duration: 10000 }));
    return { p, mainId, ovId, auId };
  }

  it("evaluates everything by default", () => {
    const { p } = evalProject();
    expect(getActiveClips(p, 1000)).toHaveLength(3);
  });

  it("skips muted and hidden lanes", () => {
    let { p, auId, ovId } = evalProject();
    p = setTrackFlags(p, auId, { muted: true });
    expect(getActiveClips(p, 1000).map((a) => a.clip.name).sort()).toEqual(["m", "o"]);
    p = setTrackFlags(p, ovId, { visible: false });
    expect(getActiveClips(p, 1000).map((a) => a.clip.name)).toEqual(["m"]);
  });

  it("solos per kind-group without cross-talk", () => {
    let { p, ovId, auId } = evalProject();
    // Solo the overlay: main drops out, audio is unaffected.
    p = setTrackFlags(p, ovId, { solo: true });
    expect(getActiveClips(p, 1000).map((a) => a.clip.name).sort()).toEqual(["a", "o"]);
    // Solo the audio lane too: each group keeps only its soloed lanes.
    p = setTrackFlags(p, auId, { solo: true });
    expect(getActiveClips(p, 1000).map((a) => a.clip.name).sort()).toEqual(["a", "o"]);
    // Unsolo video: both video lanes return, audio still soloed to its lane.
    p = setTrackFlags(p, ovId, { solo: false });
    expect(getActiveClips(p, 1000)).toHaveLength(3);
  });

  it("treats legacy tracks without flags as visible and un-soloed", () => {
    const { p } = evalProject();
    const legacy = {
      ...p,
      tracks: {
        ...p.tracks,
        overlay: p.tracks.overlay.map((t) => {
          const { visible: _v, solo: _s, ...rest } = t;
          return rest;
        }),
      },
    };
    expect(validateProject(legacy as never)).toEqual([]);
    expect(getActiveClips(legacy as never, 1000)).toHaveLength(3);
  });
});

describe("marquee selection math", () => {
  it("selects clips intersecting the marquee span", () => {
    let p = createProject({ name: "Box" });
    const mainId = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
    p = addClip(p, createClip({ trackId: mainId, name: "b", start: 8000, duration: 4000 }));
    const layouts = layoutTrack(p.tracks.main, { pxPerSecond: 80 });
    // At 80px/s: "a" spans 0..2.67px, gap, "b" spans 5.33..8px.
    const [a, b] = p.tracks.main.clips;
    expect(selectClipIdsInRange(layouts, 0, 3)).toEqual([a.id]);
    expect(selectClipIdsInRange(layouts, 0, 10)).toEqual([a.id, b.id]);
    // Reversed drag direction works; gap span selects nothing.
    expect(selectClipIdsInRange(layouts, 10, 0)).toEqual([a.id, b.id]);
    expect(selectClipIdsInRange(layouts, 3, 5)).toEqual([]);
  });
});

describe("schema v4 migration", () => {
  it("exports v4 and migrates v2 docs with flag defaults", () => {
    let p = createProject({ name: "V4" });
    p = addTrack(p, { kind: "overlay", name: "Ov" });
    expect(JSON.parse(exportProjectJSON(p)).version).toBe(CURRENT_PROJECT_JSON_VERSION);
    expect(CURRENT_PROJECT_JSON_VERSION).toBe(4);
    // Strip Mission 8 flags to simulate a v2 envelope.
    const v2 = JSON.parse(exportProjectJSON(p)) as { version: number; project: never };
    v2.version = 2;
    const doc = v2.project as unknown as {
      tracks: { main: Record<string, unknown>; overlay: Record<string, unknown>[] };
    };
    delete doc.tracks.main.visible;
    delete doc.tracks.main.solo;
    delete doc.tracks.overlay[0].visible;
    delete doc.tracks.overlay[0].solo;
    const back = importProjectJSON(JSON.stringify(v2));
    expect(back.tracks.main.visible).toBe(true);
    expect(back.tracks.main.solo).toBe(false);
    expect(back.tracks.overlay[0].visible).toBe(true);
    expect(validateProject(back)).toEqual([]);
  });
});
