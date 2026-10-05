# VICUT Release-Candidate Report (MISSION 40)

**Date:** 2026-10-05
**Method:** Independent verification — nothing marked PASS without executed evidence in this pass. Prior audits (Missions 38/39) were re-checked, not trusted.
**Scope:** All 28 areas: repo integrity, branding, licensing, web, desktop, CLI, API, timeline, media, compositor, audio, effects, transitions, color, text/captions, renderer, export, persistence, recovery, plugins, security, performance, a11y, keyboard, errors, build system, CI, docs.

---

## 1. Executive summary

The **web editor core** (timeline → compositor → export planning → persistence/recovery) is genuinely strong: 600/600 vitest pass, 27/27 verification scripts pass, typecheck clean, build succeeds, and a real end-to-end stress matrix (Mission 39) covers six editor journeys. Three stale verification scripts and one real API auth bug were found and fixed in this pass.

The **repository as a releasable artifact is not ready.** The working tree (which contains the app) differs wildly from HEAD (81 `git status` lines; HEAD tracks 64 files under `apps/web/src` vs 214 on disk; both npm lockfiles untracked; only `bun-ci.yml` + `media-deps.yml` tracked for CI). A fresh checkout does not contain the application, so no release can be cut, no clean install is possible, and the tracked CI cannot build what was audited. Beyond process: the API is demo-grade (ephemeral stores, simulated render, no tests, runtime unverified here), the CLI `export` is an admitted stub, the desktop app was not compilable in this environment, no real MP4 bytes were produced here, and user documentation does not exist.

**Recommendation: NOT READY** (see §10 for the exact flip conditions).

---

## 2. Verified capabilities (executed evidence this pass)

| # | Capability | Evidence |
|---|---|---|
| 1 | Web unit + integration tests | `npm run test -- --run` in `apps/web`: **42 files, 600 tests, all pass** (incl. jsdom shell suite) |
| 2 | Verification scripts | All **27** `scripts/verify-*.mjs` pass (3 fixed this pass: stale v3→v4 pins in render/motion/timeline; stale `EditorWorkspace.tsx` → shell files in ux-pass) |
| 3 | Web typecheck | `npx tsc --noEmit` in `apps/web` → clean; same in `apps/api` → clean |
| 4 | Web production build | `npm run build` → client (8432 modules) + SSR (8508) succeed |
| 5 | E2E editor journeys | `e2e-stress.test.ts` 8/8 (vlog, 9:16, 30-min marathon, 8K/proxy, missing/corrupt/recovery, speed stress) + `verify-workflow` 7/7 + `verify-export-mp4` 7/7 |
| 6 | Rust core check | `cargo check -p vicut-core` → pass (no linker needed for check) |
| 7 | Performance | `bench-scale.mjs` runs: 500-clip plan 1.51ms, 60-frame scrub ~2.9ms, 1000-clip heap delta 3.44MB; Scenario C budgets hold |
| 8 | Timeline engine | move/trim/split/ripple/roll/slip/slide + journal/coalesce/cap + clipboard covered by `advanced-ops`, `timeline-foundation`, `history`, `workflow` tests |
| 9 | Preview/export math parity | `render.test.ts`, `export-mp4.test.ts` (golden project), `verify-export-mp4` (frames match preview at 24/30/60) |
| 10 | Audio math parity | `audiodsp`/`audioengine`/`audiomix` tests pin live-vs-offline knots |
| 11 | Persistence atomicity/recovery | `persistence-recovery.test.ts` + E2E E-scenario: single index write, validation-writes-nothing, typed missing/corrupt, lastgood restore |
| 12 | Error handling UX | `user-errors.ts` mapping + `FriendlyError`/`ErrorBoundary` (no stack traces); `ux-pass` 8/8 logic checks (after file-list fix) |
| 13 | Keyboard core | ~40 chords mapped, coverage assertions pass (`shortcuts.test.ts`, `ux-pass.test.ts`); palette covers all shortcut IDs |
| 14 | Branding wired | favicon.svg/ico, apple-touch-icon, manifest referenced in `__root.tsx`; logo images in index/editor/MenuBar; `brand/marks/` has vicut + legacy sets |
| 15 | No leaked secrets | No `.env.local`/`.env`; `.env.example` holds only `R2_BUCKET`; wranglers carry no keys |

