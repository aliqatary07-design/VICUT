import { describe, expect, it } from "vitest";
import {
  addClip,
  addTrack,
  addTransition,
  buildRenderPlan,
  composeFrame,
  createClip,
  createProject,
  findDanglingTransitions,
  moveClip,
  removeTransition,
  resolveRenderFrame,
  rippleDelete,
  rippleTrimEnd,
  rollEdit,
  slideClip,
  splitClip,
  trimClipEnd,
  trimClipStart,
  updateTransition,
  validateProject,
  TRANSITION_BLUR_MAX_PX,
} from "../index.ts";
import {
  adjustLayerForTransition,
  centeredWindow,
  placeTransition,
  resolveTransitionAt,
  transitionBlurPx,
  transitionOpacity,
  transitionSlideOffset,
  transitionWipeRect,
  transitionZoomScale,
} from "../transitions.ts";
import { createEditorStore } from "../store.ts";
import { paintCompositedFrame } from "../export-painter.ts";

function tightPair(duration = 120_000, cut = 120_000) {
  let p = createProject({ name: "TR", width: 1920, height: 1080 });
  const mainId = p.tracks.main.id;
  p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: cut }));
  p = addClip(p, createClip({ trackId: mainId, name: "b", start: cut, duration }));
  return { p, mainId };
}

describe("transition data model", () => {
  it("validates shape, type, and direction rules", () => {
    const { p, mainId } = tightPair();
    // Unknown type rejects.
    expect(() =>
      addTransition(p, { trackId: mainId, at: 120_000, durationTicks: 20_000, type: "explode" as never }),
    ).toThrow(expect.objectContaining({ code: "INVALID_TRANSITION" }));
    // Direction only for wipe/slide.
    expect(() =>
      addTransition(p, {
        trackId: mainId, at: 120_000, durationTicks: 20_000, type: "cross-dissolve", direction: "left",
      }),
    ).toThrow(expect.objectContaining({ code: "INVALID_TRANSITION" }));
    // Audio lanes reject (video-only).
    let withAudio = addTrack(p, { kind: "audio", name: "Au" });
    const auId = withAudio.tracks.audio[0].id;
    withAudio = addClip(withAudio, createClip({ trackId: auId, name: "s", start: 0, duration: 50_000 }));
    withAudio = addClip(withAudio, createClip({ trackId: auId, name: "t", start: 50_000, duration: 50_000 }));
    expect(() =>
      addTransition(withAudio, { trackId: auId, at: 50_000, durationTicks: 10_000, type: "cross-dissolve" }),
    ).toThrow(expect.objectContaining({ code: "INVALID_TRANSITION" }));
    // Bad durations reject.
    expect(() =>
      addTransition(p, { trackId: mainId, at: 120_000, durationTicks: 0, type: "fade" }),
    ).toThrow(expect.objectContaining({ code: "INVALID_TRANSITION" }));
  });

  it("requires a real cut with fitting handles", () => {
    const { p, mainId } = tightPair();
    // Gap: no adjacency → rejects.
    let gapped = createProject({ name: "Gap" });
    const g = gapped.tracks.main.id;
    gapped = addClip(gapped, createClip({ trackId: g, name: "a", start: 0, duration: 10_000 }));
    gapped = addClip(gapped, createClip({ trackId: g, name: "b", start: 20_000, duration: 10_000 }));
    expect(() =>
      addTransition(gapped, { trackId: g, at: 10_000, durationTicks: 4_000, type: "cross-dissolve" }),
    ).toThrow(expect.objectContaining({ code: "INVALID_TRANSITION" }));
    // Oversized duration rejects (needs min handles).
    expect(() =>
      addTransition(p, { trackId: mainId, at: 120_000, durationTicks: 200_000, type: "cross-dissolve" }),
    ).toThrow(expect.objectContaining({ code: "INVALID_TRANSITION" }));
    // Non-fade single edge rejects (needs both sides).
    let single = createProject({ name: "Single" });
    const s = single.tracks.main.id;
    single = addClip(single, createClip({ trackId: s, name: "only", start: 0, duration: 50_000 }));
    expect(() =>
      addTransition(single, { trackId: s, at: 50_000, durationTicks: 10_000, type: "wipe" }),
    ).toThrow(expect.objectContaining({ code: "INVALID_TRANSITION" }));
    // Single fade edge accepts.
    const faded = addTransition(single, { trackId: s, at: 0, durationTicks: 10_000, type: "fade" });
    expect(faded.transitions).toHaveLength(1);
  });

  it("keeps transitions optional and valid in the document", () => {
    const { p } = tightPair();
    expect(validateProject(p)).toEqual([]);
    const withTr = addTransition(p, {
      trackId: p.tracks.main.id, at: 120_000, durationTicks: 20_000, type: "cross-dissolve",
    });
    expect(validateProject(withTr)).toEqual([]);
    // Unknown track reference fails validation (lenient preservation still checks shape).
    const bad = { ...withTr, transitions: [{ ...withTr.transitions![0], trackId: "ghost" }] };
    expect(validateProject(bad).some((i) => i.code === "INVALID_TRANSITION")).toBe(true);
  });
});

