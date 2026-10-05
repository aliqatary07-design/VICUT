import { afterEach, describe, expect, it } from "vitest";
import {
  __getMemoryBackendForTests,
  __resetAssetStorageForTests,
  getAssetRecord,
  importMediaFile,
  loadBinForProject,
  readAssetBytes,
  relinkAsset,
  updateAssetProbe,
} from "../assets.ts";
import {
  acceptAttribute,
  codecFromMime,
  containerFor,
  createMediaAsset,
  findAssetForClip,
  formatForExtension,
  inferKind,
  placementDuration,
  probeStrategyFor,
  STILL_HOLD_TICKS,
} from "../media.ts";
import { createClip } from "../project.ts";
import { EditorValidationError } from "../types.ts";

afterEach(() => {
  __resetAssetStorageForTests();
});

function bytes(text: string): ArrayBuffer {
  return new TextEncoder().encode(text).buffer as ArrayBuffer;
}

function file(name: string, type: string, text: string): File {
  return new File([bytes(text)], name, { type });
}

describe("media registry", () => {
  it("infers the same kinds as before, by mime then extension", () => {
    expect(inferKind("video/mp4", "a.mp4")).toBe("video");
    expect(inferKind("", "clip.mov")).toBe("video");
    expect(inferKind("", "clip.mkv")).toBe("video");
    expect(inferKind("image/png", "x.png")).toBe("image");
    expect(inferKind("", "photo.jpg")).toBe("image");
    expect(inferKind("audio/mpeg", "s.mp3")).toBe("audio");
    expect(inferKind("", "s.weba")).toBe("audio");
    expect(inferKind("", "s.m4a")).toBe("audio");
    expect(inferKind("application/zip", "a.zip")).toBeNull();
    expect(inferKind("", "noext")).toBeNull();
  });

  it("labels containers and routes probes per format", () => {
    expect(containerFor("video/mp4", "a.mp4")).toBe("mp4");
    expect(containerFor("", "clip.mov")).toBe("quicktime");
    expect(containerFor("audio/mpeg", "s.mp3")).toBe("mp3");
    expect(containerFor("", "s.weba")).toBe("webm");
    expect(containerFor("application/zip", "a.zip")).toBeUndefined();
    expect(probeStrategyFor("video/mp4", "a.mp4")).toBe("video-element");
    expect(probeStrategyFor("audio/mpeg", "s.mp3")).toBe("audio-decode");
    expect(probeStrategyFor("image/png", "x.png")).toBe("image");
    expect(probeStrategyFor("application/zip", "a.zip")).toBeNull();
    expect(formatForExtension("bogus")).toBeNull();
  });

  it("derives the picker accept list from the registry", () => {
    const accept = acceptAttribute();
    expect(accept).toContain("video/mp4");
    expect(accept).toContain("audio/mpeg");
    expect(accept).toContain("image/png");
    expect(accept).not.toContain("application/zip");
  });

  it("parses codec hints from mime parameters", () => {
    expect(codecFromMime('video/mp4; codecs="avc1.640028"')).toBe("avc1.640028");
    expect(codecFromMime("video/mp4")).toBeUndefined();
  });
});

