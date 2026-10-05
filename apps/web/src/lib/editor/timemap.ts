/**
 * Mission 16 — clip time mapping. Pure + zero-dep.
 *
 * One function owns timeline→source for every consumer (preview seeks,
 * export painter, audio schedulers): `sourceOffsetFor()`. Precedence:
 * `freeze` wins, else `remapKeys` win, else `reverse` mirrors the
 * speed-ramp integral. Absent timeMap = linear playback at `clip.speed`.
 *
 * Speed ramps and remap pieces are linear by design (not eased): the
 * integral is then an exact trapezoid sum, and audio can schedule each
 * piece at a constant rate — preview and export agree bit-for-bit. Rich
 * easings live on visual keyframes (`keyframes.ts`), where curves belong.
 */
import {
  EditorValidationError,
  generateId,
  TICKS_PER_SECOND,
  type Clip,
  type ClipTimeMap,
  type MediaTicks,
  type RemapKey,
  type SpeedKey,
} from "./types.ts";

export const MAX_SPEED = 100;
export const MIN_SPEED_KEY_SPEED = 0.01;

export function getSpeedKeys(clip: Pick<Clip, "timeMap">): SpeedKey[] {
  return [...(clip.timeMap?.speedKeys ?? [])].sort((a, b) => a.time - b.time);
}

export function getRemapKeys(clip: Pick<Clip, "timeMap">): RemapKey[] {
  return [...(clip.timeMap?.remapKeys ?? [])].sort((a, b) => a.time - b.time);
}

/** True when the clip needs per-tick source seeks (flipbook in preview). */
export function hasActiveTimeMap(clip: Pick<Clip, "timeMap">): boolean {
  const tm = clip.timeMap;
  if (!tm) return false;
  return (
    tm.reverse === true ||
    tm.freeze === true ||
    (tm.speedKeys?.length ?? 0) > 0 ||
    (tm.remapKeys?.length ?? 0) > 0
  );
}

/** Playback rate at clip-relative `rel` (linear interp between speed keys). */
export function evaluateSpeedAt(
  clip: Pick<Clip, "speed" | "duration" | "timeMap">,
  rel: number,
): number {
  const keys = getSpeedKeys(clip);
  if (keys.length === 0) return clip.speed;
  const clamped = Math.min(Math.max(0, rel), Math.max(0, clip.duration));
  if (clamped <= keys[0].time) return keys[0].speed;
  const last = keys[keys.length - 1];
  if (clamped >= last.time) return last.speed;
  for (let i = 0; i < keys.length - 1; i++) {
    const a = keys[i];
    const b = keys[i + 1];
    if (clamped >= a.time && clamped <= b.time) {
      const span = b.time - a.time;
      const t = span <= 0 ? 0 : (clamped - a.time) / span;
      return a.speed + (b.speed - a.speed) * t;
    }
  }
  return last.speed;
}

/**
 * Exact source-media span consumed over clip-relative [fromRel, toRel]:
 * trapezoid sum over the ramp pieces (float ticks; callers round once).
 */
export function integrateSpeed(
  clip: Pick<Clip, "speed" | "duration" | "timeMap">,
  fromRel: number,
  toRel: number,
): number {
  const lo = Math.min(fromRel, toRel);
  const hi = Math.max(fromRel, toRel);
  if (!(hi > lo)) return 0;
  const duration = Math.max(0, clip.duration);
  const start = Math.min(Math.max(0, lo), duration);
  const end = Math.min(Math.max(0, hi), duration);
  if (!(end > start)) return 0;
  const keys = getSpeedKeys(clip);
  if (keys.length === 0) return (end - start) * clip.speed;
  // Breakpoints: window edges + every key strictly inside.
  const points = [start];
  for (const key of keys) {
    if (key.time > start && key.time < end) points.push(key.time);
  }
  points.push(end);
  let total = 0;
  for (let i = 0; i < points.length - 1; i++) {
    const a = points[i];
    const b = points[i + 1];
    total += ((evaluateSpeedAt(clip, a) + evaluateSpeedAt(clip, b)) / 2) * (b - a);
  }
  return total;
}

