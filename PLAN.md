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

## Milestone 8 — Creator Suite: every transition, animation and text option

Benchmarked against CapCut, Premiere Pro and Kdenlive. Rule of the house:
one parametric transition definition evaluated in three places — the wgpu
preview shader, the CPU reference compositor (parity tests), and the ffmpeg
export graph — so preview and export always match. New transition kinds land
in `vicut-core` (`TransitionType`), mirrored in `vicut-engine-api`
`LayerTransition`, implemented in `crates/gpu/src/shaders.rs` + `reference.rs`,
and mapped to ffmpeg `xfade`/custom graph segments in `vicut-media` export.
Every kind that cannot be mirrored exactly is rejected at the model layer,
never silently approximated.

### 8A — Transition catalog (all of them, in three tiers)

Tier 1 — parametric, shader + reference + xfade export (ship first):
- [ ] Cross dissolve / fade, dip to black, dip to white, fade through color
- [ ] Wipe: linear (4 directions + angle), soft-edge/feathered wipe
- [ ] Push/slide (both clips move), cover/reveal variants
- [ ] Zoom in/out (center + corner origin), zoom blur
- [ ] Spin (rotate + scale), swing, bounce-in edge
- [ ] Iris: circle, diamond, star; barn doors; clock sweep; fan/blinds
- [ ] Radial dissolve, pixelize/dissolve noise (seeded hash, deterministic)
- [ ] Blur dissolve (exists), defocus-in, lens-blur radial
- [ ] Glitch: RGB split, slice shift, block scramble (seeded, deterministic)
- [ ] Flash: white flash, black flash; strobe
- [ ] Page peel (simple curl approximation: rotating wedge reveal)
- [ ] Gradient wipe (grayscale gradient map from an image or built-in ramp)
- [ ] Morph-cut style: short cross-dissolve + audio alignment window preset

Tier 2 — shader-only parametric (export via custom filter chain, no xfade):
- [ ] Shake (decaying sine offset), jitter, chromatic aberration zoom
- [ ] Light leak / film burn overlay blend (additive gradient sweep)
- [ ] 3D cube flip and page curl (true geometric) — preview wgpu + export
      `xfade` is NOT enough, so these require a custom export graph slice;
      ship only with pixel-parity tests, otherwise keep Tier 3.

Tier 3 — explicitly out (documented, rejected honestly):
- [ ] Optical-flow morph, AI scene-aware blends, 360/VR transitions

Cross-cutting for every kind:
- [ ] Per-transition easing curve (linear/ease-in/out/cubic-bezier), duration
      handles on the timeline cut, direction/origin controls in Inspector
- [ ] Audio crossfade curve paired with the video transition (equal-power /
      equal-gain / linear), J/L-cut offsets in ticks
- [ ] Browser Transitions tab rebuilt as a searchable catalog with animated
      thumbnails (rendered by the reference compositor once, cached)

### 8B — Text: free movement and rich overlays (CapCut-style)

- [ ] Free drag on the preview monitor: click-drag moves the selected text
      clip anywhere (fractional canvas coords), corner handles scale,
      rotation handle rotates — all writing keyframable position/scale/
      rotation props, with snap to center/thirds/safe areas
- [ ] Text gizmo during playback: drag creates/moves X/Y keyframes instead of
      mutating the static anchor (toggle "keyframe on drag")
- [ ] Rich text: font family/weight/size, letter-spacing, line-height,
      outline width+color, shadow (offset/blur/opacity), highlight/background
      box, per-line alignment — preview paints it, export drawtext mirrors it
- [ ] Curved/path text (arc angle + radius) for titles
- [ ] Auto-captions: Whisper engine (`crates/media-intelligence`) wired to a
      Caption track on the timeline, word-by-word highlight optional,
      SRT/VTT/ASS import/export round-trip
- [ ] Title template gallery (lower-third, opener, end-card, big-impact,
      minimal) built on the rich-text model — templates, not hardcoded text

### 8C — Animation presets (in / out / loop), one click

Presets are keyframe generators over the existing `AnimProp` lane
(opacity/scale/pos/rotation) + grade — no new evaluator:
- [ ] Entrances: fade, slide (4 dirs), zoom-pop, bounce, elastic, blur-in,
      spin-in, typewriter (per-character opacity via text clip split),
      glitch-in, swing
- [ ] Exits: the same catalog reversed
- [ ] Loops/idle: pulse, float, shake, wobble, wave (continuous, stoppable)
- [ ] Each preset: easing choice, duration, and "apply to all selected"
- [ ] Speed ramps + freeze frame + reverse UI on `ClipTimeMap` (model and
      evaluator already shipped; wire timeline curve editor + presets:
      smooth ramp in/out, heartbeat, jump-cut freeze)
- [ ] Effect-parameter keyframe lane (today only motion props keyframe):
      exposure/blur/vignette amounts become animatable

### 8D — Layers that feel comfortable (Premiere/Kdenlive ergonomics)

- [ ] Unlimited tracks via settings (`max_video_tracks`/`max_audio_tracks`),
      add/remove/reorder tracks, track height + collapse
- [ ] Per-track lock, hide (preview+export), mute/solo (audio), target track
      for paste/insert edits
- [ ] Linked A/V selection as one unit (move/trim together, unlink), group/
      ungroup clips, nest/compound as a single clip (ops exist, UI polish)
- [ ] Adjustment layer: an effect/grade carrier clip affecting everything
      below it (model: transparent clip with grade — render-plan support)
- [ ] Layer styling: opacity, blend modes (normal/multiply/screen/overlay/
      soft-light/add) in preview shader + export blend filters
- [ ] Eyedropper color pick for chroma/mask colors from the monitor

### 8E — Cutting options parity

- [ ] Ripple/roll/slip/slide trim with keyboard modifiers + live preview
      (Phase 3 shipped the modes; modifier UX + drag preview remain)
- [ ] Blade-all-tracks, blade-at-playhead shortcuts, split-to-fill gap
- [ ] Insert/overwrite edits from source monitor (three-point editing),
      source patching per track
- [ ] Multicam-lite: angle switching on a synced group (cut-only, no auto-sync)

### Acceptance for Milestone 8

- [ ] Every Tier-1 transition renders pixel-identical (within tolerance) in
      preview reference, wgpu preview, and ffmpeg export for a fixed
      synthetic two-clip render plan (parity test per kind)
- [ ] Text drag on the monitor at 1080p keeps 60 fps preview (no work in
      `render()` beyond the existing poller pattern)
- [ ] A 3-minute talking-head + titles + captions + transitions short made
      entirely in VICUT matches a CapCut reference export shot-for-shot
      (manual gate, recorded in the release notes)
