/**
 * Phase 1 — timeline view-model + hit-testing. Pure + zero-dep.
 * Pixel math lives here so components stay thin and Node can test it.
 */
import { TICKS_PER_SECOND, type Clip, type FrameRate, type MediaTicks, type Project, type Track } from "./types.ts";
import { getAllTracks, isTrackSoloed, isTrackVisible } from "./project.ts";
import { snapToFrame } from "./time.ts";

export interface TimelineScale {
  /** Pixels per second of timeline. */
  pxPerSecond: number;
}

export const MIN_PX_PER_SECOND = 8;
export const MAX_PX_PER_SECOND = 800;
export const DEFAULT_PX_PER_SECOND = 80;

export function clampScale(pxPerSecond: number): number {
  if (!Number.isFinite(pxPerSecond)) return DEFAULT_PX_PER_SECOND;
  return Math.min(MAX_PX_PER_SECOND, Math.max(MIN_PX_PER_SECOND, pxPerSecond));
}

export function ticksToPx(ticks: MediaTicks, scale: TimelineScale): number {
  return (ticks / TICKS_PER_SECOND) * scale.pxPerSecond;
}

export function pxToTicks(px: number, scale: TimelineScale): MediaTicks {
  if (!Number.isFinite(px)) return 0;
  return Math.max(0, Math.round((px / scale.pxPerSecond) * TICKS_PER_SECOND));
}

/** Apply frame snap when enabled, otherwise raw ticks. */
export function resolveDropTicks(rawTicks: MediaTicks, fps: FrameRate, snap: boolean): MediaTicks {
  return snap ? snapToFrame(rawTicks, fps) : rawTicks;
}

/** Snap radius in screen pixels (converted to ticks at the current zoom). */
export const SNAP_THRESHOLD_PX = 8;

export interface SnapOptions {
  /** Timeline position of the playhead (a snap target). */
  playhead?: MediaTicks;
  /** Clip ids to exclude (the dragged formation's own edges). */
  excludeClipIds?: Iterable<string>;
  /** Extra absolute targets (markers, when a marker model exists). */
  extraTargets?: MediaTicks[];
}

/**
 * Mission 8 — absolute snap targets for a drop point: every clip edge
 * (start/end) on unlocked AND locked lanes (locked clips still align),
 * timeline zero, the playhead, and caller extras. Sorted, deduplicated.
 */
export function collectSnapTargets(project: Project, opts: SnapOptions = {}): MediaTicks[] {
  const excluded = opts.excludeClipIds instanceof Set
    ? opts.excludeClipIds
    : new Set(opts.excludeClipIds ?? []);
  const targets = new Set<MediaTicks>([0]);
  for (const track of getAllTracks(project.tracks)) {
    for (const clip of track.clips) {
      if (excluded.has(clip.id)) continue;
      targets.add(clip.start);
      targets.add(clip.start + clip.duration);
    }
  }
  if (opts.playhead !== undefined && Number.isInteger(opts.playhead) && opts.playhead >= 0) {
    targets.add(opts.playhead);
  }
  for (const t of opts.extraTargets ?? []) {
    if (Number.isInteger(t) && t >= 0) targets.add(t);
  }
  return [...targets].sort((a, b) => a - b);
}

/**
 * Nearest target within `thresholdTicks`, else the raw point.
 *
 * Mission 23 — binary search on the sorted target list (O(log n) instead
 * of O(n) per drop). Unsorted inputs fall back to the linear scan so
 * hand-built target lists still resolve correctly.
 */
export function snapTicksToTargets(
  rawTicks: MediaTicks,
  targets: readonly MediaTicks[],
  thresholdTicks: MediaTicks,
): MediaTicks {
  const threshold = Math.max(0, thresholdTicks);
  if (targets.length > 32 && isSortedNumbers(targets)) {
    let lo = 0;
    let hi = targets.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (targets[mid] < rawTicks) lo = mid + 1;
      else hi = mid;
    }
    let best = rawTicks;
    let bestDist = threshold + 1;
    for (const i of [lo - 1, lo]) {
      if (i < 0 || i >= targets.length) continue;
      const dist = Math.abs(targets[i] - rawTicks);
      if (dist < bestDist) {
        bestDist = dist;
        best = targets[i];
      }
    }
    return best;
  }
  let best = rawTicks;
  let bestDist = threshold + 1;
  for (const t of targets) {
    const dist = Math.abs(t - rawTicks);
    if (dist < bestDist) {
      bestDist = dist;
      best = t;
    }
  }
  return best;
}

