// VICUT API — Authentication and authorization hooks

import { Elysia } from "elysia";

export interface AuthContext {
  userId?: string;
  projectId?: string;
  permissions: string[];
}

export interface AuthConfig {
  // API key validation (for server-to-server)
  apiKeys?: Map<string, { userId: string; permissions: string[] }>;
  // JWT validation (for user sessions)
  jwtSecret?: string;
  // Project access control
  projectAccess?: (userId: string, projectId: string) => Promise<boolean>;
  // Default permissions
  permissions?: string[];
}

const defaultAuthConfig: AuthConfig = {
  apiKeys: new Map(),
  permissions: [],
};

// Permission-based access control.
// Runs AFTER authMiddleware (mounted first in index.ts), so `auth` is
// present in the context. NOTE: the context must be destructured — building
// a fresh `{ set }` object drops `auth` and 403s every protected route.
export function requirePermission(permission: string) {
  return new Elysia().derive(({ set, auth }: { set: any; auth?: AuthContext }) => {
    if (!auth?.permissions.includes(permission) && !auth?.permissions.includes("admin")) {
      set.status = 403;
      throw new Error(`Permission required: ${permission}`);
    }
    return { auth };
  });
}

// Rate limiting (simple in-memory, replace with KV/Durable Objects in production)
interface RateLimitEntry {
  count: number;
  resetAt: number;
}

const rateLimitStore = new Map<string, RateLimitEntry>();

export function createRateLimitMiddleware(options: { maxRequests: number; windowMs: number } = { maxRequests: 100, windowMs: 60000 }) {
  return new Elysia().onBeforeHandle(({ headers, set }: { headers: any; set: any }) => {
    const ip = headers.get("cf-connecting-ip") ?? headers.get("x-forwarded-for") ?? "unknown";
    const now = Date.now();
    const entry = rateLimitStore.get(ip);

    if (!entry || now > entry.resetAt) {
      rateLimitStore.set(ip, { count: 1, resetAt: now + options.windowMs });
      return;
    }

    if (entry.count >= options.maxRequests) {
      set.status = 429;
      set.headers["Retry-After"] = Math.ceil((entry.resetAt - now) / 1000).toString();
      throw new Error("Rate limit exceeded");
    }

    entry.count++;
  });
}

// CORS configuration
export const corsConfig = {
  origin: "*",
  methods: ["GET", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"],
  allowedHeaders: ["Content-Type", "Authorization"],
  credentials: true,
};