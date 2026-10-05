// VICUT API — Project validation mirroring vicut-core validation logic

import type {
  Project,
  Clip,
  Track,
  SceneTracks,
  TrackKind,
  FrameRate,
  NormalizedFrameRate,
  MediaTime,
  Keyframe,
  Effect,
  CaptionCue,
  Marker,
  ClipTransition,
  Background,
  CaptionStyle,
  ClipTransform,
  ClipTimeMap,
  CompoundContent,
  AdjustmentContent,
  MotionTrack,
  MulticamContent,
  EffectMask,
  EffectParams,
  CurveData,
  CurvePoint,
  WheelsData,
  LutData,
  TextStyle,
  ValidationError,
  ValidationErrorCode,
  ValidationResult,
} from "./types";
import { normalizeFrameRate } from "./types";

const TICKS_PER_SECOND = 120_000;

export function validateProject(project: Project): ValidationResult {
  const errors: ValidationError[] = [];

  // Normalize frame rate
  const fps = normalizeFrameRate(project.fps);

  // Project-level validation
  if (!project.id || !project.id.trim()) {
    errors.push({ code: "INVALID_PROJECT_ID", message: "project id must be a non-empty string" });
  }
  if (!project.name || !project.name.trim()) {
    errors.push({ code: "EMPTY_NAME", message: "project name must not be empty" });
  }
  if (project.width <= 0 || project.height <= 0 || project.width > 16384 || project.height > 16384) {
    errors.push({ code: "INVALID_CANVAS_SIZE", message: "canvas width/height must be integers 1..16384" });
  }
  if (!validFps(fps)) {
    errors.push({ code: "INVALID_FPS", message: "fps must have positive numerator/denominator" });
  }

  // Track validation
  const trackIds = new Set<string>();
  const allTracks: Array<{ track: Track; kind: TrackKind }> = [];

  for (const t of project.tracks.overlay) allTracks.push({ track: t, kind: "overlay" });
  allTracks.push({ track: project.tracks.main, kind: "main" });
  for (const t of project.tracks.audio) allTracks.push({ track: t, kind: "audio" });

  for (const { track, kind } of allTracks) {
    if (!track.id.trim()) {
      errors.push({ code: "INVALID_TRACK", message: "track id must not be empty" });
    } else if (trackIds.has(track.id)) {
      errors.push({ code: "DUPLICATE_ID", message: `duplicate track id: ${track.id}` });
    } else {
      trackIds.add(track.id);
    }
    if (track.kind !== kind) {
      errors.push({ code: "INVALID_TRACK", message: `track kind mismatch: expected ${kind}, got ${track.kind}` });
    }
    if (!track.name.trim()) {
      errors.push({ code: "EMPTY_TRACK_NAME", message: `track ${track.id} name must not be empty` });
    }
  }

  // Clip validation
  const clipIds = new Set<string>();
  for (const { track } of allTracks) {
    for (const clip of track.clips) {
      if (clip.trackId !== track.id) {
        errors.push({ code: "INVALID_TRACK", message: `clip ${clip.id} trackId mismatch` });
      }
      if (!clip.id.trim()) {
        errors.push({ code: "INVALID_CLIP_NAME", message: "clip id must not be empty" });
      } else if (clipIds.has(clip.id)) {
        errors.push({ code: "DUPLICATE_ID", message: `duplicate clip id: ${clip.id}` });
      } else {
        clipIds.add(clip.id);
      }

      const clipErrors = validateClipFields(clip);
      errors.push(...clipErrors);
    }

    // Overlap check
    const sorted = [...track.clips].sort((a, b) => a.start - b.start);
    for (let i = 1; i < sorted.length; i++) {
      const prev = sorted[i - 1];
      const cur = sorted[i];
      if (cur.start < prev.start + prev.duration) {
        errors.push({
          code: "OVERLAPS_EXISTING_CLIP",
          message: `clip ${cur.id} overlaps ${prev.id}`,
          details: { existingId: prev.id },
        });
      }
    }
  }

  // Captions
  const cueIds = new Set<string>();
  for (const cue of project.captions) {
    if (!cue.id.trim()) {
      errors.push({ code: "INVALID_CAPTION", message: "caption id must not be empty" });
    } else if (cueIds.has(cue.id)) {
      errors.push({ code: "DUPLICATE_ID", message: `duplicate caption id: ${cue.id}` });
    } else {
      cueIds.add(cue.id);
    }
    if (cue.start < 0 || cue.end <= cue.start) {
      errors.push({ code: "INVALID_CAPTION", message: `caption ${cue.id} has invalid time range` });
    }
    if (!cue.text.trim() || cue.text.length > 500) {
      errors.push({ code: "INVALID_CAPTION", message: `caption ${cue.id} text must be 1..500 chars` });
    }
  }

  // Caption style
  if (project.captionStyle && !validateCaptionStyle(project.captionStyle)) {
    errors.push({ code: "INVALID_CAPTION", message: "invalid caption style" });
  }

  // Background
  if (project.background && !validateBackground(project.background)) {
    errors.push({ code: "INVALID_BACKGROUND", message: "invalid background" });
  }

  // Markers
  const markerIds = new Set<string>();
  for (const marker of project.markers) {
    if (!marker.id.trim()) {
      errors.push({ code: "INVALID_MARKER", message: "marker id must not be empty" });
    } else if (markerIds.has(marker.id)) {
      errors.push({ code: "DUPLICATE_ID", message: `duplicate marker id: ${marker.id}` });
    } else {
      markerIds.add(marker.id);
    }
    if (marker.time < 0) {
      errors.push({ code: "INVALID_MARKER", message: `marker ${marker.id} time must be >= 0` });
    }
    if (!marker.name.trim() || marker.name.length > 120) {
      errors.push({ code: "INVALID_MARKER", message: `marker ${marker.id} name must be 1..120 chars` });
    }
  }

  // Transitions
  const transitionIds = new Set<string>();
  for (const t of project.transitions) {
    if (!t.id.trim()) {
      errors.push({ code: "INVALID_TRANSITION", message: "transition id must not be empty" });
    } else if (transitionIds.has(t.id)) {
      errors.push({ code: "DUPLICATE_ID", message: `duplicate transition id: ${t.id}` });
    } else {
      transitionIds.add(t.id);
    }
    if (!trackIds.has(t.trackId)) {
      errors.push({ code: "INVALID_TRANSITION", message: `transition ${t.id} references unknown track ${t.trackId}` });
    }
    if (t.at < 0 || t.duration <= 0) {
      errors.push({ code: "INVALID_TRANSITION", message: `transition ${t.id} has invalid timing` });
    }
  }

  return { valid: errors.length === 0, errors };
}

