/**
 * Mission 7 — persistent derived-data cache (waveforms + thumbnails).
 *
 * - Waveform peaks persist per asset in IDB (`waveformCache`), keyed by
 *   assetId and validated against the asset content hash: a hash change
 *   (relink/replace) invalidates instead of serving stale peaks.
 * - A bounded memory LRU fronts both caches so hot assets never touch IDB.
 * - Generation is async and chunked (non-blocking); concurrent requests for
 *   the same asset share one in-flight decode.
 * - Thumbnails persist for images (`thumbBlobs`); video poster frames need a
 *   seek pipeline and stay deferred (documented, not built).
 * - Without IDB (Node/tests), memory maps mirror the durable layer exactly,
 *   so reload/invalidation/corruption paths are fully testable.
 *
 * Zero npm dependencies. Session peak visuals are unchanged: computed peaks
 * still land in the `audio.ts` session cache that `WaveformStrip` renders.
 */
import {
  clearPeaks,
  DEFAULT_PEAK_BUCKETS,
  normalizePeaks,
  setPeaks,
} from "./audio.ts";
import { isIndexedDBAvailable } from "./persistence.ts";
import {
  deleteThumbRowIDB,
  deleteWaveformRowIDB,
  getThumbRowIDB,
  getWaveformRowIDB,
  listThumbRowsIDB,
  listWaveformRowsIDB,
  putThumbRowIDB,
  putWaveformRowIDB,
} from "./persistence.ts";

// ---------------------------------------------------------------------------
// Bounds
// ---------------------------------------------------------------------------

/** Session-hot waveform entries (asset count, not bytes — peaks are tiny). */
export const WAVEFORM_MEMORY_CAP = 64;
/** Durable waveform rows before oldest-first pruning. */
export const WAVEFORM_DURABLE_CAP = 200;
/** Session-hot thumbnails. */
export const THUMB_MEMORY_CAP = 64;
/** Durable thumbnail rows before oldest-first pruning. */
export const THUMB_DURABLE_CAP = 200;
/** Longest thumbnail edge (aspect preserved). */
export const THUMB_MAX_EDGE = 256;
/** Row format versions (unknown futures are treated as corrupt). */
const WAVEFORM_ROW_VERSION = 1;

// ---------------------------------------------------------------------------
// Memory LRU (insertion-ordered Maps; hits re-insert as most-recent)
// ---------------------------------------------------------------------------

interface WaveformEntry {
  hash: string;
  buckets: number;
  peaks: number[];
}

const waveformMemory = new Map<string, WaveformEntry>();
const thumbMemory = new Map<string, { blob: Blob; url: string }>();
const thumbListeners = new Set<() => void>();
let thumbVersion = 0;

function lruSet<K, V>(map: Map<K, V>, cap: number, key: K, value: V): void {
  if (map.has(key)) map.delete(key);
  map.set(key, value);
  while (map.size > cap) {
    const oldest = map.keys().next();
    if (oldest.done) break;
    map.delete(oldest.value as K);
  }
}

function touch<K, V>(map: Map<K, V>, key: K): V | undefined {
  const hit = map.get(key);
  if (hit === undefined) return undefined;
  map.delete(key);
  map.set(key, hit);
  return hit;
}

// No-IDB mirror of the durable layer (Node/tests). Cleared only by an
// explicit reset so "reload" tests can drop the LRU while rows survive.
const durableWaveforms = new Map<string, WaveformEntry & { updatedAt: string; v: number }>();
const durableThumbs = new Map<string, { blob: Blob; mimeType: string; updatedAt: string }>();

function nowIso(): string {
  return new Date().toISOString();
}

// ---------------------------------------------------------------------------
// Waveforms
// ---------------------------------------------------------------------------

export type WaveformSource = "memory" | "durable" | "fresh";

export interface WaveformResult {
  peaks: number[];
  source: WaveformSource;
}

