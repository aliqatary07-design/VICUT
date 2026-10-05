/**
 * Project document operations — TS mirror of `crates/core/src/project.rs`.
 * All functions are pure (no DOM, no React) so they run in Node tests,
 * Cloudflare Workers, and the browser.
 */
import {
  EditorValidationError,
  TICKS_PER_SECOND,
  generateId,
  type AnimatableProp,
  type CanvasBackground,
  type CaptionCue,
  type Clip,
  type Easing,
  type Effect,
  type FrameRate,
  type Keyframe,
  type Marker,
  type MediaTicks,
  type Project,
  type SceneTracks,
  type Track,
  type TrackDucking,
  type TrackKind,
  type ValidationCode,
  type ClipTransition,
  type TransitionType,
  type TransitionDirection,
} from "./types.ts";
import { EASINGS, PROP_RANGES } from "./keyframes.ts";
import {
  assertValidCompound,
  expandCompoundToClips,
  packCompoundClips,
  splitCompoundChildren,
  trimCompoundChildrenEnd,
  trimCompoundChildrenStart,
} from "./compound.ts";
import {
  assertValidAdjustment,
  createAdjustmentClip,
  type AdjustmentPayload,
} from "./adjustment.ts";
import {
  assertValidTracking,
  bakeTrackingIntoKeyframes,
  createMotionTrack,
  addTrackSample as addTrackSampleDoc,
  pruneTrackSamples,
  removeTrackSample as removeTrackSampleDoc,
  shiftTrackSamples,
  splitTrackSamplesAt,
  type MotionTrack,
} from "./tracking.ts";
import {
  addMulticamAngle as addMulticamAngleDoc,
  assertValidMulticam,
  removeMulticamAngle as removeMulticamAngleDoc,
  switchMulticamAngle as switchMulticamAngleDoc,
  type MulticamPayload,
} from "./multicam.ts";
import { assertValidEffectEntry } from "./effects.ts";
import { assertValidClipTransform, shiftClipKeys, splitKeysAt } from "./motion.ts";
import { assertValidTimeMap } from "./timemap.ts";
import { assertValidCaptionStyle, assertValidTextStyle } from "./text.ts";
import {
  assertValidTransitionFields,
  getTransitions as getTransitionsList,
  moveTransitionAt,
  placeTransition,
  shiftTransitionsAfter,
} from "./transitions.ts";

// Re-exported from types (Mission 16): every existing import site
// (`./project.ts`, `#/lib/editor/index.ts`) keeps working untouched.
export { generateId } from "./types.ts";

function nowIso(): string {
  return new Date().toISOString();
}

function makeTrack(id: string, kind: TrackKind, name: string): Track {
  return { id, kind, name, clips: [], muted: false, locked: false, visible: true, solo: false };
}

/** Legacy docs may omit these (pre-Mission-8); absent reads as visible. */
export function isTrackVisible(track: Pick<Track, "visible">): boolean {
  return track.visible !== false;
}

/** Legacy docs may omit this; absent reads as not soloed. */
export function isTrackSoloed(track: Pick<Track, "solo">): boolean {
  return track.solo === true;
}

function assertTrackUnlocked(track: Track): void {
  if (track.locked) {
    throw new EditorValidationError("TRACK_LOCKED", `track is locked: ${track.name}`, {
      trackId: track.id,
    });
  }
}

/** Upper bound for canvas edges (allows 8K with headroom, rejects garbage). */
export const MAX_CANVAS_EDGE = 16384;

/** Upper bound for speed multiplier (rejects garbage, allows extreme slow/fast). */
const MAX_SPEED = 100;

function assertValidId(id: unknown, what: string): asserts id is string {
  if (typeof id !== "string" || !id.trim()) {
    throw new EditorValidationError(
      "INVALID_PROJECT_ID",
      `${what} id must be a non-empty string`,
    );
  }
}

function assertValidFps(fps: unknown): asserts fps is FrameRate {
  const f = fps as Partial<FrameRate> | null | undefined;
  if (
    !f ||
    typeof f !== "object" ||
    !Number.isInteger(f.numerator) ||
    !Number.isInteger(f.denominator) ||
    (f.numerator as number) <= 0 ||
    (f.denominator as number) <= 0 ||
    (f.numerator as number) > 1_000_000 ||
    (f.denominator as number) > 1_000_000
  ) {
    throw new EditorValidationError(
      "INVALID_FPS",
      "fps must be { numerator, denominator } positive integers",
    );
  }
  const tpf = Math.floor((TICKS_PER_SECOND * (f.denominator as number)) / (f.numerator as number));
  if (!Number.isFinite(tpf) || tpf <= 0) {
    throw new EditorValidationError("INVALID_FPS", "fps yields invalid ticks-per-frame");
  }
}

export function createProject(input: {
  id?: string;
  name: string;
  width?: number;
  height?: number;
  fps?: FrameRate;
}): Project {
  const name = input.name.trim();
  if (!name) throw new EditorValidationError("EMPTY_NAME", "project name must not be empty");
  const width = input.width ?? 1920;
  const height = input.height ?? 1080;
  if (
    !Number.isInteger(width) ||
    !Number.isInteger(height) ||
    width <= 0 ||
    height <= 0 ||
    width > MAX_CANVAS_EDGE ||
    height > MAX_CANVAS_EDGE
  ) {
    throw new EditorValidationError(
      "INVALID_CANVAS",
      `canvas width/height must be integers 1..${MAX_CANVAS_EDGE}`,
    );
  }
  const fps = input.fps ?? { numerator: 30, denominator: 1 };
  assertValidFps(fps);
  const id = input.id ?? generateId("proj");
  assertValidId(id, "project");
  return {
    id,
    name,
    width,
    height,
    fps: { numerator: fps.numerator, denominator: fps.denominator },
    tracks: {
      overlay: [],
      main: makeTrack(generateId("track"), "main", "Main"),
      audio: [],
    },
    updatedAt: nowIso(),
  };
}

export function getAllTracks(tracks: SceneTracks): Track[] {
  return [...tracks.overlay, tracks.main, ...tracks.audio];
}

export function findTrack(tracks: SceneTracks, trackId: string): Track | undefined {
  return getAllTracks(tracks).find((t) => t.id === trackId);
}

function mustFindTrack(tracks: SceneTracks, trackId: string): Track {
  const t = findTrack(tracks, trackId);
  if (!t) {
    throw new EditorValidationError("TRACK_NOT_FOUND", `track not found: ${trackId}`, {
      trackId,
    });
  }
  return t;
}

export function addTrack(
  project: Project,
  input: { id?: string; kind: Exclude<TrackKind, "main">; name: string },
): Project {
  const name = input.name.trim();
  if (!name) {
    throw new EditorValidationError("EMPTY_TRACK_NAME", "track name must not be empty");
  }
  if (input.kind !== "overlay" && input.kind !== "audio") {
    throw new EditorValidationError("INVALID_TRACK", `invalid track kind: ${String(input.kind)}`, {
      kind: String(input.kind),
    });
  }
  const id = input.id ?? generateId("track");
  assertValidId(id, "track");
  const existingIds = new Set(getAllTracks(project.tracks).map((t) => t.id));
  if (existingIds.has(id)) {
    throw new EditorValidationError("DUPLICATE_ID", `track id already exists: ${id}`, {
      trackId: id,
    });
  }
  const track = makeTrack(id, input.kind, name);
  const tracks: SceneTracks = {
    overlay: input.kind === "overlay" ? [...project.tracks.overlay, track] : project.tracks.overlay,
    main: project.tracks.main,
    audio: input.kind === "audio" ? [...project.tracks.audio, track] : project.tracks.audio,
  };
  return { ...project, tracks, updatedAt: nowIso() };
}

/**
 * Mission 8 — remove a lane and its clips (single journal entry upstream).
 * The main track is structural and cannot be removed. Locked tracks refuse
 * (removal would destroy their clips).
 */
export function removeTrack(project: Project, trackId: string): Project {
  const host = mustFindTrack(project.tracks, trackId);
  if (host.kind === "main") {
    throw new EditorValidationError("INVALID_TRACK", "the main track cannot be removed", {
      trackId,
    });
  }
  assertTrackUnlocked(host);
  const tracks: SceneTracks = {
    overlay: project.tracks.overlay.filter((t) => t.id !== trackId),
    main: project.tracks.main,
    audio: project.tracks.audio.filter((t) => t.id !== trackId),
  };
  // Mission 18 — transitions are track-local: dropping the lane drops them.
  const transitions = (project.transitions ?? []).filter((t) => t.trackId !== trackId);
  return { ...project, tracks, transitions, updatedAt: nowIso() };
}

/** Rename a lane (allowed on locked tracks — non-destructive). */
export function renameTrack(project: Project, trackId: string, name: string): Project {
  const clean = name.trim();
  if (!clean) {
    throw new EditorValidationError("EMPTY_TRACK_NAME", "track name must not be empty", {
      trackId,
    });
  }
  const host = mustFindTrack(project.tracks, trackId);
  return replaceTrack(project, { ...host, name: clean });
}

/**
 * Mission 8 — reorder a lane within its kind-group (overlay/audio stacking).
 * The main track is fixed. Non-destructive: allowed on locked tracks.
 */
export function moveTrack(project: Project, trackId: string, direction: -1 | 1): Project {
  const host = mustFindTrack(project.tracks, trackId);
  if (host.kind === "main") {
    throw new EditorValidationError("INVALID_TRACK", "the main track cannot be reordered", {
      trackId,
    });
  }
  const list = host.kind === "overlay" ? project.tracks.overlay : project.tracks.audio;
  const index = list.findIndex((t) => t.id === trackId);
  const swapWith = index + direction;
  if (swapWith < 0 || swapWith >= list.length) return project;
  const next = [...list];
  [next[index], next[swapWith]] = [next[swapWith], next[index]];
  const tracks: SceneTracks =
    host.kind === "overlay" ? { ...project.tracks, overlay: next } : { ...project.tracks, audio: next };
  return { ...project, tracks, updatedAt: nowIso() };
}

export interface TrackFlagPatch {
  muted?: boolean;
  locked?: boolean;
  visible?: boolean;
  solo?: boolean;
}

/** Toggle lane flags (mute/solo/lock/visibility). Non-destructive by design. */
export function setTrackFlags(project: Project, trackId: string, patch: TrackFlagPatch): Project {
  const host = mustFindTrack(project.tracks, trackId);
  for (const [key, value] of Object.entries(patch) as Array<[keyof TrackFlagPatch, boolean | undefined]>) {
    if (value !== undefined && typeof value !== "boolean") {
      throw new EditorValidationError("INVALID_TRACK", `track flag ${key} must be a boolean`, {
        trackId,
      });
    }
  }
  return replaceTrack(project, {
    ...host,
    ...(patch.muted !== undefined ? { muted: patch.muted } : {}),
    ...(patch.locked !== undefined ? { locked: patch.locked } : {}),
    ...(patch.visible !== undefined ? { visible: patch.visible } : {}),
    ...(patch.solo !== undefined ? { solo: patch.solo } : {}),
  });
}

/**
 * Mission 20 — set or clear sidechain ducking on a lane (non-destructive:
 * allowed on locked tracks, like flags). `undefined` clears the declaration.
 */
export function setTrackDucking(
  project: Project,
  trackId: string,
  ducking: TrackDucking | undefined,
): Project {
  const host = mustFindTrack(project.tracks, trackId);
  const next: Track = { ...host };
  if (ducking === undefined) {
    delete next.ducking;
  } else {
    next.ducking = {
      sourceTrackId: ducking.sourceTrackId,
      depthDb: ducking.depthDb,
      attackTicks: Math.round(ducking.attackTicks),
      releaseTicks: Math.round(ducking.releaseTicks),
    };
  }
  assertValidTrackDucking(next);
  return replaceTrack(project, next);
}

/**
 * Single-clip field checks (no overlap). Used by mutation paths AND by the
 * full-document validator so both agree on what a valid clip looks like.
 * `knownAssetIds` is optional: when provided, a clip `assetId` not in the
 * set is reported as INVALID_ASSET_REF (dangling media link).
 */
