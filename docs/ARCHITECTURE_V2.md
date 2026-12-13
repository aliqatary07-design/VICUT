# VICUT — Architecture V2 (10-Agent Swarm Blueprint)

Status: **Phases 0–3 implemented; Phase 3.5 stabilization applied**
(see §7 for verification metrics and §9 for crate dispositions).
Supersedes the crate-topology portions of `PLAN.md` Milestones 7+; the
product rules in `AGENTS.md` remain binding and win on any conflict.

## 1. Mission and non-negotiables

Transform VICUT from the working GPUI/ffmpeg-pipe prototype (Milestones
1–6, shipped) into a self-contained native NLE:

1. **Zero external binaries in the primary engine.** No per-frame
   `ffmpeg.exe` subprocesses for playback, scrubbing, audio, or export.
   Windows-first native decode/encode (Media Foundation + D3D11VA),
   pure-Rust demux/audio (`symphonia`), GPU compositing (`wgpu`/WGSL),
   real-time audio (`cpal`). An ffmpeg fallback may survive only as an
   isolated bridge for exotic codecs the OS cannot decode — never as the
   primary path, and it must be named as such in the UI.
2. **MENA-first.** Pixel-identical Arabic RTL text in preview *and*
   export (shaping, not just direction), bilingual LTR/RTL UI, opt-in
   on-device Arabic+English captions.
3. **Zero-defect discipline.** Every commit compiles with
   `RUSTFLAGS="-D warnings"`, zero `#[allow(dead_code)]`, zero
   placeholder/stub UI, zero silent failures, zero blocking work in
   `render()` or in an audio callback. Settings-first: every cap, path,
   resolution and backend choice is an `AppSettings` field with a UI
   control (AGENTS.md rule 1).

## 2. The 10-agent org (ownership boundaries)

No agent approves its own code. Every change passes the 5-stage loop in
§5: Spec (A01) → Parallel implementation (A02–A08) → Adversarial review
(A09 + consuming peer) → Test/benchmark gate (A10) → Commit + green CI
(A01). Independent crates are worked in parallel; shared contracts are
locked by A01 *before* implementation starts.

| ID | Codename | Owns | Phase 0 deliverable |
|---|---|---|---|
| A01 | ARCHITECT | Workspace topology, `crates/engine-api` contracts, this document, phase gates | This blueprint; locked Phase 0 contracts |
| A02 | MEDIA-ENGINE | `crates/media` (MF/`symphonia` decode, seek index, proxies) | — (Phase 1) |
| A03 | GPU-RENDER | `crates/gpu` (`wgpu`/WGSL, scopes) | CPU **reference compositor** behind the `Compositor` trait — the golden model Phase 2 must pixel-match |
| A04 | AUDIO-DSP | `crates/audio` (`cpal`, mixer, master clock) | `MasterClock` (sample-count authority) + click-free `linear_gain` |
| A05 | CORE-NLE | `crates/core` (timeline model, undo, keyframes) | Unchanged; its `MediaTime`/`BlendMode`/`TextStyle` are the shared vocabulary |
| A06 | EXPORT-IO | `crates/export` (native HW encode, queue, interchange) | `ExportJob` guarded state machine + progress/revision contract |
| A07 | ARABIC-AI | `crates/text`, `crates/ai` (shaping, captions) | RTL/LTR `direction_of` first-strong contract over core styles |
| A08 | UI-UX | `apps/desktop` (GPUI) | Unchanged in Phase 0 (no consumer wiring yet — see §6) |
| A09 | REVIEWER | Adversarial audit gate for every diff | Phase 0 audit (§7) |
| A10 | QA-PERF | Tests, parity/drift/perf gates, CI | Phase 0 verification run (§7) |

## 3. Crate topology (target, with Phase 0 state)

