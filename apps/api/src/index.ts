// VICUT API — Main entry point

import { Elysia } from "elysia";
import { CloudflareAdapter } from "elysia/adapter/cloudflare-worker";
import { projectsRoutes } from "./routes/projects";
import { mediaRoutes } from "./routes/media";
import { renderRoutes } from "./routes/render";

// Configure API key authentication (in production, load from KV/Secrets)
const API_KEYS = new Map<string, { userId: string; permissions: string[] }>();

// Add demo API key for testing
API_KEYS.set("vicut_dev_key_123", {
  userId: "dev-user",
  permissions: [
    "projects:list",
    "projects:create",
    "projects:read",
    "projects:write",
    "projects:delete",
    "projects:render",
    "projects:export",
    "media:list",
    "media:read",
    "media:write",
    "media:delete",
    "render:create",
    "render:read",
    "render:cancel",
    "render:list",
  ],
});

// Project access control (in production, check against database)
async function projectAccess(userId: string, projectId: string): Promise<boolean> {
  // For demo, allow access to all projects for authenticated users
  return true;
}

// Simple auth middleware
const authMiddleware = new Elysia()
  .derive(({ headers, set }: { headers: any; set: any }) => {
    const authHeader = headers.get("authorization");
    if (!authHeader) {
      set.status = 401;
      throw new Error("Authentication required");
    }

    const token = authHeader.startsWith("Bearer ") ? authHeader.slice(7) : authHeader;

    if (API_KEYS.has(token)) {
      const keyData = API_KEYS.get(token)!;
      return { auth: { userId: keyData.userId, permissions: keyData.permissions } };
    }

    set.status = 401;
    throw new Error("Invalid API key");
  });

const app = new Elysia({ adapter: CloudflareAdapter })
  // CORS
  .use(
    new Elysia().onBeforeHandle(({ set }) => {
      set.headers["Access-Control-Allow-Origin"] = "*";
      set.headers["Access-Control-Allow-Methods"] = "GET, POST, PUT, PATCH, DELETE, OPTIONS";
      set.headers["Access-Control-Allow-Headers"] = "Content-Type, Authorization";
      set.headers["Access-Control-Allow-Credentials"] = "true";
    })
  )
  .options("/*", () => new Response(null, { status: 204 }))

  // Health check (no auth required)
  .get("/health", () => ({
    status: "healthy",
    timestamp: new Date().toISOString(),
    version: "0.1.0",
  }))

  // API info
  .get("/", () => ({
    name: "VICUT API",
    version: "0.1.0",
    description: "Headless video editing API",
    endpoints: {
      projects: "/projects",
      media: "/media",
      render: "/render",
    },
    auth: "Bearer token required for all endpoints except /health",
  }))

  // Mount routes with authentication
  .use(authMiddleware)
  .use(projectsRoutes)
  .use(mediaRoutes)
  .use(renderRoutes)
  // Error handling
  .onError(({ code, error, set }) => {
    if (code === "VALIDATION") {
      set.status = 400;
      return { success: false, error: "VALIDATION_ERROR", message: error.message };
    }
    if (code === "NOT_FOUND") {
      set.status = 404;
      return { success: false, error: "NOT_FOUND", message: error.message };
    }
    console.error(`[API Error] ${code}:`, error);
    set.status = 500;
    return { success: false, error: "INTERNAL_ERROR", message: "An unexpected error occurred" };
  })
  .compile();

export type App = typeof app;
export default app;