function validWaveformRow(row: unknown): row is WaveformEntry & { updatedAt: string } {
  if (!row || typeof row !== "object") return false;
  const r = row as Record<string, unknown>;
  return (
    typeof r.hash === "string" &&
    r.hash.length > 0 &&
    Number.isInteger(r.buckets) &&
    (r.buckets as number) > 0 &&
    Array.isArray(r.peaks) &&
    (r.peaks as unknown[]).every((p) => typeof p === "number" && Number.isFinite(p)) &&
    (r as { v?: unknown }).v === WAVEFORM_ROW_VERSION
  );
}

async function readDurableWaveform(assetId: string): Promise<(WaveformEntry & { updatedAt: string }) | null> {
  if (isIndexedDBAvailable()) {
    try {
      const row = await getWaveformRowIDB(assetId);
      return row && validWaveformRow(row) ? { ...row } : null;
    } catch {
      return null;
    }
  }
  const hit = durableWaveforms.get(assetId);
  return hit && validWaveformRow(hit) ? { ...hit, peaks: [...hit.peaks] } : null;
}

async function writeDurableWaveform(
  assetId: string,
  entry: WaveformEntry,
): Promise<void> {
  const stored = { ...entry, peaks: [...entry.peaks], updatedAt: nowIso(), v: WAVEFORM_ROW_VERSION };
  if (isIndexedDBAvailable()) {
    try {
      await putWaveformRowIDB({
        id: assetId,
        hash: stored.hash,
        buckets: stored.buckets,
        peaks: stored.peaks,
        updatedAt: stored.updatedAt,
        v: WAVEFORM_ROW_VERSION,
      });
      await pruneWaveformDurable();
      return;
    } catch {
      // Quota/closed DB: memory LRU still serves this session.
      return;
    }
  }
  durableWaveforms.set(assetId, stored);
  pruneMemoryDurable(durableWaveforms, WAVEFORM_DURABLE_CAP);
}

function pruneMemoryDurable<K, V extends { updatedAt: string }>(map: Map<K, V>, cap: number): void {
  if (map.size <= cap) return;
  const ordered = [...map.entries()].sort((a, b) => (a[1].updatedAt < b[1].updatedAt ? -1 : 1));
  for (let i = 0; i < ordered.length - cap; i++) map.delete(ordered[i][0]);
}

async function pruneWaveformDurable(): Promise<void> {
  try {
    const rows = await listWaveformRowsIDB();
    if (rows.length <= WAVEFORM_DURABLE_CAP) return;
    const ordered = [...rows].sort((a, b) => (a.updatedAt < b.updatedAt ? -1 : 1));
    for (let i = 0; i < ordered.length - WAVEFORM_DURABLE_CAP; i++) {
      await deleteWaveformRowIDB(ordered[i].id);
    }
  } catch {
    // Pruning is best-effort; a full cache still serves correctly.
  }
}

/** In-flight decodes, shared by concurrent requests for the same asset. */
const waveformInflight = new Map<string, Promise<WaveformResult>>();

export interface ComputeWaveformOptions {
  buckets?: number;
  /**
   * Byte source (defaults to the asset's stored bytes). Tests inject fakes;
   * callers must NOT pass already-detached buffers.
   */
  readBytes?: (assetId: string) => Promise<ArrayBuffer>;
  /** Content hash override (defaults to the asset record's hash). */
  hash?: string;
  /**
   * Decoder override (defaults to the browser AudioContext path).
   * Receives a private copy of the bytes; may detach it.
   */
  decode?: (bytes: ArrayBuffer, buckets: number) => Promise<number[]>;
}

/**
 * Peaks for an asset, preferring memory → durable → fresh decode (chunked,
 * non-blocking). Hits populate the session cache so existing visuals render
 * unchanged. Hash mismatches invalidate instead of serving stale peaks.
 */
export async function getOrComputeWaveform(
  assetId: string,
  opts: ComputeWaveformOptions = {},
): Promise<WaveformResult> {
  const buckets = Math.floor(opts.buckets ?? DEFAULT_PEAK_BUCKETS);
  if (!(buckets > 0)) throw new Error("buckets must be > 0");

  const cached = waveformInflight.get(assetId);
  if (cached) return cached;
  const job = computeWaveform(assetId, buckets, opts);
  waveformInflight.set(assetId, job);
  try {
    return await job;
  } finally {
    if (waveformInflight.get(assetId) === job) waveformInflight.delete(assetId);
  }
}

