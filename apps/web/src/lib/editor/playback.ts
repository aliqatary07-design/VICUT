/**
 * Phase 1 — transport helpers. Pure + zero-dep.
 * The rAF/interval driver lives in PreviewPanel; math lives here for tests.
 */
import { TICKS_PER_SECOND, type Clip, type FrameRate, type MediaTicks } from "./types.ts";
import { framesToTicks, ticksPerFrame } from "./time.ts";
import { sourceOffsetFor } from "./timemap.ts";

export function clampPlayhead(playhead: MediaTicks, durationTicks: MediaTicks): MediaTicks {
  if (!Number.isFinite(playhead) || playhead < 0) return 0;
  return Math.min(playhead, Math.max(0, durationTicks));
}

export function stepFrame(playhead: MediaTicks, fps: FrameRate, direction: 1 | -1): MediaTicks {
  const tpf = ticksPerFrame(fps);
  const next = Math.round(playhead / tpf) * tpf + direction * tpf;
  return Math.max(0, next);
}

export function advancePlayhead(playhead: MediaTicks, dtSeconds: number, speed = 1): MediaTicks {
  if (!Number.isFinite(dtSeconds) || dtSeconds <= 0) return playhead;
  return Math.max(0, Math.round(playhead + dtSeconds * TICKS_PER_SECOND * speed));
}

/**
 * Source-media timestamp for a timeline playhead inside a clip.
 * Mission 16: routes through the clip time map (freeze / reverse / speed
 * ramps / remapping); plain clips keep the exact legacy formula.
 */
export function sourceTimeForPlayhead(clip: Clip, playhead: MediaTicks): MediaTicks {
  const offset = Math.min(Math.max(0, playhead - clip.start), Math.max(0, clip.duration));
  if (!clip.timeMap) {
    return Math.round(clip.sourceIn + offset * clip.speed);
  }
  return Math.max(0, Math.round(clip.sourceIn + sourceOffsetFor(clip, offset)));
}

/** Whether the playhead sits exactly on a frame boundary. */
export function isOnFrame(playhead: MediaTicks, fps: FrameRate): boolean {
  const tpf = ticksPerFrame(fps);
  return tpf > 0 && playhead % tpf === 0;
}

export { framesToTicks };
