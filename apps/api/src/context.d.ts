// VICUT API — Type extensions for Elysia context

import type { AuthContext } from "./auth";

declare module "elysia" {
  interface Context {
    auth: AuthContext;
  }
}