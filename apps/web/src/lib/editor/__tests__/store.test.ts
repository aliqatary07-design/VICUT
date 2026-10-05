import { describe, expect, it } from "vitest";
import { createEditorStore } from "../store.ts";
import { createClip } from "../project.ts";

describe("editor/store", () => {
  it("creates projects and notifies subscribers", () => {
    const store = createEditorStore(null);
    let notifications = 0;
    store.subscribe(() => {
      notifications += 1;
    });
    const p = store.newProject("Hello");
    expect(p.name).toBe("Hello");
    expect(store.getState().project?.id).toBe(p.id);
    expect(notifications).toBeGreaterThan(0);
  });

  it("adds and removes clips via the store", () => {
    const store = createEditorStore(null);
    const p = store.newProject("Demo");
    store.addClip(
      createClip({ trackId: p.tracks.main.id, name: "a", start: 0, duration: 4_000 }) as never,
    );
    const afterAdd = store.getState().project;
    expect(afterAdd?.tracks.main.clips).toHaveLength(1);
    const clipId = afterAdd?.tracks.main.clips[0].id as string;
    store.removeClip(p.tracks.main.id, clipId);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(0);
  });
});
