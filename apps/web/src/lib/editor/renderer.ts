/**
 * Mission 14 — deterministic frame-rendering pipeline.
 *
 * Pure + zero-dep + UI-independent: no React, no store, no DOM at import
 * time. The input is a `RenderPlan` (plain data), so the same code runs on
 * the main thread, in a Worker, in Node tests, and in a headless renderer.
 *
 * Preview parity is structural, not coincidental:
 * - lane filtering re-applies the `getActiveClipsOnTracks` rule (muted lanes
 *   never render, hidden video lanes never render, solo is per kind-group —
 *   video only, since audio lanes never form visual layers);
 * - per-layer motion/filter/source-time reuse the exact `keyframes.ts`,
 *   `effects.ts`, and `playback.ts` math that `compositor.ts` uses;
 * - captions reuse `cuesAt`, and the background resolves with the same
 *   strings as `resolveBackground`.
 * `__tests__/render.test.ts` pins `resolveRenderFrame` against
 * `composeFrame` for representative projects so any semantic drift fails
 * loudly.
 *
 * The pixel backend stays replaceable: `RenderBackend` is a small interface
 * and `animaticCardBackend` is just the default storyboard painter. A real
 * pixel decoder (video/image elements, WebCodecs, headless FFmpeg) plugs in
 * without touching the frame math or the job runner.
 */
import { cuesAt } from "./captions.ts";
import { toCssFilter } from "./effects.ts";
import { resolveCaptionStyle } from "./text.ts";
import type { RenderPlan, RenderSegment } from "./export.ts";
import {
  resolveClipCrop,
  resolveClipFlip,
  resolveClipMotion,
  resolveLayerBlend,
  type CropState,
  type FlipState,
} from "./motion.ts";
import { sourceTimeForPlayhead } from "./playback.ts";
import { collectPlanAdjustments, mergeAdjustmentEffects } from "./adjustment.ts";
import { formatTimecode, ticksPerFrame } from "./time.ts";
import {
  adjustLayerForTransition,
  placeTransition,
  transitionDirectionOf,
  type TransitionPlacement,
} from "./transitions.ts";
import type { TransitionRole } from "./transitions.ts";
import type {
  BlendMode,
  Clip,
  Effect,
  MediaTicks,
  TransitionDirection,
  TransitionType,
} from "./types.ts";

/** One painted layer, bottom → top. Mirrors `ComposedLayer` semantics. */
export interface RenderedLayer {
  clipId: string;
  trackId: string;
  trackKind: string;
  /** 0 = bottom; higher paints later (on top). */
  order: number;
  assetId?: string;
  label: string;
  /** Source-media timestamp for this frame (ticks). */
  sourceTicks: MediaTicks;
  opacity: number;
  x: number;
  y: number;
  scale: number;
  /** Mission 16 — full motion state (keys over static transform base). */
  rotation: number;
  anchorX: number;
  anchorY: number;
  scaleX: number;
  scaleY: number;
  crop: CropState;
  flip: FlipState;
  /** Mission 17 — layer composite blend mode (normal = source-over). */
  blendMode: BlendMode;
  /** Full ordered effect stack for the pixel pipeline (copied). */
  effects: Effect[];
  /** CSS filter string (`"none"` when inactive). */
  filter: string;
  /**
   * Mission 21 — text payload (absent = non-text layer). The painter burns
   * this with the shared motion (opacity/x/y/scale/rotation) so text
   * animates exactly like preview.
   */
  text?: import("./text.ts").TextStyle;
  /**
   * Mission 18 — transition context (absent = hard cut). Baked identically
   * to the compositor via `adjustLayerForTransition`.
   */
  transitionId?: string;
  transitionType?: TransitionType;
  transitionProgress?: number;
  transitionRole?: TransitionRole;
  transitionDirection?: TransitionDirection;
  transitionWipe?: { x: number; y: number; w: number; h: number };
  transitionBlurPx?: number;
}

export interface RenderedBackground {
  kind: "color" | "gradient" | "default";
  css: string;
}

