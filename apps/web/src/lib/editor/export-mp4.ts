/**
 * Mission 15 — production MP4 export planning (pure + zero-dep).
 *
 * This module owns everything about MP4 export that can be decided without
 * touching the DOM, encoders, or media bytes:
 *   - export settings (resolution / fps / bitrate-quality / audio) + presets,
 *   - the resolved output spec (exact dims, frame count, container duration),
 *   - the frame schedule at the *export* fps (independent of project fps),
 *   - pre-render validation (must pass before any backend starts),
 *   - backend capability detection + backend selection.
 *
 * Realization lives behind it: `export-painter.ts` (pixels),
 * `export-audio.ts` (offline PCM mix), `export-mp4-webcodecs.ts` (H.264/AAC),
 * `export-mp4-recorder.ts` (MediaRecorder MP4 fallback), `export-queue.ts`.
 */
import type { RenderPlan } from "./export.ts";
import type { Project } from "./types.ts";
import { TICKS_PER_SECOND, type MediaTicks } from "./types.ts";
import { getAllTracks } from "./project.ts";

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

export type Mp4ResolutionId = "source" | "720p" | "1080p" | "2160p";
export type Mp4QualityId = "low" | "medium" | "high" | "custom";

export interface Mp4ExportSettings {
  resolution: Mp4ResolutionId;
  /** Output frames per second (integer 1..60). */
  fps: number;
  quality: Mp4QualityId;
  /** Required when quality is `custom` (bits per second). */
  videoBitsPerSecond?: number;
  /** Include the mixed timeline audio as an AAC track. */
  audio: boolean;
  /** AAC bits per second. */
  audioBitsPerSecond: number;
}

export const MP4_FPS_OPTIONS = [24, 25, 30, 60] as const;
export const MP4_AUDIO_BITRATES = [96_000, 128_000, 192_000] as const;

/** Bits of video per output pixel per frame, per quality tier. */
const QUALITY_BITS_PER_PIXEL: Record<Exclude<Mp4QualityId, "custom">, number> = {
  low: 0.05,
  medium: 0.1,
  high: 0.2,
};

export const MIN_VIDEO_BITRATE = 100_000;
export const MAX_VIDEO_BITRATE = 100_000_000;
export const MIN_AUDIO_BITRATE = 32_000;
export const MAX_AUDIO_BITRATE = 512_000;
/** H.264 4:2:0 needs even dimensions; exports snap down to even. */
export const MAX_EXPORT_EDGE = 3840;
/** Refuse to start renders longer than this (safety cap, seconds). */
export const MAX_EXPORT_SECONDS = 7200;

export const DEFAULT_MP4_SETTINGS: Mp4ExportSettings = {
  resolution: "source",
  fps: 30,
  quality: "medium",
  audio: true,
  audioBitsPerSecond: 128_000,
};

// ---------------------------------------------------------------------------
// Output spec
// ---------------------------------------------------------------------------

export interface Mp4OutputSpec {
  width: number;
  height: number;
  fps: number;
  totalFrames: number;
  /** Timeline span covered (ticks); container duration = totalFrames / fps. */
  durationTicks: MediaTicks;
  durationSec: number;
  videoBitsPerSecond: number;
  audioBitsPerSecond: number;
  audioEnabled: boolean;
  /** Encoder codec strings (informational; backends verify support). */
  videoCodec: string;
  audioCodec: string;
}

/** H.264 High profile level 4.0 — broadly supported by browsers. */
export const MP4_VIDEO_CODEC = "avc1.640028";
/** AAC-LC. */
export const MP4_AUDIO_CODEC = "mp4a.40.2";
export const MP4_MIME_TYPE = "video/mp4";

function snapEven(n: number): number {
  return Math.max(2, Math.floor(n) & ~1);
}

export function videoBitrateFor(
  quality: Mp4QualityId,
  custom: number | undefined,
  width: number,
  height: number,
  fps: number,
): number {
  if (quality === "custom") {
    if (!Number.isFinite(custom)) return MIN_VIDEO_BITRATE;
    return Math.min(MAX_VIDEO_BITRATE, Math.max(MIN_VIDEO_BITRATE, Math.round(custom as number)));
  }
  const raw = Math.round(width * height * fps * QUALITY_BITS_PER_PIXEL[quality]);
  return Math.min(MAX_VIDEO_BITRATE, Math.max(MIN_VIDEO_BITRATE, raw));
}

/**
 * Resolve exact output parameters from plan + settings. Pure and total:
 * out-of-range inputs are clamped here (validation reports them; the spec
 * never carries garbage into an encoder config).
 */