async function computeWaveform(
  assetId: string,
  buckets: number,
  opts: ComputeWaveformOptions,
): Promise<WaveformResult> {
  const { getAssetRecord } = await import("./assets.ts");
  const record = await getAssetRecord(assetId);
  if (!record) throw new Error(`asset not found: ${assetId}`);
  const hash = opts.hash ?? record.hash;
  if (!hash) throw new Error(`no content hash for asset: ${assetId} (reimport required)`);

  const mem = touch(waveformMemory, assetId);
  if (mem && mem.hash === hash && mem.buckets === buckets) {
    setPeaks(assetId, mem.peaks);
    return { peaks: [...mem.peaks], source: "memory" };
  }

  const durable = await readDurableWaveform(assetId);
  if (durable && durable.hash === hash && durable.buckets === buckets) {
    lruSet(waveformMemory, WAVEFORM_MEMORY_CAP, assetId, {
      hash: durable.hash,
      buckets: durable.buckets,
      peaks: [...durable.peaks],
    });
    setPeaks(assetId, durable.peaks);
    return { peaks: [...durable.peaks], source: "durable" };
  }

  // Fresh decode: stored bytes (validates size/presence) → chunked peaks.
  const { readAssetBytes } = await import("./assets.ts");
  const read = opts.readBytes ?? readAssetBytes;
  const bytes = await read(assetId);
  const decode = opts.decode ?? (await import("./audio.ts")).decodePeaksFromBytes;
  const peaks = normalizePeaks(await decode(bytes.slice(0), buckets));
  const entry: WaveformEntry = { hash, buckets, peaks: [...peaks] };
  lruSet(waveformMemory, WAVEFORM_MEMORY_CAP, assetId, { ...entry, peaks: [...peaks] });
  await writeDurableWaveform(assetId, entry);
  setPeaks(assetId, peaks);
  return { peaks: [...peaks], source: "fresh" };
}

/**
 * Store externally-computed peaks (tests, future workers). Validates shape;
 * corrupt payloads are rejected, never cached.
 */
export async function storeComputedPeaks(
  assetId: string,
  hash: string,
  buckets: number,
  peaks: ArrayLike<number>,
): Promise<void> {
  if (!hash) throw new Error("hash required");
  const count = Math.floor(buckets);
  if (!(count > 0)) throw new Error("buckets must be > 0");
  const clean = Array.from(peaks);
  if (clean.length !== count || !clean.every((p) => typeof p === "number" && Number.isFinite(p))) {
    throw new Error("peaks must be finite numbers matching buckets");
  }
  const entry: WaveformEntry = { hash, buckets: count, peaks: normalizePeaks(clean) };
  lruSet(waveformMemory, WAVEFORM_MEMORY_CAP, assetId, { ...entry, peaks: [...entry.peaks] });
  await writeDurableWaveform(assetId, entry);
  setPeaks(assetId, entry.peaks);
}

/** Drop cached waveform state for an asset (relink/delete). Never throws. */
export async function evictWaveform(assetId: string): Promise<void> {
  waveformMemory.delete(assetId);
  try {
    if (isIndexedDBAvailable()) await deleteWaveformRowIDB(assetId);
    else durableWaveforms.delete(assetId);
  } catch {
    // Best-effort; a stale row fails hash validation on next read anyway.
  }
}

// ---------------------------------------------------------------------------
// Thumbnails (images; video posters need a seek pipeline — deferred)
// ---------------------------------------------------------------------------

export interface ThumbResult {
  url: string;
  /** True when generated this call (false = served from cache). */
  fresh: boolean;
}

function thumbCacheKey(assetId: string): string {
  return assetId;
}

function getCachedThumbUrl(assetId: string): string | undefined {
  const hit = touch(thumbMemory, thumbCacheKey(assetId));
  return hit?.url;
}

