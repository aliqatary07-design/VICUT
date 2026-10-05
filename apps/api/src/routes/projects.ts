// VICUT API — Project routes

import { Elysia, t } from "elysia";
import type { Project, ValidationResult, ValidationError, FrameRate } from "../types";
import { validateProject } from "../validation";
import { buildRenderPlan, renderPlanToJson, renderPlanToEdl, hashRenderPlan } from "../renderPlan";
import { requirePermission } from "../auth";
import { normalizeFrameRate } from "../types";
import type { AuthContext } from "../auth";

// In-memory project store (replace with KV/D1 in production)
export const projectStore = new Map<string, Project>();

// Helper to create error responses
function validationErrorResponse(errors: ValidationError[]) {
  return {
    success: false,
    error: "VALIDATION_ERROR",
    message: "Project validation failed",
    details: errors,
  };
}

export const projectsRoutes = new Elysia({ prefix: "/projects" })
  // List all projects (requires admin or list permission)
  .use(requirePermission("projects:list"))
  .get("/", ({ auth }: any) => {
    const projects = Array.from(projectStore.values()).map((p) => ({
      id: p.id,
      name: p.name,
      width: p.width,
      height: p.height,
      fps: p.fps,
      duration: p.tracks.main.clips.reduce((max, c) => Math.max(max, c.start + c.duration), 0),
      clipCount: p.tracks.main.clips.length + p.tracks.overlay.reduce((sum, t) => sum + t.clips.length, 0) + p.tracks.audio.reduce((sum, t) => sum + t.clips.length, 0),
      updatedAt: new Date().toISOString(), // Would come from store metadata
    }));
    return { success: true, data: projects };
  })

  // Create a new project
  .use(requirePermission("projects:create"))
  .post(
    "/",
    async ({ body, set }) => {
      // Normalize fps
      const normalizedBody = {
        ...body,
        fps: normalizeFrameRate(body.fps),
        captions: body.captions ?? [],
        markers: body.markers ?? [],
        transitions: body.transitions ?? [],
      };

      // Validate the project
      const validation = validateProject(normalizedBody);
      if (!validation.valid) {
        set.status = 400;
        return validationErrorResponse(validation.errors);
      }

      // Check for duplicate ID
      if (projectStore.has(body.id)) {
        set.status = 409;
        return { success: false, error: "DUPLICATE_ID", message: `Project ${body.id} already exists` };
      }

      projectStore.set(body.id, normalizedBody);
      set.status = 201;
      return { success: true, data: { id: body.id } };
    },
    {
      body: t.Object({
        id: t.String({ minLength: 1 }),
        name: t.String({ minLength: 1 }),
        width: t.Integer({ minimum: 1, maximum: 16384 }),
        height: t.Integer({ minimum: 1, maximum: 16384 }),
        fps: t.Object({
          numerator: t.Integer({ minimum: 1 }),
          denominator: t.Integer({ minimum: 1 }),
        }),
        tracks: t.Object({
          main: t.Object({
            id: t.String(),
            kind: t.Literal("main"),
            name: t.String(),
            clips: t.Array(t.Any()),
            muted: t.Boolean(),
            locked: t.Boolean(),
            visible: t.Boolean(),
            solo: t.Boolean(),
          }),
          overlay: t.Array(t.Any()),
          audio: t.Array(t.Any()),
        }),
        captions: t.Optional(t.Array(t.Any())),
        captionStyle: t.Optional(t.Any()),
        markers: t.Optional(t.Array(t.Any())),
        background: t.Optional(t.Any()),
        transitions: t.Optional(t.Array(t.Any())),
      }),
    }
  )

  // Get a single project
  .use(requirePermission("projects:read"))
  .get(
    "/:projectId",
    ({ params, set }) => {
      const project = projectStore.get(params.projectId);
      if (!project) {
        set.status = 404;
        return { success: false, error: "NOT_FOUND", message: `Project ${params.projectId} not found` };
      }
      return { success: true, data: project };
    },
    {
      params: t.Object({ projectId: t.String() }),
    }
  )

  // Update a project (full replace)
  .use(requirePermission("projects:write"))
  .put(
    "/:projectId",
    async ({ params, body, set }) => {
      if (!projectStore.has(params.projectId)) {
        set.status = 404;
        return { success: false, error: "NOT_FOUND", message: `Project ${params.projectId} not found` };
      }

      // Normalize fps and ensure optional arrays have defaults
      const project = {
        ...body,
        fps: normalizeFrameRate(body.fps),
        captions: body.captions ?? [],
        markers: body.markers ?? [],
        transitions: body.transitions ?? [],
      };

      // Validate the project
      const validation = validateProject(project);
      if (!validation.valid) {
        set.status = 400;
        return validationErrorResponse(validation.errors);
      }

      // Ensure ID matches
      if (body.id !== params.projectId) {
        set.status = 400;
        return { success: false, error: "ID_MISMATCH", message: "Project ID in body must match URL" };
      }

      projectStore.set(params.projectId, project);
      return { success: true, data: { id: body.id } };
    },
    {
      params: t.Object({ projectId: t.String() }),
      body: t.Object({
        id: t.String({ minLength: 1 }),
        name: t.String({ minLength: 1 }),
        width: t.Integer({ minimum: 1, maximum: 16384 }),
        height: t.Integer({ minimum: 1, maximum: 16384 }),
        fps: t.Object({
          numerator: t.Integer({ minimum: 1 }),
          denominator: t.Integer({ minimum: 1 }),
        }),
        tracks: t.Object({
          main: t.Object({
            id: t.String(),
            kind: t.Literal("main"),
            name: t.String(),
            clips: t.Array(t.Any()),
            muted: t.Boolean(),
            locked: t.Boolean(),
            visible: t.Boolean(),
            solo: t.Boolean(),
          }),
          overlay: t.Array(t.Any()),
          audio: t.Array(t.Any()),
        }),
        captions: t.Optional(t.Array(t.Any())),
        captionStyle: t.Optional(t.Any()),
        markers: t.Optional(t.Array(t.Any())),
        background: t.Optional(t.Any()),
        transitions: t.Optional(t.Array(t.Any())),
      }),
    }
  )

  // Delete a project
  .use(requirePermission("projects:delete"))
  .delete(
    "/:projectId",
    ({ params, set }) => {
      if (!projectStore.has(params.projectId)) {
        set.status = 404;
        return { success: false, error: "NOT_FOUND", message: `Project ${params.projectId} not found` };
      }
      projectStore.delete(params.projectId);
      return { success: true, data: { id: params.projectId } };
    },
    {
      params: t.Object({ projectId: t.String() }),
    }
  )

  // Validate a project without saving
  .post(
    "/validate",
    ({ body, set }) => {
      const project = {
        ...body,
        fps: normalizeFrameRate(body.fps),
        captions: body.captions ?? [],
        markers: body.markers ?? [],
        transitions: body.transitions ?? [],
      };
      const validation = validateProject(project);
      if (!validation.valid) {
        set.status = 400;
      }
      return { success: validation.valid, data: validation };
    },
    {
      body: t.Object({
        id: t.String({ minLength: 1 }),
        name: t.String({ minLength: 1 }),
        width: t.Integer({ minimum: 1, maximum: 16384 }),
        height: t.Integer({ minimum: 1, maximum: 16384 }),
        fps: t.Object({
          numerator: t.Integer({ minimum: 1 }),
          denominator: t.Integer({ minimum: 1 }),
        }),
        tracks: t.Object({
          main: t.Object({
            id: t.String(),
            kind: t.Literal("main"),
            name: t.String(),
            clips: t.Array(t.Any()),
            muted: t.Boolean(),
            locked: t.Boolean(),
            visible: t.Boolean(),
            solo: t.Boolean(),
          }),
          overlay: t.Array(t.Any()),
          audio: t.Array(t.Any()),
        }),
        captions: t.Optional(t.Array(t.Any())),
        captionStyle: t.Optional(t.Any()),
        markers: t.Optional(t.Array(t.Any())),
        background: t.Optional(t.Any()),
        transitions: t.Optional(t.Array(t.Any())),
      }),
    }
  )

  // Generate render plan
  .use(requirePermission("projects:render"))
  .get(
    "/:projectId/render-plan",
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

      // Default: JSON
      return { success: true, data: JSON.parse(renderPlanToJson(plan)) };
    },
    {
      params: t.Object({ projectId: t.String() }),
      query: t.Object({
        format: t.Optional(t.Union([t.Literal("json"), t.Literal("edl"), t.Literal("hash")])),
      }),
    }
  )

  // Export EDL
  .use(requirePermission("projects:export"))
  .get(
    "/:projectId/edl",
    ({ params, set }) => {
      const project = projectStore.get(params.projectId);
      if (!project) {
        set.status = 404;
        return { success: false, error: "NOT_FOUND", message: `Project ${params.projectId} not found` };
      }

      const plan = buildRenderPlan(project);
      const edl = renderPlanToEdl(plan);

      set.headers["Content-Type"] = "text/plain";
      set.headers["Content-Disposition"] = `attachment; filename="${project.name}.edl"`;
      return edl;
    },
    {
      params: t.Object({ projectId: t.String() }),
    }
  )

  // Project inspection/summary
  .use(requirePermission("projects:read"))
  .get(
    "/:projectId/inspect",
    ({ params, set }) => {
      const project = projectStore.get(params.projectId);
      if (!project) {
        set.status = 404;
        return { success: false, error: "NOT_FOUND", message: `Project ${params.projectId} not found` };
      }

      const clipCount =
        project.tracks.main.clips.length +
        project.tracks.overlay.reduce((sum, t) => sum + t.clips.length, 0) +
        project.tracks.audio.reduce((sum, t) => sum + t.clips.length, 0);

      const totalDuration = Math.max(
        project.tracks.main.clips.reduce((max, c) => Math.max(max, c.start + c.duration), 0),
        ...project.tracks.overlay.map((t) => t.clips.reduce((max, c) => Math.max(max, c.start + c.duration), 0)),
        ...project.tracks.audio.map((t) => t.clips.reduce((max, c) => Math.max(max, c.start + c.duration), 0))
      );

      return {
        success: true,
        data: {
          id: project.id,
          name: project.name,
          canvas: { width: project.width, height: project.height },
          fps: project.fps,
          durationTicks: totalDuration,
          durationSec: totalDuration / 120000,
          tracks: {
            main: { id: project.tracks.main.id, name: project.tracks.main.name, kind: "main", clipCount: project.tracks.main.clips.length, muted: project.tracks.main.muted, locked: project.tracks.main.locked },
            overlay: project.tracks.overlay.map((t) => ({ id: t.id, name: t.name, kind: "overlay", clipCount: t.clips.length, muted: t.muted, locked: t.locked })),
            audio: project.tracks.audio.map((t) => ({ id: t.id, name: t.name, kind: "audio", clipCount: t.clips.length, muted: t.muted, locked: t.locked })),
          },
          clipCount,
          captions: project.captions.length,
          markers: project.markers.length,
          transitions: project.transitions.length,
          hasBackground: !!project.background,
          hasCaptionStyle: !!project.captionStyle,
        },
      };
    },
    {
      params: t.Object({ projectId: t.String() }),
    }
  );