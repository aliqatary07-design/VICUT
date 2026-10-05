/**
 * Mission 11 — true video compositor foundation.
 *
 * Pure + zero-dep: `composeFrame()` is the single source of truth for "what
 * is visible at playhead T", consumed by the DOM preview today and by canvas /
 * pixel renderers tomorrow. Nothing downstream depends on DOM specifics, so
 * the rendering backend stays replaceable.
 *
 * Deterministic layer ordering (bottom → top):
 *   1. the main track,
 *   2. overlay tracks in array order (later = higher),
 *   audio lanes never form visual layers.
 * Mute/solo/visibility filter exactly like timeline evaluation (muted lanes
 * never render; hidden video lanes never render; solo is per kind-group).
 * This one ordering drives preview AND export — the old preview/export
 * z-order divergence (each picked a different "top" clip) is gone.
 *
 * Per layer: evaluated opacity/x/y/scale (keyframes), CSS filter string,
 * asset identity (clips resolve by assetId only), and an explicit status:
 * ready (playable URL), missing (assetId with no playable bytes), or
 * unattached (hand-made clips with no asset — name cards, the legacy path).
 *
 * No advanced effects or transitions: the filter string carries today's five
 * filters; masks/chroma/blends arrive with their own models later.
 */
import { cuesAt, getCaptions } from "./captions.ts";
import { toCssFilter } from "./effects.ts";
import { assetIndexFor, findAssetForClipIndexed, type MediaAsset } from "./media.ts";
import { collectAdjustmentsForLayer, mergeAdjustmentEffects } from "./adjustment.ts";
import { expandCompoundClip } from "./compound.ts";
import { resolveMulticamSource } from "./multicam.ts";
import { sourceTimeForPlayhead } from "./playback.ts";
import { resolvePlaybackAsset } from "./proxy.ts";
import { getClipAtTime } from "./timeline.ts";
import { resolveCaptionStyle } from "./text.ts";
import {
  resolveClipCrop,
  resolveClipFlip,
  resolveClipMotion,
  resolveLayerBlend,
  type CropState,
  type FlipState,
} from "./motion.ts";
import { getActiveClipsOnTracks } from "./timeline.ts";
import {
  adjustLayerForTransition,
  resolveTransitionAt,
  transitionDirectionOf,
  type TransitionRole,
} from "./transitions.ts";
import type {
  BlendMode,
  Clip,
  Effect,
  MediaTicks,
  Project,
  Track,
  TrackKind,
  TransitionDirection,
  TransitionType,
} from "./types.ts";

export type LayerStatus = "ready" | "missing" | "unattached";

export interface ComposedLayer {
  clipId: string;
  trackId: string;
  trackKind: TrackKind;
  /** 0 = bottom (main); higher = painted later (on top). */
  order: number;
  /** Source clip (reference — future renderers read keyframes/effects). */
  clip: Clip;
  assetId?: string;
  /**
   * Mission 25 — proxy rendition decoded for this layer (absent = original).
   * Identity (`assetId`) stays the original; `url` points at the proxy bytes.
   */
  proxyAssetId?: string;
  isProxy?: boolean;
  assetKind?: "video" | "image";
  status: LayerStatus;
  /** Playable session URL (present only when status is ready). */
  url?: string;
  /** Evaluated animation values at the composed playhead. */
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
  /** CSS filter string (`"none"` when inactive). */
  filter: string;
  /**
   * Mission 25 — source-media timestamp for this frame (ticks). Multicam
   * resolves through the active angle; mirrors `RenderedLayer.sourceTicks`
   * so preview and export seek the same media.
   */
  sourceTicks: MediaTicks;
  label: string;
  /**
   * Mission 18 — transition context (absent = hard cut). `opacity`/`x`/`y`/
   * `scaleX`/`scaleY` are already baked via `adjustLayerForTransition`;
   * `transitionWipe` (incoming-only reveal rect, canvas fractions) and
   * `transitionBlurPx` are consumed by painters. Preview and export share
   * the same baking, so they agree exactly.
   */
  transitionId?: string;
  transitionType?: TransitionType;
  transitionProgress?: number;
  transitionRole?: TransitionRole;
  transitionDirection?: TransitionDirection;
  transitionWipe?: { x: number; y: number; w: number; h: number };
  transitionBlurPx?: number;
}