export function resolveMp4OutputSpec(plan: RenderPlan, settings: Mp4ExportSettings): Mp4OutputSpec {
  const fps = Number.isFinite(settings.fps)
    ? Math.min(60, Math.max(1, Math.round(settings.fps)))
    : 30;
  const targetHeight =
    settings.resolution === "720p"
      ? 720
      : settings.resolution === "1080p"
        ? 1080
        : settings.resolution === "2160p"
          ? 2160
          : plan.height;
  const scale = Math.min(1, targetHeight / Math.max(1, plan.height));
  // Never upscale: `source` keeps native dims, presets only shrink.
  const width = snapEven(Math.min(MAX_EXPORT_EDGE, Math.max(2, Math.round(plan.width * scale))));
  const height = snapEven(Math.min(MAX_EXPORT_EDGE, Math.max(2, Math.round(plan.height * scale))));
  const frameTicks = TICKS_PER_SECOND / fps;
  const totalFrames = plan.durationTicks <= 0 ? 0 : Math.ceil(plan.durationTicks / frameTicks);
  const audioBitsPerSecond = Number.isFinite(settings.audioBitsPerSecond)
    ? Math.min(MAX_AUDIO_BITRATE, Math.max(MIN_AUDIO_BITRATE, Math.round(settings.audioBitsPerSecond)))
    : 128_000;
  return {
    width,
    height,
    fps,
    totalFrames,
    durationTicks: plan.durationTicks,
    durationSec: totalFrames / fps,
    videoBitsPerSecond: videoBitrateFor(settings.quality, settings.videoBitsPerSecond, width, height, fps),
    audioBitsPerSecond,
    audioEnabled: settings.audio === true,
    videoCodec: MP4_VIDEO_CODEC,
    audioCodec: MP4_AUDIO_CODEC,
  };
}

/**
 * Exact timeline position of every output frame at the export fps:
 * `round(i * TICKS_PER_SECOND / fps)`. Frame 0 is timeline zero; spacing is
 * exact in integer ticks (no float drift).
 */
export function exportFrameTicks(durationTicks: MediaTicks, fps: number): MediaTicks[] {
  const safeFps = Number.isFinite(fps) ? Math.min(60, Math.max(1, Math.round(fps))) : 30;
  if (durationTicks <= 0) return [];
  const count = Math.ceil(durationTicks / (TICKS_PER_SECOND / safeFps));
  const times: MediaTicks[] = [];
  for (let i = 0; i < count; i++) times.push(Math.round((i * TICKS_PER_SECOND) / safeFps));
  return times;
}

// ---------------------------------------------------------------------------
// Validation (runs BEFORE any backend starts)
// ---------------------------------------------------------------------------

export interface Mp4ValidationIssue {
  level: "error" | "warning";
  code: string;
  message: string;
}

function error(code: string, message: string): Mp4ValidationIssue {
  return { level: "error", code, message };
}

function warning(code: string, message: string): Mp4ValidationIssue {
  return { level: "warning", code, message };
}

/**
 * Pre-render validation gate. Returns every issue found; `errors` is empty
 * iff the export may start. Pure: needs only the plan, settings, and the set
 * of known asset ids (bytes are resolved later, at render time).
 */
