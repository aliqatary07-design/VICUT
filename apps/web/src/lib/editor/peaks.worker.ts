/**
 * Mission 23 — off-main-thread waveform peaks.
 *
 * Vite worker entry (`new Worker(new URL("./peaks.worker.ts", import.meta.url))`).
 * Imports ONLY the pure RMS math — never the DOM, React, or the store — so
 * the bundle stays small and the worker runs anywhere module workers run.
 *
 * Protocol (structured-cloneable, plain data both ways):
 *   main → worker: `{ type: "peaks", samples: Float32Array, buckets: number }`
 *   worker → main: `{ type: "peaks", peaks: number[] }`
 *                   `{ type: "failed", error: string }`
 *
 * Large audio files (tens of millions of samples) block the tab for
 * 10-100ms+ in the sync RMS loop; this worker moves that loop (plus the
 * normalization) off the timeline thread. AudioContext decoding still runs
 * on the caller side — callers pass decoded mono samples in.
 */

import { computePeaks, normalizePeaks } from "./audio.ts";

interface Scope {
  onmessage: ((event: MessageEvent) => void) | null;
  postMessage: (message: unknown, transfer?: Transferable[]) => void;
}

const scope = globalThis as unknown as Scope;

scope.onmessage = (event: MessageEvent) => {
  const msg = event.data as { type?: string; samples?: ArrayLike<number>; buckets?: number } | null;
  if (!msg || typeof msg !== "object" || msg.type !== "peaks") return;
  try {
    const buckets = Math.floor(msg.buckets ?? 0);
    if (!(buckets > 0)) throw new Error("buckets must be > 0");
    const samples = (msg.samples ?? []) as ArrayLike<number>;
    const peaks = normalizePeaks(computePeaks(samples, buckets));
    try {
      scope.postMessage({ type: "peaks", peaks });
    } catch {
      // The main thread went away — nothing left to report to.
    }
  } catch (error) {
    try {
      scope.postMessage({
        type: "failed",
        error: error instanceof Error ? error.message : String(error),
      });
    } catch {
      // Ignore teardown failures.
    }
  }
};
