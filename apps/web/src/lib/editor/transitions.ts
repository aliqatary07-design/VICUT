/**
 * Mission 18 — transition data model + overlap semantics. Pure + zero-dep.
 *
 * Transitions live on a track at absolute time `at` (the cut), never inside
 * clips — so clip identity changes (split/rename/replace/duplicate) cannot
 * destroy them. Rendering (preview + export) shares every function here, so
 * both backends agree bit-for-bit on windows, progress, and per-type mixes.
 *
 * Overlap semantics (exact):
 * - Lanes never hold overlaps. Clips stay edge-to-edge; the window is
 *   derived: cross `[at - duration/2, at + duration/2)` (centered, total
 *   length `duration`), fade-in `[at, at + duration)`, fade-out
 *   `[at - duration, at)`.
 * - Odd durations split as `start = at - floor(duration/2)`,
 *   `end = start + duration` (still total `duration`, still centered within
 *   half a tick).
 * - `progress = (t - windowStart) / duration` in `[0, 1)`.
 * - Cross needs `left.end === at && right.start === at` plus
 *   `duration <= min(left.duration, right.duration)`. Edge fades need a
 *   single clip edge plus `duration <= clip.duration` and `type === "fade"`.
 *   Anything else is *dangling*: stored, preserved, renders as a hard cut.
 * - Out-of-range source/motion during the window freezes edge frames
 *   (existing `sourceTimeForPlayhead`/`evaluateClipProp` clamp) — the
 *   handle-exhausted fallback, deterministic on every backend.
 * - Windows on one track must not overlap (like clips); creation rejects
 *   overlaps. Resolution is then unambiguous.
 */

import {
  EditorValidationError,
  generateId,
  type Clip,
  type ClipTransition,
  type MediaTicks,
  type Project,
  type Track,
  type TransitionDirection,
  type TransitionType,
} from "./types.ts";

export const TRANSITION_TYPES: readonly TransitionType[] = [
  "cross-dissolve",
  "fade",
  "wipe",
  "slide",
  "zoom",
  "blur",
];

export const TRANSITION_DIRECTIONS: readonly TransitionDirection[] = [
  "left",
  "right",
  "up",
  "down",
];

/** Blur peak at mid-transition (px, applied symmetrically). */
export const TRANSITION_BLUR_MAX_PX = 12;

/** Zoom travel (outgoing 1→1.3, incoming 1.3→1). */
export const TRANSITION_ZOOM_TRAVEL = 0.3;

export function isValidTransitionType(type: unknown): type is TransitionType {
  return typeof type === "string" && (TRANSITION_TYPES as readonly string[]).includes(type);
}

export function isValidTransitionDirection(dir: unknown): dir is TransitionDirection {
  return typeof dir === "string" && (TRANSITION_DIRECTIONS as readonly string[]).includes(dir);
}

/** Default reveal direction for wipe/slide (absent reads as "left"). */
export function transitionDirectionOf(t: Pick<ClipTransition, "direction">): TransitionDirection {
  return t.direction ?? "left";
}