export function validateMp4Export(
  plan: RenderPlan,
  settings: Mp4ExportSettings,
  assetIds: Iterable<string>,
  project?: Project | null, // MISSION 38: live project for stale-plan detection
): Mp4ValidationIssue[] {
  const issues: Mp4ValidationIssue[] = [];
  if (plan.segments.length === 0 || plan.durationTicks <= 0) {
    issues.push(error("EMPTY_TIMELINE", "nothing to export: the timeline has no clips"));
    return issues;
  }
  if (!Number.isInteger(settings.fps) || settings.fps < 1 || settings.fps > 60) {
    issues.push(error("INVALID_FPS", `export fps must be an integer 1..60, got ${String(settings.fps)}`));
  }
  if (
    settings.resolution !== "source" &&
    settings.resolution !== "720p" &&
    settings.resolution !== "1080p" &&
    settings.resolution !== "2160p"
  ) {
    issues.push(error("INVALID_RESOLUTION", `unknown resolution: ${String(settings.resolution)}`));
  }
  if (
    settings.quality !== "low" &&
    settings.quality !== "medium" &&
    settings.quality !== "high" &&
    settings.quality !== "custom"
  ) {
    issues.push(error("INVALID_QUALITY", `unknown quality: ${String(settings.quality)}`));
  }
  if (settings.quality === "custom") {
    if (
      !Number.isFinite(settings.videoBitsPerSecond) ||
      (settings.videoBitsPerSecond as number) < MIN_VIDEO_BITRATE ||
      (settings.videoBitsPerSecond as number) > MAX_VIDEO_BITRATE
    ) {
      issues.push(
        error(
          "INVALID_BITRATE",
          `custom video bitrate must be ${MIN_VIDEO_BITRATE}..${MAX_VIDEO_BITRATE} bps`,
        ),
      );
    }
  }
  if (
    !Number.isFinite(settings.audioBitsPerSecond) ||
    settings.audioBitsPerSecond < MIN_AUDIO_BITRATE ||
    settings.audioBitsPerSecond > MAX_AUDIO_BITRATE
  ) {
    issues.push(
      error(
        "INVALID_AUDIO_BITRATE",
        `audio bitrate must be ${MIN_AUDIO_BITRATE}..${MAX_AUDIO_BITRATE} bps`,
      ),
    );
  }
  if (plan.width > MAX_EXPORT_EDGE || plan.height > MAX_EXPORT_EDGE) {
    issues.push(
      error(
        "CANVAS_TOO_LARGE",
        `canvas ${plan.width}x${plan.height} exceeds the ${MAX_EXPORT_EDGE}px export edge`,
      ),
    );
  }
  const durationSec = plan.durationTicks / TICKS_PER_SECOND;
  if (durationSec > MAX_EXPORT_SECONDS) {
    issues.push(
      error(
        "DURATION_TOO_LONG",
        `timeline is ${durationSec.toFixed(0)}s; exports are capped at ${MAX_EXPORT_SECONDS}s`,
      ),
    );
  }
  // MISSION 38 — relink hygiene WITHOUT false-negatives.
  // `known` (playable = bytes loaded with objectUrl) stays the SOLE gate for
  // MISSING_MEDIA. The live project is used only to detect STALE plans: if a
  // plan segment's assetId no longer matches the current clip's assetId
  // (relink/edit after plan build), the plan would burn wrong media — block
  // with STALE_PLAN so the UI rebuilds instead of passing silently.
  const known = assetIds instanceof Set ? assetIds : new Set(assetIds);
  if (project) {
    const currentByClip = new Map<string, string | undefined>();
    for (const track of getAllTracks(project.tracks)) {
      for (const clip of track.clips) {
        currentByClip.set(clip.id, clip.assetId);
      }
    }
    for (const segment of plan.segments) {
      if (!currentByClip.has(segment.clipId)) continue;
      const current = currentByClip.get(segment.clipId);
      if (current !== segment.assetId) {
        issues.push(
          error(
            "STALE_PLAN",
            `clip "${segment.clipName}" changed since the export plan was built — rebuild the plan before export`,
          ),
        );
        break;
      }
    }
  }
  const missing = new Map<string, string>();
  for (const segment of plan.segments) {
    if (segment.assetId !== undefined && !known.has(segment.assetId) && !missing.has(segment.clipId)) {
      missing.set(segment.clipId, segment.clipName);
    }
  }
  for (const [, clipName] of missing) {
    issues.push(error("MISSING_MEDIA", `clip "${clipName}" has no readable media — relink it before export`));
  }
  const cards = plan.segments.filter((s) => s.assetId === undefined);
  if (cards.length > 0) {
    issues.push(
      warning(
        "PLACEHOLDER_CARDS",
        `${cards.length} clip(s) without media will export as title cards`,
      ),
    );
  }
  if (settings.audio) {
    const audible = plan.segments.filter((s) => {
      if (s.trackKind !== "audio") return false;
      const track = plan.tracks.find((t) => t.id === s.trackId);
      if (!track || track.muted) return false;
      const audioSolo = plan.tracks.some((t) => t.kind === "audio" && t.solo);
      if (audioSolo && !track.solo) return false;
      return s.assetId !== undefined && known.has(s.assetId);
    });
    if (audible.length === 0) {
      issues.push(warning("NO_AUDIBLE_AUDIO", "audio is enabled but no audible audio clip was found"));
    }
  }
  const videoLanes = plan.tracks.filter((t) => t.kind !== "audio");
  if (videoLanes.length > 0 && videoLanes.every((t) => t.muted || !t.visible)) {
    issues.push(warning("VIDEO_ALL_HIDDEN", "every video lane is muted or hidden — output will be background only"));
  }
  return issues;
}

export function mp4ValidationErrors(issues: Mp4ValidationIssue[]): Mp4ValidationIssue[] {
  return issues.filter((i) => i.level === "error");
}

