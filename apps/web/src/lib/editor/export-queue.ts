/**
 * Mission 15 — render queue (framework-free).
 *
 * A sequential FIFO queue for export jobs: one runs at a time, the rest
 * wait. Framework-free and UI-independent — the UI subscribes to snapshots
 * (or polls `getSnapshot()`); jobs are plain async functions with progress
 * and an AbortSignal. MP4-specific wiring (validation gate + backend
 * dispatch) lives in `export-mp4-run.ts`; this module never imports it.
 */
import { generateId } from "./project.ts";
import type { Mp4ExportPhase } from "./export-mp4.ts";

export type QueuedJobStatus = "queued" | "running" | "completed" | "cancelled" | "failed";

export interface QueuedJobProgress {
  done: number;
  total: number;
  phase: Mp4ExportPhase;
}

export interface QueuedJobCallbacks {
  signal: AbortSignal;
  onProgress: (progress: QueuedJobProgress) => void;
}

export interface QueuedJobResult {
  /** Result blob kind (callers downcast — the queue stays format-agnostic). */
  mime: string;
  bytes: number;
  backend: string;
  frames: number;
}

export interface QueuedJob {
  id: string;
  name: string;
  status: QueuedJobStatus;
  progress: QueuedJobProgress;
  error?: string;
  result?: QueuedJobResult;
  createdAt: number;
  finishedAt?: number;
}

export interface ExportQueueSnapshot {
  jobs: QueuedJob[];
  runningId: string | null;
}

export type ExportQueueListener = (snapshot: ExportQueueSnapshot) => void;

/**
 * The unit of queued work. Resolves with the export result; rejects on
 * failure. Cancellation arrives via `callbacks.signal` — jobs MUST honor it
 * (the queue maps an abort-settled job to `cancelled`, anything else thrown
 * to `failed`).
 */
export type QueuedJobFn = (callbacks: QueuedJobCallbacks) => Promise<QueuedJobResult>;

export interface ExportQueue {
  enqueue(name: string, run: QueuedJobFn): string;
  /** Cancel a queued (drops it) or running (aborts it) job. */
  cancel(id: string): boolean;
  /** Forget a finished job (completed/cancelled/failed). */
  remove(id: string): boolean;
  /** Forget all finished jobs. */
  clearFinished(): void;
  subscribe(listener: ExportQueueListener): () => void;
  getSnapshot(): ExportQueueSnapshot;
}

interface JobRecord {
  job: QueuedJob;
  run: QueuedJobFn;
  controller: AbortController;
}

export function createExportQueue(): ExportQueue {
  const records = new Map<string, JobRecord>();
  const order: string[] = [];
  const listeners = new Set<ExportQueueListener>();
  let runningId: string | null = null;
  let pumping = false;

  function snapshot(): ExportQueueSnapshot {
    return {
      jobs: order
        .map((id) => records.get(id)?.job)
        .filter((job): job is QueuedJob => job !== undefined)
        .map((job) => ({ ...job, progress: { ...job.progress } })),
      runningId,
    };
  }

  function emit(): void {
    const snap = snapshot();
    for (const listener of [...listeners]) {
      try {
        listener(snap);
      } catch {
        // A broken subscriber must never stall the queue.
      }
    }
  }

  async function pump(): Promise<void> {
    if (pumping || runningId !== null) return;
    const next = order
      .map((id) => records.get(id))
      .find((record) => record?.job.status === "queued");
    if (!next) return;
    pumping = true;
    runningId = next.job.id;
    next.job.status = "running";
    emit();
    try {
      const result = await next.run({
        signal: next.controller.signal,
        onProgress: (progress) => {
          next.job.progress = { ...progress };
          emit();
        },
      });
      if (next.controller.signal.aborted) {
        next.job.status = "cancelled";
      } else {
        next.job.status = "completed";
        next.job.result = result;
      }
    } catch (error) {
      const name = (error as { name?: string } | null)?.name;
      if (
        next.controller.signal.aborted ||
        name === "Mp4ExportCancelled" ||
        name === "AbortError"
      ) {
        next.job.status = "cancelled";
      } else {
        next.job.status = "failed";
        next.job.error = error instanceof Error ? error.message : String(error);
      }
    } finally {
      next.job.finishedAt = Date.now();
      next.job.progress = { ...next.job.progress, phase: "done" };
      runningId = null;
      pumping = false;
      emit();
      void pump();
    }
  }

  return {
    enqueue(name: string, run: QueuedJobFn): string {
      const id = generateId("export");
      const record: JobRecord = {
        job: {
          id,
          name,
          status: "queued",
          progress: { done: 0, total: 0, phase: "preparing" },
          createdAt: Date.now(),
        },
        run,
        controller: new AbortController(),
      };
      records.set(id, record);
      order.push(id);
      emit();
      void pump();
      return id;
    },
    cancel(id: string): boolean {
      const record = records.get(id);
      if (!record) return false;
      if (record.job.status === "queued") {
        record.job.status = "cancelled";
        record.job.finishedAt = Date.now();
        emit();
        return true;
      }
      if (record.job.status === "running") {
        record.controller.abort();
        return true;
      }
      return false;
    },
    remove(id: string): boolean {
      const record = records.get(id);
      if (!record) return false;
      if (record.job.status === "queued" || record.job.status === "running") return false;
      records.delete(id);
      const at = order.indexOf(id);
      if (at >= 0) order.splice(at, 1);
      emit();
      return true;
    },
    clearFinished(): void {
      for (const [id, record] of [...records]) {
        if (record.job.status !== "queued" && record.job.status !== "running") {
          records.delete(id);
          const at = order.indexOf(id);
          if (at >= 0) order.splice(at, 1);
        }
      }
      emit();
    },
    subscribe(listener: ExportQueueListener): () => void {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    getSnapshot(): ExportQueueSnapshot {
      return snapshot();
    },
  };
}