function isSortedNumbers(values: readonly number[]): boolean {
  for (let i = 1; i < values.length; i++) {
    if (values[i] < values[i - 1]) return false;
  }
  return true;
}

export interface FullSnapOptions extends SnapOptions {
  /** Zoom for the pixel-radius conversion (threshold ignored without it). */
  pxPerSecond?: number;
}

/**
 * Mission 8 — full drop resolver: edge/playhead targets win inside the snap
 * radius, otherwise the frame grid (when snapping is on), else raw ticks.
 */
export function resolveDropTicksFull(
  rawTicks: MediaTicks,
  fps: FrameRate,
  snap: boolean,
  project: Project,
  opts: FullSnapOptions = {},
): MediaTicks {
  if (!snap) return rawTicks;
  const pxPerSecond = opts.pxPerSecond ?? DEFAULT_PX_PER_SECOND;
  const threshold = Math.max(0, Math.round((SNAP_THRESHOLD_PX / pxPerSecond) * TICKS_PER_SECOND));
  const targets = collectSnapTargets(project, opts);
  let best: MediaTicks | null = null;
  let bestDist = threshold + 1;
  for (const t of targets) {
    const dist = Math.abs(t - rawTicks);
    if (dist < bestDist) {
      bestDist = dist;
      best = t;
    }
  }
  // Exact-or-near target hits keep absolute precision; the frame grid is only
  // the fallback for open timeline space.
  if (best !== null) return best;
  return snapToFrame(rawTicks, fps);
}

export interface ClipLayout {
  clip: Clip;
  leftPx: number;
  widthPx: number;
}

export function layoutTrack(track: Track, scale: TimelineScale): ClipLayout[] {
  return track.clips.map((clip) => {
    const leftPx = ticksToPx(clip.start, scale);
    const widthPx = Math.max(2, ticksToPx(clip.duration, scale));
    return { clip, leftPx, widthPx };
  });
}

/**
 * Mission 8 — marquee/box selection: clip ids whose rendered boxes intersect
 * the horizontal marquee span. Pure so interaction tests cover it directly.
 */
export function selectClipIdsInRange(
  layouts: readonly ClipLayout[],
  fromPx: number,
  toPx: number,
): string[] {
  const lo = Math.min(fromPx, toPx);
  const hi = Math.max(fromPx, toPx);
  return layouts
    .filter((l) => l.leftPx < hi && lo < l.leftPx + l.widthPx)
    .map((l) => l.clip.id);
}

/**
 * Clip playing at `at` on a lane (`[start, end)`).
 *
 * Mission 23 — binary search on the start-sorted lane (O(log n) per track
 * during scrub/preview instead of O(n)). Lanes are kept sorted by every
 * writer; a linear fallback covers unsorted/legacy lanes.
 */
export function getClipAtTime(track: Track, at: MediaTicks): Clip | undefined {
  const clips = track.clips;
  if (clips.length < 24) {
    return clips.find((c) => at >= c.start && at < c.start + c.duration);
  }
  let lo = 0;
  let hi = clips.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (clips[mid].start <= at) lo = mid + 1;
    else hi = mid;
  }
  const candidate = lo > 0 ? clips[lo - 1] : undefined;
  if (candidate && at >= candidate.start && at < candidate.start + candidate.duration) {
    return candidate;
  }
  // Unsorted lane or gap: confirm with a linear scan before reporting empty.
  if (candidate !== undefined && lo > 1 && clips[lo - 2].start > candidate.start) {
    return clips.find((c) => at >= c.start && at < c.start + c.duration);
  }
  return undefined;
}

/**
 * Mission 23 — timeline virtualization helper (pure, testable).
 * Returns the index range of `layouts` (start-sorted) intersecting the
 * horizontal viewport `[viewLeftPx, viewRightPx]`, grown by `overscanPx`
 * so partially-visible cards and fast scrolls never pop. Empty viewport
 * (unknown width) returns the full range so SSR/tests render everything.
 */
