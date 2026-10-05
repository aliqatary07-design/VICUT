/**
 * Mission 15 — offline audio mix for export.
 *
 * Preview parity is the whole point: `planOfflineAudioMix()` resolves the
 * same audible set as `resolveMix(project, 0)` (mute/solo per audio group,
 * fades clamped to each clip window), and `realizeOfflineMix()` issues the
 * identical `start(when, offset, duration)` + gain-automation calls the live
 * engine's `scheduleClip`/`play` make — including the engine's exact
 * buffer-time `duration` convention for speed ≠ 1 clips. Export reproduces
 * preview 1:1; any quirk is fixed in the engine first, never papered over
 * here (parity tests pin the schedule against `resolveMix` field-for-field).
 *
 * Browser realization goes through injectable seams (`decodeAudio`,
 * `createContext`), so Node tests run the full schedule against a fake
 * offline context. `pcmToAudioChunks()` slices rendered PCM into
 * encoder-sized AAC frames (1024 samples, silence-padded tail).
 */
import type { RenderPlan } from "./export.ts";
import { readAssetBytes } from "./assets.ts";
import {
  duckingKnots,
  effectiveRate,
  emitGainKnots,
  gainKnots,
  gateKnotsFromPcm,
  mergeKnotGains,
} from "./audiodsp.ts";
import { scheduleAudioPieces } from "./timemap.ts";
import { TICKS_PER_SECOND, type AudioFx, type ClipTimeMap, type MediaTicks } from "./types.ts";
import type { DuckRule } from "./audioengine.ts";

export const EXPORT_SAMPLE_RATE = 48_000;
export const EXPORT_AUDIO_CHANNELS = 2;
/** AAC frame size — encoder chunk cadence. */
export const AAC_FRAMES_PER_CHUNK = 1024;

export interface OfflineMixEntry {
  clipId: string;
  trackId: string;
  assetId?: string;
  volume: number;
  speed: number;
  startTicks: MediaTicks;
  durationTicks: MediaTicks;
  sourceInTicks: MediaTicks;
  fadeInTicks: MediaTicks;
  fadeOutTicks: MediaTicks;
  trackGain: number;
  /** Mission 16 — time mapping (freeze/reverse/ramps/remap). */
  timeMap?: ClipTimeMap;
  /** Mission 20 — clip processing chain (deep copy; absent = dry). */
  audioFx?: AudioFx;
}

export interface OfflineMixSchedule {
  entries: OfflineMixEntry[];
  trackGains: Record<string, number>;
  durationTicks: MediaTicks;
  /** Mission 20 — active sidechain rules (audible sources only). */
  ducking: DuckRule[];
}

/**
 * Pure schedule from the plan alone (fromTicks = 0: export always renders
 * the whole timeline). Same audio-group solo rule as `resolveMix`, same
 * ducking resolution (audible, existing, non-self sources only).
 */
export function planOfflineAudioMix(plan: RenderPlan): OfflineMixSchedule {
  const audioTracks = plan.tracks.filter((t) => t.kind === "audio");
  const anySolo = audioTracks.some((t) => t.solo);
  const trackGains: Record<string, number> = {};
  for (const track of audioTracks) {
    trackGains[track.id] = !track.muted && (!anySolo || track.solo) ? 1 : 0;
  }
  const entries: OfflineMixEntry[] = [];
  for (const segment of plan.segments) {
    if (segment.trackKind !== "audio") continue;
    entries.push({
      clipId: segment.clipId,
      trackId: segment.trackId,
      ...(segment.assetId !== undefined ? { assetId: segment.assetId } : {}),
      volume: segment.volume,
      speed: segment.speed,
      startTicks: segment.startTicks,
      durationTicks: segment.durationTicks,
      sourceInTicks: segment.sourceInTicks,
      fadeInTicks: segment.fadeInTicks,
      fadeOutTicks: segment.fadeOutTicks,
      trackGain: trackGains[segment.trackId] ?? 1,
      ...(segment.timeMap !== undefined ? { timeMap: segment.timeMap } : {}),
      ...(segment.audioFx !== undefined
        ? { audioFx: JSON.parse(JSON.stringify(segment.audioFx)) as AudioFx }
        : {}),
    });
  }
  entries.sort((a, b) => a.startTicks - b.startTicks || (a.clipId < b.clipId ? -1 : a.clipId > b.clipId ? 1 : 0));
  const ducking: DuckRule[] = [];
  for (const track of audioTracks) {
    const d = track.ducking;
    if (!d) continue;
    const source = audioTracks.find((t) => t.id === d.sourceTrackId);
    if (!source || source.id === track.id) continue;
    if ((trackGains[source.id] ?? 0) <= 0) continue;
    ducking.push({
      musicTrackId: track.id,
      sourceTrackId: source.id,
      depthDb: d.depthDb,
      attackTicks: d.attackTicks,
      releaseTicks: d.releaseTicks,
    });
  }
  ducking.sort((a, b) => (a.musicTrackId < b.musicTrackId ? -1 : 1));
  return { entries, trackGains, durationTicks: plan.durationTicks, ducking };
}

