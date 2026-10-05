/**
 * Mission 25 — compound / nested clips (dependency order: second).
 *
 * A compound clip is a container on a video lane whose children render as a
 * nested stack. v1 semantics (deliberate, documented):
 * - video-only: children carry picture fields only (no audio evaluation;
 *   `pack` rejects audio lanes). Nested audio is a future mission.
 * - single level: children are leaves (no nested compound/multicam/
 *   adjustment/tracking). Rejected loudly, never silently dropped.
 * - exclusive parent: a compound parent carries NO render fields of its own
 *   (no assetId/effects/keyframes/transform/timeMap/audioFx/text/fades) —
 *   validation rejects them so nothing is silently ignored. Grade inside the
 *   nest, or with an adjustment layer above it.
 * - children timing is RELATIVE to the compound start (0..duration), like
 *   keyframe times — moves are free; trims/splits adjust children.
 * - render expansion (`expandCompoundClip`) yields absolute pseudo-Clips so
 *   export, preview, and EDL share one code path with provenance
 *   (`compoundId`/`compoundName`); children fully outside the parent window
 *   after a trim are render-clipped (dropped from expansion).
 *
 * Pure + zero-dep. Store/project ops live in `project.ts` + `store.ts`.
 */
import { EditorValidationError, generateId } from "./types.ts";
import type {
  AnimatableProp,
  Clip,
  Effect,
  Keyframe,
  MediaTicks,
  TrackKind,
} from "./types.ts";

/** One nested leaf. Times are relative to the compound start. */
export interface CompoundChild {
  id: string;
  name: string;
  /** Relative start in ticks (>= 0, < compound duration). */
  start: MediaTicks;
  /** Duration in ticks (> 0). */
  duration: MediaTicks;
  sourceIn: MediaTicks;
  speed: number;
  volume: number;
  assetId?: string;
  /** Keyframe times relative to THIS child start (same convention as Clip). */
  keyframes?: Partial<Record<AnimatableProp, Keyframe[]>>;
  effects?: Effect[];
  text?: import("./text.ts").TextStyle;
  fadeInTicks?: number;
  fadeOutTicks?: number;
}

export interface CompoundPayload {
  clips: CompoundChild[];
}

const MAX_COMPOUND_CHILDREN = 256;

export function isCompoundClip(clip: Pick<Clip, "compound">): boolean {
  return clip.compound !== undefined;
}

/** Parent-level exclusivity: render fields must be absent on containers. */
export function assertValidCompoundParent(clip: Clip): void {
  const c = clip.compound;
  if (c === undefined) return;
  if (!c || typeof c !== "object" || Array.isArray(c)) {
    throw new EditorValidationError("INVALID_COMPOUND", "compound payload must be an object", {
      clipId: clip.id,
    });
  }
  if (!Array.isArray(c.clips)) {
    throw new EditorValidationError("INVALID_COMPOUND", "compound payload needs a clips array", {
      clipId: clip.id,
    });
  }
  if (c.clips.length === 0) {
    throw new EditorValidationError("INVALID_COMPOUND", "compound clips must not be empty", {
      clipId: clip.id,
    });
  }
  if (c.clips.length > MAX_COMPOUND_CHILDREN) {
    throw new EditorValidationError(
      "INVALID_COMPOUND",
      `compound holds at most ${MAX_COMPOUND_CHILDREN} clips`,
      { clipId: clip.id },
    );
  }
  // Exclusivity: advanced kinds never combine (one clear error beats
  // silent precedence rules).
  if (clip.multicam !== undefined) {
    throw new EditorValidationError("INVALID_COMPOUND", "a clip cannot be both compound and multicam", {
      clipId: clip.id,
    });
  }
  if (clip.adjustment !== undefined) {
    throw new EditorValidationError("INVALID_COMPOUND", "a clip cannot be both compound and an adjustment layer", {
      clipId: clip.id,
    });
  }
  if (clip.tracking !== undefined) {
    throw new EditorValidationError("INVALID_COMPOUND", "motion tracks attach to leaf clips, not compounds", {
      clipId: clip.id,
    });
  }
  // Render fields on the container would be silently ignored — reject.
  const ignored = (
    [
      ["assetId", clip.assetId],
      ["effects", clip.effects],
      ["keyframes", clip.keyframes],
      ["transform", clip.transform],
      ["timeMap", clip.timeMap],
      ["audioFx", clip.audioFx],
      ["text", clip.text],
      ["fadeInTicks", clip.fadeInTicks],
      ["fadeOutTicks", clip.fadeOutTicks],
    ] as const
  ).filter(([, v]) => v !== undefined);
  if (ignored.length > 0) {
    throw new EditorValidationError(
      "INVALID_COMPOUND",
      `compound parent must not carry render fields (${ignored.map(([k]) => k).join(", ")}) — grade inside the nest or above it`,
      { clipId: clip.id },
    );
  }
  if (clip.sourceIn !== 0) {
    throw new EditorValidationError("INVALID_COMPOUND", "compound parent sourceIn must be 0", {
      clipId: clip.id,
    });
  }
}

