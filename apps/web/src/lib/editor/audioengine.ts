/**
 * Mission 12 — real-time audio engine (Web Audio graph).
 *
 * Replaces the permanently-muted preview with audible playback:
 * source(clip) → clipGain (volume + fade automation) → trackGain
 * (mute/solo) → master (volume + analyser meter) → destination.
 *
 * Design notes:
 * - Framework-free and zero-dep. All browser APIs go through injectable
 *   seams (`createContext`, `readBytes`, `getHash`), so unit tests run in
 *   Node against a fake context with a manual clock.
 * - The audio clock is the master during playback: `getPlayheadTicks()`
 *   derives the playhead from `ctx.currentTime`, so drift cannot accumulate
 *   unnoticed (see the 30-second drift test).
 * - `resolveMix()` is pure scheduling math (mute/solo matrices, fade windows,
 *   speed mapping); the engine only realizes it. Waveform code (`audio.ts`)
 *   is untouched — decoded buffers live in a separate bounded cache here.
 * - No EQ/compression/noise-reduction: the per-clip/per-track gain staging
 *   below is the insertion point for those nodes later.
 */
import { getAssetRecord, readAssetBytes } from "./assets.ts";
import {
  duckingKnots,
  effectiveRate,
  emitGainKnots,
  gainKnots,
  gateKnotsFromPcm,
  measureLoudness,
  mergeKnotGains,
} from "./audiodsp.ts";
import { getAllTracks } from "./project.ts";
import { scheduleAudioPieces } from "./timemap.ts";
import {
  TICKS_PER_SECOND,
  type AudioFx,
  type ClipTimeMap,
  type MediaTicks,
  type Project,
} from "./types.ts";

// ---------------------------------------------------------------------------
// Minimal Web Audio surface (structural: real nodes satisfy these types)
// ---------------------------------------------------------------------------

export interface AudioParamLike {
  value: number;
  setValueAtTime(value: number, time: number): void;
  linearRampToValueAtTime(value: number, time: number): void;
  setTargetAtTime(value: number, time: number, tau: number): void;
  cancelScheduledValues(time: number): void;
}

export interface AudioSourceLike {
  playbackRate: AudioParamLike;
  connect(destination: GainNodeLike | unknown): void;
  disconnect(): void;
  start(when?: number, offset?: number, duration?: number): void;
  stop(when?: number): void;
}

export interface GainNodeLike {
  gain: AudioParamLike;
  connect(destination: GainNodeLike | AnalyserNodeLike | unknown): void;
  disconnect(): void;
}

export interface BiquadFilterNodeLike {
  type: string;
  frequency: AudioParamLike;
  Q: AudioParamLike;
  gain: AudioParamLike;
  connect(destination: GainNodeLike | BiquadFilterNodeLike | unknown): void;
  disconnect(): void;
}

export interface DynamicsCompressorNodeLike {
  threshold: AudioParamLike;
  knee: AudioParamLike;
  ratio: AudioParamLike;
  attack: AudioParamLike;
  release: AudioParamLike;
  connect(destination: GainNodeLike | unknown): void;
  disconnect(): void;
}

export interface AnalyserNodeLike {
  fftSize: number;
  getFloatTimeDomainData(array: Float32Array): void;
  connect(destination: unknown): void;
  disconnect(): void;
}

export interface DecodedAudioBuffer {
  duration: number;
  sampleRate: number;
  numberOfChannels: number;
  /** Length in samples (native buffers; derived otherwise). */
  length?: number;
  /** PCM access (native buffers; needed only for reversed playback). */
  getChannelData?: (channel: number) => Float32Array;
}

export interface AudioContextLike {
  readonly currentTime: number;
  readonly sampleRate: number;
  readonly destination: unknown;
  readonly state: string;
  decodeAudioData(data: ArrayBuffer): Promise<DecodedAudioBuffer>;
  createBufferSource(): AudioSourceLike;
  createGain(): GainNodeLike;
  createAnalyser(): AnalyserNodeLike;
  /** Absent on older implementations → EQ stage is skipped (dry). */
  createBiquadFilter?: () => BiquadFilterNodeLike;
  /** Absent on older implementations → compressor stage is skipped (dry). */
  createDynamicsCompressor?: () => DynamicsCompressorNodeLike;
  /** Needed only for reversed playback (absent → those pieces skip). */
  createBuffer?: (channels: number, length: number, sampleRate: number) => DecodedAudioBuffer;
  suspend(): Promise<void> | void;
  resume(): Promise<void> | void;
  close(): Promise<void> | void;
}