/** Source offset for explicit remap keys (linear pieces, clamped ends). */
export function evaluateRemap(
  clip: Pick<Clip, "duration" | "timeMap">,
  rel: number,
): number {
  const keys = getRemapKeys(clip);
  if (keys.length === 0) return rel;
  const clamped = Math.min(Math.max(0, rel), Math.max(0, clip.duration));
  if (clamped <= keys[0].time) return keys[0].source;
  const last = keys[keys.length - 1];
  if (clamped >= last.time) return last.source;
  for (let i = 0; i < keys.length - 1; i++) {
    const a = keys[i];
    const b = keys[i + 1];
    if (clamped >= a.time && clamped <= b.time) {
      const span = b.time - a.time;
      const t = span <= 0 ? 0 : (clamped - a.time) / span;
      return a.source + (b.source - a.source) * t;
    }
  }
  return last.source;
}

/**
 * Source-media offset (float ticks) for clip-relative `rel`.
 * Freeze holds `freezeOffset`; remap interpolates explicit keys; otherwise
 * the ramp integral runs forward (or mirrored for reverse).
 */
export function sourceOffsetFor(
  clip: Pick<Clip, "sourceIn" | "speed" | "duration" | "timeMap">,
  rel: number,
): number {
  const tm = clip.timeMap;
  if (tm?.freeze === true) {
    return Math.max(0, tm.freezeOffset ?? 0);
  }
  if (tm?.remapKeys && tm.remapKeys.length > 0) {
    return evaluateRemap(clip, rel);
  }
  const consumed = integrateSpeed(clip, 0, rel);
  if (tm?.reverse === true) {
    const total = integrateSpeed(clip, 0, clip.duration);
    return total - consumed;
  }
  return consumed;
}

// ---------------------------------------------------------------------------
// Audio piece planner (shared by the live engine and the offline renderer)
// ---------------------------------------------------------------------------

export type AudioPieceKind = "forward" | "reversed" | "ramped";

export interface AudioPiece {
  /** Timeline window (clip-relative ticks). */
  startRel: MediaTicks;
  endRel: MediaTicks;
  /** Source slice consumed: [sourceStart, sourceStart + sourceSpan). */
  sourceStart: number;
  sourceSpan: number;
  /** Constant rate for forward/reversed pieces; starting rate for ramped. */
  rate: number;
  /** Rate at the piece end (ramps only; equals rate otherwise). */
  endRate: number;
  kind: AudioPieceKind;
  /** True when the source slice must be played from a reversed PCM copy. */
  reversed: boolean;
}

function pushForward(
  pieces: AudioPiece[],
  startRel: number,
  endRel: number,
  rate: number,
  endRate: number,
  baseOffset: number,
): void {
  if (!(endRel > startRel) || !(rate > 0)) return;
  // Source offset of the piece start under the ramp integral.
  const sourceStart = baseOffset;
  const sourceSpan = integrateSpeedWindow(rate, endRate, endRel - startRel);
  if (!(sourceSpan > 0)) return;
  pieces.push({
    startRel: Math.round(startRel),
    endRel: Math.round(endRel),
    sourceStart,
    sourceSpan,
    rate,
    endRate,
    kind: endRate !== rate ? "ramped" : "forward",
    reversed: false,
  });
}

/** Trapezoid span for a piece with edge rates (exact for linear ramps). */
function integrateSpeedWindow(rate: number, endRate: number, span: number): number {
  return ((rate + endRate) / 2) * span;
}

/**
 * Decompose a clip's timeline into schedulable audio pieces. Pure; both
 * audio paths consume the same pieces, so preview and export agree.
 * - freeze → no pieces (silence; caller reports `frozen`).
 * - remap → one constant-rate piece per linear key piece (flat → silence
 *   gap; negative slope → reversed slice). Head/tail outside the key range
 *   hold (rate 0) → silence, matching the held video frame.
 * - reverse → one reversed piece over the ramp integral + rate automation.
 * - ramps → forward pieces per ramp segment with rate automation.
 * - plain → a single forward piece (the legacy engine call shape).
 */
