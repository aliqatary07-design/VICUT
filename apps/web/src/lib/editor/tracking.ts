/**
 * Mission 25 — motion tracking v1 (dependency order: sixth).
 *
 * Data model + pure ops for point tracks attached to leaf clips. v1 scope
 * (deliberate, documented):
 * - manual tracks (user-placed samples) + an INJECTED detector hook for
 *   programmatic analysis — no CV/decoder in the core (pixels stay in the
 *   browser/worker layer; a future mission wires real analysis).
 * - samples are clip-relative ticks (0..clip duration), same convention as
 *   keyframes: moves are free, trims/splits adjust samples.
 * - tracker pixel space maps 1:1 onto the x/y motion props on bake (the
 *   bake step documents the mapping; canvas scaling is a future control).
 * - one track per clip in v1 (`clip.tracking`); exclusivity with compound/
 *   adjustment/multicam is enforced at validation (see asserts below).
 *
 * Pure + zero-dep. Bake-to-keyframes is here too (single journal entry
 * upstream) since it is strictly downstream of this model.
 */
import { EditorValidationError, generateId } from "./types.ts";
import type { AnimatableProp, Clip, Keyframe, MediaTicks } from "./types.ts";

/** One tracked point: clip-relative time + canvas pixel position. */
export interface TrackSample {
  time: MediaTicks;
  x: number;
  y: number;
}

export type TrackSource = "manual" | "detector";

export interface MotionTrack {
  id: string;
  name: string;
  samples: TrackSample[];
  source: TrackSource;
}

export const MAX_TRACK_SAMPLES = 1024;
const COORD_LIMIT = 32768;

export function isTrackedClip(clip: Pick<Clip, "tracking">): boolean {
  return clip.tracking !== undefined;
}

function assertSampleShape(sample: TrackSample, clipId: string): void {
  if (!sample || typeof sample !== "object") {
    throw new EditorValidationError("INVALID_TRACKING", "track samples must be objects", { clipId });
  }
  if (!Number.isInteger(sample.time) || sample.time < 0) {
    throw new EditorValidationError("INVALID_TRACKING", "track sample time must be an integer >= 0", {
      clipId,
    });
  }
  for (const axis of ["x", "y"] as const) {
    const v = sample[axis];
    if (!Number.isFinite(v) || Math.abs(v) > COORD_LIMIT) {
      throw new EditorValidationError("INVALID_TRACKING", `track sample ${axis} must be finite within ±${COORD_LIMIT}`, {
        clipId,
      });
    }
  }
}

/** Full track validation in its clip context (duration bounds + ordering). */
export function assertValidTracking(clip: Pick<Clip, "id" | "duration" | "tracking" | "compound" | "adjustment" | "multicam">): void {
  const track = clip.tracking;
  if (track === undefined) return;
  if (!track || typeof track !== "object" || Array.isArray(track)) {
    throw new EditorValidationError("INVALID_TRACKING", "motion track must be an object", {
      clipId: clip.id,
    });
  }
  if (typeof track.id !== "string" || !track.id.trim()) {
    throw new EditorValidationError("INVALID_TRACKING", "motion track id must be non-empty", {
      clipId: clip.id,
    });
  }
  if (typeof track.name !== "string" || !track.name.trim()) {
    throw new EditorValidationError("INVALID_TRACKING", "motion track name must not be empty", {
      clipId: clip.id,
    });
  }
  if (track.source !== "manual" && track.source !== "detector") {
    throw new EditorValidationError("INVALID_TRACKING", "motion track source must be manual or detector", {
      clipId: clip.id,
    });
  }
  if (!Array.isArray(track.samples)) {
    throw new EditorValidationError("INVALID_TRACKING", "motion track samples must be an array", {
      clipId: clip.id,
    });
  }
  if (track.samples.length > MAX_TRACK_SAMPLES) {
    throw new EditorValidationError("INVALID_TRACKING", `motion track holds at most ${MAX_TRACK_SAMPLES} samples`, {
      clipId: clip.id,
    });
  }
  let prev = -Infinity;
  for (const sample of track.samples) {
    assertSampleShape(sample, clip.id);
    if (sample.time > clip.duration) {
      throw new EditorValidationError("INVALID_TRACKING", "track sample time exceeds the clip duration", {
        clipId: clip.id,
      });
    }
    if (!(sample.time > prev)) {
      throw new EditorValidationError("INVALID_TRACKING", "track sample times must strictly increase", {
        clipId: clip.id,
      });
    }
    prev = sample.time;
  }
  if (clip.compound !== undefined || clip.adjustment !== undefined || clip.multicam !== undefined) {
    throw new EditorValidationError("INVALID_TRACKING", "motion tracks attach to leaf clips only", {
      clipId: clip.id,
    });
  }
}

