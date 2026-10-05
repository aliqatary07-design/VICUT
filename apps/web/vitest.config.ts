import { defineConfig } from "vitest/config";
import { fileURLToPath } from "node:url";

/**
 * Mission 33 — test projects.
 *
 * - `node`  : pure editor logic (the default project). Must run WITHOUT booting
 *             the Cloudflare worker environment from vite.config.ts (which
 *             currently fails startup validation on newer Node).
 * - `shell` : jsdom + React Testing Library, for the editor shell render tests
 *             (`*.test.tsx`). These mount the real components, which is the
 *             only way to prove the shell renders as an NLE.
 *
 * Run everything:  node node_modules/vitest/vitest.mjs run
 * Run only logic:  node node_modules/vitest/vitest.mjs run --project node
 * Run only shell:  node node_modules/vitest/vitest.mjs run --project shell
 */
export default defineConfig({
  test: {
    projects: [
      {
        extends: true,
        test: {
          name: "node",
          environment: "node",
          include: ["src/lib/**/*.test.ts"],
        },
      },
      {
        extends: true,
        test: {
          name: "shell",
          environment: "jsdom",
          include: ["src/lib/**/*.test.tsx"],
          setupFiles: ["./src/test/setup-dom.ts"],
        },
        resolve: {
          alias: {
            "@": fileURLToPath(new URL("./src", import.meta.url)),
            "#": fileURLToPath(new URL("./src", import.meta.url)),
          },
        },
      },
    ],
  },
});