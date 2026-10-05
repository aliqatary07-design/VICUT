/**
 * Mission 15 — MediaRecorder MP4 fallback (best-effort).
 *
 * Used only when WebCodecs H.264/AAC is unavailable but the browser can mux
 * MP4 itself (`detectMp4Capabilities().mediaRecorderMp4Mime`). Unlike the
 * WebCodecs path this is NOT frame-exact — MediaRecorder timestamps by its
 * own clock while we paint frames back-to-back — but the painted pixels are
 * the same composited frames, and audio comes from the same offline mix, so
 * content matches preview; only A/V sync precision is best-effort.
 *
 * The WebM storyboard (`export-webm.ts`) stays untouched as the debug path;
 * this module is strictly the "MP4 container via platform muxer" fallback.
 */
import {
  exportFrameTicks,
  Mp4ExportCancelled,
  Mp4ExportError,
  type Mp4ExportProgress,
  type Mp4ExportStats,
  type Mp4OutputSpec,
} from "./export-mp4.ts";
import type { CanvasFactory } from "./export-mp4-webcodecs.ts";
import {
  paintCompositedFrame,
  type PaintSourceResolver,
  type ScratchFactory,
} from "./export-painter.ts";
import type { OfflineRenderedBuffer } from "./export-audio.ts";
import type { RenderPlan } from "./export.ts";
import { resolveRenderFrame } from "./renderer.ts";

export interface RecorderCtorLike {
  new (stream: unknown, options?: { mimeType?: string; videoBitsPerSecond?: number; audioBitsPerSecond?: number }): RecorderInstanceLike;
  isTypeSupported?: (mime: string) => boolean;
}

export interface RecorderInstanceLike {
  start(): void;
  stop(): void;
  ondataavailable: ((event: { data: { size: number } & Blob }) => void) | null;
  onerror: (() => void) | null;
  onstop: (() => void) | null;
}

export interface RecorderAudioGraph {
  /** Audio track source (null = video-only export). */
  stream: { getAudioTracks(): unknown[] } | null;
  start(): void;
  stop(): void;
}

export interface RecorderDeps {
  MediaRecorder?: RecorderCtorLike;
  canvas?: CanvasFactory;
  /** Build the audio side from rendered PCM (null = video-only). */
  createAudioGraph?: (pcm: OfflineRenderedBuffer) => Promise<RecorderAudioGraph | null>;
  yieldFn?: () => Promise<void> | void;
  /** Pin the mime (tests); defaults to capability detection. */
  mimeType?: string;
}

export interface RecorderExportInput {
  plan: RenderPlan;
  spec: Mp4OutputSpec;
  resolver: PaintSourceResolver;
  pcm: OfflineRenderedBuffer | null;
  mimeType: string;
  signal?: AbortSignal;
  onProgress?: (progress: Mp4ExportProgress) => void;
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
      return { canvas: canvas as unknown, ctx };
    },
  };
}

/** First supported MP4 mime, or null. Pure given the probe function. */
export function selectRecorderMime(
  isTypeSupported: ((mime: string) => boolean) | undefined,
  candidates: string[],
): string | null {
  if (typeof isTypeSupported !== "function") return null;
  for (const mime of candidates) {
    try {
      if (isTypeSupported(mime)) return mime;
    } catch {
      // Try the next candidate.
    }
  }
  return null;
}

export const RECORDER_MP4_CANDIDATES = [
  'video/mp4;codecs="avc1.640028,mp4a.40.2"',
  'video/mp4;codecs="avc1,mp4a.40.2"',
  "video/mp4",
];

/**
 * Run the MediaRecorder MP4 export. Throws `Mp4ExportCancelled` on
 * cancellation, `Mp4ExportError` on setup/recording failures.
 */