export interface ActiveTransitionSummary {
  transitionId: string;
  trackId: string;
  type: TransitionType;
  kind: "cross" | "fade-in" | "fade-out";
  progress: number;
}

export interface ResolvedBackground {
  kind: "color" | "gradient" | "default";
  /** CSS background value for the canvas element. */
  css: string;
}

export interface ComposedFrame {
  width: number;
  height: number;
  background: ResolvedBackground;
  /** Bottom → top paint order. Empty = nothing visible (legacy fallback). */
  layers: ComposedLayer[];
  /** Mission 18 — active transitions at the playhead (empty = hard cuts). */
  activeTransitions: ActiveTransitionSummary[];
  /**
   * Mission 21 — live caption cues at the playhead (same `cuesAt` rule as
   * the renderer) + resolved burn-in style. Preview reads this directly so
   * it can never drift from export.
   */
  captions: Array<{ id: string; text: string }>;
  captionStyle: import("./text.ts").CaptionStyle;
}

/** Canvas dimensions come from the project — never a hardcoded aspect. */
export function resolveCanvas(project: Project): { width: number; height: number } {
  return { width: project.width, height: project.height };
}

/** Canvas background: project setting or the dark default. */
export function resolveBackground(project: Project): ResolvedBackground {
  const background = project.background;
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

/** Video lanes in bottom → top paint order (audio excluded by callers). */
export function orderedVideoTracks(project: Project): Track[] {
  return [project.tracks.main, ...project.tracks.overlay];
}

/**
 * The full layer stack at a playhead. Deterministic: same project + time +
 * asset set always yields the same frame, whatever backend paints it.
 *
 * Mission 18 — transition-aware: a track with an active transition emits
 * two layers (outgoing below incoming) with baked opacity/offsets/scales;
 * wipe/blur extras ride as `transitionWipe`/`transitionBlurPx`. Mute/hide/
 * solo filter exactly like before (transition peers never escape a filtered
 * lane), and multi-track stacking stays bottom → top.
 */
export function composeFrame(
  project: Project,
  playhead: MediaTicks,
  assets: MediaAsset[],
): ComposedFrame {
  const { width, height } = resolveCanvas(project);
  const videoTracks = orderedVideoTracks(project);
  // Same lane-state rule as timeline evaluation (per kind-group solo).
  const videoSolo = videoTracks.some((t) => t.solo === true);
  const layers: ComposedLayer[] = [];
  const activeTransitions: ActiveTransitionSummary[] = [];
  const transitions = project.transitions ?? [];

  // Mission 23 — O(1) asset lookups on the 60Hz scrub path (same
  // identity semantics as `findAssetForClip`, indexed by stable id).
  const assetIndex = assetIndexFor(assets);

  function buildLayer(
    track: Track,
    clip: Clip,
    order: number,
    transition?: {
      id: string;
      type: TransitionType;
      progress: number;
      role: TransitionRole;
      direction: TransitionDirection;
      kind: "cross" | "fade-in" | "fade-out";
    },
    extraEffects: Effect[] = [],
  ): ComposedLayer {
    // Mission 25 — multicam resolves to the active angle's media for lookup
    // (the parent carries no assetId by validation). Source-time math below
    // uses the same effective source so picture and sound agree.
    const mcSource = clip.multicam !== undefined ? resolveMulticamSource(clip) : null;
    const lookupClip = mcSource ? { assetId: mcSource.assetId } : clip;
    const matched = findAssetForClipIndexed(assetIndex, lookupClip);
    // Mission 25 — proxy workflow: preview decodes the lightweight rendition
    // when the link is ready + enabled + present (export still uses the
    // original via the render plan). Identity stays the original asset.
    const proxyResolution =
      matched?.proxy !== undefined
        ? resolvePlaybackAsset(matched, (id) => assetIndex.has(id))
        : null;
    const proxyAsset =
      proxyResolution?.isProxy === true ? assetIndex.get(proxyResolution.assetId) : undefined;
    const playable =
      proxyAsset?.objectUrl !== undefined
        ? proxyAsset
        : matched?.objectUrl
          ? matched
          : undefined;
    // Mission 25 — multicam parents carry media on their angles: presence
    // is judged on the resolved source, not the parent assetId.
    const hasMedia = (mcSource ? mcSource.assetId : clip.assetId) !== undefined;
    const status: LayerStatus = !hasMedia
      ? "unattached"
      : playable
        ? "ready"
        : "missing";
    // Mission 16 — one motion resolution for every consumer (preview,
    // plan renderer, export painter); x/y/scale/opacity stay winner-take-all
    // compatible with the Phase 3 fields.
    const motion = resolveClipMotion(clip, playhead);
    let opacity = motion.opacity;
    let x = motion.x;
    let y = motion.y;
    let scaleX = motion.scaleX;
    let scaleY = motion.scaleY;
    let wipe: ComposedLayer["transitionWipe"];
    let blurPx: number | undefined;
    if (transition) {
      const adjusted = adjustLayerForTransition(
        { opacity, x, y, scaleX, scaleY },
        width,
        height,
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
    // Transition blur rides the CSS filter (same px preview + export compute;
    // the pixel pipeline stays for clip effects only).
    // Mission 25 — adjustment grades merge after the layer's own effects
    // (same order as the plan renderer).
    let filter = toCssFilter([...(clip.effects ?? []), ...extraEffects]);
    if (blurPx !== undefined && blurPx > 0.001) {
      filter = filter === "none" ? `blur(${blurPx.toFixed(3)}px)` : `${filter} blur(${blurPx.toFixed(3)}px)`;
    }
    return {
      clipId: clip.id,
      trackId: track.id,
      trackKind: track.kind,
      order,
      clip,
      assetId: mcSource ? mcSource.assetId : clip.assetId,
      ...(proxyResolution?.isProxy === true ? { proxyAssetId: proxyResolution.assetId, isProxy: true as const } : {}),
      assetKind:
        playable?.kind === "video" || playable?.kind === "image" ? playable.kind : undefined,
      status,
      url: playable?.objectUrl,
      // Mission 25 — angle-aware source time (parent sourceIn is inert for
      // multicam; the active angle's offset drives the seek).
      sourceTicks: sourceTimeForPlayhead(
        mcSource ? { ...clip, sourceIn: mcSource.sourceIn } : clip,
        playhead,
      ),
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
      filter,
      label: clip.name,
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

  // Mission 25 — compound containers expand to their active children so the
  // preview shows the same nested stack the export plan flattens (parent
  // posters never render; transitions on compound boundaries apply to the
  // expanded children with the same progress/role). Adjustment layers are
  // grades, not picture: they never emit layers but grade every picture
  // layer strictly below them (same rule as the plan renderer).
  const trackOrderOf = new Map(videoTracks.map((t, i) => [t.id, i] as const));
  function gradeFor(trackId: string): Effect[] {
    const scopes = collectAdjustmentsForLayer(
      project,
      (id) => trackOrderOf.get(id) ?? 0,
      trackOrderOf.get(trackId) ?? 0,
      playhead,
      videoSolo,
    );
    return mergeAdjustmentEffects(undefined, scopes);
  }
  function layersForClip(
    track: Track,
    clip: Clip,
    transition?: {
      id: string;
      type: TransitionType;
      progress: number;
      role: TransitionRole;
      direction: TransitionDirection;
      kind: "cross" | "fade-in" | "fade-out";
    },
  ): void {
    // Adjustment layers occupy lane space but render no picture.
    if (clip.adjustment !== undefined) return;
    if (clip.compound === undefined) {
      layers.push(buildLayer(track, clip, layers.length, transition, gradeFor(track.id)));
      return;
    }
    for (const child of expandCompoundClip(clip, track.id)) {
      if (playhead >= child.start && playhead < child.start + child.duration) {
        layers.push(buildLayer(track, child, layers.length, transition, gradeFor(track.id)));
      }
    }
  }

  for (const track of videoTracks) {
    if (track.muted) continue;
    if (track.visible === false) continue;
    if (videoSolo && track.solo !== true) continue;
    const resolved = resolveTransitionAt(track, transitions, playhead);
    if (resolved && resolved.kind === "cross" && resolved.left && resolved.right) {
      activeTransitions.push({
        transitionId: resolved.transition.id,
        trackId: track.id,
        type: resolved.transition.type,
        kind: "cross",
        progress: resolved.progress,
      });
      const direction = transitionDirectionOf(resolved.transition);
      layersForClip(track, resolved.left, {
        id: resolved.transition.id,
        type: resolved.transition.type,
        progress: resolved.progress,
        role: "outgoing",
        direction,
        kind: "cross",
      });
      layersForClip(track, resolved.right, {
        id: resolved.transition.id,
        type: resolved.transition.type,
        progress: resolved.progress,
        role: "incoming",
        direction,
        kind: "cross",
      });
      continue;
    }
    if (resolved && (resolved.kind === "fade-in" || resolved.kind === "fade-out")) {
      const clip = resolved.kind === "fade-in" ? resolved.right : resolved.left;
      if (!clip) continue;
      activeTransitions.push({
        transitionId: resolved.transition.id,
        trackId: track.id,
        type: resolved.transition.type,
        kind: resolved.kind,
        progress: resolved.progress,
      });
      const direction = transitionDirectionOf(resolved.transition);
      layersForClip(track, clip, {
        id: resolved.transition.id,
        type: resolved.transition.type,
        progress: resolved.progress,
        role: resolved.kind === "fade-in" ? "incoming" : "outgoing",
        direction,
        kind: resolved.kind,
      });
      continue;
    }
    // Hard cut (or dangling transition): single active clip, if any
    // (binary search on the start-sorted lane — see `getClipAtTime`).
    const clip = getClipAtTime(track, playhead);
    if (clip) layersForClip(track, clip);
  }
  // Mission 21 — captions ride the frame so preview reads the same cues +
  // style the export burn-in uses (cuesAt rule shared with renderer).
  const captions = cuesAt(getCaptions(project), playhead).map((c) => ({ id: c.id, text: c.text }));
  return {
    width,
    height,
    background: resolveBackground(project),
    layers,
    activeTransitions,
    captions,
    captionStyle: resolveCaptionStyle(project.captionStyle),
  };
}

/** Topmost layer (undefined when nothing is visible). */
export function topmostLayer(frame: ComposedFrame): ComposedLayer | undefined {
  return frame.layers.length > 0 ? frame.layers[frame.layers.length - 1] : undefined;
}

/**
 * Topmost active clip without asset knowledge (storyboard/export paths).
 * Uses the same ordering as `composeFrame`, so preview and export agree.
 */
export function topmostActiveClip(
  project: Project,
  at: MediaTicks,
): { track: Track; clip: Clip } | undefined {
  const active = getActiveClipsOnTracks(orderedVideoTracks(project), at);
  return active.length > 0 ? active[active.length - 1] : undefined;
}

/** True when any non-audio clip (playable or not) is active. */
export function hasVideoAt(project: Project, at: MediaTicks): boolean {
  return topmostActiveClip(project, at) !== undefined;
}

export interface FitRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

/**
 * Contain-fit of content inside a canvas (letterbox/pillarbox), in canvas
 * pixels with origin at the canvas top-left. Degenerate content (zero or
 * negative dimensions, non-finite) falls back to the full canvas.
 */
export function fitContain(
  contentW: number,
  contentH: number,
  canvasW: number,
  canvasH: number,
): FitRect {
  if (
    !Number.isFinite(contentW) ||
    !Number.isFinite(contentH) ||
    !Number.isFinite(canvasW) ||
    !Number.isFinite(canvasH) ||
    contentW <= 0 ||
    contentH <= 0 ||
    canvasW <= 0 ||
    canvasH <= 0
  ) {
    return { x: 0, y: 0, w: Math.max(0, canvasW), h: Math.max(0, canvasH) };
  }
  const scale = Math.min(canvasW / contentW, canvasH / contentH);
  const w = contentW * scale;
  const h = contentH * scale;
  return { x: (canvasW - w) / 2, y: (canvasH - h) / 2, w, h };
}