// ---------------------------------------------------------------------------
// Pure mix resolution
// ---------------------------------------------------------------------------

export interface MixClip {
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
  /** Resolved lane gain: 0 when muted or solo-excluded, else 1. */
  trackGain: number;
  /** Mission 16 — time mapping (freeze/reverse/ramps/remap). */
  timeMap?: ClipTimeMap;
  /** Mission 20 — clip processing chain (deep copy; absent = dry). */
  audioFx?: AudioFx;
}

/** Resolved sidechain rule: a music lane ducked by a dialogue lane. */
export interface DuckRule {
  musicTrackId: string;
  sourceTrackId: string;
  depthDb: number;
  attackTicks: number;
  releaseTicks: number;
}

export interface EngineMix {
  fromTicks: MediaTicks;
  clips: MixClip[];
  trackGains: Record<string, number>;
  /** Mission 20 — active sidechain rules (audible sources only). */
  ducking: DuckRule[];
}

/** Deep-copy an AudioFx chain (mixes never alias project state). */
export function cloneAudioFx(fx: AudioFx | undefined): AudioFx | undefined {
  if (!fx) return undefined;
  return JSON.parse(JSON.stringify(fx)) as AudioFx;
}

/**
 * Schedule-ready mix for playback from `fromTicks`. Mute/solo resolve here
 * with the same per-group solo rule as timeline evaluation (audio group only:
 * a video solo never silences audio). Fades ride along raw; the engine
 * clamps them to each clip's audible window. Clips ending at/before `from`
 * are excluded (nothing to schedule). Ducking rules resolve to audible,
 * existing, non-self sources only — dangling references never duck.
 */
export function resolveMix(project: Project, fromTicks: MediaTicks): EngineMix {
  const audioTracks = getAllTracks(project.tracks).filter((t) => t.kind === "audio");
  const anySolo = audioTracks.some((t) => t.solo === true);
  const trackGains: Record<string, number> = {};
  for (const track of audioTracks) {
    trackGains[track.id] = !track.muted && (!anySolo || track.solo === true) ? 1 : 0;
  }
  const clips: MixClip[] = [];
  for (const track of audioTracks) {
    for (const clip of track.clips) {
      if (clip.start + clip.duration <= fromTicks) continue;
      clips.push({
        clipId: clip.id,
        trackId: track.id,
        assetId: clip.assetId,
        volume: clip.volume,
        speed: clip.speed,
        startTicks: clip.start,
        durationTicks: clip.duration,
        sourceInTicks: clip.sourceIn,
        fadeInTicks: clip.fadeInTicks ?? 0,
        fadeOutTicks: clip.fadeOutTicks ?? 0,
        trackGain: trackGains[track.id] ?? 1,
        ...(clip.timeMap !== undefined ? { timeMap: clip.timeMap } : {}),
        ...(clip.audioFx !== undefined ? { audioFx: cloneAudioFx(clip.audioFx) } : {}),
      });
    }
  }
  clips.sort((a, b) => a.startTicks - b.startTicks);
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
  return { fromTicks, clips, trackGains, ducking };
}

// ---------------------------------------------------------------------------
// Shared automation emitters (live + offline call the same shapes)
// ---------------------------------------------------------------------------

export { emitGainKnots } from "./audiodsp.ts";

// ---------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------

export type EngineStatus = "stopped" | "playing" | "paused" | "unsupported";

export interface EnginePlayReport {
  scheduled: number;
  skipped: Array<{ clipId: string; reason: string }>;
  startCtxTime: number;
  fromTicks: MediaTicks;
}

