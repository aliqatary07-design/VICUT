/**
 * Mission 25 — pre-rendering (dependency order: fifth, over the cache).
 *
 * Plans which frames of a range still need work (`planPrerender`) and runs
 * them in cooperative chunks (`createPrerenderJob`), storing each resolved
 * frame in a `RenderCache` with the asset ids it decoded (so byte swaps
 * invalidate precisely). The frame resolver is injected — production passes
 * `resolveRenderFrame`, tests pass a fake — so this module never touches the
 * DOM and runs in Node.
 *
 * Pre-rendering never mutates the document (no journal entries): it only
 * fills the cache. Cancellation is cooperative per chunk.
 */
import { planFrameTicks } from "./renderer.ts";
import type { RenderPlan } from "./export.ts";
import type { RenderedFrame } from "./renderer.ts";
import type { MediaTicks } from "./types.ts";
import type { RenderCache } from "./render-cache.ts";

export interface PrerenderRange {
  /** Inclusive start (ticks). Defaults to the plan's first frame. */
  from?: MediaTicks;
  /** Exclusive end (ticks). Defaults to the plan's last frame + 1. */
  to?: MediaTicks;
}

export interface PrerenderPlan {
  planHash: string;
  /** Frame ticks still missing from the cache (sorted ascending). */
  missing: MediaTicks[];
  /** Frames already cached for this plan hash. */
  cached: number;
  /** Total frames in range. */
  total: number;
}

/** Which frames of `range` still need rendering for this plan. */
export function planPrerender(
  plan: RenderPlan,
  cache: RenderCache,
  range?: PrerenderRange,
): PrerenderPlan {
  const planHash = cache.keyForPlan(plan);
  const all = planFrameTicks(plan);
  const from = range?.from === undefined ? -Infinity : Math.round(range.from);
  const to = range?.to === undefined ? Infinity : Math.round(range.to);
  const inRange = all.filter((t) => t >= from && t < to);
  const missing = inRange.filter((t) => cache.status(planHash, t) !== "hit");
  return { planHash, missing, cached: inRange.length - missing.length, total: inRange.length };
}

export type PrerenderStatus = "running" | "completed" | "cancelled" | "failed";

export interface PrerenderResult {
  status: PrerenderStatus;
  done: number;
  total: number;
  error?: string;
}

export interface PrerenderJobOptions {
  range?: PrerenderRange;
  /** Resolve one frame (production: `(ticks) => resolveRenderFrame(plan, ticks)`). */
  resolveFrame: (at: MediaTicks) => RenderedFrame | Promise<RenderedFrame>;
  /** Frames per cooperative yield (default 5, min 1). */
  chunkFrames?: number;
  yieldFn?: () => Promise<void> | void;
  onProgress?: (done: number, total: number) => void;
  signal?: AbortSignal;
}

export interface PrerenderJob {
  status: PrerenderStatus;
  done: number;
  total: number;
  error?: string;
  promise: Promise<PrerenderResult>;
  cancel(): void;
}

function defaultYield(): Promise<void> {
  return new Promise<void>((resolve) => {
    try {
      setTimeout(resolve, 0);
    } catch {
      resolve();
    }
  });
}

function frameAssetIds(frame: RenderedFrame): string[] {
  const ids = new Set<string>();
  for (const layer of frame.layers) {
    if (layer.assetId) ids.add(layer.assetId);
  }
  return [...ids];
}

export function createPrerenderJob(
  plan: RenderPlan,
  cache: RenderCache,
  options: PrerenderJobOptions,
): PrerenderJob {
  const { missing, planHash, total } = planPrerender(plan, cache, options.range);
  const chunkFrames = Math.max(1, Math.floor(options.chunkFrames ?? 5));
  const yieldFn = options.yieldFn ?? defaultYield;
  const controller = new AbortController();
  if (options.signal) {
    if (options.signal.aborted) controller.abort();
    else options.signal.addEventListener("abort", () => controller.abort(), { once: true });
  }
  const job: PrerenderJob = {
    status: "running",
    done: 0,
    total,
    error: undefined,
    promise: Promise.resolve({ status: "completed" as PrerenderStatus, done: 0, total }),
    cancel() {
      controller.abort();
    },
  };
  job.promise = (async (): Promise<PrerenderResult> => {
    let done = 0;
    try {
      for (let i = 0; i < missing.length; i += chunkFrames) {
        if (controller.signal.aborted) {
          job.status = "cancelled";
          job.done = done;
          return { status: "cancelled", done, total };
        }
        const chunk = missing.slice(i, i + chunkFrames);
        for (const ticks of chunk) {
          // Recheck: another job may have filled this frame meanwhile.
          if (cache.status(planHash, ticks) === "hit") {
            done += 1;
            continue;
          }
          const frame = await options.resolveFrame(ticks);
          cache.put(planHash, ticks, frame, frameAssetIds(frame));
          done += 1;
        }
        job.done = done;
        options.onProgress?.(done, total);
        await yieldFn();
      }
      job.status = "completed";
      job.done = done;
      options.onProgress?.(done, total);
      return { status: "completed", done, total };
    } catch (error) {
      job.status = "failed";
      job.done = done;
      job.error = error instanceof Error ? error.message : "prerender failed";
      return { status: "failed", done, total, error: job.error };
    }
  })();
  return job;
}
