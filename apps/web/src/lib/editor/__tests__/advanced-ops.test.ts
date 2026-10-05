import { describe, expect, it } from "vitest";
import {
  addClip,
  addTrack,
  createClip,
  createProject,
  rippleDelete,
  rippleTrimEnd,
  rippleTrimStart,
  rollEdit,
  setTrackFlags,
  slideClip,
  slipClip,
  validateProject,
} from "../project.ts";
import { createEditorStore } from "../store.ts";
import { EditorValidationError } from "../types.ts";

function laneProject() {
  let p = createProject({ name: "Ops" });
  const mainId = p.tracks.main.id;
  p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  p = addClip(p, createClip({ trackId: mainId, name: "b", start: 8000, duration: 4000 }));
  p = addClip(p, createClip({ trackId: mainId, name: "c", start: 16000, duration: 4000 }));
  const ids = p.tracks.main.clips.map((c) => c.id);
  return { p, mainId, ids };
}

function tightTriple() {
  let p = createProject({ name: "Tight" });
  const mainId = p.tracks.main.id;
  p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  p = addClip(p, createClip({ trackId: mainId, name: "b", start: 4000, duration: 4000 }));
  p = addClip(p, createClip({ trackId: mainId, name: "c", start: 8000, duration: 4000 }));
  const ids = p.tracks.main.clips.map((c) => c.id);
  return { p, mainId, ids };
}

function lockMain(p: ReturnType<typeof createProject>, mainId: string) {
  return setTrackFlags(p, mainId, { locked: true });
}

describe("ripple delete", () => {
  it("closes gaps, shifts downstream, leaves upstream", () => {
    const { p, mainId, ids } = laneProject();
    const next = rippleDelete(p, mainId, ids[0]);
    expect(next.tracks.main.clips.map((c) => c.start)).toEqual([4000, 12000]);
    expect(validateProject(next)).toEqual([]);
  });

  it("handles first/last/singleton boundaries", () => {
    const { p, mainId, ids } = laneProject();
    const tail = rippleDelete(p, mainId, ids[2]);
    expect(tail.tracks.main.clips.map((c) => c.start)).toEqual([0, 8000]);
    let solo = createProject({ name: "Solo" });
    const m = solo.tracks.main.id;
    solo = addClip(solo, createClip({ trackId: m, name: "only", start: 5000, duration: 1000 }));
    const emptied = rippleDelete(solo, m, solo.tracks.main.clips[0].id);
    expect(emptied.tracks.main.clips).toEqual([]);
  });

  it("is per-lane and rejects locked/missing lanes", () => {
    let { p, mainId } = laneProject();
    p = addTrack(p, { kind: "audio", name: "Au" });
    const auId = p.tracks.audio[0].id;
    p = addClip(p, createClip({ trackId: auId, name: "s", start: 2000, duration: 2000 }));
    const next = rippleDelete(p, mainId, p.tracks.main.clips[1].id);
    expect(next.tracks.main.clips.map((c) => c.start)).toEqual([0, 12000]);
    expect(next.tracks.audio[0].clips[0].start).toBe(2000);
    const locked = lockMain(p, mainId);
    expect(() => rippleDelete(locked, mainId, locked.tracks.main.clips[0].id)).toThrow(
      expect.objectContaining({ code: "TRACK_LOCKED" }) as never,
    );
    expect(() => rippleDelete(p, mainId, "ghost")).toThrow(EditorValidationError);
  });
});

describe("ripple trim", () => {
  it("extends/shortens ends with downstream shifts", () => {
    const { p, mainId, ids } = laneProject();
    const grown = rippleTrimEnd(p, mainId, ids[1], 14000);
    expect(grown.tracks.main.clips[1].duration).toBe(6000);
    expect(grown.tracks.main.clips.map((c) => c.start)).toEqual([0, 8000, 18000]);
    const shrunk = rippleTrimEnd(p, mainId, ids[0], 2000);
    expect(shrunk.tracks.main.clips.map((c) => c.start)).toEqual([0, 6000, 14000]);
    expect(validateProject(shrunk)).toEqual([]);
    // No-op returns the same doc.
    expect(rippleTrimEnd(p, mainId, ids[0], 4000)).toBe(p);
    expect(() => rippleTrimEnd(p, mainId, ids[0], 0)).toThrow(EditorValidationError);
  });

  it("trims starts with speed-scaled source shifts", () => {
    let { p, mainId, ids } = laneProject();
    // Head [0,1000) is cut: the clip keeps its timeline start, shortens by
    // delta, shifts source by delta*speed; downstream pulls left by delta.
    p = rippleTrimStart(p, mainId, ids[0], 1000);
    const a = p.tracks.main.clips[0];
    expect([a.start, a.duration, a.sourceIn]).toEqual([0, 3000, 1000]);
    expect(p.tracks.main.clips.map((c) => c.start)).toEqual([0, 7000, 15000]);
    // No-op at the current head returns the same doc.
    expect(rippleTrimStart(p, mainId, ids[0], 0)).toBe(p);
    // Speed-2 clip: timeline delta 500 shifts source by 1000.
    let fast = createProject({ name: "Fast" });
    const fm = fast.tracks.main.id;
    fast = addClip(
      fast,
      createClip({ trackId: fm, name: "f", start: 0, duration: 4000, speed: 2 }),
    );
    fast = addClip(fast, createClip({ trackId: fm, name: "g", start: 8000, duration: 1000 }));
    fast = rippleTrimStart(fast, fm, fast.tracks.main.clips[0].id, 500);
    expect(fast.tracks.main.clips[0].sourceIn).toBe(1000);
    expect(fast.tracks.main.clips.map((c) => c.start)).toEqual([0, 7500]);
    // Range violations reject.
    expect(() => rippleTrimStart(p, mainId, ids[0], 9000)).toThrow(EditorValidationError);
    expect(() => rippleTrimStart(p, mainId, ids[0], 4000)).toThrow(EditorValidationError);
  });
});

