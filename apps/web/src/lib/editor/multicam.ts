/**
 * Mission 25 — multicam-lite (dependency order: eighth/last).
 *
 * A multicam clip holds 2..16 angle sources with exactly one active angle.
 * Cutting is switching the active angle — timing, effects, and keyframes
 * stay on the parent, so angle cuts never disturb the grade or animation.
 * v1 scope (deliberate, documented):
 * - angles are media references (`assetId` + per-angle `sourceIn`), not
 *   nested timelines: no per-angle effects/keys/trims (grade the parent).
 * - video lanes only; exclusive with compound/adjustment/tracking.
 * - the parent carries NO `assetId` of its own (angles are the media) but
 *   keeps every other leaf field (effects, keyframes, transform, fades…).
 * - render resolves the ACTIVE angle everywhere (export, preview, audio):
 *   `resolveMulticamSource` is the single resolution point, so cutting
 *   angles can never desync picture from sound.
 *
 * Pure + zero-dep.
 */
import { EditorValidationError, generateId } from "./types.ts";
import type { Clip, MediaTicks } from "./types.ts";

export interface MulticamAngle {
  id: string;
  name: string;
  /** Media for this angle (absent = gap/black for the angle). */
  assetId?: string;
  /** Source offset for this angle in ticks (>= 0). */
  sourceIn: MediaTicks;
}

export interface MulticamPayload {
  angles: MulticamAngle[];
  activeAngleId: string;
}

const MIN_ANGLES = 2;
const MAX_ANGLES = 16;

export function isMulticamClip(clip: Pick<Clip, "multicam">): boolean {
  return clip.multicam !== undefined;
}

export function assertValidMulticam(clip: Clip): void {
  const payload = clip.multicam;
  if (payload === undefined) return;
  if (!payload || typeof payload !== "object" || Array.isArray(payload)) {
    throw new EditorValidationError("INVALID_MULTICAM", "multicam payload must be an object", {
      clipId: clip.id,
    });
  }
  if (!Array.isArray(payload.angles)) {
    throw new EditorValidationError("INVALID_MULTICAM", "multicam needs an angles array", {
      clipId: clip.id,
    });
  }
  if (payload.angles.length < MIN_ANGLES) {
    throw new EditorValidationError("INVALID_MULTICAM", `multicam needs at least ${MIN_ANGLES} angles`, {
      clipId: clip.id,
    });
  }
  if (payload.angles.length > MAX_ANGLES) {
    throw new EditorValidationError("INVALID_MULTICAM", `multicam holds at most ${MAX_ANGLES} angles`, {
      clipId: clip.id,
    });
  }
  const seen = new Set<string>();
  for (const angle of payload.angles) {
    if (!angle || typeof angle !== "object") {
      throw new EditorValidationError("INVALID_MULTICAM", "multicam angles must be objects", {
        clipId: clip.id,
      });
    }
    if (typeof angle.id !== "string" || !angle.id.trim()) {
      throw new EditorValidationError("INVALID_MULTICAM", "multicam angle id must be non-empty", {
        clipId: clip.id,
      });
    }
    if (seen.has(angle.id)) {
      throw new EditorValidationError("INVALID_MULTICAM", `duplicate multicam angle id: ${angle.id}`, {
        clipId: clip.id,
      });
    }
    seen.add(angle.id);
    if (typeof angle.name !== "string" || !angle.name.trim()) {
      throw new EditorValidationError("INVALID_MULTICAM", "multicam angle name must not be empty", {
        clipId: angle.id,
      });
    }
    if (angle.assetId !== undefined && (typeof angle.assetId !== "string" || !angle.assetId.trim())) {
      throw new EditorValidationError("INVALID_MULTICAM", "multicam angle assetId must be a non-empty string", {
        clipId: angle.id,
      });
    }
    if (!Number.isInteger(angle.sourceIn) || angle.sourceIn < 0) {
      throw new EditorValidationError("INVALID_MULTICAM", "multicam angle sourceIn must be an integer >= 0", {
        clipId: angle.id,
      });
    }
  }
  if (typeof payload.activeAngleId !== "string" || !seen.has(payload.activeAngleId)) {
    throw new EditorValidationError("INVALID_MULTICAM", "multicam active angle must reference an existing angle", {
      clipId: clip.id,
    });
  }
  if (clip.compound !== undefined) {
    throw new EditorValidationError("INVALID_MULTICAM", "a clip cannot be both compound and multicam", {
      clipId: clip.id,
    });
  }
  if (clip.adjustment !== undefined) {
    throw new EditorValidationError("INVALID_MULTICAM", "a clip cannot be both multicam and an adjustment layer", {
      clipId: clip.id,
    });
  }
  if (clip.tracking !== undefined) {
    throw new EditorValidationError("INVALID_MULTICAM", "motion tracks attach to single-source clips, not multicam", {
      clipId: clip.id,
    });
  }
  // The angles are the media: a parent-level assetId would be ambiguous.
  if (clip.assetId !== undefined) {
    throw new EditorValidationError("INVALID_MULTICAM", "multicam clips carry media on their angles, not assetId", {
      clipId: clip.id,
    });
  }
}

