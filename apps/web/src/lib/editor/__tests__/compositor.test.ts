import { describe, expect, it } from "vitest";
import { addEffect } from "../effects.ts";
import { upsertKeyframe } from "../keyframes.ts";
import { createMediaAsset } from "../media.ts";
import { addClip, addTrack, createClip, createProject } from "../project.ts";
import {
  composeFrame,
  fitContain,
  hasVideoAt,
  orderedVideoTracks,
  resolveBackground,
  resolveCanvas,
  topmostActiveClip,
  topmostLayer,
} from "../compositor.ts";

function asset(id: string, kind: "video" | "image", name: string) {
  return createMediaAsset({
    id,
    name,
    mimeType: kind === "video" ? "video/mp4" : "image/png",
    sizeBytes: 100,
    durationTicks: 240000,
    objectUrl: `blob:${id}`,
  });
}

function twoLayerProject() {
  let p = createProject({ name: "Comp", width: 1920, height: 1080 });
  p = addTrack(p, { kind: "overlay", name: "Ov" });
  const mainId = p.tracks.main.id;
  const ovId = p.tracks.overlay[0].id;
  p = addClip(p, createClip({ trackId: mainId, name: "base", start: 0, duration: 120000 }));
  p = addClip(
    p,
    createClip({ trackId: ovId, name: "top", start: 0, duration: 120000, assetId: "a-top" }),
  );
  const baseId = p.tracks.main.clips[0].id;
  const topId = p.tracks.overlay[0].clips[0].id;
  // Link the base clip to its asset too.
  p = {
    ...p,
    tracks: {
      ...p.tracks,
      main: {
        ...p.tracks.main,
        clips: p.tracks.main.clips.map((c) => ({ ...c, assetId: "a-base" })),
      },
    },
  };
  return { p, mainId, ovId, baseId, topId };
}

describe("compositor canvas + background", () => {
  it("honors project dimensions for 16:9, 9:16, and 1:1", () => {
    expect(resolveCanvas(createProject({ name: "w" }))).toEqual({ width: 1920, height: 1080 });
    const portrait = createProject({ name: "p", width: 1080, height: 1920 });
    expect(resolveCanvas(portrait)).toEqual({ width: 1080, height: 1920 });
    const square = createProject({ name: "s", width: 1080, height: 1080 });
    const frame = composeFrame(square, 0, []);
    expect([frame.width, frame.height]).toEqual([1080, 1080]);
    expect(frame.layers).toEqual([]);
  });

  it("resolves color, gradient, and default backgrounds", () => {
    const p = createProject({ name: "Bg" });
    expect(resolveBackground(p)).toEqual({ kind: "default", css: "#111" });
    expect(resolveBackground({ ...p, background: { kind: "color", color: "#112233" } })).toEqual({
      kind: "color",
      css: "#112233",
    });
    expect(
      resolveBackground({
        ...p,
        background: { kind: "gradient", from: "#000000", to: "#ffffff", angle: 90 },
      }).css,
    ).toContain("linear-gradient(90deg");
  });
});