function validFps(fps: FrameRate | NormalizedFrameRate): boolean {
  if (fps.numerator <= 0 || fps.denominator <= 0) return false;
  const tpf = (TICKS_PER_SECOND * fps.denominator) / fps.numerator;
  return tpf > 0;
}

function validateClipFields(clip: Clip): ValidationError[] {
  const errors: ValidationError[] = [];

  if (clip.name.trim() === "") {
    errors.push({ code: "INVALID_CLIP_NAME", message: `clip ${clip.id} name must not be empty` });
  }
  if (clip.duration <= 0) {
    errors.push({ code: "NON_POSITIVE_DURATION", message: `clip ${clip.id} duration must be > 0` });
  }
  if (clip.start < 0) {
    errors.push({ code: "NEGATIVE_START", message: `clip ${clip.id} start must be >= 0` });
  }
  if (clip.sourceIn < 0) {
    errors.push({ code: "INVALID_SOURCE_IN", message: `clip ${clip.id} sourceIn must be >= 0` });
  }
  if (!Number.isFinite(clip.speed) || clip.speed <= 0 || clip.speed > 100) {
    errors.push({ code: "INVALID_SPEED", message: `clip ${clip.id} speed must be > 0 and <= 100` });
  }
  if (!Number.isFinite(clip.volume) || clip.volume < 0 || clip.volume > 2) {
    errors.push({ code: "INVALID_VOLUME", message: `clip ${clip.id} volume must be 0..2` });
  }
  if (clip.fadeIn < 0 || clip.fadeOut < 0) {
    errors.push({ code: "INVALID_FADE", message: `clip ${clip.id} fade must be >= 0` });
  }
  if (clip.assetId !== undefined && clip.assetId.trim() === "") {
    errors.push({ code: "INVALID_ASSET_REF", message: `clip ${clip.id} assetId must not be empty` });
  }

  // Keyframes
  const kfPropSeen = new Set<string>();
  for (const [prop, keys] of Object.entries(clip.keyframes)) {
    const propSeen = new Set<string>();
    for (const kf of keys) {
      if (!kf.id.trim()) {
        errors.push({ code: "INVALID_KEYFRAME", message: `clip ${clip.id} keyframe id empty` });
      } else if (propSeen.has(kf.id)) {
        errors.push({ code: "INVALID_KEYFRAME", message: `clip ${clip.id} duplicate keyframe id: ${kf.id}` });
      }
      propSeen.add(kf.id);
      if (kf.time < 0 || kf.time > clip.duration) {
        errors.push({ code: "INVALID_KEYFRAME", message: `clip ${clip.id} keyframe time out of range` });
      }
      const [min, max] = animPropRange(prop as any);
      if (!Number.isFinite(kf.value) || kf.value < min || kf.value > max) {
        errors.push({ code: "INVALID_KEYFRAME", message: `clip ${clip.id} keyframe value out of range for ${prop}` });
      }
      if (!validateEasing(kf.easing)) {
        errors.push({ code: "INVALID_KEYFRAME", message: `clip ${clip.id} invalid easing` });
      }
    }
  }

  // Effects
  const effectIds = new Set<string>();
  for (const effect of clip.effects) {
    if (!effect.id.trim()) {
      errors.push({ code: "INVALID_EFFECT", message: `clip ${clip.id} effect id empty` });
    } else if (effectIds.has(effect.id)) {
      errors.push({ code: "DUPLICATE_ID", message: `clip ${clip.id} duplicate effect id: ${effect.id}` });
    }
    effectIds.add(effect.id);
    if (!validateEffect(effect)) {
      errors.push({ code: "INVALID_EFFECT", message: `clip ${clip.id} effect ${effect.id} invalid` });
    }
  }

  // Transform
  if (clip.transform && !validateTransform(clip.transform)) {
    errors.push({ code: "INVALID_TRANSFORM", message: `clip ${clip.id} invalid transform` });
  }

  // Time map
  if (clip.timeMap && !validateTimeMap(clip.timeMap, clip.duration)) {
    errors.push({ code: "INVALID_TIME_MAP", message: `clip ${clip.id} invalid time map` });
  }

  // Text
  if (clip.text && !validateTextStyle(clip.text)) {
    errors.push({ code: "INVALID_TEXT", message: `clip ${clip.id} invalid text style` });
  }

  // Advanced kinds (mutually exclusive)
  const advancedCount = [
    !!clip.compound,
    !!clip.adjustment,
    !!clip.tracking,
    !!clip.multicam,
  ].filter(Boolean).length;

  if (advancedCount > 1) {
    errors.push({ code: "INVALID_COMPOUND", message: `clip ${clip.id} advanced kinds are exclusive` });
  }

  if (clip.compound) {
    const compoundErrors = validateCompound(clip.compound, clip);
    errors.push(...compoundErrors);
  }
  if (clip.adjustment) {
    const adjErrors = validateAdjustment(clip.adjustment);
    errors.push(...adjErrors);
    if (clip.assetId || clip.effects.length > 0 || clip.text) {
      errors.push({ code: "INVALID_ADJUSTMENT", message: `adjustment layers carry only an effect stack` });
    }
  }
  if (clip.tracking) {
    const trackErrors = validateTracking(clip.tracking, clip.duration);
    errors.push(...trackErrors);
  }
  if (clip.multicam) {
    const mcErrors = validateMulticam(clip.multicam);
    errors.push(...mcErrors);
    if (clip.assetId) {
      errors.push({ code: "INVALID_MULTICAM", message: `multicam clips carry media on their angles` });
    }
  }

  return errors;
}

