# VICUT E2E Stress-Test Report (MISSION 39)

**Date:** 2026-10-05
**Goal:** Test VICUT as an actual video editor (full user journeys), not as isolated features.
**Matrix:** `apps/web/src/lib/editor/__tests__/e2e-stress.test.ts` (8 tests) + 4 new `findDanglingTransitions` unit tests in `transitions.test.ts`.
**Method:** Every scenario drives the real path — store mutation → journal → `composeFrame` (preview) → `buildRenderPlan` → `validateMp4Export`/spec/frame-ticks (export) → save/load (persistence) — and asserts state, preview, plan, export, persistence, recovery, perf, and error messages. Nothing is marked skipped.

---

## Tests executed

| # | Scenario | Test | Result |
|---|----------|------|--------|
| A | 3 videos + music + captions + transitions + effects + trim/split/rearrange + export | vlog edit end-to-end (trim, split, move, captions, 2 transitions, effect + coalesced undo, preview grid, plan, export gate, save/reopen) | ✅ pass |
| A+ | Dangling-transition warning on rearrange | move-away-from-cut fires `onTransitionWarning` (MISSION 38 pin, now real) | ✅ pass (after fix F1) |
| B | 9:16 + overlays + text + captions + effects + transforms + audio | portrait canvas, 2 overlays, text layer + content-edit pin, transform + keyframes, effect, audio EQ, caption, plan canvas/order, export gate, reopen | ✅ pass |
| C | 30-min, 180+30 clips, 3 extra tracks, 90+ edits, 30× undo/redo, save/reopen | validity throughout, undo/redo symmetry, byte-identical reopen, perf budgets | ✅ pass |
| D | 8K sources + proxy/cache + seeking + export | proxy link/unlink, render-cache + audio-buffer invalidation on relink, seek composition, `CANVAS_TOO_LARGE` gate, 1080p downscale passes | ✅ pass |
| E1 | Missing media + relink | preview `missing` vs `ready`, `MISSING_MEDIA` with relink hint, `STALE_PLAN` on stale plan, relink restores gate | ✅ pass |
| E2 | Corrupt/missing/interrupted persistence + recovery | typed `missing`/`corrupt`, `lastgood` offers v1, bad JSON import throws, validation failure writes nothing | ✅ pass |
| F | Rapid edits + scrub + keyboard + multi-select + drag/trim | 200 raw previews don't journal, 500-scrub isolation, rAF coalescing (browser) / inline fallback (Node), shortcut chords, formation move + single-entry undo, 50 drag cycles, journal cap | ✅ pass |
| U1-4 | `findDanglingTransitions` unit tests | healthy→[], cut-moved→both, oversized→dangling, unknown-track→dangling (+ live fade edge on new cut) | ✅ pass |

---

## Failures found (and what they were)

Initial run: **7 of 8 matrix tests failed.** Triage:

- **4× test-harness bugs (mine, fixed in the test):** `store.addClip` needs a full `Clip` (my helper omitted `id`); two invalid effect names (`saturation`, `vibrance` — real types are `saturate`, etc.); preview assertion at a timestamp that is a genuine gap after rearrange; `requestScrub` coalescing expectation ignored the documented Node fallback (no rAF → inline `scrubTo`).
- **1× test-geometry bug (mine, fixed in the test):** transitions placed after a rearrange that destroyed cut adjacency → correctly rejected by validation. Restructured to place-then-rearrange, which is also the stronger E2E.
- **1× REAL product bug (F1):** the rearrange step never fired the dangling-transition warning — `checkTransitionsAfterEdit` used `validateProject`, which is *lenient about alignment by design* ("dangling entries render as hard cuts"), so the warning could never fire.
- **1× follow-up assertion of F1's fix** (preview gap check) — corrected to assert the gap explicitly.

No test was skipped or weakened to pass: every failure was either a harness error I fixed in the test or a product bug I fixed in the code.

---

## Fixes implemented