describe("overlap semantics (exact windows)", () => {
  it("centers cross windows with total duration", () => {
    expect(centeredWindow(100_000, 20_000)).toEqual({ start: 90_000, end: 110_000 });
    // Odd durations still total duration: start = at - floor(d/2).
    expect(centeredWindow(100_000, 21_000)).toEqual({ start: 89_500, end: 110_500 });
    const { p, mainId } = tightPair(120_000, 120_000);
    const tr = addTransition(p, {
      trackId: mainId, at: 120_000, durationTicks: 20_000, type: "cross-dissolve",
    }).transitions![0];
    // Placement windows via the lane clips.
    const lane = p.tracks.main;
    const placement = placeTransition(lane.clips, tr);
    expect(placement.kind).toBe("cross");
    expect(placement.window).toEqual({ start: 110_000, end: 130_000 });
  });

  it("resolves progress 0..1 across the window", () => {
    const { p, mainId } = tightPair();
    const withTr = addTransition(p, {
      trackId: mainId, at: 120_000, durationTicks: 40_000, type: "cross-dissolve",
    });
    const track = withTr.tracks.main;
    const trs = withTr.transitions!;
    // Window [100000, 140000).
    expect(resolveTransitionAt(track, trs, 99_999)).toBeNull();
    expect(resolveTransitionAt(track, trs, 100_000)?.progress).toBeCloseTo(0, 9);
    expect(resolveTransitionAt(track, trs, 120_000)?.progress).toBeCloseTo(0.5, 9);
    expect(resolveTransitionAt(track, trs, 139_999)?.progress).toBeCloseTo(0.999975, 6);
    expect(resolveTransitionAt(track, trs, 140_000)).toBeNull();
  });

  it("supports single-sided fade windows at edges", () => {
    let single = createProject({ name: "Edge" });
    const s = single.tracks.main.id;
    single = addClip(single, createClip({ trackId: s, name: "only", start: 10_000, duration: 50_000 }));
    const fadeIn = addTransition(single, { trackId: s, at: 10_000, durationTicks: 10_000, type: "fade" });
    expect(placeTransition(fadeIn.tracks.main.clips, fadeIn.transitions![0]).kind).toBe("fade-in");
    expect(placeTransition(fadeIn.tracks.main.clips, fadeIn.transitions![0]).window).toEqual({
      start: 10_000, end: 20_000,
    });
    const fadeOut = addTransition(single, { trackId: s, at: 60_000, durationTicks: 10_000, type: "fade" });
    expect(placeTransition(fadeOut.tracks.main.clips, fadeOut.transitions![0]).window).toEqual({
      start: 50_000, end: 60_000,
    });
    // Mid-window progress drives a single ramp.
    const track = fadeIn.tracks.main;
    expect(resolveTransitionAt(track, fadeIn.transitions!, 10_000)?.progress).toBeCloseTo(0, 9);
    expect(resolveTransitionAt(track, fadeIn.transitions!, 15_000)?.progress).toBeCloseTo(0.5, 9);
  });

  it("goes dangling on gaps and oversized handles (hard cut, preserved)", () => {
    const { p, mainId } = tightPair(10_000, 10_000);
    const withTr = addTransition(p, { trackId: mainId, at: 10_000, durationTicks: 8_000, type: "cross-dissolve" });
    // Shrink the left clip below handles via trim: duration 10k → 2k (< 8k).
    const trimmed = trimClipEnd(withTr, mainId, withTr.tracks.main.clips[0].id, 2_000);
    const lane = trimmed.tracks.main;
    const tr = trimmed.transitions![0];
    // Still stored (preserved) but dangling → no active transition.
    expect(trimmed.transitions).toHaveLength(1);
    expect(placeTransition(lane.clips, tr).kind).toBe("dangling");
    expect(resolveTransitionAt(lane, trimmed.transitions!, 5_000)).toBeNull();
  });
});

