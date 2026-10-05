/**
 * Mission 15 — MP4 export dispatcher (browser wiring point).
 *
 * `runMp4Export()` is the single entry the UI/queue calls: validate the
 * plan+settings (hard gate — errors throw before any backend starts),
 * resolve the output spec, render the offline audio mix, pick the best
 * available backend (WebCodecs H.264/AAC → MediaRecorder MP4), and run it.
 *
 * Unlike `export-mp4.ts` this module is browser-oriented (imports the
 * backends + mp4-muxer types); the zero-dep verify script covers the pure
 * planning layer instead, and vitest covers this dispatcher with fakes.
 */
import {
  chooseMp4Backend,
  detectMp4Capabilities,
  isMp4ExportCancelled,
  Mp4ExportCancelled,
  Mp4ExportError,
  mp4ValidationErrors,
  resolveMp4OutputSpec,
  validateMp4Export,
  type Mp4BackendKind,
  type Mp4Capabilities,
  type Mp4ExportProgress,
  type Mp4ExportSettings,
  type Mp4ExportStats,
  type Mp4OutputSpec,
  type Mp4ValidationIssue,
} from "./export-mp4.ts";
import { exportMp4ViaRecorder, type RecorderDeps } from "./export-mp4-recorder.ts";
import { exportMp4ViaWebCodecs, type WebCodecsDeps } from "./export-mp4-webcodecs.ts";
import {
  renderOfflineMix,
  planOfflineAudioMix,
  type OfflineMixDeps,
  type OfflineRenderedBuffer,
} from "./export-audio.ts";
import type { PaintSourceResolver } from "./export-painter.ts";
import type { RenderPlan } from "./export.ts";
import type { Project } from "./types.ts";
import type { ExportQueue, QueuedJobCallbacks, QueuedJobResult } from "./export-queue.ts";

export interface Mp4RunDeps {
  resolver: PaintSourceResolver;
  audio?: OfflineMixDeps;
  webcodecs?: WebCodecsDeps;
  recorder?: RecorderDeps;
  capabilities?: Mp4Capabilities;
}

export interface Mp4RunCallbacks {
  signal?: AbortSignal;
  onProgress?: (progress: Mp4ExportProgress) => void;
}

export interface Mp4RunResult {
  blob: Blob;
  stats: Mp4ExportStats;
  /** Warnings from validation (export proceeded — errors would have thrown). */
  warnings: Mp4ValidationIssue[];
  /** Clips skipped while rendering audio (no bytes / bad speed / no lane). */
  audioSkipped: Array<{ clipId: string; reason: string }>;
}

/**
 * Validate → spec → offline audio → backend → Blob. Throws
 * `Mp4ExportError` (including the joined validation errors) or
 * `Mp4ExportCancelled`.
 */
