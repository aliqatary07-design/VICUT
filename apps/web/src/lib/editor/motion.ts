/**
 * Mission 16 — effective clip motion. Pure + zero-dep.
 *
 * Single source of truth for "how is this clip transformed at time T",
 * consumed by the DOM preview, the compositor, the plan renderer, and the
 * export painter. Resolution order per prop: keyframed value wins, else the
 * static `clip.transform` base, else the identity default — so plain
 * offsets/rotations/crops need no keyframes at all.
 *
 * `scale` is the legacy uniform multiplier; effective per-axis scale is
 * `scale * scaleX` (resp. Y), so pre-Mission-16 projects render identically.
 */
import { evaluateClipProp, PROP_DEFAULTS } from "./keyframes.ts";
import {
  EditorValidationError,
  isValidBlendMode,
  type AnimatableProp,
  type BlendMode,
  type Clip,
  type ClipTransform,
  type Keyframe,
  type MediaTicks,
} from "./types.ts";

export interface MotionState {
  x: number;
  y: number;
  /** Effective per-axis scale (uniform × per-axis). */
  scaleX: number;
  scaleY: number;
  /** Legacy uniform component (compat for surfaces that only know `scale`). */
  scale: number;
  rotation: number;
  anchorX: number;
  anchorY: number;
  opacity: number;
}

