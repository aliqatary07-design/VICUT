/**
 * Mission 16 — keyframe animation. Pure + zero-dep.
 * Keyframe `time` is relative to its clip start (ticks), so moves/trims
 * keep animation attached. Evaluation clamps outside the outer keys.
 *
 * Props cover the full static transform (`motion.ts` resolves keys over
 * static base values, so plain offsets need no keyframes at all). Easings
 * are the Phase 3 quad set plus cubics, smoothstep, and CSS-style
 * cubic-bezier via per-key handles.
 */
import { EditorValidationError, generateId } from "./types.ts";
import type {
  AnimatableProp,
  BezierHandles,
  Clip,
  Easing,
  Keyframe,
  MediaTicks,
} from "./types.ts";

export const ANIMATABLE_PROPS: readonly AnimatableProp[] = [
  "opacity",
  "scale",
  "scaleX",
  "scaleY",
  "x",
  "y",
  "rotation",
  "anchorX",
  "anchorY",
];

export const EASINGS: readonly Easing[] = [
  "linear",
  "easeIn",
  "easeOut",
  "easeInOut",
  "step",
  "easeInCubic",
  "easeOutCubic",
  "easeInOutCubic",
  "smooth",
  "bezier",
];

export function isValidEasing(easing: unknown): easing is Easing {
  return typeof easing === "string" && (EASINGS as readonly string[]).includes(easing);
}

export const PROP_DEFAULTS: Record<AnimatableProp, number> = {
  opacity: 1,
  scale: 1,
  scaleX: 1,
  scaleY: 1,
  x: 0,
  y: 0,
  rotation: 0,
  anchorX: 0.5,
  anchorY: 0.5,
};

export const PROP_RANGES: Record<AnimatableProp, readonly [number, number]> = {
  opacity: [0, 1],
  scale: [0.05, 8],
  scaleX: [0.05, 8],
  scaleY: [0.05, 8],
  x: [-4096, 4096],
  y: [-4096, 4096],
  rotation: [-1080, 1080],
  anchorX: [0, 1],
  anchorY: [0, 1],
};

export function validateKeyframeValue(prop: AnimatableProp, value: number): void {
  const [min, max] = PROP_RANGES[prop];
  if (!Number.isFinite(value) || value < min || value > max) {
    throw new EditorValidationError(
      "INVALID_KEYFRAME",
      `${prop} must be ${min}..${max}, got ${value}`,
    );
  }
}

export function validateBezierHandles(handles: BezierHandles): void {
  const { x1, y1, x2, y2 } = handles;
  for (const [name, v] of [["x1", x1], ["y1", y1], ["x2", x2], ["y2", y2]] as const) {
    if (!Number.isFinite(v)) {
      throw new EditorValidationError("INVALID_KEYFRAME", `bezier handle ${name} must be finite`);
    }
  }
  if (x1 < 0 || x1 > 1 || x2 < 0 || x2 > 1) {
    throw new EditorValidationError("INVALID_KEYFRAME", "bezier handle x1/x2 must be 0..1");
  }
}

/**
 * Deterministic cubic-bezier easing (CSS semantics). Solves x(t) = input via
 * Newton-Raphson with a bisection fallback — fixed iteration budget, no
 * randomness, identical results on every platform (same inputs → same bits
 * up to float determinism of the operation order, which is fixed here).
 */
export function cubicBezierEasing(t: number, handles: BezierHandles): number {
  const x = Math.min(1, Math.max(0, t));
  const { x1, y1, x2, y2 } = handles;
  // Fast paths for the linear identity.
  if (x1 === y1 && x2 === y2) return x;
  if (x <= 0) return 0;
  if (x >= 1) return 1;
  const sampleX = (s: number): number =>
    3 * (1 - s) * (1 - s) * s * x1 + 3 * (1 - s) * s * s * x2 + s * s * s;
  const sampleY = (s: number): number =>
    3 * (1 - s) * (1 - s) * s * y1 + 3 * (1 - s) * s * s * y2 + s * s * s;
  const sampleDX = (s: number): number =>
    3 * (1 - s) * (1 - s) * x1 + 6 * (1 - s) * s * (x2 - x1) + 3 * s * s * (1 - x2);
  let s = x;
  for (let i = 0; i < 8; i++) {
    const err = sampleX(s) - x;
    if (Math.abs(err) < 1e-7) return sampleY(s);
    const d = sampleDX(s);
    if (Math.abs(d) < 1e-7) break;
    s = Math.min(1, Math.max(0, s - err / d));
  }
  // Bisection fallback (flat-slope regions Newton cannot cross).
  let lo = 0;
  let hi = 1;
  s = x;
  for (let i = 0; i < 24; i++) {
    s = (lo + hi) / 2;
    const err = sampleX(s) - x;
    if (Math.abs(err) < 1e-7) break;
    if (err < 0) lo = s;
    else hi = s;
  }
  return sampleY(s);
}