export function assertValidClipFields(
  clip: Clip,
  opts?: { assetIds?: Set<string> | Iterable<string> },
): void {
  if (typeof clip.id !== "string" || !clip.id.trim()) {
    throw new EditorValidationError("INVALID_CLIP_NAME", "clip id must be a non-empty string", {
      clipId: String((clip as { id?: unknown }).id ?? ""),
    });
  }
  if (typeof clip.name !== "string" || !clip.name.trim()) {
    throw new EditorValidationError("INVALID_CLIP_NAME", "clip name must not be empty", {
      clipId: clip.id,
    });
  }
  if (!Number.isInteger(clip.duration) || clip.duration <= 0) {
    throw new EditorValidationError("NON_POSITIVE_DURATION", "clip duration must be > 0", {
      clipId: clip.id,
    });
  }
  if (!Number.isInteger(clip.start) || clip.start < 0) {
    throw new EditorValidationError("NEGATIVE_START", "clip start must be >= 0", {
      clipId: clip.id,
    });
  }
  if (!Number.isInteger(clip.sourceIn) || clip.sourceIn < 0) {
    throw new EditorValidationError("INVALID_SOURCE_IN", "clip sourceIn must be an integer >= 0", {
      clipId: clip.id,
    });
  }
  if (!Number.isFinite(clip.speed) || clip.speed <= 0 || clip.speed > MAX_SPEED) {
    throw new EditorValidationError("INVALID_SPEED", `speed must be > 0 and <= ${MAX_SPEED}`, {
      clipId: clip.id,
    });
  }
  if (!Number.isFinite(clip.volume) || clip.volume < 0 || clip.volume > 2) {
    throw new EditorValidationError("INVALID_VOLUME", "volume must be 0..=2 and finite", {
      clipId: clip.id,
    });
  }
  for (const [field, value] of [["fadeInTicks", clip.fadeInTicks], ["fadeOutTicks", clip.fadeOutTicks]] as const) {
    if (value === undefined) continue;
    if (!Number.isInteger(value) || value < 0) {
      throw new EditorValidationError("INVALID_FADE", `${field} must be an integer >= 0`, {
        clipId: clip.id,
      });
    }
  }
  if (clip.assetId !== undefined) {
    if (typeof clip.assetId !== "string" || !clip.assetId.trim()) {
      throw new EditorValidationError("INVALID_ASSET_REF", "clip assetId must be a non-empty string", {
        clipId: clip.id,
      });
    }
    if (opts?.assetIds) {
      const known = opts.assetIds instanceof Set ? opts.assetIds : new Set(opts.assetIds);
      if (!known.has(clip.assetId)) {
        throw new EditorValidationError("INVALID_ASSET_REF", `clip references unknown asset: ${clip.assetId}`, {
          clipId: clip.id,
          assetId: clip.assetId,
        });
      }
    }
  }
  assertValidClipMotion(clip);
  assertValidClipEffects(clip);
  assertValidClipTransform(clip);
  assertValidTimeMap(clip);
  assertValidAudioFx(clip);
  // Mission 21 — text layers: absent = non-text clip; present = validated.
  // Text clips may coexist with assetId (poster) but render text on top;
  // validation here is shape-only so legacy docs without `text` pass.
  if (clip.text !== undefined) {
    try {
      assertValidTextStyle(clip.text);
    } catch (error) {
      if (error instanceof EditorValidationError && error.code === "INVALID_TEXT") throw error;
      throw new EditorValidationError("INVALID_TEXT", error instanceof Error ? error.message : "invalid text style", {
        clipId: clip.id,
      });
    }
    // Text clips are visual: audio lanes reject them at the track-compat
    // layer (move paths), but field checks stay lane-agnostic so validation
    // of hand-built docs is deterministic.
  }
  // Mission 25 — compound containers (absent = leaf). Exclusivity + child
  // bounds/overlap are enforced here so every mutation path agrees.
  assertValidCompound(clip);
  // Mission 25 — adjustment layers (absent = normal clip). Stack shape +
  // exclusivity enforced here; lane placement is enforced at the op layer.
  assertValidAdjustment(clip);
  // Mission 25 — motion tracks (absent = untracked). Sample shape, ordering,
  // and duration bounds enforced here (leaf clips only).
  assertValidTracking(clip);
  // Mission 25 — multicam angle sets (absent = single source). Angle shape
  // + active-angle membership enforced here; lane rules at the op layer.
  assertValidMulticam(clip);
}

/**
 * Mission 20 — audio processing chain shape checks (ranges only; unknown
 * ducking sources and out-of-window envelope times beyond duration are
 * tolerated at schedule time, never here, except envelope bounds which are
 * clip-relative by definition).
 */
export function assertValidAudioFx(clip: Pick<Clip, "id" | "duration" | "audioFx">): void {
  const fx = clip.audioFx;
  if (fx === undefined) return;
  if (!fx || typeof fx !== "object" || Array.isArray(fx)) {
    throw new EditorValidationError("INVALID_VOLUME", "clip audioFx must be an object", {
      clipId: clip.id,
    });
  }
  if (fx.envelope !== undefined) {
    if (!Array.isArray(fx.envelope) || fx.envelope.length > 64) {
      throw new EditorValidationError("INVALID_VOLUME", "envelope needs 1..64 points", {
        clipId: clip.id,
      });
    }
    let prev = -Infinity;
    for (const point of fx.envelope) {
      if (!point || typeof point !== "object") {
        throw new EditorValidationError("INVALID_VOLUME", "envelope points must be objects", {
          clipId: clip.id,
        });
      }
      if (!Number.isInteger(point.time) || point.time < 0 || point.time > clip.duration) {
        throw new EditorValidationError("INVALID_VOLUME", "envelope time must be 0..duration", {
          clipId: clip.id,
        });
      }
      if (!Number.isFinite(point.gain) || point.gain < 0 || point.gain > 2) {
        throw new EditorValidationError("INVALID_VOLUME", "envelope gain must be 0..2", {
          clipId: clip.id,
        });
      }
      if (!(point.time > prev)) {
        throw new EditorValidationError("INVALID_VOLUME", "envelope time must strictly increase", {
          clipId: clip.id,
        });
      }
      prev = point.time;
    }
  }
  if (fx.eq !== undefined) {
    if (!fx.eq || typeof fx.eq !== "object" || Array.isArray(fx.eq)) {
      throw new EditorValidationError("INVALID_VOLUME", "eq must be an object", { clipId: clip.id });
    }
    for (const band of ["lowDb", "midDb", "highDb"] as const) {
      const v = fx.eq[band];
      if (typeof v !== "number" || !Number.isFinite(v) || v < -15 || v > 15) {
        throw new EditorValidationError("INVALID_VOLUME", `eq ${band} must be -15..+15 dB`, {
          clipId: clip.id,
        });
      }
    }
  }
  if (fx.comp !== undefined) {
    const c = fx.comp;
    if (!c || typeof c !== "object" || Array.isArray(c)) {
      throw new EditorValidationError("INVALID_VOLUME", "comp must be an object", { clipId: clip.id });
    }
    const range = (v: unknown, lo: number, hi: number, name: string): void => {
      if (typeof v !== "number" || !Number.isFinite(v) || v < lo || v > hi) {
        throw new EditorValidationError("INVALID_VOLUME", `comp ${name} must be ${lo}..${hi}`, {
          clipId: clip.id,
        });
      }
    };
    range(c.thresholdDb, -60, 0, "thresholdDb");
    range(c.ratio, 1, 20, "ratio");
    range(c.attackMs, 0, 500, "attackMs");
    range(c.releaseMs, 1, 5000, "releaseMs");
    if (c.kneeDb !== undefined) range(c.kneeDb, 0, 24, "kneeDb");
    if (c.makeupDb !== undefined) range(c.makeupDb, -24, 24, "makeupDb");
  }
  if (fx.pitchSt !== undefined) {
    if (typeof fx.pitchSt !== "number" || !Number.isFinite(fx.pitchSt) || fx.pitchSt < -12 || fx.pitchSt > 12) {
      throw new EditorValidationError("INVALID_VOLUME", "pitchSt must be -12..+12 semitones", {
        clipId: clip.id,
      });
    }
  }
  if (fx.gate !== undefined) {
    const g = fx.gate;
    if (!g || typeof g !== "object" || Array.isArray(g)) {
      throw new EditorValidationError("INVALID_VOLUME", "gate must be an object", { clipId: clip.id });
    }
    if (typeof g.thresholdDb !== "number" || !Number.isFinite(g.thresholdDb) || g.thresholdDb < -80 || g.thresholdDb > 0) {
      throw new EditorValidationError("INVALID_VOLUME", "gate thresholdDb must be -80..0", {
        clipId: clip.id,
      });
    }
    if (g.attackMs !== undefined && (!Number.isFinite(g.attackMs) || g.attackMs < 0 || g.attackMs > 500)) {
      throw new EditorValidationError("INVALID_VOLUME", "gate attackMs must be 0..500", {
        clipId: clip.id,
      });
    }
    if (g.releaseMs !== undefined && (!Number.isFinite(g.releaseMs) || g.releaseMs < 1 || g.releaseMs > 5000)) {
      throw new EditorValidationError("INVALID_VOLUME", "gate releaseMs must be 1..5000", {
        clipId: clip.id,
      });
    }
  }
  if (fx.normGainDb !== undefined) {
    if (typeof fx.normGainDb !== "number" || !Number.isFinite(fx.normGainDb) || fx.normGainDb < -24 || fx.normGainDb > 24) {
      throw new EditorValidationError("INVALID_VOLUME", "normGainDb must be -24..+24 dB", {
        clipId: clip.id,
      });
    }
  }
}

/** Mission 20 — ducking declaration shape (source existence is schedule-time). */
export function assertValidTrackDucking(track: Pick<Track, "id" | "ducking">): void {
  const d = track.ducking;
  if (d === undefined) return;
  if (!d || typeof d !== "object" || Array.isArray(d)) {
    throw new EditorValidationError("INVALID_TRACK", "track ducking must be an object", {
      trackId: track.id,
    });
  }
  if (typeof d.sourceTrackId !== "string" || !d.sourceTrackId.trim()) {
    throw new EditorValidationError("INVALID_TRACK", "ducking sourceTrackId must be non-empty", {
      trackId: track.id,
    });
  }
  if (typeof d.depthDb !== "number" || !Number.isFinite(d.depthDb) || d.depthDb < 0 || d.depthDb > 24) {
    throw new EditorValidationError("INVALID_TRACK", "ducking depthDb must be 0..24", {
      trackId: track.id,
    });
  }
  for (const [field, value] of [["attackTicks", d.attackTicks], ["releaseTicks", d.releaseTicks]] as const) {
    if (!Number.isInteger(value) || value < 0) {
      throw new EditorValidationError("INVALID_TRACK", `ducking ${field} must be an integer >= 0`, {
        trackId: track.id,
      });
    }
  }
}

// Mission 16 — single-sourced from keyframes.ts (no drift between the
// mutation path and the document validator).
const KEYFRAME_RANGES = PROP_RANGES;

const VALID_EASINGS = EASINGS;

function assertValidClipMotion(clip: Clip): void {
  const kf = clip.keyframes;
  if (kf === undefined) return;
  if (!kf || typeof kf !== "object" || Array.isArray(kf)) {
    throw new EditorValidationError("INVALID_KEYFRAME", "clip keyframes must be an object", {
      clipId: clip.id,
    });
  }
  const seenKeyIds = new Set<string>();
  for (const [prop, keys] of Object.entries(kf)) {
    if (!(prop in KEYFRAME_RANGES)) {
      throw new EditorValidationError("INVALID_KEYFRAME", `unknown animatable prop: ${prop}`, {
        clipId: clip.id,
        prop,
      });
    }
    if (!Array.isArray(keys)) {
      throw new EditorValidationError("INVALID_KEYFRAME", `keyframes for ${prop} must be an array`, {
        clipId: clip.id,
        prop,
      });
    }
    const [min, max] = KEYFRAME_RANGES[prop as AnimatableProp];
    for (const key of keys as Keyframe[]) {
      if (!key || typeof key !== "object") {
        throw new EditorValidationError("INVALID_KEYFRAME", `invalid keyframe for ${prop}`, {
          clipId: clip.id,
          prop,
        });
      }
      if (typeof key.id !== "string" || !key.id.trim()) {
        throw new EditorValidationError("INVALID_KEYFRAME", `keyframe id must be non-empty (${prop})`, {
          clipId: clip.id,
          prop,
        });
      }
      if (seenKeyIds.has(key.id)) {
        throw new EditorValidationError("DUPLICATE_ID", `duplicate keyframe id: ${key.id}`, {
          clipId: clip.id,
          keyId: key.id,
        });
      }
      seenKeyIds.add(key.id);
      if (!Number.isInteger(key.time) || key.time < 0 || key.time > clip.duration) {
        throw new EditorValidationError(
          "INVALID_KEYFRAME",
          `keyframe time must be 0..duration (${prop})`,
          { clipId: clip.id, prop, keyId: key.id },
        );
      }
      if (!Number.isFinite(key.value) || key.value < min || key.value > max) {
        throw new EditorValidationError(
          "INVALID_KEYFRAME",
          `${prop} must be ${min}..${max}, got ${String(key.value)}`,
          { clipId: clip.id, prop, keyId: key.id },
        );
      }
      if (!VALID_EASINGS.includes(key.easing as Easing)) {
        throw new EditorValidationError("INVALID_KEYFRAME", `unknown easing: ${String(key.easing)}`, {
          clipId: clip.id,
          prop,
          keyId: key.id,
        });
      }
      if (key.easing === "bezier") {
        const handles = key.handles;
        if (!handles || typeof handles !== "object") {
          throw new EditorValidationError("INVALID_KEYFRAME", "bezier easing needs handles", {
            clipId: clip.id,
            prop,
            keyId: key.id,
          });
        }
        for (const [name, v] of Object.entries(handles) as Array<[string, unknown]>) {
          if (typeof v !== "number" || !Number.isFinite(v)) {
            throw new EditorValidationError(
              "INVALID_KEYFRAME",
              `bezier handle ${name} must be finite`,
              { clipId: clip.id, prop, keyId: key.id },
            );
          }
        }
        if (handles.x1 < 0 || handles.x1 > 1 || handles.x2 < 0 || handles.x2 > 1) {
          throw new EditorValidationError("INVALID_KEYFRAME", "bezier handle x1/x2 must be 0..1", {
            clipId: clip.id,
            prop,
            keyId: key.id,
          });
        }
      } else if (key.handles !== undefined) {
        throw new EditorValidationError(
          "INVALID_KEYFRAME",
          `handles are only valid with bezier easing (got ${String(key.easing)})`,
          { clipId: clip.id, prop, keyId: key.id },
        );
      }
    }
  }
}

