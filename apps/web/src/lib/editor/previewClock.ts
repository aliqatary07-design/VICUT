/**
 * Mission 13 — deterministic preview clock strategy + AV sync policy.
 * Pure + zero-dep (fully unit-testable, including the 30s drift bound).
 *
 * Clock authority (exactly one rule, applied by PreviewPanel):
 * - audio engine audible AND playing → the AUDIO clock leads
 *   (`engine.getPlayheadTicks()`); the rAF loop only renders it.
 * - otherwise → the MATH clock leads (`advancePlayhead` per rAF tick).
 *
 * Video elements are picture followers, never clocks:
 * - paused → exact seek when off by more than PAUSED_SEEK_TOLERANCE_SEC;
 * - playing → free-run with a hard resync when drift exceeds
 *   VIDEO_RESYNC_THRESHOLD_SEC (cheap, bounded, no rate-chasing wobble).
 * Clip speed drives `video.playbackRate` (clamped to the safe browser range)
 * so video and the speed-mapped audio engine agree by construction.
 *
 * Capability fallbacks: every browser feature is probed behind guards —
 * missing AudioContext degrades to silent math playback, missing
 * playbackRate keeps speed as display-only text, and the meter idles at 0.
 */
import { TICKS_PER_SECOND } from "./types.ts";

/** Playing videos resync past this drift (seconds). */
export const VIDEO_RESYNC_THRESHOLD_SEC = 0.15;

/** Paused seeks apply past this error (seconds, ~1 frame at 24fps). */
export const PAUSED_SEEK_TOLERANCE_SEC = 0.04;

/** Safe playbackRate range (1/16×–16×); outside is clamped, never thrown. */
export const MIN_PLAYBACK_RATE = 1 / 16;
export const MAX_PLAYBACK_RATE = 16;

export type PreviewClockSource = "audio" | "math";

/** Single clock-selection rule: audible engine playback wins, else math. */
export function selectClockSource(engineAudibleAndPlaying: boolean): PreviewClockSource {
  return engineAudibleAndPlaying ? "audio" : "math";
}

/** Signed AV drift in seconds (positive = video ahead of its source). */
export function videoDriftSec(videoCurrentTimeSec: number, expectedSourceSec: number): number {
  if (!Number.isFinite(videoCurrentTimeSec) || !Number.isFinite(expectedSourceSec)) return 0;
  return videoCurrentTimeSec - expectedSourceSec;
}

/** Whether a playing video needs a hard resync to its expected frame. */
export function needsVideoResync(
  driftSec: number,
  thresholdSec: number = VIDEO_RESYNC_THRESHOLD_SEC,
): boolean {
  if (!Number.isFinite(driftSec) || !(thresholdSec > 0)) return false;
  return Math.abs(driftSec) > thresholdSec;
}

/** Clamp a clip speed into the safe `video.playbackRate` range. */
export function clampPlaybackRate(speed: number): number {
  if (!Number.isFinite(speed) || speed <= 0) return 1;
  return Math.min(MAX_PLAYBACK_RATE, Math.max(MIN_PLAYBACK_RATE, speed));
}

export interface PreviewCapabilities {
  audioContext: boolean;
  videoPlaybackRate: boolean;
  raf: boolean;
}

/** Probe browser preview features without throwing (SSR-safe). */
export function detectPreviewCapabilities(): PreviewCapabilities {
  let audioContext = false;
  let videoPlaybackRate = false;
  let raf = false;
  try {
    const g = globalThis as unknown as {
      AudioContext?: unknown;
      webkitAudioContext?: unknown;
    };
    audioContext = typeof g.AudioContext === "function" || typeof g.webkitAudioContext === "function";
  } catch {
    audioContext = false;
  }
  try {
    const doc = (globalThis as unknown as { document?: Document }).document;
    if (doc) {
      const video = doc.createElement("video");
      videoPlaybackRate = "playbackRate" in video;
    }
  } catch {
    videoPlaybackRate = false;
  }
  try {
    raf = typeof (globalThis as unknown as { requestAnimationFrame?: unknown }).requestAnimationFrame === "function";
  } catch {
    raf = false;
  }
  return { audioContext, videoPlaybackRate, raf };
}

/** Ticks↔seconds helpers colocated with the clock (single conversion site). */
export function ticksToClockSeconds(ticks: number): number {
  return ticks / TICKS_PER_SECOND;
}
