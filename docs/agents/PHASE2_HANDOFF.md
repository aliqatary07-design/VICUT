# Phase 2 Handoff (A01 → Phase 3)

Phase 2 — Real-Time wgpu GPU Compositor, Color Grading, Masks &
Video Scopes — is complete in commit
`feat(phase2): wgpu GPU compositor, grading, LUTs, masks, chroma, transitions, scopes`
and pushed to `main`. A09 adversarial audit: **PASS** (round 4; see
ARCHITECTURE_V2.md §7 Phase 2 verification). CI verdict for the Phase 2
push is confirmed manually by the user (same pattern as Phases 0–1);
gpu parity/soak, media/cli tests, and the desktop MSVC build execute
there — locally only `cargo check` type-oracles them (GNU toolchain has
no `dlltool.exe`).

## Shipped

- **`crates/engine-api` (A01 contracts, §4):** `LayerTransform` +
  `DropShadow`, `MaskParams`, `ChromaKeyParams`, `LayerTransition`,
  `Lut3d` + strict `parse_cube`, `Scopes`, canonical
  `grade_pixel`/`apply_grade_bgra`, and
  `Compositor::composite_with_adjustment` (default method; wgpu
  overrides with a final shader pass, so preview and the Phase 6
  export graph share one shader graph).
- **`crates/core` (A05):** `ColorGrade` +6 tonal fields (highlights,
  shadows, whites, blacks, vibrance, tint), five new `EffectType`s,
  grade-vs-wash `Tint` split (param-less = grade), `EffectMask.rotation`,
  `ClipTransform` corner-radius + shadow fields with validation.
  Serialization stays manual (`project_file.rs` + cli `render.rs`/
  `main.rs`/`project_io.rs` updated in lockstep; old files load with
  identity defaults).
- **`crates/gpu` (A03):** `ReferenceCompositor` full math (golden
  oracle; canvas-size restriction removed) and `WgpuCompositor`
  (wgpu 26.0.1, default backends incl. DX12/Vulkan software adapters
  for headless CI): ping-pong RGBA8 canvas, pooled textures,
  BGRA↔RGBA swizzle at the engine boundary, 3D LUT textures, scopes
  compute atomics, bounded `block_on` with deadline. Parity tests
  assert ±1/255 vs the reference and fail loudly without an adapter;
  soak test (500×1080p) asserts a bounded texture pool.
- **`crates/media`:** grade mirror delegates to the single
  `apply_grade_bgra` (one grading math source).
- **`apps/desktop` (A08):** background-executor compositing (grade in
  the layer, no CPU pre-grade; `poll(Wait)` never in `render()`),
  lazy wgpu init with labelled `Reference (CPU)` fallback including
  the adapter-failure reason, Inspector grade rows + Mask/Chroma
  sections + `.cube` load/clear (undoable checkpoints), toggleable
  scopes panel (histogram/waveform/vectorscope from the cached
  scopes image), Settings rows (GPU acceleration, scopes) + `Active
  GPU` label.

## Locked invariants Phase 3 must preserve

1. **One grading math:** `grade_pixel` in `vicut-engine-api` is the
   only grading implementation; mirrors delegate.
2. **Engine-owned transition opacity:** CrossDissolve/Fade/Zoom
   opacity lives in the engine transition on the incoming carrier
   only. Desktop must not also mix (double-fade — A09 rounds 2–3);
   reveal/offset are stream-fast-path-only fields.
3. **BGRA at the engine boundary:** `VideoFrame` is BGRA; the GPU
   swizzles to RGBA on upload and back on readback. LUT texture data
   is RGB-ordered f32 and is never swizzled.
4. **`poll(Wait)` discipline:** compositing runs only on the
   background executor; never block in GPUI `render()`.
5. **Fallbacks are labelled, never silent:** `Active GPU` /
   `Active decoder` strings name the actual backend and reasons.
6. **Settings-first:** `gpu_accel`, `scopes_enabled` are
   `AppSettings` fields with UI controls and sane defaults.
7. **Dead surface is deleted, never `#[allow(dead_code)]`**
   (desktop `components/*` pre-existing hits untouched, out of scope).

## Deviations (recorded in ARCHITECTURE_V2.md §6)

BlendMode `Difference` is core's 7th mode (directive "Add" — core enum
wins); Push maps to Slide; stream fast-path CPU retained for
single-plain-layer playback; GPUI surface sharing deferred (offscreen
readback interim); name-only preset LUTs skipped unless inline data;
shadow is a shared 9-tap box-blur approximation; new tonal grade
params are preview/GPU-only until the Phase 6 export graph;
Cargo.lock windows unification (0.58 in the gpu graph).

## Phase 3 entry criteria

- Phase 2 CI green on `windows-latest` (gpu parity/soak + media tests
  + desktop MSVC build) — user-confirmed, as Phases 0–1.
- Keep the `Compositor` trait seam: Phase 3 UI work must not composite
  in `render()`; the stream fast-path stays the only UI-thread paint.
- The `TextRenderer` trait slot (Phase 5) shapes text in `vicut-gpu`;
  Phase 3's UI text inputs must not grow a second text path.