/** Everything a backend needs to paint one output frame (plain data). */
export interface RenderedFrame {
  /** Index in the output sequence (0-based). */
  frameIndex: number;
  /** Timeline position of this frame (ticks). */
  atTicks: MediaTicks;
  width: number;
  height: number;
  background: RenderedBackground;
  /** Bottom → top paint order. Empty = nothing visible. */
  layers: RenderedLayer[];
  /** Live caption cues at this frame. */
  captions: Array<{ id: string; text: string }>;
  /** Mission 21 — resolved burn-in style (defaults when plan predates it). */
  captionStyle: import("./text.ts").CaptionStyle;
  /** True when no visual layer is active. */
  empty: boolean;
  /** Mission 18 — active transitions (empty = hard cuts). Mirrors compositor. */
  activeTransitions: Array<{
    transitionId: string;
    trackId: string;
    type: TransitionType;
    kind: "cross" | "fade-in" | "fade-out";
    progress: number;
  }>;
}

function segmentAsClip(segment: RenderSegment): Clip {
  return {
    id: segment.clipId,
    trackId: segment.trackId,
    name: segment.clipName,
    start: segment.startTicks,
    duration: segment.durationTicks,
    sourceIn: segment.sourceInTicks,
    speed: segment.speed,
    volume: segment.volume,
    ...(segment.assetId !== undefined ? { assetId: segment.assetId } : {}),
    ...(segment.transform !== undefined ? { transform: segment.transform } : {}),
    ...(segment.timeMap !== undefined ? { timeMap: segment.timeMap } : {}),
    ...(segment.text !== undefined ? { text: segment.text } : {}),
    keyframes: segment.keyframes as Clip["keyframes"],
    effects: segment.effects,
  } as Clip;
}

function resolvePlanBackground(plan: RenderPlan): RenderedBackground {
  const background = plan.background;
  if (background?.kind === "color") {
    return { kind: "color", css: background.color };
  }
  if (background?.kind === "gradient") {
    return {
      kind: "gradient",
      css: `linear-gradient(${background.angle}deg, ${background.from}, ${background.to})`,
    };
  }
  return { kind: "default", css: "#111" };
}

/**
 * Lane visibility for plan-space evaluation. Same rule as
 * `getActiveClipsOnTracks` restricted to visual lanes: muted lanes never
 * evaluate, hidden video lanes never evaluate, and when any video lane is
 * soloed only soloed video lanes evaluate. Audio lanes never form layers.
 */
export function isSegmentLaneVisible(
  plan: RenderPlan,
  segment: RenderSegment,
): boolean {
  const track = plan.tracks.find((t) => t.id === segment.trackId);
  if (!track) return false;
  if (track.kind === "audio") return false;
  if (track.muted) return false;
  if (!track.visible) return false;
  const videoSolo = plan.tracks.some((t) => t.kind !== "audio" && t.solo);
  if (videoSolo && !track.solo) return false;
  return true;
}

/** Clip-active test: `[start, end)` — identical to `getClipAtTime`. */
export function isSegmentActiveAt(segment: RenderSegment, at: MediaTicks): boolean {
  return at >= segment.startTicks && at < segment.endTicks;
}

// ---------------------------------------------------------------------------
// Mission 23 — per-plan frame index (WeakMap, no leaks).
//
// `resolveRenderFrame` used to cost O(videoTracks × segments) per frame
// (`filter` + full lane-clip reconstruction + per-transition lane scans +
// per-frame JSON clones). At 1000 clips that made scrub 20x slower than the
// compositor (12.6ms vs 0.6ms per 60 frames). The index is built once per
// plan identity: per-lane start-sorted segments, clip views + transition
// placements (static — only progress depends on `at`), so each frame costs
// O(videoTracks × (log lane + laneTransitions)) with tiny constants.
// ---------------------------------------------------------------------------

interface IndexedLane {
  segments: RenderSegment[];
  byClipId: Map<string, RenderSegment>;
  clipViews: Clip[];
  placements: Array<{ transition: RenderPlan["transitions"][number]; placement: TransitionPlacement }>;
}

interface PlanFrameIndex {
  videoTracks: RenderPlan["tracks"];
  videoSolo: boolean;
  lanes: Map<string, IndexedLane>;
}

const planFrameIndexCache = new WeakMap<RenderPlan, PlanFrameIndex>();