export interface ResolvedMulticamSource {
  angleId: string;
  angleName: string;
  assetId?: string;
  sourceIn: MediaTicks;
}

/**
 * Single resolution point for picture, audio, and export. Unknown clips
 * (no multicam) fall back to the clip's own media fields.
 */
export function resolveMulticamSource(clip: Pick<Clip, "assetId" | "sourceIn" | "multicam">): ResolvedMulticamSource {
  const payload = clip.multicam;
  if (payload === undefined) {
    return { angleId: "", angleName: "", assetId: clip.assetId, sourceIn: clip.sourceIn };
  }
  const active =
    payload.angles.find((a) => a.id === payload.activeAngleId) ?? payload.angles[0];
  if (!active) {
    return { angleId: payload.activeAngleId, angleName: "", assetId: undefined, sourceIn: 0 };
  }
  return {
    angleId: active.id,
    angleName: active.name,
    ...(active.assetId !== undefined ? { assetId: active.assetId } : {}),
    sourceIn: active.sourceIn,
  };
}

/** Build a multicam payload (validated; caller attaches it to a clip). */
export function createMulticamPayload(
  angles: Array<{ id?: string; name: string; assetId?: string; sourceIn?: number }>,
  activeAngleId?: string,
): MulticamPayload {
  const built: MulticamAngle[] = angles.map((a) => ({
    id: a.id ?? generateId("angle"),
    name: a.name,
    ...(a.assetId !== undefined ? { assetId: a.assetId } : {}),
    sourceIn: a.sourceIn ?? 0,
  }));
  const payload: MulticamPayload = {
    angles: built,
    activeAngleId: activeAngleId ?? built[0]?.id ?? "",
  };
  // Shape-check without a clip context (ids/names/ranges only).
  assertValidMulticam({
    id: "multicam-draft",
    trackId: "draft",
    name: "draft",
    start: 0,
    duration: 1,
    sourceIn: 0,
    speed: 1,
    volume: 1,
    multicam: payload,
  });
  return payload;
}

/** Switch the active angle (returns a new payload; unknown angles throw). */
export function switchMulticamAngle(payload: MulticamPayload, angleId: string): MulticamPayload {
  if (!payload.angles.some((a) => a.id === angleId)) {
    throw new EditorValidationError("INVALID_MULTICAM", `unknown multicam angle: ${angleId}`, {
      clipId: angleId,
    });
  }
  if (payload.activeAngleId === angleId) return payload;
  return { ...payload, activeAngleId: angleId };
}

/** Append an angle (returns a new payload). */
export function addMulticamAngle(
  payload: MulticamPayload,
  angle: { id?: string; name: string; assetId?: string; sourceIn?: number },
): MulticamPayload {
  const next: MulticamPayload = {
    ...payload,
    angles: [
      ...payload.angles,
      {
        id: angle.id ?? generateId("angle"),
        name: angle.name,
        ...(angle.assetId !== undefined ? { assetId: angle.assetId } : {}),
        sourceIn: angle.sourceIn ?? 0,
      },
    ],
  };
  assertValidMulticam({
    id: "multicam-draft",
    trackId: "draft",
    name: "draft",
    start: 0,
    duration: 1,
    sourceIn: 0,
    speed: 1,
    volume: 1,
    multicam: next,
  });
  return next;
}

/** Remove an angle (never the last two, never the active one implicitly). */
export function removeMulticamAngle(payload: MulticamPayload, angleId: string): MulticamPayload {
  if (!payload.angles.some((a) => a.id === angleId)) {
    throw new EditorValidationError("INVALID_MULTICAM", `unknown multicam angle: ${angleId}`, {
      clipId: angleId,
    });
  }
  if (payload.angles.length <= MIN_ANGLES) {
    throw new EditorValidationError("INVALID_MULTICAM", `multicam needs at least ${MIN_ANGLES} angles`, {
      clipId: angleId,
    });
  }
  const angles = payload.angles.filter((a) => a.id !== angleId);
  const activeAngleId =
    payload.activeAngleId === angleId ? (angles[0] as MulticamAngle).id : payload.activeAngleId;
  return { angles, activeAngleId };
}
