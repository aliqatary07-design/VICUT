# VICUT Repository Separation (Mission 41)

Date: 2026-10-05. Fully autonomous run. Working tree was the source of truth;
no working source file was discarded and no functional editor behavior was changed.

## 1. Previous repository state

- Local `.git` existed, on branch `main` tracking `origin/main`.
- Remote `origin` = `https://github.com/OpenCut-app/OpenCut.git` (legacy upstream —
  NOT a VICUT remote; never pushed to during this mission).
- History: **1731 commits**, entirely upstream OpenCut history
  (e.g. `opencut-wasm` bumps, OpenCut logo/README changes). Legacy HEAD was
  `e66801078` (`ci(media): add the workflow that builds FFmpeg for every platform`,
  2026-09-24). Dozens of stale upstream remote-tracking branches existed.
- Working tree on top of that HEAD contained all VICUT work (Missions 1–40):
  ~37 modified tracked files plus a large untracked VICUT tree (new crates,
  editor client, API, scripts, brand marks, docs, workflows).
- `.gitignore` ignored `docs/` wholesale with exceptions for 4 audit reports.
- `LICENSE`: MIT text with `Copyright 2026 OpenCut` (upstream notice).
- Package/workspace/app identifiers in the working tree were already VICUT:
  `vicut-desktop` / `vicut-core` / `vicut-cli` / `vicut-plugin` /
  `vicut-media-intelligence`, `@vicut/web`, `@vicut/api`, wrangler names
  `vicut-web` / `vicut-api`, PWA manifest `VICUT`, `R2_BUCKET=vicut-assets`.
- No `gh` CLI installed; no git `user.name`/`user.email` configured.

## 2. Git history decision

**Decision: clean history.** The 1731-commit history documents the upstream
OpenCut project, not VICUT, so carrying it into a public VICUT repository
would misattribute provenance. Executed:

1. Preserved the full working tree untouched (only non-functional repo-hygiene
   edits from §4 below).
2. Deleted the legacy `.git` directory (no stashes existed; legacy HEAD
   `e66801078` remains recoverable from the public upstream repository).
3. `git init -b main` with **no remotes configured** (VICUT is intentionally
   not connected anywhere until a real VICUT remote is created).
4. `git add -A` (honouring the §4 `.gitignore`) + fresh initial commit
   `9d509d5` ("chore: initialize VICUT as an independent repository").

## 3. Final repository state

- Branch `main` (default), exactly the local branch; `git status` clean.
- History: initial commit `9d509d5` (+ `docs: ...` separation-record commit,
  see §10) — VICUT-only, no upstream commits.
- `git remote -v`: empty (no legacy remote remains).
- Repo-local commit identity `VICUT <noreply@localhost>` (placeholder — see
  remaining blockers; amend with `git commit --amend --author=` before publish).
- Line endings: inherited `core.autocrlf=true` Windows behaviour (LF→CRLF on
  checkout warnings only); no line-ending policy change in this mission.

## 4. Branding cleanup (accidental references fixed)

Repository-wide scan (tracked + untracked source, excluding `.git`, `target`,
`node_modules`, lockfiles, generated `routeTree.gen.ts`, binaries) for
`OpenCut|opencut|@opencut|opencutapp|opencut.app`, old repo/social/support URLs,
emails, and package identifiers. Result: the working tree was already clean.
Exactly **one** accidental reference existed and was fixed:

- `PHASE2.md:26`: `cargo check -p opencut-desktop` → `cargo check -p vicut-desktop`
  (stale crate name in a progress note; on-disk fix, file itself stays out of
  the published repo per §7).