// ---------------------------------------------------------------------------
// Offline realization seams (structural: native nodes satisfy these)
// ---------------------------------------------------------------------------

export interface OfflineAudioParam {
  setValueAtTime(value: number, time: number): void;
  linearRampToValueAtTime(value: number, time: number): void;
  cancelScheduledValues(time: number): void;
}

export interface OfflineAudioSource {
  playbackRate: {
    setValueAtTime(value: number, time: number): void;
    linearRampToValueAtTime(value: number, time: number): void;
  };
  buffer: unknown;
  connect(destination: unknown): void;
  start(when: number, offset: number, duration: number): void;
}

export interface OfflineAudioGain {
  gain: OfflineAudioParam;
  connect(destination: unknown): void;
}

export interface OfflineBiquadFilter {
  type: string;
  frequency: OfflineAudioParam;
  Q: OfflineAudioParam;
  gain: OfflineAudioParam;
  connect(destination: unknown): void;
}

export interface OfflineDynamicsCompressor {
  threshold: OfflineAudioParam;
  knee: OfflineAudioParam;
  ratio: OfflineAudioParam;
  attack: OfflineAudioParam;
  release: OfflineAudioParam;
  connect(destination: unknown): void;
}

export interface OfflineRenderedBuffer {
  numberOfChannels: number;
  sampleRate: number;
  length: number;
  getChannelData(channel: number): Float32Array;
}

export interface OfflineAudioContextLike {
  readonly sampleRate: number;
  readonly destination: unknown;
  decodeAudioData(data: ArrayBuffer): Promise<OfflineRenderedBuffer>;
  createBufferSource(): OfflineAudioSource;
  createGain(): OfflineAudioGain;
  /** Absent in older implementations → EQ stage renders dry. */
  createBiquadFilter?: () => OfflineBiquadFilter;
  /** Absent in older implementations → compressor stage renders dry. */
  createDynamicsCompressor?: () => OfflineDynamicsCompressor;
  /** Needed only for reversed playback (absent → those pieces skip). */
  createBuffer?: (channels: number, length: number, sampleRate: number) => OfflineRenderedBuffer;
  startRendering(): Promise<OfflineRenderedBuffer>;
}

export interface OfflineMixDeps {
  decodeAudio?: (assetId: string, bytes: ArrayBuffer) => Promise<OfflineRenderedBuffer>;
  readBytes?: (assetId: string) => Promise<ArrayBuffer>;
  createContext?: (lengthSamples: number, channels: number, sampleRate: number) => OfflineAudioContextLike;
}

export interface OfflineMixReport {
  /** Rendered PCM (null when nothing audible was scheduled). */
  pcm: OfflineRenderedBuffer | null;
  scheduled: number;
  skipped: Array<{ clipId: string; reason: string }>;
}