```
apps/desktop            GPUI app (single EditorState entity)      [existing]
crates/
  core        vicut-core        timeline model, ticks, validation  [existing, unchanged]
  media       vicut-media       decode/probe/composite/export      [existing; native impl = Phase 1]
  cli         vicut-cli         headless validate/inspect/export   [existing]
  plugin      vicut-plugin      plugin sandbox                     [existing, out of V2 critical path]
  engine-api  vicut-engine-api  LOCKED CONTRACTS (below)            [Phase 0: new]
  gpu         vicut-gpu         wgpu compositor + scopes           [Phase 0: reference impl; Phase 2: wgpu impl, reference retained as golden oracle]
  audio       vicut-audio       cpal master-clock mixer + DSP      [Phase 0: clock + gain ramp]
  text        vicut-text        Arabic shaping + caption render    [Phase 0: direction contract]
  export      vicut-export      MF HW encode + queue + interchange [Phase 0: job state machine]
```

Notes:

- `crates/media-intelligence` is an orphan crate (its own `[workspace]`
  table excludes it from the workspace). It is **not** part of V2
  topology and is left untouched by Phase 0; A01 will schedule its
  adoption or removal explicitly — silently absorbing it into the
  workspace would break the zero-warning gate.
- New crates have **zero new external dependencies** in Phase 0 (only
  `vicut-core` / `vicut-engine-api` path deps). `wgpu`, `windows`,
  `cpal`, `symphonia`, `ringbuf` are added in the phase that first
  implements against them, with signatures verified against the pinned
  crate source / Context7 at that time — never guessed.
- Dependency direction is one-way: `engine-api → core`;
  `gpu/audio → engine-api + core`; `export → engine-api`; `text → core`
  (the unused `vicut-core` dependency was removed from `vicut-export`);
  `desktop/cli → media, engine-api, gpu, audio, text, export`.
  `core` never depends on an engine crate; nothing depends on GPUI
  outside `apps/desktop`.

## 4. Locked Phase 0 contracts (`crates/engine-api`)

Only surface with a first implementation or a test-proven consumer is
declared (AGENTS.md: no speculative dead code). Deferred traits are
listed in §6 with their landing phase.

| Contract | Definition | First implementation / consumer |
|---|---|---|
| `CanvasSize::new/validate/pixel_count/byte_len` | checked, overflow-safe canvas math | `VideoFrame::new`, `vicut-gpu`, `vicut-export` |
| `VideoFrame` | BGRA bytes, length == `w*h*4` enforced | `vicut-gpu` reference compositor; `vicut-media` MF decoder + test stubs |
| `AudioBuffer` | interleaved finite `f32`, whole frames; rounded-to-nearest `duration()`/`end()` in ticks (never summed into a position — see invariants below) | `AudioDecoder` impls; `vicut-audio` clock agreement test |
| `Revision(u64)` | monotonic job generation token (stale results discarded) | `ExportJob` (bumps once per transition/progress change) |
| `CompositeLayer` | frame + core `BlendMode` + validated opacity | `vicut-gpu` |
| `LayerTransform` / `DropShadow` | pos/scale/rotation/anchor/crop/flip/corner-radius + optional shadow, validated | `vicut-gpu` (CPU reference + wgpu), desktop preview population |
| `grade_pixel` / `apply_grade_bgra` | canonical normalized grading math (legacy chain, then highlights/shadows/whites/blacks/vibrance/tint), clamped | `vicut-gpu` (both impls), `vicut-media` grade mirror (single math source) |
| `Lut3d` / `parse_cube` | strict .cube parser (2..=65, exact `size³·3` finite values), validated | `vicut-gpu` (CPU trilinear + GPU 3D texture), desktop `.cube` loader |
| `MaskParams` / `ChromaKeyParams` / `LayerTransition` | rect/ellipse mask (feather/invert/rotation), chroma key (similarity/smoothness/spill), core-kind transition + progress | `vicut-gpu`, desktop preview population |
| `Scopes` | RGB+luma histogram (256), luma waveform + vectorscope (64×64), canonical binning | `vicut-gpu` (compute atomics + CPU accumulation), desktop scopes panel |
| `Compositor::composite_with_adjustment` | default trait method: composite + `apply_grade_bgra`; wgpu overrides with a final shader pass | `vicut-gpu`, desktop preview (preview/export share the graph from Phase 6) |
| `EngineError` / `EngineResult` | typed boundary errors, always user-surfaceable | `engine-api`, `gpu`, `audio`, `export` (`text` depends on `core` only in Phase 0) |
| `trait VideoDecoder` | `decode_at(MediaTime)`, `duration()` | `vicut-media` `MediaFoundationDecoder` (Phase 1) + test stub |
| `trait AudioDecoder` | `decode_range(start, duration)` | `vicut-media` `SymphoniaAudioDecoder` (Phase 1) + test stub |
| `trait Compositor` | `composite(&[CompositeLayer], CanvasSize, MediaTime)` | `ReferenceCompositor` (golden oracle) + `WgpuCompositor` (Phase 2), same signature |