export interface CropState {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export interface FlipState {
  flipH: boolean;
  flipV: boolean;
}

/** Effective motion at an absolute timeline position. */
export function resolveClipMotion(clip: Clip, atTimelineTicks: MediaTicks): MotionState {
  const pick = (prop: AnimatableProp, key: keyof ClipTransform): number => {
    const keys = clip.keyframes?.[prop];
    if (keys && keys.length > 0) return evaluateClipProp(clip, prop, atTimelineTicks);
    const raw = clip.transform?.[key];
    return typeof raw === "number" ? raw : PROP_DEFAULTS[prop];
  };
  const uniform = pick("scale", "scale");
  const axisX = pick("scaleX", "scaleX");
  const axisY = pick("scaleY", "scaleY");
  return {
    x: pick("x", "x"),
    y: pick("y", "y"),
    scaleX: uniform * axisX,
    scaleY: uniform * axisY,
    scale: uniform,
    rotation: pick("rotation", "rotation"),
    anchorX: pick("anchorX", "anchorX"),
    anchorY: pick("anchorY", "anchorY"),
    opacity: pick("opacity", "opacity"),
  };
}

/** Effective crop (fractions of the fitted media box), clamped sane. */
export function resolveClipCrop(clip: Pick<Clip, "transform">): CropState {
  const t = clip.transform;
  const clamp01 = (v: unknown): number =>
    typeof v === "number" && Number.isFinite(v) ? Math.min(1, Math.max(0, v)) : 0;
  let left = clamp01(t?.cropLeft);
  let top = clamp01(t?.cropTop);
  let right = clamp01(t?.cropRight);
  let bottom = clamp01(t?.cropBottom);
  // Degenerate (opposites ≥ 1): scale down proportionally, never blank.
  if (left + right >= 1) {
    const s = 0.99 / Math.max(1e-9, left + right);
    left *= s;
    right *= s;
  }
  if (top + bottom >= 1) {
    const s = 0.99 / Math.max(1e-9, top + bottom);
    top *= s;
    bottom *= s;
  }
  return { left, top, right, bottom };
}

export function resolveClipFlip(clip: Pick<Clip, "transform">): FlipState {
  return { flipH: clip.transform?.flipH === true, flipV: clip.transform?.flipV === true };
}

/** Layer composite blend mode (absent/invalid = normal). */
export function resolveLayerBlend(clip: Pick<Clip, "transform">): BlendMode {
  const blend = clip.transform?.blend;
  return blend !== undefined && isValidBlendMode(blend) ? blend : "normal";
}

/**
 * CSS transform + origin for a motion state. One builder for the DOM
 * preview; the canvas painter applies the same operation order
 * (translate → rotate → scale about the anchor).
 */
export function layerTransformCss(motion: MotionState): { transform: string; transformOrigin: string } {
  const sx = motion.scaleX * 1;
  const sy = motion.scaleY * 1;
  return {
    transform: `translate(${motion.x}px, ${motion.y}px) rotate(${motion.rotation}deg) scale(${sx}, ${sy})`,
    transformOrigin: `${motion.anchorX * 100}% ${motion.anchorY * 100}%`,
  };
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

const TRANSFORM_RANGES: Record<string, readonly [number, number]> = {
  x: [-4096, 4096],
  y: [-4096, 4096],
  scale: [0.05, 8],
  scaleX: [0.05, 8],
  scaleY: [0.05, 8],
  rotation: [-1080, 1080],
  anchorX: [0, 1],
  anchorY: [0, 1],
  opacity: [0, 1],
  cropLeft: [0, 1],
  cropTop: [0, 1],
  cropRight: [0, 1],
  cropBottom: [0, 1],
};

export function assertValidClipTransform(
  clip: Pick<Clip, "id" | "transform">,
): void {
  const t = clip.transform;
  if (t === undefined) return;
  if (!t || typeof t !== "object" || Array.isArray(t)) {
    throw new EditorValidationError("INVALID_TRANSFORM", "clip transform must be an object", {
      clipId: clip.id,
    });
  }
  for (const [field, [min, max]] of Object.entries(TRANSFORM_RANGES)) {
    const value = (t as unknown as Record<string, unknown>)[field];
    if (value === undefined) continue;
    if (typeof value !== "number" || !Number.isFinite(value) || value < min || value > max) {
      throw new EditorValidationError("INVALID_TRANSFORM", `transform ${field} must be ${min}..${max}`, {
        clipId: clip.id,
      });
    }
  }
  for (const flag of ["flipH", "flipV"] as const) {
    const value = t[flag];
    if (value !== undefined && typeof value !== "boolean") {
      throw new EditorValidationError("INVALID_TRANSFORM", `transform ${flag} must be a boolean`, {
        clipId: clip.id,
      });
    }
  }
  if (t.blend !== undefined && !isValidBlendMode(t.blend)) {
    throw new EditorValidationError("INVALID_TRANSFORM", `unknown blend mode: ${String(t.blend)}`, {
      clipId: clip.id,
    });
  }
  const crop = resolveClipCrop({ transform: t });
  if (crop.left + crop.right >= 1 || crop.top + crop.bottom >= 1) {
    // Unreachable (resolveClipCrop normalizes), kept as an invariant guard.
    throw new EditorValidationError("INVALID_TRANSFORM", "crop opposites must sum below 1", {
      clipId: clip.id,
    });
  }
}

// ---------------------------------------------------------------------------
// Keyframe rebasing for timeline edits (media-anchored)
// ---------------------------------------------------------------------------

/**
 * Shift every key by `-startDeltaTicks` (leading trims / slips: the head of
 * the clip is gone, so keys keep their absolute firing times), then drop
 * keys outside [0, newDuration]. Pass `startDeltaTicks = 0` for pure
 * duration shrinks (trailing trims). Remap *sources* are relative to
 * `sourceIn`, so they re-glue to the media automatically — only times move.
 * Returns fresh key objects.
 */
export function shiftClipKeys(
  keys: Keyframe[],
  startDeltaTicks: number,
  newDuration: MediaTicks,
): Keyframe[] {
  const delta = Math.round(startDeltaTicks);
  const out: Keyframe[] = [];
  for (const key of [...keys].sort((a, b) => a.time - b.time)) {
    const t = key.time - delta;
    if (t < 0 || t > Math.max(0, newDuration)) continue;
    out.push({ ...key, time: t });
  }
  return out;
}

/**
 * Split a key list at clip-relative `at`: left keeps keys ≤ at, right keeps
 * keys ≥ at shifted into the second clip's frame. Same timeline convention
 * as `shiftClipKeys` (exact for every speed).
 */
export function splitKeysAt(
  keys: Keyframe[],
  atTimelineDelta: number,
  leftDuration: number,
  rightDuration: number,
): { left: Keyframe[]; right: Keyframe[] } {
  const sorted = [...keys].sort((a, b) => a.time - b.time);
  const left: Keyframe[] = [];
  const right: Keyframe[] = [];
  for (const key of sorted) {
    if (key.time <= atTimelineDelta && key.time <= leftDuration) {
      left.push({ ...key });
    }
    if (key.time >= atTimelineDelta && key.time - atTimelineDelta <= rightDuration) {
      right.push({ ...key, time: key.time - atTimelineDelta });
    }
  }
  return { left, right };
}

/**
 * Contain-fit as canvas fractions (DOM counterpart of `fitContain`): the
 * fitted media box expressed in fractions of the canvas, so layers can be
 * positioned with pure CSS %. Returns null for unknown/degenerate media.
 */
export function containFractions(
  contentW: number,
  contentH: number,
  canvasW: number,
  canvasH: number,
): { left: number; top: number; w: number; h: number } | null {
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
    return null;
  }
  const scale = Math.min(canvasW / contentW, canvasH / contentH);
  const w = (contentW * scale) / canvasW;
  const h = (contentH * scale) / canvasH;
  return { left: (1 - w) / 2, top: (1 - h) / 2, w, h };
}

/** All keyframe times on a clip (every prop + speed/remap keys), sorted. */
export function clipKeyframeMarks(
  clip: Pick<Clip, "keyframes" | "timeMap">,
): Array<{ time: MediaTicks; prop: string }> {
  const marks: Array<{ time: MediaTicks; prop: string }> = [];
  const kf = clip.keyframes as unknown as Record<string, Keyframe[]> | undefined;
  if (kf && typeof kf === "object") {
    for (const prop of Object.keys(kf).sort()) {
      const keys = kf[prop];
      if (!Array.isArray(keys)) continue;
      for (const key of keys) marks.push({ time: key.time, prop });
    }
  }
  for (const key of clip.timeMap?.speedKeys ?? []) marks.push({ time: key.time, prop: "speed" });
  for (const key of clip.timeMap?.remapKeys ?? []) marks.push({ time: key.time, prop: "remap" });
  marks.sort((a, b) => a.time - b.time || (a.prop < b.prop ? -1 : a.prop > b.prop ? 1 : 0));
  return marks;
}