describe("per-type mixes (shared by preview + export)", () => {
  it("dissolve/zoom/blur crossfade linearly", () => {
    for (const type of ["cross-dissolve", "zoom", "blur"] as const) {
      expect(transitionOpacity(type, 0, "outgoing")).toBeCloseTo(1, 9);
      expect(transitionOpacity(type, 0, "incoming")).toBeCloseTo(0, 9);
      expect(transitionOpacity(type, 0.5, "outgoing")).toBeCloseTo(0.5, 9);
      expect(transitionOpacity(type, 0.5, "incoming")).toBeCloseTo(0.5, 9);
      expect(transitionOpacity(type, 1, "outgoing")).toBeCloseTo(0, 9);
      expect(transitionOpacity(type, 1, "incoming")).toBeCloseTo(1, 9);
    }
  });

  it("fade dips through black (cross) and ramps (edges)", () => {
    expect(transitionOpacity("fade", 0, "outgoing")).toBeCloseTo(1, 9);
    expect(transitionOpacity("fade", 0.25, "outgoing")).toBeCloseTo(0.5, 9);
    expect(transitionOpacity("fade", 0.25, "incoming")).toBeCloseTo(0, 9);
    expect(transitionOpacity("fade", 0.5, "outgoing")).toBeCloseTo(0, 9);
    expect(transitionOpacity("fade", 0.5, "incoming")).toBeCloseTo(0, 9);
    expect(transitionOpacity("fade", 0.75, "incoming")).toBeCloseTo(0.5, 9);
    expect(transitionOpacity("fade", 0.3, "incoming", "fade-in")).toBeCloseTo(0.3, 9);
    expect(transitionOpacity("fade", 0.3, "outgoing", "fade-out")).toBeCloseTo(0.7, 9);
  });

  it("wipe/slide stay opaque (geometric)", () => {
    for (const p of [0, 0.3, 0.7, 1]) {
      expect(transitionOpacity("wipe", p, "outgoing")).toBe(1);
      expect(transitionOpacity("wipe", p, "incoming")).toBe(1);
      expect(transitionOpacity("slide", p, "outgoing")).toBe(1);
    }
  });

  it("wipe reveals the incoming rect", () => {
    expect(transitionWipeRect(0, "left")).toEqual({ x: 0, y: 0, w: 0, h: 1 });
    expect(transitionWipeRect(0.5, "left")).toEqual({ x: 0, y: 0, w: 0.5, h: 1 });
    expect(transitionWipeRect(1, "right")).toEqual({ x: 0, y: 0, w: 1, h: 1 });
    expect(transitionWipeRect(0.25, "up")).toEqual({ x: 0, y: 0, w: 1, h: 0.25 });
    expect(transitionWipeRect(0.25, "down")).toEqual({ x: 0, y: 0.75, w: 1, h: 0.25 });
  });

  it("slide offsets span the canvas", () => {
    expect(transitionSlideOffset(0, "left", "outgoing")).toEqual({ x: 0, y: 0 });
    expect(transitionSlideOffset(0, "left", "incoming")).toEqual({ x: 1, y: 0 });
    expect(transitionSlideOffset(0.5, "left", "outgoing")).toEqual({ x: -0.5, y: 0 });
    expect(transitionSlideOffset(0.5, "left", "incoming")).toEqual({ x: 0.5, y: 0 });
    expect(transitionSlideOffset(1, "up", "outgoing")).toEqual({ x: 0, y: -1 });
  });

  it("zoom travels 1↔1.3 and blur peaks at 12px", () => {
    expect(transitionZoomScale(0, "outgoing")).toBeCloseTo(1, 9);
    expect(transitionZoomScale(1, "outgoing")).toBeCloseTo(1.3, 9);
    expect(transitionZoomScale(0, "incoming")).toBeCloseTo(1.3, 9);
    expect(transitionZoomScale(1, "incoming")).toBeCloseTo(1, 9);
    expect(transitionBlurPx(0, "outgoing")).toBeCloseTo(0, 9);
    expect(transitionBlurPx(1, "outgoing")).toBeCloseTo(TRANSITION_BLUR_MAX_PX, 9);
    expect(transitionBlurPx(0, "incoming")).toBeCloseTo(TRANSITION_BLUR_MAX_PX, 9);
  });

  it("bakes layers identically for every type", () => {
    const base = { opacity: 0.8, x: 10, y: 20, scaleX: 1, scaleY: 1 };
    const dissolve = adjustLayerForTransition(base, 1920, 1080, "cross-dissolve", 0.5, "incoming", "left", "cross");
    expect(dissolve.opacity).toBeCloseTo(0.4, 9);
    const slide = adjustLayerForTransition(base, 1000, 500, "slide", 0.5, "incoming", "left", "cross");
    expect(slide.x).toBeCloseTo(10 + 0.5 * 1000, 9);
    const zoom = adjustLayerForTransition(base, 1920, 1080, "zoom", 0.5, "outgoing", "left", "cross");
    expect(zoom.scaleX).toBeCloseTo(1.15, 9);
    const wipe = adjustLayerForTransition(base, 1920, 1080, "wipe", 0.5, "incoming", "left", "cross");
    expect(wipe.wipe).toEqual({ x: 0, y: 0, w: 0.5, h: 1 });
    const blur = adjustLayerForTransition(base, 1920, 1080, "blur", 0.5, "outgoing", "left", "cross");
    expect(blur.blurPx).toBeCloseTo(6, 9);
  });
});

