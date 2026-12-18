# VICUT — Roadmap to v1.0

Checkboxed end-to-end plan. Milestones 1–3 shipped in the Indigo & Ice-White
pass; 4–6 are the remaining path to v1.0.

## Milestone 1 — Rock-Solid Media Engine & Playback ✅

- [x] Root-cause audit of import → probe → clip → decode → preview → audio
- [x] `ffmpeg.exe`-only probing is bulletproof (Duration/resolution/FPS/audio
      parsing from `ffmpeg -i` stderr; works with spaces + Unicode paths)
- [x] No silent 5s fallback: probe failures surface a clear error and a
      re-probe/relink affordance; stills keep the explicit 5s hold
- [x] Real video frames in the GPUI preview monitor (BGRA → `RenderImage`,
      multi-layer compositing, decode errors surfaced in the monitor)
- [x] Synchronized audio playback (rodio) with playhead start/stop/seek
- [x] Chunked 10s audio playback: range decodes, seamless prefetch-append,
      pause/resume in place, no restart-on-tick decode storms
- [x] `CREATE_NO_WINDOW` (0x08000000) on all Windows FFmpeg subprocesses
- [x] Deadlock-proof export: `-nostdin`, null stdin/stdout, dedicated
      stderr-drain thread, timeout-polled cancel, RAII child guard
- [x] CI uploads slim (`vicut-desktop-windows-slim`, engine downloads on
      demand to `%LOCALAPPDATA%\VICUT\bin`) + portable
      (`vicut-desktop-windows-portable`, `ffmpeg.exe` sidecar) artifacts

## Milestone 2 — Indigo & Ice-White UI Overhaul & Tabs ✅

- [x] `theme.rs` design tokens: Indigo/Ice palettes, dark + light modes,
      semantic NLE colors (video/audio/text/effects/playhead)
- [x] Sharp-crisp components (buttons `px(5–6)`, panels `px(8)`, clips `px(4)`)
      with Primary / Secondary / Ghost / Segmented variants; no pill buttons
- [x] Top header bar (44px): brand + project + save status, undo/redo,
      Settings, Export CTA (FFmpeg status in Settings → Engine; dismissible
      banner only when the engine is missing)
- [x] Left tabbed resource dock: Media | Text | Transitions | Effects | Audio
- [x] Right tabbed inspector: Video | Audio | Effects | Project
- [x] Preview monitor chrome: aspect/quality badge, matte viewport,
      monospace timecode transport with loop + volume
- [x] Timeline: semantic clip colors by track kind, V1/V2/A1 headers,
      rose playhead, toolbar with tools + zoom/fit

## Milestone 3 — Settings System (`settings.json`) ✅

- [x] `AppSettings` persisted to `%APPDATA%/VICUT/settings.json` (safe fallback)
- [x] Tabbed Settings modal: General/Editor, Performance, Engine & Paths,
      Appearance
- [x] Live wiring: preview resolution, frame-cache cap, FFmpeg path
      override + Auto-Detect & Test, default export dir, default FPS/res,
      auto-save interval, snap default, Indigo Dark / Ice-White Light themes

## Milestone 4 — Core Editing Polish ✅

- [x] Razor/split tool + ripple delete, undo/redo polish
- [x] Drag-and-drop media import from Windows Explorer
- [x] Keyboard shortcuts: `Space`, `J/K/L`, `Ctrl+Z/Y`, `S`/`B` split,
      `Delete`, `+/-` zoom
- [x] Smooth scrubbing over the bounded preview LRU cache (proxy
      transcoding remains a future performance item)
- [x] Duplicate clip (slip/slide core ops exist; inspector wiring is
      Milestone 5 polish)

## Milestone 5 — Creative Tools & Presets ✅

- [x] Text/Title overlays rendered in preview & export (Browser Text tab
      presets insert real text clips; Inspector edits size/color/9-point
      position/box, content cycles starter copy — no free-text input yet;
      preview paints native monitor overlays, export uses drawtext with
      the Settings → Engine font)