/** Leaf checks + intra-nest overlap (children share the parent window). */
export function assertValidCompoundChildren(
  parentId: string,
  compoundDuration: MediaTicks,
  children: CompoundChild[],
): void {
  const seen = new Set<string>();
  const spans: Array<{ id: string; start: number; end: number }> = [];
  for (const child of children) {
    if (!child || typeof child !== "object") {
      throw new EditorValidationError("INVALID_COMPOUND", "compound children must be objects", {
        clipId: parentId,
      });
    }
    if (typeof child.id !== "string" || !child.id.trim()) {
      throw new EditorValidationError("INVALID_COMPOUND", "compound child id must be non-empty", {
        clipId: parentId,
      });
    }
    if (seen.has(child.id)) {
      throw new EditorValidationError("INVALID_COMPOUND", `duplicate compound child id: ${child.id}`, {
        clipId: parentId,
      });
    }
    seen.add(child.id);
    if (typeof child.name !== "string" || !child.name.trim()) {
      throw new EditorValidationError("INVALID_COMPOUND", "compound child name must not be empty", {
        clipId: child.id,
      });
    }
    if (!Number.isInteger(child.start) || child.start < 0) {
      throw new EditorValidationError("INVALID_COMPOUND", "compound child start must be an integer >= 0", {
        clipId: child.id,
      });
    }
    if (!Number.isInteger(child.duration) || child.duration <= 0) {
      throw new EditorValidationError("INVALID_COMPOUND", "compound child duration must be > 0", {
        clipId: child.id,
      });
    }
    if (child.start >= compoundDuration) {
      throw new EditorValidationError("INVALID_COMPOUND", "compound child starts past the parent end", {
        clipId: child.id,
      });
    }
    if (!Number.isInteger(child.sourceIn) || child.sourceIn < 0) {
      throw new EditorValidationError("INVALID_COMPOUND", "compound child sourceIn must be an integer >= 0", {
        clipId: child.id,
      });
    }
    if (!Number.isFinite(child.speed) || child.speed <= 0 || child.speed > 100) {
      throw new EditorValidationError("INVALID_COMPOUND", "compound child speed must be > 0 and <= 100", {
        clipId: child.id,
      });
    }
    if (!Number.isFinite(child.volume) || child.volume < 0 || child.volume > 2) {
      throw new EditorValidationError("INVALID_COMPOUND", "compound child volume must be 0..=2", {
        clipId: child.id,
      });
    }
    spans.push({ id: child.id, start: child.start, end: child.start + child.duration });
  }
  const ordered = [...spans].sort((a, b) => a.start - b.start);
  for (let i = 1; i < ordered.length; i++) {
    const prev = ordered[i - 1] as { id: string; start: number; end: number };
    const cur = ordered[i] as { id: string; start: number; end: number };
    if (cur.start < prev.end) {
      throw new EditorValidationError("INVALID_COMPOUND", `compound children overlap: ${prev.id} and ${cur.id}`, {
        clipId: parentId,
      });
    }
  }
}