function planFrameIndex(plan: RenderPlan): PlanFrameIndex {
  const cached = planFrameIndexCache.get(plan);
  if (cached) return cached;
  const videoTracks = [...plan.tracks]
    .filter((t) => t.kind !== "audio")
    .sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  const videoSolo = videoTracks.some((t) => t.solo);
  const lanes = new Map<string, IndexedLane>();
  const byTrack = new Map<string, RenderSegment[]>();
  for (const seg of plan.segments) {
    const list = byTrack.get(seg.trackId);
    if (list) list.push(seg);
    else byTrack.set(seg.trackId, [seg]);
  }
  const transitions = plan.transitions ?? [];
  for (const track of videoTracks) {
    const segments = (byTrack.get(track.id) ?? []).slice().sort(
      (a, b) =>
        a.startTicks - b.startTicks ||
        a.trackOrder - b.trackOrder ||
        (a.clipId < b.clipId ? -1 : a.clipId > b.clipId ? 1 : 0),
    );
    const byClipId = new Map<string, RenderSegment>();
    for (const s of segments) {
      if (!byClipId.has(s.clipId)) byClipId.set(s.clipId, s);
    }
    const clipViews = segments.map((s) => segmentAsClip(s));
    const trackTransitions = transitions
      .filter((t) => t.trackId === track.id)
      .sort((a, b) => a.at - b.at || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
    const trackLike = { id: track.id, clips: clipViews };
    const placements = trackTransitions.map((transition) => ({
      transition,
      placement: placeTransition(trackLike.clips, transition),
    }));
    lanes.set(track.id, { segments, byClipId, clipViews, placements });
  }
  const index: PlanFrameIndex = { videoTracks, videoSolo, lanes };
  planFrameIndexCache.set(plan, index);
  return index;
}

/** Active segment on a start-sorted lane (binary search + linear fallback). */
function activeSegmentAt(segments: readonly RenderSegment[], at: MediaTicks): RenderSegment | undefined {
  if (segments.length === 0) return undefined;
  if (segments.length < 24) return segments.find((s) => isSegmentActiveAt(s, at));
  let lo = 0;
  let hi = segments.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (segments[mid].startTicks <= at) lo = mid + 1;
    else hi = mid;
  }
  const candidate = lo > 0 ? segments[lo - 1] : undefined;
  if (candidate && isSegmentActiveAt(candidate, at)) return candidate;
  if (candidate !== undefined && lo > 1 && segments[lo - 2].startTicks > candidate.startTicks) {
    return segments.find((s) => isSegmentActiveAt(s, at));
  }
  return undefined;
}

/** Manual deep copy of the small text payload (cheaper than JSON round-trip). */
function copyTextStyle(text: NonNullable<RenderSegment["text"]>): NonNullable<RenderSegment["text"]> {
  return {
    ...text,
    position: { ...text.position },
    ...(text.anchor !== undefined ? { anchor: { ...text.anchor } } : {}),
    ...(text.stroke !== undefined ? { stroke: { ...text.stroke } } : {}),
    ...(text.shadow !== undefined ? { shadow: { ...text.shadow } } : {}),
    ...(text.background !== undefined ? { background: { ...text.background } } : {}),
  };
}



/**
 * Resolve the full layer stack at a playhead from the plan alone.
 * Deterministic: same plan + time always yields the same frame.
 *
 * Mission 18 — transition-aware, mirroring `composeFrame` exactly: a lane
 * with an active cross emits two layers (outgoing below incoming) with the
 * same `adjustLayerForTransition` baking (same canvas dims, same progress
 * math). Lane filtering, motion, source-time, and filter strings all reuse
 * the compositor's inputs, so preview/export parity is structural.
 */