- [x] Transitions: fade/dissolve/wipe/slide in preview & export (Browser
      Transitions tab applies at the nearest cut; Inspector duration
      ±0.1s + remove; Zoom/Blur ride the crossfade without geometry)
- [x] Basic color/filter sliders (exposure, saturation, temperature)
      (Inspector Effects steppers with per-control Reset + Reset All and
      Browser grade presets; one `ColorGrade` model drives the preview
      pixel pass and the export `eq`/`colorbalance` chain identically)
- [x] Audio fades/volume polish, waveform accuracy (Inspector Audio tab:
      volume % + dB readout, fade steppers; timeline waveforms crop by
      trimmed `source_in`/`duration×speed` and scale with clip volume)
- [x] Aspect-ratio presets: 16:9 YouTube, 9:16 TikTok/Reels, 1:1
      (Inspector → Project one-click canvas switch + Settings default
      resolution incl. 1080×1080; preview framing and export follow)

## Milestone 6 — Export Engine & Release Packaging ✅ (v1.0)

- [x] Export modal presets: YouTube 1080p, Reels/TikTok 9:16, Lightweight 720p
      (+ Match Project; Indigo & Ice-White modal with path preview,
      "Change Path…", effective-spec readout, Start Export/Cancel;
      presets override a settings copy in `vicut-media`, never the project)
- [x] Real export progress (header %) + Cancel Export (kills ffmpeg)
- [x] "Open output folder" affordance (modal completion banner + header
      status; Explorer `/select` on Windows, Finder/xdg-open fallbacks,
      off the UI thread, failures surfaced in the status line)
- [x] Windows icon/metadata for `vicut-desktop.exe` (multi-size
      `apps/desktop/assets/vicut.ico` embedded via `build.rs` +
      `winresource`, Windows-target-gated; ProductName/FileDescription/
      FileVersion set)
- [x] Tag-triggered release packaging (`.github/workflows/release.yml` on
      `v*` tags: tests with `-D warnings`, release build, slim + portable
      zips with bundled FFmpeg, SHA256SUMS, automatic GitHub Release;
      no installer this round)

## Milestone 7+ — Real Editing Suite (خطة بناء محرر مونتاج قوي)

Ordered by dependency, not glamour: every phase below is only "done" when it
respects the AGENTS.md contract — settings-first, zero silent failures,
background jobs keyed by a generation token, bounded memory, and no work in
`render()`.

### P0 — Playback & Stability (must be boring before it is beautiful)

- [ ] Streaming playback hardening: per-layer streams for multi-track/PIP,
      no reopen on simple cuts, underrun counters visible in Settings → Engine
      (native MF stream + MasterClock authority shipped in ARCH-V2 Phase 1;
      per-layer/PIP streams still pending)
- [ ] Proxy media: generate half/quarter-res H.264 proxies on import (settings:
      "Proxy media: off / on import / 720p / 540p"), auto-swap in preview,
      originals only for export; progress + cancel; disk-usage cap
      (bounded generation manager shipped in ARCH-V2 Phase 1 with an interim
      FFmpeg transcoder; preview auto-swap still pending)
- [x] Frame-accurate seeking on VFR sources (timestamp-indexed seek table,
      cached per asset) instead of keyframe-only `-ss`
      (`SeekIndex` shipped in ARCH-V2 Phase 1)
- [ ] Decode pipeline diagnostics panel: fps, dropped/held frames, decoder
      restarts, cache hit-rate, audio chunk state (live, no `println!`)
- [ ] Crash recovery: autosave on every N edits + restore prompt on launch
- [ ] Acceptance: 30/60 fps playback of 4K H.264 + 1080p multi-layer for
      10 minutes with no decoder restarts and < 1 frame of drift

### P1 — Core Editing Depth

- [ ] Trim modes: ripple / roll / slip / slide with keyboard modifiers and
      live preview during the drag
- [ ] Track targeting + source patching; more than V1/V2/A1/A2 (settings:
      max video/audio tracks)