describe("roll edit", () => {
  it("moves shared boundaries across gaps and adjacency", () => {
    let { p, mainId, ids } = laneProject();
    // b needs source headroom for a leftward roll: slip it first.
    p = slipClip(p, mainId, ids[1], 4000);
    p = rollEdit(p, mainId, ids[0], 6000);
    const [a, b] = p.tracks.main.clips;
    expect([a.start, a.duration]).toEqual([0, 6000]);
    expect([b.start, b.duration, b.sourceIn]).toEqual([6000, 6000, 2000]);
    // Outer bounds preserved: c untouched, lane valid.
    expect(p.tracks.main.clips[2].start).toBe(16000);
    expect(validateProject(p)).toEqual([]);
    // Adjacent pair rolls identically.
    const tight = tightTriple();
    const tb = slipClip(tight.p, tight.mainId, tight.ids[1], 2000);
    const rolled = rollEdit(tb, tight.mainId, tight.ids[0], 3000);
    expect(rolled.tracks.main.clips[1].start).toBe(3000);
    expect(rolled.tracks.main.clips[1].sourceIn).toBe(1000);
  });

  it("rejects collapse, missing neighbors, floors, and locks", () => {
    const { p, mainId, ids } = laneProject();
    expect(() => rollEdit(p, mainId, ids[0], 0)).toThrow(EditorValidationError);
    expect(() => rollEdit(p, mainId, ids[0], 12000)).toThrow(EditorValidationError);
    expect(() => rollEdit(p, mainId, ids[0], 4000.5)).toThrow(EditorValidationError);
    expect(() => rollEdit(p, mainId, ids[2], 17000)).toThrow(EditorValidationError);
    // b has sourceIn 0: rolling its boundary left goes below zero.
    expect(() => rollEdit(p, mainId, ids[0], 6000)).toThrow(EditorValidationError);
    expect(() => rollEdit(lockMain(p, mainId), mainId, ids[0], 6000)).toThrow(
      expect.objectContaining({ code: "TRACK_LOCKED" }) as never,
    );
  });
});

describe("slip", () => {
  it("shifts source windows only", () => {
    const { p, mainId, ids } = laneProject();
    const slipped = slipClip(p, mainId, ids[1], 1000);
    const b = slipped.tracks.main.clips[1];
    expect([b.start, b.duration, b.sourceIn]).toEqual([8000, 4000, 1000]);
    expect(validateProject(slipped)).toEqual([]);
    expect(slipClip(p, mainId, ids[1], 0)).toBe(p);
    expect(() => slipClip(p, mainId, ids[1], -1)).toThrow(EditorValidationError);
    expect(() => slipClip(p, mainId, ids[1], 1.5)).toThrow(EditorValidationError);
    expect(() => slipClip(lockMain(p, mainId), mainId, ids[1], 100)).toThrow(
      EditorValidationError,
    );
  });

  it("scales source shifts by speed", () => {
    let p = createProject({ name: "Speed" });
    const m = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: m, name: "f", start: 0, duration: 4000, speed: 2 }));
    const id = p.tracks.main.clips[0].id;
    expect(slipClip(p, m, id, 1000).tracks.main.clips[0].sourceIn).toBe(2000);
    expect(slipClip(p, m, id, -0).tracks.main.clips[0].sourceIn).toBe(0);
  });
});

