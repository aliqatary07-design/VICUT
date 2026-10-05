// VICUT API — Render/export routes

import { Elysia, t } from "elysia";
import { requirePermission } from "../auth";
import { projectStore } from "./projects";
import { buildRenderPlan, renderPlanToJson, renderPlanToEdl, hashRenderPlan, RenderPlan } from "../renderPlan";

interface RenderJob {
  id: string;
  projectId: string;
  status: "pending" | "running" | "completed" | "failed" | "cancelled";
  progress: number;
  totalFrames: number;
  completedFrames: number;
  outputUrl?: string;
  error?: string;
  createdAt: string;
  startedAt?: string;
  completedAt?: string;
  settings: RenderSettings;
}

interface RenderSettings {
  codec: "h264" | "hevc" | "vp9" | "av1";
  resolution: "source" | "1080p" | "720p" | "4k" | string;
  fps?: number;
  bitrate?: number; // Mbps
  audioCodec: "aac" | "opus" | "mp3";
  audioBitrate: number; // kbps
}

const renderJobs = new Map<string, RenderJob>();

export const renderRoutes = new Elysia({ prefix: "/render" })
  // Start a render job
  .use(requirePermission("render:create"))
  .post(
    "/",
    async ({ body, set }) => {
      const project = projectStore.get(body.projectId);
      if (!project) {
        set.status = 404;
        return { success: false, error: "NOT_FOUND", message: `Project ${body.projectId} not found` };
      }

      const plan = buildRenderPlan(project);
      const totalFrames = calculateFrameCount(plan, body.settings.fps);

      const jobId = `render_${Date.now()}_${Math.random().toString(36).slice(2, 9)}`;
      const job: RenderJob = {
        id: jobId,
        projectId: body.projectId,
        status: "pending",
        progress: 0,
        totalFrames,
        completedFrames: 0,
        createdAt: new Date().toISOString(),
        settings: body.settings,
      };

      renderJobs.set(jobId, job);

      // In production, this would be queued to a worker
      // For now, simulate async processing
      processRenderJob(jobId, plan, body.settings);

      set.status = 202;
      return { success: true, data: { jobId, status: "pending" } };
    },
    {
      body: t.Object({
        projectId: t.String(),
        settings: t.Object({
          codec: t.Union([t.Literal("h264"), t.Literal("hevc"), t.Literal("vp9"), t.Literal("av1")]),
          resolution: t.String(),
          fps: t.Optional(t.Integer({ minimum: 1, maximum: 120 })),
          bitrate: t.Optional(t.Integer({ minimum: 100, maximum: 100000 })),
          audioCodec: t.Union([t.Literal("aac"), t.Literal("opus"), t.Literal("mp3")]),
          audioBitrate: t.Integer({ minimum: 32, maximum: 512 }),
        }),
      }),
    }
  )

  // Get render job status
  .use(requirePermission("render:read"))
  .get(
    "/:jobId",
    ({ params, set }) => {
      const job = renderJobs.get(params.jobId);
      if (!job) {
        set.status = 404;
        return { success: false, error: "NOT_FOUND", message: `Render job ${params.jobId} not found` };
      }
      return { success: true, data: job };
    },
    {
      params: t.Object({ jobId: t.String() }),
    }
  )

  // Cancel a render job
  .use(requirePermission("render:cancel"))
  .post(
    "/:jobId/cancel",
    ({ params, set }) => {
      const job = renderJobs.get(params.jobId);
      if (!job) {
        set.status = 404;
        return { success: false, error: "NOT_FOUND", message: `Render job ${params.jobId} not found` };
      }

      if (job.status === "completed" || job.status === "failed" || job.status === "cancelled") {
        set.status = 400;
        return { success: false, error: "INVALID_STATE", message: `Cannot cancel job in state: ${job.status}` };
      }

      job.status = "cancelled";
      job.completedAt = new Date().toISOString();
      return { success: true, data: { jobId: params.jobId, status: "cancelled" } };
    },
    {
      params: t.Object({ jobId: t.String() }),
    }
  )

  // List render jobs
  .use(requirePermission("render:list"))
  .get("/", ({ query }) => {
    let jobs = Array.from(renderJobs.values());

    if (query.projectId) {
      jobs = jobs.filter((j) => j.projectId === query.projectId);
    }
    if (query.status) {
      jobs = jobs.filter((j) => j.status === query.status);
    }

    // Sort by creation date, newest first
    jobs.sort((a, b) => new Date(b.createdAt).getTime() - new Date(a.createdAt).getTime());

    // Pagination
    const page = Number(query.page ?? 1);
    const limit = Math.min(Number(query.limit ?? 20), 100);
    const start = (page - 1) * limit;
    const paginated = jobs.slice(start, start + limit);

    return {
      success: true,
      data: paginated,
      pagination: {
        page,
        limit,
        total: jobs.length,
        totalPages: Math.ceil(jobs.length / limit),
      },
    };
  })

  // Get render plan for a project (without starting a job)
  .use(requirePermission("render:read"))
  .get(
    "/plan/:projectId",
    ({ params, query, set }) => {
      const project = projectStore.get(params.projectId);
      if (!project) {
        set.status = 404;
        return { success: false, error: "NOT_FOUND", message: `Project ${params.projectId} not found` };
      }

      const plan = buildRenderPlan(project);

      if (query.format === "edl") {
        set.headers["Content-Type"] = "text/plain";
        return renderPlanToEdl(plan);
      }

      if (query.format === "hash") {
        return { success: true, data: { hash: hashRenderPlan(plan) } };
      }

      return { success: true, data: JSON.parse(renderPlanToJson(plan)) };
    },
    {
      params: t.Object({ projectId: t.String() }),
      query: t.Object({
        format: t.Optional(t.Union([t.Literal("json"), t.Literal("edl"), t.Literal("hash")])),
      }),
    }
  );

function calculateFrameCount(plan: RenderPlan, customFps?: number): number {
  const fps = customFps ?? plan.fps.numerator / plan.fps.denominator;
  const ticksPerFrame = (120000 * plan.fps.denominator) / plan.fps.numerator;
  const targetTicksPerFrame = 120000 / fps;
  return Math.ceil(plan.durationTicks / targetTicksPerFrame);
}

async function processRenderJob(jobId: string, plan: RenderPlan, settings: RenderSettings): Promise<void> {
  const job = renderJobs.get(jobId);
  if (!job) return;

  job.status = "running";
  job.startedAt = new Date().toISOString();

  try {
    // Simulate frame processing
    // In production, this would:
    // 1. Use the render plan to schedule frames
    // 2. Decode media using FFmpeg (native pipeline)
    // 3. Apply effects, transforms, transitions
    // 4. Encode video frames
    // 5. Mix audio
    // 6. Mux to MP4

    const totalFrames = job.totalFrames;
    for (let frame = 0; frame < totalFrames; frame++) {
      // Check for cancellation
      const currentJob = renderJobs.get(jobId);
      if (!currentJob || currentJob.status === "cancelled") {
        return;
      }

      // Simulate work
      await new Promise((resolve) => setTimeout(resolve, 10));

      currentJob.completedFrames = frame + 1;
      currentJob.progress = Math.round(((frame + 1) / totalFrames) * 100);
    }

    // Simulate completion
    job.status = "completed";
    job.progress = 100;
    job.completedAt = new Date().toISOString();
    job.outputUrl = `https://output.example.com/${jobId}.mp4`; // Would be actual R2 URL
  } catch (error) {
    job.status = "failed";
    job.error = error instanceof Error ? error.message : "Unknown error";
    job.completedAt = new Date().toISOString();
  }
}