- [ ] Linked A/V groups, detach/attach, sync-offset repair for drifted audio
- [ ] Clipboard: cut/copy/paste, duplicate, paste-at-playhead, multi-select
      with box/rubber-band selection
- [ ] Snapping engine: clips, playhead, markers, clip edges (settings: snap
      threshold in px), toggle with `N`; magnetic timeline option
- [ ] Markers (timeline + per-clip), goto next/prev marker
- [ ] Acceptance: every edit is one undo step, keyboard-only workflow possible,
      edits never mutate the project when validation fails

### P2 — Audio That Sounds Professional

- [ ] Per-clip gain (−60…+12 dB), fade-in/out handles, audio crossfades
- [ ] Channel mixer: mono/stereo, pan, per-track volume + mute/solo
- [ ] Waveform-accurate scrubbing (decode peaks once, cache in project)
- [ ] Sidechain ducking (music under voice), loudness normalization to
      −14 LUFS with true-peak limiter on export
- [ ] Audio effects: EQ (3-band), compressor, noise gate; presets per genre
- [ ] Acceptance: A/V sync ≤ 10 ms across 30 minutes, no clicks at chunk
      boundaries, no silence gaps when a chunk is late

### P3 — Effects, Color & Motion

- [ ] Effect stack per clip (order, enable/disable, copy/paste attributes)
- [ ] Transitions: crossfade/dissolve/wipe/slide/zoom, duration handles,
      rendered the same way in preview and export (one shared filter graph)
      (Phase 2 shipped the wgpu preview graph: CrossDissolve/Fade/Wipe/
      Slide/Zoom/Blur via `LayerTransition`; export sharing lands Phase 6.
      Phase 3 added timeline trim modes Ripple/Roll/Slip/Slide + inspector
      transition-duration scrub)
- [ ] Speed ramps + freeze frames with keyframed time maps (model already
      supports `ClipTimeMap`)
- [ ] Keyframe editor for effect parameters (linear/bezier easing, copy/paste)
      (Phase 3 shipped the motion keyframe lane: diamond toggle at playhead,
      add/move/delete keyframe commands, easing cycle incl. cubic Bezier;
      effect-parameter lane + copy/paste remain)
- [ ] Color: exposure/contrast/saturation/temperature/HSL, 3D LUT (.cube)
      import, scopes (histogram + waveform) on the preview
      (Phase 2 shipped: exposure/contrast/highlights/shadows/whites/blacks/
      saturation/vibrance/temperature/tint grading, `.cube` import, and
      histogram/waveform/vectorscope scopes on the GPU preview path;
      HSL effect + export graph remain Phase 6)
- [ ] Masking: rectangle/ellipse/bezier with feather; tracker (P1 of effects)
      (Phase 2 shipped rectangle/ellipse + feather/invert/rotation masks
      and chroma key on the GPU preview; bezier/tracker remain)
- [ ] Acceptance: preview and export pixel-match within tolerance on the same
      render plan hash (`hash_render_plan` already exists)

### P4 — Text, Captions & Graphics

- [ ] Title templates (lower third, opener, end card) with editable fields
- [ ] Rich text overlay: font family/weight/size/letter-spacing, outline,
      shadow, background box, alignment guides
- [ ] Subtitle import/export (SRT, VTT, ASS), auto-split long lines, burn-in
      option, caption track on the timeline
- [ ] Stickers/shapes/emoji, safe-area overlays for 9:16
- [ ] Speech-to-text captions (local Whisper-class engine, opt-in download)
- [ ] Acceptance: captions survive project save/load round-trip and burn-in
      matches the on-screen preview

### P5 — Export & Interchange (creator-grade)

- [ ] Presets: YouTube 1080p/4K, Reels/TikTok 9:16, square, audio-only;
      bitrate/CRF control, two-pass option
- [ ] Hardware encoders where available (NVENC/QSV/AMF) with automatic
      software fallback and honest "encoder used" reporting