/** Create an empty manual track. */
export function createMotionTrack(name?: string): MotionTrack {
  const label = (name ?? "Track 1").trim() || "Track 1";
  return { id: generateId("track-pt"), name: label, samples: [], source: "manual" };
}

/** Insert (or replace at the same tick) one sample. Returns a new track. */
export function addTrackSample(track: MotionTrack, time: MediaTicks, x: number, y: number): MotionTrack {
  const t = Math.round(time);
  if (!Number.isInteger(t) || t < 0) {
    throw new EditorValidationError("INVALID_TRACKING", "track sample time must be an integer >= 0", {
      clipId: track.id,
    });
  }
  assertSampleShape({ time: t, x, y }, track.id);
  const samples = track.samples.filter((s) => s.time !== t);
  samples.push({ time: t, x, y });
  samples.sort((a, b) => a.time - b.time);
  if (samples.length > MAX_TRACK_SAMPLES) {
    throw new EditorValidationError("INVALID_TRACKING", `motion track holds at most ${MAX_TRACK_SAMPLES} samples`, {
      clipId: track.id,
    });
  }
  return { ...track, samples };
}

/** Remove the sample at a tick (no-op when absent). Returns a new track. */
export function removeTrackSample(track: MotionTrack, time: MediaTicks): MotionTrack {
  const t = Math.round(time);
  const samples = track.samples.filter((s) => s.time !== t);
  if (samples.length === track.samples.length) return track;
  return { ...track, samples };
}

/** Linear resample at a fixed step (keeps endpoints). Returns a new track. */
export function resampleTrack(track: MotionTrack, stepTicks: number): MotionTrack {
  const step = Math.round(stepTicks);
  if (!Number.isInteger(step) || step <= 0) {
    throw new EditorValidationError("INVALID_TRACKING", "resample step must be an integer > 0", {
      clipId: track.id,
    });
  }
  if (track.samples.length === 0) return track;
  const first = track.samples[0] as TrackSample;
  const last = track.samples[track.samples.length - 1] as TrackSample;
  const samples: TrackSample[] = [];
  for (let t = first.time; t < last.time; t += step) {
    const p = evaluateTrackAt(track, t);
    samples.push({ time: t, x: p.x, y: p.y });
  }
  samples.push({ ...last });
  return { ...track, samples };
}

/** Moving-average denoise over ±`radius` neighbors. Returns a new track. */
export function smoothTrack(track: MotionTrack, radius = 1): MotionTrack {
  const r = Math.max(0, Math.floor(radius));
  if (r === 0 || track.samples.length < 2) return track;
  const samples = track.samples.map((s, i) => {
    let sx = 0;
    let sy = 0;
    let n = 0;
    for (let j = Math.max(0, i - r); j <= Math.min(track.samples.length - 1, i + r); j++) {
      const q = track.samples[j] as TrackSample;
      sx += q.x;
      sy += q.y;
      n += 1;
    }
    return { time: s.time, x: sx / n, y: sy / n };
  });
  return { ...track, samples };
}

/** Evaluate the track at a clip-relative time (linear interp, ends hold). */
export function evaluateTrackAt(track: MotionTrack, time: number): { x: number; y: number } {
  const samples = track.samples;
  if (samples.length === 0) return { x: 0, y: 0 };
  const first = samples[0] as TrackSample;
  const last = samples[samples.length - 1] as TrackSample;
  if (time <= first.time) return { x: first.x, y: first.y };
  if (time >= last.time) return { x: last.x, y: last.y };
  for (let i = 1; i < samples.length; i++) {
    const prev = samples[i - 1] as TrackSample;
    const cur = samples[i] as TrackSample;
    if (time <= cur.time) {
      const span = cur.time - prev.time;
      const f = span > 0 ? (time - prev.time) / span : 0;
      return { x: prev.x + (cur.x - prev.x) * f, y: prev.y + (cur.y - prev.y) * f };
    }
  }
  return { x: last.x, y: last.y };
}

/**
 * Detector hook: a programmatic analyzer fills samples between two ticks.
 * The detector is injected (no pixels in the core) — production wires a
 * worker/CV pass, tests inject a stub. Returns a new track (`source` flips
 * to `detector`; existing manual samples outside the window are kept).
 */
export type TrackDetector = (args: {
  fromTime: MediaTicks;
  toTime: MediaTicks;
  seedX: number;
  seedY: number;
}) => TrackSample[];