function animPropRange(prop: string): [number, number] {
  switch (prop) {
    case "opacity": return [0, 1];
    case "scale": case "scaleX": case "scaleY": return [0.01, 100];
    case "x": case "y": return [-4096, 4096];
    case "rotation": return [-1080, 1080];
    case "anchorX": case "anchorY": return [0, 1];
    default: return [-Infinity, Infinity];
  }
}

function validateEasing(easing: any): boolean {
  const validTypes = ["linear", "easeIn", "easeOut", "easeInOut", "step", "easeInCubic", "easeOutCubic", "easeInOutCubic", "smooth", "bezier"];
  if (!validTypes.includes(easing.type)) return false;
  if (easing.type === "bezier") {
    return Number.isFinite(easing.x1) && Number.isFinite(easing.y1) && Number.isFinite(easing.x2) && Number.isFinite(easing.y2);
  }
  return true;
}

function validateEffect(effect: Effect): boolean {
  const validTypes = ["blur", "brightness", "contrast", "grayscale", "saturate", "sharpen", "exposure", "temperature", "tint", "vignette", "grain", "chroma", "hsl", "curves", "wheels", "lut"];
  if (!validTypes.includes(effect.type)) return false;
  if (!Number.isFinite(effect.amount)) return false;
  if (effect.opacity !== undefined && (!Number.isFinite(effect.opacity) || effect.opacity < 0 || effect.opacity > 1)) return false;
  if (effect.mask && !validateEffectMask(effect.mask)) return false;
  if (effect.params && !validateEffectParams(effect.params)) return false;
  return true;
}

