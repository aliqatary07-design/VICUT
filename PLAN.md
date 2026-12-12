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

## Milestone 4 — Core Editing Polish ⏳

- [ ] Razor/split tool + ripple delete, undo/redo polish
- [ ] Drag-and-drop media import from Windows Explorer
- [ ] Keyboard shortcuts: `Space`, `J/K/L`, `Ctrl+Z/Y`, `S`/`B` split,
      `Delete`, `+/-` zoom
- [ ] Smooth scrubbing, proxy/preview caching
- [ ] Duplicate clip, slip/slide refinements

## Milestone 5 — Creative Tools & Presets ⏳

- [ ] Text/Title overlays rendered in preview & export
- [ ] Transitions: fade/dissolve/wipe/slide in preview & export
- [ ] Basic color/filter sliders (exposure, saturation, temperature)
- [ ] Audio fades/volume polish, waveform accuracy
- [ ] Aspect-ratio presets: 16:9 YouTube, 9:16 TikTok/Reels, 1:1

## Milestone 6 — Export Engine & Release Packaging ⏳

- [ ] Export modal presets: YouTube 1080p, Reels/TikTok 9:16, Lightweight 720p
- [x] Real export progress (header %) + Cancel Export (kills ffmpeg)
- [ ] "Open output folder" affordance
- [ ] Windows icon/metadata for `vicut-desktop.exe`
- [ ] Portable single-zip + installer release workflow on tags