describe("preview rendering (compositor)", () => {
  it("emits two layers with dissolved opacities mid-transition", () => {
    const { p, mainId } = tightPair();
    const withTr = addTransition(p, { trackId: mainId, at: 120_000, durationTicks: 40_000, type: "cross-dissolve" });
    // Window [100000, 140000): midpoint 120000 → p=0.5.
    const frame = composeFrame(withTr, 120_000, []);
    expect(frame.layers).toHaveLength(2);
    expect(frame.layers[0].transitionRole).toBe("outgoing");
    expect(frame.layers[1].transitionRole).toBe("incoming");
    expect(frame.layers[0].opacity).toBeCloseTo(0.5, 9);
    expect(frame.layers[1].opacity).toBeCloseTo(0.5, 9);
    expect(frame.activeTransitions).toHaveLength(1);
    // Outside the window: single hard-cut layer, no transition context.
    const outside = composeFrame(withTr, 50_000, []);
    expect(outside.layers).toHaveLength(1);
    expect(outside.layers[0].transitionId).toBeUndefined();
  });

  it("renders all six types with their geometry", () => {
    const types = ["cross-dissolve", "fade", "wipe", "slide", "zoom", "blur"] as const;
    for (const type of types) {
      const { p, mainId } = tightPair();
      const withTr = addTransition(p, {
        trackId: mainId, at: 120_000, durationTicks: 40_000, type,
        ...(type === "wipe" || type === "slide" ? { direction: "left" as const } : {}),
      });
      const frame = composeFrame(withTr, 120_000, []);
      expect(frame.layers).toHaveLength(2);
      const [out, inc] = frame.layers;
      expect(out.transitionType).toBe(type);
      expect(inc.transitionProgress).toBeCloseTo(0.5, 9);
      if (type === "wipe") {
        expect(inc.transitionWipe).toEqual({ x: 0, y: 0, w: 0.5, h: 1 });
        expect(out.transitionWipe).toBeUndefined();
      }
      if (type === "slide") {
        // 1920 canvas: outgoing -960, incoming +960 at p=0.5.
        expect(out.x).toBeCloseTo(-960, 6);
        expect(inc.x).toBeCloseTo(960, 6);
      }
      if (type === "zoom") {
        expect(out.scaleX).toBeCloseTo(1.15, 6);
        expect(inc.scaleX).toBeCloseTo(1.15, 6);
      }
      if (type === "blur") {
        expect(out.transitionBlurPx).toBeCloseTo(6, 6);
        expect(inc.transitionBlurPx).toBeCloseTo(6, 6);
        expect(out.filter).toContain("blur(6.000px)");
      }
      if (type === "fade") {
        // Dip-to-black midpoint: both sides at 0.
        expect(out.opacity).toBeCloseTo(0, 9);
        expect(inc.opacity).toBeCloseTo(0, 9);
      }
    }
  });

  it("supports durations (short vs long windows)", () => {
    const { p, mainId } = tightPair();
    const short = addTransition(p, { trackId: mainId, at: 120_000, durationTicks: 4_000, type: "cross-dissolve" });
    expect(composeFrame(short, 120_000, []).layers).toHaveLength(2);
    // 2k outside the 4k window → hard cut.
    expect(composeFrame(short, 117_000, []).layers).toHaveLength(1);
    const long = addTransition(p, { trackId: mainId, at: 120_000, durationTicks: 80_000, type: "cross-dissolve" });
    expect(composeFrame(long, 90_000, []).layers).toHaveLength(2);
  });

  it("renders single-sided fades as one ramping layer", () => {
    let single = createProject({ name: "Edge", width: 640, height: 360 });
    const s = single.tracks.main.id;
    single = addClip(single, createClip({ trackId: s, name: "only", start: 0, duration: 60_000 }));
    const fadeIn = addTransition(single, { trackId: s, at: 0, durationTicks: 20_000, type: "fade" });
    const early = composeFrame(fadeIn, 10_000, []);
    expect(early.layers).toHaveLength(1);
    expect(early.layers[0].opacity).toBeCloseTo(0.5, 9);
  });
});