export function visibleLayoutRange(
  layouts: readonly ClipLayout[],
  viewLeftPx: number,
  viewRightPx: number,
  overscanPx = 200,
): { start: number; end: number } {
  if (layouts.length === 0) return { start: 0, end: 0 };
  if (!Number.isFinite(viewLeftPx) || !Number.isFinite(viewRightPx) || viewRightPx <= viewLeftPx) {
    return { start: 0, end: layouts.length };
  }
  const lo = viewLeftPx - Math.max(0, overscanPx);
  const hi = viewRightPx + Math.max(0, overscanPx);
  let start = layouts.length;
  for (let i = 0; i < layouts.length; i++) {
    if (layouts[i].leftPx + layouts[i].widthPx >= lo) {
      start = i;
      break;
    }
  }
  if (start === layouts.length) return { start: layouts.length, end: layouts.length };
  let end = start;
  for (let i = start; i < layouts.length; i++) {
    if (layouts[i].leftPx > hi) break;
    end = i + 1;
  }
  return { start, end };
}

/**
 * Mission 23 — waveform level-of-detail: bar count for a clip of
 * `clipWidthPx` pixels. One bar per ~3px keeps strokes readable while
 * capping DOM nodes (8..96 bars vs the previous fixed 48 for every clip).
 */
export function waveformBarCount(clipWidthPx: number): number {
  if (!Number.isFinite(clipWidthPx) || clipWidthPx <= 0) return 24;
  return Math.min(96, Math.max(8, Math.floor(clipWidthPx / 3)));
}

/** All clips playing at `at` across every lane. */
export function getActiveClips(project: Project, at: MediaTicks): { track: Track; clip: Clip }[] {
  return getActiveClipsOnTracks(getAllTracks(project.tracks), at);
}

/**
 * Mission 8 — lane-state-aware evaluation (shared by preview + animatic):
 * - muted lanes never evaluate;
 * - hidden video lanes never evaluate (audio ignores visibility);
 * - solo is per kind-group: when any video (overlay/main) lane is soloed,
 *   only soloed video lanes evaluate; same rule independently for audio.
 * The render plan (`buildRenderPlan`) intentionally keeps every clip — the
 * future renderer applies mute/visibility itself at render time.
 */
export function getActiveClipsOnTracks(
  tracks: readonly Track[],
  at: MediaTicks,
): { track: Track; clip: Clip }[] {
  const video = tracks.filter((t) => t.kind !== "audio");
  const audio = tracks.filter((t) => t.kind === "audio");
  const videoSolo = video.some((t) => isTrackSoloed(t));
  const audioSolo = audio.some((t) => isTrackSoloed(t));
  const out: { track: Track; clip: Clip }[] = [];
  for (const track of tracks) {
    if (track.muted) continue;
    if (track.kind === "audio") {
      if (audioSolo && !isTrackSoloed(track)) continue;
    } else {
      if (!isTrackVisible(track)) continue;
      if (videoSolo && !isTrackSoloed(track)) continue;
    }
    const clip = getClipAtTime(track, at);
    if (clip) out.push({ track, clip });
  }
  return out;
}

/** Ruler marks every `stepSeconds` up to `durationTicks`. */
export function rulerMarks(durationTicks: MediaTicks, stepSeconds: number): MediaTicks[] {
  const step = Math.max(1, Math.round(stepSeconds * TICKS_PER_SECOND));
  const marks: MediaTicks[] = [];
  for (let t = 0; t <= durationTicks + step; t += step) marks.push(t);
  return marks;
}

/**
 * Mission 9 — every clip boundary (start/end) across all lanes, sorted and
 * unique. Powers Up/Down "go to edit point" navigation.
 */
export function editPoints(project: Project): MediaTicks[] {
  const points = new Set<MediaTicks>();
  for (const track of getAllTracks(project.tracks)) {
    for (const clip of track.clips) {
      points.add(clip.start);
      points.add(clip.start + clip.duration);
    }
  }
  return [...points].sort((a, b) => a - b);
}

/** Nearest edit point strictly before `at` (undefined when none). */
export function prevEditPoint(project: Project, at: MediaTicks): MediaTicks | undefined {
  let best: MediaTicks | undefined;
  for (const t of editPoints(project)) {
    if (t < at && (best === undefined || t > best)) best = t;
  }
  return best;
}

/** Nearest edit point strictly after `at` (undefined when none). */
export function nextEditPoint(project: Project, at: MediaTicks): MediaTicks | undefined {
  let best: MediaTicks | undefined;
  for (const t of editPoints(project)) {
    if (t > at && (best === undefined || t < best)) best = t;
  }
  return best;
}

/** Pick a readable ruler step for a given zoom. */
export function autoRulerStep(pxPerSecond: number): number {
  if (pxPerSecond >= 320) return 1;
  if (pxPerSecond >= 120) return 2;
  if (pxPerSecond >= 48) return 5;
  return 10;
}