export async function exportMp4ViaRecorder(
  input: RecorderExportInput,
  deps: RecorderDeps = {},
): Promise<{ blob: Blob; stats: Mp4ExportStats }> {
  const { plan, spec, resolver, pcm } = input;
  const signal = input.signal;
  const yieldFn =
    deps.yieldFn ?? (() => new Promise<void>((resolve) => setTimeout(resolve, 0)));
  if (signal?.aborted) throw new Mp4ExportCancelled();

  const RecorderCtor = (deps.MediaRecorder ??
    (globalThis as unknown as { MediaRecorder?: RecorderCtorLike }).MediaRecorder) as
    | RecorderCtorLike
    | undefined;
  if (typeof RecorderCtor !== "function") {
    throw new Mp4ExportError("RECORDER_UNSUPPORTED", "MediaRecorder is unavailable", "preparing");
  }
  const mimeType =
    deps.mimeType ??
    selectRecorderMime(RecorderCtor.isTypeSupported?.bind(RecorderCtor), RECORDER_MP4_CANDIDATES) ??
    input.mimeType;
  if (!mimeType) {
    throw new Mp4ExportError("RECORDER_UNSUPPORTED", "no supported MP4 mime type", "preparing");
  }

  const { canvas, ctx } = (deps.canvas ?? defaultCanvasFactory()).createCanvas(spec.width, spec.height);
  const capturable = canvas as {
    captureStream?: (fps: number) => { getVideoTracks(): unknown[]; getTracks(): { stop(): void }[] };
  };
  if (typeof capturable.captureStream !== "function") {
    throw new Mp4ExportError("RECORDER_UNSUPPORTED", "canvas capture is unavailable", "preparing");
  }
  const stream = capturable.captureStream(spec.fps);
  const [videoTrack] = stream.getVideoTracks();
  const capturer = videoTrack as { requestFrame?: () => void } | undefined;
  if (!capturer || typeof capturer.requestFrame !== "function") {
    throw new Mp4ExportError(
      "RECORDER_UNSUPPORTED",
      "frame-exact capture is unsupported in this browser",
      "preparing",
    );
  }

  let audioGraph: RecorderAudioGraph | null = null;
  try {
    if (spec.audioEnabled && pcm && deps.createAudioGraph) {
      audioGraph = await deps.createAudioGraph(pcm);
    }
    if (signal?.aborted) throw new Mp4ExportCancelled();
    const combined: unknown = audioGraph?.stream
      ? combineStreams(stream, audioGraph.stream)
      : stream;
    const recorder = new RecorderCtor(combined, {
      mimeType,
      videoBitsPerSecond: spec.videoBitsPerSecond,
      audioBitsPerSecond: spec.audioBitsPerSecond,
    });
    const chunks: Blob[] = [];
    const stopped = new Promise<void>((resolve, reject) => {
      recorder.ondataavailable = (event) => {
        if (event.data.size > 0) chunks.push(event.data);
      };
      recorder.onerror = () => reject(new Mp4ExportError("RECORDER_FAILED", "recording failed", "video"));
      recorder.onstop = () => resolve();
    });
    recorder.start();
    audioGraph?.start();
    const ticks = exportFrameTicks(plan.durationTicks, spec.fps);
    const total = ticks.length;
    try {
      for (let i = 0; i < total; i++) {
        if (signal?.aborted) throw new Mp4ExportCancelled();
        const frame = resolveRenderFrame(plan, ticks[i], i);
        await paintCompositedFrame(ctx, frame, plan, spec.width, spec.height, resolver, {
          ...(input.scratch ? { scratch: input.scratch } : {}),
        });
        capturer.requestFrame?.();
        try {
          input.onProgress?.({ done: i + 1, total, phase: "video" });
        } catch {
          // Ignore observer errors.
        }
        if (i % 8 === 7) await yieldFn();
      }
      try {
        input.onProgress?.({ done: total, total, phase: "done" });
      } catch {
        // Ignore.
      }
    } finally {
      try {
        recorder.stop();
      } catch {
        // Ignore — `stopped` still settles via onstop/onerror.
      }
    }
    await stopped;
    if (signal?.aborted) throw new Mp4ExportCancelled();
    const blob = new Blob(chunks, { type: "video/mp4" });
    return {
      blob,
      stats: {
        backend: "mediarecorder",
        frames: total,
        width: spec.width,
        height: spec.height,
        fps: spec.fps,
        durationSec: spec.durationSec,
        audioTrack: Boolean(audioGraph?.stream),
        bytes: blob.size,
      },
    };
  } finally {
    try {
      audioGraph?.stop();
    } catch {
      // Ignore teardown failures.
    }
    for (const track of stream.getTracks()) {
      try {
        track.stop();
      } catch {
        // Ignore.
      }
    }
  }
}

function combineStreams(
  video: { getVideoTracks(): unknown[] },
  audio: { getAudioTracks(): unknown[] },
): unknown {
  const MediaStreamCtor = (globalThis as unknown as { MediaStream?: new () => { addTrack(t: unknown): void } })
    .MediaStream;
  if (typeof MediaStreamCtor !== "function") return video;
  const combined = new MediaStreamCtor();
  for (const track of video.getVideoTracks()) combined.addTrack(track);
  for (const track of audio.getAudioTracks()) combined.addTrack(track);
  return combined;
}
