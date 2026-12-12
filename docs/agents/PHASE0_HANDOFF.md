# Phase 0 Handoff — A01 ARCHITECT → Phase 1

Status: Phase 0 complete pending green `windows-latest` CI on push.
Blueprint: `docs/ARCHITECTURE_V2.md` (binding; §9 of the master prompt
mapped to §7 there).

## What shipped

- Five new workspace crates, **zero new external dependencies**:
  - `crates/engine-api` (`vicut-engine-api`, → `vicut-core`): locked
    contracts — `CanvasSize` (+ `MAX_CANVAS_PIXELS` = 67_108_864 ceiling),
    `VideoFrame` (BGRA, length-checked), `AudioBuffer` (finite samples,
    round-to-nearest tick duration), `Revision`, `CompositeLayer`,
    `EngineError`/`EngineResult`, traits `VideoDecoder`, `AudioDecoder`,
    `Compositor`.
  - `crates/gpu` (`vicut-gpu`, → engine-api + core): `ReferenceCompositor`,
    CPU golden model for Phase 2 wgpu parity. Correct CSS separable-blend
    formula (`co = αs(1−αb)Cs + αs·αb·B(Cb,Cs) + (1−αs)αb·Cb`); canvas-sized
    layers only; bounded allocation via `try_reserve_exact`.
  - `crates/audio` (`vicut-audio`, → engine-api + core): `MasterClock`
    (single `AtomicU64`, saturating advance, sample-derived position),
    `samples_to_ticks` (round-to-nearest, saturating), `linear_gain`
    (f64 math, non-finite → silence).
  - `crates/text` (`vicut-text`, → core only): `direction_of` first-strong
    (letters only count as RTL-strong; digits, every Mn mark in the
    Arabic/Hebrew blocks, and tatweel skipped), `style_direction`,
    `is_renderable_style`.
  - `crates/export` (`vicut-export`, → engine-api only): `ExportJob`
    guarded state machine; monotonic progress; `fail(reason)` requires a
    non-empty actionable reason; revision bumps once per real change.
- CI (`.github/workflows/build-desktop.yml`): rustfmt gate over 9 packages
  (`vicut-plugin` excluded — 103 pre-existing diffs, joins when touched),
  `pull_request` trigger, `--locked` test/build, artefact uploads gated
  off PRs. Test step: core/media/cli + 5 V2 crates under `-D warnings`.

## Verified metrics (A10, local GNU toolchain)

`cargo test --locked` over the 8 gated packages: **172 passed, 0 failed**
(141 baseline + 31 new: engine-api 6, gpu 9, audio 5, text 5, export 6).
`cargo fmt --check` over the 9 CI packages: clean. Exit 0.

## Deviations from the master prompt (deliberate, A01-signed)

1. `HardwareEncoder` / `TextRenderer` traits **not** declared in Phase 0 —
   no speculative dead traits (AGENTS.md pre-push audit). They land in
   Phase 6 / Phase 5 with their first implementations.
2. `crates/ai` not scaffolded — Phase 5 owns it with the first caption
   implementation.
3. No `apps/desktop` wiring in Phase 0 — shipping Milestone 6 app untouched.

## Accepted gaps (explicit, Phase 1 gate items)

- Desktop `#[cfg(test)]` code is not compiled by any CI step.
- `vicut-media` integration tests skip when ffmpeg is absent; CI Test step
  does not yet hard-require ffmpeg.
- `vicut-plugin` outside fmt/test gates until touched + MSVC-verified.
- `crates/media-intelligence` remains an orphan workspace; adoption or
  removal is a future explicit A01 decision.

## Invariants Phase 1 must preserve

- Positions derive from absolute sample indices (`MasterClock`), never by
  summing rounded block durations (< 8 ms drift gate).
- Canvas allocations stay under `MAX_CANVAS_PIXELS`; consumers revalidate
  public-field structs before indexing.
- Errors typed and user-surfaceable; no `.ok()` swallowing; no blocking
  decode/probe work in `render()` or audio callbacks; generations via
  `Revision`.
- Every new external dependency (MF/`windows`, `symphonia`, `cpal`,
  `ringbuf`) enters only in the phase that first implements against it,
  signatures verified in pinned source, `CREATE_NO_WINDOW` centralized.

## Phase 1 entry criteria

Green CI on the Phase 0 commit, then A02/A04 start: MF `IMFSourceReader`
+ D3D11VA decode behind `VideoDecoder`, `symphonia` behind
`AudioDecoder`, `cpal` thread driving `MasterClock`; shadow-compare MF
vs ffmpeg probe results with mismatches surfaced, never substituted.