export async function runMp4Export(
  plan: RenderPlan,
  settings: Mp4ExportSettings,
  assetIds: Iterable<string>,
  deps: Mp4RunDeps,
  callbacks: Mp4RunCallbacks = {},
  project?: Project | null,
): Promise<Mp4RunResult> {
  // MISSION 38 — forward the live project so validation can catch stale plans
  // (relink/edit after plan build) instead of burning wrong media silently.
  const issues = validateMp4Export(plan, settings, assetIds, project);
  const errors = mp4ValidationErrors(issues);
  if (errors.length > 0) {
    throw new Mp4ExportError(
      "INVALID_EXPORT",
      errors.map((e) => e.message).join("; "),
      "preparing",
    );
  }
  const warnings = issues.filter((i) => i.level === "warning");
  const spec: Mp4OutputSpec = resolveMp4OutputSpec(plan, settings);
  if (callbacks.signal?.aborted) throw new Mp4ExportCancelled();

  let pcm: OfflineRenderedBuffer | null = null;
  let audioSkipped: Array<{ clipId: string; reason: string }> = [];
  if (spec.audioEnabled) {
    const schedule = planOfflineAudioMix(plan);
    callbacks.onProgress?.({ done: 0, total: spec.totalFrames, phase: "audio" });
    const report = await renderOfflineMix(plan, schedule, deps.audio);
    pcm = report.pcm;
    audioSkipped = report.skipped;
  }
  if (callbacks.signal?.aborted) throw new Mp4ExportCancelled();

  const capabilities = deps.capabilities ?? detectMp4Capabilities();
  const backend: Mp4BackendKind = chooseMp4Backend(capabilities);
  const runCallbacks = { signal: callbacks.signal, onProgress: callbacks.onProgress };
  if (backend === "webcodecs") {
    const { blob, stats } = await exportMp4ViaWebCodecs(
      { plan, spec, resolver: deps.resolver, pcm, ...runCallbacks },
      deps.webcodecs,
    );
    return { blob, stats, warnings, audioSkipped };
  }
  if (backend === "mediarecorder") {
    const mimeType = capabilities.mediaRecorderMp4Mime;
    if (!mimeType) {
      throw new Mp4ExportError("NO_BACKEND", "no MP4 backend is available in this browser", "preparing");
    }
    const { blob, stats } = await exportMp4ViaRecorder(
      { plan, spec, resolver: deps.resolver, pcm, mimeType, ...runCallbacks },
      deps.recorder,
    );
    return { blob, stats, warnings, audioSkipped };
  }
  throw new Mp4ExportError(
    "NO_BACKEND",
    "MP4 export needs WebCodecs (H.264/AAC) or MediaRecorder MP4 support — keep the WebM storyboard fallback",
    "preparing",
  );
}

export interface EnqueueMp4ExportArgs {
  name: string;
  plan: RenderPlan;
  settings: Mp4ExportSettings;
  assetIds: Iterable<string>;
  deps: Mp4RunDeps;
  /** MISSION 38 — live project for stale-plan / relink hygiene. */
  project?: Project | null;
}

export type EnqueueMp4ExportResult =
  | { accepted: true; id: string; warnings: Mp4ValidationIssue[] }
  | { accepted: false; issues: Mp4ValidationIssue[] };

/**
 * Validation-gated enqueue: invalid exports are rejected with their issues
 * and never occupy the queue; valid ones run through `runMp4Export` with
 * queue progress/cancel wiring.
 */
export function enqueueMp4Export(
  queue: ExportQueue,
  args: EnqueueMp4ExportArgs,
): EnqueueMp4ExportResult {
  const issues = validateMp4Export(args.plan, args.settings, args.assetIds, args.project);
  if (mp4ValidationErrors(issues).length > 0) {
    return { accepted: false, issues };
  }
  const warnings = issues.filter((i) => i.level === "warning");
  const id = queue.enqueue(args.name, async (callbacks: QueuedJobCallbacks) => {
    // Re-validate at run time: edits/relinks while queued rebuild the gate
    // instead of rendering a stale plan.
    const live = validateMp4Export(args.plan, args.settings, args.assetIds, args.project);
    if (mp4ValidationErrors(live).length > 0) {
      throw new Mp4ExportError(
        "INVALID_EXPORT",
        mp4ValidationErrors(live).map((e) => e.message).join("; "),
        "preparing",
      );
    }
    const { blob, stats } = await runMp4Export(args.plan, args.settings, args.assetIds, args.deps, {
      signal: callbacks.signal,
      onProgress: (progress) => callbacks.onProgress(progress),
    }, args.project);
    const result: QueuedJobResult = {
      mime: "video/mp4",
      bytes: blob.size,
      backend: stats.backend,
      frames: stats.frames,
    };
    // Stash the blob on the result for the UI download step.
    return { ...result, blob } as QueuedJobResult & { blob: Blob };
  });
  return { accepted: true, id, warnings };
}

export { isMp4ExportCancelled };