export function resolveRenderFrame(
  plan: RenderPlan,
  at: MediaTicks,
  frameIndex = 0,
): RenderedFrame {
  const atTicks = Math.round(at);
  const { videoTracks, videoSolo, lanes } = planFrameIndex(plan);
  const layers: RenderedLayer[] = [];
  const activeTransitions: RenderedFrame["activeTransitions"] = [];

  function buildLayer(
    segment: RenderSegment,
    order: number,
    transition?: {
      id: string;
      type: TransitionType;
      progress: number;
      role: TransitionRole;
      direction: TransitionDirection;
      kind: "cross" | "fade-in" | "fade-out";
    },
  ): RenderedLayer {
    const clip = segmentAsClip(segment);
    // Mission 16 — same motion resolution as the compositor (keys over
    // static base; timemap-aware source time).
    const motion = resolveClipMotion(clip, atTicks);
    let opacity = motion.opacity;
    let x = motion.x;
    let y = motion.y;
    let scaleX = motion.scaleX;
    let scaleY = motion.scaleY;
    let wipe: RenderedLayer["transitionWipe"];
    let blurPx: number | undefined;
    if (transition) {
      const adjusted = adjustLayerForTransition(
        { opacity, x, y, scaleX, scaleY },
        plan.width,
        plan.height,
        transition.type,
        transition.progress,
        transition.role,
        transition.direction,
        transition.kind,
      );
      opacity = adjusted.opacity;
      x = adjusted.x;
      y = adjusted.y;
      scaleX = adjusted.scaleX;
      scaleY = adjusted.scaleY;
      wipe = adjusted.wipe;
      if (adjusted.blurPx > 0) blurPx = adjusted.blurPx;
    }
    // Mission 25 — adjustment layers above this lane grade the picture
    // (own effects first, then bottom → top — same merge as preview).
    const scopes = collectPlanAdjustments(plan.adjustments ?? [], plan.tracks, segment.trackOrder, atTicks);
    const graded = mergeAdjustmentEffects(segment.effects, scopes);
    let filter = toCssFilter(graded);
    if (blurPx !== undefined && blurPx > 0.001) {
      filter = filter === "none" ? `blur(${blurPx.toFixed(3)}px)` : `${filter} blur(${blurPx.toFixed(3)}px)`;
    }
    return {
      clipId: segment.clipId,
      trackId: segment.trackId,
      trackKind: segment.trackKind,
      order,
      ...(segment.assetId !== undefined ? { assetId: segment.assetId } : {}),
      label: segment.clipName,
      sourceTicks: sourceTimeForPlayhead(clip, atTicks),
      opacity,
      x,
      y,
      scale: motion.scale,
      rotation: motion.rotation,
      anchorX: motion.anchorX,
      anchorY: motion.anchorY,
      scaleX,
      scaleY,
      crop: resolveClipCrop(clip),
      flip: resolveClipFlip(clip),
      blendMode: resolveLayerBlend(clip),
      ...(segment.text !== undefined ? { text: copyTextStyle(segment.text) } : {}),
      effects: graded.map((e) => ({
        ...e,
        ...(e.params !== undefined ? { params: { ...e.params } } : {}),
        ...(e.mask !== undefined ? { mask: { ...e.mask } } : {}),
      })),
      filter,
      ...(transition
        ? {
            transitionId: transition.id,
            transitionType: transition.type,
            transitionProgress: transition.progress,
            transitionRole: transition.role,
            transitionDirection: transition.direction,
            ...(wipe ? { transitionWipe: wipe } : {}),
            ...(blurPx !== undefined ? { transitionBlurPx: blurPx } : {}),
          }
        : {}),
    };
  }

  for (const track of videoTracks) {
    if (track.muted) continue;
    if (!track.visible) continue;
    if (videoSolo && !track.solo) continue;
    const lane = lanes.get(track.id);
    if (!lane) continue;
    // Precomputed placements are static per plan; only the window test +
    // progress depend on `at` (same order + math as `resolveTransitionAt`).
    let transitionHit: {
      transition: (typeof lane.placements)[number]["transition"];
      kind: "cross" | "fade-in" | "fade-out";
      leftId?: string;
      rightId?: string;
      progress: number;
    } | null = null;
    for (const { transition, placement } of lane.placements) {
      if (placement.kind === "dangling" || !placement.window) continue;
      const { start, end } = placement.window;
      if (atTicks >= start && atTicks < end) {
        const progress = Math.min(
          0.999999999,
          Math.max(0, (atTicks - start) / transition.durationTicks),
        );
        if (placement.kind === "cross" && placement.left && placement.right) {
          transitionHit = {
            transition,
            kind: "cross",
            leftId: placement.left.id,
            rightId: placement.right.id,
            progress,
          };
        } else if (placement.kind === "fade-in" && placement.right) {
          transitionHit = {
            transition,
            kind: "fade-in",
            rightId: placement.right.id,
            progress,
          };
        } else if (placement.kind === "fade-out" && placement.left) {
          transitionHit = {
            transition,
            kind: "fade-out",
            leftId: placement.left.id,
            progress,
          };
        } else {
          continue;
        }
        break;
      }
    }
    if (transitionHit && transitionHit.kind === "cross" && transitionHit.leftId && transitionHit.rightId) {
      const leftSeg = lane.byClipId.get(transitionHit.leftId);
      const rightSeg = lane.byClipId.get(transitionHit.rightId);
      if (!leftSeg || !rightSeg) continue;
      activeTransitions.push({
        transitionId: transitionHit.transition.id,
        trackId: track.id,
        type: transitionHit.transition.type,
        kind: "cross",
        progress: transitionHit.progress,
      });
      const direction = transitionDirectionOf(transitionHit.transition);
      layers.push(
        buildLayer(leftSeg, layers.length, {
          id: transitionHit.transition.id,
          type: transitionHit.transition.type,
          progress: transitionHit.progress,
          role: "outgoing",
          direction,
          kind: "cross",
        }),
      );
      layers.push(
        buildLayer(rightSeg, layers.length, {
          id: transitionHit.transition.id,
          type: transitionHit.transition.type,
          progress: transitionHit.progress,
          role: "incoming",
          direction,
          kind: "cross",
        }),
      );
      continue;
    }
    if (transitionHit && (transitionHit.kind === "fade-in" || transitionHit.kind === "fade-out")) {
      const wantedId = transitionHit.kind === "fade-in" ? transitionHit.rightId : transitionHit.leftId;
      const seg = wantedId !== undefined ? lane.byClipId.get(wantedId) : undefined;
      if (!seg) continue;
      activeTransitions.push({
        transitionId: transitionHit.transition.id,
        trackId: track.id,
        type: transitionHit.transition.type,
        kind: transitionHit.kind,
        progress: transitionHit.progress,
      });
      const direction = transitionDirectionOf(transitionHit.transition);
      layers.push(
        buildLayer(seg, layers.length, {
          id: transitionHit.transition.id,
          type: transitionHit.transition.type,
          progress: transitionHit.progress,
          role: transitionHit.kind === "fade-in" ? "incoming" : "outgoing",
          direction,
          kind: transitionHit.kind,
        }),
      );
      continue;
    }
    const seg = activeSegmentAt(lane.segments, atTicks);
    if (seg) layers.push(buildLayer(seg, layers.length));
  }
  const captions = cuesAt(plan.captions, atTicks).map((c) => ({ id: c.id, text: c.text }));
  return {
    frameIndex,
    atTicks,
    width: plan.width,
    height: plan.height,
    background: resolvePlanBackground(plan),
    layers,
    captions,
    captionStyle: resolveCaptionStyle(
      (plan.captionStyle ?? undefined) as import("./text.ts").CaptionStyle | undefined,
    ),
    empty: layers.length === 0,
    activeTransitions,
  };
}

