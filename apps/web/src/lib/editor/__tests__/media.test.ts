import { describe, expect, it } from "vitest";
import {
  STILL_HOLD_TICKS,
  createMediaAsset,
  formatBytes,
  inferKind,
  placementDuration,
  preferredLane,
} from "../media.ts";
import { EditorValidationError } from "../types.ts";

describe("editor/media", () => {
  it("infers kinds from mime + extension", () => {
    expect(inferKind("video/mp4", "a.mp4")).toBe("video");
    expect(inferKind("", "clip.mov")).toBe("video");
    expect(inferKind("image/png", "x.png")).toBe("image");
    expect(inferKind("audio/mpeg", "s.mp3")).toBe("audio");
    expect(inferKind("application/zip", "a.zip")).toBeNull();
  });

  it("creates assets and rejects junk", () => {
    const v = createMediaAsset({ name: "clip.mp4", mimeType: "video/mp4", sizeBytes: 1000 });
    expect(v.kind).toBe("video");
    expect(() => createMediaAsset({ name: "  ", mimeType: "video/mp4", sizeBytes: 10 })).toThrow(
      EditorValidationError,
    );
    expect(() => createMediaAsset({ name: "a.zip", mimeType: "application/zip", sizeBytes: 10 })).toThrow(
      EditorValidationError,
    );
  });

  it("maps assets to placement durations and lanes", () => {
    const img = createMediaAsset({ name: "p.png", mimeType: "image/png", sizeBytes: 10 });
    expect(placementDuration(img)).toBe(STILL_HOLD_TICKS);
    expect(preferredLane(img)).toBe("main");
    const vid = createMediaAsset({
      name: "v.mp4",
      mimeType: "video/mp4",
      sizeBytes: 10,
      durationTicks: 240_000,
    });
    expect(placementDuration(vid)).toBe(240_000);
    const aud = createMediaAsset({ name: "s.mp3", mimeType: "audio/mpeg", sizeBytes: 10 });
    expect(preferredLane(aud)).toBe("audio");
  });

  it("formats bytes", () => {
    expect(formatBytes(500)).toBe("500 B");
    expect(formatBytes(2048)).toContain("KB");
    expect(formatBytes(Number.NaN)).toBe("—");
  });
});