- [ ] Batch/queue export with per-job status, cancel-all, resume after crash
- [ ] Interchange: EDL export/import, FCPXML/OTIO, Premiere XML (round-trip)
- [ ] Stills: PNG sequence, GIF/WebP export for socials
- [ ] Acceptance: export uses the same `RenderPlan` as preview, cancellation
      never leaves a truncated file presented as success

### P6 — Speed & Ergonomics

- [ ] Command palette (`Ctrl+K`) indexing every action + settings
- [ ] Fully rebindable shortcuts, conflict detection, presets (Premiere,
      DaVinci, CapCut)
- [ ] Context menus on clips/tracks/monitor, drag-drop reorder of tracks
- [ ] Customizable workspace: panel show/hide, dock widths, saved layouts
- [ ] Recent projects, project templates, "new from aspect ratio" presets
- [ ] Acceptance: no action requires a menu more than two levels deep

### P7 — Media Management & Collaboration

- [ ] Bin/collection system with folders, tags, ratings, search, smart bins
- [ ] Relink flow for moved media; checksum-based auto-relink
- [ ] Proxy + cache management UI (sizes, clear, relocate — settings-first)
- [ ] Shared project packages (`.vicutproj` self-contained with media or
      links), version history snapshots
- [ ] Optional cloud sync adapter behind a trait (no hard dependency)
- [ ] Acceptance: opening a project on another machine with relinked media
      reproduces the exact render plan hash

## Milestone 8 — Creator Suite: transitions, text, animation, layers

Benchmarked against CapCut / Premiere Pro / Kdenlive. Revised after a
code-level review of the first draft — corrections that reshape the plan:

1. Export does NOT use `xfade`. Transitions are per-segment filter chains
   with time expressions (`clip((t-st)/dur,0,1)`), and today Zoom/Blur
   export as plain alpha fades while the preview really zooms/blurs —
   parity is already broken there. Fixing that is Phase 1, before any new
   kind ships.
2. Blend modes already exist end-to-end in `vicut-engine-api` +
   `crates/gpu` (7 modes, uniform `u[65]`, parity-tested) — the desktop
   hardcodes `BlendMode::Normal` (`preview_model.rs`) and export overlays
   normally. This is wiring work, not new engine work.
3. Shader uniforms are a fixed `[f32; 80]` with free slots (24–27, 67–79):
   new transition params (softness, origin, seed) fit without a layout
   break. Kind ids are matched in `wgpu_compositor.rs`, `reference.rs`,
   and slug maps in core `project_io.rs`, CLI and `crates/plugin` — every
   new kind touches all of them (checklist per kind below).
4. `drawtext` has no letter-spacing and no text-on-path. Rich text must be
   scoped to what export can mirror (outline, shadow, box, line spacing,
   alignment); the rest is deferred behind a rasterization decision, not
   silently preview-only.
5. Speed ramps/freeze/reverse evaluate in preview (`ClipTimeMap`,
   `preview_model.rs`) but export uses constant `speed` + input seeking.
   UI curve editing is blocked on a media-crate export project (Phase 9).
6. An adjustment layer needs a post-composite pass; the wgpu preview draws
   per-layer quads with no accumulated target, so it is an architecture
   spike (Phase 10 decision gate), not a routine feature.
7. Typewriter-by-clip-splitting destroys undo granularity (one preset =
   many clips). It needs a `reveal` field on the text model instead —
   sequenced in Phase 6, not a preset hack.

### Phase 0 — Transition registry + parity harness (foundation)

- [ ] One kind-registry table in `vicut-core` docs: slug (project_io, CLI,
      plugin maps), shader id, export strategy per kind. Exhaustive
      matches already compiler-guide new variants — keep them exhaustive.
- [ ] GPU parity tests per kind: 16×16 synthetic layers at progress
      0.25/0.5/0.75 asserted against the reference compositor.
- [ ] Media export tests per kind: graph-string asserts on the
      time-expression form + one end-to-end probe per batch.
- Gate: existing 6 kinds pass the new harness unchanged.

### Phase 1 — Export parity fixes for existing kinds