function assertValidClipEffects(clip: Clip): void {
  const effects = clip.effects;
  if (effects === undefined) return;
  if (!Array.isArray(effects)) {
    throw new EditorValidationError("INVALID_EFFECT", "clip effects must be an array", {
      clipId: clip.id,
    });
  }
  const seen = new Set<string>();
  for (const effect of effects as Effect[]) {
    if (!effect || typeof effect !== "object") {
      throw new EditorValidationError("INVALID_EFFECT", "invalid effect entry", { clipId: clip.id });
    }
    if (typeof effect.id !== "string" || !effect.id.trim()) {
      throw new EditorValidationError("INVALID_EFFECT", "effect id must be non-empty", {
        clipId: clip.id,
      });
    }
    if (seen.has(effect.id)) {
      throw new EditorValidationError("DUPLICATE_ID", `duplicate effect id: ${effect.id}`, {
        clipId: clip.id,
        effectId: effect.id,
      });
    }
    seen.add(effect.id);
    // Amount ranges, opacity, mask, and params validate in one place.
    assertValidEffectEntry(effect);
  }
}

/**
 * Mission 16 — shift every time-based key on a clip (prop keyframes plus
 * speed/remap keys) by `-startDelta`, dropping keys outside [0, newDuration].
 * Used by leading trims and slips so animation stays glued to its media.
 */
function shiftKeyTimes<T extends { id: string; time: number }>(
  keys: T[],
  startDelta: number,
  newDuration: number,
): T[] {
  const delta = Math.round(startDelta);
  const out: T[] = [];
  for (const key of [...keys].sort((a, b) => a.time - b.time)) {
    const t = key.time - delta;
    if (t < 0 || t > Math.max(0, newDuration)) continue;
    out.push({ ...key, time: t });
  }
  return out;
}

function shiftClipTimeKeys(
  clip: Clip,
  startDelta: number,
  newDuration: number,
): Pick<Clip, "keyframes" | "timeMap"> {
  const out: Pick<Clip, "keyframes" | "timeMap"> = {};
  if (clip.keyframes) {
    const keyframes: Clip["keyframes"] = {};
    for (const [prop, keys] of Object.entries(clip.keyframes)) {
      if (!Array.isArray(keys)) continue;
      const shifted = shiftClipKeys(keys, startDelta, newDuration);
      if (shifted.length > 0) {
        (keyframes as Record<string, Keyframe[]>)[prop] = shifted;
      }
    }
    out.keyframes = keyframes;
  }
  if (clip.timeMap) {
    const tm = { ...clip.timeMap };
    if (tm.speedKeys) {
      tm.speedKeys = shiftKeyTimes(tm.speedKeys, startDelta, newDuration);
      if (tm.speedKeys.length === 0) delete tm.speedKeys;
    }
    if (tm.remapKeys) {
      tm.remapKeys = shiftKeyTimes(tm.remapKeys, startDelta, newDuration);
      if (tm.remapKeys.length === 0) delete tm.remapKeys;
    }
    out.timeMap = tm;
  }
  return out;
}

/**
 * Mission 16 — split every time-based key at `atDelta`: left keeps keys ≤
 * the split, right keeps keys ≥ it shifted into the second clip's frame.
 */
function splitClipTimeKeys(
  clip: Clip,
  atDelta: number,
  leftDuration: number,
  rightDuration: number,
): { left: Pick<Clip, "keyframes" | "timeMap">; right: Pick<Clip, "keyframes" | "timeMap"> } {
  const leftKf: Clip["keyframes"] = {};
  const rightKf: Clip["keyframes"] = {};
  if (clip.keyframes) {
    for (const [prop, keys] of Object.entries(clip.keyframes)) {
      if (!Array.isArray(keys)) continue;
      const { left, right } = splitKeysAt(keys, atDelta, leftDuration, rightDuration);
      if (left.length > 0) (leftKf as Record<string, Keyframe[]>)[prop] = left;
      if (right.length > 0) (rightKf as Record<string, Keyframe[]>)[prop] = right;
    }
  }
  const splitTimes = <T extends { id: string; time: number }>(keys: T[] | undefined): { l: T[]; r: T[] } => {
    const l: T[] = [];
    const r: T[] = [];
    for (const key of [...(keys ?? [])].sort((a, b) => a.time - b.time)) {
      if (key.time <= atDelta && key.time <= leftDuration) l.push({ ...key });
      if (key.time >= atDelta && key.time - atDelta <= rightDuration) {
        r.push({ ...key, time: key.time - atDelta });
      }
    }
    return { l, r };
  };
  const leftTm = clip.timeMap ? { ...clip.timeMap } : undefined;
  const rightTm = clip.timeMap ? { ...clip.timeMap } : undefined;
  if (leftTm && rightTm) {
    const speed = splitTimes(clip.timeMap!.speedKeys);
    const remap = splitTimes(clip.timeMap!.remapKeys);
    if (speed.l.length > 0) leftTm.speedKeys = speed.l; else delete leftTm.speedKeys;
    if (speed.r.length > 0) rightTm.speedKeys = speed.r; else delete rightTm.speedKeys;
    if (remap.l.length > 0) leftTm.remapKeys = remap.l; else delete leftTm.remapKeys;
    if (remap.r.length > 0) rightTm.remapKeys = remap.r; else delete rightTm.remapKeys;
  }
  return {
    left: { keyframes: leftKf, ...(leftTm ? { timeMap: leftTm } : {}) },
    right: { keyframes: rightKf, ...(rightTm ? { timeMap: rightTm } : {}) },
  };
}

function validateClipValues(clip: Clip, siblings: Clip[]): void {
  assertValidClipFields(clip);
  const s = clip.start;
  const e = clip.start + clip.duration;
  for (const other of siblings) {
    if (other.id === clip.id) continue;
    const os = other.start;
    const oe = other.start + other.duration;
    if (s < oe && os < e) {
      throw new EditorValidationError(
        "OVERLAPS_EXISTING_CLIP",
        `clip overlaps existing clip: ${other.id}`,
        { existingId: other.id },
      );
    }
  }
}

export function createClip(input: {
  id?: string;
  trackId: string;
  name: string;
  start: number;
  duration: number;
  sourceIn?: number;
  speed?: number;
  volume?: number;
  assetId?: string;
  fadeInTicks?: number;
  fadeOutTicks?: number;
  keyframes?: Clip["keyframes"];
  effects?: Clip["effects"];
  transform?: Clip["transform"];
  timeMap?: Clip["timeMap"];
  audioFx?: Clip["audioFx"];
  text?: Clip["text"];
}): Clip {
  const clip: Clip = {
    id: input.id ?? generateId("clip"),
    trackId: input.trackId,
    name: input.name,
    start: input.start,
    duration: input.duration,
    sourceIn: input.sourceIn ?? 0,
    speed: input.speed ?? 1,
    volume: input.volume ?? 1,
    ...(input.assetId !== undefined ? { assetId: input.assetId } : {}),
    ...(input.fadeInTicks !== undefined ? { fadeInTicks: input.fadeInTicks } : {}),
    ...(input.fadeOutTicks !== undefined ? { fadeOutTicks: input.fadeOutTicks } : {}),
    ...(input.keyframes !== undefined ? { keyframes: input.keyframes } : {}),
    ...(input.effects !== undefined ? { effects: input.effects } : {}),
    ...(input.transform !== undefined ? { transform: input.transform } : {}),
    ...(input.timeMap !== undefined ? { timeMap: input.timeMap } : {}),
    ...(input.audioFx !== undefined ? { audioFx: input.audioFx } : {}),
    ...(input.text !== undefined ? { text: input.text } : {}),
  };
  // Valid by construction: reject bad field values here so callers never
  // hold an invalid clip (overlap is still checked by addClip/updateClip
  // against siblings).
  assertValidClipFields(clip);
  if (typeof clip.trackId !== "string" || !clip.trackId.trim()) {
    throw new EditorValidationError("INVALID_TRACK", "clip trackId must be a non-empty string", {
      clipId: clip.id,
    });
  }
  return clip;
}

export function addClip(project: Project, clip: Clip): Project {
  const host = mustFindTrack(project.tracks, clip.trackId);
  assertTrackUnlocked(host);
  const normalized: Clip = { ...clip, trackId: host.id };
  validateClipValues(normalized, host.clips);
  const nextClips = [...host.clips, normalized].sort((a, b) => a.start - b.start);
  const nextTrack: Track = { ...host, clips: nextClips };
  return replaceTrack(project, nextTrack);
}

/**
 * Mission 21 — text-layer helpers. Text clips live on video lanes and reuse
 * every timeline op (move/trim/split/ripple/keyframes) unchanged; only the
 * `text` payload distinguishes them.
 */
export function isTextClip(clip: Pick<Clip, "text">): boolean {
  return clip.text !== undefined;
}

export function createTextClip(input: {
  id?: string;
  trackId: string;
  name?: string;
  start: number;
  duration: number;
  text: Clip["text"];
  transform?: Clip["transform"];
  keyframes?: Clip["keyframes"];
  effects?: Clip["effects"];
}): Clip {
  if (!input.text) {
    throw new EditorValidationError("INVALID_TEXT", "text style is required for a text clip");
  }
  assertValidTextStyle(input.text);
  return createClip({
    trackId: input.trackId,
    name: input.name ?? (input.text.text.slice(0, 40) || "Text"),
    start: input.start,
    duration: input.duration,
    ...(input.id !== undefined ? { id: input.id } : {}),
    text: { ...input.text },
    ...(input.transform !== undefined ? { transform: input.transform } : {}),
    ...(input.keyframes !== undefined ? { keyframes: input.keyframes } : {}),
    ...(input.effects !== undefined ? { effects: input.effects } : {}),
  });
}

/**
 * Mission 21 — set or replace a clip's text payload. `undefined` clears it
 * (back to a plain card clip). Journaled upstream via `updateClipPatch`.
 */
export function setClipText(
  project: Project,
  trackId: string,
  clipId: string,
  text: Clip["text"],
): Project {
  if (text !== undefined) assertValidTextStyle(text);
  return updateClip(project, trackId, clipId, {
    text: text === undefined ? (undefined as unknown as Clip["text"]) : { ...text },
  });
}

/** Mission 21 — set/clear the project caption burn-in style (journaled). */
export function setCaptionStyle(
  project: Project,
  style: import("./text.ts").CaptionStyle | undefined,
): Project {
  if (style !== undefined) assertValidCaptionStyle(style);
  const next: Project = { ...project, updatedAt: new Date().toISOString() };
  if (style === undefined) {
    delete next.captionStyle;
  } else {
    next.captionStyle = { ...style };
  }
  return next;
}

export function removeClip(project: Project, trackId: string, clipId: string): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  if (!host.clips.some((c) => c.id === clipId)) {
    throw new EditorValidationError("CLIP_NOT_FOUND", `clip not found: ${clipId}`, { clipId });
  }
  const nextTrack: Track = { ...host, clips: host.clips.filter((c) => c.id !== clipId) };
  return replaceTrack(project, nextTrack);
}

/**
 * Mission 8 — remove several clips across lanes as one operation.
 * Locked lanes reject the whole batch (all-or-nothing: nothing is applied
 * when any entry is invalid).
 */
export function removeClips(
  project: Project,
  targets: Array<{ trackId: string; clipId: string }>,
): Project {
  let next = project;
  const seen = new Set<string>();
  for (const { trackId, clipId } of targets) {
    const key = `${trackId}::${clipId}`;
    if (seen.has(key)) continue;
    seen.add(key);
    next = removeClip(next, trackId, clipId);
  }
  return next;
}

/** Phase 1 — generic patch + revalidate (powers move/trim/inspector edits). */
export function updateClip(
  project: Project,
  trackId: string,
  clipId: string,
  patch: Partial<Omit<Clip, "id" | "trackId">> & { trackId?: string },
): Project {
  const host = mustFindTrack(project.tracks, trackId);
  const current = host.clips.find((c) => c.id === clipId);
  if (!current) {
    throw new EditorValidationError("CLIP_NOT_FOUND", `clip not found: ${clipId}`, { clipId });
  }
  assertTrackUnlocked(host);
  if (patch.trackId && patch.trackId !== host.id) {
    throw new EditorValidationError(
      "INCOMPATIBLE_TRACK",
      `use moveClipToTrack for cross-track moves`,
      {
        trackId: patch.trackId,
      },
    );
  }
  const updated: Clip = { ...current, ...patch, id: current.id, trackId: host.id };
  // validateClipValues skips the clip with the same id for overlap checks.
  validateClipValues(updated, host.clips);
  const nextTrack: Track = {
    ...host,
    clips: host.clips.map((c) => (c.id === clipId ? updated : c)).sort((a, b) => a.start - b.start),
  };
  return replaceTrack(project, nextTrack);
}