/** Full compound validation (parent + children). Lane-agnostic. */
export function assertValidCompound(clip: Clip): void {
  if (clip.compound === undefined) return;
  assertValidCompoundParent(clip);
  assertValidCompoundChildren(clip.id, clip.duration, clip.compound.clips);
}

export interface PackInput {
  name: string;
  trackKind: TrackKind;
  clips: Clip[];
}

/**
 * Pack same-lane clips into a compound parent + relative children.
 * Gaps are preserved (children keep relative offsets). Children keep their
 * ids (project-unique by validation) so expand restores them exactly.
 */
export function packCompoundClips(input: PackInput): { parent: Clip; children: CompoundChild[] } {
  const { name, trackKind, clips } = input;
  if (trackKind === "audio") {
    throw new EditorValidationError("INVALID_COMPOUND", "compound clips are video-only in v1 (audio lanes rejected)", {
      clipId: clips[0]?.id ?? "",
    });
  }
  if (clips.length === 0) {
    throw new EditorValidationError("INVALID_COMPOUND", "nothing selected to pack");
  }
  if (!name.trim()) {
    throw new EditorValidationError("INVALID_COMPOUND", "compound name must not be empty");
  }
  const ordered = [...clips].sort((a, b) => a.start - b.start);
  for (const clip of ordered) {
    if (clip.compound !== undefined || clip.multicam !== undefined || clip.adjustment !== undefined) {
      throw new EditorValidationError("INVALID_COMPOUND", `nested advanced clips are not supported in v1: ${clip.name}`, {
        clipId: clip.id,
      });
    }
    if (clip.tracking !== undefined) {
      throw new EditorValidationError("INVALID_COMPOUND", `clips with motion tracks cannot pack in v1: ${clip.name}`, {
        clipId: clip.id,
      });
    }
  }
  const spanStart = Math.min(...ordered.map((c) => c.start));
  const spanEnd = Math.max(...ordered.map((c) => c.start + c.duration));
  const children: CompoundChild[] = ordered.map((clip) => ({
    id: clip.id,
    name: clip.name,
    start: clip.start - spanStart,
    duration: clip.duration,
    sourceIn: clip.sourceIn,
    speed: clip.speed,
    volume: clip.volume,
    ...(clip.assetId !== undefined ? { assetId: clip.assetId } : {}),
    ...(clip.keyframes !== undefined
      ? { keyframes: JSON.parse(JSON.stringify(clip.keyframes)) as CompoundChild["keyframes"] }
      : {}),
    ...(clip.effects !== undefined
      ? { effects: JSON.parse(JSON.stringify(clip.effects)) as Effect[] }
      : {}),
    ...(clip.text !== undefined
      ? { text: JSON.parse(JSON.stringify(clip.text)) as CompoundChild["text"] }
      : {}),
    ...(clip.fadeInTicks !== undefined ? { fadeInTicks: clip.fadeInTicks } : {}),
    ...(clip.fadeOutTicks !== undefined ? { fadeOutTicks: clip.fadeOutTicks } : {}),
  }));
  const parent: Clip = {
    id: generateId("clip"),
    trackId: ordered[0]?.trackId ?? "",
    name: name.trim(),
    start: spanStart,
    duration: spanEnd - spanStart,
    sourceIn: 0,
    speed: 1,
    volume: 1,
    compound: { clips: children },
  };
  assertValidCompound(parent);
  return { parent, children };
}

/**
 * Render expansion: children as absolute pseudo-Clips on the parent lane.
 * Children fully outside the parent window (post-trim) are dropped; partial
 * overhangs are clamped. Provenance rides `compoundId`/`compoundName` so
 * the plan, preview, and EDL agree.
 */