Invariants: ticks are `vicut_core::MediaTime` (120_000/sec) everywhere —
float seconds never cross the engine boundary; frames are BGRA
(AGENTS.md rule 5); errors are typed, never `.ok()`-swallowed. Struct
fields are public following `vicut-core` style, so invariants are
enforced at construction (`new`) and engine consumers revalidate before
indexing (the gpu compositor does) — a hand-built struct literal bypasses
construction checks by design; `pixel_count()`/`byte_len()` are pure
arithmetic and do not self-enforce, but checked construction (`new`/
`validate`, incl. the `MAX_CANVAS_PIXELS` 67_108_864 px ceiling) bounds
every allocation in in-repo consumers, which revalidate before use.
Audio positions derive from absolute sample indices (`MasterClock`);
per-block tick durations round to the nearest tick and must never be
summed into a position.

## 5. Collaboration protocol (every milestone)

1. **Spec (A01):** exact trait signatures + acceptance criteria published
   before code; work partitioned by crate for parallel agents.
2. **Implement (A02–A08):** inside owned crates only, against locked
   contracts. No `todo!()`, no stubs presented as features, no
   `#[allow(dead_code)]`.
3. **Review (A09 + consuming peer):** grep-verified checklist — no dead
   symbols, exact dependency signatures verified in source, bounded
   memory via `AppSettings`, no UI/audio-thread blocking, settings-first.
4. **Verify (A10):** `cargo fmt --check` over the gated package list
   (see `.github/workflows/build-desktop.yml`; `vicut-plugin` excluded
   until its format debt is scheduled),
   `RUSTFLAGS="-D warnings" cargo test` over core/media/cli plus the
   five V2 crates (the desktop crate's `#[cfg(test)]` code is not
   compiled by this gate — accepted gap, §8; only its release build is
   CI-checked; `vicut-plugin`
   excluded — it was never in the gate, pulls `windows-sys` needing
   `dlltool.exe` on GNU toolchains, and joins when next touched),
   plus phase-specific parity/perf gates
   (GPU-vs-reference pixel tests, A/V drift < 8 ms, composite < 4 ms).
5. **Ship (A01):** atomic `type(scope): summary` commits; **green
   `windows-latest` CI required before the next phase starts.** On CI
   failure the owning agent + A09 fix the root cause *and sweep the whole
   touched crate for the same error class* before re-pushing (rustc
   aborts early; first errors are never the only ones).

## 6. Migration path off ffmpeg pipes (phased, gate-kept)

The current engine (`crates/media`: child-process ffmpeg/ffprobe,
pipe decode, filter-graph export) stays the shipping fallback until each
replacement passes its parity gate. Cutover is per-capability, never
big-bang:

| Phase | Replaces | With | Exit gate (abridged) |
|---|---|---|---|
| 0 | — | Contracts + reference/test primitives (§3–4); CI fmt + workspace tests | Zero warnings; all prior tests green |
| 1 | Pipe decode/playback + rodio-class audio | MF `IMFSourceReader`+D3D11VA decode (frame-accurate CFR/VFR seek table), `symphonia` audio, `cpal` thread, `MasterClock` authority, smart proxies; shadow-compare MF vs ffmpeg probe results, surface mismatches | 1080p/4K locked 30/60 fps, A/V drift < 8 ms, 0 MB binaries on playback path |
| 2 | CPU pixel pass + ffmpeg preview filters | `wgpu` compositor behind `Compositor`: transforms, grading, .cube LUT, transitions, masks, chroma, scopes | Headless golden tests pixel-match `ReferenceCompositor`; < 4 ms/frame for 3×1080p layers |
| 3 | Prototype GPUI panels | Direct-manipulation UI: real text/scrub inputs, canvas gizmos, snapping timeline, keyframe lane, `Ctrl+K`, RTL/LTR UI | Full project edit (import→cut→grade→export) with mouse+keyboard only |
| 4 | Chunked PCM mixer | Mixer panel, fades/crossfades, EQ/comp/gate/ducking, LUFS targets | Zero clicks; LUFS within ±0.5 in automated tests |
| 5 | drawtext export text | Shaping text engine into `vicut-gpu` (identical preview/export), caption track, opt-in local Whisper-class captions | Arabic+harakat golden pixel test; SRT/ASS round-trip |
| 6 | ffmpeg filter-graph export | `crates/export`: GPU frames → MF `IMFSinkWriter` HW encode (NVENC/QSV/AMF, honest encoder reporting), batch queue, EDL/FCPXML/OTIO | Headless export matches preview frame-for-frame, faster than realtime, 0 external binaries; then remove ffmpeg bundling from CI |
| 7 | — | Media bins/relink, `.vicutpack`, diagnostics HUD, soak gate, installer/portable release | 10-min soak: no leaks/crashes, < 8 ms drift, deterministic save/reload/export |