/** Shape-only checks (no track/clip knowledge). */
export function assertValidTransitionFields(t: ClipTransition): void {
  if (!t || typeof t !== "object" || Array.isArray(t)) {
    throw new EditorValidationError("INVALID_TRANSITION", "transition must be an object");
  }
  if (typeof t.id !== "string" || !t.id.trim()) {
    throw new EditorValidationError("INVALID_TRANSITION", "transition id must be non-empty", {
      transitionId: String((t as { id?: unknown }).id ?? ""),
    });
  }
  if (typeof t.trackId !== "string" || !t.trackId.trim()) {
    throw new EditorValidationError("INVALID_TRANSITION", "transition trackId must be non-empty", {
      transitionId: t.id,
    });
  }
  if (!Number.isInteger(t.at) || t.at < 0) {
    throw new EditorValidationError("INVALID_TRANSITION", "transition at must be an integer >= 0", {
      transitionId: t.id,
    });
  }
  if (!Number.isInteger(t.durationTicks) || t.durationTicks <= 0) {
    throw new EditorValidationError("INVALID_TRANSITION", "transition duration must be an integer > 0", {
      transitionId: t.id,
    });
  }
  if (!isValidTransitionType(t.type)) {
    throw new EditorValidationError(
      "INVALID_TRANSITION",
      `unknown transition type: ${String((t as { type?: unknown }).type)}`,
      { transitionId: t.id },
    );
  }
  if (t.type === "wipe" || t.type === "slide") {
    if (t.direction !== undefined && !isValidTransitionDirection(t.direction)) {
      throw new EditorValidationError(
        "INVALID_TRANSITION",
        `transition direction must be ${TRANSITION_DIRECTIONS.join("|")}`,
        { transitionId: t.id },
      );
    }
  } else if (t.direction !== undefined) {
    throw new EditorValidationError(
      "INVALID_TRANSITION",
      `direction is only valid for wipe/slide (got ${t.type})`,
      { transitionId: t.id },
    );
  }
}

/** All transitions sorted by (trackId, at, id) — deterministic. */
export function getTransitions(project: Pick<Project, "transitions">): ClipTransition[] {
  const list = [...(project.transitions ?? [])];
  list.sort((a, b) => {
    if (a.trackId !== b.trackId) return a.trackId < b.trackId ? -1 : 1;
    if (a.at !== b.at) return a.at - b.at;
    return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
  });
  return list;
}

export function getTrackTransitions(
  project: Pick<Project, "transitions">,
  trackId: string,
): ClipTransition[] {
  return getTransitions(project).filter((t) => t.trackId === trackId);
}

export interface AdjacentPair {
  left?: Clip;
  right?: Clip;
}

/** Clips meeting exactly at `at` on one lane (`left.end === at`, `right.start === at`). */
export function findAdjacentPair(clips: readonly Clip[], at: MediaTicks): AdjacentPair {
  let left: Clip | undefined;
  let right: Clip | undefined;
  for (const clip of clips) {
    if (clip.start + clip.duration === at) {
      if (!left || clip.id < (left.id ?? "")) left = clip;
      // Keep the first match deterministically (sorted by id on ties —
      // ties cannot happen on a valid lane, this is defensive).
      if (left !== clip) continue;
    }
    if (clip.start === at) {
      if (!right || clip.id < (right.id ?? "")) right = clip;
      if (right !== clip) continue;
    }
  }
  // Re-scan deterministically: first left/right by id (lanes never hold
  // two clips sharing an edge, so at most one each in practice).
  const lefts = clips.filter((c) => c.start + c.duration === at).sort((a, b) => (a.id < b.id ? -1 : 1));
  const rights = clips.filter((c) => c.start === at).sort((a, b) => (a.id < b.id ? -1 : 1));
  return { ...(lefts[0] ? { left: lefts[0] } : {}), ...(rights[0] ? { right: rights[0] } : {}) };
}

export type TransitionPlacementKind = "cross" | "fade-in" | "fade-out" | "dangling";

export interface TransitionPlacement {
  kind: TransitionPlacementKind;
  left?: Clip;
  right?: Clip;
  /** Derived window (present unless dangling). End is exclusive. */
  window?: { start: MediaTicks; end: MediaTicks };
}

/** Centered window `[at - floor(d/2), at - floor(d/2) + d)` (total `d`). */
export function centeredWindow(at: MediaTicks, durationTicks: MediaTicks): { start: MediaTicks; end: MediaTicks } {
  const half = Math.floor(durationTicks / 2);
  const start = at - half;
  return { start, end: start + durationTicks };
}

/**
 * MISSION 39 — dangling-transition detection.
 *
 * `validateProject` is deliberately lenient about alignment (dangling entries
 * are preserved so they render as hard cuts and can reactivate on undo).
 * This is the strict counterpart: every stored transition whose `at` no
 * longer resolves to a live placement (cross/fade) on its current lane.
 * The store calls it after structural edits (move/trim/split/ripple/...) to
 * warn instead of silently showing a stale transition badge.
 */