/** Topmost layer (undefined when nothing is visible). */
export function topmostRenderedLayer(frame: RenderedFrame): RenderedLayer | undefined {
  return frame.layers.length > 0 ? frame.layers[frame.layers.length - 1] : undefined;
}

/** Number of output frames for the plan at its own fps (0 when empty). */
export function planFrameCount(plan: RenderPlan): number {
  if (plan.durationTicks <= 0) return 0;
  const tpf = ticksPerFrame(plan.fps);
  if (!Number.isFinite(tpf) || tpf <= 0) return 0;
  return Math.ceil(plan.durationTicks / tpf);
}

/**
 * Exact timeline position of every output frame: `i * ticksPerFrame`.
 * Frame 0 is always timeline zero; spacing is exact (no float drift).
 */
export function planFrameTicks(plan: RenderPlan): MediaTicks[] {
  const count = planFrameCount(plan);
  const tpf = ticksPerFrame(plan.fps);
  const times: MediaTicks[] = [];
  for (let i = 0; i < count; i++) times.push(i * tpf);
  return times;
}

// ---------------------------------------------------------------------------
// Replaceable pixel backend
// ---------------------------------------------------------------------------

/**
 * A pixel backend paints resolved frames onto a 2D canvas. Backends own all
 * media decoding (video/image elements, WebCodecs, placeholders); the frame
 * math above never changes when a backend is swapped.
 */
export interface RenderBackend {
  readonly name: string;
  drawFrame(
    ctx: CanvasRenderingContext2D,
    frame: RenderedFrame,
    plan: RenderPlan,
  ): void;
}

const LANE_COLORS: Record<string, string> = {
  main: "#7c3aed",
  overlay: "#2563eb",
  audio: "#16a34a",
};