Already-correct in the working tree (no action needed): README (no
`assets.opencut.app`, `x.com/opencutapp`, `opencut.app`, `sponsor@opencut.app`;
points at `opencut-app/opencut-classic` only as the previous generation),
`.github/SECURITY.md` (GitHub Security Advisories, no `security@opencut.app`),
`.github/SUPPORT.md`, issue template, `media-deps.yml` release notes,
`.env.example` (`R2_BUCKET=vicut-assets`), `favicon.ico`/manifest,
`apps/desktop/Cargo.toml` (`vicut-desktop`), `Cargo.toml` workspace members.
Remaining `github.com` URLs are legitimate third-party tooling
(`mstorsjo/llvm-mingw`, `BtbN/FFmpeg-Builds`), not old project URLs.

## 5. Package namespace changes

None required — this mission changed **zero** package/identifier names because
the working tree was already consistent (`vicut-*` Rust crates, `@vicut/*`
npm scope, `vicut-web`/`vicut-api` worker names, `VICUT` PWA identity).
`scripts/verify-desktop26.mjs` guards this (`doesNotMatch /opencut-desktop/`
on the desktop manifest, CI workflow, and moon task) and passes 5/5.

## 6. Provenance / licensing findings (audit — LICENSE untouched)

- `LICENSE` is byte-identical upstream MIT text holding `Copyright 2026 OpenCut`.
  Per the MIT terms that notice must be preserved: **it was NOT replaced,
  edited, or moved.** (Prior RC-report gap M6 stands: no VICUT copyright line
  inside LICENSE itself, no SPDX identifier, no third-party notices file.)
- Created `NOTICE.md` (new, additive only) clearly separating:
  (1) VICUT-original work (© 2026 VICUT contributors — core/cli/plugin/
  media-intelligence crates, desktop shell, web editor, API, media setup,
  verify scripts, `vicut-phase0` workflow, brand marks, docs reports);
  (2) inherited/upstream work (OpenCut derivative; upstream notice preserved in
  LICENSE; previous generation at `opencut-app/opencut-classic`);
  (3) third-party dependencies/assets (lockfiles as authoritative inventory;
  GPUI, React/TanStack/Radix-shadcn incl. vendored `ui/` primitives, mp4-muxer,
  Elysia; FFmpeg LGPL builds fetched at build time, never vendored).
- No other LICENSE/attribution files exist. No vendored third-party code was
  found beyond `apps/web/src/components/ui/*` (already disclosed in NOTICE.md).
- Recommendation (blocker): obtain a real licence review of the locked
  dependency closure before distributing binaries.

## 7. Intentionally retained references (NOT replaced)

- `LICENSE:1` `Copyright 2026 OpenCut` — legally required upstream notice.
- `README.md` derivative paragraph (points to `opencut-app/opencut-classic` +
  LICENSE) — intentional project-history documentation.
- `docs/RELEASE-CANDIDATE-REPORT.md` M6 discussion — historical audit record.
- `scripts/verify-desktop26.mjs` `opencut-desktop` strings — negative-guard
  assertions proving the old name is gone (self-validating).
- Local `.wrangler` miniflare cache contains stale `opencut-web` worker-name
  strings from earlier dev runs — machine-local ignored artifact, never committed.

## 8. Files tracked (388 files, single initial commit, +113130 lines)

Everything required to reconstruct the project: `apps/{web,api,desktop}`,
`crates/{core,cli,plugin,media-intelligence,media/setup}`, `scripts/`,
`brand/marks/vicut-*.svg`, `.github/` (incl. new `vicut-phase0.yml` CI),
`docs/` audit reports + this record, `changelog/`, `Cargo.toml` + `Cargo.lock`,
`apps/web/package-lock.json` + `apps/api/package-lock.json` (newly committed —
reproducible installs), configs (`.prototools`, `moon.yml`, `.moon/`,
`bunfig.toml`, `.tokeignore`, `.vscode/`, `apps/web/.gitignore`), `README.md`,
`LICENSE`, `NOTICE.md`, `.env.example`.

## 9. Files intentionally ignored (remain on disk, excluded from the repo)