Deferred contracts (declared only with their first implementation, per
§4): `HardwareEncoder` (Phase 6, with the MF sink writer), `TextRenderer`
(Phase 5, with the shaping rasterizer), `crates/ai` (Phase 5). The
desktop app consumes the new crates starting Phase 1 (`MasterClock` +
decoder swap); Phase 0 intentionally wires nothing into GPUI so the
shipping Milestone 6 app is untouched.

Phase 1 deviations, recorded honestly at the Phase 1 commit:

- **Shadow-compare MF vs ffmpeg probe results: NOT implemented**
  (zero code). Native decode is primary with an explicit, labelled
  FFmpeg fallback instead; failures surface via `engine_detail()` in
  Settings and the editor status line. A probe-parity shadow pass
  remains a future gate item if MF/ffmpeg disagreement is observed.
- **"0 MB binaries on playback path" is qualified:** zero ffmpeg
  subprocesses on the standard-codec (H.264/HEVC) playback path; the
  fallback engages ffmpeg only when the native decoder fails or the
  codec is unsupported, and is always named as such.
- **SeekIndex keyframes:** symphonia 0.5.5 `Packet` exposes no
  keyframe flag, so only entry 0 is marked keyframe; MF timestamp
  seeking needs no keyframe bit (index is used for frame snap +
  duration authority).
- **Duration authority:** `MF_PD_DURATION` is unreachable without an
  `IMFSource` (`MFCreateSourceFromURL` does not exist in windows
  0.61.3), so the demux-built `SeekIndex` is the duration authority,
  with last-frame PTS as secondary fallback.
- **Proxy transcoder is interim FFmpeg**, offline/background only,
  never on the playback path; MF hardware encode lands in Phase 6.
- **Import thumbnails still decode via FFmpeg** (`dialogs.rs`); the
  native decoder covers preview/playback, not thumbnail generation.

Phase 2 deviations, recorded honestly at the Phase 2 commit:

- **Blend-mode naming:** the directive lists "Add" as the seventh mode;
  `vicut-core`'s 7th `BlendMode` is `Difference` and the core enum wins
  (serde compatibility). The CSS separable-blend set is otherwise
  identical and golden-tested.
- **Transitions:** core `TransitionType` has no `Push` kind — Push maps
  to `Slide` (verified against the core enum). CrossDissolve/Fade/Zoom
  opacity is engine-owned on the incoming carrier only; reveal/offset
  remain solely for the single-layer stream fast-path.
- **Stream fast-path retained:** single-plain-layer playback still
  installs frames synchronously on the UI thread (identity path, no
  effects); all multi-layer/effected previews composite on the
  background executor through the `Compositor` trait.
- **GPUI surface sharing deferred:** wgpu renders to offscreen
  textures with readback to BGRA `RenderImage` (the §8 interim path);
  direct GPUI surface sharing remains a later decision. `poll(Wait)`
  happens only on the background executor, never in `render()`.
- **Preset LUTs:** name-only presets (no inline table) are skipped by
  the GPU path; user `.cube` files load as inline `LutData` and paint.
- **Shadow approximation:** drop shadow is a shared 9-tap box-blur of
  the layer alpha silhouette in both implementations (identical by
  construction, not a multi-pass Gaussian).