/** Session thumbnail URL if cached (undefined = not generated yet). */
export function peekThumbUrl(assetId: string): string | undefined {
  return getCachedThumbUrl(assetId);
}

/**
 * Mission 23 — render-path thumbnail read WITHOUT LRU reordering.
 * `peekThumbUrl` touches (re-inserts) on every call, so calling it during
 * React render for every browser row churns LRU order as a render side
 * effect. Rows should use this pure read; actual uses (warm/open) keep the
 * touching variant so recency still reflects real access.
 */
export function peekThumbUrlClean(assetId: string): string | undefined {
  return thumbMemory.get(thumbCacheKey(assetId))?.url;
}

export function subscribeThumbs(listener: () => void): () => void {
  thumbListeners.add(listener);
  return () => {
    thumbListeners.delete(listener);
  };
}

export function thumbsVersion(): number {
  return thumbVersion;
}

function notifyThumbs(): void {
  thumbVersion += 1;
  for (const l of thumbListeners) l();
}

function dropThumbUrl(assetId: string): void {
  const hit = thumbMemory.get(thumbCacheKey(assetId));
  if (!hit) return;
  thumbMemory.delete(assetId);
  try {
    const revoke = (globalThis.URL as unknown as { revokeObjectURL?: (u: string) => void })
      .revokeObjectURL;
    revoke?.call(globalThis.URL, hit.url);
  } catch {
    // Already revoked / unsupported — ignore.
  }
}

/**
 * Decode an image Blob to a bounded JPEG thumbnail Blob (browser only:
 * needs createImageBitmap + canvas). Returns null outside browsers.
 */
export async function renderImageThumbnail(source: Blob, maxEdge = THUMB_MAX_EDGE): Promise<Blob | null> {
  try {
    const g = globalThis as unknown as {
      createImageBitmap?: (b: Blob) => Promise<ImageBitmap>;
      document?: Document;
    };
    if (typeof g.createImageBitmap !== "function" || !g.document) return null;
    const bitmap = await g.createImageBitmap(source);
    try {
      const scale = Math.min(1, maxEdge / Math.max(1, Math.max(bitmap.width, bitmap.height)));
      const w = Math.max(1, Math.round(bitmap.width * scale));
      const h = Math.max(1, Math.round(bitmap.height * scale));
      const canvas = g.document.createElement("canvas");
      canvas.width = w;
      canvas.height = h;
      const ctx = canvas.getContext("2d");
      if (!ctx) return null;
      ctx.drawImage(bitmap, 0, 0, w, h);
      return await new Promise<Blob | null>((resolve) => {
        try {
          canvas.toBlob((blob) => resolve(blob), "image/jpeg", 0.82);
        } catch {
          resolve(null);
        }
      });
    } finally {
      try {
        bitmap.close();
      } catch {
        // Older browsers lack close() — GC handles it.
      }
    }
  } catch {
    return null;
  }
}

function createSessionUrl(blob: Blob): string | null {
  try {
    const create = (globalThis.URL as unknown as { createObjectURL?: (b: Blob) => string })
      .createObjectURL;
    if (typeof create !== "function") return null;
    return create.call(globalThis.URL, blob);
  } catch {
    return null;
  }
}

async function readDurableThumb(assetId: string): Promise<{ blob: Blob; mimeType: string } | null> {
  if (isIndexedDBAvailable()) {
    try {
      const row = await getThumbRowIDB(assetId);
      if (!row || !(row.blob instanceof Blob)) return null;
      return { blob: row.blob, mimeType: row.mimeType };
    } catch {
      return null;
    }
  }
  const hit = durableThumbs.get(assetId);
  return hit ? { blob: hit.blob, mimeType: hit.mimeType } : null;
}