function getClipOrThrow(track: Track, clipId: string): Clip {
  const clip = track.clips.find((c) => c.id === clipId);
  if (!clip) {
    throw new EditorValidationError("CLIP_NOT_FOUND", `clip not found: ${clipId}`, { clipId });
  }
  return clip;
}

/** Phase 1 — move keeping duration. */
export function moveClip(project: Project, trackId: string, clipId: string, newStart: number): Project {
  if (!Number.isInteger(newStart) || newStart < 0) {
    throw new EditorValidationError("NEGATIVE_START", "clip start must be >= 0");
  }
  return updateClip(project, trackId, clipId, { start: newStart });
}

/** Video lanes (main/overlay) accept each other's clips; audio is isolated. */
export function areKindsCompatible(a: TrackKind, b: TrackKind): boolean {
  if (a === b) return true;
  const video = new Set<TrackKind>(["main", "overlay"]);
  return video.has(a) && video.has(b);
}

/** Phase 2 — move a clip across tracks, keeping duration/source/speed/volume. */
export function moveClipToTrack(
  project: Project,
  fromTrackId: string,
  clipId: string,
  toTrackId: string,
  newStart?: number,
): Project {
  const from = mustFindTrack(project.tracks, fromTrackId);
  const to = mustFindTrack(project.tracks, toTrackId);
  const clip = getClipOrThrow(from, clipId);
  assertTrackUnlocked(from);
  assertTrackUnlocked(to);
  if (!areKindsCompatible(from.kind, to.kind)) {
    throw new EditorValidationError(
      "INCOMPATIBLE_TRACK",
      `cannot move ${from.kind} clip to ${to.kind} track`,
      { trackId: toTrackId },
    );
  }
  // Mission 25 — adjustment layers grade picture only; audio lanes refuse
  // them even though lane kinds are otherwise compatible within video.
  if (clip.adjustment !== undefined && to.kind === "audio") {
    throw new EditorValidationError("INVALID_ADJUSTMENT", "adjustment layers cannot live on audio lanes", {
      trackId: toTrackId,
      clipId,
    });
  }
  // Mission 25 — multicam angles are video sources; same lane rule.
  if (clip.multicam !== undefined && to.kind === "audio") {
    throw new EditorValidationError("INVALID_MULTICAM", "multicam clips cannot live on audio lanes", {
      trackId: toTrackId,
      clipId,
    });
  }
  const start = newStart ?? clip.start;
  if (!Number.isInteger(start) || start < 0) {
    throw new EditorValidationError("NEGATIVE_START", "clip start must be >= 0");
  }
  if (from.id === to.id) return moveClip(project, fromTrackId, clipId, start);
  const relocated: Clip = { ...clip, trackId: to.id, start };
  validateClipValues(relocated, to.clips);
  const nextFrom: Track = { ...from, clips: from.clips.filter((c) => c.id !== clipId) };
  const nextTo: Track = {
    ...to,
    clips: [...to.clips, relocated].sort((a, b) => a.start - b.start),
  };
  let next = replaceTrack(project, nextFrom);
  next = replaceTrack(next, nextTo);
  return next;
}

export interface ClipMove {
  trackId: string;
  clipId: string;
  newStart: number;
}

/**
 * Mission 8 — move several clips as one formation (multi-select drag).
 * Every move is validated up front; the batch is all-or-nothing. Overlap is
 * checked against stationary clips only, so rigid formation moves never
 * self-collide. Locked lanes reject the whole batch.
 */
export function moveClips(project: Project, moves: ClipMove[]): Project {
  const deduped = new Map<string, ClipMove>();
  for (const m of moves) deduped.set(`${m.trackId}::${m.clipId}`, m);
  const plan = [...deduped.values()];
  if (plan.length === 0) return project;

  const relocated = plan.map((m) => {
    const host = mustFindTrack(project.tracks, m.trackId);
    assertTrackUnlocked(host);
    const clip = getClipOrThrow(host, m.clipId);
    if (!Number.isInteger(m.newStart) || m.newStart < 0) {
      throw new EditorValidationError("NEGATIVE_START", "clip start must be >= 0", {
        clipId: m.clipId,
      });
    }
    return { host, clip: { ...clip, start: m.newStart } };
  });

  const movingIds = new Set(relocated.map((r) => r.clip.id));
  // Group relocated clips per lane; validate against stationary siblings.
  const perTrack = new Map<string, { host: Track; clips: Clip[] }>();
  for (const r of relocated) {
    const group = perTrack.get(r.host.id) ?? {
      host: r.host,
      clips: r.host.clips.filter((c) => !movingIds.has(c.id)),
    };
    validateClipValues(r.clip, group.clips);
    group.clips = [...group.clips, r.clip].sort((a, b) => a.start - b.start);
    perTrack.set(r.host.id, group);
  }

  let next = project;
  for (const { host, clips } of perTrack.values()) {
    next = replaceTrack(next, { ...host, clips });
  }
  return next;
}

/** Phase 1 — trim leading edge; shifts sourceIn so the frame under the cut stays. */
export function trimClipStart(
  project: Project,
  trackId: string,
  clipId: string,
  newStart: number,
): Project {
  const host = mustFindTrack(project.tracks, trackId);
  const clip = getClipOrThrow(host, clipId);
  const end = clip.start + clip.duration;
  if (!Number.isInteger(newStart) || newStart <= clip.start || newStart >= end) {
    throw new EditorValidationError("NON_POSITIVE_DURATION", "trim point must be strictly inside the clip");
  }
  const delta = newStart - clip.start;
  const newDuration = end - newStart;
  // Mission 25 — compound parents have no sourceIn/keys of their own
  // (validated): the leading edge trims the nested children instead.
  const compoundPatch =
    clip.compound !== undefined
      ? { compound: { clips: trimCompoundChildrenStart(clip.compound.clips, delta) } }
      : {};
  const next = updateClip(project, trackId, clipId, {
    start: newStart,
    duration: newDuration,
    ...(clip.compound !== undefined ? {} : { sourceIn: clip.sourceIn + delta }),
    // Mission 16 — leading trims shift keys with the cut head so animation
    // stays glued to its media (keys before the cut are dropped).
    ...(clip.compound !== undefined ? {} : shiftClipTimeKeys(clip, delta, newDuration)),
    ...compoundPatch,
    // Mission 25 — track samples ride the cut head like keyframes.
    ...(clip.tracking !== undefined
      ? { tracking: { ...clip.tracking, samples: shiftTrackSamples(clip.tracking.samples, delta) } }
      : {}),
  });
  // Mission 18 — the edited left edge carries its transition (if any) so the
  // cut stays blended; other transitions on the lane are untouched (no
  // downstream shift for a plain trim).
  const transitions = moveTransitionAt(next.transitions ?? [], trackId, clip.start, newStart);
  return { ...next, transitions, updatedAt: next.updatedAt };
}

/** Phase 1 — trim trailing edge. */
export function trimClipEnd(
  project: Project,
  trackId: string,
  clipId: string,
  newEnd: number,
): Project {
  const host = mustFindTrack(project.tracks, trackId);
  const clip = getClipOrThrow(host, clipId);
  const end = clip.start + clip.duration;
  if (!Number.isInteger(newEnd) || newEnd <= clip.start || newEnd > end) {
    throw new EditorValidationError("NON_POSITIVE_DURATION", "trim point must be strictly inside the clip");
  }
  const newDuration = newEnd - clip.start;
  // Mission 16 — trailing trims prune keys past the new tail.
  // Mission 25 — compound parents trim their nested children instead;
  // track samples prune past the tail like keyframes.
  const next = updateClip(project, trackId, clipId, {
    duration: newDuration,
    ...(clip.compound !== undefined
      ? { compound: { clips: trimCompoundChildrenEnd(clip.compound.clips, newDuration) } }
      : shiftClipTimeKeys(clip, 0, newDuration)),
    ...(clip.tracking !== undefined
      ? { tracking: { ...clip.tracking, samples: pruneTrackSamples(clip.tracking.samples, newDuration) } }
      : {}),
  });
  // Mission 18 — the edited right edge carries its transition.
  const transitions = moveTransitionAt(next.transitions ?? [], trackId, end, newEnd);
  return { ...next, transitions, updatedAt: next.updatedAt };
}

export interface SplitResult {
  project: Project;
  firstId: string;
  secondId: string;
}

/** Phase 1 — split [s,e) at `at` into two clips. */
export function splitClip(
  project: Project,
  trackId: string,
  clipId: string,
  at: number,
  secondId?: string,
): SplitResult {
  const host = mustFindTrack(project.tracks, trackId);
  const clip = getClipOrThrow(host, clipId);
  const end = clip.start + clip.duration;
  if (!Number.isInteger(at) || at <= clip.start || at >= end) {
    throw new EditorValidationError("NON_POSITIVE_DURATION", "split point must be strictly inside the clip");
  }
  const idB = secondId ?? generateId("clip");
  if (host.clips.some((c) => c.id === idB)) {
    throw new EditorValidationError("DUPLICATE_ID", `clip id already exists: ${idB}`, {
      clipId: idB,
    });
  }
  const delta = at - clip.start;
  const leftDuration = delta;
  const rightDuration = end - at;
  // Mission 16 — keys split with the media (left keeps the head, right keeps
  // the tail rebased into its own frame).
  // Mission 25 — compound parents split their nested children at the
  // relative point (spanning children split like regular clips).
  const split = splitClipTimeKeys(clip, delta, leftDuration, rightDuration);
  const compoundSplit =
    clip.compound !== undefined ? splitCompoundChildren(clip.compound.clips, delta) : null;
  if (compoundSplit && (compoundSplit.left.length === 0 || compoundSplit.right.length === 0)) {
    throw new EditorValidationError("INVALID_COMPOUND", "split falls in a gap inside the compound — nothing to split", {
      clipId: clip.id,
    });
  }
  // Mission 25 — track samples split with the media (cut-tick samples exist
  // on both sides, mirroring keyframe behavior).
  const trackingSplit =
    clip.tracking !== undefined ? splitTrackSamplesAt(clip.tracking.samples, delta) : null;
  // Mission 25 — compound parents carry no key containers of their own:
  // the generic split always stamps `keyframes: {}`, which exclusivity
  // validation (rightly) rejects. Strip empties on compound halves only —
  // regular-clip behavior is untouched.
  const stripEmptyKeyContainers = (half: Clip): Clip => {
    const next = { ...half };
    const kf = next.keyframes as Record<string, Keyframe[]> | undefined;
    if (kf !== undefined && Object.keys(kf).length === 0) delete next.keyframes;
    const tm = next.timeMap;
    if (
      tm !== undefined &&
      tm.reverse !== true &&
      tm.freeze !== true &&
      tm.freezeOffset === undefined &&
      (tm.speedKeys ?? []).length === 0 &&
      (tm.remapKeys ?? []).length === 0
    ) {
      delete next.timeMap;
    }
    return next;
  };
  const first: Clip = {
    ...clip,
    duration: leftDuration,
    ...split.left,
    ...(compoundSplit ? { compound: { clips: compoundSplit.left } } : {}),
    ...(trackingSplit ? { tracking: { ...clip.tracking as MotionTrack, samples: trackingSplit.left } } : {}),
  };
  const secondRaw: Clip = {
    ...clip,
    ...split.right,
    id: idB,
    name: `${clip.name} (2)`,
    start: at,
    duration: rightDuration,
    ...(clip.compound !== undefined
      ? { sourceIn: 0, compound: { clips: compoundSplit?.right.map((c) => ({ ...c, start: c.start - delta })) ?? [] } }
      : { sourceIn: clip.sourceIn + delta }),
    ...(trackingSplit ? { tracking: { ...clip.tracking as MotionTrack, samples: trackingSplit.right } } : {}),
  };
  const second = clip.compound !== undefined ? stripEmptyKeyContainers(secondRaw) : secondRaw;
  const firstFinal = clip.compound !== undefined ? stripEmptyKeyContainers(first) : first;
  // Apply sequentially so each half is validated against siblings.
  let next = removeClip(project, trackId, clipId);
  next = addClip(next, firstFinal);
  next = addClip(next, second);
  return { project: next, firstId: firstFinal.id, secondId: second.id };
}

/**
 * Mission 25 — pack same-track clips into one compound container.
 * Atomic (pure: a throw discards the scratch doc) and overlap-safe: the
 * parent occupies the exact span of the packed clips, so removal-then-add
 * never collides with surviving siblings.
 */
