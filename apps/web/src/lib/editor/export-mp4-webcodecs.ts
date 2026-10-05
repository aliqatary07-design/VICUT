/**
 * Mission 15 — WebCodecs MP4 backend (H.264 + AAC, frame-exact).
 *
 * Pipeline per export: resolve each output frame from the plan
 * (`resolveRenderFrame`, same semantics as preview) → composite real pixels
 * (`paintCompositedFrame`) → `VideoEncoder` (avc) → mux; rendered offline
 * PCM (`renderOfflineMix`) → `AudioEncoder` (aac) → mux; `mp4-muxer`
 * finalizes a fast-start MP4 Blob.
 *
 * All browser constructors go through `WebCodecsDeps` (structural `...Like`
 * interfaces), so Node tests drive the whole pipeline — frame accounting,
 * timestamps, keyframe cadence, audio chunking, cancel, errors — against
 * fakes, while the real mp4-muxer path is covered by `export-mp4.test.ts`.
 */
import { ArrayBufferTarget, Muxer } from "mp4-muxer";
import { exportFrameTicks, Mp4ExportCancelled, Mp4ExportError, type Mp4ExportProgress, type Mp4ExportStats, type Mp4OutputSpec } from "./export-mp4.ts";
import {
  paintCompositedFrame,
  type PaintSourceResolver,
  type ScratchFactory,
} from "./export-painter.ts";
import { pcmToAudioChunks, renderedBufferToChannels, type OfflineRenderedBuffer } from "./export-audio.ts";
import type { RenderPlan } from "./export.ts";
import { resolveRenderFrame } from "./renderer.ts";

// ---------------------------------------------------------------------------
// Injectable constructor surface (structural: natives satisfy these)
// ---------------------------------------------------------------------------

export interface EncoderOutputInit {
  output: (chunk: unknown, meta: unknown) => void;
  error: (error: unknown) => void;
}

export interface EncoderInstanceLike {
  configure(config: Record<string, unknown>): void;
  encode(frame: unknown, options?: { keyFrame?: boolean }): void;
  flush(): Promise<void>;
  close(): void;
}

export interface EncoderCtorLike {
  new (init: EncoderOutputInit): EncoderInstanceLike;
  isConfigSupported?: (config: Record<string, unknown>) => Promise<{ supported: boolean }>;
}

export interface VideoFrameCtorLike {
  new (canvas: unknown, init: { timestamp: number; duration: number }): { close(): void };
}

export interface AudioDataCtorLike {
  new (init: {
    format: string;
    sampleRate: number;
    numberOfFrames: number;
    numberOfChannels: number;
    timestamp: number;
    data: Uint8Array;
  }): { close(): void };
}

export interface MuxerInstanceLike {
  addVideoChunk(chunk: unknown, meta?: unknown): void;
  addAudioChunk(chunk: unknown, meta?: unknown): void;
  finalize(): void;
}

export interface MuxerCtorLike {
  new (options: {
    target: unknown;
    video?: unknown;
    audio?: unknown;
    fastStart: unknown;
  }): MuxerInstanceLike;
}

export interface MuxerTargetCtorLike {
  new (): { buffer: ArrayBuffer };
}

export interface CanvasFactory {
  createCanvas(
    width: number,
    height: number,
  ): { canvas: unknown; ctx: CanvasRenderingContext2D };
}

export interface WebCodecsDeps {
  VideoEncoder?: EncoderCtorLike;
  AudioEncoder?: EncoderCtorLike;
  VideoFrame?: VideoFrameCtorLike;
  AudioData?: AudioDataCtorLike;
  Muxer?: MuxerCtorLike;
  Target?: MuxerTargetCtorLike;
  canvas?: CanvasFactory;
  yieldFn?: () => Promise<void> | void;
}

export interface WebCodecsExportInput {
  plan: RenderPlan;
  spec: Mp4OutputSpec;
  resolver: PaintSourceResolver;
  /** Offline-rendered mix (null = video-only export). */
  pcm: OfflineRenderedBuffer | null;
  signal?: AbortSignal;
  onProgress?: (progress: Mp4ExportProgress) => void;
  /** Force a keyframe every N frames (default: every 2s of output). */
  keyframeIntervalFrames?: number;
  /** Scratch canvases for the pixel pipeline (defaults to documents). */
  scratch?: ScratchFactory;
}