export function applyEasing(t: number, easing: Easing, handles?: BezierHandles): number {
  const x = Math.min(1, Math.max(0, t));
  switch (easing) {
    case "linear":
      return x;
    case "easeIn":
      return x * x;
    case "easeOut":
      return 1 - (1 - x) * (1 - x);
    case "easeInOut":
      return x < 0.5 ? 2 * x * x : 1 - ((-2 * x + 2) ** 2) / 2;
    case "step":
      return 0;
    case "easeInCubic":
      return x * x * x;
    case "easeOutCubic":
      return 1 - (1 - x) ** 3;
    case "easeInOutCubic":
      return x < 0.5 ? 4 * x * x * x : 1 - ((-2 * x + 2) ** 3) / 2;
    case "smooth":
      return x * x * (3 - 2 * x);
    case "bezier":
      if (!handles) {
        throw new EditorValidationError("INVALID_KEYFRAME", "bezier easing needs handles");
      }
      return cubicBezierEasing(x, handles);
  }
}

/** Sorted copy of a clip's keys for a prop. */
export function getKeyframes(clip: Clip, prop: AnimatableProp): Keyframe[] {
  return [...(clip.keyframes?.[prop] ?? [])].sort((a, b) => a.time - b.time);
}

/**
 * Value of `prop` at clip-relative `at` ticks.
 * Returns undefined when the clip has no keys (caller uses PROP_DEFAULTS).
 *
 * Mission 23 — scale hardening: writers keep keys sorted by time, so the
 * hot path avoids the per-eval copy+sort (O(k log k) on every frame) and
 * locates the segment with a binary search (O(log k)). Unsorted inputs
 * (legacy/hand-built) still evaluate correctly via a sorted-copy fallback.
 */
export function evaluateKeyframes(keys: Keyframe[], at: MediaTicks): number | undefined {
  if (keys.length === 0) return undefined;
  const sorted = sortedKeysView(keys);
  if (at <= sorted[0].time) return sorted[0].value;
  const last = sorted[sorted.length - 1];
  if (at >= last.time) return last.value;
  let lo = 0;
  let hi = sorted.length - 1;
  while (lo + 1 < hi) {
    const mid = (lo + hi) >> 1;
    if (sorted[mid].time <= at) lo = mid;
    else hi = mid;
  }
  const a = sorted[lo];
  const b = sorted[lo + 1];
  const span = b.time - a.time;
  const t = span <= 0 ? 0 : (at - a.time) / span;
  return a.value + (b.value - a.value) * applyEasing(t, a.easing, a.handles);
}

/** Absolute timeline evaluation for a clip (handles the start offset). */
export function evaluateClipProp(clip: Clip, prop: AnimatableProp, atTimelineTicks: MediaTicks): number {
  const keys = clip.keyframes?.[prop];
  if (!keys || keys.length === 0) return PROP_DEFAULTS[prop];
  const rel = atTimelineTicks - clip.start;
  return evaluateKeyframes(keys, rel) ?? PROP_DEFAULTS[prop];
}

/**
 * Zero-copy view of keys in time order. Writers maintain sorted order, so
 * this is the input itself in the common case; only unsorted inputs pay
 * for a sorted copy.
 */
function sortedKeysView(keys: Keyframe[]): readonly Keyframe[] {
  for (let i = 1; i < keys.length; i++) {
    if (keys[i].time < keys[i - 1].time) {
      return [...keys].sort((a, b) => a.time - b.time);
    }
  }
  return keys;
}

/**
 * Sampled value curve for curve UI (SVG sparkline): `samples + 1` values
 * across [0, duration], honoring keys, easing, and the static fallback.
 */
export function sampleCurve(
  keys: Keyframe[],
  fallback: number,
  duration: MediaTicks,
  samples: number,
): number[] {
  const n = Math.max(1, Math.floor(samples));
  const out: number[] = [];
  for (let i = 0; i <= n; i++) {
    const at = Math.round((i / n) * Math.max(0, duration));
    out.push(evaluateKeyframes(keys, at) ?? fallback);
  }
  return out;
}

function withKeys(clip: Clip, prop: AnimatableProp, keys: Keyframe[]): Clip {
  const sorted = [...keys].sort((a, b) => a.time - b.time);
  return { ...clip, keyframes: { ...(clip.keyframes ?? {}), [prop]: sorted } };
}

