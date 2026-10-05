/**
 * Mission 14 — off-main-thread frame resolver.
 *
 * Vite worker entry (`new Worker(new URL("./render.worker.ts", import.meta.url))`).
 * Imports ONLY the pure frame math — never the DOM, React, or the store —
 * so the bundle stays small and the worker runs anywhere module workers run.
 *
 * Protocol (structured-cloneable, plain data both ways):
 *   main → worker: `{ type: "render", plan }` | `{ type: "cancel" }`
 *   worker → main: `{ type: "frame", frame, done, total }`
 *                   `{ type: "done", done, total }`
 *                   `{ type: "cancelled", done, total }`
 *                   `{ type: "failed", done, total, error }`
 */
import type { RenderPlan } from "./export.ts";
import { planFrameTicks, resolveRenderFrame } from "./renderer.ts";

interface Scope {
  onmessage: ((event: MessageEvent) => void) | null;
  postMessage: (message: unknown) => void;
}

const scope = globalThis as unknown as Scope;
let cancelled = false;

function post(message: unknown): void {
  try {
    scope.postMessage(message);
  } catch {
    // The main thread went away — nothing left to report to.
  }
}

scope.onmessage = (event: MessageEvent) => {
  const msg = event.data as { type?: string; plan?: RenderPlan } | null;
  if (!msg || typeof msg !== "object") return;
  if (msg.type === "cancel") {
    cancelled = true;
    return;
  }
  if (msg.type !== "render" || !msg.plan) return;
  cancelled = false;
  const plan = msg.plan;
  void (async () => {
    try {
      const times = planFrameTicks(plan);
      const total = times.length;
      for (let i = 0; i < total; i++) {
        if (cancelled) {
          post({ type: "cancelled", done: i, total });
          return;
        }
        const frame = resolveRenderFrame(plan, times[i], i);
        post({ type: "frame", frame, done: i + 1, total });
        // Cooperative yield so a queued `cancel` is observed promptly.
        if (i % 8 === 7) {
          await new Promise<void>((resolve) => {
            try {
              setTimeout(resolve, 0);
            } catch {
              resolve();
            }
          });
        }
      }
      post({ type: "done", done: total, total });
    } catch (error) {
      post({
        type: "failed",
        done: 0,
        total: 0,
        error: error instanceof Error ? error.message : String(error),
      });
    }
  })();
};