export function packCompound(
  project: Project,
  trackId: string,
  clipIds: string[],
  name: string,
): { project: Project; parentId: string } {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  if (host.kind === "audio") {
    throw new EditorValidationError("INVALID_COMPOUND", "compound clips are video-only in v1 (audio lanes rejected)", {
      trackId,
    });
  }
  const picked: Clip[] = [];
  for (const clipId of clipIds) {
    const clip = host.clips.find((c) => c.id === clipId);
    if (!clip) {
      throw new EditorValidationError("CLIP_NOT_FOUND", `clip not found: ${clipId}`, { clipId });
    }
    picked.push(clip);
  }
  if (picked.length === 0) {
    throw new EditorValidationError("INVALID_COMPOUND", "nothing selected to pack");
  }
  const { parent } = packCompoundClips({ name, trackKind: host.kind, clips: picked });
  const withParent: Clip = { ...parent, trackId: host.id };
  let next = project;
  for (const clip of picked) {
    next = removeClip(next, trackId, clip.id);
  }
  next = addClip(next, withParent);
  return { project: next, parentId: withParent.id };
}

/**
 * Mission 25 — expand a compound back into top-level clips (ids restored).
 * Atomic: blocked lanes (overlaps from edits made after packing) reject the
 * whole op — the input doc is untouched on throw.
 */
export function expandCompound(project: Project, trackId: string, clipId: string): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const parent = getClipOrThrow(host, clipId);
  if (parent.compound === undefined) {
    throw new EditorValidationError("INVALID_COMPOUND", `clip is not a compound: ${clipId}`, { clipId });
  }
  const children = expandCompoundToClips(parent, host.id);
  let next = removeClip(project, trackId, clipId);
  for (const child of children) {
    next = addClip(next, child);
  }
  return next;
}

/**
 * Mission 25 — add an adjustment layer to a video lane. Atomic like addClip
 * (overlap with picture clips still applies — grades occupy lane space).
 */
export function addAdjustmentClip(
  project: Project,
  trackId: string,
  input: { start: number; duration: number; effects: AdjustmentPayload["effects"]; strength?: number; name?: string },
): { project: Project; clipId: string } {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  if (host.kind === "audio") {
    throw new EditorValidationError("INVALID_ADJUSTMENT", "adjustment layers cannot live on audio lanes", {
      trackId,
    });
  }
  const clip = createAdjustmentClip({ trackId: host.id, ...input });
  const next = addClip(project, clip);
  return { project: next, clipId: clip.id };
}

/**
 * Mission 25 — set or clear an adjustment stack. Clearing restores a plain
 * card clip (timing untouched). The host lane must be video.
 */
export function setAdjustment(
  project: Project,
  trackId: string,
  clipId: string,
  payload: AdjustmentPayload | undefined,
): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  if (host.kind === "audio") {
    throw new EditorValidationError("INVALID_ADJUSTMENT", "adjustment layers cannot live on audio lanes", {
      trackId,
      clipId,
    });
  }
  return updateClip(project, trackId, clipId, {
    adjustment: payload,
  });
}

/**
 * Mission 25 — attach an empty motion track to a leaf clip. One track per
 * clip in v1 (re-attaching replaces nothing — it throws when present).
 */
export function addMotionTrack(
  project: Project,
  trackId: string,
  clipId: string,
  name?: string,
): { project: Project; trackSampleId: string } {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const clip = getClipOrThrow(host, clipId);
  if (clip.tracking !== undefined) {
    throw new EditorValidationError("INVALID_TRACKING", "clip already has a motion track (v1: one per clip)", {
      clipId,
    });
  }
  const motion = createMotionTrack(name);
  assertValidTracking({ ...clip, tracking: motion });
  const next = updateClip(project, trackId, clipId, { tracking: motion });
  return { project: next, trackSampleId: motion.id };
}

/** Mission 25 — record one sample (insert sorted, same-tick replaces). */
export function addTrackSample(
  project: Project,
  trackId: string,
  clipId: string,
  time: number,
  x: number,
  y: number,
): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const clip = getClipOrThrow(host, clipId);
  if (clip.tracking === undefined) {
    throw new EditorValidationError("INVALID_TRACKING", "clip has no motion track — add one first", {
      clipId,
    });
  }
  const rel = Math.round(time - clip.start);
  const motion = addTrackSampleDoc(clip.tracking, rel, x, y);
  assertValidTracking({ ...clip, tracking: motion });
  return updateClip(project, trackId, clipId, { tracking: motion });
}

/** Mission 25 — delete one sample (no-op when absent). */
export function removeTrackSample(project: Project, trackId: string, clipId: string, time: number): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const clip = getClipOrThrow(host, clipId);
  if (clip.tracking === undefined) return project;
  const rel = Math.round(time - clip.start);
  return updateClip(project, trackId, clipId, {
    tracking: removeTrackSampleDoc(clip.tracking, rel),
  });
}

/** Mission 25 — detach the motion track (keyframes baked earlier survive). */
export function removeMotionTrack(project: Project, trackId: string, clipId: string): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const clip = getClipOrThrow(host, clipId);
  if (clip.tracking === undefined) return project;
  return updateClip(project, trackId, clipId, {
    tracking: undefined as unknown as MotionTrack,
  });
}

/**
 * Mission 25 — bake a clip's track into x/y keyframes (replacing x/y,
 * keeping every other prop). The track itself stays attached (re-bakeable).
 */
export function bakeTracking(project: Project, trackId: string, clipId: string): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const clip = getClipOrThrow(host, clipId);
  const keyframes = bakeTrackingIntoKeyframes(clip);
  return updateClip(project, trackId, clipId, { keyframes });
}

/**
 * Mission 25 — attach (or replace) a multicam angle set. Video lanes only;
 * the parent must not carry `assetId` (angles are the media).
 */
export function setMulticam(
  project: Project,
  trackId: string,
  clipId: string,
  payload: MulticamPayload | undefined,
): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  if (host.kind === "audio") {
    throw new EditorValidationError("INVALID_MULTICAM", "multicam clips cannot live on audio lanes", {
      trackId,
      clipId,
    });
  }
  // Exclusivity with compound/adjustment/tracking is enforced by validation
  // (updateClip revalidates): attaching to such a clip throws, never drops.
  return updateClip(project, trackId, clipId, {
    ...(payload === undefined
      ? { multicam: undefined as unknown as MulticamPayload }
      : { multicam: payload }),
  });
}

/**
 * Mission 25 — cut to another angle. Timing/effects/keys are untouched, so
 * a cut is always a single journal entry upstream and never disturbs sync.
 */
export function switchMulticamAngle(project: Project, trackId: string, clipId: string, angleId: string): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const clip = getClipOrThrow(host, clipId);
  if (clip.multicam === undefined) {
    throw new EditorValidationError("INVALID_MULTICAM", `clip is not multicam: ${clipId}`, { clipId });
  }
  return updateClip(project, trackId, clipId, {
    multicam: switchMulticamAngleDoc(clip.multicam, angleId),
  });
}

/** Mission 25 — append an angle to a multicam clip. */
export function addMulticamAngle(
  project: Project,
  trackId: string,
  clipId: string,
  angle: { id?: string; name: string; assetId?: string; sourceIn?: number },
): { project: Project; angleId: string } {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const clip = getClipOrThrow(host, clipId);
  if (clip.multicam === undefined) {
    throw new EditorValidationError("INVALID_MULTICAM", `clip is not multicam: ${clipId}`, { clipId });
  }
  const next = addMulticamAngleDoc(clip.multicam, angle);
  const added = next.angles[next.angles.length - 1] as { id: string };
  return { project: updateClip(project, trackId, clipId, { multicam: next }), angleId: added.id };
}

/** Mission 25 — remove an angle (keeps ≥2; active falls back to first). */
export function removeMulticamAngle(project: Project, trackId: string, clipId: string, angleId: string): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const clip = getClipOrThrow(host, clipId);
  if (clip.multicam === undefined) {
    throw new EditorValidationError("INVALID_MULTICAM", `clip is not multicam: ${clipId}`, { clipId });
  }
  return updateClip(project, trackId, clipId, {
    multicam: removeMulticamAngleDoc(clip.multicam, angleId),
  });
}

/** Mission 9 — markers sorted by time (absent = none). */
export function getMarkers(project: Project): Marker[] {
  return [...(project.markers ?? [])].sort((a, b) => a.time - b.time);
}

export const MAX_MARKER_NAME_LENGTH = 120;

function assertValidMarker(marker: Marker): void {
  if (typeof marker.id !== "string" || !marker.id.trim()) {
    throw new EditorValidationError("INVALID_MARKER", "marker id must be a non-empty string");
  }
  if (!Number.isInteger(marker.time) || marker.time < 0) {
    throw new EditorValidationError("INVALID_MARKER", "marker time must be an integer >= 0", {
      markerId: marker.id,
    });
  }
  const name = typeof marker.name === "string" ? marker.name.trim() : "";
  if (!name) {
    throw new EditorValidationError("INVALID_MARKER", "marker name must not be empty", {
      markerId: marker.id,
    });
  }
  if (name.length > MAX_MARKER_NAME_LENGTH) {
    throw new EditorValidationError(
      "INVALID_MARKER",
      `marker name too long (${MAX_MARKER_NAME_LENGTH} max)`,
      { markerId: marker.id },
    );
  }
}

/** Add a marker (default name `Marker N`); returns the project and new id. */
export function addMarker(
  project: Project,
  input: { id?: string; time: number; name?: string },
): { project: Project; id: string } {
  const markers = getMarkers(project);
  const id = input.id ?? generateId("marker");
  if (markers.some((m) => m.id === id)) {
    throw new EditorValidationError("DUPLICATE_ID", `duplicate marker id: ${id}`, {
      markerId: id,
    });
  }
  const marker: Marker = {
    id,
    time: input.time,
    name: input.name?.trim() ? input.name.trim() : `Marker ${markers.length + 1}`,
  };
  assertValidMarker(marker);
  return { project: { ...project, markers: [...markers, marker], updatedAt: nowIso() }, id };
}

export function removeMarker(project: Project, markerId: string): Project {
  const markers = getMarkers(project);
  if (!markers.some((m) => m.id === markerId)) {
    throw new EditorValidationError("INVALID_MARKER", `marker not found: ${markerId}`, {
      markerId,
    });
  }
  return { ...project, markers: markers.filter((m) => m.id !== markerId), updatedAt: nowIso() };
}

export function renameMarker(project: Project, markerId: string, name: string): Project {
  const markers = getMarkers(project);
  const marker = markers.find((m) => m.id === markerId);
  if (!marker) {
    throw new EditorValidationError("INVALID_MARKER", `marker not found: ${markerId}`, {
      markerId,
    });
  }
  const next: Marker = { ...marker, name };
  assertValidMarker(next);
  return {
    ...project,
    markers: markers.map((m) => (m.id === markerId ? { ...m, name: next.name } : m)),
    updatedAt: nowIso(),
  };
}

/** Nearest marker strictly before `at` (navigation). */
export function prevMarker(project: Project, at: MediaTicks): Marker | undefined {
  let best: Marker | undefined;
  for (const m of getMarkers(project)) {
    if (m.time < at && (!best || m.time > best.time)) best = m;
  }
  return best;
}

/** Nearest marker strictly after `at` (navigation). */
export function nextMarker(project: Project, at: MediaTicks): Marker | undefined {
  let best: Marker | undefined;
  for (const m of getMarkers(project)) {
    if (m.time > at && (!best || m.time < best.time)) best = m;
  }
  return best;
}

/**
 * Mission 10 — lane rewrite with full validation (fields + id uniqueness +
 * no overlaps) for batch timeline ops. Locked lanes refuse. Clips are stored
 * sorted by start. Unlike single-clip paths this validates the whole lane at
 * once, so formation/ripple/roll/slide writes are all-or-nothing.
 */
export function replaceTrackClips(project: Project, trackId: string, clips: Clip[]): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const ids = new Set<string>();
  for (const clip of clips) {
    assertValidClipFields(clip);
    if (clip.trackId !== host.id) {
      throw new EditorValidationError(
        "INVALID_TRACK",
        `clip ${clip.id} trackId must match host track ${host.id}`,
        { trackId: host.id, clipId: clip.id },
      );
    }
    if (ids.has(clip.id)) {
      throw new EditorValidationError("DUPLICATE_ID", `duplicate clip id: ${clip.id}`, {
        clipId: clip.id,
      });
    }
    ids.add(clip.id);
  }
  const sorted = [...clips].sort((a, b) => a.start - b.start);
  for (let i = 1; i < sorted.length; i++) {
    const prev = sorted[i - 1];
    const cur = sorted[i];
    if (cur.start < prev.start + prev.duration) {
      throw new EditorValidationError(
        "OVERLAPS_EXISTING_CLIP",
        `clip overlaps existing clip: ${prev.id}`,
        { existingId: prev.id, clipId: cur.id },
      );
    }
  }
  return replaceTrack(project, { ...host, clips: sorted });
}

// ---------------------------------------------------------------------------
// Mission 10 — advanced timeline operations.
//
// Overlap/gap semantics (shared by all ops below):
// - Lanes never hold overlaps: every op validates the full lane on write.
// - Gaps are ordinary timeline space: ripple shifts everything downstream of
//   the edit (across gaps); roll/slide preserve outer bounds of the pair.
// - Locked lanes reject (TRACK_LOCKED); muted/hidden lanes edit normally —
//   those flags gate *evaluation* (preview), never editability.
// - sourceIn convention: timeline deltas scale by clip.speed and round to
//   integer ticks (playback maps sourceIn + offset*speed). Legacy trim keeps
//   its unscaled shift for backward compatibility (known debt for speed≠1).
// ---------------------------------------------------------------------------

