/**
 * Mission 14 — render job abstraction.
 *
 * Framework-free and UI-independent: a job resolves every output frame of a
 * `RenderPlan` in chunks, reporting progress and honoring cancellation. The
 * per-frame sink (`onFrame`) and optional pixel backend stay caller-owned,
 * so the same job drives headless frame inspection in Node, canvas painting
 * in the browser, and (via `render.worker.ts`) off-main-thread execution.
 *
 * States: `queued → running → completed | cancelled | failed`.
 * - `cancel()` (or an aborted `signal`) stops cooperatively after the current
 *   chunk: already-delivered frames stay delivered, nothing half-applied.
 * - a throwing `onFrame`/backend surfaces as `failed` with the message.
 */
import type { RenderPlan } from "./export.ts";
import type { RenderBackend, RenderedFrame } from "./renderer.ts";
import { planFrameCount, planFrameTicks, resolveRenderFrame } from "./renderer.ts";

export type RenderJobStatus = "queued" | "running" | "completed" | "cancelled" | "failed";

export interface RenderJobOptions {
  /** External cancellation (wired to the job; the job never aborts it). */
  signal?: AbortSignal;
  /** Frames resolved per cooperative yield (default 10, min 1). */
  chunkFrames?: number;
  /** Yield point between chunks (default: a macrotask; injectable for tests). */
  yieldFn?: () => Promise<void> | void;
  /** Progress after each chunk (and once at completion). */
  onProgress?: (done: number, total: number) => void;
  /** Called in output order for every resolved frame (may be async). */
  onFrame?: (frame: RenderedFrame) => void | Promise<void>;
  /** Optional pixel sink: painted after `onFrame` for each frame. */
  backend?: RenderBackend;
  ctx?: CanvasRenderingContext2D;
}

export interface RenderJobResult {
  status: RenderJobStatus;
  done: number;
  total: number;
  error?: string;
}

