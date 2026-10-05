/**
 * Mission 25 — background render cache (dependency order: fourth).
 *
 * Hash-keyed frame store for scrub/export previews: `put` resolved frames
 * under `hashRenderPlan(plan)`, `get` hits only on exact plan-hash + ticks.
 * Invalidation is twofold and explicit:
 * - document edits change the plan hash → old entries miss naturally AND
 *   `notePlan` prunes hashes that are no longer current (bounded memory);
 * - byte swaps under a stable id (relink/replace/proxy swap where the plan
 *   hash may NOT change) go through `invalidateAsset`, which drops every
 *   frame that decoded those bytes.
 *
 * Pure + framework-free (no DOM, no store import): the store calls
 * `invalidateAsset`/`invalidateAll` from its bin mutators; tests drive
 * fresh instances via `createRenderCache` so the shared singleton never
 * leaks between tests.
 */
import { hashRenderPlan } from "./export.ts";
import type { RenderPlan } from "./export.ts";
import type { RenderedFrame } from "./renderer.ts";
import type { MediaTicks } from "./types.ts";

export const DEFAULT_RENDER_CACHE_FRAMES = 120;

export type RenderCacheStatus = "hit" | "miss";

export interface RenderCacheStats {
  frames: number;
  hashes: number;
  hits: number;
  misses: number;
  evictions: number;
}

interface CacheEntry {
  frame: RenderedFrame;
  /** Asset ids decoded for this frame (relayed for byte-swap invalidation). */
  assetIds: string[];
  /** Monotonic seq for LRU eviction. */
  seq: number;
}

export interface RenderCache {
  /** Cache key for a plan (stable hash of the canonical plan JSON). */
  keyForPlan(plan: RenderPlan): string;
  /** Store a resolved frame. Evicts LRU entries past capacity. */
  put(planHash: string, at: MediaTicks, frame: RenderedFrame, assetIds?: string[]): void;
  /** Exact-hash hit or undefined (never a stale frame from another plan). */
  get(planHash: string, at: MediaTicks): RenderedFrame | undefined;
  status(planHash: string, at: MediaTicks): RenderCacheStatus;
  /** Drop every frame stored under one plan hash. Returns dropped count. */
  invalidatePlan(planHash: string): number;
  /** Drop every frame that decoded the given asset (byte swaps). */
  invalidateAsset(assetId: string): number;
  /** Drop everything (project switch / memory pressure). */
  invalidateAll(): void;
  /**
   * Declare the currently-live plan hashes (usually one). Anything else is
   * pruned so background renders of abandoned edits never accumulate.
   */
  noteLiveHashes(hashes: Iterable<string>): number;
  stats(): RenderCacheStats;
}

export function createRenderCache(opts?: { maxFrames?: number }): RenderCache {
  const maxFrames = Math.max(1, Math.floor(opts?.maxFrames ?? DEFAULT_RENDER_CACHE_FRAMES));
  const entries = new Map<string, CacheEntry>();
  let seq = 0;
  let hits = 0;
  let misses = 0;
  let evictions = 0;

  const cacheKey = (planHash: string, at: MediaTicks): string => `${planHash}@${Math.round(at)}`;

  function evictIfNeeded(): void {
    while (entries.size > maxFrames) {
      let oldestKey: string | null = null;
      let oldestSeq = Infinity;
      for (const [key, entry] of entries) {
        if (entry.seq < oldestSeq) {
          oldestSeq = entry.seq;
          oldestKey = key;
        }
      }
      if (oldestKey === null) break;
      entries.delete(oldestKey);
      evictions += 1;
    }
  }

  return {
    keyForPlan(plan: RenderPlan): string {
      return hashRenderPlan(plan);
    },
    put(planHash: string, at: MediaTicks, frame: RenderedFrame, assetIds: string[] = []): void {
      seq += 1;
      entries.set(cacheKey(planHash, at), {
        frame,
        assetIds: [...new Set(assetIds)],
        seq,
      });
      evictIfNeeded();
    },
    get(planHash: string, at: MediaTicks): RenderedFrame | undefined {
      const entry = entries.get(cacheKey(planHash, at));
      if (!entry) {
        misses += 1;
        return undefined;
      }
      hits += 1;
      return entry.frame;
    },
    status(planHash: string, at: MediaTicks): RenderCacheStatus {
      return entries.has(cacheKey(planHash, at)) ? "hit" : "miss";
    },
    invalidatePlan(planHash: string): number {
      const prefix = `${planHash}@`;
      let dropped = 0;
      for (const key of [...entries.keys()]) {
        if (key.startsWith(prefix)) {
          entries.delete(key);
          dropped += 1;
        }
      }
      return dropped;
    },
    invalidateAsset(assetId: string): number {
      let dropped = 0;
      for (const [key, entry] of [...entries]) {
        if (entry.assetIds.includes(assetId)) {
          entries.delete(key);
          dropped += 1;
        }
      }
      return dropped;
    },
    invalidateAll(): void {
      entries.clear();
    },
    noteLiveHashes(hashes: Iterable<string>): number {
      const live = new Set(hashes);
      let dropped = 0;
      for (const key of [...entries.keys()]) {
        const hash = key.slice(0, key.lastIndexOf("@"));
        if (!live.has(hash)) {
          entries.delete(key);
          dropped += 1;
        }
      }
      return dropped;
    },
    stats(): RenderCacheStats {
      const hashes = new Set<string>();
      for (const key of entries.keys()) {
        hashes.add(key.slice(0, key.lastIndexOf("@")));
      }
      return { frames: entries.size, hashes: hashes.size, hits, misses, evictions };
    },
  };
}

/**
 * Shared session cache (preview + prerender jobs). Tests must use
 * `createRenderCache()` instead so counts never leak between cases.
 */
export const renderCache = createRenderCache();