function defaultCanvasFactory(): CanvasFactory {
  return {
    createCanvas(width: number, height: number) {
      if (typeof document === "undefined") throw new Error("canvas export needs a browser");
      const canvas = document.createElement("canvas");
      canvas.width = width;
      canvas.height = height;
      const ctx = canvas.getContext("2d", { alpha: false });
      if (!ctx) throw new Error("2d canvas unavailable");
      return { canvas, ctx };
    },
  };
}

function readGlobal(name: string): unknown {
  return (globalThis as unknown as Record<string, unknown>)[name];
}

function throwIfAborted(signal?: AbortSignal): void {
  if (signal?.aborted) throw new Mp4ExportCancelled();
}

/**
 * Run the full WebCodecs export. Throws `Mp4ExportCancelled` on
 * cancellation, `Mp4ExportError` on configuration/encode/mux failures.
 */
export async function exportMp4ViaWebCodecs(
  input: WebCodecsExportInput,
  deps: WebCodecsDeps = {},
): Promise<{ blob: Blob; stats: Mp4ExportStats }> {
  const { plan, spec, resolver, pcm } = input;
  const signal = input.signal;
  const yieldFn =
    deps.yieldFn ??
    (() => new Promise<void>((resolve) => setTimeout(resolve, 0)));
  const keyframeInterval = Math.max(
    1,
    Math.floor(input.keyframeIntervalFrames ?? Math.max(1, spec.fps * 2)),
  );
  throwIfAborted(signal);

  const VideoEncoderCtor = (deps.VideoEncoder ?? readGlobal("VideoEncoder")) as EncoderCtorLike | undefined;
  const AudioEncoderCtor = (deps.AudioEncoder ?? readGlobal("AudioEncoder")) as EncoderCtorLike | undefined;
  const VideoFrameCtor = (deps.VideoFrame ?? readGlobal("VideoFrame")) as VideoFrameCtorLike | undefined;
  const AudioDataCtor = (deps.AudioData ?? readGlobal("AudioData")) as AudioDataCtorLike | undefined;
  if (typeof VideoEncoderCtor !== "function") {
    throw new Mp4ExportError("VIDEO_UNSUPPORTED", "H.264 encoding is unavailable (no VideoEncoder)", "preparing");
  }
  if (typeof VideoFrameCtor !== "function") {
    throw new Mp4ExportError("VIDEO_UNSUPPORTED", "frame capture is unavailable (no VideoFrame)", "preparing");
  }
  const wantAudio = spec.audioEnabled && pcm !== null;
  if (wantAudio && typeof AudioEncoderCtor !== "function") {
    throw new Mp4ExportError("AUDIO_UNSUPPORTED", "AAC encoding is unavailable (no AudioEncoder)", "preparing");
  }
  if (wantAudio && typeof AudioDataCtor !== "function") {
    throw new Mp4ExportError("AUDIO_UNSUPPORTED", "audio framing is unavailable (no AudioData)", "preparing");
  }

  // Confirm codec support before configuring (fakes without the probe pass).
  const videoConfig: Record<string, unknown> = {
    codec: spec.videoCodec,
    width: spec.width,
    height: spec.height,
    bitrate: spec.videoBitsPerSecond,
    framerate: spec.fps,
    hardwareAcceleration: "prefer-hardware",
    // mp4-muxer consumes avcC descriptions — never annexb here.
    avc: { format: "avc" },
  };
  if (typeof VideoEncoderCtor.isConfigSupported === "function") {
    const support = await VideoEncoderCtor.isConfigSupported(videoConfig);
    if (!support.supported) {
      throw new Mp4ExportError(
        "VIDEO_UNSUPPORTED",
        `H.264 config rejected (${spec.width}x${spec.height}@${spec.fps})`,
        "preparing",
      );
    }
  }
  const audioChunks =
    wantAudio && pcm
      ? pcmToAudioChunks(renderedBufferToChannels(pcm), pcm.sampleRate)
      : [];
  const total = spec.totalFrames + audioChunks.length;
  const report = (done: number, phase: Mp4ExportProgress["phase"]): void => {
    try {
      input.onProgress?.({ done, total, phase });
    } catch {
      // Observer errors never fail a render.
    }
  };

  const MuxerCtor = (deps.Muxer ?? Muxer) as unknown as MuxerCtorLike;
  const TargetCtor = (deps.Target ?? ArrayBufferTarget) as unknown as MuxerTargetCtorLike;
  const target = new TargetCtor();
  const muxer = new MuxerCtor({
    target,
    video: { codec: "avc", width: spec.width, height: spec.height, frameRate: spec.fps },
    ...(wantAudio && pcm
      ? { audio: { codec: "aac", sampleRate: pcm.sampleRate, numberOfChannels: pcm.numberOfChannels } }
      : {}),
    fastStart: "in-memory",
  } as unknown as { target: unknown; video?: unknown; audio?: unknown; fastStart: unknown });

  let videoEncoder: EncoderInstanceLike | null = null;
  let audioEncoder: EncoderInstanceLike | null = null;
  try {
    videoEncoder = new VideoEncoderCtor({
      output: (chunk, meta) => muxer.addVideoChunk(chunk, meta),
      error: (error) => {
        throw new Mp4ExportError(
          "VIDEO_ENCODE",
          error instanceof Error ? error.message : String(error),
          "video",
        );
      },
    });
    try {
      videoEncoder.configure(videoConfig);
    } catch (error) {
      throw new Mp4ExportError(
        "VIDEO_CONFIG",
        error instanceof Error ? error.message : String(error),
        "preparing",
      );
    }
    if (wantAudio && pcm && AudioEncoderCtor) {
      audioEncoder = new AudioEncoderCtor({
        output: (chunk, meta) => muxer.addAudioChunk(chunk, meta),
        error: (error) => {
          throw new Mp4ExportError(
            "AUDIO_ENCODE",
            error instanceof Error ? error.message : String(error),
            "audio",
          );
        },
      });
      try {
        audioEncoder.configure({
          codec: spec.audioCodec,
          sampleRate: pcm.sampleRate,
          numberOfChannels: pcm.numberOfChannels,
          bitrate: spec.audioBitsPerSecond,
        });
      } catch (error) {
        throw new Mp4ExportError(
          "AUDIO_CONFIG",
          error instanceof Error ? error.message : String(error),
          "preparing",
        );
      }
    }

    const { canvas, ctx } = (deps.canvas ?? defaultCanvasFactory()).createCanvas(spec.width, spec.height);
    const frameUs = 1_000_000 / spec.fps;
    const ticks = exportFrameTicks(plan.durationTicks, spec.fps);
    let done = 0;
    for (let i = 0; i < ticks.length; i++) {
      throwIfAborted(signal);
      const frame = resolveRenderFrame(plan, ticks[i], i);
      await paintCompositedFrame(ctx, frame, plan, spec.width, spec.height, resolver, {
        ...(input.scratch ? { scratch: input.scratch } : {}),
      });
      const videoFrame = new VideoFrameCtor(canvas, {
        timestamp: Math.round(i * frameUs),
        duration: Math.round(frameUs),
      });
      try {
        videoEncoder.encode(videoFrame, { keyFrame: i % keyframeInterval === 0 });
      } finally {
        videoFrame.close();
      }
      done += 1;
      report(done, "video");
      if (i % 8 === 7) await yieldFn();
    }
    throwIfAborted(signal);
    await videoEncoder.flush();

    if (wantAudio && pcm && audioEncoder && AudioDataCtor) {
      for (const chunk of audioChunks) {
        throwIfAborted(signal);
        const interleaved = new Uint8Array(chunk.planes[0].length * chunk.planes.length * 4);
        const view = new DataView(interleaved.buffer);
        chunk.planes.forEach((plane, ch) => {
          for (let s = 0; s < plane.length; s++) {
            view.setFloat32((s * chunk.planes.length + ch) * 4, plane[s] ?? 0, true);
          }
        });
        const audioData = new AudioDataCtor({
          format: "f32-planar",
          sampleRate: pcm.sampleRate,
          numberOfFrames: chunk.frames,
          numberOfChannels: chunk.planes.length,
          timestamp: chunk.timestampUs,
          data: interleaved,
        });
        try {
          audioEncoder.encode(audioData);
        } finally {
          audioData.close();
        }
        done += 1;
        report(done, "audio");
        await yieldFn();
      }
      await audioEncoder.flush();
    }
    throwIfAborted(signal);
    report(done, "mux");
    muxer.finalize();
    const buffer = (target as unknown as { buffer: ArrayBuffer }).buffer;
    const blob = new Blob([buffer], { type: "video/mp4" });
    report(total, "done");
    return {
      blob,
      stats: {
        backend: "webcodecs",
        frames: spec.totalFrames,
        width: spec.width,
        height: spec.height,
        fps: spec.fps,
        durationSec: spec.durationSec,
        audioTrack: wantAudio,
        bytes: buffer.byteLength,
      },
    };
  } finally {
    try {
      videoEncoder?.close();
    } catch {
      // Ignore teardown failures.
    }
    try {
      audioEncoder?.close();
    } catch {
      // Ignore teardown failures.
    }
  }
}