---

## 3. Failed capabilities (verified failures, not assumptions)

| # | Capability | Failure (evidence) |
|---|---|---|
| 1 | Fresh-checkout build | **FAIL.** Temporary HEAD worktree: `apps/web/src` has 64 files vs 214 in tree. HEAD has no app code, no `vicut-phase0.yml`, no lockfiles. Nothing releasable can be built from a clone. |
| 2 | Clean install | **FAIL (by construction).** `apps/web/package-lock.json` + `apps/api/package-lock.json` exist on disk but are untracked; HEAD has only `Cargo.lock`. `npm ci` has no lockfile on clone; unpinned ranges (`elysia: latest`, `wrangler: latest`) make installs non-reproducible. |
| 3 | Rust tests / CLI / desktop builds | **FAIL (environment).** `cargo test -p vicut-core`, `cargo check -p vicut-cli`, `cargo check -p vicut-desktop` all stop at `linker 'link.exe' not found` (no MSVC toolchain here). `vicut-core` *check* passes; compilation+tests are unverified on this machine. |
| 4 | API authorization (pre-fix) | **FAIL (verified by reading + construction).** `requirePermission` built a fresh `{set}` object and read `.auth` off it → always `undefined` → every protected route 403, even with the valid dev key. **Fixed this pass** (destructure `auth` from context); typecheck clean. Runtime re-verification still open (Elysia router 404s under plain node + CloudflareAdapter bundle — needs `wrangler dev`). |
| 5 | Real export bytes | **UNVERIFIED here.** WebCodecs/MediaRecorder need a browser; `chooseMp4Backend` reports `none` under Node. Planning/muxing paths are faked-tested; no MP4 was encoded in this environment. CLI `export` is an admitted stub (plan+EDL sidecars only, `export.rs:39`). |
| 6 | Desktop execution | **UNVERIFIED.** Real GPUI app with unit tests in-tree, but never compiled or run here (see §3.3). |
| 7 | API runtime | **UNVERIFIED.** No API tests exist; storage is an in-memory Map; render loop is `setTimeout` frames with `output.example.com` URLs; media upload URLs are placeholders. Tsc clean only. |
| 8 | Audible audio | **UNVERIFIED here.** No WebAudio/OfflineAudioContext in Node; math parity tested, sound untested. |
| 9 | Tracked CI | **FAIL (coverage).** HEAD CI = `bun-ci.yml` (`moon ci`) + manual `media-deps.yml` only. `moon`/`bun` are not installed here; `apps/api` moon config has no test task; zero `bun.lock*` files exist. The thorough `vicut-phase0.yml` (npm + cargo + verify scripts) is untracked. |
| 10 | User documentation | **FAIL.** `docs/` holds three forensic audits + this report; README status section is honest ("being rewritten") but there are no usage/architecture/release notes; `changelog/0.3.0.md` describes a legacy product (2026-04-15), not this tree. |

---

## 4. Remaining issues by severity

