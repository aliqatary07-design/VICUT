/**
 * Phase 2 — audio waveforms. Pure math + session cache, zero deps.
 * Decoding (`decodePeaksFromFile`) needs a browser AudioContext; everything
 * else runs in Node/tests. Peaks are RMS per bucket (like the classic editor).
 */

export const DEFAULT_PEAK_BUCKETS = 512;

/** RMS (0..~1) per bucket across mono samples. */
export function computePeaks(samples: ArrayLike<number>, buckets: number): number[] {
  const count = Math.floor(buckets);
  if (!(count > 0)) return [];
  const n = samples.length;
  if (n === 0) return new Array(count).fill(0);
  const out = new Array<number>(count).fill(0);
  const perBucket = n / count;
  for (let b = 0; b < count; b++) {
    const start = Math.floor(b * perBucket);
    const end = Math.max(start + 1, Math.floor((b + 1) * perBucket));
    let sum = 0;
    for (let i = start; i < end && i < n; i++) {
      const v = samples[i];
      sum += v * v;
    }
    out[b] = Math.sqrt(sum / (end - start));
  }
  return out;
}

/** Scale so the loudest bucket is 1 (no-op on silence). */
export function normalizePeaks(peaks: ArrayLike<number>): number[] {
  let max = 0;
  for (let i = 0; i < peaks.length; i++) max = Math.max(max, Math.abs(peaks[i]));
  if (!(max > 0)) return Array.from(peaks, () => 0);
  return Array.from(peaks, (v) => v / max);
}

/** Max-pool down to `target` buckets for cheap per-pixel rendering. */
export function downsamplePeaks(peaks: ArrayLike<number>, target: number): number[] {
  const t = Math.floor(target);
  if (!(t > 0)) return [];
  if (peaks.length <= t) return Array.from(peaks);
  const out = new Array<number>(t).fill(0);
  const per = peaks.length / t;
  for (let i = 0; i < t; i++) {
    const start = Math.floor(i * per);
    const end = Math.max(start + 1, Math.floor((i + 1) * per));
    let m = 0;
    for (let j = start; j < end && j < peaks.length; j++) m = Math.max(m, Math.abs(peaks[j]));
    out[i] = m;
  }
  return out;
}

/**
 * Chunked RMS computation with identical output to `computePeaks`.
 * Yields to the event loop between slices so large files don't block the tab;
 * generation pipelines should prefer this over the sync version.
 *
 * Mission 23 — adaptive slicing: the default slice budget targets a handful
 * of yields per file (not `buckets/32` fixed turns) so a 5M-sample decode
 * pays ~4 macrotasks instead of 16+. Callers with a known frame budget can
 * still pass an explicit `bucketsPerSlice`; `yieldFn` is injectable for
 * tests/workers.
 */
export async function computePeaksChunked(
  samples: ArrayLike<number>,
  buckets: number,
  bucketsPerSlice?: number,
  yieldFn?: () => Promise<void> | void,
): Promise<number[]> {
  const count = Math.floor(buckets);
  if (!(count > 0)) return [];
  const n = samples.length;
  if (n === 0) return new Array(count).fill(0);
  const out = new Array<number>(count).fill(0);
  const perBucket = n / count;
  const yieldOne = yieldFn ?? defaultPeaksYield;
  // Default: ~8 slices total (bounded 64..512 buckets per slice) — enough to
  // keep the tab responsive without the 70x overhead of 32-bucket slices.
  const slice =
    bucketsPerSlice !== undefined
      ? Math.max(1, Math.floor(bucketsPerSlice))
      : Math.min(512, Math.max(64, Math.ceil(count / 8)));
  for (let base = 0; base < count; base += slice) {
    for (let b = base; b < Math.min(base + slice, count); b++) {
      const start = Math.floor(b * perBucket);
      const end = Math.max(start + 1, Math.floor((b + 1) * perBucket));
      let sum = 0;
      for (let i = start; i < end && i < n; i++) {
        const v = samples[i];
        sum += v * v;
      }
      out[b] = Math.sqrt(sum / (end - start));
    }
    if (base + slice < count) await yieldOne();
  }
  return out;
}

function defaultPeaksYield(): Promise<void> {
  return new Promise<void>((resolve) => {
    try {
      setTimeout(() => resolve(), 0);
    } catch {
      resolve();
    }
  });
}

/**
 * Mission 23 — worker-offloaded RMS peaks for large audio files.
 *
 * The sync loop blocks the tab (~5ms per 5M samples; a 1h 48kHz mono file
 * is ~170M samples ≈ 170ms of jank). This posts a COPY of the samples to
 * `peaks.worker.ts` (the caller's buffer is never detached) and resolves
 * with normalized peaks. Returns `null` when Workers are unavailable or the
 * round-trip fails so callers can fall back to `computePeaksChunked` inline
 * — the same contract as `runRenderJobOnWorker` (see `render-job.ts`).
 */
export function canUsePeaksWorker(): boolean {
  return typeof Worker === "function";
}