function validateEffectMask(mask: EffectMask): boolean {
  if (!["rect", "ellipse"].includes(mask.kind)) return false;
  if (!Number.isFinite(mask.x) || !Number.isFinite(mask.y) || !Number.isFinite(mask.w) || !Number.isFinite(mask.h) || !Number.isFinite(mask.feather)) return false;
  return true;
}

function validateEffectParams(params: EffectParams): boolean {
  if (params.lut) {
    if (!Number.isInteger(params.lut.size) || params.lut.size <= 0) return false;
    if (!Array.isArray(params.lut.table)) return false;
  }
  if (params.curve) {
    for (const channel of ["master", "r", "g", "b"] as const) {
      const points = params.curve[channel];
      if (points && !points.every(p => Number.isFinite(p.x) && Number.isFinite(p.y))) return false;
    }
  }
  if (params.wheels) {
    for (const channel of ["lift", "gamma", "gain"] as const) {
      const triple = params.wheels[channel];
      if (!Array.isArray(triple) || triple.length !== 3 || !triple.every(v => Number.isFinite(v))) return false;
    }
  }
  return true;
}

function validateTransform(transform: ClipTransform): boolean {
  const checks = [
    transform.x, transform.y, transform.scale, transform.scaleX, transform.scaleY,
    transform.rotation, transform.anchorX, transform.anchorY, transform.opacity,
    transform.cropLeft, transform.cropTop, transform.cropRight, transform.cropBottom,
  ];
  for (const v of checks) {
    if (v !== undefined && !Number.isFinite(v)) return false;
  }
  if (transform.scale !== undefined && (transform.scale < 0.05 || transform.scale > 8)) return false;
  if (transform.scaleX !== undefined && (transform.scaleX < 0.05 || transform.scaleX > 8)) return false;
  if (transform.scaleY !== undefined && (transform.scaleY < 0.05 || transform.scaleY > 8)) return false;
  if (transform.rotation !== undefined && (transform.rotation < -1080 || transform.rotation > 1080)) return false;
  if (transform.anchorX !== undefined && (transform.anchorX < 0 || transform.anchorX > 1)) return false;
  if (transform.anchorY !== undefined && (transform.anchorY < 0 || transform.anchorY > 1)) return false;
  if (transform.opacity !== undefined && (transform.opacity < 0 || transform.opacity > 1)) return false;
  for (const crop of [transform.cropLeft, transform.cropTop, transform.cropRight, transform.cropBottom]) {
    if (crop !== undefined && (crop < 0 || crop > 1)) return false;
  }
  const validBlends = ["normal", "multiply", "screen", "overlay", "darken", "lighten", "difference"];
  if (transform.blend && !validBlends.includes(transform.blend)) return false;
  return true;
}