- [ ] Zoom: export `scale`/`crop` expression driven by the same progress
      expression (preview zooms around center today).
- [ ] Blur: export `gblur` with sigma mapped from progress (preview box
      blur radius `progress*12` in reference.rs — mirror the mapping).
- [ ] Wipe/Slide/CrossDissolve/Fade: keep, covered by harness asserts.
- Gate: gpu + media suites green; e2e export still probes correctly.

### Phase 2 — Tier-1 kinds batch A (cheap shader + cheap export)

Per kind: core enum + 3 slug maps + shader branch + reference branch +
export chain + gpu parity test + media test + browser catalog + StrKeys.
~150–250 lines across ~7 files each; ship in small PRs, one kind per PR.

- [ ] Dip to black / dip to white / fade-through-color (needs a color
      field on `ClipTransition`, serde-defaulted for old projects)
- [ ] Push (both clips translate), Cover/Reveal direction variants
- [ ] Iris circle, Iris diamond; Barn doors; Clock sweep; Blinds (5–9 slats)
- [ ] Feathered wipe (softness in free uniform slot 67)
- [ ] Page peel wedge (2.5D approximation — labelled as such in UI)

### Phase 3 — Tier-1 kinds batch B (deterministic hash effects)

One documented integer-hash formula in `vicut-engine-api`, mirrored in
WGSL and in the export expression (or `geq` filter), parity-tested:
- [ ] Pixelize dissolve, Radial dissolve, Gradient wipe (built-in ramps)
- [ ] Glitch: RGB split, slice shift, block scramble (seeded)
- [ ] Flash white / flash black / strobe
- [ ] Shake-in (decaying sine offset; also exported as overlay x/y expr)

### Phase 4 — Text free movement on the monitor

- [ ] Preview paint publishes painted text rects into editor state
      (hit-test data, no layout work inside `render()` beyond paint)
- [ ] Drag body = move (fractional canvas coords, snap to center/thirds/
      safe-area), corner handle = scale, top handle = rotate; writes the
      existing keyframable transform props; "keyframe on drag" toggle
- [ ] Export: static positions already work via drawtext; keyframed ones
      generate piecewise-linear `x=`/`y=` expressions from the lane
- Gate: monitor drag at 1080p holds preview fps (desktop CI + manual)

### Phase 5 — Rich text, exportable subset only

- [ ] Model fields on core text content (serde-defaulted): outline
      width/color, shadow offset/blur/color, tracking→NO (deferred),
      line spacing, alignment, font weight via font-file selection
- [ ] Preview paint and export drawtext (`borderw`, `shadowx/y`,
      `line_spacing`, `box`) updated in the same PR; visual-diff check on
      a synthetic title card
- [ ] Template gallery (lower-third/opener/end-card/minimal) on this model
- Deferred (documented rejection): letter-spacing, curved/path text —
      revisit only with a text-rasterization export path

### Phase 6 — Animation preset generators

- [ ] Motion-only first: fade/slide×4/zoom-pop/bounce/elastic/spin-in +
      exits reversed + loops (pulse/float/shake) — generators over the
      existing `AnimProp` lane, one undo step per application
- [ ] Typewriter via new `reveal_chars_per_sec` text field (preview paint
      reveals; export emits capped per-char drawtext enable windows) —
      only after the field exists in core + tests
- [ ] Blur-in/out entrances wait for Phase 8 (effect-param keyframes)

### Phase 7 — Layers comfort (quick wins first)

- [ ] Track lock/hide/mute/solo persisted on `Track`; hidden tracks skip
      preview AND export (render-plan level, both or neither)
- [ ] Add/remove/reorder tracks + settings caps (`max_video_tracks`,
      `max_audio_tracks`); audit hardcoded V1/V2/A1/A2 assumptions
- [ ] Blend mode UI wiring (engine done): per-clip blend picker feeding
      the existing uniform; export via `blend=all_mode=` per segment
- [ ] Eyedropper: pick chroma/mask color from the current preview frame
- [ ] Linked A/V + group/ungroup UI polish (ops exist in timeline_ops)