### BLOCKER (must resolve before any RC tag)
- **B1 — Tree ≠ HEAD.** 37 modified + untracked-everything (81 status lines). No release can be cut. *Fix: commit the tree, track lockfiles, tag.*
- **B2 — Fresh clone cannot build/install.** Follows B1 + untracked lockfiles + unpinned API deps. *Fix: B1 + pin deps (`elysia`, `wrangler`, workers-types) + verify `npm ci` from clone.*
- **B3 — API not releasable.** Ephemeral in-memory stores, simulated render pipeline, placeholder URLs, hardcoded `vicut_dev_key_123`, always-true `projectAccess`, CORS `*`, zero tests. Auth 403 bug fixed; runtime still unverified. *Fix: KV/D1 persistence, real render or honest 501s, secret management, tests, `wrangler dev` verification.*
- **B4 — No executable evidence for native artifacts.** Desktop never compiled; CLI never built/tested here (`tests/cli_tests.rs` needs a binary); Rust tests never linked. Tracked CI must show these green. *Fix: CI with a real toolchain (or document supported hosts with logs).*
- **B5 — No encoded-output evidence.** No MP4 produced by any backend in any verified run. *Fix: browser-driven export test (WebCodecs → bytes + probe) with artifacts/logs.*

### HIGH (ship-stoppers for users, not process)
- **H1 — `docs/` ignored by default.** Fixed this pass for the four audit reports (`.gitignore` exceptions), but the rule still hides future docs. Consider tracking `docs/**` except scratch.
- **H2 — Package-manager sprawl.** bun-first (moon/prototools) vs npm lockfiles vs a `pnpm.onlyBuiltDependencies` stanza, no root workspace, no `packageManager` field. Pick one and delete the others' fingerprints.
- **H3 — `moon ci` silently skips the API** (no test/typecheck tasks in `apps/api/moon.yml`).
- **H4 — Stale references:** `media-deps.yml` mentions nonexistent `pin.ts`; `vicut-phase0.yml` (untracked) assumes npm + lockfile that HEAD lacks; undiscoverable palette-less commands (`new-project`, `import-json`, `export-webm`, `stop`, `seek-start/end`, focus commands); dead chord `mod+shift+f`; duplicated Lane-menu items; `zoom-fit`/`fit-preview`/`slip/slide` are placeholders behind real shortcuts.
- **H5 — Persistence is "safe," not atomic.** No temp+rename/IDB transactions; `lastgood` best-effort; debounced IDB mirror not crash-consistent (verified by reading; tests cover the happy paths only).

### MEDIUM
- **M1 — Plugin surface absent on web** (real Rust crate, zero web wiring/UI).
- **M2 — Media pipeline browser paths untested here** (OPFS/IDB, element-probe strategies); no proxy transcode backend (link metadata only).
- **M3 — Preview/export intentional divergences** (proxy rendition vs original, CSS-filter fast path, slow-path frame hold) — documented in code, unmeasured perceptually.
- **M4 — No axe/contrast audit, no dialog focus-trap/return-focus test, no save/export live-region announcement test** (roles/labels/splitters verified).
- **M5 — `scripting.ts` `new Function` sandbox is denylist-only** (bypassable); no worker isolation.
- **M6 — LICENSE reads `Copyright 2026 OpenCut` with MIT text but no `SPDX`/VICUT line; third-party attribution file absent** (mp4-muxer, Elysia, GPUI, shadcn etc. unlisted).

### LOW
- **L1 — Duplicate `Add marker`/`Undo` in Lane menu; `chart.tsx` `dangerouslySetInnerHTML` (vendored, CSS-only, low risk).**
- **L2 — `migrateLocalToIDB` counts but never migrates (no legacy store exists) — honest now, still dead weight.**
- **L3 — `vite build` `INEFFECTIVE_DYNAMIC_IMPORT` (`assets.ts`) — pre-existing chunking nit.**

### NICE-TO-HAVE
- Cross-lane marquee select; persisted view (zoom/snap) across reload; EDL `v3` mentions in comments (`verify-advanced25` narrative only); telemetry-free error reporting (currently console-only by design).

---

## 5. Known limitations (accepted, documented)

TS-only `audioFx` (Rust core has none); view not persisted; ghost selection ids pruned lazily; `removeAsset` with live refs allowed (missing UI + export gate mitigate); E2E is store/math-level (no decode, no audible, no bytes — see B5); benchmarks are sanity caps, not budgets.

---

## 6. Performance results