export function planAudioPieces(
  clip: Pick<Clip, "sourceIn" | "speed" | "duration" | "timeMap">,
): AudioPiece[] {
  const tm = clip.timeMap;
  const duration = Math.max(0, clip.duration);
  if (duration <= 0) return [];
  if (tm?.freeze === true) return [];
  const pieces: AudioPiece[] = [];

  if (tm?.remapKeys && tm.remapKeys.length > 0) {
    const keys = getRemapKeys({ timeMap: tm });
    for (let i = 0; i < keys.length - 1; i++) {
      const a = keys[i];
      const b = keys[i + 1];
      const span = b.time - a.time;
      if (!(span > 0)) continue;
      const delta = b.source - a.source;
      if (delta === 0) continue; // Held frame → silence gap.
      const rate = Math.abs(delta) / span;
      if (!(rate > 0)) continue;
      if (delta > 0) {
        pieces.push({
          startRel: a.time,
          endRel: b.time,
          sourceStart: a.source,
          sourceSpan: delta,
          rate,
          endRate: rate,
          kind: "forward",
          reversed: false,
        });
      } else {
        // Negative slope: play the slice backward via a reversed copy.
        pieces.push({
          startRel: a.time,
          endRel: b.time,
          sourceStart: b.source,
          sourceSpan: -delta,
          rate,
          endRate: rate,
          kind: "reversed",
          reversed: true,
        });
      }
    }
    return pieces;
  }

  const reversed = tm?.reverse === true;
  const keys = getSpeedKeys({ timeMap: tm });
  if (keys.length === 0) {
    const rate = clip.speed;
    if (!(rate > 0)) return [];
    if (!reversed) {
      pieces.push({
        startRel: 0,
        endRel: duration,
        sourceStart: 0,
        sourceSpan: rate * duration,
        rate,
        endRate: rate,
        kind: "forward",
        reversed: false,
      });
      return pieces;
    }
    pieces.push({
      startRel: 0,
      endRel: duration,
      sourceStart: 0,
      sourceSpan: rate * duration,
      rate,
      endRate: rate,
      kind: "reversed",
      reversed: true,
    });
    return pieces;
  }

  // Ramps: one piece per segment between breakpoints, with edge rates for
  // playbackRate automation. `base` tracks the integral for source offsets.
  const points = [0];
  for (const key of keys) {
    if (key.time > 0 && key.time < duration) points.push(key.time);
  }
  points.push(duration);
  let base = 0;
  for (let i = 0; i < points.length - 1; i++) {
    const a = points[i];
    const b = points[i + 1];
    const rate = evaluateSpeedAt({ speed: clip.speed, duration, timeMap: tm }, a);
    const endRate = evaluateSpeedAt({ speed: clip.speed, duration, timeMap: tm }, b);
    if (!reversed) {
      pushForward(pieces, a, b, rate, endRate, base);
    } else {
      // Mirrored integral: piece consumes the tail of the remaining span.
      const span = integrateSpeedWindow(rate, endRate, b - a);
      const total = integrateSpeed({ speed: clip.speed, duration, timeMap: tm }, 0, duration);
      const tail = total - base - span;
      if (span > 0 && rate > 0) {
        pieces.push({
          startRel: Math.round(a),
          endRel: Math.round(b),
          sourceStart: tail,
          sourceSpan: span,
          rate,
          endRate,
          kind: "reversed",
          reversed: true,
        });
      }
    }
    base += integrateSpeedWindow(rate, endRate, b - a);
  }
  return pieces;
}

// ---------------------------------------------------------------------------
// Mutations + validation
// ---------------------------------------------------------------------------

function assertSpeedKeyShape(key: SpeedKey, duration: number): void {
  if (typeof key.id !== "string" || !key.id.trim()) {
    throw new EditorValidationError("INVALID_TIMEMAP", "speed key id must be non-empty");
  }
  if (!Number.isInteger(key.time) || key.time < 0 || key.time > duration) {
    throw new EditorValidationError("INVALID_TIMEMAP", "speed key time must be 0..duration");
  }
  if (!Number.isFinite(key.speed) || key.speed < MIN_SPEED_KEY_SPEED || key.speed > MAX_SPEED) {
    throw new EditorValidationError(
      "INVALID_TIMEMAP",
      `speed key speed must be ${MIN_SPEED_KEY_SPEED}..${MAX_SPEED}`,
    );
  }
}