export function findDanglingTransitions(project: Pick<Project, "tracks" | "transitions">): ClipTransition[] {
  const list = project.transitions ?? [];
  if (list.length === 0) return [];
  const tracks = project.tracks;
  const byId = new Map<string, readonly Clip[]>();
  byId.set(tracks.main.id, tracks.main.clips);
  for (const t of tracks.overlay) byId.set(t.id, t.clips);
  for (const t of tracks.audio) byId.set(t.id, t.clips);
  const out: ClipTransition[] = [];
  for (const transition of list) {
    const clips = byId.get(transition.trackId);
    // Unknown track is a structural issue (validateProject owns it); an
    // absent lane also cannot place, so report it as dangling too.
    if (!clips) {
      out.push(transition);
      continue;
    }
    if (placeTransition(clips, transition).kind === "dangling") out.push(transition);
  }
  return out;
}

/**
 * Placement of a transition against its lane clips: adjacency + handle
 * checks. Dangling placements carry no window and render as a hard cut
 * (the object is preserved for undo/reactivation).
 */
export function placeTransition(clips: readonly Clip[], transition: ClipTransition): TransitionPlacement {
  const { left, right } = findAdjacentPair(clips, transition.at);
  const duration = transition.durationTicks;
  if (left && right) {
    if (duration > Math.min(left.duration, right.duration)) {
      return { kind: "dangling", left, right };
    }
    return { kind: "cross", left, right, window: centeredWindow(transition.at, duration) };
  }
  if (!left && right && transition.type === "fade") {
    if (duration > right.duration) return { kind: "dangling", right };
    return { kind: "fade-in", right, window: { start: transition.at, end: transition.at + duration } };
  }
  if (left && !right && transition.type === "fade") {
    if (duration > left.duration) return { kind: "dangling", left };
    return { kind: "fade-out", left, window: { start: transition.at - duration, end: transition.at } };
  }
  return { kind: "dangling", ...(left ? { left } : {}), ...(right ? { right } : {}) };
}

/** True when `at` lies in the placement window (`[start, end)`). */
export function isTransitionActiveAt(
  clips: readonly Clip[],
  transition: ClipTransition,
  at: MediaTicks,
): boolean {
  const placement = placeTransition(clips, transition);
  if (!placement.window) return false;
  return at >= placement.window.start && at < placement.window.end;
}

export interface ResolvedTransition {
  transition: ClipTransition;
  kind: "cross" | "fade-in" | "fade-out";
  left?: Clip;
  right?: Clip;
  window: { start: MediaTicks; end: MediaTicks };
  /** Linear progress in `[0, 1)` — the single driver for every mix. */
  progress: number;
}

/**
 * The active transition on a lane at `at` (null when none). Windows on one
 * track never overlap (enforced at creation), so at most one matches; ties
 * resolve by smallest `at` then id, deterministically.
 */