export function analyzeTrack(
  track: MotionTrack,
  detector: TrackDetector,
  window: { fromTime: MediaTicks; toTime: MediaTicks; seedX: number; seedY: number },
): MotionTrack {
  const from = Math.round(window.fromTime);
  const to = Math.round(window.toTime);
  if (!Number.isInteger(from) || !Number.isInteger(to) || from < 0 || to <= from) {
    throw new EditorValidationError("INVALID_TRACKING", "analyze window must be 0 <= from < to", {
      clipId: track.id,
    });
  }
  const produced = detector({ fromTime: from, toTime: to, seedX: window.seedX, seedY: window.seedY });
  if (!Array.isArray(produced)) {
    throw new EditorValidationError("INVALID_TRACKING", "detector must return a sample array", {
      clipId: track.id,
    });
  }
  const kept = track.samples.filter((s) => s.time < from || s.time > to);
  const samples = [...kept, ...produced.map((s) => ({ time: Math.round(s.time), x: s.x, y: s.y }))];
  samples.sort((a, b) => a.time - b.time);
  // Ded fraud: same-tick duplicates collapse (detector wins in-window).
  const deduped: TrackSample[] = [];
  for (const s of samples) {
    const prev = deduped[deduped.length - 1];
    if (prev && prev.time === s.time) deduped[deduped.length - 1] = s;
    else deduped.push(s);
  }
  if (deduped.length > MAX_TRACK_SAMPLES) {
    throw new EditorValidationError("INVALID_TRACKING", `motion track holds at most ${MAX_TRACK_SAMPLES} samples`, {
      clipId: track.id,
    });
  }
  return { ...track, samples: deduped, source: "detector" };
}

/**
 * Point tracking → keyframes (Mission 25 feature 7): convert samples to
 * linear x/y keyframes (1:1 tracker pixels → motion px, documented). Times
 * stay clip-relative so the baked animation rides moves/trims.
 */
export function trackingToKeyframes(track: MotionTrack): { x: Keyframe[]; y: Keyframe[] } {
  const x: Keyframe[] = track.samples.map((s) => ({
    id: generateId("key"),
    time: s.time,
    value: s.x,
    easing: "linear" as const,
  }));
  const y: Keyframe[] = track.samples.map((s) => ({
    id: generateId("key"),
    time: s.time,
    value: s.y,
    easing: "linear" as const,
  }));
  return { x, y };
}

/**
 * Bake a clip's track into its x/y keyframes (replacing x/y, keeping every
 * other prop). Returns the keyframes patch for a single `updateClip` commit.
 */
export function bakeTrackingIntoKeyframes(
  clip: Pick<Clip, "id" | "tracking" | "keyframes">,
): NonNullable<Clip["keyframes"]> {
  if (!clip.tracking) {
    throw new EditorValidationError("INVALID_TRACKING", "clip has no motion track to bake", {
      clipId: clip.id,
    });
  }
  if (clip.tracking.samples.length === 0) {
    throw new EditorValidationError("INVALID_TRACKING", "motion track has no samples to bake", {
      clipId: clip.id,
    });
  }
  const { x, y } = trackingToKeyframes(clip.tracking);
  const next: NonNullable<Clip["keyframes"]> = { ...(clip.keyframes ?? {}) };
  (next as Record<AnimatableProp, Keyframe[] | undefined>).x = x;
  (next as Record<AnimatableProp, Keyframe[] | undefined>).y = y;
  return next;
}

/** Leading-trim helper: drop samples before `delta`, shift the rest. */
export function shiftTrackSamples(samples: TrackSample[], startDelta: number): TrackSample[] {
  const delta = Math.round(startDelta);
  if (delta <= 0) return samples;
  return samples
    .filter((s) => s.time >= delta)
    .map((s) => ({ ...s, time: s.time - delta }));
}

/** Trailing-trim helper: drop samples past the new duration. */
export function pruneTrackSamples(samples: TrackSample[], newDuration: number): TrackSample[] {
  const end = Math.round(newDuration);
  return samples.filter((s) => s.time <= end);
}

/** Split helper: partition + rebase the right side into its own frame. */
export function splitTrackSamplesAt(
  samples: TrackSample[],
  atDelta: number,
): { left: TrackSample[]; right: TrackSample[] } {
  const at = Math.round(atDelta);
  return {
    left: samples.filter((s) => s.time <= at),
    right: samples.filter((s) => s.time >= at).map((s) => ({ ...s, time: s.time - at })),
  };
}