function validateTimeMap(timeMap: ClipTimeMap, clipDuration: MediaTime): boolean {
  if (timeMap.freezeOffset !== undefined && timeMap.freezeOffset < 0) return false;
  const speedTimes = new Set<number>();
  for (const key of timeMap.speedKeys || []) {
    if (!key.id.trim()) return false;
    if (key.time < 0 || key.time > clipDuration) return false;
    if (!Number.isFinite(key.speed) || key.speed < 0.01 || key.speed > 100) return false;
    if (speedTimes.has(key.time)) return false;
    speedTimes.add(key.time);
  }
  const remapTimes = new Set<number>();
  for (const key of timeMap.remapKeys || []) {
    if (!key.id.trim()) return false;
    if (key.time < 0 || key.time > clipDuration) return false;
    if (remapTimes.has(key.time)) return false;
    remapTimes.add(key.time);
  }
  return true;
}

function validateTextStyle(text: TextStyle): boolean {
  if (!text.text.trim() || text.fontSizePx <= 0 || text.fontWeight <= 0) return false;
  if (!["left", "center", "right"].includes(text.align)) return false;
  if (text.stroke && (text.stroke.widthPx <= 0 || !text.stroke.color)) return false;
  if (text.shadow && text.shadow.blurPx < 0) return false;
  if (text.background && (text.background.paddingPx !== undefined && text.background.paddingPx < 0)) return false;
  if (text.maxWidthFrac !== undefined && (text.maxWidthFrac <= 0 || text.maxWidthFrac > 1)) return false;
  if (text.lineHeight !== undefined && text.lineHeight <= 0) return false;
  return true;
}

function validateCaptionStyle(style: CaptionStyle): boolean {
  if (!style.fontFamily || style.fontSizePx <= 0 || style.fontWeight <= 0) return false;
  if (!["left", "center", "right"].includes(style.align)) return false;
  if (!["bottom", "top"].includes(style.placement)) return false;
  if (style.backgroundOpacity < 0 || style.backgroundOpacity > 1) return false;
  if (style.stroke && style.stroke.widthPx <= 0) return false;
  if (style.shadow && style.shadow.blurPx < 0) return false;
  return true;
}

function validateBackground(bg: Background): boolean {
  if (bg.kind === "color") {
    return /^#[0-9a-fA-F]{6}$/.test(bg.color);
  }
  return /^#[0-9a-fA-F]{6}$/.test(bg.from) && /^#[0-9a-fA-F]{6}$/.test(bg.to) && Number.isFinite(bg.angle);
}

