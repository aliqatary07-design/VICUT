/**
 * Mission 25 — adjustment layers (dependency order: third, same schema
 * generation as compounds).
 *
 * An adjustment layer is a video-lane clip that grades every video layer
 * below it. v1 semantics (deliberate, documented):
 * - exclusive container like compounds: an adjustment clip carries ONLY its
 *   effect stack (+strength) — no assetId/keyframes/transform/timeMap/
 *   audioFx/text/fades, and no compound/multicam/tracking. Rejected loudly.
 * - video lanes only (overlay or main); audio lanes rejected.
 * - application is downward: an adjustment at trackOrder N grades layers
 *   with order < N active at the same ticks. Same-order and above are
 *   unaffected. Multiple adjustments compose bottom → top.
 * - `strength` (0..1, default 1) interpolates each effect amount toward its
 *   `EFFECT_DEFAULTS` identity, so 0 = bypass without touching the stack.
 * - adjustments never affect audio (video grade only).
 *
 * Pure + zero-dep. Two evaluation entries (project-level for the preview
 * compositor, plan-level for the renderer) share the merge math so preview
 * and export agree exactly.
 */
import { assertValidEffectEntry, EFFECT_DEFAULTS } from "./effects.ts";
import { EditorValidationError, generateId } from "./types.ts";
import type { Clip, Effect, MediaTicks, Project, Track } from "./types.ts";

export interface AdjustmentPayload {
  /** Non-empty grade stack (1..8 entries, validated). */
  effects: Effect[];
  /** Grade strength 0..1 (absent = 1). */
  strength?: number;
}

const MAX_ADJUSTMENT_EFFECTS = 8;

export function isAdjustmentClip(clip: Pick<Clip, "adjustment">): boolean {
  return clip.adjustment !== undefined;
}

export function assertValidAdjustment(clip: Clip): void {
  const payload = clip.adjustment;
  if (payload === undefined) return;
  if (!payload || typeof payload !== "object" || Array.isArray(payload)) {
    throw new EditorValidationError("INVALID_ADJUSTMENT", "adjustment payload must be an object", {
      clipId: clip.id,
    });
  }
  if (!Array.isArray(payload.effects) || payload.effects.length === 0) {
    throw new EditorValidationError("INVALID_ADJUSTMENT", "adjustment needs at least one effect", {
      clipId: clip.id,
    });
  }
  if (payload.effects.length > MAX_ADJUSTMENT_EFFECTS) {
    throw new EditorValidationError(
      "INVALID_ADJUSTMENT",
      `adjustment holds at most ${MAX_ADJUSTMENT_EFFECTS} effects`,
      { clipId: clip.id },
    );
  }
  const seen = new Set<string>();
  for (const effect of payload.effects) {
    try {
      assertValidEffectEntry(effect);
    } catch (error) {
      if (error instanceof EditorValidationError) {
        throw new EditorValidationError(error.code, `adjustment effect invalid: ${error.message}`, {
          clipId: clip.id,
        });
      }
      throw error;
    }
    if (seen.has(effect.id)) {
      throw new EditorValidationError("INVALID_ADJUSTMENT", `duplicate adjustment effect id: ${effect.id}`, {
        clipId: clip.id,
      });
    }
    seen.add(effect.id);
  }
  if (payload.strength !== undefined) {
    if (!Number.isFinite(payload.strength) || payload.strength < 0 || payload.strength > 1) {
      throw new EditorValidationError("INVALID_ADJUSTMENT", "adjustment strength must be 0..1", {
        clipId: clip.id,
      });
    }
  }
  if (clip.compound !== undefined) {
    throw new EditorValidationError("INVALID_ADJUSTMENT", "a clip cannot be both compound and an adjustment layer", {
      clipId: clip.id,
    });
  }
  if (clip.multicam !== undefined) {
    throw new EditorValidationError("INVALID_ADJUSTMENT", "a clip cannot be both multicam and an adjustment layer", {
      clipId: clip.id,
    });
  }
  if (clip.tracking !== undefined) {
    throw new EditorValidationError("INVALID_ADJUSTMENT", "motion tracks attach to leaf clips, not adjustment layers", {
      clipId: clip.id,
    });
  }
  const ignored = (
    [
      ["assetId", clip.assetId],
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
      "INVALID_ADJUSTMENT",
      `adjustment layers carry only an effect stack (${ignored.map(([k]) => k).join(", ")} not allowed)`,
      { clipId: clip.id },
    );
  }
  // Adjustment clips share the lane with picture but must not carry picture
  // effects of their own (the stack IS the payload).
  if (clip.effects !== undefined) {
    throw new EditorValidationError("INVALID_ADJUSTMENT", "adjustment layers use the adjustment stack, not clip effects", {
      clipId: clip.id,
    });
  }
}

/** Scale one effect amount toward its identity by strength (0 = bypass). */
export function scaleEffectByStrength(effect: Effect, strength: number): Effect {
  if (!(strength < 1)) return effect;
  const identity = EFFECT_DEFAULTS[effect.type];
  const amount = identity + (effect.amount - identity) * Math.max(0, Math.min(1, strength));
  return { ...effect, amount };
}