function defaultCreateContext(
  lengthSamples: number,
  channels: number,
  sampleRate: number,
): OfflineAudioContextLike {
  const Ctor = (globalThis as unknown as { OfflineAudioContext?: unknown }).OfflineAudioContext;
  if (typeof Ctor !== "function") throw new Error("OfflineAudioContext is unavailable in this environment");
  type CtorType = new (channels: number, length: number, rate: number) => OfflineAudioContextLike;
  return new (Ctor as CtorType)(channels, Math.max(1, lengthSamples), sampleRate);
}

/**
 * Clip gain automation: the exact knot series the live engine schedules
 * (volume × fades × envelope × norm, holds as sets, moves as ramps).
 * fromRelTicks = 0 for full-timeline renders. Optional gate knots multiply
 * in (same follower math as live).
 */
function automationFor(
  gain: OfflineAudioParam,
  entry: OfflineMixEntry,
  startSec: number,
  _endSec: number,
  gate: ReadonlyArray<{ relTicks: number; gain: number }> = [],
): void {
  const base = gainKnots(
    {
      volume: entry.volume,
      fadeInTicks: entry.fadeInTicks,
      fadeOutTicks: entry.fadeOutTicks,
      durationTicks: entry.durationTicks,
      ...(entry.audioFx?.envelope !== undefined ? { envelope: entry.audioFx.envelope } : {}),
      ...(entry.audioFx?.normGainDb !== undefined ? { normGainDb: entry.audioFx.normGainDb } : {}),
    },
    0,
  );
  const merged = mergeKnotGains(base, gate);
  gain.cancelScheduledValues(startSec);
  emitGainKnots(
    gain,
    merged.map((knot) => ({ atSec: startSec + knot.relTicks / TICKS_PER_SECOND, gain: knot.gain })),
  );
}

/**
 * Insert EQ + compressor nodes between `head` and `trackNode` (mission 20:
 * same stages, same params as the live engine; missing factories render
 * dry). Gate/pitch/envelope/norm ride automation + scheduler rate, so they
 * need no nodes here.
 */
function insertEntryFx(
  context: OfflineAudioContextLike,
  atSec: number,
  fx: AudioFx | undefined,
  head: OfflineAudioGain,
  trackNode: OfflineAudioGain,
): void {
  let current: OfflineAudioGain | OfflineBiquadFilter | OfflineDynamicsCompressor | unknown = head;
  const eq = fx?.eq;
  if (eq && (eq.lowDb !== 0 || eq.midDb !== 0 || eq.highDb !== 0) && typeof context.createBiquadFilter === "function") {
    const bands = [
      { kind: "lowshelf", freq: 200, q: 0.7, db: eq.lowDb },
      { kind: "peaking", freq: 1000, q: 1, db: eq.midDb },
      { kind: "highshelf", freq: 4000, q: 0.7, db: eq.highDb },
    ] as const;
    for (const band of bands) {
      if (band.db === 0) continue;
      try {
        const node = context.createBiquadFilter();
        node.type = band.kind;
        node.frequency.setValueAtTime(band.freq, atSec);
        node.Q.setValueAtTime(band.q, atSec);
        node.gain.setValueAtTime(band.db, atSec);
        (current as OfflineAudioGain).connect(node as unknown as OfflineAudioGain);
        current = node;
      } catch {
        // Stay on `current`.
      }
    }
  }
  const comp = fx?.comp;
  if (comp && typeof context.createDynamicsCompressor === "function") {
    try {
      const node = context.createDynamicsCompressor();
      node.threshold.setValueAtTime(comp.thresholdDb, atSec);
      node.knee.setValueAtTime(comp.kneeDb ?? 0, atSec);
      node.ratio.setValueAtTime(comp.ratio, atSec);
      node.attack.setValueAtTime(Math.max(0, comp.attackMs) / 1000, atSec);
      node.release.setValueAtTime(Math.max(0.001, comp.releaseMs) / 1000, atSec);
      (current as OfflineAudioGain).connect(node as unknown as OfflineAudioGain);
      current = node;
    } catch {
      // Stay on `current`.
    }
  }
  (current as OfflineAudioGain).connect(trackNode);
}