export interface RenderJob {
  /** Current lifecycle state (mutates as the job runs). */
  status: RenderJobStatus;
  done: number;
  total: number;
  error?: string;
  /** Resolves when the job settles (never rejects — see `status`). */
  promise: Promise<RenderJobResult>;
  /** Cooperative cancel; safe to call from any state. */
  cancel: () => void;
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

/**
 * Start a render job immediately. The loop runs chunked (never blocks the
 * event loop for a whole timeline) and checks cancellation per chunk.
 */
export function createRenderJob(plan: RenderPlan, options: RenderJobOptions = {}): RenderJob {
  const total = planFrameCount(plan);
  const chunkFrames = Math.max(1, Math.floor(options.chunkFrames ?? 10));
  const yieldFn = options.yieldFn ?? defaultYield;
  const controller = new AbortController();
  const external = options.signal;
  if (external) {
    if (external.aborted) controller.abort();
    else external.addEventListener("abort", () => controller.abort(), { once: true });
  }

  const job: RenderJob = {
    status: "queued",
    done: 0,
    total,
    error: undefined,
    promise: Promise.resolve({ status: "queued" as RenderJobStatus, done: 0, total }),
    cancel: () => controller.abort(),
  };

  job.promise = (async (): Promise<RenderJobResult> => {
    job.status = "running";
    const times = planFrameTicks(plan);
    try {
      for (let i = 0; i < times.length; i++) {
        if (controller.signal.aborted) {
          job.status = "cancelled";
          return { status: job.status, done: job.done, total: job.total };
        }
        const frame = resolveRenderFrame(plan, times[i], i);
        try {
          await options.onFrame?.(frame);
          if (options.backend && options.ctx) {
            options.backend.drawFrame(options.ctx, frame, plan);
          }
        } catch (error) {
          job.status = "failed";
          job.error = error instanceof Error ? error.message : String(error);
          return { status: job.status, done: job.done, total: job.total, error: job.error };
        }
        job.done = i + 1;
        if (job.done % chunkFrames === 0 || job.done === times.length) {
          try {
            options.onProgress?.(job.done, job.total);
          } catch {
            // Progress observers must never fail a render.
          }
          if (job.done < times.length) await yieldFn();
        }
      }
      if (controller.signal.aborted) {
        job.status = "cancelled";
      } else {
        job.status = "completed";
        try {
          options.onProgress?.(job.done, job.total);
        } catch {
          // Ignore observer errors.
        }
      }
    } catch (error) {
      job.status = "failed";
      job.error = error instanceof Error ? error.message : String(error);
    }
    const result: RenderJobResult = { status: job.status, done: job.done, total: job.total };
    if (job.error !== undefined) result.error = job.error;
    return result;
  })();

  return job;
}

// ---------------------------------------------------------------------------
// Off-main-thread execution (Worker preferred, inline fallback)
// ---------------------------------------------------------------------------

export interface WorkerRenderCallbacks {
  onFrame?: (frame: RenderedFrame) => void;
  onProgress?: (done: number, total: number) => void;
  signal?: AbortSignal;
}

export interface WorkerRenderHandle {
  /** Resolves when the worker finishes (never rejects — see `status`). */
  promise: Promise<RenderJobResult>;
  cancel: () => void;
}

/** True when this environment can spawn a module Worker. */
export function canUseRenderWorker(): boolean {
  return typeof Worker === "function";
}

/**
 * Resolve every frame of `plan` inside a dedicated Worker (posts the plan
 * once, streams frames back). Falls back to `null` when Workers are
 * unavailable so callers can run `createRenderJob` inline instead.
 *
 * The worker script (`render.worker.ts`) only imports the pure frame math,
 * so it stays small and never touches the DOM.
 */
export function runRenderJobOnWorker(
  plan: RenderPlan,
  callbacks: WorkerRenderCallbacks = {},
): WorkerRenderHandle | null {
  if (!canUseRenderWorker()) return null;
  let worker: Worker | null = null;
  let settled = false;
  let done = 0;
  const total = planFrameCount(plan);
  try {
    worker = new Worker(new URL("./render.worker.ts", import.meta.url), { type: "module" });
  } catch {
    return null;
  }
  const active = worker as Worker;
  const promise = new Promise<RenderJobResult>((resolve) => {
    const finish = (result: RenderJobResult): void => {
      if (settled) return;
      settled = true;
      try {
        active.terminate();
      } catch {
        // Ignore teardown failures.
      }
      worker = null;
      resolve(result);
    };
    active.onmessage = (event: MessageEvent) => {
      const msg = event.data as
        | { type: "frame"; frame: RenderedFrame; done: number; total: number }
        | { type: "progress"; done: number; total: number }
        | { type: "done"; done: number; total: number }
        | { type: "cancelled"; done: number; total: number }
        | { type: "failed"; done: number; total: number; error: string };
      if (!msg || typeof msg !== "object") return;
      if (msg.type === "frame") {
        done = msg.done;
        try {
          callbacks.onFrame?.(msg.frame);
        } catch (error) {
          finish({
            status: "failed",
            done,
            total: msg.total,
            error: error instanceof Error ? error.message : String(error),
          });
          return;
        }
        try {
          callbacks.onProgress?.(msg.done, msg.total);
        } catch {
          // Observer errors never fail a render.
        }
      } else if (msg.type === "progress") {
        done = msg.done;
        try {
          callbacks.onProgress?.(msg.done, msg.total);
        } catch {
          // Ignore.
        }
      } else if (msg.type === "done") {
        finish({ status: "completed", done: msg.done, total: msg.total });
      } else if (msg.type === "cancelled") {
        finish({ status: "cancelled", done: msg.done, total: msg.total });
      } else if (msg.type === "failed") {
        finish({ status: "failed", done: msg.done, total: msg.total, error: msg.error });
      }
    };
    active.onerror = (event) => {
      const message =
        event instanceof ErrorEvent && event.message ? event.message : "render worker failed";
      finish({ status: "failed", done, total, error: message });
    };
    callbacks.signal?.addEventListener(
      "abort",
      () => {
        try {
          active.postMessage({ type: "cancel" });
        } catch {
          // Fall through to termination below.
        }
        finish({ status: "cancelled", done, total });
      },
      { once: true },
    );
    try {
      active.postMessage({ type: "render", plan });
    } catch (error) {
      finish({
        status: "failed",
        done: 0,
        total,
        error: error instanceof Error ? error.message : String(error),
      });
    }
  });
  return {
    promise,
    cancel: () => {
      try {
        active.postMessage({ type: "cancel" });
      } catch {
        // Ignore — termination below still stops the worker.
      }
      try {
        active.terminate();
      } catch {
        // Ignore.
      }
    },
  };
}
