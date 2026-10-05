/**
 * Integer timeline clock — TS mirror of `crates/core/src/time.rs`.
 * Pure functions, zero dependencies, safe in Node + browser + workers.
 */
import { TICKS_PER_SECOND, type FrameRate, type MediaTicks } from "./types.ts";

export { TICKS_PER_SECOND };

export function ticksPerFrame(fps: FrameRate): number {
  if (!fps || fps.numerator <= 0 || fps.denominator <= 0) return 4_000; // 30fps fallback
  return Math.floor((TICKS_PER_SECOND * fps.denominator) / fps.numerator);
}

export function secondsToTicks(seconds: number): MediaTicks {
  if (!Number.isFinite(seconds)) return 0;
  return Math.round(seconds * TICKS_PER_SECOND);
}

export function ticksToSeconds(ticks: MediaTicks): number {
  return ticks / TICKS_PER_SECOND;
}

export function framesToTicks(frames: number, fps: FrameRate): MediaTicks {
  return Math.round(frames) * ticksPerFrame(fps);
}

export function ticksToFrames(ticks: MediaTicks, fps: FrameRate): number {
  const tpf = ticksPerFrame(fps);
  if (tpf <= 0) return 0;
  return Math.floor(ticks / tpf);
}

/** Snap down to nearest frame boundary. */
export function snapToFrame(ticks: MediaTicks, fps: FrameRate): MediaTicks {
  const tpf = ticksPerFrame(fps);
  if (tpf <= 0) return ticks;
  return Math.floor(ticks / tpf) * tpf;
}

/** `HH:MM:SS:FF` — display only. */
export function formatTimecode(ticks: MediaTicks, fps: FrameRate): string {
  const tpf = Math.max(1, ticksPerFrame(fps));
  const totalFrames = Math.floor(Math.max(0, ticks) / tpf);
  const fpsRounded = Math.max(1, Math.round(fps.numerator / fps.denominator));
  const frames = totalFrames % fpsRounded;
  const totalSeconds = Math.floor(totalFrames / fpsRounded);
  const seconds = totalSeconds % 60;
  const minutes = Math.floor(totalSeconds / 60) % 60;
  const hours = Math.floor(totalSeconds / 3600);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(hours)}:${pad(minutes)}:${pad(seconds)}:${pad(frames)}`;
}

export function formatSeconds(ticks: MediaTicks): string {
  return `${ticksToSeconds(ticks).toFixed(3)}s`;
}