describe("export parity (renderer matches preview frame-for-frame)", () => {
  function expectParity(at: number, type: Parameters<typeof addTransition>[1]["type"], direction?: "left") {
    const { p, mainId } = tightPair();
    const withTr = addTransition(p, {
      trackId: mainId, at: 120_000, durationTicks: 40_000, type: type as never,
      ...(direction ? { direction } : {}),
    });
    const plan = buildRenderPlan(withTr);
    const preview = composeFrame(withTr, at, []);
    const rendered = resolveRenderFrame(plan, at);
    expect(rendered.layers.map((l) => l.clipId)).toEqual(preview.layers.map((l) => l.clipId));
    expect(rendered.layers.map((l) => l.order)).toEqual(preview.layers.map((l) => l.order));
    for (let i = 0; i < rendered.layers.length; i++) {
      const r = rendered.layers[i];
      const c = preview.layers[i];
      expect(r.opacity).toBeCloseTo(c.opacity, 9);
      expect(r.x).toBeCloseTo(c.x, 9);
      expect(r.y).toBeCloseTo(c.y, 9);
      expect(r.scaleX).toBeCloseTo(c.scaleX, 9);
      expect(r.scaleY).toBeCloseTo(c.scaleY, 9);
      expect(r.filter).toBe(c.filter);
      expect(r.transitionId).toBe(c.transitionId);
      expect(r.transitionProgress).toBeCloseTo(c.transitionProgress ?? 0, 9);
      expect(r.transitionRole).toBe(c.transitionRole);
      expect(r.transitionWipe).toEqual(c.transitionWipe);
      expect(r.transitionBlurPx ?? 0).toBeCloseTo(c.transitionBlurPx ?? 0, 9);
    }
    expect(rendered.activeTransitions.map((t) => t.transitionId)).toEqual(
      preview.activeTransitions.map((t) => t.transitionId),
    );
  }

  it("matches on every type at start/mid/end of the window", () => {
    const ats = [100_000, 110_000, 120_000, 129_999, 139_999];
    for (const type of ["cross-dissolve", "fade", "wipe", "slide", "zoom", "blur"] as const) {
      for (const at of ats) {
        expectParity(at, type, type === "wipe" || type === "slide" ? "left" : undefined);
      }
    }
  });

  it("matches outside windows (hard cuts)", () => {
    const { p, mainId } = tightPair();
    const withTr = addTransition(p, { trackId: mainId, at: 120_000, durationTicks: 20_000, type: "slide", direction: "up" });
    const plan = buildRenderPlan(withTr);
    for (const at of [0, 50_000, 109_999, 130_000, 200_000]) {
      const preview = composeFrame(withTr, at, []);
      const rendered = resolveRenderFrame(plan, at);
      expect(rendered.layers.map((l) => l.clipId)).toEqual(preview.layers.map((l) => l.clipId));
    }
  });
});

describe("clip-identity independence", () => {
  it("survives splits and renames (same id + at)", () => {
    const { p, mainId } = tightPair(120_000, 120_000);
    const withTr = addTransition(p, { trackId: mainId, at: 120_000, durationTicks: 20_000, type: "cross-dissolve" });
    const trId = withTr.transitions![0].id;
    // Split the left clip away from the cut: transition stays (dangling or moved? split preserves).
    const leftId = withTr.tracks.main.clips[0].id;
    const { project: split } = splitClip(withTr, mainId, leftId, 60_000);
    expect(split.transitions!.some((t) => t.id === trId && t.at === 120_000)).toBe(true);
    // Rename clips: transitions untouched.
    const renamed = {
      ...split,
      tracks: {
        ...split.tracks,
        main: {
          ...split.tracks.main,
          clips: split.tracks.main.clips.map((c) => ({ ...c, name: `${c.name}!` })),
        },
      },
    };
    expect(renamed.transitions).toEqual(split.transitions);
  });

  it("moves leave transitions absolute (like markers)", () => {
    let p = createProject({ name: "Move" });
    const m = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: m, name: "a", start: 0, duration: 20_000 }));
    p = addClip(p, createClip({ trackId: m, name: "b", start: 20_000, duration: 20_000 }));
    p = addClip(p, createClip({ trackId: m, name: "gap", start: 60_000, duration: 20_000 }));
    const withTr = addTransition(p, { trackId: m, at: 20_000, durationTicks: 8_000, type: "cross-dissolve" });
    const bId = withTr.tracks.main.clips.find((c) => c.name === "b")!.id;
    // Move b from 20000 → 80000 (adjacent to the gap clip ending at 80000).
    const moved = moveClip(withTr, m, bId, 80_000);
    // Transition stays at the old cut (now dangling: a ends at 20000 alone).
    expect(moved.transitions![0].at).toBe(20_000);
    expect(moved.tracks.main.clips.find((c) => c.id === bId)!.start).toBe(80_000);
  });
});

