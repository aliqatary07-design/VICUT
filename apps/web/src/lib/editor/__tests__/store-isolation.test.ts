import { describe, expect, it } from "vitest";
import { createClip } from "../project.ts";
import { createEditorStore } from "../store.ts";

function readyStore() {
  const store = createEditorStore(null);
  store.newProject("Isolation");
  store.__resetNotifyCounts();
  return store;
}

function counts(store: ReturnType<typeof createEditorStore>) {
  return store.__getNotifyCounts();
}

describe("store slice isolation", () => {
  it("transport updates notify transport listeners only", () => {
    const store = readyStore();
    const seen: string[] = [];
    store.subscribe(() => seen.push("all"));
    store.subscribeDoc(() => seen.push("doc"));
    store.subscribeTransport(() => seen.push("transport"));
    store.subscribeBin(() => seen.push("bin"));
    store.subscribeView(() => seen.push("view"));

    store.scrubTo(4000);
    store.setPlaying(true);
    store.setPlayhead(8000);
    store.togglePlay();

    const c = counts(store);
    expect(c.transport).toBe(4);
    expect(c.doc).toBe(0);
    expect(c.bin).toBe(0);
    expect(c.view).toBe(0);
    expect(c.all).toBe(4);
    expect(seen.filter((s) => s === "transport")).toHaveLength(4);
    expect(seen).not.toContain("doc");
    expect(seen).not.toContain("bin");
    expect(seen).not.toContain("view");
  });

  it("120 playback ticks cause zero doc/bin/view notifications", () => {
    const store = readyStore();
    for (let i = 0; i < 120; i++) store.scrubTo(i * 1000);
    const c = counts(store);
    // Mission 23 — same-position scrubs are no-ops (first tick re-scrubs 0).
    expect(c.transport).toBe(119);
    expect(c.doc).toBe(0);
    expect(c.bin).toBe(0);
    expect(c.view).toBe(0);
  });

  it("doc commits notify doc listeners only", () => {
    const store = readyStore();
    const mainId = store.getState().project?.tracks.main.id as string;
    store.addClip(createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
    // addClip selects the new clip; deselecting is a second doc change.
    // (Re-selecting the same id is a no-op and must not notify.)
    store.selectClip(null);
    const c = counts(store);
    expect(c.doc).toBe(2);
    expect(c.transport).toBe(0);
    expect(c.bin).toBe(0);
    expect(c.view).toBe(0);
  });

  it("bin and view updates are isolated", () => {
    const store = readyStore();
    store.addAsset({ name: "a.mp4", mimeType: "video/mp4", sizeBytes: 100 });
    store.setZoom(160);
    store.setSnap(false);
    const c = counts(store);
    expect(c.bin).toBe(1);
    expect(c.view).toBe(2);
    expect(c.doc).toBe(0);
    expect(c.transport).toBe(0);
  });

  it("undo/redo touch doc + transport + view and preserve journal semantics", () => {
    const store = readyStore();
    const mainId = store.getState().project?.tracks.main.id as string;
    store.addClip(createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
    expect(store.canUndo()).toBe(true);
    // Transport churn must not journal.
    for (let i = 0; i < 50; i++) store.scrubTo(i * 500);
    store.__resetNotifyCounts();
    expect(store.undo()).toBe(true);
    const c = counts(store);
    expect(c.doc).toBe(1);
    expect(c.transport).toBe(1);
    expect(c.bin).toBe(0);
    // MISSION 38 — undo restores the journaled view (zoom/snap) alongside
    // the project, so view listeners are notified too.
    expect(c.view).toBe(1);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(0);
    expect(store.getState().playing).toBe(false);
    expect(store.redo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(1);
  });

  it("slice snapshots keep stable refs across other-slice updates", () => {
    const store = readyStore();
    const docBefore = store.getDocSnapshot();
    const binBefore = store.getBinSnapshot();
    const viewBefore = store.getViewSnapshot();
    store.scrubTo(99999);
    store.setPlaying(true);
    expect(store.getDocSnapshot()).toBe(docBefore);
    expect(store.getBinSnapshot()).toBe(binBefore);
    expect(store.getViewSnapshot()).toBe(viewBefore);
    expect(store.getTransportSnapshot().playhead).toBe(99999);
  });

  it("legacy getState stays memoized and complete", () => {
    const store = readyStore();
    const a = store.getState();
    expect(store.getState()).toBe(a);
    expect(a).toMatchObject({
      selectedClipId: null,
      playhead: 0,
      playing: false,
      pxPerSecond: 80,
      snap: true,
    });
    expect(a.project?.name).toBe("Isolation");
    expect(a.assets).toEqual([]);
    store.scrubTo(1234);
    expect(store.getState()).not.toBe(a);
    expect(store.getState().playhead).toBe(1234);
    expect(store.getState().project).toBe(a.project);
  });
});