export function resolveTransitionAt(
  track: Pick<Track, "id" | "clips">,
  transitions: readonly ClipTransition[],
  at: MediaTicks,
): ResolvedTransition | null {
  const mine = transitions
    .filter((t) => t.trackId === track.id)
    .sort((a, b) => a.at - b.at || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  for (const transition of mine) {
    const placement = placeTransition(track.clips, transition);
    if (placement.kind === "dangling" || !placement.window) continue;
    const { start, end } = placement.window;
    if (at >= start && at < end) {
      const progress = (at - start) / transition.durationTicks;
      const clamped = Math.min(0.999999999, Math.max(0, progress));
      if (placement.kind === "cross") {
        return {
          transition,
          kind: "cross",
          left: placement.left,
          right: placement.right,
          window: placement.window,
          progress: clamped,
        };
      }
      if (placement.kind === "fade-in") {
        return {
          transition,
          kind: "fade-in",
          right: placement.right,
          window: placement.window,
          progress: clamped,
        };
      }
      return {
        transition,
        kind: "fade-out",
        left: placement.left,
        window: placement.window,
        progress: clamped,
      };
    }
  }
  return null;
}

// ---------------------------------------------------------------------------
// Per-type mixes — the ONLY math preview and export may use (parity by
// construction). All take linear `progress` in 0..1 and a role.
// ---------------------------------------------------------------------------

export type TransitionRole = "outgoing" | "incoming";

/**
 * Opacity multiplier for a role at `progress`.
 * - cross-dissolve/zoom/blur: linear crossfade.
 * - fade cross: dip-to-black (first half out, second half in).
 * - fade edge: single-clip ramp.
 * - wipe/slide: geometric (both opaque; the painter clips/offsets).
 */
export function transitionOpacity(
  type: TransitionType,
  progress: number,
  role: TransitionRole,
  kind: "cross" | "fade-in" | "fade-out" = "cross",
): number {
  const p = Math.min(1, Math.max(0, progress));
  if (kind === "fade-in") return p;
  if (kind === "fade-out") return 1 - p;
  switch (type) {
    case "cross-dissolve":
    case "zoom":
    case "blur":
      return role === "outgoing" ? 1 - p : p;
    case "fade":
      if (p < 0.5) return role === "outgoing" ? 1 - 2 * p : 0;
      return role === "outgoing" ? 0 : 2 * p - 1;
    case "wipe":
    case "slide":
      return 1;
  }
}

/** Incoming reveal rect for wipes (fractions of the canvas, 0..1). */
export function transitionWipeRect(
  progress: number,
  direction: TransitionDirection,
): { x: number; y: number; w: number; h: number } {
  const p = Math.min(1, Math.max(0, progress));
  switch (direction) {
    case "left":
      return { x: 0, y: 0, w: p, h: 1 };
    case "right":
      return { x: 1 - p, y: 0, w: p, h: 1 };
    case "up":
      return { x: 0, y: 0, w: 1, h: p };
    case "down":
      return { x: 0, y: 1 - p, w: 1, h: p };
  }
}

/** Slide offsets as fractions of the canvas (multiply by W/H at paint). */
export function transitionSlideOffset(
  progress: number,
  direction: TransitionDirection,
  role: TransitionRole,
): { x: number; y: number } {
  const p = Math.min(1, Math.max(0, progress));
  const out = role === "outgoing";
  switch (direction) {
    case "left":
      return { x: out ? 0 - p : 1 - p, y: 0 };
    case "right":
      return { x: out ? p : 0 - (1 - p), y: 0 };
    case "up":
      return { x: 0, y: out ? 0 - p : 1 - p };
    case "down":
      return { x: 0, y: out ? p : 0 - (1 - p) };
  }
}

/** Zoom scale multiplier (applied over the layer's own scale). */
export function transitionZoomScale(progress: number, role: TransitionRole): number {
  const p = Math.min(1, Math.max(0, progress));
  return role === "outgoing" ? 1 + TRANSITION_ZOOM_TRAVEL * p : 1 + TRANSITION_ZOOM_TRAVEL * (1 - p);
}

/** Transition blur radius in px (0 at the held edge, max mid-way). */
export function transitionBlurPx(progress: number, role: TransitionRole): number {
  const p = Math.min(1, Math.max(0, progress));
  return role === "outgoing" ? TRANSITION_BLUR_MAX_PX * p : TRANSITION_BLUR_MAX_PX * (1 - p);
}

// ---------------------------------------------------------------------------
// Shared layer baking — the ONLY way preview and export apply transitions.
// Both call this with identical inputs (base motion + canvas + resolved
// transition), so effective opacity/offsets/scales/wipe/blur agree exactly.
// ---------------------------------------------------------------------------

export interface TransitionLayerBase {
  opacity: number;
  x: number;
  y: number;
  scaleX: number;
  scaleY: number;
}

export interface TransitionLayerAdjust extends TransitionLayerBase {
  /** Incoming-only reveal rect for wipes (fractions of the canvas). */
  wipe?: { x: number; y: number; w: number; h: number };
  /** Extra blur radius for blur transitions (px, 0 = none). */
  blurPx: number;
}

/**
 * Bake a transition into base motion values. Pure: same inputs always yield
 * the same outputs on every backend (DOM preview, canvas export, tests).
 */
export function adjustLayerForTransition(
  base: TransitionLayerBase,
  canvasW: number,
  canvasH: number,
  type: TransitionType,
  progress: number,
  role: TransitionRole,
  direction: TransitionDirection,
  kind: "cross" | "fade-in" | "fade-out",
): TransitionLayerAdjust {
  const opacity = base.opacity * transitionOpacity(type, progress, role, kind);
  if (type === "slide" && kind === "cross") {
    const off = transitionSlideOffset(progress, direction, role);
    const w = Number.isFinite(canvasW) && canvasW > 0 ? canvasW : 0;
    const h = Number.isFinite(canvasH) && canvasH > 0 ? canvasH : 0;
    return { opacity, x: base.x + off.x * w, y: base.y + off.y * h, scaleX: base.scaleX, scaleY: base.scaleY, blurPx: 0 };
  }
  if (type === "zoom" && kind === "cross") {
    const s = transitionZoomScale(progress, role);
    return { opacity, x: base.x, y: base.y, scaleX: base.scaleX * s, scaleY: base.scaleY * s, blurPx: 0 };
  }
  if (type === "wipe" && kind === "cross") {
    if (role === "incoming") {
      return { opacity, x: base.x, y: base.y, scaleX: base.scaleX, scaleY: base.scaleY, wipe: transitionWipeRect(progress, direction), blurPx: 0 };
    }
    return { opacity, x: base.x, y: base.y, scaleX: base.scaleX, scaleY: base.scaleY, blurPx: 0 };
  }
  if (type === "blur" && kind === "cross") {
    return { opacity, x: base.x, y: base.y, scaleX: base.scaleX, scaleY: base.scaleY, blurPx: transitionBlurPx(progress, role) };
  }
  return { opacity, x: base.x, y: base.y, scaleX: base.scaleX, scaleY: base.scaleY, blurPx: 0 };
}

// ---------------------------------------------------------------------------
// Timeline-shift helpers (one rule per edit kind — see project.ts).
// ---------------------------------------------------------------------------

/** Shift every transition on `trackId` at/after `threshold` by `delta`. */
export function shiftTransitionsAfter(
  transitions: readonly ClipTransition[],
  trackId: string,
  threshold: MediaTicks,
  delta: MediaTicks,
): ClipTransition[] {
  if (delta === 0) return [...transitions];
  return transitions.map((t) =>
    t.trackId === trackId && t.at >= threshold ? { ...t, at: t.at + delta } : t,
  );
}

/** Move the transition pinned at `oldAt` to `newAt` (follows an edited edge). */
export function moveTransitionAt(
  transitions: readonly ClipTransition[],
  trackId: string,
  oldAt: MediaTicks,
  newAt: MediaTicks,
): ClipTransition[] {
  if (oldAt === newAt) return [...transitions];
  return transitions.map((t) =>
    t.trackId === trackId && t.at === oldAt ? { ...t, at: newAt } : t,
  );
}

/** Drop transitions whose `at` went negative (defensive; edits clamp first). */
export function sanitizeTransitionTimes(transitions: readonly ClipTransition[]): ClipTransition[] {
  return transitions.map((t) => (t.at < 0 ? { ...t, at: 0 } : t));
}

export function createTransition(input: {
  id?: string;
  trackId: string;
  at: MediaTicks;
  durationTicks: MediaTicks;
  type: TransitionType;
  direction?: TransitionDirection;
}): ClipTransition {
  const t: ClipTransition = {
    id: input.id ?? generateId("tr"),
    trackId: input.trackId,
    at: Math.round(input.at),
    durationTicks: Math.round(input.durationTicks),
    type: input.type,
    ...(input.direction !== undefined ? { direction: input.direction } : {}),
  };
  assertValidTransitionFields(t);
  return t;
}