export interface EngineDeps {
  createContext?: () => AudioContextLike;
  readBytes?: (assetId: string) => Promise<ArrayBuffer>;
  getHash?: (assetId: string) => Promise<string>;
  /** Seconds of scheduling lookahead (default 0.06). */
  lookaheadSec?: number;
  /** Decoded-buffer cache bound (default 5 entries). */
  bufferCacheCap?: number;
  /** FFT size for the master analyser (default 2048). */
  analyserFftSize?: number;
}

/** Decoded-buffer cache bound (entries). */
export const BUFFER_CACHE_CAP = 5;

function defaultCreateContext(): AudioContextLike {
  const g = globalThis as unknown as {
    AudioContext?: new () => AudioContextLike;
    webkitAudioContext?: new () => AudioContextLike;
  };
  const Ctor = g.AudioContext ?? g.webkitAudioContext;
  if (typeof Ctor !== "function") throw new Error("no AudioContext in this environment");
  return new Ctor();
}

async function defaultGetHash(assetId: string): Promise<string> {
  try {
    return (await getAssetRecord(assetId))?.hash ?? "";
  } catch {
    return "";
  }
}

interface CachedBuffer {
  buffer: DecodedAudioBuffer;
  hash: string;
}

interface LiveClipNodes {
  source: AudioSourceLike;
  clipGain: GainNodeLike;
}