describe("trim / ripple / multi-track / undo", () => {
  it("plain trims carry the edited edge", () => {
    const { p, mainId } = tightPair(40_000, 40_000);
    // Cut at 40000.
    let withTr = addTransition(p, { trackId: mainId, at: 40_000, durationTicks: 8_000, type: "cross-dissolve" });
    const rightId = withTr.tracks.main.clips[1].id;
    // Trim the right head 40000 → 44000: transition follows to 44000.
    withTr = trimClipStart(withTr, mainId, rightId, 44_000);
    expect(withTr.transitions![0].at).toBe(44_000);
    // Trim the left tail: left end 40000 → 36000 would gap; use fresh pair.
    const fresh = tightPair(40_000, 40_000);
    let w2 = addTransition(fresh.p, { trackId: fresh.mainId, at: 40_000, durationTicks: 8_000, type: "fade" });
    const leftId = w2.tracks.main.clips[0].id;
    w2 = trimClipEnd(w2, fresh.mainId, leftId, 36_000);
    expect(w2.transitions![0].at).toBe(36_000);
  });

  it("ripple shifts downstream transitions with the clips", () => {
    let p = createProject({ name: "Rip" });
    const m = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: m, name: "a", start: 0, duration: 20_000 }));
    p = addClip(p, createClip({ trackId: m, name: "b", start: 20_000, duration: 20_000 }));
    p = addClip(p, createClip({ trackId: m, name: "c", start: 40_000, duration: 20_000 }));
    p = addTransition(p, { trackId: m, at: 40_000, durationTicks: 8_000, type: "cross-dissolve" });
    const bId = p.tracks.main.clips[1].id;
    // Ripple-extend b's end 40000 → 46000 (+6000): downstream (c + transition) shifts +6000.
    const grown = rippleTrimEnd(p, m, bId, 46_000);
    expect(grown.tracks.main.clips[2].start).toBe(46_000);
    expect(grown.transitions![0].at).toBe(46_000);
    // Ripple-delete b: downstream pulls left.
    const deleted = rippleDelete(p, m, bId);
    expect(deleted.tracks.main.clips.map((c) => c.start)).toEqual([0, 20_000]);
    // Transition was at 40000 (>= b.end 40000) → shifts -20000 → 20000.
    expect(deleted.transitions![0].at).toBe(20_000);
  });

  it("roll and slide carry their cuts", () => {
    let p = createProject({ name: "Roll" });
    const m = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: m, name: "a", start: 0, duration: 20_000 }));
    p = addClip(p, createClip({ trackId: m, name: "b", start: 20_000, duration: 20_000 }));
    // Rightward rolls need no headroom (b.sourceIn stays >= 0 when moving right).
    p = addTransition(p, { trackId: m, at: 20_000, durationTicks: 8_000, type: "cross-dissolve" });
    const aId = p.tracks.main.clips[0].id;
    // Roll 20000 → 24000 (needs source headroom on b; b.sourceIn is 0 so rightward is fine).
    const rolled = rollEdit(p, m, aId, 24_000);
    expect(rolled.transitions![0].at).toBe(24_000);
    // Slide: adjacent triple, both cuts travel.
    let triple = createProject({ name: "SlideTR" });
    const tm = triple.tracks.main.id;
    triple = addClip(triple, createClip({ trackId: tm, name: "a", start: 0, duration: 20_000 }));
    triple = addClip(triple, createClip({ trackId: tm, name: "b", start: 20_000, duration: 20_000, sourceIn: 5_000 }));
    triple = addClip(triple, createClip({ trackId: tm, name: "c", start: 40_000, duration: 20_000, sourceIn: 5_000 }));
    triple = addTransition(triple, { trackId: tm, at: 20_000, durationTicks: 8_000, type: "slide", direction: "left" });
    triple = addTransition(triple, { trackId: tm, at: 40_000, durationTicks: 8_000, type: "slide", direction: "left" });
    const bId = triple.tracks.main.clips.find((c) => c.name === "b")!.id;
    const slid = slideClip(triple, tm, bId, 5_000);
    expect([...(slid.transitions ?? [])].map((t) => t.at).sort((x, y) => x - y)).toEqual([25_000, 45_000]);
  });

  it("is per-track (multi-track editing stays isolated)", () => {
    let p = createProject({ name: "Multi" });
    p = addTrack(p, { kind: "overlay", name: "Ov" });
    const mainId = p.tracks.main.id;
    const ovId = p.tracks.overlay[0].id;
    p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 40_000 }));
    p = addClip(p, createClip({ trackId: mainId, name: "b", start: 40_000, duration: 40_000 }));
    p = addClip(p, createClip({ trackId: ovId, name: "o1", start: 0, duration: 40_000 }));
    p = addClip(p, createClip({ trackId: ovId, name: "o2", start: 40_000, duration: 40_000 }));
    p = addTransition(p, { trackId: mainId, at: 40_000, durationTicks: 8_000, type: "wipe", direction: "left" });
    // Overlay ripples must not move main transitions.
    const ovFirst = p.tracks.overlay[0].clips[0].id;
    const after = rippleDelete(p, ovId, ovFirst);
    expect(after.transitions!.filter((t) => t.trackId === mainId)[0].at).toBe(40_000);
    expect(after.tracks.main.clips).toHaveLength(2);
    // Preview shows both tracks blending independently.
    const frame = composeFrame(after, 40_000, []);
    expect(frame.layers.length).toBeGreaterThanOrEqual(2);
  });

  it("is journaled (undo/redo restores transitions)", () => {
    const store = createEditorStore(null);
    store.newProject("UndoTR");
    const mainId = store.getState().project!.tracks.main.id;
    store.setSnap(false);
    store.addClip(createClip({ trackId: mainId, name: "a", start: 0, duration: 40_000 }));
    store.addClip(createClip({ trackId: mainId, name: "b", start: 40_000, duration: 40_000 }));
    store.addTransition({ trackId: mainId, at: 40_000, durationTicks: 8_000, type: "zoom" });
    expect(store.getState().project!.transitions).toHaveLength(1);
    expect(store.undo()).toBe(true);
    expect(store.getState().project!.transitions ?? []).toHaveLength(0);
    expect(store.redo()).toBe(true);
    expect(store.getState().project!.transitions).toHaveLength(1);
    const trId = store.getState().project!.transitions![0].id;
    store.removeTransition(trId);
    expect(store.getState().project!.transitions).toHaveLength(0);
    store.undo();
    expect(store.getState().project!.transitions).toHaveLength(1);
  });

  it("updates duration/type (duration support)", () => {
    const { p, mainId } = tightPair(40_000, 40_000);
    let withTr = addTransition(p, { trackId: mainId, at: 40_000, durationTicks: 8_000, type: "cross-dissolve" });
    const id = withTr.transitions![0].id;
    withTr = updateTransition(withTr, id, { durationTicks: 12_000 });
    expect(withTr.transitions![0].durationTicks).toBe(12_000);
    withTr = updateTransition(withTr, id, { type: "blur" });
    expect(withTr.transitions![0].type).toBe("blur");
    expect(() => updateTransition(withTr, id, { durationTicks: 100_000 })).toThrow(
      expect.objectContaining({ code: "INVALID_TRANSITION" }),
    );
    expect(() => removeTransition(withTr, "ghost")).toThrow(
      expect.objectContaining({ code: "INVALID_TRANSITION" }),
    );
  });
});

