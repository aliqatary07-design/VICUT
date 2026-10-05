import { describe, expect, it } from "vitest";
import { createHistory } from "../history.ts";
import { createEditorStore } from "../store.ts";
import { createClip } from "../project.ts";

describe("editor/history", () => {
  it("undoes and redoes generic snapshots", () => {
    const h = createHistory(0);
    h.commit(1);
    h.commit(2);
    expect(h.present()).toBe(2);
    expect(h.undo()).toBe(1);
    expect(h.undo()).toBe(0);
    expect(h.undo()).toBe(0);
    expect(h.redo()).toBe(1);
    h.commit(3);
    expect(h.canRedo()).toBe(false);
    expect(h.present()).toBe(3);
  });

  it("caps the journal", () => {
    const h = createHistory(0, 3);
    for (let i = 1; i <= 10; i++) h.commit(i);
    expect(h.depth().past).toBe(3);
  });

  it("resets branches", () => {
    const h = createHistory(0);
    h.commit(1);
    h.reset(9);
    expect(h.present()).toBe(9);
    expect(h.canUndo()).toBe(false);
  });
});

describe("editor/store undo", () => {
  it("undoes clip edits and respects new branches", () => {
    const store = createEditorStore(null);
    const p = store.newProject("Undo");
    expect(store.canUndo()).toBe(false);
    store.addClip(
      createClip({ trackId: p.tracks.main.id, name: "a", start: 0, duration: 4_000 }) as never,
    );
    expect(store.getState().project?.tracks.main.clips).toHaveLength(1);
    expect(store.canUndo()).toBe(true);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(0);
    expect(store.redo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(1);
    store.undo();
    store.addClip(
      createClip({ trackId: p.tracks.main.id, name: "b", start: 0, duration: 4_000 }) as never,
    );
    expect(store.canRedo()).toBe(false);
  });
});
