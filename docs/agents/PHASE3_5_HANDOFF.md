# Phase 3.5 Handoff — Architecture Stabilization

Status: implemented in the working tree; awaiting A09 verdict and CI.
HEAD before this pass: 009e499 (Phase 3 CI fixes, pushed).

## Structural decomposition (pure splits, public APIs preserved)

| Original | Lines before | After |
|---|---|---|
| `apps/desktop/src/editor.rs` | 5454 | `editor/{mod.rs 886, playback.rs 725, preview_ops.rs 748, timeline_ops.rs 922, drag_scrub.rs 703, text_editing.rs 364, effects_ops.rs 344, settings_ops.rs 282, export_ops.rs 185, tests.rs 334}` |
| `crates/gpu/src/lib.rs` | 2056 | `gpu/{lib.rs 39, shaders.rs 259, reference.rs 426, wgpu_compositor.rs 903, scopes.rs 163, tests.rs 292}` |
| `crates/core/src/project.rs` | 3146 | `project/{mod.rs 502, ops.rs 1403, validation.rs 291, tests.rs 962}` |
| `apps/desktop/src/panels/inspector.rs` | 1490 | `inspector/{mod.rs 123, clip.rs 489, effects.rs 276, overlays.rs 294, tracks.rs 167, helpers.rs 105}` |
| `apps/desktop/src/panels/timeline.rs` | 1493 | `timeline/{mod.rs 55, drag.rs 158, interactions.rs 117, headers.rs 140, lanes.rs 459, render.rs 212, toolbar.rs 413}` |

Split fidelity evidence from the agents: editor non-blank line multiset 4885 = 4885
(tests compared whitespace-insensitively, 10093 = 10093 chars); gpu function-name
multiset identical and 9/9 tests preserved; core and panels item-preservation checks
reported 0 missing items and identical string-literal multisets. Visibility was only
widened where a cross-module caller exists (`pub(super)` / `pub(crate)`).

## Single sources of truth

- **Project IO**: canonical `.vicut` parse/serialize/migrate/validate now lives in
  `vicut_core::project_io` (`crates/core/src/project_io.rs`, 2731 lines, 15 tests).
  `apps/desktop/src/project_file.rs` 2688 → 209 lines (facade + media-bin sidecar),
  `crates/cli/src/project_io.rs` 1039 → 37 lines. ~3480 duplicated parsing lines
  removed. The desktop schema is the canonical superset; the shared parser accepts
  both dialects (fps object/number/fraction/preset, transition
  `type|durationTicks|cross-dissolve` vs `kind|duration|crossDissolve`, tracking
  `source: "auto"` → Detector). The CLI now shares the desktop's stricter handling
  of malformed input (all valid fixtures still parse).
- **Render plan**: `vicut_core::render_plan` (`crates/core/src/render_plan.rs`,
  894 lines, 10 tests) owns the `RenderPlan` model, track ordering, compound
  expansion, multicam resolution, sorting, duration, plan JSON/hash/EDL.
  `apps/desktop/src/render_plan.rs` 1168 → 652 (keeps `build_export_spec`,
  `media_grade`, `media_transition`, `active_transition_at` and the desktop JSON
  dialect via the injected `RenderJson`); `crates/cli/src/render.rs` 908 → 394
  (keeps its private clip-payload serializers, deliberately not unified because
  they are not byte-identical). ~1030 duplicated lines removed.

## CI and crate dispositions

- `.github/workflows/build-desktop.yml`: `vicut-plugin` added to the Format gate;
  new step **Compile desktop tests** (`cargo test --locked -p vicut-desktop --no-run`)
  closes the long-standing gap where desktop `#[cfg(test)]` code was never
  compiled in CI. Execution of desktop tests remains a scheduled item.
- **`crates/plugin`**: fmt-clean now, still non-compiling (pre-existing bit rot:
  duplicate `PluginResult` re-export, stale serde attribute, macro errors). Stays
  out of the Test step until repaired. Documented in `ARCHITECTURE_V2.md` §9.
- **`crates/media-intelligence`**: designated home of the Phase 5 AI features,
  kept as a separate workspace until Phase 5 adopts it. **Never create
  `crates/ai`.** Documented in §9.

## Repo hygiene

- Five legacy v0.x audit reports moved to `docs/archive/`.
- Both leftover `moon.yml` files deleted (no root moon config); README dev
  commands are plain `cargo`.
- `.github/copilot-instructions.md` trimmed to delegate to `AGENTS.md` and
  `ARCHITECTURE_V2.md` (legacy Ultracite/Biome JS rules removed; no web frontend
  exists in V2).
- `media-deps.yml` / `setup.ts` comments no longer reference the non-existent
  `pin.ts` (pinning is a manual edit of `ffmpeg.json`).
- `brand/marks/` SVG pairs were hashed: they are NOT duplicates, so nothing was
  removed; only the `vicut-*` set is referenced by `NOTICE.md`.
- Dependency audit: duplicate crate versions in the workspace graph are
  transitive of the pinned GPUI 0.2.2 / wgpu 26 stacks (unifying them would
  risk breaking those pins); no trivially unifiable direct dependency was found.

## Verification (executed locally)

- `cargo fmt --check` on 10 gated packages → EXIT 0.
- `RUSTFLAGS=-D warnings cargo test --locked -p vicut-core -p vicut-engine-api
  -p vicut-audio -p vicut-text -p vicut-export` → EXIT 0, **140 passed**
  (core 103, engine-api 12, audio 12, export 6, text 7).
- `RUSTFLAGS=-D warnings cargo check --locked -p vicut-gpu -p vicut-media
  -p vicut-cli --all-targets` → EXIT 0.

CI-executed only (local GNU toolchain lacks dlltool/MSVC): desktop compile and
`--no-run` test compile, gpu/media/cli test execution.

## A09

Adversarial audit round 1: **PASS**. Verified with file:line evidence: zero
dead code / `#[allow(dead_code)]` / `todo!` in the new module trees; imports and
re-exports resolve (`cargo check` on core/gpu/media/cli `--all-targets` under
`-D warnings` Finished); split fidelity exact (editor 13=13 tests, gpu 9=9,
core project 32=32; project-IO 11/12 desktop tests migrated with the 12th kept
in the facade); facades are thin with no duplicated parsing; ARCH §9 accurate
(brand marks: 0 duplicate SHA-256 groups; plugin defects confirmed at
`crates/plugin/src/lib.rs:22,35` and `crates/plugin/src/api.rs:602`).
One non-blocking comment nit in the CI workflow was fixed immediately after.