/** Effective stack of one adjustment payload (strength applied). */
export function adjustmentEffectiveEffects(payload: AdjustmentPayload): Effect[] {
  const strength = payload.strength ?? 1;
  return payload.effects.map((e) => scaleEffectByStrength(e, strength));
}

export interface AdjustmentScope {
  clipId: string;
  trackId: string;
  trackOrder: number;
  startTicks: MediaTicks;
  endTicks: MediaTicks;
  effects: Effect[];
}

/**
 * Project-level collection: every adjustment on a video lane covering `at`
 * with trackOrder strictly above `belowOrder`, sorted bottom → top.
 * Compounds expand first (an adjustment above a nest grades its children).
 */
export function collectAdjustmentsForLayer(
  project: Project,
  trackOrderOf: (trackId: string) => number,
  belowOrder: number,
  at: MediaTicks,
  videoSolo = false,
): AdjustmentScope[] {
  const out: AdjustmentScope[] = [];
  const lanes: Track[] = [project.tracks.main, ...project.tracks.overlay];
  for (const track of lanes) {
    const order = trackOrderOf(track.id);
    if (!(order > belowOrder)) continue;
    if (track.muted) continue;
    if (track.visible === false) continue;
    if (videoSolo && track.solo !== true) continue;
    for (const clip of track.clips) {
      if (clip.adjustment === undefined) continue;
      if (at < clip.start || at >= clip.start + clip.duration) continue;
      out.push({
        clipId: clip.id,
        trackId: track.id,
        trackOrder: order,
        startTicks: clip.start,
        endTicks: clip.start + clip.duration,
        effects: adjustmentEffectiveEffects(clip.adjustment),
      });
    }
  }
  out.sort((a, b) => a.trackOrder - b.trackOrder || (a.clipId < b.clipId ? -1 : a.clipId > b.clipId ? 1 : 0));
  return out;
}

/**
 * Merge a layer's own effects with the adjustments above it (own first,
 * then bottom → top). Shared by preview + export so the grade agrees.
 */
export function mergeAdjustmentEffects(own: Effect[] | undefined, scopes: AdjustmentScope[]): Effect[] {
  const merged: Effect[] = [...(own ?? [])];
  for (const scope of scopes) {
    for (const effect of scope.effects) merged.push(effect);
  }
  return merged;
}

/**
 * Plan-level collection for the renderer: adjustments from
 * `plan.adjustments` covering `at` with trackOrder strictly above
 * `belowOrder`, sorted bottom → top. Lane visibility mirrors
 * `isSegmentLaneVisible` exactly (muted/hidden/solo), so preview and
 * export agree on which grades apply.
 */
export function collectPlanAdjustments(
  adjustments: ReadonlyArray<{
    clipId: string;
    trackId: string;
    trackOrder: number;
    startTicks: MediaTicks;
    endTicks: MediaTicks;
    effects: Effect[];
  }>,
  tracks: ReadonlyArray<{
    id: string;
    kind: string;
    muted: boolean;
    visible: boolean;
    solo: boolean;
  }>,
  belowOrder: number,
  at: MediaTicks,
): AdjustmentScope[] {
  const byId = new Map(tracks.map((t) => [t.id, t] as const));
  const videoSolo = tracks.some((t) => t.kind !== "audio" && t.solo);
  const out: AdjustmentScope[] = [];
  for (const a of adjustments) {
    if (!(a.trackOrder > belowOrder)) continue;
    if (at < a.startTicks || at >= a.endTicks) continue;
    const lane = byId.get(a.trackId);
    if (!lane || lane.muted || !lane.visible) continue;
    if (videoSolo && !lane.solo) continue;
    out.push({
      clipId: a.clipId,
      trackId: a.trackId,
      trackOrder: a.trackOrder,
      startTicks: a.startTicks,
      endTicks: a.endTicks,
      effects: a.effects.map((e) => ({ ...e })),
    });
  }
  out.sort((x, b) => x.trackOrder - b.trackOrder || (x.clipId < b.clipId ? -1 : x.clipId > b.clipId ? 1 : 0));
  return out;
}

/** Build an empty adjustment clip (validated; caller adds it to a lane). */
export function createAdjustmentClip(input: {
  id?: string;
  trackId: string;
  name?: string;
  start: number;
  duration: number;
  effects: Effect[];
  strength?: number;
}): Clip {
  const clip: Clip = {
    id: input.id ?? generateId("clip"),
    trackId: input.trackId,
    name: (input.name ?? "Adjustment").trim() || "Adjustment",
    start: input.start,
    duration: input.duration,
    sourceIn: 0,
    speed: 1,
    volume: 1,
    adjustment: {
      effects: input.effects.map((e) => ({ ...e })),
      ...(input.strength !== undefined ? { strength: input.strength } : {}),
    },
  };
  assertValidAdjustment(clip);
  if (!Number.isInteger(clip.start) || clip.start < 0) {
    throw new EditorValidationError("NEGATIVE_START", "adjustment start must be >= 0", { clipId: clip.id });
  }
  if (!Number.isInteger(clip.duration) || clip.duration <= 0) {
    throw new EditorValidationError("NON_POSITIVE_DURATION", "adjustment duration must be > 0", {
      clipId: clip.id,
    });
  }
  return clip;
}