/**
 * Render the whole-timeline mix offline. Returns silence-free PCM only for
 * scheduled clips; muted/solo-excluded lanes resolve to trackGain 0 (same as
 * preview — the nodes still render, gain 0, so timing is identical).
 */
export async function renderOfflineMix(
  _plan: RenderPlan,
  schedule: OfflineMixSchedule,
  deps: OfflineMixDeps = {},
): Promise<OfflineMixReport> {
  const sampleRate = EXPORT_SAMPLE_RATE;
  const totalSec = Math.max(0, schedule.durationTicks / TICKS_PER_SECOND);
  const skipped: Array<{ clipId: string; reason: string }> = [];
  const audible = schedule.entries.filter((entry) => {
    if (!entry.assetId) {
      skipped.push({ clipId: entry.clipId, reason: "no-bytes" });
      return false;
    }
    if (!Number.isFinite(entry.speed) || entry.speed <= 0) {
      skipped.push({ clipId: entry.clipId, reason: "bad-speed" });
      return false;
    }
    return true;
  });
  if (audible.length === 0 || totalSec <= 0) {
    return { pcm: null, scheduled: 0, skipped };
  }
  const readBytes = deps.readBytes ?? readAssetBytes;
  const lengthSamples = Math.max(1, Math.ceil(totalSec * sampleRate));
  const context = (deps.createContext ?? defaultCreateContext)(
    lengthSamples,
    EXPORT_AUDIO_CHANNELS,
    sampleRate,
  );
  const decodeAudio =
    deps.decodeAudio ??
    (async (assetId: string, bytes: ArrayBuffer) => {
      void assetId;
      return context.decodeAudioData(bytes.slice(0));
    });

  const trackNodes = new Map<string, OfflineAudioGain>();
  for (const trackId of Object.keys(schedule.trackGains)) {
    const node = context.createGain();
    node.gain.setValueAtTime(schedule.trackGains[trackId] ?? 1, 0);
    node.connect(context.destination);
    trackNodes.set(trackId, node);
  }
  // Mission 20 — sidechain ducking on track gains (same knots as live).
  if (schedule.ducking.length > 0) {
    const dialoguesByTrack = new Map<string, Array<{ start: number; end: number }>>();
    for (const entry of audible) {
      const list = dialoguesByTrack.get(entry.trackId) ?? [];
      list.push({ start: entry.startTicks, end: entry.startTicks + entry.durationTicks });
      dialoguesByTrack.set(entry.trackId, list);
    }
    for (const rule of schedule.ducking) {
      const node = trackNodes.get(rule.musicTrackId);
      if (!node) continue;
      const base = schedule.trackGains[rule.musicTrackId] ?? 1;
      const knots = duckingKnots(
        0,
        schedule.durationTicks,
        dialoguesByTrack.get(rule.sourceTrackId) ?? [],
        rule,
      );
      node.gain.cancelScheduledValues(0);
      emitGainKnots(
        node.gain,
        knots.map((knot) => ({ atSec: knot.atTicks / TICKS_PER_SECOND, gain: base * knot.gain })),
      );
    }
  }
  const cache = new Map<string, OfflineRenderedBuffer>();
  let scheduled = 0;
  for (const entry of audible) {
    try {
      const assetId = entry.assetId as string;
      let buffer = cache.get(assetId);
      if (!buffer) {
        const bytes = await readBytes(assetId);
        buffer = await decodeAudio(assetId, bytes.slice(0));
        cache.set(assetId, buffer);
      }
      const trackNode = trackNodes.get(entry.trackId);
      if (!trackNode) {
        skipped.push({ clipId: entry.clipId, reason: "no-lane" });
        continue;
      }
      if (entry.timeMap?.freeze === true) {
        skipped.push({ clipId: entry.clipId, reason: "frozen" });
        continue;
      }
      const clipGain = context.createGain();
      const startSec = entry.startTicks / TICKS_PER_SECOND;
      const endSec = (entry.startTicks + entry.durationTicks) / TICKS_PER_SECOND;
      // Mission 20 — gate knots multiply into the clip automation (same
      // follower math as live; buffers without channel access render dry).
      let gate: Array<{ relTicks: number; gain: number }> = [];
      try {
        const channel = buffer.getChannelData(0);
        if (entry.audioFx?.gate && channel && channel.length > 0) {
          gate = gateKnotsFromPcm(
            channel,
            buffer.sampleRate,
            entry.sourceInTicks,
            effectiveRate(entry.speed, entry.audioFx.pitchSt),
            entry.durationTicks,
            0,
            entry.audioFx.gate,
          );
        }
      } catch {
        gate = [];
      }
      automationFor(clipGain.gain, entry, startSec, endSec, gate);
      insertEntryFx(context, startSec, entry.audioFx, clipGain, trackNode);
      // Mission 16 — shared piece scheduler (identical calls to the live
      // engine, fromRel = 0 for full-timeline renders). Pitch composes into
      // the rate (varispeed); remap pieces keep timeline rates (v1 limit).
      const result = scheduleAudioPieces(
        {
          createBufferSource: () => context.createBufferSource(),
          ...(typeof context.createBuffer === "function"
            ? { createBuffer: context.createBuffer.bind(context) }
            : {}),
        },
        {
          sourceIn: entry.sourceInTicks,
          speed: effectiveRate(entry.speed, entry.audioFx?.pitchSt),
          duration: entry.durationTicks,
          ...(entry.timeMap !== undefined ? { timeMap: entry.timeMap } : {}),
        },
        buffer,
        clipGain,
        { clipStartCtx: startSec, fromRelTicks: 0, destination: trackNode },
      );
      for (const reason of result.skipped) {
        skipped.push({ clipId: entry.clipId, reason });
      }
      if (result.sources.length > 0) scheduled += 1;
      else if (result.skipped.length === 0) {
        skipped.push({ clipId: entry.clipId, reason: "no-audible-piece" });
      }
    } catch (error) {
      skipped.push({
        clipId: entry.clipId,
        reason: error instanceof Error ? error.message : String(error),
      });
    }
  }
  if (scheduled === 0) return { pcm: null, scheduled: 0, skipped };
  const pcm = await context.startRendering();
  return { pcm, scheduled, skipped };
}