describe("slide", () => {
  it("compensates neighbors with a constant span", () => {
    const { p, mainId, ids } = tightTriple();
    const next = slideClip(p, mainId, ids[1], 1000);
    const [a, b, c] = next.tracks.main.clips;
    expect([a.start, a.duration]).toEqual([0, 5000]);
    expect([b.start, b.duration, b.sourceIn]).toEqual([5000, 4000, 1000]);
    expect([c.start, c.duration, c.sourceIn]).toEqual([9000, 3000, 1000]);
    expect(next.tracks.main.clips[2].start + next.tracks.main.clips[2].duration).toBe(12000);
    expect(validateProject(next)).toEqual([]);
    // Negative slides mirror.
    const back = slideClip(next, mainId, ids[1], -1000);
    expect(back.tracks.main.clips.map((x) => x.start)).toEqual([0, 4000, 8000]);
  });

  it("rejects gaps, collapse, floors, and locks", () => {
    const { p, mainId, ids } = laneProject();
    // Gapped lane: no adjacent pair around b.
    expect(() => slideClip(p, mainId, ids[1], 500)).toThrow(EditorValidationError);
    const tight = tightTriple();
    // +3000 would collapse c (4000 → 1000? no: 4000-3000=1000 >0; use +4000).
    expect(() => slideClip(tight.p, tight.mainId, tight.ids[1], 4000)).toThrow(
      EditorValidationError,
    );
    // b.sourceIn is 0: sliding left goes below zero.
    expect(() => slideClip(tight.p, tight.mainId, tight.ids[1], -100)).toThrow(
      EditorValidationError,
    );
    expect(slideClip(tight.p, tight.mainId, tight.ids[1], 0)).toBe(tight.p);
    expect(() =>
      slideClip(lockMain(tight.p, tight.mainId), tight.mainId, tight.ids[1], 500),
    ).toThrow(EditorValidationError);
  });
});

describe("store wrappers (single journal entries)", () => {
  function workflowStore() {
    const store = createEditorStore(null);
    store.newProject("Wrap");
    store.setSnap(false);
    const mainId = store.getState().project?.tracks.main.id as string;
    store.addClip(createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
    store.addClip(createClip({ trackId: mainId, name: "b", start: 8000, duration: 4000 }));
    const ids = (store.getState().project?.tracks.main.clips ?? []).map((c) => c.id);
    return { store, mainId, ids };
  }

  it("ripple delete prunes selection and undoes at once", () => {
    const { store, mainId, ids } = workflowStore();
    store.selectClips(ids);
    store.rippleDelete(mainId, ids[0]);
    expect(store.getState().project?.tracks.main.clips.map((c) => c.start)).toEqual([4000]);
    expect(store.getDocSnapshot().selectedClipIds).toEqual([ids[1]]);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(2);
  });

  it("ripple-deletes whole selections across lanes", () => {
    const { store, mainId, ids } = workflowStore();
    store.addTrack({ kind: "audio", name: "Au" });
    const auId = store.getState().project?.tracks.audio[0].id as string;
    store.addClip(createClip({ trackId: auId, name: "s", start: 1000, duration: 1000 }));
    const sid = store.getState().project?.tracks.audio[0].clips[0].id as string;
    store.selectClips([ids[0], sid]);
    store.rippleDeleteSelection();
    expect(store.getState().project?.tracks.main.clips.map((c) => c.start)).toEqual([4000]);
    expect(store.getState().project?.tracks.audio[0].clips).toEqual([]);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(2);
    expect(store.getState().project?.tracks.audio[0].clips).toHaveLength(1);
    void mainId;
  });

  it("roll/slip/slide/ripple-trim commit once and respect locks", () => {
    const { store, mainId, ids } = workflowStore();
    store.slipClip(mainId, ids[1], 500);
    expect(store.canUndo()).toBe(true);
    store.undo();
    store.slipClip(mainId, ids[1], 4000);
    store.rollEdit(mainId, ids[0], 6000);
    expect(store.getState().project?.tracks.main.clips[1].sourceIn).toBe(2000);
    store.rippleTrimEnd(mainId, ids[1], 14000);
    // b was 6000..12000 after the roll: extending to 14000 gives duration 8000.
    expect(store.getState().project?.tracks.main.clips[1].duration).toBe(8000);
    // Lane is now a[0..6000] b[6000..14000]: ripple-trim the head, then slide
    // needs a third adjacent clip — append one first.
    store.rippleTrimStart(mainId, ids[0], 1000);
    expect(store.getState().project?.tracks.main.clips[0].sourceIn).toBe(1000);
    expect(store.getState().project?.tracks.main.clips.map((c) => c.start)).toEqual([0, 5000]);
    store.addClip(createClip({ trackId: mainId, name: "c", start: 13000, duration: 4000 }));
    const allIds = (store.getState().project?.tracks.main.clips ?? []).map((c) => c.id);
    const bId = allIds[1];
    store.slideClip(mainId, bId, 500);
    const after = store.getState().project?.tracks.main.clips ?? [];
    expect(after.find((c) => c.id === bId)?.start).toBe(5500);
    expect(after.find((c) => c.id === bId)?.sourceIn).toBe(2500);
    store.setTrackFlags(mainId, { locked: true });
    expect(() => store.slipClip(mainId, ids[0], 10)).toThrow(EditorValidationError);
    expect(() => store.rippleDelete(mainId, ids[0])).toThrow(EditorValidationError);
  });
});