describe("export painter (identical wipe/blur)", () => {
  function recordingCtx() {
    const calls: Array<{ m: string; args: unknown[] }> = [];
    const rec = (m: string, args: unknown[] = []) => calls.push({ m, args });
    return {
      calls,
      fillStyle: "",
      globalAlpha: 1,
      filter: "none",
      font: "",
      textAlign: "",
      textBaseline: "",
      fillRect: (...args: unknown[]) => rec("fillRect", args),
      save: () => rec("save"),
      restore: () => rec("restore"),
      translate: (...args: unknown[]) => rec("translate", args),
      scale: (...args: unknown[]) => rec("scale", args),
      rotate: (...args: unknown[]) => rec("rotate", args),
      rect: (...args: unknown[]) => rec("rect", args),
      clip: (...args: unknown[]) => rec("clip", args),
      drawImage: (...args: unknown[]) => rec("drawImage", args),
      fillText: (...args: unknown[]) => rec("fillText", args),
      measureText: () => {
        rec("measureText");
        return { width: 10 };
      },
      createLinearGradient: (...args: unknown[]) => {
        rec("createLinearGradient", args);
        return { addColorStop: (...a: unknown[]) => rec("addColorStop", a) };
      },
      beginPath: () => rec("beginPath"),
      roundRect: (...args: unknown[]) => rec("roundRect", args),
      fill: () => rec("fill"),
    };
  }

  it("clips wipe reveals and filters blur", async () => {
    const { p, mainId } = tightPair();
    const wiped = addTransition(p, { trackId: mainId, at: 120_000, durationTicks: 40_000, type: "wipe", direction: "left" });
    const plan = buildRenderPlan(wiped);
    const frame = resolveRenderFrame(plan, 120_000);
    const ctx = recordingCtx();
    await paintCompositedFrame(ctx as never, frame, plan, 1920, 1080, { getSource: async () => null });
    // Incoming wipe emits an extra rect+clip (reveal 50% at midpoint).
    const rects = ctx.calls.filter((c) => c.m === "rect");
    expect(rects.length).toBeGreaterThanOrEqual(1);
    const blurred = addTransition(p, { trackId: mainId, at: 120_000, durationTicks: 40_000, type: "blur" });
    const bPlan = buildRenderPlan(blurred);
    const bFrame = resolveRenderFrame(bPlan, 120_000);
    const bCtx = recordingCtx();
    let sawBlur = false;
    const proxied = new Proxy(bCtx, {
      set: (target, prop, value) => {
        if (prop === "filter" && typeof value === "string" && value.includes("blur(")) sawBlur = true;
        return Reflect.set(target, prop, value);
      },
    });
    await paintCompositedFrame(proxied as never, bFrame, bPlan, 1920, 1080, { getSource: async () => null });
    expect(sawBlur).toBe(true);
  });
});