async function writeDurableThumb(assetId: string, blob: Blob, mimeType: string): Promise<void> {
  const updatedAt = nowIso();
  if (isIndexedDBAvailable()) {
    try {
      await putThumbRowIDB({ id: assetId, blob, mimeType, updatedAt });
      const rows = await listThumbRowsIDB();
      if (rows.length > THUMB_DURABLE_CAP) {
        const ordered = [...rows].sort((a, b) => (a.updatedAt < b.updatedAt ? -1 : 1));
        for (let i = 0; i < ordered.length - THUMB_DURABLE_CAP; i++) {
          await deleteThumbRowIDB(ordered[i].id);
        }
      }
      return;
    } catch {
      return;
    }
  }
  durableThumbs.set(assetId, { blob, mimeType, updatedAt });
  if (durableThumbs.size > THUMB_DURABLE_CAP) {
    const ordered = [...durableThumbs.entries()].sort((a, b) =>
      a[1].updatedAt < b[1].updatedAt ? -1 : 1,
    );
    for (let i = 0; i < ordered.length - THUMB_DURABLE_CAP; i++) durableThumbs.delete(ordered[i][0]);
  }
}

/**
 * Thumbnail URL for an image asset: memory → durable → null (caller
 * generates via `renderImageThumbnail` + `storeThumbBlob`, e.g. at import).
 */
export async function getThumbUrl(assetId: string): Promise<ThumbResult | null> {
  const mem = getCachedThumbUrl(assetId);
  if (mem) return { url: mem, fresh: false };
  const durable = await readDurableThumb(assetId);
  if (!durable) return null;
  const url = createSessionUrl(durable.blob);
  if (!url) return null;
  dropThumbUrl(assetId);
  thumbMemory.set(thumbCacheKey(assetId), { blob: durable.blob, url });
  while (thumbMemory.size > THUMB_MEMORY_CAP) {
    const oldest = thumbMemory.keys().next();
    if (oldest.done) break;
    dropThumbUrl(oldest.value);
  }
  notifyThumbs();
  return { url, fresh: false };
}

/** Persist a generated thumbnail Blob and publish its session URL. */
export async function storeThumbBlob(assetId: string, blob: Blob): Promise<string | null> {
  const url = createSessionUrl(blob);
  await writeDurableThumb(assetId, blob, blob.type || "image/jpeg");
  if (url) {
    // Replace + bound the session cache, revoking evicted URLs (no leaks).
    dropThumbUrl(assetId);
    thumbMemory.set(thumbCacheKey(assetId), { blob, url });
    while (thumbMemory.size > THUMB_MEMORY_CAP) {
      const oldest = thumbMemory.keys().next();
      if (oldest.done) break;
      dropThumbUrl(oldest.value);
    }
    notifyThumbs();
    return url;
  }
  return null;
}

/** Drop cached thumbnail state for an asset (relink/delete). Never throws. */
export async function evictThumb(assetId: string): Promise<void> {
  dropThumbUrl(assetId);
  try {
    if (isIndexedDBAvailable()) await deleteThumbRowIDB(assetId);
    else durableThumbs.delete(assetId);
  } catch {
    // Best-effort.
  }
}

/** Drop all derived cache state for an asset (bytes replaced/removed). */
export async function evictDerivedCache(assetId: string): Promise<void> {
  clearPeaks(assetId);
  await evictWaveform(assetId);
  await evictThumb(assetId);
}

// ---------------------------------------------------------------------------
// Test hooks
// ---------------------------------------------------------------------------

export function __resetMediacacheForTests(clearDurable = true): void {
  waveformMemory.clear();
  waveformInflight.clear();
  for (const id of [...thumbMemory.keys()]) dropThumbUrl(id);
  thumbMemory.clear();
  if (clearDurable) {
    durableWaveforms.clear();
    durableThumbs.clear();
  }
}

/** Direct durable-row access for corruption injection (tests). */
export function __writeWaveformDurableForTests(
  assetId: string,
  row: WaveformEntry & { updatedAt: string; v?: unknown },
): void {
  durableWaveforms.set(assetId, {
    ...row,
    v: typeof row.v === "number" ? row.v : WAVEFORM_ROW_VERSION,
  });
}

export function __waveformMemorySizeForTests(): number {
  return waveformMemory.size;
}

export function __durableWaveformCountForTests(): number {
  return durableWaveforms.size;
}

// Re-export the chunked builder for direct large-file tests.
export { computePeaksChunked } from "./audio.ts";