// ---------------------------------------------------------------------------
// PCM → encoder chunks
// ---------------------------------------------------------------------------

export interface PcmAudioChunk {
  /** One Float32Array per channel (f32-planar), exactly `frames` long. */
  planes: Float32Array[];
  frames: number;
  /** Presentation timestamp (microseconds, export timeline). */
  timestampUs: number;
  durationUs: number;
}

/**
 * Slice rendered PCM into fixed-size AAC frames. The tail is silence-padded
 * so every chunk is exactly `framesPerChunk` — encoders require it, and the
 * muxer derives the audio duration from chunk timestamps + durations.
 */
export function pcmToAudioChunks(
  channels: Float32Array[],
  sampleRate: number,
  framesPerChunk = AAC_FRAMES_PER_CHUNK,
): PcmAudioChunk[] {
  if (channels.length === 0 || framesPerChunk <= 0) return [];
  const frames = Math.max(...channels.map((c) => c.length));
  if (!Number.isFinite(frames) || frames <= 0) return [];
  const chunks: PcmAudioChunk[] = [];
  for (let at = 0; at < frames; at += framesPerChunk) {
    const planes = channels.map((channel) => {
      const out = new Float32Array(framesPerChunk);
      out.set(channel.subarray(at, Math.min(frames, at + framesPerChunk)));
      return out;
    });
    chunks.push({
      planes,
      frames: framesPerChunk,
      timestampUs: Math.round((at / sampleRate) * 1_000_000),
      durationUs: Math.round((framesPerChunk / sampleRate) * 1_000_000),
    });
  }
  return chunks;
}

export function renderedBufferToChannels(buffer: OfflineRenderedBuffer): Float32Array[] {
  const out: Float32Array[] = [];
  for (let ch = 0; ch < buffer.numberOfChannels; ch++) {
    out.push(buffer.getChannelData(ch));
  }
  return out;
}