### Phase 8 — Effect stack wiring + effect-param keyframes

Prerequisite for blur-in presets and most CapCut looks. Today preview
applies grade/mask/chroma/LUT only; Blur/Sharpen/Vignette/Grain/HSL/
Curves/Wheels exist as core data with no runtime.
- [ ] `preview_model` maps clip effects → engine params (new uniform
      slots), reference + WGSL implement, export filters (`gblur`,
      `unsharp`, `vignette`, `noise`, `hue`-family, `curves`, LUT)
- [ ] Inspector: effect list per clip (add/enable/reorder/remove,
      amount stepper) — the stack UI CapCut users expect
- [ ] Effect amounts join the keyframe lane (evaluate in preview_model)

### Phase 9 — Speed ramps/freeze/reverse export (media project)

- [ ] Integrate `ClipTimeMap` ramps to source windows in render-plan;
      export via piecewise `setpts` expressions; disable input-seeking
      for ramped segments (decode-discard instead), keep it otherwise
- [ ] Tests: ramped e2e export duration/content probes; freeze frame
      holds the exact source frame in output
- [ ] Only then: timeline curve editor + ramp presets UI

### Phase 10 — Adjustment layer (decision gate)

- [ ] Spike: can the wgpu compositor accumulate to an offscreen target
      and post-grade it without breaking the GPUI pass structure?
      Export side is easy (grade at z-point); preview is the blocker.
      Go/no-go recorded here before any UI work.

### Phase 11 — Whisper auto-captions on the timeline

Engine exists (`crates/media-intelligence` jobs); core caption cues +
styles exist (`crates/core/src/captions.rs`). Missing wiring only:
- [ ] Settings: model path/download (opt-in, settings-first), language
- [ ] Desktop background job → cues materialized as caption text clips
- [ ] SRT/VTT/ASS import/export round-trip tests

### Acceptance for Milestone 8

- [ ] Every shipped transition kind has gpu parity + media graph tests;
      Zoom/Blur parity fixed in Phase 1 is the regression canary
- [ ] No preview-only feature ships: anything drawtext/ffmpeg cannot
      mirror is deferred in writing (Phase 5 list), never silent
- [ ] A 3-minute talking-head short with titles, captions, transitions
      and a grade built entirely in VICUT, exported and spot-checked
      frame-by-frame against the preview (manual gate)

### Execution sequence — PR backlog (do in order, one PR per commit)

Rules for every PR: `rustfmt --edition 2024` on touched files;
`cargo test -p vicut-core -p vicut-media -p vicut-gpu -p vicut-engine-api`
(run the subset the PR touches, all four if unsure) plus
`cargo check -p vicut-desktop --tests`; waits for CI green on `main`
before the next PR starts; commit `type(scope): summary`. Desktop work
lands on `main` directly (solo repo) — no long-lived branches, so
`browser.rs`/`inspector` merge conflicts cannot accumulate.

Wave A — foundation (blocks everything transition-shaped):
1. PR-A1 `test(gpu)`: parity harness (16×16 layers, progress .25/.5/.75)
   + registry doc table for the existing 6 kinds. Gate: harness green
   unchanged. (Phase 0)
2. PR-A2 `fix(media)`: Zoom export scale/crop expression (Phase 1).
3. PR-A3 `fix(media)`: Blur export `gblur` sigma mirroring preview
   `progress*12` (Phase 1). Gate: e2e export probe test green.

Wave B — transitions (after A; one kind per PR, ~150–250 lines, ~7 files:
core enum, project_io/CLI/plugin slug maps, `wgpu_compositor.rs` id +
branch, `reference.rs` branch, `export.rs` chain, gpu parity test,
media graph test, browser catalog row + StrKeys EN/AR):
4. PR-B0 `feat(core)`: `color` field on `ClipTransition` (serde-defaulted
   `#RRGGBB`) — prerequisite for dip-to-color kinds. Test: old project
   JSON loads with default.