function paintBackground(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
  frame: RenderedFrame,
  plan: RenderPlan,
): void {
  const background = plan.background;
  if (background?.kind === "color") {
    ctx.fillStyle = background.color;
    ctx.fillRect(0, 0, width, height);
    return;
  }
  if (background?.kind === "gradient") {
    const angle = ((background.angle ?? 135) * Math.PI) / 180;
    const gradient = ctx.createLinearGradient(
      width / 2 - (Math.cos(angle) * width) / 2,
      height / 2 - (Math.sin(angle) * height) / 2,
      width / 2 + (Math.cos(angle) * width) / 2,
      height / 2 + (Math.sin(angle) * height) / 2,
    );
    gradient.addColorStop(0, background.from);
    gradient.addColorStop(1, background.to);
    ctx.fillStyle = gradient;
    ctx.fillRect(0, 0, width, height);
    return;
  }
  ctx.fillStyle = frame.layers.length > 0 ? frame.background.css : "#111111";
  ctx.fillRect(0, 0, width, height);
}

/**
 * Default storyboard backend: paints the topmost layer as a labeled card
 * (same visual language as the animatic export) with opacity/filter applied
 * and the live caption line. Needs no media bytes, so it runs anywhere a 2D
 * context exists. Replace with a decoding backend for final renders.
 *
 * Mission 21 — text layers burn their styled text (same style object the
 * composited painter uses) and captions burn with the resolved caption
 * style, so the storyboard, preview, and export agree on words.
 */
export const animaticCardBackend: RenderBackend = {
  name: "animatic-card",
  drawFrame(ctx, frame, plan) {
    const width = Math.max(2, frame.width);
    const height = Math.max(2, frame.height);
    paintBackground(ctx, width, height, frame, plan);
    const top = topmostRenderedLayer(frame);
    const hasBackdrop = plan.background !== null;
    const cardColor = top ? (LANE_COLORS[top.trackKind] ?? "#444444") : "#111111";
    ctx.save();
    try {
      ctx.globalAlpha = top ? Math.min(1, Math.max(0, top.opacity)) : 1;
      if (top && top.filter !== "none") ctx.filter = top.filter;
      // Mission 16 — storyboard cards rotate with the layer (translate/scale
      // stay card-fitted; the full model lives in the composited painter).
      if (top && top.rotation !== 0) {
        ctx.translate(width / 2, height / 2);
        ctx.rotate((top.rotation * Math.PI) / 180);
        ctx.translate(-width / 2, -height / 2);
      }
      if (hasBackdrop && top) {
        const inset = Math.round(Math.min(width, height) * 0.06);
        ctx.fillStyle = cardColor;
        ctx.beginPath();
        ctx.roundRect(inset, inset, width - inset * 2, height - inset * 2, Math.round(inset / 2));
        ctx.fill();
      } else if (!hasBackdrop && top) {
        ctx.fillStyle = cardColor;
        ctx.fillRect(0, 0, width, height);
      }
      // Mission 21 — prefer the text payload over the clip name so lower
      // thirds read as words even in the storyboard.
      const label =
        top?.text?.text ??
        (top ? top.label : frame.empty && frame.captions.length === 0 ? "— empty —" : "♪ audio only");
      const sub = formatTimecode(frame.atTicks, plan.fps);
      ctx.fillStyle = "rgba(255,255,255,0.92)";
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      const titleSize = Math.max(16, Math.round(width / 16));
      // Text layers use their own family/weight at storyboard scale.
      ctx.font = top?.text
        ? `${top.text.fontWeight} ${titleSize}px ${top.text.fontFamily}, system-ui, sans-serif`
        : `600 ${titleSize}px system-ui, sans-serif`;
      if (top?.text) ctx.fillStyle = top.text.color;
      ctx.fillText(label.slice(0, 120), width / 2, height / 2 - titleSize * 0.4, width * 0.9);
      ctx.font = `400 ${Math.max(12, Math.round(width / 40))}px system-ui, sans-serif`;
      ctx.fillStyle = "rgba(255,255,255,0.75)";
      ctx.fillText(sub.slice(0, 80), width / 2, height / 2 + titleSize * 0.7, width * 0.9);
      if (frame.captions.length > 0) {
        const cs = frame.captionStyle;
        const capSize = Math.max(14, Math.round((cs.fontSizePx / 1920) * width * 2));
        ctx.font = `${cs.fontWeight} ${capSize}px ${cs.fontFamily}, system-ui, sans-serif`;
        ctx.fillStyle = cs.color;
        const y = cs.placement === "top" ? height * 0.08 + capSize : height - titleSize * 1.2;
        ctx.fillText(
          frame.captions.map((c) => c.text.split("\n")[0]).join(" / ").slice(0, 80),
          width / 2,
          y,
          width * 0.9,
        );
      }
    } finally {
      ctx.restore();
    }
    ctx.filter = "none";
    ctx.globalAlpha = 1;
  },
};