describe("findDanglingTransitions (MISSION 39)", () => {
  it("reports nothing on a healthy timeline", () => {
    const { p } = tightPair();
    const withT = addTransition(p, { trackId: p.tracks.main.id, at: 120_000, durationTicks: 20_000, type: "cross-dissolve" });
    expect(findDanglingTransitions(withT)).toEqual([]);
  });

  it("reports transitions whose cut moved away", () => {
    const { p, mainId } = tightPair();
    let q = addTransition(p, { trackId: mainId, at: 120_000, durationTicks: 20_000, type: "cross-dissolve" });
    q = addTransition(q, { trackId: mainId, at: 240_000, durationTicks: 20_000, type: "fade" });
    expect(findDanglingTransitions(q)).toEqual([]);
    // Move the right clip away: both the interior cross and the end fade
    // lose their edges (240k has no clip boundary anymore).
    const rightId = q.tracks.main.clips[1].id;
    q = moveClip(q, mainId, rightId, 300_000);
    const dangling = findDanglingTransitions(q);
    expect(dangling.map((t) => t.type).sort()).toEqual(["cross-dissolve", "fade"]);
    // A fresh fade on the clip's new end edge places fine (not dangling).
    q = addTransition(q, { trackId: mainId, at: 420_000, durationTicks: 20_000, type: "fade" });
    expect(findDanglingTransitions(q).map((t) => t.at).sort()).toEqual([120_000, 240_000]);
  });

  it("flags oversized windows (handles exhausted) as dangling", () => {
    const { p, mainId } = tightPair(10_000, 10_000);
    // 30s window on 10s clips can never place — dangling by construction.
    const t = {
      id: "t-big",
      trackId: mainId,
      at: 10_000,
      durationTicks: 30_000,
      type: "cross-dissolve" as const,
    };
    expect(findDanglingTransitions({ ...p, transitions: [t] }).map((x) => x.id)).toEqual(["t-big"]);
  });

  it("flags transitions on unknown tracks", () => {
    const { p } = tightPair();
    const t = {
      id: "t-gone",
      trackId: "no-such-track",
      at: 120_000,
      durationTicks: 20_000,
      type: "fade" as const,
    };
    expect(findDanglingTransitions({ ...p, transitions: [t] }).map((x) => x.id)).toEqual(["t-gone"]);
  });
});