export function createAudioEngine(deps: EngineDeps = {}) {
  const createContext = deps.createContext ?? defaultCreateContext;
  const readBytes = deps.readBytes ?? readAssetBytes;
  const getHash = deps.getHash ?? defaultGetHash;
  const lookaheadSec = deps.lookaheadSec ?? 0.06;
  const bufferCap = Math.max(1, Math.floor(deps.bufferCacheCap ?? BUFFER_CACHE_CAP));
  const fftSize = deps.analyserFftSize ?? 2048;

  let ctx: AudioContextLike | null = null;
  let status: EngineStatus = "stopped";
  let master: GainNodeLike | null = null;
  let analyser: AnalyserNodeLike | null = null;
  let masterVolume = 1;
  let startCtxTime = 0;
  let startTicks = 0;
  let liveSources: AudioSourceLike[] = [];
  let liveClipNodes = new Map<string, LiveClipNodes>();
  let liveTrackNodes = new Map<string, GainNodeLike>();
  const bufferCache = new Map<string, CachedBuffer>();
  const meterArray = new Float32Array(fftSize);

  function ensureContext(): AudioContextLike {
    if (ctx) return ctx;
    try {
      ctx = createContext();
    } catch (error) {
      status = "unsupported";
      throw new Error(
        `audio preview unavailable: ${error instanceof Error ? error.message : String(error)}`,
      );
    }
    return ctx;
  }

  function teardownSources(): void {
    for (const source of liveSources) {
      try {
        source.stop();
      } catch {
        // Already stopped/never started — ignore.
      }
      try {
        source.disconnect();
      } catch {
        // Ignore.
      }
    }
    liveSources = [];
    liveClipNodes = new Map();
    liveTrackNodes = new Map();
    try {
      master?.disconnect();
    } catch {
      // Ignore.
    }
    try {
      analyser?.disconnect();
    } catch {
      // Ignore.
    }
    master = null;
    analyser = null;
  }

  function stopInternal(): void {
    teardownSources();
    status = "stopped";
  }

  async function decodeBuffer(assetId: string, hash: string): Promise<DecodedAudioBuffer> {
    const key = `${assetId}:${hash}`;
    const hit = bufferCache.get(key);
    if (hit) {
      bufferCache.delete(key);
      bufferCache.set(key, hit);
      return hit.buffer;
    }
    const context = ensureContext();
    const bytes = await readBytes(assetId);
    // decodeAudioData detaches its input: hand it a private copy.
    const buffer = await context.decodeAudioData(bytes.slice(0));
    bufferCache.set(key, { buffer, hash });
    while (bufferCache.size > bufferCap) {
      const oldest = bufferCache.keys().next();
      if (oldest.done) break;
      bufferCache.delete(oldest.value);
    }
    return buffer;
  }

  function scheduleClip(
    t0: number,
    fromTicks: MediaTicks,
    clip: MixClip,
    clipGain: GainNodeLike,
    gateKnots: ReadonlyArray<{ relTicks: number; gain: number }> = [],
  ): void {
    // Mission 20 — one knot series for volume × fades × envelope × norm,
    // multiplied with the gate series: mid-clip resumes sample the same
    // curve the full play would follow (no special cases).
    const fromRel = Math.max(0, fromTicks - clip.startTicks);
    const base = gainKnots(
      {
        volume: clip.volume,
        fadeInTicks: clip.fadeInTicks,
        fadeOutTicks: clip.fadeOutTicks,
        durationTicks: clip.durationTicks,
        ...(clip.audioFx?.envelope !== undefined ? { envelope: clip.audioFx.envelope } : {}),
        ...(clip.audioFx?.normGainDb !== undefined ? { normGainDb: clip.audioFx.normGainDb } : {}),
      },
      fromRel,
    );
    const merged = mergeKnotGains(base, gateKnots);
    const gain = clipGain.gain;
    gain.cancelScheduledValues(t0);
    emitGainKnots(
      gain,
      merged.map((knot) => ({
        atSec: t0 + (clip.startTicks + knot.relTicks - fromTicks) / TICKS_PER_SECOND,
        gain: knot.gain,
      })),
    );
  }

  /**
   * Insert EQ + compressor nodes between `head` and `trackNode` (only for
   * active stages; missing node factories render dry). Returns the node the
   * caller should treat as the chain head (unchanged when dry).
   */
  function insertClipFx(
    context: AudioContextLike,
    t0: number,
    fx: AudioFx | undefined,
    head: GainNodeLike,
    trackNode: GainNodeLike,
  ): { head: GainNodeLike | BiquadFilterNodeLike | DynamicsCompressorNodeLike | unknown; stages: string[] } {
    const stages: string[] = [];
    let current: GainNodeLike | BiquadFilterNodeLike | DynamicsCompressorNodeLike | unknown = head;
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
          node.frequency.setValueAtTime(band.freq, t0);
          node.Q.setValueAtTime(band.q, t0);
          node.gain.setValueAtTime(band.db, t0);
          (current as GainNodeLike).connect(node as unknown as GainNodeLike);
          current = node;
          stages.push(`eq-${band.kind}`);
        } catch {
          // A failing band must not break the chain; stay on `current`.
        }
      }
    }
    const comp = fx?.comp;
    if (comp && typeof context.createDynamicsCompressor === "function") {
      try {
        const node = context.createDynamicsCompressor();
        node.threshold.setValueAtTime(comp.thresholdDb, t0);
        node.knee.setValueAtTime(comp.kneeDb ?? 0, t0);
        node.ratio.setValueAtTime(comp.ratio, t0);
        node.attack.setValueAtTime(Math.max(0, comp.attackMs) / 1000, t0);
        node.release.setValueAtTime(Math.max(0.001, comp.releaseMs) / 1000, t0);
        (current as GainNodeLike).connect(node as unknown as GainNodeLike);
        current = node;
        stages.push("comp");
      } catch {
        // Stay on `current`.
      }
    }
    (current as GainNodeLike).connect(trackNode);
    return { head: current, stages };
  }

  /** Mission 20 — sidechain ducking on track gains (same knots offline). */
  function scheduleDucking(
    t0: number,
    mix: EngineMix,
    trackNodes: Map<string, GainNodeLike>,
  ): void {
    if (mix.ducking.length === 0) return;
    let mixEnd = mix.fromTicks;
    for (const clip of mix.clips) {
      mixEnd = Math.max(mixEnd, clip.startTicks + clip.durationTicks);
    }
    for (const rule of mix.ducking) {
      const node = trackNodes.get(rule.musicTrackId);
      if (!node) continue;
      const base = mix.trackGains[rule.musicTrackId] ?? 1;
      const dialogues = mix.clips
        .filter((c) => c.trackId === rule.sourceTrackId)
        .map((c) => ({ start: c.startTicks, end: c.startTicks + c.durationTicks }));
      const knots = duckingKnots(mix.fromTicks, mixEnd, dialogues, rule);
      const gain = node.gain;
      gain.cancelScheduledValues(t0);
      emitGainKnots(
        gain,
        knots.map((knot) => ({
          atSec: t0 + (knot.atTicks - mix.fromTicks) / TICKS_PER_SECOND,
          gain: base * knot.gain,
        })),
      );
    }
  }

  async function play(mix: EngineMix): Promise<EnginePlayReport> {
    stopInternal();
    const context = ensureContext();
    master = context.createGain();
    analyser = context.createAnalyser();
    analyser.fftSize = fftSize;
    master.connect(analyser);
    analyser.connect(context.destination);
    master.gain.setValueAtTime(masterVolume, context.currentTime);

    const t0 = context.currentTime + Math.max(0, lookaheadSec);
    const report: EnginePlayReport = { scheduled: 0, skipped: [], startCtxTime: t0, fromTicks: mix.fromTicks };

    // One track-gain node per lane so mute/solo stay live-adjustable.
    const trackNodes = new Map<string, GainNodeLike>();
    for (const trackId of Object.keys(mix.trackGains)) {
      const node = context.createGain();
      node.gain.setValueAtTime(mix.trackGains[trackId] ?? 1, t0);
      node.connect(master);
      trackNodes.set(trackId, node);
    }

    for (const clip of mix.clips) {
      try {
        if (!clip.assetId) {
          report.skipped.push({ clipId: clip.clipId, reason: "no-bytes" });
          continue;
        }
        if (!Number.isFinite(clip.speed) || clip.speed <= 0) {
          report.skipped.push({ clipId: clip.clipId, reason: "bad-speed" });
          continue;
        }
        const hash = await getHash(clip.assetId);
        const buffer = await decodeBuffer(clip.assetId, hash);
        const trackNode = trackNodes.get(clip.trackId);
        if (!trackNode) {
          report.skipped.push({ clipId: clip.clipId, reason: "no-lane" });
          continue;
        }
        // Mission 16 — one shared piece scheduler (freeze / reverse / speed
        // ramps / remapping); plain clips produce the exact legacy call.
        if (clip.timeMap?.freeze === true) {
          report.skipped.push({ clipId: clip.clipId, reason: "frozen" });
          continue;
        }
        const clipGain = context.createGain();
        const fromRelTicks = Math.max(0, mix.fromTicks - clip.startTicks);
        const fx = clip.audioFx;
        const rate = effectiveRate(clip.speed, fx?.pitchSt);
        // Gate knots from decoded PCM (linear source mapping; guarded —
        // buffers without channel access simply render dry).
        let gate: Array<{ relTicks: number; gain: number }> = [];
        try {
          const channel = buffer.getChannelData?.(0);
          if (fx?.gate && channel && channel.length > 0) {
            gate = gateKnotsFromPcm(
              channel,
              buffer.sampleRate,
              clip.sourceInTicks,
              rate,
              clip.durationTicks,
              fromRelTicks,
              fx.gate,
            );
          }
        } catch {
          gate = [];
        }
        scheduleClip(t0, mix.fromTicks, clip, clipGain, gate);
        const { stages } = insertClipFx(context, t0, fx, clipGain, trackNode);
        void stages;
        const clipStartCtx = t0 + Math.max(0, clip.startTicks - mix.fromTicks) / TICKS_PER_SECOND;
        const scheduledPieces = scheduleAudioPieces(
          {
            createBufferSource: () => context.createBufferSource(),
            ...(typeof context.createBuffer === "function"
              ? { createBuffer: context.createBuffer.bind(context) }
              : {}),
          },
          {
            sourceIn: clip.sourceInTicks,
            speed: rate,
            duration: clip.durationTicks,
            ...(clip.timeMap !== undefined ? { timeMap: clip.timeMap } : {}),
          },
          buffer,
          clipGain,
          {
            clipStartCtx,
            fromRelTicks,
            destination: trackNode,
          },
        );
        if (scheduledPieces.sources.length === 0) {
          for (const reason of scheduledPieces.skipped) {
            report.skipped.push({ clipId: clip.clipId, reason });
          }
          if (scheduledPieces.skipped.length === 0) {
            report.skipped.push({ clipId: clip.clipId, reason: "no-audible-piece" });
          }
          continue;
        }
        for (const reason of scheduledPieces.skipped) {
          report.skipped.push({ clipId: clip.clipId, reason });
        }
        liveSources.push(...(scheduledPieces.sources as unknown as AudioSourceLike[]));
        liveClipNodes.set(clip.clipId, {
          source: scheduledPieces.sources[0] as unknown as AudioSourceLike,
          clipGain,
        });
        report.scheduled += 1;
      } catch (error) {
        report.skipped.push({
          clipId: clip.clipId,
          reason: error instanceof Error ? error.message : String(error),
        });
      }
    }
    // Mission 20 — sidechain ducking on track gains (same knots offline).
    scheduleDucking(t0, mix, trackNodes);
    liveTrackNodes = trackNodes;
    startCtxTime = t0;
    startTicks = mix.fromTicks;
    status = "playing";
    try {
      if (context.state === "suspended") await context.resume();
    } catch {
      // Autoplay policy: the graph is scheduled; first gesture resumes.
    }
    return report;
  }

  return {
    play,
    /** Freeze the clock (pause); `resume()` continues the same graph. */
    async pause(): Promise<void> {
      if (status !== "playing" || !ctx) return;
      try {
        await ctx.suspend();
      } finally {
        status = "paused";
      }
    },
    /** Continue a paused graph. */
    async resume(): Promise<void> {
      if (status !== "paused" || !ctx) return;
      try {
        await ctx.resume();
      } finally {
        status = "playing";
      }
    },
    /** Tear down sources; the context (and its clock) is retained. */
    stop(): void {
      stopInternal();
    },
    /** Audio-clock playhead in ticks, or null when not playing. */
    getPlayheadTicks(): MediaTicks | null {
      if (status !== "playing" || !ctx) return null;
      return Math.round(startTicks + (ctx.currentTime - startCtxTime) * TICKS_PER_SECOND);
    },
    /** Master RMS level 0..1 (0 when inactive/unsupported). */
    getMasterLevel(): number {
      if (status !== "playing" || !analyser) return 0;
      try {
        analyser.getFloatTimeDomainData(meterArray);
      } catch {
        return 0;
      }
      let sum = 0;
      for (let i = 0; i < meterArray.length; i++) sum += meterArray[i] * meterArray[i];
      const rms = Math.sqrt(sum / Math.max(1, meterArray.length));
      return Math.min(1, Math.max(0, rms));
    },
    /**
     * Mission 20 — loudness of the current analyser block (null when idle).
     * Same `measureLoudness` math the export mixdown reports, so the meter
     * and the rendered file agree by construction.
     */
    getLoudness(): { peakDbFS: number; rmsDbFS: number; momentaryLufs: number } | null {
      if (status !== "playing" || !analyser || !ctx) return null;
      try {
        analyser.getFloatTimeDomainData(meterArray);
      } catch {
        return null;
      }
      return measureLoudness(new Float32Array(meterArray), ctx.sampleRate);
    },
    getStatus(): EngineStatus {
      return status;
    },
    /** Live track/clip gain refresh (mute/solo/volume) without restarting. */
    applyMix(mix: EngineMix): { tracks: number; clips: number } {
      if (!ctx || (status !== "playing" && status !== "paused")) return { tracks: 0, clips: 0 };
      let tracks = 0;
      let clips = 0;
      const now = ctx.currentTime;
      const nowTicks = Math.round(startTicks + (now - startCtxTime) * TICKS_PER_SECOND);
      let mixEnd = nowTicks;
      for (const clip of mix.clips) {
        mixEnd = Math.max(mixEnd, clip.startTicks + clip.durationTicks);
      }
      for (const trackId of Object.keys(mix.trackGains)) {
        const node = liveTrackNodes.get(trackId);
        if (!node) continue;
        const base = mix.trackGains[trackId] ?? 1;
        const rule = mix.ducking.find((r) => r.musicTrackId === trackId);
        if (!rule) {
          node.gain.setTargetAtTime(base, now, 0.015);
        } else {
          // Re-resolve ducking from now: cancel stale ramps, hold the
          // current ducked value, then continue future knots only.
          const dialogues = mix.clips
            .filter((c) => c.trackId === rule.sourceTrackId)
            .map((c) => ({ start: c.startTicks, end: c.startTicks + c.durationTicks }));
          const knots = duckingKnots(nowTicks, mixEnd, dialogues, rule).filter(
            (knot) => knot.atTicks >= nowTicks,
          );
          node.gain.cancelScheduledValues(now);
          emitGainKnots(
            node.gain,
            knots.map((knot) => ({
              atSec: now + (knot.atTicks - nowTicks) / TICKS_PER_SECOND,
              gain: base * knot.gain,
            })),
          );
        }
        tracks += 1;
      }
      const volumes = new Map(mix.clips.map((c) => [c.clipId, c.volume] as const));
      for (const [clipId, nodes] of liveClipNodes) {
        const volume = volumes.get(clipId);
        if (volume === undefined) continue;
        nodes.clipGain.gain.setTargetAtTime(volume, now, 0.015);
        clips += 1;
      }
      return { tracks, clips };
    },
    setMasterVolume(volume: number): void {
      masterVolume = Math.min(2, Math.max(0, volume));
      if (master && ctx && (status === "playing" || status === "paused")) {
        master.gain.setTargetAtTime(masterVolume, ctx.currentTime, 0.015);
      }
    },
    /** Drop cached buffers except the given ids (relink hygiene). */
    pruneBuffers(keepIds?: Set<string>): void {
      if (!keepIds) {
        bufferCache.clear();
        return;
      }
      for (const key of [...bufferCache.keys()]) {
        const id = key.slice(0, key.lastIndexOf(":"));
        if (!keepIds.has(id)) bufferCache.delete(key);
      }
    },
    bufferCacheSize(): number {
      return bufferCache.size;
    },
    /** Release the context entirely (teardown). */
    async dispose(): Promise<void> {
      stopInternal();
      bufferCache.clear();
      if (ctx) {
        const closing = ctx;
        ctx = null;
        try {
          await closing.close();
        } catch {
          // Ignore.
        }
      }
    },
    /** Test hook: recorded automation calls on live gain nodes. */
    __getLiveGainsForTests(): {
      clips: Array<{ clipId: string; calls: Array<{ method: string; args: number[] }> }>;
      tracks: Array<{ trackId: string; calls: Array<{ method: string; args: number[] }> }>;
    } {
      const grab = (param: AudioParamLike & { calls?: Array<{ method: string; args: number[] }> }) =>
        Array.isArray(param.calls) ? [...param.calls] : [];
      return {
        clips: [...liveClipNodes.entries()].map(([clipId, nodes]) => ({
          clipId,
          calls: grab(nodes.clipGain.gain),
        })),
        tracks: [...liveTrackNodes.entries()].map(([trackId, node]) => ({
          trackId,
          calls: grab(node.gain),
        })),
      };
    },
  };
}

export type AudioEngine = ReturnType<typeof createAudioEngine>;

/** App-wide engine singleton (UI layer owns its lifecycle). */
export const audioEngine = createAudioEngine();

/**
 * Keep the engine glued after an external seek while it is playing:
 * restart the mix at the new position, or leave the math fallback running
 * when nothing audible remains. Callers (sliders, step buttons, arrow keys)
 * invoke this right after moving the playhead.
 */
export async function resyncEngineAfterSeek(
  engine: AudioEngine,
  project: Project,
  ticks: number,
): Promise<void> {
  if (engine.getStatus() !== "playing") return;
  try {
    engine.stop();
  } catch {
    // Continue to a fresh start below.
  }
  const mix = resolveMix(project, Math.round(ticks));
  // Always restart (even with nothing schedulable): the engine clock keeps
  // running silently, so the playhead never stalls in quiet regions.
  try {
    const report = await engine.play(mix);
    if (report.scheduled === 0) {
      // Silent stretch: clock runs, meter idles — nothing to surface.
    }
  } catch {
    try {
      engine.stop();
    } catch {
      // Math fallback continues; the start error already surfaced upstream.
    }
  }
}