function assertRemapKeyShape(key: RemapKey, duration: number): void {
  if (typeof key.id !== "string" || !key.id.trim()) {
    throw new EditorValidationError("INVALID_TIMEMAP", "remap key id must be non-empty");
  }
  if (!Number.isInteger(key.time) || key.time < 0 || key.time > duration) {
    throw new EditorValidationError("INVALID_TIMEMAP", "remap key time must be 0..duration");
  }
  if (!Number.isInteger(key.source)) {
    throw new EditorValidationError("INVALID_TIMEMAP", "remap key source must be an integer tick offset");
  }
}

function withTimeMap(clip: Clip, timeMap: ClipTimeMap | undefined): Clip {
  if (!timeMap) {
    const { timeMap: _dropped, ...rest } = clip;
    void _dropped;
    return rest as Clip;
  }
  const clean: ClipTimeMap = {};
  if (timeMap.reverse === true) clean.reverse = true;
  if (timeMap.freeze === true) clean.freeze = true;
  if (timeMap.freezeOffset !== undefined) clean.freezeOffset = timeMap.freezeOffset;
  if (timeMap.speedKeys !== undefined) {
    clean.speedKeys = [...timeMap.speedKeys].sort((a, b) => a.time - b.time);
  }
  if (timeMap.remapKeys !== undefined) {
    clean.remapKeys = [...timeMap.remapKeys].sort((a, b) => a.time - b.time);
  }
  return { ...clip, timeMap: clean };
}

/** Full timeMap validation (also called from project field checks). */
export function assertValidTimeMap(
  clip: Pick<Clip, "id" | "duration" | "timeMap">,
): void {
  const tm = clip.timeMap;
  if (tm === undefined) return;
  if (!tm || typeof tm !== "object" || Array.isArray(tm)) {
    throw new EditorValidationError("INVALID_TIMEMAP", "clip timeMap must be an object", {
      clipId: clip.id,
    });
  }
  for (const flag of ["reverse", "freeze"] as const) {
    if (tm[flag] !== undefined && typeof tm[flag] !== "boolean") {
      throw new EditorValidationError("INVALID_TIMEMAP", `timeMap ${flag} must be a boolean`, {
        clipId: clip.id,
      });
    }
  }
  if (tm.freezeOffset !== undefined) {
    if (!Number.isInteger(tm.freezeOffset) || tm.freezeOffset < 0) {
      throw new EditorValidationError("INVALID_TIMEMAP", "freezeOffset must be an integer >= 0", {
        clipId: clip.id,
      });
    }
  }
  const seen = new Set<string>();
  const checkIds = (id: string): void => {
    if (seen.has(id)) {
      throw new EditorValidationError("INVALID_TIMEMAP", `duplicate time key id: ${id}`, {
        clipId: clip.id,
      });
    }
    seen.add(id);
  };
  if (tm.speedKeys !== undefined) {
    if (!Array.isArray(tm.speedKeys)) {
      throw new EditorValidationError("INVALID_TIMEMAP", "speedKeys must be an array", { clipId: clip.id });
    }
    const times = new Set<number>();
    for (const key of tm.speedKeys) {
      assertSpeedKeyShape(key, clip.duration);
      checkIds(key.id);
      if (times.has(key.time)) {
        throw new EditorValidationError("INVALID_TIMEMAP", "duplicate speed key time", { clipId: clip.id });
      }
      times.add(key.time);
    }
  }
  if (tm.remapKeys !== undefined) {
    if (!Array.isArray(tm.remapKeys)) {
      throw new EditorValidationError("INVALID_TIMEMAP", "remapKeys must be an array", { clipId: clip.id });
    }
    const times = new Set<number>();
    for (const key of tm.remapKeys) {
      assertRemapKeyShape(key, clip.duration);
      checkIds(key.id);
      if (times.has(key.time)) {
        throw new EditorValidationError("INVALID_TIMEMAP", "duplicate remap key time", { clipId: clip.id });
      }
      times.add(key.time);
    }
  }
}