/**
 * Ripple delete: remove the clip and shift everything at/after its end
 * earlier by its duration, closing the gap. Boundary clips are unaffected
 * when nothing follows.
 */
export function rippleDelete(project: Project, trackId: string, clipId: string): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const clip = getClipOrThrow(host, clipId);
  const end = clip.start + clip.duration;
  const rest = host.clips
    .filter((c) => c.id !== clipId)
    .map((c) => (c.start >= end ? { ...c, start: c.start - clip.duration } : c));
  const next = replaceTrackClips(project, trackId, rest);
  // Mission 18 — downstream transitions close the gap with the clips
  // (same shift). Transitions at the deleted span are preserved (dangling or
  // re-glued); duplicates stay valid and resolve deterministically.
  const transitions = shiftTransitionsAfter(next.transitions ?? [], trackId, end, -clip.duration);
  return { ...next, transitions, updatedAt: next.updatedAt };
}

/**
 * Ripple trim (trailing edge): resize the clip and shift everything at/after
 * its old end by the same delta (extends push right, shortens pull left).
 * Extension has no source-length bound in this model (length unknown).
 */
export function rippleTrimEnd(
  project: Project,
  trackId: string,
  clipId: string,
  newEnd: number,
): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const clip = getClipOrThrow(host, clipId);
  const oldEnd = clip.start + clip.duration;
  if (!Number.isInteger(newEnd) || newEnd <= clip.start) {
    throw new EditorValidationError("NON_POSITIVE_DURATION", "trim point must leave duration > 0");
  }
  if (newEnd === oldEnd) return project;
  const delta = newEnd - oldEnd;
  const next = host.clips.map((c) => {
    if (c.id === clipId) {
      const newDuration = newEnd - c.start;
      // Mission 16 — trailing ripple prunes keys past the new tail.
      return { ...c, duration: newDuration, ...shiftClipTimeKeys(c, 0, newDuration) };
    }
    if (c.start >= oldEnd) return { ...c, start: c.start + delta };
    return c;
  });
  const applied = replaceTrackClips(project, trackId, next);
  // Mission 18 — the edited edge plus everything downstream shifts together.
  const transitions = shiftTransitionsAfter(applied.transitions ?? [], trackId, oldEnd, delta);
  return { ...applied, transitions, updatedAt: applied.updatedAt };
}

/**
 * Ripple trim (leading edge): cut the head up to `newStart` (strictly inside
 * the clip), shifting sourceIn by delta*speed (rounded) while the timeline
 * start stays put, and pull everything at/after the old end earlier by delta.
 * The total downstream span shrinks by delta.
 */
export function rippleTrimStart(
  project: Project,
  trackId: string,
  clipId: string,
  newStart: number,
): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const clip = getClipOrThrow(host, clipId);
  const end = clip.start + clip.duration;
  if (newStart === clip.start) return project;
  if (!Number.isInteger(newStart) || newStart <= clip.start || newStart >= end) {
    throw new EditorValidationError("NON_POSITIVE_DURATION", "trim point must be strictly inside the clip");
  }
  const delta = newStart - clip.start;
  const sourceIn = Math.round(clip.sourceIn + delta * clip.speed);
  if (sourceIn < 0) {
    throw new EditorValidationError("INVALID_SOURCE_IN", "trim would move sourceIn below 0", {
      clipId: clip.id,
    });
  }
  const next = host.clips.map((c) => {
    if (c.id === clipId) {
      const newDuration = c.duration - delta;
      // Mission 16 — the head is cut but the start stays: keys shift with
      // the removed media (same convention as trimClipStart).
      return { ...c, duration: newDuration, sourceIn, ...shiftClipTimeKeys(c, delta, newDuration) };
    }
    if (c.start >= end) return { ...c, start: c.start - delta };
    return c;
  });
  const applied = replaceTrackClips(project, trackId, next);
  // Mission 18 — downstream (at/after the old end) pulls left with the clips.
  const transitions = shiftTransitionsAfter(applied.transitions ?? [], trackId, end, -delta);
  return { ...applied, transitions, updatedAt: applied.updatedAt };
}

function nextClipAfter(track: Track, startTicks: number): Clip | undefined {
  let best: Clip | undefined;
  for (const c of track.clips) {
    if (c.start >= startTicks && (!best || c.start < best.start)) best = c;
  }
  return best;
}

/**
 * Roll edit: move the boundary between a clip and its following clip.
 * The left clip's end and the right clip's start move together to
 * `newBoundary`; the right clip's sourceIn shifts by shift*speed (rounded).
 * Outer bounds of the pair are fixed, so neighbors and gaps are preserved.
 * Requires a following clip on the lane.
 */
export function rollEdit(
  project: Project,
  trackId: string,
  leftClipId: string,
  newBoundary: number,
): Project {
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const left = getClipOrThrow(host, leftClipId);
  const right = nextClipAfter(host, left.start + left.duration);
  if (!right) {
    throw new EditorValidationError("CLIP_NOT_FOUND", `roll needs a clip after ${leftClipId}`, {
      clipId: leftClipId,
    });
  }
  if (!Number.isInteger(newBoundary)) {
    throw new EditorValidationError("NON_POSITIVE_DURATION", "roll boundary must be an integer tick");
  }
  const b = right.start;
  const rightEnd = right.start + right.duration;
  if (newBoundary <= left.start || newBoundary >= rightEnd) {
    throw new EditorValidationError(
      "NON_POSITIVE_DURATION",
      "roll boundary must leave both clips with duration > 0",
    );
  }
  const sourceIn = Math.round(right.sourceIn + (newBoundary - b) * right.speed);
  if (sourceIn < 0) {
    throw new EditorValidationError("INVALID_SOURCE_IN", "roll would move sourceIn below 0", {
      clipId: right.id,
    });
  }
  const next = host.clips.map((c) => {
    // Mission 16 — left is a trailing trim (prune the tail keys); right is a
    // leading trim of its own head (shift with the cut media).
    if (c.id === left.id) {
      const newDuration = newBoundary - c.start;
      return { ...c, duration: newDuration, ...shiftClipTimeKeys(c, 0, newDuration) };
    }
    if (c.id === right.id) {
      const newDuration = rightEnd - newBoundary;
      return {
        ...c,
        start: newBoundary,
        duration: newDuration,
        sourceIn,
        ...shiftClipTimeKeys(c, newBoundary - b, newDuration),
      };
    }
    return c;
  });
  const applied = replaceTrackClips(project, trackId, next);
  // Mission 18 — the rolled cut carries its transition(s). Both the old
  // right-start and (when gapped) the old left-end glue to the new boundary.
  let transitions = moveTransitionAt(applied.transitions ?? [], trackId, b, newBoundary);
  const leftEndOld = left.start + left.duration;
  if (leftEndOld !== b) {
    transitions = moveTransitionAt(transitions, trackId, leftEndOld, newBoundary);
  }
  return { ...applied, transitions, updatedAt: applied.updatedAt };
}

/**
 * Slip: shift the source window by a timeline delta without moving the clip.
 * sourceIn changes by round(delta*speed); the timeline position, duration,
 * neighbors, and gaps are untouched. Floor: sourceIn stays >= 0.
 */
export function slipClip(project: Project, trackId: string, clipId: string, deltaTicks: number): Project {
  if (!Number.isInteger(deltaTicks)) {
    throw new EditorValidationError("INVALID_SOURCE_IN", "slip delta must be an integer tick");
  }
  if (deltaTicks === 0) return project;
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const clip = getClipOrThrow(host, clipId);
  const sourceIn = Math.round(clip.sourceIn + deltaTicks * clip.speed);
  if (sourceIn < 0) {
    throw new EditorValidationError("INVALID_SOURCE_IN", "slip would move sourceIn below 0", {
      clipId: clip.id,
    });
  }
  // Mission 16 — the media slides under a fixed window: keys shift with it.
  return updateClip(project, trackId, clipId, {
    sourceIn,
    ...shiftClipTimeKeys(clip, deltaTicks, clip.duration),
  });
}

/**
 * Slide: move a clip along the lane while its immediate neighbors compensate,
 * keeping the total span constant (prev extends/shrinks, next shrinks/extends,
 * source windows shift by delta*speed). Requires adjacent neighbors on both
 * sides (prev.end == start, end == next.start) — otherwise the compensation
 * is ambiguous and the op is rejected.
 */
export function slideClip(
  project: Project,
  trackId: string,
  clipId: string,
  deltaTicks: number,
): Project {
  if (!Number.isInteger(deltaTicks)) {
    throw new EditorValidationError("NEGATIVE_START", "slide delta must be an integer tick");
  }
  if (deltaTicks === 0) return project;
  const host = mustFindTrack(project.tracks, trackId);
  assertTrackUnlocked(host);
  const clip = getClipOrThrow(host, clipId);
  const end = clip.start + clip.duration;
  const prev = host.clips.find((c) => c.start + c.duration === clip.start);
  const next = host.clips.find((c) => c.start === end);
  if (!prev || !next) {
    throw new EditorValidationError(
      "CLIP_NOT_FOUND",
      `slide needs adjacent clips around ${clipId}`,
      { clipId },
    );
  }
  const prevDuration = prev.duration + deltaTicks;
  const nextDuration = next.duration - deltaTicks;
  if (prevDuration <= 0 || nextDuration <= 0) {
    throw new EditorValidationError(
      "NON_POSITIVE_DURATION",
      "slide would collapse a neighboring clip",
    );
  }
  const clipSourceIn = Math.round(clip.sourceIn + deltaTicks * clip.speed);
  const nextSourceIn = Math.round(next.sourceIn + deltaTicks * next.speed);
  if (clipSourceIn < 0 || nextSourceIn < 0) {
    throw new EditorValidationError("INVALID_SOURCE_IN", "slide would move sourceIn below 0", {
      clipId: clip.id,
    });
  }
  const nextClips = host.clips.map((c) => {
    if (c.id === prev.id) return { ...c, duration: prevDuration };
    if (c.id === clip.id) {
      return { ...c, start: c.start + deltaTicks, sourceIn: clipSourceIn };
    }
    if (c.id === next.id) {
      return { ...c, start: c.start + deltaTicks, duration: nextDuration, sourceIn: nextSourceIn };
    }
    return c;
  });
  const applied = replaceTrackClips(project, trackId, nextClips);
  // Mission 18 — both compensated boundaries travel with the slide.
  let transitions = moveTransitionAt(applied.transitions ?? [], trackId, clip.start, clip.start + deltaTicks);
  transitions = moveTransitionAt(transitions, trackId, end, end + deltaTicks);
  return { ...applied, transitions, updatedAt: applied.updatedAt };
}

// ---------------------------------------------------------------------------
// Mission 18 — transitions (track-local, clip-identity-independent).
//
// Stored as `project.transitions` (absent = none), keyed by `trackId + at`.
// Creation is strict (needs a real cut + fitting handles + non-overlapping
// windows); preservation is lenient (trims/ripples can leave dangling
// entries that render as hard cuts until handles allow again).
// ---------------------------------------------------------------------------

/** All transitions sorted by (trackId, at, id). */
export function getTransitions(project: Project): ClipTransition[] {
  return getTransitionsList(project);
}

/** Transitions on one lane, sorted by `at`. */
export function getTrackTransitionsList(project: Project, trackId: string): ClipTransition[] {
  return getTransitionsList(project).filter((t) => t.trackId === trackId);
}

function assertTransitionWindowFree(
  track: Track,
  transitions: readonly ClipTransition[],
  candidate: ClipTransition,
  ignoreId?: string,
): void {
  const candWindow =
    candidate.type === "fade" && track.clips.length > 0
      ? null
      : null;
  void candWindow;
  // Window overlap check uses the same centered/edge math as rendering, but
  // only against *active* placements (dangling entries never block — they
  // are preserved history, not layout).
  const candPlacement = placeTransition(track.clips, candidate);
  if (candPlacement.kind === "dangling" || !candPlacement.window) return;
  for (const other of transitions) {
    if (other.trackId !== track.id || other.id === (ignoreId ?? candidate.id)) continue;
    const otherPlacement = placeTransition(track.clips, other);
    if (otherPlacement.kind === "dangling" || !otherPlacement.window) continue;
    const a = candPlacement.window;
    const b = otherPlacement.window;
    if (a.start < b.end && b.start < a.end) {
      throw new EditorValidationError(
        "INVALID_TRANSITION",
        `transition overlaps existing transition: ${other.id}`,
        { transitionId: candidate.id, existingId: other.id },
      );
    }
  }
}

/**
 * Add a transition at a cut. Strict: the lane must be video + unlocked, the
 * cut must be adjacent (or a single fade edge), handles must fit, and the
 * window must not overlap another active window on the lane.
 */