describe("media metadata validation", () => {
  it("accepts extended probe fields", () => {
    const a = createMediaAsset({
      name: "v.mp4",
      mimeType: "video/mp4",
      sizeBytes: 100,
      durationTicks: 240_000,
      width: 1920,
      height: 1080,
      fps: 29.97,
      codec: "avc1.640028",
      container: "mp4",
    });
    expect(a.fps).toBeCloseTo(29.97, 9);
    expect(a.codec).toBe("avc1.640028");
    expect(a.container).toBe("mp4");
    const s = createMediaAsset({
      name: "s.wav",
      mimeType: "audio/wav",
      sizeBytes: 100,
      durationTicks: 120_000,
      audioChannels: 2,
      audioSampleRate: 48000,
    });
    expect(s.audioChannels).toBe(2);
    expect(s.audioSampleRate).toBe(48000);
  });

  it("rejects bad probe fields", () => {
    const base = { name: "v.mp4", mimeType: "video/mp4", sizeBytes: 100, durationTicks: 10 };
    expect(() => createMediaAsset({ ...base, fps: 0 })).toThrow(EditorValidationError);
    expect(() => createMediaAsset({ ...base, fps: Number.NaN })).toThrow(EditorValidationError);
    expect(() =>
      createMediaAsset({ ...base, name: "s.wav", mimeType: "audio/wav", audioChannels: 0 }),
    ).toThrow(EditorValidationError);
    expect(() =>
      createMediaAsset({ ...base, name: "s.wav", mimeType: "audio/wav", audioSampleRate: -1 }),
    ).toThrow(EditorValidationError);
    expect(() => createMediaAsset({ ...base, codec: "  " })).toThrow(EditorValidationError);
    expect(() => createMediaAsset({ ...base, width: 0 })).toThrow(EditorValidationError);
  });
});

describe("placement rules (no permanent placeholders)", () => {
  it("holds stills, uses probed durations, rejects unknown A/V", () => {
    const img = createMediaAsset({ name: "p.png", mimeType: "image/png", sizeBytes: 10 });
    expect(placementDuration(img)).toBe(STILL_HOLD_TICKS);
    const vid = createMediaAsset({
      name: "v.mp4",
      mimeType: "video/mp4",
      sizeBytes: 10,
      durationTicks: 240_000,
    });
    expect(placementDuration(vid)).toBe(240_000);
    const unknown = createMediaAsset({ name: "u.mp4", mimeType: "video/mp4", sizeBytes: 10 });
    try {
      placementDuration(unknown);
      expect.unreachable();
    } catch (error) {
      expect(error).toBeInstanceOf(EditorValidationError);
      expect((error as EditorValidationError).code).toBe("INVALID_DURATION");
      expect((error as EditorValidationError).details?.assetId).toBe(unknown.id);
    }
  });
});

describe("clip→asset identity matching", () => {
  it("matches by assetId only, never by name", () => {
    const a = createMediaAsset({ id: "id-a", name: "same.mp4", mimeType: "video/mp4", sizeBytes: 10 });
    const b = createMediaAsset({ id: "id-b", name: "same.mp4", mimeType: "video/mp4", sizeBytes: 10 });
    const linked = createClip({ trackId: "t", name: "same.mp4", start: 0, duration: 10, assetId: "id-a" });
    expect(findAssetForClip([a, b], linked)?.id).toBe("id-a");
    const impostor = createClip({ trackId: "t", name: "same.mp4", start: 0, duration: 10, assetId: "id-b" });
    expect(findAssetForClip([a, b], impostor)?.id).toBe("id-b");
    // Same name, unknown id → no match (old name fallback would have matched).
    const stranger = createClip({ trackId: "t", name: "same.mp4", start: 0, duration: 10, assetId: "ghost" });
    expect(findAssetForClip([a, b], stranger)).toBeUndefined();
    // Hand-made clips (no assetId) → undefined so callers render a name card.
    const handmade = createClip({ trackId: "t", name: "same.mp4", start: 0, duration: 10 });
    expect(findAssetForClip([a, b], handmade)).toBeUndefined();
  });
});