export function expandCompoundClip(
  parent: Clip,
  trackId: string,
): Array<Clip & { compoundId: string; compoundName: string }> {
  if (!parent.compound) return [];
  const out: Array<Clip & { compoundId: string; compoundName: string }> = [];
  for (const child of parent.compound.clips) {
    const absStart = parent.start + child.start;
    const childEnd = absStart + child.duration;
    const parentEnd = parent.start + parent.duration;
    const clippedStart = Math.max(absStart, parent.start);
    const clippedEnd = Math.min(childEnd, parentEnd);
    if (clippedEnd <= clippedStart) continue;
    const cutFront = clippedStart - absStart;
    out.push({
      id: child.id,
      trackId,
      name: child.name,
      start: clippedStart,
      duration: clippedEnd - clippedStart,
      sourceIn: child.sourceIn + Math.round(cutFront * child.speed),
      speed: child.speed,
      volume: child.volume,
      ...(child.assetId !== undefined ? { assetId: child.assetId } : {}),
      ...(child.keyframes !== undefined ? { keyframes: child.keyframes } : {}),
      ...(child.effects !== undefined ? { effects: child.effects } : {}),
      ...(child.text !== undefined ? { text: child.text } : {}),
      ...(child.fadeInTicks !== undefined ? { fadeInTicks: child.fadeInTicks } : {}),
      ...(child.fadeOutTicks !== undefined ? { fadeOutTicks: child.fadeOutTicks } : {}),
      compoundId: parent.id,
      compoundName: parent.name,
    });
  }
  out.sort((a, b) => a.start - b.start || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  return out;
}

/** Expand for the expand-op: absolute top-level clips (ids preserved). */
export function expandCompoundToClips(parent: Clip, trackId: string): Clip[] {
  return expandCompoundClip(parent, trackId).map(({ compoundId: _dropped, compoundName: _also, ...clip }) => clip);
}

/**
 * Split children at a parent-relative point (mirrors splitClip: `[s,e)` →
 * `[s,at)` + `[at,e)` with sourceIn preserved under the cut).
 */
export function splitCompoundChildren(
  children: CompoundChild[],
  atRel: number,
): { left: CompoundChild[]; right: CompoundChild[] } {
  const at = Math.round(atRel);
  const left: CompoundChild[] = [];
  const right: CompoundChild[] = [];
  for (const child of children) {
    const end = child.start + child.duration;
    if (end <= at) {
      left.push(child);
    } else if (child.start >= at) {
      right.push(child);
    } else {
      const leftDur = at - child.start;
      const rightDur = end - at;
      left.push({ ...child, duration: leftDur });
      right.push({
        ...child,
        id: generateId("clip"),
        name: `${child.name} (2)`,
        start: at,
        duration: rightDur,
        sourceIn: child.sourceIn + Math.round(leftDur * child.speed),
      });
    }
  }
  return { left, right };
}

/**
 * Leading-edge trim of a compound parent by `deltaRel` ticks: drops children
 * fully before the cut and clamps the straddling child (sourceIn preserved).
 */
export function trimCompoundChildrenStart(children: CompoundChild[], deltaRel: number): CompoundChild[] {
  const delta = Math.round(deltaRel);
  if (delta <= 0) return children;
  const out: CompoundChild[] = [];
  for (const child of children) {
    const end = child.start + child.duration;
    if (end <= delta) continue;
    if (child.start < delta) {
      const cut = delta - child.start;
      out.push({
        ...child,
        start: delta,
        duration: child.duration - cut,
        sourceIn: child.sourceIn + Math.round(cut * child.speed),
      });
    } else {
      out.push(child);
    }
  }
  return out;
}

/** Trailing-edge trim: drops/clamps children past the new relative end. */
export function trimCompoundChildrenEnd(children: CompoundChild[], newEndRel: number): CompoundChild[] {
  const end = Math.round(newEndRel);
  const out: CompoundChild[] = [];
  for (const child of children) {
    if (child.start >= end) continue;
    if (child.start + child.duration > end) {
      out.push({ ...child, duration: end - child.start });
    } else {
      out.push(child);
    }
  }
  return out;
}