`bench-scale.mjs` (Node 26, this machine): layoutTrack 42µs/500 · 10µs/1000; collectSnap 86/281µs; plan 1.51/1.42ms; 60-frame scrub 2.89/1.68ms; peaks 1M→512 2.03ms; asset scan 3.02ms vs indexed 43µs; 1000-clip journal+undo heap +3.44MB; 3h-timeline ops <200µs. Scenario C budgets (15/15/10/2/5s) hold with wide margin. No perf blocker found; no formal budgets enforced (see M-intro).

---

## 7. Security results

No secrets in tree; wranglers keyless; no telemetry/exfiltration (single blob-download `fetch`); no `eval`; one `dangerouslySetInnerHTML` (vendored CSS, L1). **Against:** hardcoded API dev key + always-true project access + CORS `*` (demo config, must not ship); fixed always-403 `requirePermission` (would have denied everything, now context-correct, runtime unverified); denylist-only scripting sandbox (M5); no dependency audit artifact. **Verdict: demo-grade — do not expose the API.**

---

## 8. Licensing/attribution results

`LICENSE` = MIT text, `Copyright 2026 OpenCut`, with README noting VICUT derives from OpenCut and pointing at `opencut-classic` — upstream attribution present. Gaps (M6): no VICUT copyright line, no SPDX identifier, no third-party notices file, README badge claims MIT (consistent with text, but implicit). Sufficient for a source-available RC only after M6 is closed; get a real license review before distribution binaries.

---

## 9. Build/test matrix (this pass, executed)

| Check | Command | Result |
|---|---|---|
| Web tests (all) | `npm run test -- --run` (apps/web) | ✅ 42 files / 600 tests pass |
| Verify scripts (all) | `node scripts/verify-*.mjs` ×27 | ✅ all pass (4 pins fixed: render, motion, timeline-foundation, ux-pass) |
| Web typecheck | `npx tsc --noEmit` (web + api) | ✅ clean both |
| Web build | `npm run build` | ✅ client + SSR |
| Rust core check | `cargo check -p vicut-core` | ✅ pass |
| Rust tests / CLI / desktop | `cargo test`, `cargo check -p vicut-{cli,desktop}` | ❌ env-blocked (`link.exe` missing) |
| CLI tests | `cargo test -p vicut-cli` | ❌ same + needs prebuilt binary |
| API runtime | bundled probe under node | ❌ inconclusive (Elysia adapter 404s even trivial routes; needs wrangler) |
| Fresh checkout | HEAD worktree file count | ❌ 64 vs 214 files — app absent |
| Bench | `bench-scale.mjs` | ✅ runs, numbers in §6 |
| E2E matrix | Mission 39 file | ✅ 8/8 |

Fixes applied this pass: API `requirePermission` context bug; 3 stale version pins + 1 stale component list in verify scripts; `.gitignore` exceptions so reports are committable. All re-verified (suite, scripts, tsc, build).

---

## 10. Exact release recommendation

**NOT READY.**

The web editor core is the strongest part of the tree and would be a credible release candidate *once it is committable, installable, and proven outside this machine* — but a candidate cannot be declared while a fresh clone does not contain the application (B1/B2), the API cannot be exercised end-to-end (B3), native artifacts have no build evidence (B4), and no backend has produced output bytes (B5). Those are process and proof gaps, not verdicts on code quality; the code that could be executed here passed everything thrown at it.

**To flip to RELEASE CANDIDATE:** commit the tree + track lockfiles (B1/B2); pin API deps and verify clean `npm ci` from clone; land API persistence/auth/tests with a `wrangler dev` transcript (B3); publish green native CI (Rust tests, CLI tests incl. binary, desktop check/build) (B4); produce and probe one real MP4 per backend (B5); close H1–H3. Then re-run this report's matrix from a clean clone.

The word "production ready" is deliberately not used: the evidence supports a high-quality editor core, not a shippable release.