describe("relink workflow", () => {
  it("replaces bytes under the same id; clips keep working", async () => {
    const { asset } = await importMediaFile(file("orig.mp4", "video/mp4", "original-bytes"), {
      projectId: "projR",
      probe: { durationTicks: 240_000, width: 1280, height: 720, fps: 30, container: "mp4" },
    });
    const clip = createClip({
      trackId: "t",
      name: asset.name,
      start: 0,
      duration: 100,
      assetId: asset.id,
    });
    // Bytes vanish (the missing-media trigger).
    await __getMemoryBackendForTests().delete(asset.id);

    const relinked = await relinkAsset(
      asset.id,
      file("replacement.mp4", "video/mp4", "replacement-bytes!"),
      { durationTicks: 480_000, width: 1920, height: 1080, fps: 60, container: "mp4" },
    );
    // Stable identity: same id, so the existing clip resolves again.
    expect(relinked.id).toBe(asset.id);
    expect(findAssetForClip([relinked], clip)?.id).toBe(asset.id);
    expect(Buffer.from(await readAssetBytes(asset.id)).toString()).toBe("replacement-bytes!");
    expect(relinked.durationTicks).toBe(480_000);
    expect(relinked.fps).toBe(60);
    expect(relinked.objectUrl).toBeTruthy();
    // Links + creation time survive the relink.
    const record = await getAssetRecord(asset.id);
    expect(record?.projectIds).toEqual(["projR"]);
    expect(record?.createdAt).toBe(asset.createdAt);
    expect(record?.name).toBe("replacement.mp4");
  });

  it("rejects kind mismatches and unknown ids", async () => {
    const { asset } = await importMediaFile(file("v.mp4", "video/mp4", "vid-bytes"), {
      projectId: null,
    });
    await expect(
      relinkAsset(asset.id, file("s.mp3", "audio/mpeg", "aud-bytes"), {}),
    ).rejects.toThrow(/kind mismatch/);
    await expect(
      relinkAsset("ghost", file("v.mp4", "video/mp4", "x-bytes"), {}),
    ).rejects.toThrow(/not found/);
    // The failed relink left the original bytes intact.
    expect(Buffer.from(await readAssetBytes(asset.id)).toString()).toBe("vid-bytes");
  });
});

describe("reprobe + unavailable rows", () => {
  it("refreshes unknown metadata without touching bytes", async () => {
    const { asset } = await importMediaFile(file("u.mp4", "video/mp4", "unknown-meta"), {
      projectId: "projU",
    });
    expect(asset.durationTicks).toBe(0);
    const updated = await updateAssetProbe(asset.id, { durationTicks: 300_000, fps: 25 });
    expect(updated.durationTicks).toBe(300_000);
    expect(updated.fps).toBe(25);
    // Bytes untouched.
    expect(Buffer.from(await readAssetBytes(asset.id)).toString()).toBe("unknown-meta");
    // …and the bin row now places instead of throwing.
    const { placementDuration: place } = await import("../media.ts");
    expect(place({ ...asset, durationTicks: updated.durationTicks })).toBe(300_000);
  });

  it("missing assets surface as URL-less unavailable rows", async () => {
    const { asset } = await importMediaFile(file("m.mp4", "video/mp4", "gone-soon"), {
      projectId: "projM",
    });
    await __getMemoryBackendForTests().delete(asset.id);
    const bin = await loadBinForProject("projM");
    expect(bin.assets).toEqual([]);
    expect(bin.missing.map((m) => m.id)).toEqual([asset.id]);
    expect(bin.unavailable.map((m) => m.id)).toEqual([asset.id]);
    expect(bin.unavailable[0].objectUrl).toBeUndefined();
  });

  it("extended probe fields persist through the record", async () => {
    const { asset } = await importMediaFile(file("p.mp4", "video/mp4", "probed"), {
      projectId: "projP",
      probe: {
        durationTicks: 120_000,
        width: 640,
        height: 480,
        fps: 24,
        codec: "avc1",
        container: "mp4",
        audioChannels: 2,
        audioSampleRate: 44100,
      },
    });
    const record = await getAssetRecord(asset.id);
    expect(record?.fps).toBe(24);
    expect(record?.codec).toBe("avc1");
    expect(record?.container).toBe("mp4");
    expect(record?.audioChannels).toBe(2);
    expect(record?.audioSampleRate).toBe(44100);
    const bin = await loadBinForProject("projP");
    expect(bin.assets[0].fps).toBe(24);
    expect(bin.assets[0].container).toBe("mp4");
  });
});
