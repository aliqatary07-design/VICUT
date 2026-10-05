// VICUT API — Media/asset routes

import { Elysia, t } from "elysia";
import { requirePermission } from "../auth";

// In-memory asset registry (replace with R2/KV in production)
const assetStore = new Map<
  string,
  {
    id: string;
    name: string;
    type: "video" | "audio" | "image";
    mimeType: string;
    size: number;
    duration?: number; // seconds
    width?: number;
    height?: number;
    url: string; // Presigned URL or R2 path
    metadata?: Record<string, any>;
    createdAt: string;
  }
>();

export const mediaRoutes = new Elysia({ prefix: "/media" })
  // List assets
  .use(requirePermission("media:list"))
  .get("/", ({ query }) => {
    let assets = Array.from(assetStore.values());

    if (query.type) {
      assets = assets.filter((a) => a.type === query.type);
    }

    // Pagination
    const page = Number(query.page ?? 1);
    const limit = Math.min(Number(query.limit ?? 50), 200);
    const start = (page - 1) * limit;
    const paginated = assets.slice(start, start + limit);

    return {
      success: true,
      data: paginated,
      pagination: {
        page,
        limit,
        total: assets.length,
        totalPages: Math.ceil(assets.length / limit),
      },
    };
  })

  // Get asset by ID
  .use(requirePermission("media:read"))
  .get(
    "/:assetId",
    ({ params, set }) => {
      const asset = assetStore.get(params.assetId);
      if (!asset) {
        set.status = 404;
        return { success: false, error: "NOT_FOUND", message: `Asset ${params.assetId} not found` };
      }
      return { success: true, data: asset };
    },
    {
      params: t.Object({ assetId: t.String() }),
    }
  )

  // Register a new asset (metadata only, actual upload via presigned URL)
  .use(requirePermission("media:write"))
  .post(
    "/",
    async ({ body, set }) => {
      if (assetStore.has(body.id)) {
        set.status = 409;
        return { success: false, error: "DUPLICATE_ID", message: `Asset ${body.id} already exists` };
      }

      const asset = {
        ...body,
        createdAt: new Date().toISOString(),
      };

      assetStore.set(body.id, asset);
      set.status = 201;
      return { success: true, data: { id: body.id } };
    },
    {
      body: t.Object({
        id: t.String({ minLength: 1 }),
        name: t.String({ minLength: 1 }),
        type: t.Union([t.Literal("video"), t.Literal("audio"), t.Literal("image")]),
        mimeType: t.String(),
        size: t.Integer({ minimum: 0 }),
        duration: t.Optional(t.Number({ minimum: 0 })),
        width: t.Optional(t.Integer({ minimum: 1 })),
        height: t.Optional(t.Integer({ minimum: 1 })),
        url: t.String({ format: "uri" }),
        metadata: t.Optional(t.Record(t.String(), t.Any())),
      }),
    }
  )

  // Update asset metadata
  .use(requirePermission("media:write"))
  .patch(
    "/:assetId",
    ({ params, body, set }) => {
      const asset = assetStore.get(params.assetId);
      if (!asset) {
        set.status = 404;
        return { success: false, error: "NOT_FOUND", message: `Asset ${params.assetId} not found` };
      }

      const updated = { ...asset, ...body };
      assetStore.set(params.assetId, updated);
      return { success: true, data: updated };
    },
    {
      params: t.Object({ assetId: t.String() }),
      body: t.Partial(
        t.Object({
          name: t.String({ minLength: 1 }),
          mimeType: t.String(),
          size: t.Integer({ minimum: 0 }),
          duration: t.Number({ minimum: 0 }),
          width: t.Integer({ minimum: 1 }),
          height: t.Integer({ minimum: 1 }),
          url: t.String({ format: "uri" }),
          metadata: t.Record(t.String(), t.Any()),
        })
      ),
    }
  )

  // Delete asset
  .use(requirePermission("media:delete"))
  .delete(
    "/:assetId",
    ({ params, set }) => {
      if (!assetStore.has(params.assetId)) {
        set.status = 404;
        return { success: false, error: "NOT_FOUND", message: `Asset ${params.assetId} not found` };
      }
      assetStore.delete(params.assetId);
      return { success: true, data: { id: params.assetId } };
    },
    {
      params: t.Object({ assetId: t.String() }),
    }
  )

  // Generate presigned upload URL (stub - integrate with R2/S3 in production)
  .use(requirePermission("media:write"))
  .post(
    "/:assetId/upload-url",
    ({ params, body, set }) => {
      const asset = assetStore.get(params.assetId);
      if (!asset) {
        set.status = 404;
        return { success: false, error: "NOT_FOUND", message: `Asset ${params.assetId} not found` };
      }

      // In production, generate actual presigned URL for R2/S3
      const uploadUrl = `https://upload.example.com/${params.assetId}?signature=...`;
      const expiresIn = body.expiresIn ?? 3600;

      return {
        success: true,
        data: {
          uploadUrl,
          expiresIn,
          method: "PUT",
          headers: {
            "Content-Type": asset.mimeType,
          },
        },
      };
    },
    {
      params: t.Object({ assetId: t.String() }),
      body: t.Object({
        expiresIn: t.Optional(t.Integer({ minimum: 60, maximum: 86400 })),
      }),
    }
  )

  // Asset search
  .use(requirePermission("media:list"))
  .get(
    "/search",
    ({ query }) => {
      let assets = Array.from(assetStore.values());

      if (query.q) {
        const searchTerm = query.q.toLowerCase();
        assets = assets.filter(
          (a) =>
            a.name.toLowerCase().includes(searchTerm) ||
            a.metadata?.tags?.some((t: string) => t.toLowerCase().includes(searchTerm))
        );
      }

      if (query.type) {
        assets = assets.filter((a) => a.type === query.type);
      }

      return { success: true, data: assets };
    },
    {
      query: t.Object({
        q: t.Optional(t.String()),
        type: t.Optional(t.Union([t.Literal("video"), t.Literal("audio"), t.Literal("image")])),
      }),
    }
  );