function assertHandlesForEasing(easing: Easing, handles: BezierHandles | undefined): BezierHandles | undefined {
  if (easing === "bezier") {
    if (!handles) {
      throw new EditorValidationError("INVALID_KEYFRAME", "bezier easing needs handles {x1,y1,x2,y2}");
    }
    validateBezierHandles(handles);
    return { ...handles };
  }
  if (handles !== undefined) {
    throw new EditorValidationError("INVALID_KEYFRAME", `handles are only valid with bezier easing (got ${easing})`);
  }
  return undefined;
}

/** Insert or replace the key at `time` (clamped to the clip span). */
export function upsertKeyframe(
  clip: Clip,
  prop: AnimatableProp,
  time: MediaTicks,
  value: number,
  easing: Easing = "linear",
  id?: string,
  handles?: BezierHandles,
): Clip {
  validateKeyframeValue(prop, value);
  if (!isValidEasing(easing)) {
    throw new EditorValidationError("INVALID_KEYFRAME", `unknown easing: ${String(easing)}`);
  }
  const cleanHandles = assertHandlesForEasing(easing, handles);
  const t = Math.min(Math.max(0, Math.round(time)), Math.max(0, clip.duration));
  const rest = getKeyframes(clip, prop).filter((k) => k.time !== t);
  const key: Keyframe = {
    id: id ?? generateId("key"),
    time: t,
    value,
    easing,
    ...(cleanHandles ? { handles: cleanHandles } : {}),
  };
  return withKeys(clip, prop, [...rest, key]);
}

export function removeKeyframe(clip: Clip, prop: AnimatableProp, keyId: string): Clip {
  const keys = getKeyframes(clip, prop);
  if (!keys.some((k) => k.id === keyId)) {
    throw new EditorValidationError("INVALID_KEYFRAME", `keyframe not found: ${keyId}`, {
      keyId,
    });
  }
  return withKeys(clip, prop, keys.filter((k) => k.id !== keyId));
}

export function moveKeyframeTime(
  clip: Clip,
  prop: AnimatableProp,
  keyId: string,
  newTime: MediaTicks,
): Clip {
  const keys = getKeyframes(clip, prop);
  const key = keys.find((k) => k.id === keyId);
  if (!key) {
    throw new EditorValidationError("INVALID_KEYFRAME", `keyframe not found: ${keyId}`, {
      keyId,
    });
  }
  const t = Math.min(Math.max(0, Math.round(newTime)), Math.max(0, clip.duration));
  // A move onto another key's time replaces that key (except itself).
  const rest = keys.filter((k) => k.id !== keyId && k.time !== t);
  return withKeys(clip, prop, [...rest, { ...key, time: t }]);
}

export function setKeyframeEasing(
  clip: Clip,
  prop: AnimatableProp,
  keyId: string,
  easing: Easing,
  handles?: BezierHandles,
): Clip {
  if (!isValidEasing(easing)) {
    throw new EditorValidationError("INVALID_KEYFRAME", `unknown easing: ${String(easing)}`);
  }
  const cleanHandles = assertHandlesForEasing(easing, handles);
  const keys = getKeyframes(clip, prop);
  if (!keys.some((k) => k.id === keyId)) {
    throw new EditorValidationError("INVALID_KEYFRAME", `keyframe not found: ${keyId}`, {
      keyId,
    });
  }
  return withKeys(
    clip,
    prop,
    keys.map((k) =>
      k.id === keyId
        ? {
            ...k,
            easing,
            ...(cleanHandles ? { handles: cleanHandles } : { handles: undefined }),
          }
        : k,
    ),
  );
}

/**
 * Replace a key's bezier handles (easing must already be bezier). Separate
 * from `setKeyframeEasing` so handle drags journal independently.
 */
export function setKeyframeHandles(
  clip: Clip,
  prop: AnimatableProp,
  keyId: string,
  handles: BezierHandles,
): Clip {
  validateBezierHandles(handles);
  const keys = getKeyframes(clip, prop);
  const key = keys.find((k) => k.id === keyId);
  if (!key) {
    throw new EditorValidationError("INVALID_KEYFRAME", `keyframe not found: ${keyId}`, {
      keyId,
    });
  }
  if (key.easing !== "bezier") {
    throw new EditorValidationError("INVALID_KEYFRAME", "handles require bezier easing", {
      keyId,
    });
  }
  return withKeys(
    clip,
    prop,
    keys.map((k) => (k.id === keyId ? { ...k, handles: { ...handles } } : k)),
  );
}
