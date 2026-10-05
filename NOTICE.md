# NOTICE — VICUT provenance

VICUT is distributed under the MIT licence; see [LICENSE](LICENSE).

## 1. VICUT-original work

Copyright 2026 VICUT contributors.

Original work created for VICUT includes, among other things:

- `crates/core`, `crates/cli`, `crates/plugin`, `crates/media-intelligence`
  (shared project model, headless CLI, extension platform, media analysis)
- `apps/desktop` editor shell, panels, and project/media/render-plan modules
- `apps/web` editor client (`src/components/editor`, `src/lib/editor`, routes)
- `apps/api` (Elysia + Cloudflare Workers API)
- `crates/media/setup` (FFmpeg build recipe and version pin)
- `scripts/verify-*.mjs` verification scripts and `.github/workflows/vicut-phase0.yml`
- `brand/marks/vicut-*.svg` VICUT brand marks
- `docs/*` audit and verification reports in this repository

## 2. Inherited / upstream work (preserved notices)

VICUT is a derivative of the [OpenCut](https://github.com/opencut-app/opencut-classic)
project. The previous generation of the editor ships at
[opencut-app/opencut-classic](https://github.com/opencut-app/opencut-classic).

The upstream copyright notice is preserved verbatim in [LICENSE](LICENSE)
(`Copyright 2026 OpenCut`) as required by the MIT licence terms. That notice
MUST NOT be removed. This file records VICUT's own authorship separately; it
does not replace or amend the upstream notice.

## 3. Third-party dependencies and assets

VICUT builds on third-party open-source software. The authoritative inventory
is the set of committed lockfiles (`Cargo.lock`, `apps/web/package-lock.json`,
`apps/api/package-lock.json`) together with the manifests (`Cargo.toml`,
`apps/*/package.json`, `crates/*/Cargo.toml`). Notable components include:

- Desktop: [GPUI](https://www.gpui.rs) (Apache-2.0)
- Web: React, TanStack Router/Start, Tailwind CSS, Radix/shadcn UI primitives
  (sources vendored under `apps/web/src/components/ui`), `mp4-muxer`, zod
- API: [Elysia](https://elysiajs.com), Cloudflare Workers types
- Media: FFmpeg shared builds are LGPL; they are downloaded at build time via
  `.github/workflows/media-deps.yml` and `crates/media/setup/ffmpeg.json`,
  never vendored. Each release archive carries its exact configure flags and
  the FFmpeg licence text.

No additional vendored third-party code is shipped beyond what is listed
above. Before distributing binaries, run a licence review of the locked
dependency closure (see `docs/VICUT-REPOSITORY-SEPARATION.md`, provenance
section, remaining blocker M6 follow-up).