export function addTransition(
  project: Project,
  input: {
    id?: string;
    trackId: string;
    at: number;
    durationTicks: number;
    type: TransitionType;
    direction?: TransitionDirection;
  },
): Project {
  const host = mustFindTrack(project.tracks, input.trackId);
  assertTrackUnlocked(host);
  if (host.kind === "audio") {
    throw new EditorValidationError("INVALID_TRANSITION", "transitions are video-only (main/overlay)", {
      trackId: host.id,
    });
  }
  const candidate: ClipTransition = {
    id: input.id ?? generateId("tr"),
    trackId: host.id,
    at: Math.round(input.at),
    durationTicks: Math.round(input.durationTicks),
    type: input.type,
    ...(input.direction !== undefined ? { direction: input.direction } : {}),
  };
  assertValidTransitionFields(candidate);
  const existing = project.transitions ?? [];
  if (existing.some((t) => t.id === candidate.id)) {
    throw new EditorValidationError("DUPLICATE_ID", `duplicate transition id: ${candidate.id}`, {
      transitionId: candidate.id,
    });
  }
  // Strict adjacency + handle fit (dangling candidates are rejected here;
  // they only arise later via trims/ripples that shrink handles).
  const placement = placeTransition(host.clips, candidate);
  if (placement.kind === "dangling") {
    throw new EditorValidationError(
      "INVALID_TRANSITION",
      "transition needs adjacent clips at `at` (or a single fade edge) with fitting handles",
      { transitionId: candidate.id },
    );
  }
  assertTransitionWindowFree(host, existing, candidate);
  return { ...project, transitions: [...existing, candidate], updatedAt: nowIso() };
}

/** Remove a transition (locked lanes refuse). */
export function removeTransition(project: Project, transitionId: string): Project {
  const found = (project.transitions ?? []).find((t) => t.id === transitionId);
  if (!found) {
    throw new EditorValidationError("INVALID_TRANSITION", `transition not found: ${transitionId}`, {
      transitionId,
    });
  }
  const host = mustFindTrack(project.tracks, found.trackId);
  assertTrackUnlocked(host);
  return {
    ...project,
    transitions: (project.transitions ?? []).filter((t) => t.id !== transitionId),
    updatedAt: nowIso(),
  };
}

export interface TransitionPatch {
  durationTicks?: number;
  type?: TransitionType;
  direction?: TransitionDirection | null;
  at?: number;
}

/**
 * Patch duration/type/direction/cut. Re-validates adjacency + window
 * overlaps (excluding self). Moving `at` re-glues to the new cut.
 */
export function updateTransition(
  project: Project,
  transitionId: string,
  patch: TransitionPatch,
): Project {
  const found = (project.transitions ?? []).find((t) => t.id === transitionId);
  if (!found) {
    throw new EditorValidationError("INVALID_TRANSITION", `transition not found: ${transitionId}`, {
      transitionId,
    });
  }
  const host = mustFindTrack(project.tracks, found.trackId);
  assertTrackUnlocked(host);
  const next: ClipTransition = {
    ...found,
    ...(patch.durationTicks !== undefined ? { durationTicks: Math.round(patch.durationTicks) } : {}),
    ...(patch.type !== undefined ? { type: patch.type } : {}),
    ...(patch.at !== undefined ? { at: Math.round(patch.at) } : {}),
    ...(patch.direction !== undefined
      ? patch.direction === null
        ? { direction: undefined }
        : { direction: patch.direction }
      : {}),
  };
  if (next.direction === undefined) {
    const { direction: _dropped, ...rest } = next;
    void _dropped;
    assertValidTransitionFields(rest as ClipTransition);
    const placement = placeTransition(host.clips, rest as ClipTransition);
    if (placement.kind === "dangling") {
      throw new EditorValidationError("INVALID_TRANSITION", "patched transition has no fitting cut", {
        transitionId,
      });
    }
    assertTransitionWindowFree(host, project.transitions ?? [], rest as ClipTransition, transitionId);
    return {
      ...project,
      transitions: (project.transitions ?? []).map((t) => (t.id === transitionId ? (rest as ClipTransition) : t)),
      updatedAt: nowIso(),
    };
  }
  assertValidTransitionFields(next);
  const placement = placeTransition(host.clips, next);
  if (placement.kind === "dangling") {
    throw new EditorValidationError("INVALID_TRANSITION", "patched transition has no fitting cut", {
      transitionId,
    });
  }
  assertTransitionWindowFree(host, project.transitions ?? [], next, transitionId);
  return {
    ...project,
    transitions: (project.transitions ?? []).map((t) => (t.id === transitionId ? next : t)),
    updatedAt: nowIso(),
  };
}

function replaceTrack(project: Project, next: Track): Project {
  const tracks: SceneTracks =
    next.kind === "main" || project.tracks.main.id === next.id
      ? { ...project.tracks, main: { ...next, kind: "main" as const } }
      : next.kind === "overlay"
        ? {
            ...project.tracks,
            overlay: project.tracks.overlay.map((t) => (t.id === next.id ? next : t)),
          }
        : {
            ...project.tracks,
            audio: project.tracks.audio.map((t) => (t.id === next.id ? next : t)),
          };
  return { ...project, tracks, updatedAt: nowIso() };
}

export function getTrackDuration(track: Track): number {
  let max = 0;
  for (const c of track.clips) max = Math.max(max, c.start + c.duration);
  return max;
}

export function getProjectDuration(project: Project): number {
  let max = 0;
  for (const t of getAllTracks(project.tracks)) max = Math.max(max, getTrackDuration(t));
  return max;
}

export interface ProjectValidationIssue {
  code: ValidationCode;
  message: string;
  details?: Record<string, string>;
}

export interface ValidateProjectOptions {
  /** Known media-bin asset ids. Clips pointing elsewhere are dangling links. */
  assetIds?: Set<string> | Iterable<string>;
}

/**
 * Full-document check — returns issues instead of throwing.
 * Covers identity, canvas, fps, tracks, clips, motion, effects, captions,
 * markers, background, id uniqueness, clip↔track references, asset references and
 * per-track overlap invariants. Deterministic order (stable for tests).
 */
export function validateProject(
  project: unknown,
  opts?: ValidateProjectOptions,
): ProjectValidationIssue[] {
  const issues: ProjectValidationIssue[] = [];
  const push = (code: ValidationCode, message: string, details?: Record<string, string>): void => {
    issues.push(details ? { code, message, details } : { code, message });
  };

  if (!project || typeof project !== "object" || Array.isArray(project)) {
    push("INVALID_JSON", "project must be an object");
    return issues;
  }
  const doc = project as Record<string, unknown>;

  // --- identity ---
  if (typeof doc.id !== "string" || !(doc.id as string).trim()) {
    push("INVALID_PROJECT_ID", "project id must be a non-empty string");
  }
  if (typeof doc.name !== "string" || !(doc.name as string).trim()) {
    push("EMPTY_NAME", "empty project name");
  }
  if (
    !Number.isInteger(doc.width) ||
    !Number.isInteger(doc.height) ||
    (doc.width as number) <= 0 ||
    (doc.height as number) <= 0 ||
    (doc.width as number) > MAX_CANVAS_EDGE ||
    (doc.height as number) > MAX_CANVAS_EDGE
  ) {
    push("INVALID_CANVAS", `canvas width/height must be integers 1..${MAX_CANVAS_EDGE}`);
  }
  try {
    assertValidFps(doc.fps);
  } catch (error) {
    push("INVALID_FPS", error instanceof Error ? error.message : "invalid fps");
  }
  if (typeof doc.updatedAt !== "string" || Number.isNaN(Date.parse(doc.updatedAt as string))) {
    push("INVALID_JSON", "project updatedAt must be an ISO timestamp string", {
      field: "updatedAt",
    });
  }

  // --- tracks container ---
  const tracks = doc.tracks as SceneTracks | null | undefined;
  if (!tracks || typeof tracks !== "object") {
    push("INVALID_TRACK", "project tracks must be an object");
    return issues;
  }
  if (!Array.isArray(tracks.overlay) || !Array.isArray(tracks.audio) || !tracks.main || typeof tracks.main !== "object") {
    push("INVALID_TRACK", "tracks must have { overlay[], main, audio[] }");
    return issues;
  }

  const trackIds = new Set<string>();
  const clipIds = new Set<string>();
  const assetIds = opts?.assetIds instanceof Set ? opts.assetIds : opts?.assetIds ? new Set(opts.assetIds) : undefined;

  const checkTrackShape = (t: unknown, expectedKind: TrackKind, container: string): Track | null => {
    if (!t || typeof t !== "object") {
      push("INVALID_TRACK", `track in ${container} must be an object`, { container });
      return null;
    }
    const track = t as Track;
    if (typeof track.id !== "string" || !track.id.trim()) {
      push("INVALID_TRACK", `track in ${container} must have a non-empty id`, { container });
      return null;
    }
    if (trackIds.has(track.id)) {
      push("DUPLICATE_ID", `duplicate track id: ${track.id}`, { trackId: track.id });
    } else {
      trackIds.add(track.id);
    }
    if (track.kind !== expectedKind) {
      push("INVALID_TRACK", `track ${track.id} kind must be ${expectedKind}`, {
        trackId: track.id,
        kind: String((track as { kind?: unknown }).kind ?? ""),
      });
    }
    if (typeof track.name !== "string" || !track.name.trim()) {
      push("EMPTY_TRACK_NAME", `track ${track.id} name must not be empty`, { trackId: track.id });
    }
    if (typeof track.muted !== "boolean" || typeof track.locked !== "boolean") {
      push("INVALID_TRACK", `track ${track.id} muted/locked must be booleans`, {
        trackId: track.id,
      });
    }
    // Mission 8 flags are optional for legacy docs (read as visible/un-soloed).
    if (
      (track.visible !== undefined && typeof track.visible !== "boolean") ||
      (track.solo !== undefined && typeof track.solo !== "boolean")
    ) {
      push("INVALID_TRACK", `track ${track.id} visible/solo must be booleans`, {
        trackId: track.id,
      });
    }
    if (!Array.isArray(track.clips)) {
      push("INVALID_TRACK", `track ${track.id} clips must be an array`, { trackId: track.id });
      return null;
    }
    try {
      assertValidTrackDucking(track);
    } catch (error) {
      if (error instanceof EditorValidationError) {
        push(error.code, error.message, error.details);
      } else {
        push("INVALID_TRACK", error instanceof Error ? error.message : "invalid ducking", {
          trackId: track.id,
        });
      }
    }
    return track;
  };

  const validTracks: Track[] = [];
  for (const t of tracks.overlay) {
    const checked = checkTrackShape(t, "overlay", "overlay");
    if (checked) validTracks.push(checked);
  }
  {
    const checked = checkTrackShape(tracks.main, "main", "main");
    if (checked) {
      validTracks.push(checked);
    } else {
      push("INVALID_TRACK", "project must have a main track");
    }
  }
  for (const t of tracks.audio) {
    const checked = checkTrackShape(t, "audio", "audio");
    if (checked) validTracks.push(checked);
  }

  // --- clips ---
  for (const track of validTracks) {
    if (!Array.isArray(track.clips)) continue;
    for (const clip of track.clips) {
      if (!clip || typeof clip !== "object") {
        push("INVALID_CLIP_NAME", `track ${track.id} has an invalid clip entry`, {
          trackId: track.id,
        });
        continue;
      }
      const c = clip as Clip;
      // trackId must point at the hosting track.
      if (c.trackId !== track.id) {
        push("INVALID_TRACK", `clip ${String(c.id ?? "?")} trackId must match host track ${track.id}`, {
          trackId: track.id,
          clipId: String(c.id ?? "?"),
        });
      }
      if (typeof c.id === "string" && c.id.trim()) {
        if (clipIds.has(c.id)) {
          push("DUPLICATE_ID", `duplicate clip id: ${c.id}`, { clipId: c.id });
        } else {
          clipIds.add(c.id);
        }
      }
      // Mission 25 — nested compound children share the project id space
      // (pack preserves ids; expand restores them). Collisions with
      // top-level clips or other nests are duplicate ids, not silent
      // overwrites.
      if (c.compound !== undefined && Array.isArray(c.compound.clips)) {
        for (const child of c.compound.clips) {
          const childId = (child as { id?: unknown }).id;
          if (typeof childId === "string" && childId.trim()) {
            if (clipIds.has(childId)) {
              push("DUPLICATE_ID", `duplicate nested clip id: ${childId}`, { clipId: childId });
            } else {
              clipIds.add(childId);
            }
          }
        }
      }
      try {
        assertValidClipFields(c, assetIds ? { assetIds } : undefined);
      } catch (error) {
        if (error instanceof EditorValidationError) {
          push(error.code, error.message, error.details);
        } else {
          push("INVALID_CLIP_NAME", error instanceof Error ? error.message : "invalid clip", {
            clipId: String(c.id ?? "?"),
          });
        }
      }
    }
    // Overlap invariant per track (sorted scan, deterministic).
    const sorted = [...track.clips]
      .filter((c): c is Clip => !!c && typeof c === "object" && Number.isInteger((c as Clip).start) && Number.isInteger((c as Clip).duration))
      .sort((a, b) => (a as Clip).start - (b as Clip).start);
    for (let i = 1; i < sorted.length; i++) {
      const prev = sorted[i - 1];
      const cur = sorted[i];
      if (cur.start < prev.start + prev.duration) {
        push("OVERLAPS_EXISTING_CLIP", `${prev.id} overlaps ${cur.id}`, {
          trackId: track.id,
          clipId: cur.id,
          existingId: prev.id,
        });
      }
    }
  }

  // --- captions ---
  const captions = (doc.captions ?? []) as unknown;
  if (captions !== undefined && captions !== null) {
    if (!Array.isArray(captions)) {
      push("INVALID_CAPTION", "project captions must be an array");
    } else {
      const cueIds = new Set<string>();
      for (const cue of captions as CaptionCue[]) {
        if (!cue || typeof cue !== "object") {
          push("INVALID_CAPTION", "invalid caption cue");
          continue;
        }
        if (typeof cue.id !== "string" || !cue.id.trim()) {
          push("INVALID_CAPTION", "cue id must be non-empty");
          continue;
        }
        if (cueIds.has(cue.id)) {
          push("DUPLICATE_ID", `duplicate cue id: ${cue.id}`, { cueId: cue.id });
        } else {
          cueIds.add(cue.id);
        }
        if (!Number.isInteger(cue.start) || cue.start < 0 || !Number.isInteger(cue.end) || cue.end <= cue.start) {
          push("INVALID_CAPTION", `cue ${cue.id} has an invalid range`, { cueId: cue.id });
        }
        const text = typeof cue.text === "string" ? cue.text.replace(/\r/g, "").trim() : "";
        if (!text) {
          push("INVALID_CAPTION", `cue ${cue.id} text must not be empty`, { cueId: cue.id });
        } else if (text.length > 500) {
          push("INVALID_CAPTION", `cue ${cue.id} too long (500 max)`, { cueId: cue.id });
        }
      }
    }
  }

  // --- captionStyle (Mission 21; absent = default, backward compatible) ---
  const captionStyle = (doc as Record<string, unknown>).captionStyle as unknown;
  if (captionStyle !== undefined && captionStyle !== null) {
    try {
      assertValidCaptionStyle(captionStyle);
    } catch (error) {
      if (error instanceof EditorValidationError) {
        push(error.code, error.message, error.details);
      } else {
        push("INVALID_CAPTION", error instanceof Error ? error.message : "invalid captionStyle");
      }
    }
  }

  // --- markers (Mission 9; absent = none) ---
  const markers = (doc.markers ?? []) as unknown;
  if (markers !== undefined && markers !== null) {
    if (!Array.isArray(markers)) {
      push("INVALID_MARKER", "project markers must be an array");
    } else {
      const markerIds = new Set<string>();
      for (const marker of markers as Marker[]) {
        if (!marker || typeof marker !== "object") {
          push("INVALID_MARKER", "invalid marker entry");
          continue;
        }
        if (typeof marker.id !== "string" || !marker.id.trim()) {
          push("INVALID_MARKER", "marker id must be non-empty");
          continue;
        }
        if (markerIds.has(marker.id)) {
          push("DUPLICATE_ID", `duplicate marker id: ${marker.id}`, { markerId: marker.id });
        } else {
          markerIds.add(marker.id);
        }
        if (!Number.isInteger(marker.time) || marker.time < 0) {
          push("INVALID_MARKER", `marker ${marker.id} time must be an integer >= 0`, {
            markerId: marker.id,
          });
        }
        const name = typeof marker.name === "string" ? marker.name.trim() : "";
        if (!name) {
          push("INVALID_MARKER", `marker ${marker.id} name must not be empty`, {
            markerId: marker.id,
          });
        } else if (name.length > MAX_MARKER_NAME_LENGTH) {
          push("INVALID_MARKER", `marker ${marker.id} too long (${MAX_MARKER_NAME_LENGTH} max)`, {
            markerId: marker.id,
          });
        }
      }
    }
  }

  // --- background ---
  const background = doc.background as CanvasBackground | undefined;
  if (background !== undefined && background !== null) {
    const hex = /^#[0-9a-fA-F]{6}$/;
    if (typeof background !== "object" || Array.isArray(background)) {
      push("INVALID_BACKGROUND", "background must be an object");
    } else if (background.kind === "color") {
      if (!hex.test(background.color)) {
        push("INVALID_BACKGROUND", "background color must be #rrggbb");
      }
    } else if (background.kind === "gradient") {
      if (!hex.test(background.from) || !hex.test(background.to)) {
        push("INVALID_BACKGROUND", "gradient colors must be #rrggbb");
      }
      if (!Number.isFinite(background.angle)) {
        push("INVALID_BACKGROUND", "gradient angle must be finite");
      }
    } else {
      push("INVALID_BACKGROUND", "background kind must be color|gradient");
    }
  }

  // --- transitions (Mission 18; absent = none) ---
  // Lenient preservation: shape + track existence + id uniqueness only.
  // Adjacency/handle/window checks are creation-time (add/update); trims and
  // ripples may leave dangling entries that render as hard cuts.
  const transitions = (doc.transitions ?? []) as unknown;
  if (transitions !== undefined && transitions !== null) {
    if (!Array.isArray(transitions)) {
      push("INVALID_TRANSITION", "project transitions must be an array");
    } else {
      const transitionIds = new Set<string>();
      const trackById = new Map(validTracks.map((t) => [t.id, t]));
      for (const entry of transitions as ClipTransition[]) {
        if (!entry || typeof entry !== "object") {
          push("INVALID_TRANSITION", "invalid transition entry");
          continue;
        }
        if (typeof entry.id !== "string" || !entry.id.trim()) {
          push("INVALID_TRANSITION", "transition id must be non-empty");
          continue;
        }
        if (transitionIds.has(entry.id)) {
          push("DUPLICATE_ID", `duplicate transition id: ${entry.id}`, { transitionId: entry.id });
        } else {
          transitionIds.add(entry.id);
        }
        try {
          assertValidTransitionFields(entry);
        } catch (error) {
          if (error instanceof EditorValidationError) {
            push(error.code, error.message, error.details);
            continue;
          }
          push("INVALID_TRANSITION", error instanceof Error ? error.message : "invalid transition", {
            transitionId: entry.id,
          });
          continue;
        }
        if (!trackById.has(entry.trackId)) {
          push("INVALID_TRANSITION", `transition ${entry.id} references unknown track`, {
            transitionId: entry.id,
          });
        }
      }
    }
  }

  return issues;
}