export function upsertSpeedKey(clip: Clip, time: MediaTicks, speed: number, id?: string): Clip {
  const clean: SpeedKey = { id: id ?? generateId("spd"), time: 0, speed };
  assertSpeedKeyShape({ ...clean, time: Math.round(time) }, clip.duration);
  clean.time = Math.min(Math.max(0, Math.round(time)), Math.max(0, clip.duration));
  const rest = getSpeedKeys(clip).filter((k) => k.time !== clean.time);
  return withTimeMap(clip, { ...(clip.timeMap ?? {}), speedKeys: [...rest, clean] });
}

export function removeSpeedKey(clip: Clip, keyId: string): Clip {
  const keys = getSpeedKeys(clip);
  if (!keys.some((k) => k.id === keyId)) {
    throw new EditorValidationError("INVALID_TIMEMAP", `speed key not found: ${keyId}`);
  }
  const next = keys.filter((k) => k.id !== keyId);
  const tm: ClipTimeMap = { ...(clip.timeMap ?? {}), speedKeys: next };
  if ((tm.speedKeys?.length ?? 0) === 0) delete tm.speedKeys;
  return withTimeMap(clip, tm);
}

export function moveSpeedKeyTime(clip: Clip, keyId: string, newTime: MediaTicks): Clip {
  const keys = getSpeedKeys(clip);
  const key = keys.find((k) => k.id === keyId);
  if (!key) throw new EditorValidationError("INVALID_TIMEMAP", `speed key not found: ${keyId}`);
  const t = Math.min(Math.max(0, Math.round(newTime)), Math.max(0, clip.duration));
  const rest = keys.filter((k) => k.id !== keyId && k.time !== t);
  return withTimeMap(clip, { ...(clip.timeMap ?? {}), speedKeys: [...rest, { ...key, time: t }] });
}

export function upsertRemapKey(clip: Clip, time: MediaTicks, source: MediaTicks, id?: string): Clip {
  const clean: RemapKey = { id: id ?? generateId("map"), time: 0, source: 0 };
  clean.time = Math.min(Math.max(0, Math.round(time)), Math.max(0, clip.duration));
  clean.source = Math.round(source);
  assertRemapKeyShape(clean, clip.duration);
  const rest = getRemapKeys(clip).filter((k) => k.time !== clean.time);
  return withTimeMap(clip, { ...(clip.timeMap ?? {}), remapKeys: [...rest, clean] });
}

export function removeRemapKey(clip: Clip, keyId: string): Clip {
  const keys = getRemapKeys(clip);
  if (!keys.some((k) => k.id === keyId)) {
    throw new EditorValidationError("INVALID_TIMEMAP", `remap key not found: ${keyId}`);
  }
  const next = keys.filter((k) => k.id !== keyId);
  const tm: ClipTimeMap = { ...(clip.timeMap ?? {}), remapKeys: next };
  if ((tm.remapKeys?.length ?? 0) === 0) delete tm.remapKeys;
  return withTimeMap(clip, tm);
}

export function moveRemapKeyTime(clip: Clip, keyId: string, newTime: MediaTicks): Clip {
  const keys = getRemapKeys(clip);
  const key = keys.find((k) => k.id === keyId);
  if (!key) throw new EditorValidationError("INVALID_TIMEMAP", `remap key not found: ${keyId}`);
  const t = Math.min(Math.max(0, Math.round(newTime)), Math.max(0, clip.duration));
  const rest = keys.filter((k) => k.id !== keyId && k.time !== t);
  return withTimeMap(clip, { ...(clip.timeMap ?? {}), remapKeys: [...rest, { ...key, time: t }] });
}

// Re-export the ClipTimeMap type for consumers that only import timemap.
export type { ClipTimeMap } from "./types.ts";

