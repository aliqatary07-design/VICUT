import { describe, expect, it } from "vitest";
import { createEditorStore } from "../store.ts";
import { createClip } from "../project.ts";
import { createMediaAsset } from "../media.ts";

describe("editor/store cross-track", () => {
  it("moves clips between video lanes and rejects audio mixing", () => {
    const store = createEditorStore(null);
    let p = store.newProject("X");
    p = store.addTrack({ kind: "overlay", name: "Overlay" });
    p = store.addTrack({ kind: "audio", name: "Audio" });
    const mainId = p.tracks.main.id;
    const overlayId = p.tracks.overlay[0].id;
    const audioId = p.tracks.audio[0].id;
    store.addClip(createClip({ trackId: mainId, name: "a", start: 0, duration: 4_000 }) as never);
    const clipId = store.getState().project?.tracks.main.clips[0].id as string;

    store.moveClipToTrack(mainId, clipId, overlayId);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(0);
    expect(store.getState().project?.tracks.overlay[0].clips).toHaveLength(1);

    expect(() => store.moveClipToTrack(overlayId, clipId, audioId)).toThrow();
    // Undo restores the pre-move doc.
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.main.clips).toHaveLength(1);
  });

  it("places audio assets on an audio lane", () => {
    const store = createEditorStore(null);
    store.newProject("A");
    const asset = store.addAsset({ name: "s.mp3", mimeType: "audio/mpeg", sizeBytes: 100, durationTicks: 240_000 });
    expect(createMediaAsset({ name: "x.mp3", mimeType: "audio/mpeg", sizeBytes: 1 }).kind).toBe(
      "audio",
    );
    store.placeAssetAtPlayhead(asset.id);
    expect(store.getState().project?.tracks.audio[0].clips).toHaveLength(1);
  });
});