/** Throw on the first validation issue (deterministic). */
export function assertValidProject(project: unknown, opts?: ValidateProjectOptions): asserts project is Project {
  const issues = validateProject(project, opts);
  if (issues.length > 0) {
    const first = issues[0];
    throw new EditorValidationError(first.code, first.message, first.details);
  }
}

// ---------------------------------------------------------------------------
// Project JSON versioning / migration.
// ---------------------------------------------------------------------------

/** Current on-disk schema. Bump when the shape changes incompatibly. */
export const CURRENT_PROJECT_JSON_VERSION = 4;
/** Oldest version we can still migrate forward. */
export const MIN_SUPPORTED_PROJECT_JSON_VERSION = 1;
/** Back-compat alias (v1 code imported this name). */
export const PROJECT_JSON_VERSION = CURRENT_PROJECT_JSON_VERSION;

export interface ProjectJsonEnvelope {
  version: number;
  project: unknown;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value);
}

/** Detect the envelope version: bare docs (no wrapper) are version 0. */
export function getProjectJsonVersion(raw: unknown): number | null {
  if (!isRecord(raw)) return null;
  if (!("project" in raw) && "id" in raw && "tracks" in raw) return 0;
  if (typeof raw.version !== "number" || !Number.isInteger(raw.version)) return null;
  if (!("project" in raw)) return null;
  return raw.version as number;
}

function normalizeTrack(track: unknown, fallbackKind: TrackKind): Track {
  const t = (track ?? {}) as Partial<Track>;
  return {
    id: typeof t.id === "string" ? t.id : generateId("track"),
    kind: t.kind ?? fallbackKind,
    name: typeof t.name === "string" ? t.name : "Track",
    clips: Array.isArray(t.clips) ? (t.clips as Clip[]) : [],
    muted: typeof t.muted === "boolean" ? t.muted : false,
    locked: typeof t.locked === "boolean" ? t.locked : false,
    visible: typeof t.visible === "boolean" ? t.visible : true,
    solo: typeof t.solo === "boolean" ? t.solo : false,
  };
}

/**
 * Migrate any supported envelope (v0 bare, v1, v2) to the current in-memory
 * shape. Throws typed EditorValidationError on garbage — never returns a
 * half-migrated doc. Invalid VALUES still fail later validation; migration
 * only fills fields that were optional in earlier versions.
 */
export function migrateProjectDoc(envelope: unknown): Project {
  if (!isRecord(envelope)) {
    throw new EditorValidationError("INVALID_JSON", "project JSON must be an object");
  }
  const version = getProjectJsonVersion(envelope);
  if (version === null) {
    throw new EditorValidationError("INVALID_JSON", "project JSON must be { version, project } or a bare project");
  }
  if (version > CURRENT_PROJECT_JSON_VERSION) {
    throw new EditorValidationError(
      "UNSUPPORTED_VERSION",
      `unsupported project version ${version} (newest supported: ${CURRENT_PROJECT_JSON_VERSION})`,
      { version: String(version) },
    );
  }
  if (version !== 0 && version < MIN_SUPPORTED_PROJECT_JSON_VERSION) {
    throw new EditorValidationError(
      "UNSUPPORTED_VERSION",
      `unsupported project version ${version} (oldest supported: ${MIN_SUPPORTED_PROJECT_JSON_VERSION})`,
      { version: String(version) },
    );
  }

  const rawDoc = version === 0 ? envelope : (envelope as unknown as ProjectJsonEnvelope).project;
  if (!isRecord(rawDoc)) {
    throw new EditorValidationError("INVALID_JSON", "project payload must be an object");
  }
  // Deep-clone so migration never mutates the caller's object (nested track
  // defaults below write into the doc).
  const doc: Record<string, unknown> = JSON.parse(JSON.stringify(rawDoc)) as Record<string, unknown>;

  // v0 → v1: bare docs predate the envelope. updatedAt + track flags were
  // introduced with the envelope; fill them so old docs validate.
  if (version === 0) {
    if (typeof doc.updatedAt !== "string") doc.updatedAt = new Date().toISOString();
    const tracks = (doc.tracks ?? {}) as Partial<SceneTracks>;
    const overlay = Array.isArray(tracks.overlay) ? tracks.overlay : [];
    const audio = Array.isArray(tracks.audio) ? tracks.audio : [];
    const main = (tracks.main ?? {}) as Partial<Track>;
    doc.tracks = {
      overlay: overlay.map((t) => normalizeTrack(t, "overlay")),
      main: normalizeTrack(main, "main"),
      audio: audio.map((t) => normalizeTrack(t, "audio")),
    };
  }

  // v1 → v2: additive defaults only (no value rewrites).
  // - updatedAt became required (older writers sometimes omitted it).
  // - muted/locked flags became required booleans.
  // - overlay/audio containers must exist.
  // v2 → v3: Mission 8 track flags (visible default true, solo default false).
  // v3 → v4: Mission 25 advanced clip kinds (compound/adjustment/tracking/
  // multicam) — all optional; legacy docs without them validate unchanged.
  // Clips pass through untouched (no field rewrites); validation enforces
  // the new shapes on load, so a corrupt v4 payload still fails loudly.
  if (version <= 2) {
    if (typeof doc.updatedAt !== "string") doc.updatedAt = new Date().toISOString();
    if (isRecord(doc.tracks)) {
      const tracks = doc.tracks as Record<string, unknown>;
      if (!Array.isArray(tracks.overlay)) tracks.overlay = [];
      if (!Array.isArray(tracks.audio)) tracks.audio = [];
      if (isRecord(tracks.main)) {
        const main = tracks.main as Record<string, unknown>;
        if (typeof main.muted !== "boolean") main.muted = false;
        if (typeof main.locked !== "boolean") main.locked = false;
        if (typeof main.visible !== "boolean") main.visible = true;
        if (typeof main.solo !== "boolean") main.solo = false;
        if (!Array.isArray(main.clips)) main.clips = [];
      }
      for (const key of ["overlay", "audio"] as const) {
        for (const t of tracks[key] as unknown[]) {
          if (isRecord(t)) {
            if (typeof t.muted !== "boolean") t.muted = false;
            if (typeof t.locked !== "boolean") t.locked = false;
            if (typeof t.visible !== "boolean") t.visible = true;
            if (typeof t.solo !== "boolean") t.solo = false;
            if (!Array.isArray(t.clips)) t.clips = [];
          }
        }
      }
    }
  }

  return doc as unknown as Project;
}

export function exportProjectJSON(project: Project): string {
  return JSON.stringify({ version: CURRENT_PROJECT_JSON_VERSION, project }, null, 2);
}

export function importProjectJSON(json: string, opts?: ValidateProjectOptions): Project {
  let parsed: unknown;
  try {
    parsed = JSON.parse(json);
  } catch {
    throw new EditorValidationError("INVALID_JSON", "invalid project JSON: parse failed");
  }
  const migrated = migrateProjectDoc(parsed);
  const issues = validateProject(migrated, opts);
  if (issues.length > 0) {
    const first = issues[0];
    throw new EditorValidationError(first.code, `invalid project JSON: ${first.message}`, first.details);
  }
  return migrated;
}