// ---------------------------------------------------------------------------
// Shared audio piece scheduler (live engine + offline renderer)
// ---------------------------------------------------------------------------

/** Decoded PCM surface (structural: native AudioBuffers satisfy this). */
export interface PcmBuffer {
  sampleRate: number;
  numberOfChannels: number;
  /** Length in samples (falls back to duration*rate when absent). */
  length?: number;
  duration?: number;
  getChannelData?: (channel: number) => Float32Array;
}

export interface PieceSourceNode {
  playbackRate: {
    setValueAtTime(value: number, time: number): void;
    linearRampToValueAtTime(value: number, time: number): void;
  };
  /** Assigned by the scheduler (live sources accept it structurally). */
  buffer?: unknown;
  connect(destination: unknown): void;
  start(when: number, offset: number, duration: number): void;
}

export interface PieceSchedulerContext {
  createBufferSource(): PieceSourceNode;
  /** Needed only for reversed pieces (absent → those pieces skip). */
  createBuffer?: (channels: number, length: number, sampleRate: number) => PcmBuffer;
}

export interface PieceScheduleOptions {
  /** Context time of the clip's timeline start (t0 + clip offset). */
  clipStartCtx: number;
  /** Clip-relative resume point (live seeks; 0 for full renders). */
  fromRelTicks: number;
  /** Where piece sources connect (the clip gain node). */
  destination: unknown;
}

export interface PieceScheduleResult {
  sources: PieceSourceNode[];
  /** Skip reasons (frozen whole clip, unsupported reversal, …). */
  skipped: string[];
}

/**
 * Reverse a PCM slice (pure, Node-testable). Returns per-channel reversed
 * copies of [startSample, startSample + lengthSamples), clamped to the
 * channel bounds. Empty (or fully out-of-range) slices return empty arrays.
 */
export function reversedSliceCopy(
  channels: Float32Array[],
  startSample: number,
  lengthSamples: number,
): Float32Array[] {
  return channels.map((channel) => {
    const from = Math.min(channel.length, Math.max(0, Math.floor(startSample)));
    const to = Math.min(channel.length, Math.max(0, Math.floor(startSample + lengthSamples)));
    const slice = channel.subarray(from, Math.max(from, to));
    const out = new Float32Array(slice.length);
    for (let i = 0; i < slice.length; i++) out[i] = slice[slice.length - 1 - i];
    return out;
  });
}

function bufferLengthSamples(buffer: PcmBuffer): number {
  if (Number.isFinite(buffer.length) && (buffer.length as number) > 0) {
    return Math.floor(buffer.length as number);
  }
  if (Number.isFinite(buffer.duration)) {
    return Math.max(0, Math.round((buffer.duration as number) * buffer.sampleRate));
  }
  return 0;
}

/**
 * Schedule every audio piece of a clip through one shared implementation.
 * Rate automation (ramps) and reversed slices behave identically in preview
 * and export; frozen clips schedule nothing (callers report `frozen`).
 */