- `MISSION24/25/26.md`, `PHASE0–3.md` — mission scratch notes (kept on disk as
  working history; not application source; excluded via new `MISSION*.md` /
  `PHASE*.md` rules for a clean publishable repo).
- `target/`, `apps/web|api/node_modules/`, root `node_modules/` — build/deps.
- `apps/web/dist/`, `apps/web/.wrangler/`, `apps/web/.tanstack/`,
  `.moon/cache/`, `coverage/`, `*.tsbuildinfo`, `.DS_Store` — local/cache
  artifacts (root `.gitignore` now covers these even where app-level files do).
- `.env`, `.env.*` (except `.env.example`) — secrets/local config. No `.env*`
  secret file exists on this machine; staged tree scanned for
  secrets/keys — none found.

## 10. Clean-clone verification (from `git clone E:\Coding\VICUT`)

Clone: 388 files, 1 commit (`9d509d5`), clean status, no scratch/build
artifacts, no secrets. All run inside the clone:

- 25/25 `node scripts/verify-*.mjs`: exit 0 (phase0 9/9, phase1 9/9, phase2 9/9,
  phase3 8/8, desktop26 5/5, ui 18/18, workflow 7/7, plus all feature suites).
- `apps/web`: `npm ci` 0; `vitest run` **42 files / 600 tests pass**;
  `tsc --noEmit` clean; `vite build` succeeds (client+SSR; one pre-existing
  ineffective-dynamic-import advisory for `assets.ts`, not an error).
- `apps/api`: `npm ci` 0; `tsc --noEmit` clean.
- Rust: `cargo metadata` resolves workspace = exactly
  `vicut-desktop, vicut-core, vicut-cli, vicut-plugin` (all VICUT names);
  `cargo check -p vicut-core` and `--all-targets` pass. `cargo check` for
  cli/plugin/desktop and `cargo test` fail identically in the clone AND the
  main worktree: **`link.exe` (MSVC linker) is not installed on this machine**
  — pre-existing environmental limitation documented since Phase 2 (no admin
  rights for Build Tools; Device Guard blocks alternative linkers), NOT a
  repository defect and NOT a regression (no Rust file changed in this mission).
  CI (`.github/workflows/vicut-phase0.yml`) covers `cargo test -p vicut-core`
  and `cargo check -p vicut-desktop` on ubuntu.
- Repository-related regressions fixed in this mission: none needed (no
  functional change); the one stale identifier (`PHASE2.md`) is fixed.

## 11. GitHub repository status — NOT pushed (external limitation)

- `gh` CLI is **not installed** on this machine and no GitHub credentials exist
  in this environment; local policy notes report no admin rights, so toolchain
  installation + authentication could not be completed autonomously.
- Per mission rule, all local tasks were still completed. No remote was
  configured (nothing points at OpenCut anymore; nothing points anywhere yet).
- To publish (manual follow-up): `gh repo create VICUT --public --source=.`
  `--push` (or `git remote add origin <VICUT-url> && git push -u origin main`),
  after amending the placeholder commit authorship.

## 12. Remaining blockers

1. **GitHub remote/push** — needs `gh` + auth (§11). Exact limitation: tool and
   credentials unavailable in this environment.
2. **Placeholder authorship** `VICUT <noreply@localhost>` — amend to the real
   maintainer before publish.
3. **Rust link/test on Windows** — needs MSVC Build Tools or CI; covered by
   `vicut-phase0.yml` on ubuntu (pre-existing, unrelated to separation).
4. **Licence review before binary distribution** (M6 follow-up) + optional
   SPDX identifiers; `NOTICE.md` added but is not legal advice.
5. `crates/media-intelligence` is intentionally outside the Cargo workspace
   (own `[workspace]` table; heavy optional ort/candle/ffmpeg deps) and its
   `vicut-media` path-dep (`crates/media`, setup-scripts only, no manifest)
   does not resolve standalone — pre-existing structure, untouched; wire it up
   in a dedicated media mission, not here.