function validateCompound(compound: CompoundContent, clip: Clip): ValidationError[] {
  const errors: ValidationError[] = [];
  const childIds = new Set<string>();
  for (const child of compound.clips) {
    if (!child.id.trim()) {
      errors.push({ code: "INVALID_COMPOUND", message: `compound child id empty`, details: { clipId: clip.id } });
    } else if (childIds.has(child.id)) {
      errors.push({ code: "DUPLICATE_ID", message: `compound duplicate child id: ${child.id}`, details: { clipId: clip.id } });
    }
    childIds.add(child.id);
    if (child.start < 0 || child.duration <= 0) {
      errors.push({ code: "INVALID_COMPOUND", message: `compound child ${child.id} invalid timing`, details: { clipId: clip.id } });
    }
    if (child.sourceIn < 0) {
      errors.push({ code: "INVALID_COMPOUND", message: `compound child ${child.id} sourceIn < 0`, details: { clipId: clip.id } });
    }
    if (!Number.isFinite(child.speed) || child.speed <= 0 || child.speed > 100) {
      errors.push({ code: "INVALID_COMPOUND", message: `compound child ${child.id} invalid speed`, details: { clipId: clip.id } });
    }
    if (!Number.isFinite(child.volume) || child.volume < 0 || child.volume > 2) {
      errors.push({ code: "INVALID_COMPOUND", message: `compound child ${child.id} invalid volume`, details: { clipId: clip.id } });
    }
  }

  // Check for render fields on container clip
  const keyframeCount = Object.values(clip.keyframes).reduce((sum, arr) => sum + arr.length, 0);
  const hasRenderFields = !!clip.assetId || clip.effects.length > 0 || keyframeCount > 0 ||
    !!clip.text || clip.fadeIn > 0 || clip.fadeOut > 0 ||
    (clip.transform && Object.keys(clip.transform).length > 0) ||
    (clip.timeMap && (clip.timeMap.speedKeys?.length || clip.timeMap.remapKeys?.length));

  if (hasRenderFields) {
    errors.push({ code: "INVALID_COMPOUND", message: "container clip cannot have render fields", details: { clipId: clip.id } });
  }

  return errors;
}

function validateAdjustment(adjustment: AdjustmentContent): ValidationError[] {
  const errors: ValidationError[] = [];
  if (adjustment.effects.length === 0) {
    errors.push({ code: "INVALID_ADJUSTMENT", message: "adjustment must have at least one effect" });
  }
  if (adjustment.strength !== undefined && (!Number.isFinite(adjustment.strength) || adjustment.strength < 0 || adjustment.strength > 2)) {
    errors.push({ code: "INVALID_ADJUSTMENT", message: "adjustment strength must be 0..2" });
  }
  for (const effect of adjustment.effects) {
    if (!validateEffect(effect)) {
      errors.push({ code: "INVALID_ADJUSTMENT", message: "adjustment contains invalid effect" });
    }
  }
  return errors;
}

function validateTracking(tracking: MotionTrack, clipDuration: MediaTime): ValidationError[] {
  const errors: ValidationError[] = [];
  if (!tracking.id.trim() || !tracking.name.trim()) {
    errors.push({ code: "INVALID_TRACKING", message: "tracking id/name must not be empty" });
  }
  for (const sample of tracking.samples) {
    if (sample.time < 0 || sample.time > clipDuration) {
      errors.push({ code: "INVALID_TRACKING", message: `tracking sample time out of range` });
    }
    if (!Number.isFinite(sample.x) || !Number.isFinite(sample.y)) {
      errors.push({ code: "INVALID_TRACKING", message: `tracking sample has non-finite coords` });
    }
  }
  return errors;
}

function validateMulticam(multicam: MulticamContent): ValidationError[] {
  const errors: ValidationError[] = [];
  if (multicam.angles.length === 0) {
    errors.push({ code: "INVALID_MULTICAM", message: "multicam must have at least one angle" });
  }
  const angleIds = new Set<string>();
  for (const angle of multicam.angles) {
    if (!angle.id.trim() || !angle.name.trim()) {
      errors.push({ code: "INVALID_MULTICAM", message: "multicam angle id/name must not be empty" });
    } else if (angleIds.has(angle.id)) {
      errors.push({ code: "DUPLICATE_ID", message: `multicam duplicate angle id: ${angle.id}` });
    }
    angleIds.add(angle.id);
    if (angle.assetId && angle.assetId.trim() === "") {
      errors.push({ code: "INVALID_MULTICAM", message: `multicam angle ${angle.id} empty assetId` });
    }
    if (angle.sourceIn < 0) {
      errors.push({ code: "INVALID_MULTICAM", message: `multicam angle ${angle.id} sourceIn < 0` });
    }
  }
  if (!multicam.activeAngleId.trim() || !angleIds.has(multicam.activeAngleId)) {
    errors.push({ code: "INVALID_MULTICAM", message: "activeAngleId must reference an existing angle" });
  }
  return errors;
}