- **New tonal grade params are preview/GPU-only until Phase 6:** the
  five new `EffectType`s (Highlights/Shadows/Whites/Blacks/Vibrance)
  and grade `Tint` round-trip through project files and CLI JSON, but
  the export filter graph does not yet consume them.
- **Cargo.lock windows unification:** resolving the `wgpu-hal` 0.58 vs
  `gpu-allocator` windows-version conflict unified `windows` at 0.58 in
  the gpu graph (the GPUI graph shifted within its requirements);
  desktop compile remains CI-MSVC-verified.

## 7. Phase 0 verification (A09 audit + A10 gate)

Recorded at commit time; reproduced by the commands in §5 step 4 plus
`git diff` audit. Baseline before Phase 0: 141 tests green
(71 core + 54 media + 16 cli). Phase 0 adds:

- `vicut-engine-api`: 6 tests (canvas overflow + pixel ceiling, frame
  length, audio duration math incl. round-to-nearest, revision, opacity,
  trait stubs)
- `vicut-gpu`: 9 tests (transparent matte, opaque, half-opacity blend,
  multiply/screen formulas, zero-opacity no-op, separable modes over
  transparent and semi-transparent destinations, oversized-canvas
  rejection, size-mismatch error)
- `vicut-audio`: 5 tests (clock derivation, zero-rate rejection,
  buffer/clock tick agreement, gain ramp incl. non-finite fail-safety,
  round-to-nearest ticks + saturating advance)
- `vicut-text`: 5 tests (Arabic RTL, neutral/LTR defaults, digit/mark-led
  text is not RTL, first-strong mixed text, core-style direction/validity)
- `vicut-export`: 6 tests (happy path, invalid transitions, monotonic
  progress bounds + revision discipline, actionable failure reason,
  construction validation, zero-frame job)

Total after Phase 0: **172 tests green** (141 baseline + 31 new),
`RUSTFLAGS="-D warnings"`, exit 0, reproduced locally.