export function scheduleAudioPieces(
  ctx: PieceSchedulerContext,
  clip: Pick<Clip, "sourceIn" | "speed" | "duration" | "timeMap">,
  buffer: PcmBuffer,
  clipGain: unknown,
  opts: PieceScheduleOptions,
): PieceScheduleResult {
  const sources: PieceSourceNode[] = [];
  const skipped: string[] = [];
  if (clip.timeMap?.freeze === true) {
    skipped.push("frozen");
    return { sources, skipped };
  }
  const duration = Math.max(0, clip.duration);
  const fromRel = Math.min(Math.max(0, opts.fromRelTicks), duration);
  const pieces = planAudioPieces(clip);
  const sampleRate = buffer.sampleRate;
  const bufferLen = bufferLengthSamples(buffer);
  const canReverse = typeof ctx.createBuffer === "function" && typeof buffer.getChannelData === "function";

  for (const piece of pieces) {
    if (piece.endRel <= fromRel) continue;
    const resumeCut = Math.max(0, fromRel - piece.startRel);
    const pieceSpan = piece.endRel - piece.startRel;
    // Exact advance over the resumed head (linear rate edge interpolation).
    const frac = pieceSpan > 0 ? Math.min(1, resumeCut / pieceSpan) : 0;
    const cutRate = piece.rate + (piece.endRate - piece.rate) * frac;
    const advance = ((piece.rate + cutRate) / 2) * resumeCut;
    // Timeline position of the (possibly resumed) piece start, in ctx time:
    // pieces at/before the resume point start immediately; later pieces wait.
    const pieceStartCtx =
      opts.clipStartCtx + Math.max(0, piece.startRel - fromRel) / TICKS_PER_SECOND;
    const timelineSpanSec = (piece.endRel - Math.max(piece.startRel, fromRel)) / TICKS_PER_SECOND;
    const sliceAbsSec = clip.sourceIn / TICKS_PER_SECOND + piece.sourceStart / TICKS_PER_SECOND;
    const spanSec = piece.sourceSpan / TICKS_PER_SECOND;

    if (!piece.reversed) {
      const source = ctx.createBufferSource();
      source.buffer = buffer;
      source.playbackRate.setValueAtTime(piece.rate, pieceStartCtx);
      if (piece.endRate !== piece.rate) {
        source.playbackRate.linearRampToValueAtTime(piece.endRate, pieceStartCtx + timelineSpanSec);
      }
      source.connect(clipGain);
      const offsetSec = Math.max(0, sliceAbsSec + advance / TICKS_PER_SECOND);
      // Legacy quirk (preserved bit-exactly): unmapped clips pass the
      // *timeline* remainder as the buffer duration, so speed ≠ 1 output is
      // shorter than the clip (ended fires early). Mapped pieces use the
      // buffer-time span instead.
      const legacy = clip.timeMap == null;
      const durationSec = legacy
        ? Math.max(0, (piece.endRel - Math.max(piece.startRel, fromRel)) / TICKS_PER_SECOND)
        : Math.max(0, spanSec - advance / TICKS_PER_SECOND);
      if (durationSec <= 0) continue;
      if (offsetSec * sampleRate >= bufferLen && bufferLen > 0) {
        skipped.push("beyond-source");
        continue;
      }
      source.start(pieceStartCtx, offsetSec, durationSec);
      sources.push(source);
      continue;
    }

    // Reversed piece: needs a reversed PCM copy of the slice.
    if (!canReverse) {
      skipped.push("reverse-unsupported");
      continue;
    }
    const sliceStartSample = Math.round(sliceAbsSec * sampleRate);
    const sliceSamples = Math.round(spanSec * sampleRate);
    if (sliceSamples <= 0) continue;
    const channels: Float32Array[] = [];
    for (let ch = 0; ch < buffer.numberOfChannels; ch++) {
      channels.push(buffer.getChannelData!(ch));
    }
    const reversed = reversedSliceCopy(channels, sliceStartSample, sliceSamples);
    if (reversed.length === 0 || reversed[0].length === 0) {
      skipped.push("beyond-source");
      continue;
    }
    const reversedBuffer = ctx.createBuffer!(
      buffer.numberOfChannels,
      reversed[0].length,
      sampleRate,
    );
    for (let ch = 0; ch < buffer.numberOfChannels; ch++) {
      reversedBuffer.getChannelData!(ch).set(reversed[ch]);
    }
    const source = ctx.createBufferSource();
    source.buffer = reversedBuffer;
    source.playbackRate.setValueAtTime(piece.rate, pieceStartCtx);
    if (piece.endRate !== piece.rate) {
      source.playbackRate.linearRampToValueAtTime(piece.endRate, pieceStartCtx + timelineSpanSec);
    }
    source.connect(clipGain);
    // R index = source consumed since the piece start (advance on resume).
    const offsetSamples = Math.round(advance / TICKS_PER_SECOND * sampleRate);
    const durationSec = Math.max(0, spanSec - advance / TICKS_PER_SECOND);
    if (durationSec <= 0) continue;
    source.start(pieceStartCtx, offsetSamples / sampleRate, durationSec);
    sources.push(source);
  }
  return { sources, skipped };
}