5. PR-B1 dip-to-black; PR-B2 dip-to-white; PR-B3 fade-through-color.
6. PR-B4 Push; PR-B5 Cover; PR-B6 Reveal.
7. PR-B7 Iris circle; PR-B8 Iris diamond; PR-B9 Barn doors;
   PR-B10 Clock; PR-B11 Blinds (slat count via free uniform slot 67).
8. PR-B12 feathered Wipe (softness slot 67 — coordinate with B11 slot
   use per kind, slots are per-kind params, no conflict).
9. PR-B13 page-peel wedge, UI-labelled "approximate".
10. PR-C1..C6 hash batch (Phase 3), only after the integer-hash formula
    lands in PR-C0 `feat(engine-api)` with Rust unit vectors both WGSL
    and export expressions are tested against: Pixelize, Radial,
    Gradient (builtin ramps), Glitch (RGB/slice/block, ONE PR with
    kind subtypes sharing the seed path), Flash (3 variants, 1 PR),
    Shake-in (overlay x/y expression, no shader hash needed).

Wave C — text & animation (independent of B after A; run after B or
interleave one C PR between B PRs — never more than one in flight):
11. PR-D1 `feat(desktop)`: text paint publishes hit rects (Phase 4).
12. PR-D2 drag move/scale/rotate + snap + keyframe-on-drag toggle.
13. PR-D3 export piecewise-linear drawtext x/y for keyframed text.
14. PR-E1 rich-text exportable subset: core fields → preview paint →
    drawtext in ONE PR + title-card visual diff (Phase 5).
15. PR-E2 template gallery on the Phase-5 model.
16. PR-F1 motion preset generators (entrances/exits/loops, one undo
    step each) (Phase 6). PR-F2 `reveal_chars_per_sec` core field +
    preview; PR-F3 export per-char enable windows (capped count).

Wave D — layers quick wins (independent; any time after A):
17. PR-G1 track lock/hide/mute/solo persisted + render-plan skip in
    BOTH preview and export (Phase 7).
18. PR-G2 add/remove/reorder tracks + `max_*_tracks` settings caps;
    audit V1/V2/A1/A2 literals (grep-gated in PR description).
19. PR-G3 blend picker UI + export `blend=all_mode=` (engine exists).
20. PR-G4 eyedropper + linked A/V group UI polish.

Wave E — big projects (each is a mini-milestone, do last in this order):
21. PR-H1 (Phase 8a) effects→engine params: uniform slots + reference +
    WGSL for Blur/Sharpen/Vignette/Grain. PR-H2 (8b) export filters
    (`gblur`/`unsharp`/`vignette`/`noise`) + parity tests. PR-H3 (8c)
    inspector stack UI. PR-H4 (8d) HSL/Curves/Wheels runtime (preview+
    export) and effect-amount keyframes — only after H1–H3 green;
    unblocks blur-in presets (Phase 6 remainder).
22. PR-I1 (Phase 9a) media: ClipTimeMap windows → piecewise `setpts`,
    input-seek disabled for ramped segments. PR-I2 (9b) render-plan
    integration + e2e duration/freeze-frame probes. PR-I3 (9c) curve
    editor UI + ramp presets.
23. Phase 10 gate: PR-J0 docs-only spike verdict (go/no-go on wgpu
    offscreen accumulation) recorded here; implementation PRs only if
    go. Phase 11: PR-K1 settings (opt-in model path) + bg job wiring;
    PR-K2 cue materialization + SRT/VTT/ASS round-trip tests.

Dependency summary: A → B → (C ∥ D ∥ H1) → E2/F3 after H4 → I3 after
I2; J0 anytime (docs), K after C (uses caption text clips). Total:
~38 PRs; Waves A+B ≈ 16 PRs is the full transition catalog, C
+D ≈ 11 PRs, E ≈ 11 PRs. Stop-rule: any PR that cannot pass BOTH its
gpu parity test and its media graph test does not ship — the kind is
deferred in writing (Phase 5 precedent), never preview-only.