A09 findings fixed during Phase 0 (examples of the sweep rule):
`ExportJob::complete()` originally snapped progress before validating
state, so a rejected transition still mutated the job — fixed and
covered by the invalid-transition test. The unused `vicut-core`
dependency in `crates/export` was removed rather than kept "for later".
A09 round 1 (FAIL → fixed): CSS separable-blend formula corrected for
transparent destinations in `vicut-gpu`; `MAX_CANVAS_PIXELS` ceiling +
`try_reserve_exact` bound compositor allocations; tick conversion rounds
to nearest with the absolute-sample-index rule documented; `direction_of`
counts only letters as RTL-strong (digits, every Mn mark in the
Arabic/Hebrew blocks, and tatweel skipped — A09 rounds 2–3 completed
the mark enumeration after U+0653/U+05C1/U+FB1E/U+0897 counterexamples;
the enumeration is pinned to the toolchain's Unicode version and must
be re-verified when rustc's Unicode data advances);
dead pub getters (`VideoFrame::canvas`, `MasterClock::sample_rate`,
`ExportJob` id/canvas/total getters, `gpu::composite_layers`,
`Revision::get`) deleted; export progress made monotonic and
`ExportJob::fail` requires an actionable reason; CI gained a
`pull_request` trigger and `--locked` test/build steps.
A09 also found pre-existing format debt: `crates/plugin` has 103
rustfmt diffs while every other workspace crate (including the desktop
app) is clean. Reformatting it would bury Phase 0 under ~900 lines of
unrelated churn, so the CI format gate covers all packages except
`vicut-plugin` until that crate is next touched (documented in the
workflow), and it likewise stays out of the test gate (see §5 step 4)
until it is touched and MSVC-verified.

### Phase 1 verification (appended at the Phase 1 commit)

Shipped: `vicut-engine-api` gained `EngineError::BackendFailure`;
`crates/media` gained `MediaFoundationDecoder` (MF `IMFSourceReader` +
D3D11VA, RGB32, `SeekIndex` seek snap), `SymphoniaAudioDecoder`
(48 kHz stereo normalization), `AutoFrameSource`/`PlaybackStream`
(native-first with labelled FFmpeg fallback), `BoundedFrameCache`,
and the bounded cancellable `ProxyManager`; `crates/audio` gained
`CpalAudioEngine` (lock-free ringbuf callback, click-free gain slew,
underrun silence-guard) with `MasterClock` as the A/V authority;
desktop wired all of it behind Settings (`decode_engine`,
`proxy_disk_cap_mb`, byte-budgeted frame cache) with rodio removed.

Verified locally (actual executed runs only):
- Scoped `cargo fmt --check` (9 gated packages): clean.
- `RUSTFLAGS="-D warnings" cargo test --locked` over the six
  locally-linkable packages: **110 passed** (core 71, audio 12 —
  including the simulated 60-minute drift test at exactly 0 ticks —
  engine-api 7, gpu 9, text 5, export 6), exit 0.
- `cargo check --locked -p vicut-media -p vicut-cli --all-targets`:
  exit 0 (the local type oracle for the windows-crate code).
- `vicut-media`/`vicut-cli` **tests execute in CI** (windows-latest
  MSVC): the local GNU toolchain has no `dlltool.exe`, so
  windows-crate test binaries cannot link locally. Their counts are
  deliberately not claimed here until a CI run log is read.

A09 adversarial audit: round 1 **FAIL** (12 findings — D3D11 manager
attribute identity, proxy Drop hang, B-frame seek-index rejection,
native-audio window anchoring, push/flush clock semantics, unchecked
allocations/overflow, dead production surface) → all fixed at root
cause with same-class sweeps; round 2 **FAIL** (narrow: two overflow
sweep items in `scale_bgra_bilinear`/`SeekIndex::duration`) → fixed
with checked/saturating arithmetic + regression asserts; round 3
**PASS** (gates reproduced independently).

### Phase 2 verification (appended at the Phase 2 commit)

Shipped: `vicut-engine-api` gained the Phase 2 contracts (§4):
`LayerTransform`/`DropShadow`, `MaskParams`/`ChromaKeyParams`/
`LayerTransition`, `Lut3d` + strict `parse_cube`, `Scopes`, the shared
canonical `grade_pixel`/`apply_grade_bgra`, and
`composite_with_adjustment` (default trait method; wgpu overrides with
a final pass). `vicut-core` gained the six tonal `ColorGrade` fields,
five `EffectType`s (Highlights/Shadows/Whites/Blacks/Vibrance), the
grade-vs-wash `Tint` split, `EffectMask.rotation`, and
`ClipTransform` corner-radius/shadow fields with validation.
`vicut-gpu` gained the full-math `ReferenceCompositor` (golden oracle;
canvas-size restriction removed) and `WgpuCompositor` (wgpu 26,
ping-pong RGBA8 canvas, pooled textures, 3D LUT textures, scopes
compute atomics, loud parity/soak tests). `vicut-media`'s grade mirror
delegates to the single `apply_grade_bgra`. Desktop wired it all:
background-executor compositing (no CPU pre-grade), lazy wgpu init
with labelled `Reference (CPU)` fallback incl. the adapter-failure
reason in `Active GPU`, Inspector grade rows + Mask/Chroma sections +
`.cube` loader/clear (undoable), toggleable scopes panel
(histogram/waveform/vectorscope), Settings rows for GPU acceleration
and scopes.

Verified locally (actual executed runs only):
- Scoped `cargo fmt --check` (9 gated packages): clean.
- `RUSTFLAGS="-D warnings" cargo test --locked` over the five
  locally-linkable packages: **106 passed** (core 71, engine-api 12,
  audio 12, text 5, export 6), exit 0.
- `cargo check --locked -p vicut-gpu -p vicut-media -p vicut-cli
  --all-targets`: exit 0 (local type oracle for wgpu/windows code).
- `vicut-gpu` parity/soak, `vicut-media`/`vicut-cli`, and desktop
  **tests execute in CI** (windows-latest MSVC): the local GNU
  toolchain has no `dlltool.exe` to link windows/wgpu test binaries,
  and GPUI needs MSVC. Parity is asserted within ±1/255 vs the CPU
  golden model; counts are not claimed until a CI run log is read.

A09 adversarial audit: round 1 **FAIL** (8 findings — `preview_model`
engine fields missing (desktop would not compile), BGRA/RGBA channel
swap at the GPU boundary, adjustment ping-pong feedback selection,
pointer-keyed LUT cache, scopes image never rendered, unbounded
`block_on`, discarded adapter-failure reason, unclamped CPU LUT) → all
fixed at root cause with same-class sweeps; round 2 **FAIL** (narrow:
transition attached to both neighbours + placement-blind opacity mix
skip) → incoming-only carrier + placement gating; round 3 **FAIL**
(narrow: Zoom double-fade + stale dissolve test) → Zoom added to both
engine-owns checks + test updates; round 4 **PASS** (gates reproduced
independently).

### Phase 3 verification (appended at the Phase 3 commit)

Shipped: direct manipulation end to end. `crates/text` gained
`Locale{En,Ar}` + the `StrKey` string table (102 keys, exhaustive
EN/AR translations, parity-tested). `crates/core` gained clip link
groups (`link_group_id`) + color labels, keyframe commands
(add/move/delete/set-easing with easing validation in
`validate_clip_motion`; the directive's `CubicBezier(f32,f32,f32,f32)`
maps to the existing `Easing::Bezier` — no rename, serde compat),
marker next/prev navigation, and `shortcuts.rs` (Vicut/Premiere/
DaVinci/CapCut preset tables, conflict reporting, palette fuzzy
scoring). Desktop gained: a reusable `TextInput` (gpui-example
lineage: focus ring, caret, grapheme arrows/Home/End, selection,
copy/cut/paste, Unicode/IME incl. Arabic, Enter commit / Esc cancel)
wired to project rename, marker labels, and text-clip editing;
`ScrubNumber` (drag = live preview via the editor drag transaction,
exactly one undo checkpoint on mouse-up; right-click reset;
double-click exact typing) across Inspector transform/grade/
volume/speed/transition-duration rows; preview-canvas gizmo
(select topmost layer, drag move with center/thirds snap guides,
corner scale with Shift-free aspect, top rotation handle with Shift
15° snap, 9:16 safe-area toggle); timeline trim-mode toolbar
(Select/Razor/Ripple/Roll/Slip/Slide onto the existing core ops,
edge cursors, live delta badge), cursor-centered Ctrl+wheel zoom,
Shift+wheel pan, rubber-band multi-select, track-header lock/mute/
solo/eye/reorder, clip color tags, filmstrip from cached asset
thumbnails (zero decode in `render()`); keyframe lane (diamond
toggle at playhead + easing-cycle/delete chips); Ctrl+K fuzzy
command palette with preset shortcut badges; right-click context
menus (clip/track/preview); resizable split panes persisted in
settings; bilingual EN/AR live switching (Settings → Interface,
native menus rebuilt on switch, AR mirrors chrome direction via
`Locale::direction`); crash-recovery journal (dirty snapshots every
≥60s beside `settings.json`, restored at launch, cleared on
save/open).

Phase 3 deviations, recorded honestly:

- **i18n label migration is partial.** The `StrKey` table itself is
  complete and parity-tested (102 keys × EN/AR, both directions), and
  live-localized surfaces include the native menus, the command
  palette, the Settings button, and the Interface settings tab.
  Remaining panel literals (some transport/timeline/inspector
  captions) still render English until migrated key by key;
  `EditorState::t()` is the migration seam.
- **Gizmo geometry is approximate.** The selection box is
  axis-aligned (rotation is applied to the clip, not to the box
  outline), and its rect derives from asset dimensions scaled by
  the preview-decode cap. Gizmo edits write the clip's base
  `ClipTransform`; at a playhead where keyframes animate the same
  property, the keyframed value still wins resolution.
- **Ctrl+K is the palette in every preset.** GPUI fires *all*
  matched key bindings, so preset-variable keys are bound only by
  `apply_shortcut_preset` (stale keys from the previous preset are
  shadowed with `NoAction`). Premiere's literal Ctrl+K cut key is
  therefore not used — its split row takes `C` (documented in the
  core table).
- **TextInput is single-line** (paste converts newlines to spaces,
  matching project/marker-name model validation); multi-line text
  editing remains the inspector style controls.
- Desktop compile and desktop `#[cfg(test)]` code remain
  CI-executed only (accepted gap, §8): local evidence is scoped
  fmt + reading verification against gpui-0.2.2 registry sources.

Verified locally (actual executed runs only):

- Scoped `cargo fmt --check` (9 gated packages): clean.
- `RUSTFLAGS="-D warnings" cargo test --locked` over the five
  locally-linkable packages: **115 passed** (core 78, text 7,
  engine-api 12, audio 12, export 6), exit 0.
- `cargo check --locked -p vicut-gpu -p vicut-media -p vicut-cli
  --all-targets`: exit 0.
- `vicut-gpu` parity/soak, `vicut-media`/`vicut-cli` tests, and the
  desktop MSVC build **execute in CI** (windows-latest); counts are
  not claimed until a CI run log is read.

A09 adversarial audit: round 1 **FAIL** (narrow: dead pub surface —
`TimelineTool::ALL`/`label()` and an unused input getter in private
desktop modules would fail `-D warnings`) → deleted at root cause;
round 2 **PASS** (sweep clean, gates reproduced).

## 8. Risks and open A01 decisions

- **MF/D3D11VA specifics** (seek accuracy on VFR, HEVC/AV1 HW decode
  availability, encoder fallback honesty) are Phase 1 verification
  items; the `VideoDecoder` trait is the seam that keeps a failure here
  from spreading.
- **wgpu surface sharing with GPUI 0.2.2** may force an interim
  readback texture path in Phase 2; the `Compositor` trait absorbs
  either choice without touching callers.
- **`crates/media-intelligence` adoption** and the `whisper` model
  packaging (size, licensing) are explicit future A01 decisions, not
  Phase 1 blockers.
- **Accepted CI gaps (A09 round 1, recorded honestly):** the desktop
  crate's `#[cfg(test)]` code is not compiled by any CI step (only its
  release build is), so test-code rot there is invisible until scheduled;
  `vicut-media` integration tests skip gracefully when ffmpeg is absent
  and the CI Test step does not yet hard-require ffmpeg (the Bundle step
  asserts its presence). Both are Phase 1 gate items, not silent holes.
  (Phase 3.5 closed the first: a "Compile desktop tests" step now runs
  `cargo test -p vicut-desktop --no-run` in CI.)