describe("compositor layer ordering", () => {
  it("stacks main below overlays in array order", () => {
    let p = createProject({ name: "Order" });
    p = addTrack(p, { kind: "overlay", name: "Ov1" });
    p = addTrack(p, { kind: "overlay", name: "Ov2" });
    expect(orderedVideoTracks(p).map((t) => t.kind)).toEqual(["main", "overlay", "overlay"]);
    const mainId = p.tracks.main.id;
    const [ov1, ov2] = p.tracks.overlay;
    p = addClip(p, createClip({ trackId: mainId, name: "m", start: 0, duration: 10000 }));
    p = addClip(p, createClip({ trackId: ov1.id, name: "o1", start: 0, duration: 10000 }));
    p = addClip(p, createClip({ trackId: ov2.id, name: "o2", start: 0, duration: 10000 }));
    const frame = composeFrame(p, 1000, []);
    // Hand-made clips (no assetId) still stack — status unattached.
    expect(frame.layers.map((l) => l.label)).toEqual(["m", "o1", "o2"]);
    expect(frame.layers.map((l) => l.order)).toEqual([0, 1, 2]);
    expect(frame.layers.every((l) => l.status === "unattached")).toBe(true);
    expect(topmostLayer(frame)?.label).toBe("o2");
    expect(topmostActiveClip(p, 1000)?.clip.name).toBe("o2");
  });

  it("shows image over video with per-layer status", () => {
    const { p } = twoLayerProject();
    const assets = [asset("a-base", "video", "base.mp4"), asset("a-top", "image", "top.png")];
    const frame = composeFrame(p, 1000, assets);
    expect(frame.layers).toHaveLength(2);
    expect(frame.layers[0].assetKind).toBe("video");
    expect(frame.layers[1].assetKind).toBe("image");
    expect(frame.layers.map((l) => l.status)).toEqual(["ready", "ready"]);
    expect(frame.layers[1].url).toBe("blob:a-top");
    expect(topmostLayer(frame)?.clipId).toBe(frame.layers[1].clipId);
  });

  it("marks missing assets explicitly and keeps playable layers", () => {
    const { p } = twoLayerProject();
    // Only the base asset is available: top layer reports missing.
    const frame = composeFrame(p, 1000, [asset("a-base", "video", "base.mp4")]);
    expect(frame.layers.map((l) => l.status)).toEqual(["ready", "missing"]);
    expect(frame.layers[1].url).toBeUndefined();
    // Unknown assetIds never match by name.
    const renamed = asset("other", "video", "top");
    const frame2 = composeFrame(p, 1000, [asset("a-base", "video", "base.mp4"), renamed]);
    expect(frame2.layers[1].status).toBe("missing");
  });

  it("respects mute, hide, and solo in the stack", () => {
    const { p, ovId } = twoLayerProject();
    const assets = [asset("a-base", "video", "base.mp4"), asset("a-top", "image", "top.png")];
    const muted = {
      ...p,
      tracks: { ...p.tracks, overlay: [{ ...p.tracks.overlay[0], muted: true }] },
    };
    expect(composeFrame(muted, 1000, assets).layers).toHaveLength(1);
    const hidden = {
      ...p,
      tracks: { ...p.tracks, overlay: [{ ...p.tracks.overlay[0], visible: false }] },
    };
    expect(composeFrame(hidden, 1000, assets).layers).toHaveLength(1);
    const soloed = {
      ...p,
      tracks: { ...p.tracks, overlay: [{ ...p.tracks.overlay[0], solo: true }] },
    };
    // Solo overlay: main drops out, top stays.
    expect(composeFrame(soloed, 1000, assets).layers.map((l) => l.label)).toEqual(["top"]);
    void ovId;
  });

  it("excludes audio lanes and reports emptiness", () => {
    let p = createProject({ name: "Audio" });
    p = addTrack(p, { kind: "audio", name: "Au" });
    const auId = p.tracks.audio[0].id;
    p = addClip(p, createClip({ trackId: auId, name: "s", start: 0, duration: 10000 }));
    const frame = composeFrame(p, 1000, []);
    expect(frame.layers).toEqual([]);
    expect(topmostLayer(frame)).toBeUndefined();
    expect(topmostActiveClip(p, 1000)).toBeUndefined();
    expect(hasVideoAt(p, 1000)).toBe(false);
  });
});

describe("compositor motion + filters", () => {
  it("evaluates opacity stacking per layer", () => {
    const { p } = twoLayerProject();
    const animated = {
      ...p,
      tracks: {
        ...p.tracks,
        overlay: [
          {
            ...p.tracks.overlay[0],
            clips: p.tracks.overlay[0].clips.map((c) => {
              let clip = upsertKeyframe(c, "opacity", 0, 0);
              clip = upsertKeyframe(clip, "opacity", 120000, 1);
              return clip;
            }),
          },
        ],
      },
    };
    const assets = [asset("a-base", "video", "base.mp4"), asset("a-top", "image", "top.png")];
    const frame = composeFrame(animated, 60000, assets);
    expect(frame.layers[0].opacity).toBe(1);
    expect(frame.layers[1].opacity).toBeCloseTo(0.5, 9);
  });

  it("carries x/y/scale and the filter string", () => {
    const { p } = twoLayerProject();
    const moved = {
      ...p,
      tracks: {
        ...p.tracks,
        overlay: [
          {
            ...p.tracks.overlay[0],
            clips: p.tracks.overlay[0].clips.map((c) => {
              let clip = upsertKeyframe(c, "x", 0, 40);
              clip = upsertKeyframe(clip, "scale", 0, 2);
              return addEffect(clip, "blur", 4);
            }),
          },
        ],
      },
    };
    const frame = composeFrame(moved, 0, []);
    expect(frame.layers[1].x).toBe(40);
    expect(frame.layers[1].scale).toBe(2);
    expect(frame.layers[1].filter).toBe("blur(4px)");
    expect(frame.layers[0].filter).toBe("none");
  });
});

describe("fitContain", () => {
  it("letterboxes and pillarboxes around center", () => {
    // 16:9 content on a 9:16 canvas → pillarbox.
    const pillar = fitContain(1920, 1080, 1080, 1920);
    expect(pillar.w).toBeCloseTo(1080, 9);
    expect(pillar.h).toBeCloseTo(607.5, 9);
    expect(pillar.x).toBeCloseTo(0, 9);
    expect(pillar.y).toBeCloseTo(656.25, 9);
    // Portrait content on 16:9 → letterbox.
    const letter = fitContain(1080, 1920, 1920, 1080);
    expect(letter.h).toBeCloseTo(1080, 9);
    expect(letter.w).toBeCloseTo(607.5, 9);
    expect(letter.y).toBeCloseTo(0, 9);
    // Square on square → full canvas.
    expect(fitContain(500, 500, 1080, 1080)).toEqual({ x: 0, y: 0, w: 1080, h: 1080 });
    // Degenerate content → full canvas fallback.
    expect(fitContain(0, 0, 1920, 1080)).toEqual({ x: 0, y: 0, w: 1920, h: 1080 });
    expect(fitContain(NaN, 100, 1920, 1080)).toEqual({ x: 0, y: 0, w: 1920, h: 1080 });
  });
});