### F1 (real bug): dangling-transition detection was dead — `findDanglingTransitions` + store rewiring + panel badges
- **Root cause:** MISSION 38's `checkTransitionsAfterEdit` called `validateProject()` and filtered `INVALID_TRANSITION`. But `project.ts:2541-2585` states alignment checks are creation-time only; validation preserves dangling entries. The warning path could never fire (verified: 0 warnings after a cut-destroying move).
- **Fix:**
  - `transitions.ts`: new pure `findDanglingTransitions(project)` built on the existing `placeTransition()` predicate (cross/fade vs `dangling`), covering unknown tracks too. Exported via `index.ts`.
  - `store.ts`: `checkTransitionsAfterEdit` now reports `findDanglingTransitions()` results (`"transition(s) at …ms no longer have a matching cut — renders as a hard cut"`). Removed the now-unused `validateProject` alias import.
  - `TransitionsPanel.tsx`: persistent `⚠ dangling — hard cut` badge + dashed border per dangling entry (the toast is transient; the list must show it). Also fixed the `atSec` input racing the 60Hz playhead during playback (focus snapshot + pristine-blur live-follow + dirty tracking so typed values survive the Add-button click).
- **Tests:** 4 unit tests + E2E warning assertion in Scenario A.

### F2–F5 (harness): corrected test helpers/geometry/expectations as listed above.

---

## Remaining limitations (intentional, not release blockers)

1. **Rust core has no `audioFx`** — TS-only validation (pre-existing, documented in MISSION 38).
2. **View slice not persisted** — reopen resets zoom/snap (documented).
3. **Ghost selection ids / single-lane marquee** — pruned on next edit; cross-lane marquee is a feature request.
4. **`removeAsset` with live refs** — allowed; clips show missing + export blocks (product decision, mitigated).
5. **Preview proxy rendition vs export original + CSS-filter fast path** — intentional perf/quality tradeoffs.
6. **E2E is store+pure-function level** (Node): no real media decode, no headless-browser AV-sync timing, no actual MP4 bytes (backends need WebCodecs/MediaRecorder). Covered instead by contract tests (`export-mp4.test.ts` golden project, `verify-export-mp4.mjs`) that assert preview/export parity mathematically.
7. **`atSec` UX** — typed-but-unadded values persist after blur (needed so the Add click isn't lost); documented in code.

---

## Performance observations (Scenario C + F, Node, CI-class hardware)

| Operation | Observed | Budget | Notes |
|---|---|---|---|
| Build 180+30-clip 30-min project (211 journaled commits) | well under | < 15 s | linear, no index blowup |
| 90+ mixed edits (50 effects, 20 markers, 20 captions, split, ripple) | well under | < 15 s | coalesced effect amounts undo in one step |
| 30× undo + 30× redo on the marathon doc | well under | < 10 s | snapshots are structural refs; validity holds throughout |
| `composeFrame` at 15:00 in the marathon | well under | < 2 s | per-layer asset index, no bin scan |
| `buildRenderPlan` on 200+ segments | well under | < 5 s | |
| 200 raw drag previews | well under | < 10 s | previews never journal (undo depth unchanged) |
| 500-scrub flood | 500 transport / 0 doc emits | — | slice isolation holds; rAF path coalesces to ≤2 in browsers |
| History journal | capped at 100 | — | 250 commits → `past ≤ 100` pinned |

Budgets are generous sanity caps (not benchmarks) — `scripts/bench-scale.mjs` owns before/after medians.

---

## Release blockers

**None.** The one real bug found (F1) is fixed with tests. Pre-existing suite passes fully:

- `npx tsc --noEmit` → clean
- `vitest` (all projects except the slow jsdom shell file) → **41 files, 591 tests, all pass** (was 579 before this mission; +8 matrix, +4 dangling)
- `vite build` → client + SSR succeed (only pre-existing `INEFFECTIVE_DYNAMIC_IMPORT` warning)
- `scripts/verify-workflow.mjs` → 7/7; `scripts/verify-export-mp4.mjs` → 7/7
- `cargo test -p vicut-core` → still blocked by environment (no MSVC `link.exe`); no Rust code touched in this mission

## Files changed

- `apps/web/src/lib/editor/__tests__/e2e-stress.test.ts` — NEW: 8-test E2E matrix (A–F)
- `apps/web/src/lib/editor/transitions.ts` — `findDanglingTransitions()`
- `apps/web/src/lib/editor/index.ts` — export it
- `apps/web/src/lib/editor/store.ts` — placement-based `checkTransitionsAfterEdit`
- `apps/web/src/components/editor/TransitionsPanel.tsx` — dangling badges + race-free `atSec`
- `apps/web/src/lib/editor/__tests__/transitions.test.ts` — 4 unit tests