## 9. Crate dispositions and repo hygiene (Phase 3.5)

- **`crates/plugin`** (workspace member, `vicut-plugin`): the plugin-system
  scaffold. It is **format-gated** now, but its code does not compile yet
  (pre-existing bit rot found in Phase 3.5: duplicate `PluginResult`
  re-export, a stale `rename_all = "uppercase"` serde attribute, macro
  expansion errors). It stays out of the Test step until repaired; it is
  not an active product crate and no Phase 1–3 code depends on it.
- **`crates/media-intelligence`** (`vicut-media-intelligence`): the
  designated **home of the Phase 5 AI features** (captioning, beat/scene
  detection, object tracking, reframe, background removal, provider
  registry). It remains a separate workspace (own `[workspace]` key) until
  Phase 5 adopts it, so Phase 5 must extend THIS crate and never create a
  duplicate `crates/ai`.
- **`docs/archive/`**: superseded v0.x audit reports moved out of `docs/`
  (PROBLEM-AUDIT, UI-UX, UI-CORE-INTEGRATION, E2E-STRESS-TEST,
  RELEASE-CANDIDATE) so `docs/` reflects V2 only.
- **Moonrepo removed**: the two leftover `moon.yml` files were deleted
  (no root moon config exists); README/dev commands are plain `cargo`.
- **`brand/marks/`**: legacy and `vicut-*` SVGs were hashed and are NOT
  duplicates (different content), so nothing was deleted; only the
  `vicut-*` set is referenced by `NOTICE.md`.
- **`crates/media/setup/`**: `setup.ts` + `ffmpeg.json` are genuinely
  invoked by `media-deps.yml`; stale comments referencing a non-existent
  `pin.ts` were corrected (pinning is a manual edit of `ffmpeg.json`).
- **`.github/copilot-instructions.md`**: trimmed to delegate to
  `AGENTS.md` and this document; the legacy Ultracite/Biome JS rules were
  removed (no web frontend exists in the V2 tree).