export async function computePeaksInWorker(
  samples: ArrayLike<number>,
  buckets: number,
): Promise<number[] | null> {
  const count = Math.floor(buckets);
  if (!(count > 0)) throw new Error("buckets must be > 0");
  if (!canUsePeaksWorker()) return null;
  let worker: Worker | null = null;
  try {
    worker = new Worker(new URL("./peaks.worker.ts", import.meta.url), { type: "module" });
  } catch {
    return null;
  }
  const active = worker as Worker;
  // Copy (never detach the caller's buffer) — transfer the copy instead.
  let copy: Float32Array;
  try {
    copy = samples instanceof Float32Array ? samples.slice() : Float32Array.from(samples);
  } catch {
    try {
      active.terminate();
    } catch {
      // Ignore.
    }
    return null;
  }
  return new Promise<number[] | null>((resolve) => {
    let settled = false;
    const finish = (value: number[] | null): void => {
      if (settled) return;
      settled = true;
      try {
        active.terminate();
      } catch {
        // Ignore teardown failures.
      }
      resolve(value);
    };
    const timer = setTimeout(() => finish(null), 30000);
    active.onmessage = (event: MessageEvent) => {
      const msg = event.data as { type?: string; peaks?: number[] } | null;
      if (!msg || typeof msg !== "object") return;
      if (msg.type === "peaks" && Array.isArray(msg.peaks)) {
        clearTimeout(timer);
        finish([...msg.peaks]);
      } else if (msg.type === "failed") {
        clearTimeout(timer);
        finish(null);
      }
    };
    active.onerror = () => {
      clearTimeout(timer);
      finish(null);
    };
    try {
      active.postMessage({ type: "peaks", samples: copy, buckets: count }, [copy.buffer]);
    } catch {
      clearTimeout(timer);
      finish(null);
    }
  });
}

/**
 * Mission 23 — memoized waveform level-of-detail.
 * Timeline strips re-render at 60Hz during scrub/playback; without a cache
 * every audio clip re-runs the max-pool downsample per render (100 clips ≈
 * 1ms of pure waste per frame). Results are memoized per peaks-array
 * identity + target (WeakMap, so evicted peaks GC cleanly); the inner map
 * keeps ≤8 widths per asset (width-adaptive LOD reuses neighboring widths).
 */
const downsampleMemo = new WeakMap<ArrayLike<number>, Map<number, number[]>>();

export function downsamplePeaksMemo(peaks: ArrayLike<number>, target: number): number[] {
  const t = Math.floor(target);
  if (!(t > 0)) return [];
  if (peaks.length <= t) return Array.from(peaks);
  let perTarget = downsampleMemo.get(peaks);
  if (!perTarget) {
    perTarget = new Map<number, number[]>();
    downsampleMemo.set(peaks, perTarget);
  }
  const hit = perTarget.get(t);
  if (hit) return hit;
  const computed = downsamplePeaks(peaks, t);
  perTarget.set(t, computed);
  while (perTarget.size > 8) {
    const oldest = perTarget.keys().next();
    if (oldest.done) break;
    perTarget.delete(oldest.value);
  }
  return computed;
}

// ---- session cache (assetId → normalized peaks) + subscription ----

const cache = new Map<string, number[]>();
const listeners = new Set<() => void>();
let version = 0;

export function getPeaks(assetId: string): number[] | undefined {
  return cache.get(assetId);
}

export function setPeaks(assetId: string, peaks: ArrayLike<number>): void {
  cache.set(assetId, normalizePeaks(peaks));
  version += 1;
  for (const l of listeners) l();
}

export function clearPeaks(assetId?: string): void {
  if (assetId) cache.delete(assetId);
  else cache.clear();
  version += 1;
  for (const l of listeners) l();
}

export function subscribePeaks(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function peaksVersion(): number {
  return version;
}

/**
 * Decode raw audio/video bytes to normalized peaks (browser only).
 * Mixes all channels to mono. Throws a clear error outside browsers.
 * Cache pipelines prefer this over the File variant (works post-reload).
 */
export async function decodePeaksFromBytes(
  bytes: ArrayBuffer,
  buckets = DEFAULT_PEAK_BUCKETS,
): Promise<number[]> {
  const AC =
    typeof window !== "undefined"
      ? (window.AudioContext ??
        (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext)
      : undefined;
  if (!AC) throw new Error("waveform decode needs a browser AudioContext");
  const context = new AC();
  try {
    const buffer = await context.decodeAudioData(bytes.slice(0));
    const width = buffer.length;
    const mono = new Float32Array(width);
    for (let ch = 0; ch < buffer.numberOfChannels; ch++) {
      const data = buffer.getChannelData(ch);
      for (let i = 0; i < width; i++) mono[i] += data[i] / buffer.numberOfChannels;
    }
    return normalizePeaks(await computePeaksChunked(mono, buckets));
  } finally {
    void context.close().catch(() => {});
  }
}

/**
 * Decode an audio/video file to normalized peaks (browser only).
 * Mixes all channels to mono. Throws a clear error outside browsers.
 */
export async function decodePeaksFromFile(
  file: File,
  buckets = DEFAULT_PEAK_BUCKETS,
): Promise<number[]> {
  const bytes = await file.arrayBuffer();
  return decodePeaksFromBytes(bytes, buckets);
}