// ---------------------------------------------------------------------------
// Backend capabilities + selection
// ---------------------------------------------------------------------------

export type Mp4BackendKind = "webcodecs" | "mediarecorder" | "none";

export interface Mp4CapabilityHost {
  VideoEncoder?: unknown;
  AudioEncoder?: unknown;
  MediaRecorder?: unknown;
}

export interface Mp4Capabilities {
  /** H.264 via WebCodecs VideoEncoder. */
  webcodecsVideo: boolean;
  /** AAC via WebCodecs AudioEncoder. */
  webcodecsAudio: boolean;
  /** Usable MediaRecorder MP4 mime type, or null when unsupported. */
  mediaRecorderMp4Mime: string | null;
  /** Best available backend for a full A/V MP4. */
  preferred: Mp4BackendKind;
}

const MP4_RECORDER_MIMES = [
  'video/mp4;codecs="avc1.640028,mp4a.40.2"',
  'video/mp4;codecs="avc1,mp4a.40.2"',
  "video/mp4",
];

function readHost(host?: Mp4CapabilityHost): Required<Mp4CapabilityHost> {
  if (host) {
    return {
      VideoEncoder: host.VideoEncoder,
      AudioEncoder: host.AudioEncoder,
      MediaRecorder: host.MediaRecorder,
    };
  }
  const g = globalThis as unknown as Record<string, unknown>;
  return {
    VideoEncoder: g["VideoEncoder"],
    AudioEncoder: g["AudioEncoder"],
    MediaRecorder: g["MediaRecorder"],
  };
}

/**
 * Probe what this environment can encode. Safe anywhere (Node included):
 * missing globals simply report unsupported. WebCodecs presence is
 * synchronous; per-codec support is confirmed async by the backend before
 * configuring encoders (`isConfigSupported`), so this stays a fast gate.
 */
export function detectMp4Capabilities(host?: Mp4CapabilityHost): Mp4Capabilities {
  const { VideoEncoder, AudioEncoder, MediaRecorder } = readHost(host);
  const webcodecsVideo = typeof VideoEncoder === "function";
  const webcodecsAudio = typeof AudioEncoder === "function";
  let mediaRecorderMp4Mime: string | null = null;
  const Recorder = MediaRecorder as
    | { isTypeSupported?: (mime: string) => boolean }
    | undefined;
  if (Recorder && typeof Recorder.isTypeSupported === "function") {
    try {
      mediaRecorderMp4Mime =
        MP4_RECORDER_MIMES.find((mime) => {
          try {
            return Recorder.isTypeSupported?.(mime) === true;
          } catch {
            return false;
          }
        }) ?? null;
    } catch {
      mediaRecorderMp4Mime = null;
    }
  }
  const preferred: Mp4BackendKind =
    webcodecsVideo && webcodecsAudio
      ? "webcodecs"
      : mediaRecorderMp4Mime
        ? "mediarecorder"
        : "none";
  return { webcodecsVideo, webcodecsAudio, mediaRecorderMp4Mime, preferred };
}

/**
 * Backend choice for an export: WebCodecs whenever H.264+AAC are both
 * available (frame-exact), else the MediaRecorder MP4 mime (best-effort),
 * else `none` (caller keeps the WebM storyboard as the debug fallback).
 */
export function chooseMp4Backend(capabilities: Mp4Capabilities): Mp4BackendKind {
  return capabilities.preferred;
}

// ---------------------------------------------------------------------------
// Shared export job types
// ---------------------------------------------------------------------------

export type Mp4ExportPhase = "preparing" | "video" | "audio" | "mux" | "done";

export interface Mp4ExportProgress {
  done: number;
  total: number;
  phase: Mp4ExportPhase;
}

export interface Mp4ExportStats {
  backend: Mp4BackendKind;
  frames: number;
  width: number;
  height: number;
  fps: number;
  durationSec: number;
  audioTrack: boolean;
  bytes: number;
}

export class Mp4ExportError extends Error {
  code: string;
  phase: Mp4ExportPhase;

  constructor(code: string, message: string, phase: Mp4ExportPhase) {
    super(message);
    this.name = "Mp4ExportError";
    this.code = code;
    this.phase = phase;
  }
}

export class Mp4ExportCancelled extends Error {
  constructor() {
    super("export cancelled");
    this.name = "Mp4ExportCancelled";
  }
}

export function isMp4ExportCancelled(error: unknown): boolean {
  return error instanceof Mp4ExportCancelled;
}
