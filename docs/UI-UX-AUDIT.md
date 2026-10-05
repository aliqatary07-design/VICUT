# VICUT UI/UX Forensic Audit — Mission 32

Date: 2026-10-04
Audited revision: post-Mission-31 working tree (`@vicut/web`, `@vicut/api`, `vicut-desktop`)
Scope: read-only forensic audit. **No UI implementation was performed.** The only file
changed outside this document is `.gitignore` (see §0.3).

---

## 0. Method and honesty constraints

### 0.1 What was inspected

| Area | Files read in full |
| --- | --- |
| Web routing | `apps/web/src/routes/index.tsx`, `routes/editor.tsx` (991 L), `routes/__root.tsx` |
| Web editor panels | `EditorWorkspace.tsx` (220 L), `TimelinePanel.tsx` (1271 L), `PreviewPanel.tsx` (759 L), `InspectorPanel.tsx` (1334 L), `BrowserPanel.tsx` (556 L), `EffectEditor.tsx` (543 L), `CaptionsPanel.tsx` (371 L), `ScopesPanel.tsx` (208 L), `ScriptPanel.tsx` (68 L), `KeyframeEditor.tsx` (273 L), `CommandPalette.tsx` (153 L), `EditorContextMenus.tsx` (192 L), `PreferencesDialog.tsx` (162 L), `SaveStatus.tsx`, `ErrorBoundary.tsx`, `FriendlyError.tsx`, `LiveRegion.tsx`, `Hint.tsx`, `useEditor.ts`, `usePreferences.ts` |
| Web engine surface | `lib/editor/index.ts` (full export surface), `store.ts` (slice model), `commands.ts`, `i18n.ts`, `workspace.ts`, `preferences.ts`, `renderer.ts`/`render-job.ts`/`prerender.ts`/`render-cache.ts` (import graph only) |
| Web design system | `styles.css` (196 L), 57 primitives in `components/ui/` |
| Desktop | `main.rs`, `shell.rs`, `theme.rs`, `panels/{browser,preview,inspector,timeline}.rs`, `editor.rs`, `actions.rs` |
| Verification | `scripts/verify-*.mjs` (names/behaviour referenced, not modified) |

### 0.2 Evidence discipline

Every "exists / stub / fake" verdict below is anchored to a file:line or a grep result over
the post-Mission-31 tree. Where a claim could not be verified by reading code, it is marked
**UNVERIFIED** rather than asserted.

### 0.3 One tiny corrective change (required for this deliverable)

`docs/` is listed in `.gitignore:7`, so `docs/UI-UX-AUDIT.md` — the requested deliverable —
would have been untrackable. `.gitignore` now carries:

```
!docs/
!docs/UI-UX-AUDIT.md
```

Nothing else was touched. No source, test, or config behaviour changed.

---

## 1. Current editor entry flow

```
Browser
  └─ GET /                     routes/index.tsx
       ├─ listProjectIds()                       (localStorage index)
       ├─ loadProjectLocal(id) per row           (sync mirror read)
       └─ "+ New project" → editorStore.newProject("Untitled project")
            → saveProjectLocal(p)
            → navigate(/editor, { id })
                                    │
                                    ▼
  GET /editor?id=<projectId>     routes/editor.tsx
       1. Route.useSearch() → { id }
       2. useDocState() — subscribes to the **doc slice only**
       3. loadState: 'loading' → 'ready' | 'missing' | 'corrupt'
       4. useEffect([id]):
          a. migrateLocalToIDB()                  (localStorage → IndexedDB, idempotent)
          b. no ?id  → newProject + saveProjectLocal + setBinAssets([])
                      + persistProjectIDB()  → 'ready'
             ?id   → loadProjectIDBDetailed(id)
                      ↓ miss      ↓ ok
                      loadProjectLocalDetailed(id)
                      ↓ miss      ↓ ok
                   'missing'   editorStore.loadProject → setBinAssets(loadBinForProject)
                                → 'ready'
                      ↓ corrupt
                   'corrupt' (+ last-good recovery offered)
       5. Autosave effect: project change → saveProjectLocal (sync)
                            → debounced persistProjectIDB (prefs.autosaveDelayMs)
       6. apply editing defaults once per project id (snapDefault, zoomDefault)
       7. Persist layout + panel sizes to localStorage
       8. Register ONE window-level keydown listener (commands.ts matcher)
       9. Render <EditorWorkspace> + <CommandPalette> + <PreferencesDialog>
```

**Findings**

- Entry is a **two-page app with no project manager**. The landing page is a bare
  `<ul>` of ids (`index.tsx:42-57`): no thumbnails, no duration/resolution metadata, no
  rename, duplicate, delete, search, sort, or import-project action.
- There is **no deep-link/open-with flow** and **no "recent projects" model**.
- The editor route owns ~700 lines of non-visual orchestration (load, recovery, autosave,
  palette command dispatch, keyboard map) inside a single component file. Every panel
  receives `onNotice={flash}` — a 2.5 s transient string as the **only** user feedback
  channel for the whole editor.
- Load-state screens (`editor.tsx:621-736`) render raw unstyled `<main>` with
  `fontFamily: system-ui`, `maxWidth: 640` — visually unrelated to the editor.

---

## 2. Current page / layout hierarchy

### 2.1 Routes

| Route | File | Purpose |
| --- | --- | --- |
| `/` | `routes/index.tsx` (61 L) | Project list + "new project" |
| `/editor` | `routes/editor.tsx` (991 L) | The entire editor |

There is **no** `/settings`, `/export`, `/templates`, `/assets`, `/brand`, or
`/shortcuts` route. `__root.tsx` provides `TooltipProvider` + a top-level
`ErrorBoundary` + `TanStackDevtools`.

### 2.2 Rendered DOM hierarchy (as shipped)

```
<main style="padding:16; font-family:system-ui; max-width:1280; margin:0 auto">   ← page, light, centered, capped
  <a class="vicut-skip-link">
  <div style="flex; gap:12; flex-wrap:wrap">                                    ← "toolbar" = one wrapping row of 14 text buttons
    ← Home link · <h1>{project.name} · 1920×1080 · 30/1fps · <SaveStatus/>
    · <LayoutSwitcher> · ⌘ Palette · ⚙ Prefs · ↩ Undo · ↪ Redo · ⌨ Shortcuts
    · ✏ Rename · Export JSON · Export EDL · Export MP4… · Export WebM (debug)
    · <label>Import JSON<input type=file hidden></label>
  </div>
  [<ExportMp4Panel/> when toggled]                                              ← full-width block ABOVE the workspace
  <LiveNotice/>
  [<section "Keyboard shortcuts"> grid of 8 command groups]
  <EditorWorkspace>                                                            ← grid, gap 12, margin-top 12
    <div style="flex; gap:12; min-height:320">                                 ← "upper row"
      <div width=leftPx>        <BrowserPanel/>            (layout-gated)
      <Handle role=separator/>                              (vertical splitter, #e5e7eb)
      <div flex:1>                <PreviewPanel/>           ← flex:1, but child has NO flex sizing
      <Handle role=separator/>
      <div width=rightPx>       <InspectorPanel/>          (layout-gated)
    </div>
    <div>                                                    ← "lower stack", margin-top 12
      <TimelinePanel/>                                        (layout-gated)
      <div style="grid; grid-template-columns:1fr 1fr 1fr">   ← bottom strip
        <CaptionsPanel/>  <ScriptPanel/>  <ScopesPanel/>
      </div>
    </div>
  </EditorWorkspace>
  <CommandPalette/>  <PreferencesDialog/>
```

### 2.3 Structural problems

1. **No full-viewport app shell.** `max-width: 1280` + centered `main` means the editor
   is a **web page**, not an application. On a 2560×1440 display ~50% of the screen is
   empty background. An NLE must own the viewport (`100dvh`, `overflow: hidden`,
   internal scroll regions only).
2. **Vertical stacking, not a workspace.** Browser/Preview/Inspector share one row;
   Timeline sits *below* it and is not width- or height-linked to them. A professional
   NLE docks all four around a shared, always-visible timeline.
3. **No application menu bar.** No File / Edit / Clip / Sequence / View / Window menus.
   Actions live in a wrapping toolbar of 14 ungrouped text buttons, several of which are
   destructive or long-running (`Export MP4…`, `Export WebM (debug)`) with equal visual
   weight to `Rename`.
4. **No top-level "action bar" hierarchy.** Undo/redo, layout, palette, prefs, help,
   export and import are interleaved in one flex-wrap row with no separators, grouping,
   or overflow strategy.
5. **Bottom strip is a 3-column grid**, not a dockable/resizable area; `CaptionsPanel`,
   `ScriptPanel` and `ScopesPanel` are peer "panels" of equal visual weight with no tab
   or collapse affordance.
6. **`EditorWorkspace` ignores `sizes.timelinePx`** — `PanelSizes.timelinePx` is parsed,
   clamped, persisted and tested, but no separator ever writes it and nothing consumes it
   (`EditorWorkspace.tsx:207-217` renders `timeline` with no height). Dead setting.
7. **`layout.panels.preview` is never read** (`EditorWorkspace.tsx:166-167` only reads
   `browser` and `inspector`; `preview` is always rendered).
8. **No responsive behaviour whatsoever.** No media queries, no container queries, no
   breakpoint logic, no touch/pointer adaptation. The only adaptation is the manual
   Layout switcher and `flex-wrap: wrap` on the toolbar. On a 1280×800 laptop the
   3-column bottom strip plus a 320 px-tall timeline forces page scroll — the timeline
   scrolls out of view while editing.

---

## 3. Panel inventory — what actually exists

| Panel | File | Lines | Real? | Notes |
| --- | --- | --- | --- | --- |
| Browser (media bin) | `BrowserPanel.tsx` | 556 | **Yes** | Import, probe, dedupe, thumbnails, place-at-playhead, relink, reprobe, waveform decode, delete, voiceover record. `BrowserRow` is memoized. Real. |
| Preview | `PreviewPanel.tsx` | 759 | **Yes** | Layered compositor, video/img/canvas-fx paths, text overlays, caption burn-in, transitions, audio engine play/pause, meters, loudness, seek slider. Real and parity-tested with export. |
| Inspector | `InspectorPanel.tsx` | 1334 | **Yes, but monolithic** | Timing, volume, speed, fades, track reassign, split/delete/ripple, roll/slip/slide/ripple-trim, Text, Transform, Time, Effects, Audio, Transitions, Canvas. All real store calls. |
| Timeline | `TimelinePanel.tsx` | 1271 | **Yes, strongest panel** | Ruler (virtualized), lanes, clip cards (memoized), move/trim/fade drag with preview-vs-commit, marquee select, waveforms, keyframe diamonds, envelope dots, transitions, markers, captions, virtualization. |
| Captions | `CaptionsPanel.tsx` | 371 | **Yes** | Cue CRUD, SRT/VTT import/export, style editor, live preview of active cue. |
| Scopes | `ScopesPanel.tsx` | 208 | **Yes** | Waveform/histogram/vectorscope off the export painter. Analyze-on-paused-seek. |
| Scripting | `ScriptPanel.tsx` | 68 | **Yes** | Sandboxed snippet runner with examples and output. |
| MP4 export | `ExportMp4Panel.tsx` | 473 | **Yes** | Settings, validation, queue with progress/cancel/download. Real WebCodecs/MediaRecorder backends. |
| Command palette | `CommandPalette.tsx` | 153 | **Yes** | Accessible combobox, ↑↓/Enter/Esc, grouped commands. |
| Preferences | `PreferencesDialog.tsx` | 162 | **Yes (one dead control)** | Theme selector is inert — see §12.3. |
| Context menus | `EditorContextMenus.tsx` | 192 | **Partial** | Clip + asset menus real. `LaneContextMenu` **exists but is never mounted** (grep: only exported; no import anywhere) — dead component. |
| Save status | `SaveStatus.tsx` | 62 | **Yes** | 5 states + retry/backup. |
| Error boundary / FriendlyError / EmptyState | `ErrorBoundary.tsx`, `FriendlyError.tsx` | 85 + 52 | **Yes** | Per-panel recovery + retry/copy. |
| Keyboard help | inline in `editor.tsx:909-937` | — | **Yes** | 8-group grid, inline, dismissible. |

### 3.1 Panels that are stubs

- **None of the shipped panels is a stub.** This is the single most important finding of
  the audit: the editor is not a mockup. Every visible control that looks like a control
  is backed by a real store action.
- The **desktop** app is where stubs live (see §15).
- The one stub-shaped surface is `ScriptPanel`: it is real, but it is presented as a peer
  "panel" in the bottom strip rather than as a scripting surface, so it reads as demo
  content.

---

## 4. Control inventory — real vs fake/static

### 4.1 Real controls (verified store/engine calls)

Playback: play/pause, ±1 frame, seek slider, stop-at-end, frame-step with Shift=1 s.
Editing: split at playhead, delete, ripple delete, roll, slip, slide, ripple trim
(start/end), copy, cut, paste, duplicate, select all, clear selection, marquee select,
shift-click toggle, drag-move with snap, edge-trim with snap, audio fade drag.
Track ops: add overlay/audio lane, rename (double-click), reorder ↑/↓, delete,
mute, solo, lock, hide/show, sidechain ducking (enable, source select, depth dB).
Clip props: name, start, duration, volume, speed, fades, transform (x/y, scale, scaleX/Y,
rotation, anchor, opacity, crop L/T/R/B, flip H/V, blend), time map (reverse, freeze +
offset, speed ramps, source remap), text (content, font, size, weight, align, color,
stroke, shadow, background, position, max width, lower-third preset), keyframes
(per-prop add/move/value/easing/bezier + curve sparkline), effects (12 types with
amount/mix/params, curves, 3-band wheels, LUT presets + `.cube` import, masks),
audio FX (gain envelope, 3-band EQ, compressor, pitch, gate, normalize).
Media: import, place at playhead, relink, reprobe, waveform decode, remove, voiceover.
Captions: add at playhead, edit text/timing, delete, import/export SRT+VTT, full style.
Export: project JSON, EDL, render-plan JSON, MP4 (settings + validate + queue + cancel +
download), WebM animatic (self-labelled "debug fallback").
Workspace: layout switch, panel resize, palette, preferences, shortcuts help.

### 4.2 Fake / static / dead controls — the actual defects

| # | Control | Location | Why it is fake or dead |
| --- | --- | --- | --- |
| F1 | **Theme selector** (System / Light / Dark) | `PreferencesDialog.tsx:45-56` | Writes `document.documentElement.dataset.theme` (`usePreferences.ts:38`), but **no CSS rule anywhere matches `[data-theme]`** (grep over `src` returns exactly 1 hit — the assignment comment). The only dark token block is `.dark { … }` in `styles.css:86`, and **nothing ever adds the `dark` class**. Selecting "Dark" changes nothing on screen. Dead control + missing feature. |
| F2 | **`LaneContextMenu`** | `EditorContextMenus.tsx:120-160` | Fully implemented, exported, **never imported/mounted** (grep over `src/components` finds no usage). Right-clicking empty lane space yields no menu even though the code to do it exists. |
| F3 | **`confirmDelete` preference** | `PreferencesDialog.tsx:114-121` | Persisted in `preferences.ts` and asserted by `ux-pass.test.ts:66`-adjacent tests, but **never read** by any delete path (`editorStore.deleteSelection` / `rippleDelete` are called directly). Toggle implies a confirmation that never happens. |
| F4 | **`PanelSizes.timelinePx`** | `workspace.ts:68-99`, `EditorWorkspace.tsx` | Parsed, clamped, persisted, unit-tested — never applied. No timeline height separator exists despite `apps/desktop/moon.yml` and MISSION26 claiming "Timeline height is resizable via its own horizontal separator". |
| F5 | **`layout.panels.preview`** | `workspace.ts:13`, `EditorWorkspace.tsx:166-167` | Declared in all three layout definitions, never read. All layouts render the preview. |
| F6 | **Unused UI primitive library** | `components/ui/` (57 files) | Only **3** primitives are actually consumed by product code: `tooltip` (via `Hint.tsx`), `context-menu` (via `EditorContextMenus.tsx`), and `TooltipProvider` (`__root.tsx`). The other ~54 (button, input, select, tabs, sidebar, dialog, slider, scroll-area, toggle-group, resizable, sheet, kbd, badge, alert-dialog, combobox, chart, carousel, calendar, table, accordion, …) are **dead code from the product's perspective**. Critically, the primitives the redesign needs most — `button`, `input`, `select`, `slider`, `tabs`, `resizable`, `scroll-area`, `dialog`, `dropdown-menu`, `separator`, `kbd`, `badge`, `tooltip` — are present, token-driven, and dark-mode-aware, but **the editor bypasses all of them in favour of raw `<button>` + inline `style`**. |
| F7 | **`Icon` usage** | everywhere | `lucide-react` and `@hugeicons/react` are installed dependencies, yet **no product component imports an icon**. Every icon is an emoji or Unicode glyph typed inline: `↩ ↪ ⌘ ⚙ ⌨ ✏ ▶ ⏸ ⏮ ⏭ ⋈ ◆ ⌱ ⏱ 🕘 ⛓ ↻ ∿ ⏹ 🎙 ✂ 🗑 🌊 ⬆ ⬇ ✕ ✅ ⚠ ⛔ ↖`. Rendering, sizing, baseline alignment and colour are therefore inconsistent per-font and per-OS. |
| F8 | **Hardcoded light surfaces in overlays** | `CommandPalette.tsx:64` (`background:"#fff"`), `PreferencesDialog.tsx:34` (`#fff`), `ErrorBoundary.tsx:59-60` (`#fef2f2`), `FriendlyError.tsx:21` (`#fef2f2`) | Modal surfaces are pinned white regardless of theme, so even after F1 is fixed the dialogs would remain light. |
| F9 | **Hardcoded light surfaces across panels** | `TimelinePanel.tsx:867` (`#fafafa` lane, `#f3f4f6` locked), `TimelinePanel.tsx:1225` (`#f3f4f6` ruler), `TimelinePanel.tsx:980` (`#eef2ff` markers), `TimelinePanel.tsx:1051` (`#fffbeb` captions), `KeyframeEditor.tsx:259` (`#f5f5f5` SVG bg), `ScopesPanel.tsx:130-205` (black scopes), `InspectorPanel.tsx` (`#eee` separators), `editor.tsx:912` (`#ddd`) | Panel colours are inline hex, not tokens. A theme pass cannot be done by editing CSS alone — it requires touching ~15 files. |
| F10 | **Marketing font on headings** | `styles.css:9` (`--font-heading: 'Playfair Display'`), `__root.tsx:53` (Google Fonts link), `styles.css:130-132` (`h1..h6 { font-heading }`) | A high-contrast serif is applied to every heading, including `<h2>Preview</h2>`, `<h2>Timeline</h2>`, `<h2>Inspector</h2>`. In an NLE these are dense UI labels, not titles. Playfair is also a blocking third-party font request on a tool that is otherwise offline-first. |
| F11 | **`window.prompt` for rename** | `editor.tsx:806` | Project rename uses the OS prompt dialog inside the app shell — visually detached from the product and unrepeatable. |
| F12 | **Notices as the only feedback channel** | `editor.tsx:107-115` | `flash()` shows a single polite live-region string for 2.5 s. There is no toast stack, no persistent status bar, no progress affordance for long operations beyond the button's own label. |

---

## 5. Core capabilities that have **no UI at all**

Verified by grepping `apps/web/src/components` for each engine export. These are
implemented, unit-tested, and consumed by the compositor/export pipeline — but a user
**cannot reach them at all**:

| Capability | Engine surface | UI status |
| --- | --- | --- |
| **Adjustment layers** (colour grading scoped to a layer/range) | `adjustment.ts`, `addAdjustmentClip`, `setAdjustment`, `mergeAdjustmentEffects`, `collectPlanAdjustments` | **No UI.** Store actions exist; nothing calls them from a component. |
| **Multicam / angle switching** | `multicam.ts`, `addMulticamAngle`, `switchMulticamAngle`, `setMulticam`, `removeMulticamAngle`; `PreviewPanel.tsx:251` comments that preview resolves the active angle | **No UI.** Preview honours multicam data that no UI can author. |
| **Compound clips** (nested sequences) | `compound.ts`, `expandCompound`, `packCompound` | **No UI.** |
| **Motion tracking paths** | `tracking.ts`, `addMotionTrack`, `addTrackSample`, `removeMotionTrack`, `bakeTracking` | **No UI.** |
| **Project templates** | `templates.ts` (31 KB), `BUILTIN_TEMPLATES`, `instantiateTemplate`, `createTemplate`, `import/exportTemplateJSON`, `generateTemplateThumbnail`, `validateTemplate` | **No UI.** A whole template system is unreachable. |
| **Proxy media workflow** | `proxy.ts`, `attachProxy`, `detachProxy`, `setProxyStatus`, `setProxyUse`, `resolvePlaybackAsset` | **No UI.** |
| **Marker rename** | `renameMarker` exported from `project.ts` | **No UI.** Markers can be added, seeked and deleted but never renamed (Timeline `MarkerLane` has no rename affordance). |
| **Render worker / prerender / render cache** | `render.worker.ts`, `prerender.ts`, `render-cache.ts`, `render-job.ts` | **No UI surface** (export-internal by design) — acceptable, but the **render queue is not surfaced as a global job view**; it only exists inside `ExportMp4Panel`. |
| **Ripple-all / sync-lock editing** | `resolveDropTicksFull`, `snapToFrame`, `clampPlayhead` exported | Partially used internally; no toggleable ripple mode in the UI. |
| **NLE-standard timecode entry** | `formatTimecode` exists and is displayed | Read-only. No SMPTE-style timecode *input* anywhere. |

**Implication:** the gap is not "missing features" — it is **missing surfaces**. The engine
is substantially ahead of the interface.

---

## 6. Reusable UI components (inventory)

### 6.1 Product-level, genuinely reusable today

| Component | Reuse value |
| --- | --- |
| `TimelinePanel` clip card, lane, ruler, marquee, playhead, waveform strip, keyframe strip, envelope strip | Highest-value asset in the repo. Virtualized, memoized, drag-complete. Should be decomposed, not rewritten. |
| `PreviewPanel` layer compositor | Real preview parity with export. Keep the compositor; replace the chrome. |
| `BrowserRow` memo pattern + `probeFile`/`probeStrategyFor` | Import/probe/relink pipeline is production-grade. |
| `EditorContextMenus` `Trigger` (Base UI `render` prop) | Correct solution for wrapper-free context menus on absolutely-positioned clips. Reuse the technique. |
| `CommandPalette` (accessible combobox) | Solid a11y; needs token restyle + real menu parity. |
| `PanelBoundary` / `FriendlyError` / `EmptyState` / `LiveNotice` / `SkipLink` | Correct resilience + a11y primitives. Token-restyle only. |
| `useEditor.ts` slice hooks | The right state architecture; see §9. |
| shadcn/`components/ui` primitives (esp. `button`, `input`, `select`, `slider`, `tabs`, `resizable`, `scroll-area`, `dialog`, `dropdown-menu`, `menubar`, `separator`, `kbd`, `badge`, `tooltip`, `context-menu`, `sonner`) | Token-driven, dark-aware, already installed. Currently ~94% unused. This is the material the redesign should be built from. |
| `lucide-react`, `@hugeicons/react` | Installed, unused. Icon system for free. |
| `KeyframeEditor` curve sparkline, `EffectEditor` curves/wheels/LUT/mask sub-editors | Real math, placeholder presentation (numeric inputs where a graph belongs). |
| Desktop `components/` (GPUI `Button`, `Badge`, `Label`, theme struct) | Small but clean; see §15. |

### 6.2 Not reusable as-is

`InspectorPanel` (1334 L monolith), `EditorWorkspace` (layout logic worth keeping, DOM not),
`routes/editor.tsx` header block, `ScopesPanel` paint functions (fine, chrome is not),
all inline-styled surfaces in §4.2 F9.

---

## 7. State management and render behaviour

### 7.1 Model (this part is genuinely good)

`lib/editor/store.ts` is a framework-free vanilla store with **four independently
subscribed slices** (`store.ts:161-201`):

| Slice | Contents | Frequency |
| --- | --- | --- |
| `doc` | `project`, `selectedClipIds` | On journaled commit |
| `transport` | `playhead`, `playing` | 60 Hz during playback |
| `bin` | `assets` | Import/remove only |
| `view` | `pxPerSecond`, `snap` | Low |

React binds via `useSyncExternalStore` in `useEditor.ts` (`useDocState`,
`useTransportState`, `useBinState`, `useViewState`). Structural sharing keeps untouched
clip refs stable; `ClipCard` has a hand-written comparator (`TimelinePanel.tsx:653-662`);
`TimelinePanel` virtualizes clips and ruler marks via a rAF-throttled
`ResizeObserver`/scroll viewport (`TimelinePanel.tsx:1099-1146`). The 60 Hz playhead is
confined to a single 2 px `LanePlayhead` per lane (`TimelinePanel.tsx:42-59`).

**This is a professional-grade decision and must be preserved.** Any redesign that
replaces the store with a React-idiom (context, `useState` mirror, zustand/redux) would
regress playback performance.

### 7.2 Problems

1. **No UI-state slice.** Everything transient — `notice`, `paletteOpen`, `prefsOpen`,
   `showHelp`, `showMp4Export`, `layoutId`, `sizes`, `loadState`, `saveStatus`,
   `exportingWebm`, `draws` — is `useState` **inside `routes/editor.tsx`**, passed down as
   props. A target IA needs: active workspace tab, per-panel collapsed/expanded,
   inspector tab, timeline tool mode, snap/magnet state, scroll-follow-playhead, and
   dialog routing. These need a real store slice (proposed `ui` slice, §19).
2. **Feedback via `flash()` prop-drilling.** `onNotice` is threaded through 12 components.
   Should be a store/pubsub notifier (e.g. a toast queue) so any component can raise a
   notice without prop chains.
3. **Missing `ui` slice means no testable UI state.** Workspace persistence is tested via
   pure helpers only; nothing tests that layout changes survive a reload through the UI.
4. **`useEditorState()` (legacy full-state hook)** still exists and re-renders on every
   slice change — a footgun for new code.

---

## 8. Timeline interaction architecture

**Interaction inventory (all real):**

- Drag body → move (`startDrag`/`commitDrag`, `TimelinePanel.tsx:780-804`), with
  preview-vs-commit journaling (`moveClipRaw` on move, `moveClip` on release).
- Drag 10 px edge handles → trim start/end, same preview/commit split.
- Drag yellow corner triangles on audio clips → fade in/out length.
- Click lane → seek; click ruler → seek; drag empty lane → marquee/box select (4 px
  threshold, `TimelinePanel.tsx:822-852`).
- Click clip → select + seek; Shift+click → toggle; Enter/Shift+Enter via keyboard.
- Locked lane rejects drag with a notice.
- Formation drag: grabbing an already-selected clip preserves multi-selection.
- Virtualization: `visibleLayoutRange` for clips, `rulerMarks` filter for the ruler,
  `WaveformStrip` LOD (8–96 bars by pixel width), `KeyframeStrip` LOD (cap 96 diamonds +
  "+n" overflow), `EnvelopeStrip` click-to-seek.
- Per-lane `LanePlayhead` isolates 60 Hz updates.

**Gaps vs a professional NLE**

| Missing | Impact |
| --- | --- |
| **No vertical scroll per lane**; lanes are a flat list, all lanes always mounted | Long projects cannot be navigated; no track-height control. |
| **No track-height resizing / collapsed tracks** | Audio-heavy timelines are unusable. |
| **No drag-to-reorder tracks** (only ↑/↓ buttons) | Slow for the most common structural operation. |
| **No cross-lane drag between tracks** (only Inspector `<select>`) | A core NLE gesture is missing. |
| **No vertical scroll-and-drop for clips across lanes; no ripple-drag** | — |
| **No zoom-to-fit / zoom-to-selection / scroll-to-playhead** | Only `×1.25 / ÷1.25` and a raw `px/s` readout. |
| **No horizontal scrollbar that tracks the playhead**; playhead can scroll out of view | — |
| **No in/out points, no selection range on the ruler** | — |
| **No timeline minimap / overview strip** | — |
| **Ruler labels are `Ns` only** — `ticksToSeconds(t).toFixed(0)` (`TimelinePanel.tsx:1243`); `formatTimecode` exists and is used in the header but **not on the ruler** | Non-professional timebase reading. |
| **No frame/timecode display in the timeline header gutter** | — |
| **No cursor timecode tooltip while scrubbing** | — |
| **Track headers are 150 px, fixed, and dump every control inline** (name, kind text, M/S/🔒/👁, ↑/↓/✕, ducking checkbox + source `<select>` + dB input) | Visually noisy; the ducking control alone is ~10 rows of chrome per audio lane. |
| **No track-type icons**; kind is rendered as raw lowercase text (`{track.kind}`) | — |
| **No clip thumbnails / waveform on video clips / image thumbnails on clips** | — |
| **No per-clip label styling** beyond `clip.name` in 11 px white | — |
| **No snapping indicator** (no visual feedback that a snap occurred) | — |
| **No drag feedback for snapping to markers/captions/edits** (targets exist: `collectSnapTargets`, `SNAP_THRESHOLD_PX`) | — |
| **No keyboard timeline navigation** beyond global shortcuts; no arrow-key clip-to-clip selection, no `I`/`O` in/out, no `,`/`.` trim shortcuts, no clip nudging | — |
| **`LanePlayhead` is 2 px red with no handle/head**, and the ruler playhead is a separate instance | — |
| **No track grouping, no compound/nested sequence visual** | — |

---

## 9. Preview architecture

**Architecture (sound):**

- Frame composition comes from the **pure** `composeFrame(project, playhead, assets)`
  (`PreviewPanel.tsx:218-221`) — the same function the export painter and scopes use, so
  preview/export parity is structural, not aspirational.
- Two render paths per layer: fast DOM (`<img>`/`<video>` + CSS filter) and slow
  pixel path (hidden source + `<canvas>` + `runFxPipeline`) chosen by `layer.effects.length`
  (`PreviewPanel.tsx:382-383`).
- Video sync policy: exact seek when paused, free-run with hard resync past
  `VIDEO_RESYNC_THRESHOLD_SEC` when playing, **flipbook** mode for time-mapped clips
  (`hasActiveTimeMap`) because `playbackRate` cannot express freeze/reverse/ramp.
- rAF driver with clock strategy: audio clock when the engine is audible, math clock
  otherwise (`selectClockSource`).
- Asset lookup memoized via `assetIndexFor` (O(1) per layer).
- Audio engine singleton with mix application, master meter, K-weighted loudness.
- Missing-media and "empty at playhead" states render honestly.

**Gaps**

| Missing | Impact |
| --- | --- |
| **No zoom / pan / fit controls in the preview** | `stageSize` is measured but never user-controlled. No zoom-to-100%, no fit, no 1:1 pixel view. |
| **No safe-area / title-safe overlays, no grid, no rule-of-thirds guides** | Standard NLE framing aids absent. |
| **No transform handles in the preview** — `layerTransformCss` produces CSS, but nothing is draggable/handles exist | The single most expected direct-manipulation interaction is missing. |
| **No crop handles in the preview** (crop is numeric-only in the Inspector) | — |
| **No on-canvas selection outline** (`pointerEvents:"none"` on the stage; selection is timeline-only) | You cannot see what is selected in the canvas. |
| **No proxy/quality indicator, no resolution badge** | — |
| **No full-screen / cinema mode; no A/B compare; no split-screen** | — |
| **No deinterlace/interlace handling, no HDR/sdr indicator** | — |
| **Transport is a text row** (`▶ Play`, `⏸ Pause`, `⏮ −1f`, `+1f ⏭`, range input) | No loop, no shuttle/jog, no playback-rate control, no volume control, no in/out, no "go to start/end" buttons in the web UI (they exist only in the desktop app's keymap). |
| **No audio meters per track** (master only) | — |
| **Stage is `overflow:hidden` with `aspectRatio`** and no letterbox styling distinction | Fine, but there is no padding/centering treatment, so the preview floats in a white panel. |

---

## 10. Inspector / property architecture

**Architecture:** one 1334-line `InspectorPanel` that resolves a "primary selection"
(last id in `selectedClipIds`) and renders, inline and un-tabbed, in this order:

1. Name, Start, Duration, Volume, Speed, Fade in, Fade out
2. Track reassignment `<select>`
3. Split / Delete / Ripple delete
4. `<details>` "Advanced edits" → Roll, Slip, Slide, Ripple end, Ripple cut head
5. `TextSection` (content, font, size, weight, align, color, stroke, shadow, background, pos, maxWidth, lower-third)
6. `KeyframeEditor` (all animatable props, curve preview, easing, bezier)
7. `TransformSection` (9 base + 4 crop + flips + blend)
8. `TimeSection` (reverse, freeze + offset, speed ramps, source remap)
9. `EffectEditor` (12 effect types, curves, wheels, LUT, masks)
10. `AudioSection` (envelope, EQ, compressor, pitch, gate, normalize) — audio clips only
11. `TransitionSection` (project-wide, also shown from `CanvasSettings`)

When nothing is selected, `CanvasSettings` shows a "select a clip" paragraph, an add-text
box and background controls — i.e. **the project-level properties live inside the
selection-level inspector**.

**Gaps**

| Missing | Impact |
| --- | --- |
| **No tabbed structure** (Video / Audio / Text / Effects / Transitions / Project) | ~1300 lines of vertical scroll in one column; users cannot find controls. |
| **No section collapse state** beyond two `<details>` | — |
| **No numeric scrub/drag interaction** — `NumberField` is a bare `<input type=number>` committing on blur (`InspectorPanel.tsx:30-66`) | The classic NLE "drag the label to change the value" is missing. |
| **No expression/unit suffixes, no multi-select editing of mixed values** | — |
| **No reset-per-section affordance** except Transform/Time/Audio/Caption | Inconsistent. |
| **No keyframe-add affordance next to each property row** (only in `KeyframeEditor`) | The `◆` marker is shown but not clickable in place. |
| **No grouping/ungrouping, no nesting** | — |
| **No adjustment-layer UI** (see §5) | — |
| **No multicam angle selector** (see §5) | — |
| **No proxy status UI** (see §5) | — |
| **Project properties mixed into the clip inspector** | Wrong information architecture. |
| **No filtering/search within the inspector** | — |
| **Selection is documented as "editing the most recent"** — no true multi-clip property editing | — |

---

## 11. Existing styling system and design tokens

**What exists (and is good):**

- Tailwind v4 (`@import 'tailwindcss'`) + `tw-animate-css` + `shadcn/tailwind.css`.
- Full OKLCH token set in `:root` and a complete `.dark` override
  (`styles.css:51-118`): background, foreground, card, popover, primary, secondary,
  muted, accent, destructive, border, input, ring, chart-1..5, sidebar-*, radius scale.
- `@theme inline` maps every token to Tailwind utilities (`styles.css:8-49`).
- Inter Variable via `@fontsource-variable/inter` (self-hosted).
- Focus-visible ring (2 px `#2563eb`), skip link, visually-hidden live region,
  `prefers-reduced-motion` + `[data-motion="reduced"]` handling
  (`styles.css:138-196`).

**Why the result still looks like a bootstrap app**

1. **The token system is bypassed by the entire editor.** Every panel uses
   `style={{ … }}` with literal hex. Tailwind utilities and `components/ui` are used
   only in three places. The tokens are effectively unused surface area.
2. **The `.dark` block is unreachable** (see F1) — the product ships light-only despite
   declaring a full dark palette.
3. **`--font-heading: Playfair Display`** is applied to every `h1..h6` (F10).
4. **No spacing/density scale is used.** Panels use `padding: 12`, `gap: 8/12` ad hoc;
   control height is whatever the browser gives a `<button>`; there is no 24/28/32 px
   control height token, no icon-button size token, no row-height token.
5. **No elevation system, no surface layering** — panels are `border: 1px solid #ddd`
   boxes on a white page; there is no "app chrome / panel / popover / overlay" hierarchy.
6. **Colour is semantic-free** — track kinds are `#7c3aed` (video) / `#16a34a` (audio),
   markers `#4f46e5`, captions `#f59e0b`, transitions `#0ea5e9`, playhead `#ef4444`,
   selection `#2563eb`. These are ad-hoc hex, not tokens, and audio/video/overlay are not
   given a designed palette.
7. **`@theme` has no editor-specific tokens** (no `--vicut-panel`, `--vicut-lane`,
   `--vicut-playhead`, `--vicut-timecode`, `--vicut-clip-*`).

---

## 12. Icons and visual assets

- **Installed:** `lucide-react@^1.14.0`, `@hugeicons/react@^1.1.6` + `@hugeicons/core-free-icons@^4.1.2`, `@radix-ui/react-icons`.
- **Used in product code:** **zero**. Icons are inline emoji/Unicode (see F7).
- **Brand assets exist:** `brand/marks/` contains `vicut-icon.svg`, `vicut-logo-dark.svg`,
  `vicut-logo-light.svg`, `vicut-symbol.svg`, plus pre-rebrand `icon.svg`,
  `logo-dark.svg`, `logo-light.svg`, `symbol-dark.svg`, `symbol-light.svg`. Favicon
  (`public/favicon.svg`, `favicon.ico`), `logo192.png`, `logo512.png`,
  `apple-touch-icon.png`, and `manifest.json` (`"short_name": "VICUT"`) are in place.
- **In-product branding:** essentially absent. `favicon.svg` appears only on the home
  page (`index.tsx:23`). The editor shows the project name as an `<h1>` — no logo, no
  wordmark, no product identity in the app chrome.
- Desktop `theme.rs` defines a full GPUI token struct (`colors`, `radius`) but the
  panels use only a subset (`background`, `card`, `border`, `muted`, `primary`,
  `ring`, `destructive`, `sidebar*`, `muted_foreground`, `card_foreground`).

---

## 13. Summary diagnosis — why it looks like a bootstrap app

Ordered by visual impact:

1. **It is a document page, not an application.** `max-width: 1280`, centered `main`,
   no viewport ownership, no internal scroll regions, page-level scrolling (§2.3.1, §2.3.8).
2. **Zero design-system adoption in the product surface.** ~50 inline-hex styles per
   panel; the installed token system and ~54 unused primitives are bypassed (§11.1, F6, F9).
3. **Emoji as the iconography.** `↩ ↪ ⌘ ⚙ ⌨ ✏ ▶ ⏸ ⋈ ◆ ⛓ ↻ ∿ 🎙 ✂ 🗑 🌊` render
   differently per OS/font, break baseline alignment, and cannot be sized or coloured
   coherently (F7).
4. **Light-only, with a dead Dark control.** The preference exists and does nothing (F1, §11.2).
5. **No information architecture.** No menu bar, no tabs, no docking, no panel headers
   with collapse affordances, no toolbar grouping. Fourteen equal-weight text buttons in
   one wrapping row is the entire "chrome" (§2.3.3, §2.3.4).
6. **Playfair Display on UI headings.** Reads as a marketing template, not a tool (F10).
7. **Typography and density are default-browser.** Default `<button>`/`<input>`/`<select>`
   sizing, `fontSize: 11/12/13` ad hoc, no tabular-nums timecode, no monospace numerics.
8. **Empty panels read as "unfinished".** Empty browser/inspector/timeline show a dashed
   box or a sentence; there is no first-run guidance, no drop target, no illustration,
   no onboarding (F: `EmptyState` used in only 2 of 12 panels).
9. **Responsiveness is nonexistent**, so on a laptop the timeline — the most important
   surface — scrolls out of view (§2.3.8).
10. **Feedback is a 2.5 s text blip**, so long operations feel unaccounted for (F12).

---

## 14. Cross-cutting inventory: menus, dialogs, shortcuts, states

### 14.1 Menus

| Kind | Status |
| --- | --- |
| Application menu bar (File/Edit/Clip/Sequence/View/Window) | **Absent (web).** Present on desktop (`main.rs:62-107`, 4 menus). |
| Context menu on clip | Real (`ClipContextMenu`). |
| Context menu on bin asset | Real (`AssetContextMenu`). |
| Context menu on empty lane | **Implemented but never mounted** (F2). |
| Dropdown/menu primitives | Installed (`dropdown-menu`, `menubar`), unused. |

### 14.2 Dialogs

| Dialog | Status |
| --- | --- |
| Command palette | Real, white-pinned, no menu-bar parity. |
| Preferences | Real, white-pinned, theme control inert. |
| Shortcut help | Inline `<section>`, not a modal. |
| MP4 export | Inline block that expands above the workspace (should be a modal/drawer). |
| Rename project | `window.prompt` (F11). |
| New project | No dialog — instant `newProject("Untitled project")`. |
| Project settings (resolution/fps/background) | Buried in `CanvasSettings` inside the Inspector's no-selection branch. |
| Confirm delete | **Absent** — preference exists but is unwired (F3). |
| Destructive-action guard on "Discard and start fresh" | None. |
| Generic dialog primitive | Installed (`dialog`, `alert-dialog`, `sheet`), unused. |

### 14.3 Keyboard shortcuts

Defined data-first in `lib/editor/commands.ts` (33 commands, 8 groups) and matched by
`lib/editor/shortcuts.ts`; one `window` keydown listener in `editor.tsx:558-619` with
correct editable-target and Esc-priority handling. Desktop has its own keymap
(`main.rs:109-129`).

**Gaps**

- **No keymap discoverability in-product** beyond the `?` help grid: no `Kbd` chips in
  menus/toolbar (the `kbd` primitive exists, unused).
- **Missing NLE-standard bindings**: `I`/`O` in-out, `,`/`.` trim head/tail, `Shift+I/O`
  clip in/out, `A` append, `B` overwrite, `Ctrl+D` duplicate *(exists)*, `Ctrl+Shift+D`
  deselect, `Shift+↑/↓` reorder track, `Alt+drag` duplicate, `Ctrl+wheel` zoom,
  `Space` in inputs, `Enter`/`Return` rename-in-place, `F9`/`F10` safe areas,
  `Shift+3/4` markers, `\` split, `M`/`S`/`H` per-track toggles, `Ctrl+K` palette *(exists)*.
- **No shortcut customization** and no conflict detection.
- **`prefs.confirmDelete` and layout keys `1/2/3`** fire from a global listener, so typing
  "1" in a text field with a modifier-free target is guarded — but pressing `1` while a
  panel input is focused is silently ignored with no feedback.

### 14.4 Loading / empty / error states

| State | Implementation | Quality |
| --- | --- | --- |
| Project loading | `loadState === 'loading'` → `<p role="status">Loading project…</p>` | Bare text, no skeleton, unstyled `<main>` |
| Project missing | Full-screen explanation + "Create a new project" + Home | Good copy, unstyled shell |
| Project corrupt | Explanation + "Restore last good version" + "Discard and start fresh" | Good UX, unstyled shell |
| No project | `EmptyState` + "New project" | Bare |
| Autosave status | 5-state pill + retry + backup | Good |
| Panel crash | Per-panel boundary, retry + copy | Good |
| User errors | `FriendlyError` (title + hint + retry/backup) | Good, light-pinned |
| Empty bin | `EmptyState` | Basic |
| Empty timeline | **No empty state** — renders an empty ruler + header (`timelinePx` dead, no guidance despite `empty.timelineTitle` existing in `i18n.ts:49` and being **unused**) | Missing |
| Empty inspector | "Select a clip on the timeline to edit it." | Basic |
| Import busy | Button label flips to "Storing…" | No progress |
| Export busy | Queue with phase/done/total + cancel | Good |
| Waveform decoding | Button flips to "…" | Basic |
| Skeletons | `skeleton.tsx` exists, **unused** | — |
| Toasts | `sonner.tsx` exists (with `next-themes` wiring), **unused** | — |

---

## 15. Desktop UI audit (`apps/desktop`)

The desktop app is a **genuine prototype, and the honest one**. Findings:

**Real:** 4-panel shell (`shell.rs`), 33 ms transport ticker, shared `Entity<EditorState>`
with `cx.notify()` propagation, native menus + keymap + actions, native open/save/import/export
dialogs, `.vicut` project open/save with sidecar round-trip, media import with container
registry, undo/redo journal, timeline state (playhead/zoom/snap/multi-select), render-plan
+ EDL generation, missing-asset reporting.

**Stubs / gaps:**

| Item | Location | Note |
| --- | --- | --- |
| **Preview is a layer *list*, not a canvas** | `panels/preview.rs:48-91` | Renders one row per layer with badges; then states "Pixel decode is not wired yet — layers list what will render." Honest, but it is not a preview. |
| **No media decode/FFmpeg** | `crates/media/` contains only `setup/ffmpeg.json` + `setup.ts` — **there is no `crates/media/Cargo.toml`**, yet `crates/media-intelligence/Cargo.toml` declares `vicut-media = { path = "../media" }` and is itself **not a workspace member** (`Cargo.toml` members = desktop, core, cli, plugin). Dangling dependency, never compiled. | Structural debt. |
| **Timeline is read-mostly** | `panels/timeline.rs` | Click-to-select and click-to-seek only. **No clip drag, no trim, no marquee, no virtualization, no per-track flags (they live in the Inspector), no waveforms, no markers lane, no transitions, no captions lane, no ruler↔lane scroll sync.** `playhead_frac` is computed then discarded (`timeline.rs:144 let _ = playhead_frac;`). Ruler marks are rendered as fixed-width divs with no playhead marker. Track colour is a **hash of the clip id** (`clip_color`, `timeline.rs:25-35`) — arbitrary hue per clip. |
| **Inspector is a summary, not a property editor** | `panels/inspector.rs` | Shows project name/resolution/fps, selection name, marker list, per-lane mute/lock/visibility buttons, caption/transition counts. **No numeric editing of anything.** |
| **Browser is minimal** | `panels/browser.rs` | Import + Place + Remove. No thumbnails, no relink, no probe display, no waveform, no grouping. |
| **No top bar** | `shell.rs:50-78` | Panels + a one-line status footer. No menus rendered in-window (native menus exist), no project name in chrome. |
| **Panels are fixed-ratio, non-resizable** | `shell.rs:57-66` (`h_2_3` / `h_1_3`, `w_1_4`, `w_1_2`) | No splitters, no persistence. |
| **Transport is a thin button row + progress bar** | `panels/preview.rs:93-172` | No loop, rate, volume, in/out. |
| **A dead variable proves incompleteness** | `timeline.rs:144` | `let _ = playhead_frac;` |

**Desktop conclusion:** the desktop shell should be treated as a **second renderer of the
same document model**, and its UI should be brought to feature parity with the web UI via
a shared design-token + interaction-spec layer, not by re-implementing the web components.

---

## 16. Target VICUT editor information architecture

### 16.1 Design principles

1. **The application owns the viewport.** `100dvh`, `overflow: hidden`, internal scroll
   regions only. No page scroll at any breakpoint.
2. **Dark, dense, coherent, VICUT.** One dark theme (with `prefers-color-scheme` and the
   existing Preferences control wired for real). 12–13 px UI text, tabular numerals for
   timecode, 24/28/32 px control heights, 4/8 px spacing grid.
3. **Tokens only.** No inline hex in product components. All colour, spacing, radius,
   elevation, and z-index come from a documented token layer.
4. **Icon-first, label-optional.** Real SVG icons (lucide) at 14/16 px; text labels for
   primary actions only. Emoji never.
5. **Keyboard-first.** Every action reachable by shortcut, discoverable via `Kbd` chips in
   menus and the toolbar, listed in one shortcut reference sheet.
6. **State honesty.** Loading/empty/error/offline/busy states designed per surface.
7. **Engine parity.** No UI may claim a capability the engine lacks; no engine capability
   should stay unreachable (§5) without an explicit decision.
8. **No store rewrite.** Extend `store.ts` with a `ui` slice; keep the four existing
   slices and the `useSyncExternalStore` bindings intact.

### 16.2 Target layout (desktop-first, responsive)

```
┌──────────────────────────────────────────────────────────────────────────────────┐
│ A. APPLICATION MENUBAR (40px, resizable→36)                                      │
│    VICUT▾  File  Edit  Clip  Sequence  View  Window        ⟨layout⟩ ⟨⌘K⟩ ⟨?⟩    │
├───────────────┬──────────────────────────────────────────────┬───────────────────┤
│               │                                              │                   │
│ C. MEDIA /    │        E. PREVIEW MONITOR                    │   F. INSPECTOR    │
│    PROJECT    │  ┌────────────────────────────────────────┐  │                   │
│    RAIL       │  │  canvas (aspect-locked, letterboxed)   │  │  [Video][Audio]   │
│    (240–420px │  │  guides · selection outline · handles  │  │  [Text]           │
│     resizable)│  └────────────────────────────────────────┘  │  [Effects]        │
│               │  overlay: timecode · zoom · safe-area       │  [Transitions]    │
│  ┌ Media ───┐ │                                              │  [Project]        │
│  │ grid/    │ │  G. TRANSPORT BAR (40px)                    │                   │
│  │ list     │ │  ⏮ ◀◀ ▶ ▶▶ ⏭ ⟲  ├──────●────────┤  🔊 1.0  │  (280–420px      │
│  │ thumbs   │ │  TC 00:00:04:12 / 00:01:12:00   rate 1.0×   │   resizable)      │
│  └──────────┘ │                                              │                   │
│  ┼ Templates ┤                                              │                   │
│  ┼ Audio Mix ┤                                              │                   │
├───────────────┴──────────────────────────────────────────────┴───────────────────┤
│ B. TOOLBAR / ACTION BAR (48px)                                                  │
│   ⏮ ▶ ⏭ │ ✂ ⧉ ⇄ │ ↩ ↪ │ 🔒 🧲 │ magnet ⌁ │ zoom− ▭▭▭ zoom+ │ fit │ ⌫ │ markers │
├──────────────────────────────────────────────────────────────────────────────────┤
│ H. TIMELINE DOCK (resizable height, 180–720, persisted)                        │
│ ┌────────────┬───────────────────────────────────────────────────────────────┐  │
│ │ timecode   │ ruler  00:00   00:05   00:10   00:15   (HH:MM:SS:FF)        │  │
│ │ gutter     ├───────────────────────────────────────────────────────────────┤  │
│ │ V3 ● S 🔒 👁│ ▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓  │  │
│ │ V2 ● S 🔒 👁│ ░░ transition ⋈ ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░  │  │
│ │ V1 ● S 🔒 👁│ ▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓  │  │
│ │ A1 ● S 🔒   │ ∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿ waveform + envelope ∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿  │  │
│ ├────────────┼───────────────────────────────────────────────────────────────┤  │
│ │ Markers    │ ◆ Intro      ◆ Payoff                                       │  │
│ │ Captions   │ ▁▂▃▅▇▅▃▂▁ ▁▂▃▅▇▅▃▂▁                                         │  │
│ └────────────┴───────────────────────────────────────────────────────────────┘  │
│   [scrollbar with playhead indicator]  snap ⌁  zoom ▭▭▭  fit  tracks +  density  │
├──────────────────────────────────────────────────────────────────────────────────┤
│ I. STATUS BAR (26px): project · 1920×1080 · 30fps · ⎘ saved 2s ago · ⚠ 2 missing │
│    audio engine status · render queue (n) · selection info · zoom %            │
└──────────────────────────────────────────────────────────────────────────────────┘
```

**Responsive behaviour (new)**

| Width | Behaviour |
| --- | --- |
| ≥1600px (desktop) | Full layout as above; media rail and inspector docked. |
| 1280–1599px | Rail 240px min, inspector 280px min; status bar keeps essentials. |
| 1024–1279px | Inspector collapses to an icon rail that expands on hover/selection; rail keeps grid view. |
| 768–1023px (tablet landscape) | Rail becomes an overlay drawer; timeline dock keeps 40% height; toolbar condenses to icon groups with `⋯` overflow. |
| <768px (tablet portrait / phone) | Preview + timeline only as primary surfaces; rail and inspector become full-screen sheets; toolbar becomes a bottom action bar; **an explicit "desktop-class editing not available on this viewport" notice replaces fake controls** rather than shipping broken gestures. |

Panel collapse state, rail width, inspector width, timeline height, active tab, and layout
preset all persist through the existing `workspace.ts` storage keys (extended, not replaced).

---

## 17. Target component tree

```
routes/editor.tsx                        ← thin: load/recovery/autosave + <EditorShell/>
└── components/editor/shell/EditorShell.tsx          ← NEW owns the app frame + ui slice
    ├── MenuBar.tsx                                  ← NEW (shadcn menubar + dropdown-menu)
    │   ├── FileMenu        New/Open/Save/Save As/Import JSON/Export JSON/EDL/Plan/MP4
    │   ├── EditMenu        Undo/Redo/Cut/Copy/Paste/Duplicate/Delete/Ripple Delete/Select All
    │   ├── ClipMenu        Split/Ripple Trim/Add Marker/Detach Audio/Group/Ripple
    │   ├── SequenceMenu    Add Track×3/Ripple Mode/Snap/Frame Rate/Resolution
    │   ├── ViewMenu        Layouts/Zoom/Guides/Waveforms/Scopes/Theme/Fullscreen
    │   └── WindowMenu      Panel visibility/Tabs/Timeline height/Reset layout
    ├── Toolbar.tsx                                   ← NEW (icon groups + Kbd chips)
    │   ├── TransportGroup  JumpStart PrevEdit Play NextEdit JumpEnd
    │   ├── EditGroup       Split TrimStart TrimEnd RippleDelete Duplicate Delete
    │   ├── HistoryGroup    Undo Redo
    │   ├── ToolGroup       Select Razor Blade Slip
    │   ├── SnapGroup       SnapToggle RippleMode MarkerAdd
    │   ├── ZoomGroup       ZoomOut ZoomSlider ZoomIn Fit Selection Fit All
    │   └── OverflowMenu    (narrow viewports)
    ├── RailPanel.tsx                                  ← NEW (tabs + resizable + collapsible)
    │   ├── RailTabs         Media · Templates · AudioMix · Brand
    │   ├── MediaGrid.tsx    ← REWRITTEN from BrowserPanel (grid/list, thumbs, drop target)
    │   │   ├── AssetCard.tsx        thumb · name · duration · badges · relink state
    │   │   ├── AssetContextMenu.tsx ← from EditorContextMenus.AssetContextMenu
    │   │   └── RailEmptyState.tsx
    │   ├── TemplatesPanel.tsx       ← NEW (surfaces templates.ts — §5)
    │   ├── AudioMixerPanel.tsx      ← NEW (per-track fader/meter/solo/mute/duck)
    │   └── BrandPanel.tsx           ← NEW (brand/marks assets)
    ├── PreviewDock.tsx                               ← NEW chrome, keeps PreviewPanel logic
    │   ├── PreviewPanel.tsx     ← SURGICAL: split into Canvas + Overlay + Transport
    │   │   ├── PreviewCanvas.tsx     ← extracted, gains guides/selection/handles/zoom
    │   │   ├── PreviewOverlay.tsx    ← timecode, zoom %, safe-area, proxy/quality badge
    │   │   └── MissingMediaCard.tsx  ← extracted from PreviewPanel
    │   └── TransportBar.tsx         ← NEW (play/pause, shuttle, loop, rate, volume,
    │                                  in/out, TC readout, meters, loudness)
    ├── InspectorPanel.tsx                            ← REWRITTEN as tabbed shell
    │   ├── InspectorTabs        Video · Audio · Text · Effects · Transitions · Project
    │   ├── InspectorSection.tsx  collapsible header + reset + keyframe affordance
    │   ├── NumberField.tsx       ← drag-scrub + type + reset (from InspectorPanel)
    │   ├── TimecodeField.tsx     ← NEW (HH:MM:SS:FF input/output)
    │   ├── VideoSection.tsx      timing, transform, crop, blend, speed
    │   ├── AudioSection.tsx      volume, fades, envelope, EQ, comp, pitch, gate, normalize
    │   ├── TextSection.tsx       ← keep, restructure
    │   ├── KeyframeEditor.tsx    ← keep, add in-place keyframe buttons + curve editor
    │   ├── EffectEditor.tsx      ← keep math, restyle (graphical curves/wheels/LUT/mask)
    │   ├── TransitionSection.tsx ← keep, move out of no-selection branch
    │   ├── AudioMixerSection.tsx ← NEW (mixer per lane)
    │   ├── AdjustmentSection.tsx ← NEW (surfaces adjustment.ts — §5)
    │   ├── MulticamSection.tsx   ← NEW (surfaces multicam.ts — §5)
    │   ├── MotionTrackSection.tsx← NEW (surfaces tracking.ts — §5)
    │   └── ProjectSection.tsx    ← NEW (name, resolution, fps, background, duration)
    ├── TimelineDock.tsx                             ← NEW chrome, keeps TimelinePanel logic
    │   ├── TimelineToolbar.tsx    ← NEW (tools, snap, ripple, zoom, fit, track add/height)
    │   ├── TimelinePanel.tsx      ← SURGICAL decomposition:
    │   │   ├── TimeRuler.tsx       ← HH:MM:SS:FF labels, cached playhead, in/out
    │   │   ├── TimecodeGutter.tsx  ← NEW (frame TC + duration column)
    │   │   ├── TrackHeader.tsx     ← icon buttons M/S/🔒/👁 + height + color + reorder drag
    │   │   ├── TrackLane.tsx       ← cross-lane drag, vertical scroll, drop target
    │   │   ├── ClipCard.tsx        ← keep memoized; add thumbs, label styles, fade handles
    │   │   ├── WaveformStrip.tsx   ← keep
    │   │   ├── KeyframeStrip.tsx   ← keep
    │   │   ├── EnvelopeStrip.tsx   ← keep
    │   │   ├── TransitionMarker.tsx← NEW (draggable, resizable)
    │   │   ├── MarkerLane.tsx      ← NEW (rename via dbl-click, drag)
    │   │   ├── CaptionLane.tsx     ← keep, add waveform-ish density
    │   │   ├── LanePlayhead.tsx    ← keep (transport isolation is load-bearing)
    │   │   ├── PlayheadHead.tsx    ← NEW (draggable handle in ruler)
    │   │   ├── SnapIndicator.tsx   ← NEW (visual snap feedback)
    │   │   └── TimelineScrollbar.tsx ← NEW (playhead-tracking scrollbar + overview)
    │   └── LaneContextMenu.tsx     ← MOUNT the existing dead component (F2)
    ├── StatusBar.tsx                                 ← NEW (persistent state, replaces flash())
    ├── Toaster.tsx                                   ← NEW (sonner + store notifier)
    ├── DialogRouter.tsx                              ← NEW (one mount point for dialogs)
    │   ├── CommandPalette.tsx       ← restyle (dark, tokens)
    │   ├── PreferencesDialog.tsx    ← restyle + REAL theme (F1)
    │   ├── ExportDialog.tsx         ← NEW (absorbs ExportMp4Panel as a modal)
    │   ├── TemplateDialog.tsx       ← NEW
    │   ├── ShortcutSheet.tsx        ← NEW (replaces the inline grid)
    │   └── ConfirmDialog.tsx        ← NEW (wires prefs.confirmDelete — F3)
    └── PanelBoundary.tsx / FriendlyError.tsx / EmptyState.tsx   ← restyle (token + dark)

NEW infrastructure (non-visual, small):
  lib/editor/ui-state.ts    ← pure ui-slice reducers (testable in Node, matches commands.ts pattern)
  lib/editor/toast.ts       ← notice queue reducer (replaces flash())
  lib/editor/keymap.ts      ← extended command map (adds I/O, trim, append, zoom-fit, …)
  lib/editor/theme.ts       ← token resolution + data-theme → .dark application (fixes F1)
```

**Desktop parity tree (no new architecture)**

```
apps/desktop/src/shell.rs            ← apply web IA: menu bar host + 4-way resizable dock
apps/desktop/src/theme.rs            ← expose the NLE token set to both shells
apps/desktop/src/panels/browser.rs   ← thumbnails + relink (web parity)
apps/desktop/src/panels/preview.rs   ← real canvas surface once media decode lands
apps/desktop/src/panels/inspector.rs ← property editing (web parity, numeric fields)
apps/desktop/src/panels/timeline.rs  ← drag/trim/marquee/vertical scroll/track flags
apps/desktop/src/panels/mod.rs       ← register new panels
```
Design tokens, interaction spec, and the shortcut map must be **shared documents**, not
duplicated implementations, so web and desktop stay coherent.

---

## 18. Target state / data flow

```
                 ┌──────────────────────── ui slice (NEW) ─────────────────────────┐
                 │ activeRailTab · railWidth · inspectorWidth · inspectorTab        │
                 │ timelineHeight · railCollapsed · inspectorCollapsed               │
                 │ toolMode (select|razor|slip) · snap · rippleMode · guides         │
                 │ fullscreen · dialogRoute · toast queue                           │
                 └───────────────▲───────────────▲──────────────▲───────────────────┘
                                 │               │              │
  keymap.ts ─────────────────────┘               │              └─── toasts.ts ──► Toaster
  (pure map, tested)                             │                     ▲
                                                 │                     │
  ┌──────────── existing slices (UNCHANGED) ────┴─────────────────────┴──────────┐
  │ doc        project + selectedClipIds        ← useDocState()                    │
  │ transport  playhead + playing (60 Hz)       ← useTransportState()              │
  │ bin        assets                           ← useBinState()                    │
  │ view       pxPerSecond + snap               ← useViewState()                   │
  └───────────────────────────────────────────────────────────────────────────────┘
                 │
     ┌───────────┴────────────┐
     ▼                        ▼
  panels (render)      engine singletons
                       audioEngine · mp4ExportQueue · peaks · thumbs · renderCache
```

**Rules**

1. `ui` slice follows the existing pattern exactly: pure reducer in
   `lib/editor/ui-state.ts` + `subscribeUi/getUiSnapshot` on the store + `useUiState()`
   hook. Node-testable, no DOM.
2. Layout/size persistence extends `workspace.ts` keys; `timelinePx` becomes live (F4).
3. Every panel keeps its narrow slice subscription. `LanePlayhead` stays the only
   60 Hz subscriber in the lanes. No component may call `useEditorState()`.
4. Toasts replace `onNotice` prop drilling: `pushToast({ tone, message })`; long jobs
   push progress toasts with an update handle. `flash()` becomes a 1-line wrapper during
   migration so panels can be converted incrementally.
5. No new state library, no context providers for editor data.

---

## 19. Missing components (consolidated checklist)

**Chrome / shell:** MenuBar, Toolbar, StatusBar, Toaster, DialogRouter, PanelHeader
(collapse/resize), PanelResizeHandle (vertical + horizontal), SplitDock, TabStrip,
KbdChip, ShortcutSheet, ConfirmDialog, ProjectSettingsDialog, ExportDialog,
NewProjectDialog, OpenProjectDialog (replacing `listProjectIds()` markup).

**Timeline:** TimeRuler (HH:MM:SS:FF), TimecodeGutter, PlayheadHead, TrackHeaderIconButtons,
TrackHeightControl, TrackColorToken, CrossLaneDragLayer, VerticalLaneScroll,
TransitionMarker (draggable/resizable), MarkerLane (rename/drag), SnapIndicator,
ZoomFitControls, ScrollbarWithPlayhead, TrackOverview/Minimap, ClipThumbnail,
RippleTrimHandles, InOutRange, ToolModeIndicator.

**Preview:** PreviewCanvas (guides/safe-area), SelectionOutline, TransformHandles,
CropHandles, ZoomPanController, FullscreenMonitor, ProxyBadge, TransportBar,
LoopToggle, RateControl, VolumeControl, InOutControls, PerTrackMeters.

**Inspector:** InspectorTabs, InspectorSection, NumberField (drag-scrub), TimecodeField,
KeyframeButton (in-place), ColorStop editor, CurveEditor (graphical), WheelsEditor
(graphical), MaskPathEditor, AudioMixerSection, AdjustmentSection, MulticamSection,
MotionTrackSection, ProjectSection, TemplatePicker.

**Media rail:** MediaGrid/MediaList toggle, AssetCard, AssetBadges, RelinkDialog,
DropZone (drag-and-drop import), SortMenu, FilterMenu, SearchInput, MultiSelectBatchActions,
TemplatesPanel, AudioMixerPanel, BrandPanel.

**Feedback:** SkeletonPanel, EmptyTimeline, EmptyPreview, BusyOverlay, ProgressBar (export),
ErrorState variants, OfflineBanner, FirstRunGuide.

**Desktop:** resizable dock, track-flag column, draggable clips, property editor,
thumbnail bin, real preview surface (blocked on media decode).

---

## 20. Dependency order

```
D0  tokens + theme correctness        (F1, F8, F9, F10)  ← blocks ALL visual work
     styles.css token layer · theme.ts applies .dark · delete Playfair · drop inline hex in shell
        │
D1  icons + primitives adoption       (F6, F7)
     Icon wrapper over lucide · IconButton · replace emoji · adopt button/input/select/
     slider/tabs/resizable/scroll-area/separator/kbd/badge/tooltip/sonner
        │
D2  ui slice + toasts                 (F12, F4, F5)
     ui-state.ts · store.subscribeUi · useUiState · toast reducer · flash() wrapper
        │
D3  app frame                         (§2.3.1, §2.3.8)
     EditorShell · 100dvh grid · MenuBar · Toolbar · StatusBar · Toaster · DialogRouter
        │
        ├── D4a  preview dock   (PreviewCanvas + TransportBar)          ← no dependency on D4b/c
        ├── D4b  rail panels    (MediaGrid → Templates → AudioMixer → Brand)
        └── D4c  inspector tabs (NumberField/TimecodeField → sections → new-capability sections)
        │
D5  timeline dock                     (Timeline decomposition; F4 timelinePx live)
     TimeRuler · TrackHeader · TrackLane · ClipCard · lanes · scrollbar
        │
D6  timeline interaction upgrades     (cross-lane drag, vertical scroll, zoom-fit,
                                       snap indicator, transition handles, marker rename)
        │
D7  dialogs + states                   (ExportDialog · ShortcutSheet · ConfirmDialog ·
                                        skeletons/empty/busy/offline)
        │
D8  capability surfaces                (templates, adjustment, multicam, motion,
                                       proxy, mixer, compound) — §5
        │
D9  responsive + keyboard parity       (breakpoints, keymap completion, Kbd chips)
        │
D10 desktop IA parity + shared design tokens / interaction spec
```

Critical path: **D0 → D1 → D2 → D3 → D5**. D4a/b/c parallelise after D3.

---

## 21. UI implementation phases

| Phase | Scope | Exit criteria |
| --- | --- | --- |
| **P0 — Foundations** | D0 + D1: token layer, working dark theme, VICUT type scale, icon system, primitive adoption in the editor header only. | `[data-theme=dark]` renders dark **including dialogs**; zero emoji in header; no inline hex in files touched; contrast ≥ 4.5:1 for text, ≥ 3:1 for controls. |
| **P1 — Shell** | D2 + D3: ui slice, toasts, `EditorShell`, MenuBar, Toolbar, StatusBar, DialogRouter; route slimmed to orchestration. | Viewport-owned app (no page scroll at 1280×800 and 1920×1080); every action reachable from a menu **and** a shortcut **and** (where applicable) a toolbar button; all existing tests still green; `flash()` fully retired. |
| **P2 — Preview** | D4a: preview chrome, guides, safe areas, zoom/fit, transport bar, loop/rate/volume/in-out, meters. | Frame parity with export preserved; 60 fps playback unchanged; preview selectable and transformable at parity with export. |
| **P3 — Media rail** | D4b: MediaGrid, thumbs, drag-and-drop import, search/sort/filter, relink dialog, bulk actions, Templates + AudioMixer + Brand tabs. | Templates reachable; per-track mixer functional; zero `window.prompt` in the editor. |
| **P4 — Inspector** | D4c: tabs, sections, drag-scrub numbers, timecode field, in-place keyframes, graphical curves/wheels/LUT/mask, Project section. | Any property reachable in ≤2 clicks; multi-select shows shared values; every section resettable. |
| **P5 — Timeline** | D5 + D6: decomposition, HH:MM:SS:FF ruler, timecode gutter, cross-lane drag, vertical scroll, track heights, zoom-fit, snap indicator, transition handles, marker rename, playhead-tracking scrollbar. | 100-clip project scrolls and drags at parity with current perf benchmarks (`scripts/bench-scale.mjs` unchanged); virtualization preserved; `LanePlayhead` still the only 60 Hz lane subscriber. |
| **P6 — States & dialogs** | D7: skeletons, empty states (incl. empty timeline), busy/queued progress, offline banner, ExportDialog, ShortcutSheet, ConfirmDialog (wires `confirmDelete`), first-run guide. | Every async surface has loading + empty + error + busy; no dead preference remains. |
| **P7 — Capability surfaces** | D8: adjustment, multicam, motion tracking, proxy, compound, mixer integration. | Every §5 engine capability is either reachable in the UI or explicitly documented as headless. |
| **P8 — Responsive + a11y** | D9: breakpoints, drawer/rail behaviour, narrow-viewport honesty notice, keymap completion, `Kbd` chips, focus management. | Keyboard-only path through a full edit; 768/1024/1280/1600 verified; WCAG AA contrast; reduced-motion honoured. |
| **P9 — Desktop parity** | D10: shared tokens + interaction spec; desktop shell IA; timeline drag; property inspector; thumbnails. | Desktop consumes the same spec; no duplicated palette/keymap definitions. |

Each phase is independently shippable and must keep the web test suite (479 tests), the
nine `verify-*.mjs` scripts, and `tsc --noEmit` green.

---

## 22. Risks

| # | Risk | Severity | Mitigation |
| --- | --- | --- | --- |
| R1 | **Performance regression** from adopting un-memoised shadcn primitives inside lanes/inspector | High | Timeline lane/clip internals must keep hand-written comparators and the stable-ref drag pattern; primitives adopted in chrome first, never inside `TrackLane` hot paths; re-run `scripts/bench-scale.mjs` per phase |
| R2 | **Losing transport isolation** while splitting `TimelinePanel` | High | Add a regression test asserting `LanePlayhead` is the only 60 Hz subscriber; keep `useTransportState()` out of lanes, headers, and ruler except the isolated line |
| R3 | **Duplicating keymap logic** (web `commands.ts` vs desktop `actions.rs`) | Medium | Single written interaction spec; generate/verify both; add a check that command ids match |
| R4 | **Scope explosion** — §5 alone is 7 capability surfaces | High | Phases P7/P8/P9 are explicitly deferrable; P0–P6 deliver a professional NLE without them |
| R5 | **Fake-feeling controls** if the redesign adds UI for engine features that are half-built (compound, tracking, proxy, media decode on desktop) | High | Every new control must be wired to a real action in the same change; a control without a real action is forbidden, not deferred |
| R6 | **Losing the honest empty/error states** that currently differentiate VICUT | Medium | `FriendlyError` / `PanelBoundary` semantics are non-negotiable; restyle only |
| R7 | **Dark-theme contrast failures** on timeline lane content (clip labels over arbitrary clip colours) | Medium | Define clip label contrast rules per track-kind token pair; test 4.5:1 for both video and audio clip fills |
| R8 | **`docs/` gitignore trap** for the audit itself and future design docs | Low | Fixed in this mission (`.gitignore` negation) |
| R9 | **Playwright/browser e2e is absent** — no automated UI regression net | Medium | P0 adds a minimal smoke test for the app frame; P8 adds keyboard-path coverage |
| R10 | **Desktop divergence** — two UIs drift apart | Medium | P9 makes the token/keymap/interaction spec shared and adds a parity check |
| R11 | **Existing verify scripts assert on current file contents** (e.g. `verify-desktop26.mjs` greps `Cargo.toml`/`workflow`/`moon.yml`) | Low | Those scripts do not assert on web UI files, but any new script must avoid pinning copy strings that the redesign will legitimately change |
| R12 | **Removing `window.prompt` breaks no tests but changes UX**; `verify-*.mjs` may grep for it | Low | Check `verify-ux-pass.mjs` before removing (it targets phase-0/1 semantics, not prompts) |

---

## 23. Exact files to modify / create

### 23.1 Modify — P0 Foundations

| File | Change |
| --- | --- |
| `apps/web/src/styles.css` | Add editor token layer (`--vicut-*`), fix `.dark` activation, remove Playfair + font link, add density/spacing/elevation/z-index scales |
| `apps/web/src/routes/__root.tsx` | Apply theme class on boot, remove Playfair `<link>`, add `class` on `<html>` |
| `apps/web/src/lib/editor/preferences.ts` | (no behaviour change) — confirm `theme` round-trip |
| `apps/web/src/components/editor/usePreferences.ts` | Toggle `.dark` from `prefs.theme` (fixes F1) |
| `apps/web/src/lib/editor/ux-pass.test.ts` (tests) | Add assertions that `dark` resolves to `.dark` |

### 23.2 Create — shared design layer

```
apps/web/src/components/design/Icon.tsx
apps/web/src/components/design/IconButton.tsx
apps/web/src/components/design/Kbd.tsx
apps/web/src/components/design/PanelHeader.tsx
apps/web/src/components/design/Splitter.tsx
apps/web/src/components/design/Field.tsx              (label + control + reset + keyframe slot)
apps/web/src/components/design/DragNumber.tsx         (drag-scrub numeric)
apps/web/src/components/design/TimecodeField.tsx
apps/web/src/components/design/Tabs.tsx               (thin wrapper over ui/tabs)
apps/web/src/lib/editor/ui-state.ts                   (pure ui reducers)
apps/web/src/lib/editor/toast.ts                      (notice queue reducer)
apps/web/src/lib/editor/theme.ts                      (token resolution)
apps/web/src/lib/editor/keymap.ts                     (extended command map)
```

### 23.3 Create — shell (P1)

```
apps/web/src/components/editor/shell/EditorShell.tsx
apps/web/src/components/editor/shell/MenuBar.tsx
apps/web/src/components/editor/shell/menus/{File,Edit,Clip,Sequence,View,Window}Menu.tsx
apps/web/src/components/editor/shell/Toolbar.tsx
apps/web/src/components/editor/shell/StatusBar.tsx
apps/web/src/components/editor/shell/Toaster.tsx
apps/web/src/components/editor/shell/DialogRouter.tsx
apps/web/src/components/editor/shell/Splitters.tsx
```

### 23.4 Create — preview (P2)

```
apps/web/src/components/editor/preview/PreviewDock.tsx
apps/web/src/components/editor/preview/PreviewCanvas.tsx
apps/web/src/components/editor/preview/PreviewOverlay.tsx
apps/web/src/components/editor/preview/TransportBar.tsx
apps/web/src/components/editor/preview/Guides.tsx
apps/web/src/components/editor/preview/TransformHandles.tsx
apps/web/src/components/editor/preview/CropHandles.tsx
apps/web/src/components/editor/preview/FullscreenMonitor.tsx
apps/web/src/components/editor/preview/MissingMediaCard.tsx
```

### 23.5 Create — rail (P3)

```
apps/web/src/components/editor/rail/RailPanel.tsx
apps/web/src/components/editor/rail/MediaGrid.tsx
apps/web/src/components/editor/rail/AssetCard.tsx
apps/web/src/components/editor/rail/AssetBadges.tsx
apps/web/src/components/editor/rail/RelinkDialog.tsx
apps/web/src/components/editor/rail/DropZone.tsx
apps/web/src/components/editor/rail/TemplatesPanel.tsx
apps/web/src/components/editor/rail/AudioMixerPanel.tsx
apps/web/src/components/editor/rail/BrandPanel.tsx
```

### 23.6 Create — inspector (P4)

```
apps/web/src/components/editor/inspector/InspectorShell.tsx
apps/web/src/components/editor/inspector/InspectorSection.tsx
apps/web/src/components/editor/inspector/NumberField.tsx
apps/web/src/components/editor/inspector/VideoSection.tsx
apps/web/src/components/editor/inspector/AudioSection.tsx
apps/web/src/components/editor/inspector/TextSection.tsx
apps/web/src/components/editor/inspector/TimeSection.tsx
apps/web/src/components/editor/inspector/TransformSection.tsx
apps/web/src/components/editor/inspector/EffectSection.tsx
apps/web/src/components/editor/inspector/TransitionSection.tsx
apps/web/src/components/editor/inspector/CurveEditor.tsx
apps/web/src/components/editor/inspector/WheelsEditor.tsx
apps/web/src/components/editor/inspector/LutEditor.tsx
apps/web/src/components/editor/inspector/MaskEditor.tsx
apps/web/src/components/editor/inspector/AudioMixerSection.tsx
apps/web/src/components/editor/inspector/AdjustmentSection.tsx
apps/web/src/components/editor/inspector/MulticamSection.tsx
apps/web/src/components/editor/inspector/MotionTrackSection.tsx
apps/web/src/components/editor/inspector/ProjectSection.tsx
```

### 23.7 Create — timeline (P5/P6)

```
apps/web/src/components/editor/timeline/TimelineDock.tsx
apps/web/src/components/editor/timeline/TimelineToolbar.tsx
apps/web/src/components/editor/timeline/TimeRuler.tsx
apps/web/src/components/editor/timeline/TimecodeGutter.tsx
apps/web/src/components/editor/timeline/PlayheadHead.tsx
apps/web/src/components/editor/timeline/TrackHeader.tsx
apps/web/src/components/editor/timeline/TrackLane.tsx
apps/web/src/components/editor/timeline/ClipCard.tsx
apps/web/src/components/editor/timeline/TransitionMarker.tsx
apps/web/src/components/editor/timeline/MarkerLane.tsx
apps/web/src/components/editor/timeline/CaptionLane.tsx
apps/web/src/components/editor/timeline/LanePlayhead.tsx
apps/web/src/components/editor/timeline/SnapIndicator.tsx
apps/web/src/components/editor/timeline/TimelineScrollbar.tsx
apps/web/src/components/editor/timeline/WaveformStrip.tsx
apps/web/src/components/editor/timeline/KeyframeStrip.tsx
apps/web/src/components/editor/timeline/EnvelopeStrip.tsx
apps/web/src/components/editor/timeline/LaneContextMenu.tsx
```

### 23.8 Create — dialogs & states (P6)

```
apps/web/src/components/editor/dialogs/{ExportDialog,TemplateDialog,ShortcutSheet,
  ConfirmDialog,ProjectSettingsDialog,NewProjectDialog,OpenProjectDialog}.tsx
apps/web/src/components/editor/states/{SkeletonPanel,EmptyState,BusyOverlay,
  OfflineBanner,FirstRunGuide}.tsx
```

### 23.9 Modify — existing

| File | Change |
| --- | --- |
| `apps/web/src/routes/editor.tsx` | Strip header/shortcut/workspace markup → orchestration + `<EditorShell/>`; `flash()` → toast wrapper; keep load/recovery/autosave/keymap |
| `apps/web/src/routes/index.tsx` | Project manager: cards with thumbnails, metadata, search/sort, rename/duplicate/delete, import, empty state |
| `apps/web/src/components/editor/EditorWorkspace.tsx` | Replace with `EditorShell`; wire `timelinePx`, `layout.panels.preview`; remove `LayoutSwitcher` (moves to View menu) |
| `apps/web/src/components/editor/PreviewPanel.tsx` | Split into preview/* ; keep compositor + audio logic intact |
| `apps/web/src/components/editor/TimelinePanel.tsx` | Split into timeline/*; HH:MM:SS:FF ruler; cross-lane drag; vertical scroll |
| `apps/web/src/components/editor/InspectorPanel.tsx` | Split into inspector/*; tabs; drag-scrub fields |
| `apps/web/src/components/editor/BrowserPanel.tsx` | Split into rail/*; grid view; drop target; bulk actions |
| `apps/web/src/components/editor/EffectEditor.tsx` | Split into inspector/* editors; graphical curves/wheels/mask |
| `apps/web/src/components/editor/KeyframeEditor.tsx` | Keep math; move to inspector/*; add in-place keyframe buttons |
| `apps/web/src/components/editor/CaptionsPanel.tsx` | Move into inspector Transcript tab + keep timeline caption lane |
| `apps/web/src/components/editor/ScopesPanel.tsx` | Move into rail Audio/Video tabs; restyle |
| `apps/web/src/components/editor/ScriptPanel.tsx` | Move into a developer drawer; restyle |
| `apps/web/src/components/editor/ExportMp4Panel.tsx` | Move into `ExportDialog`; keep queue logic + `createBinPaintResolver` export |
| `apps/web/src/components/editor/CommandPalette.tsx` | Token restyle; add menu/shortcut parity |
| `apps/web/src/components/editor/PreferencesDialog.tsx` | Token restyle; real theme |
| `apps/web/src/components/editor/EditorContextMenus.tsx` | Mount `LaneContextMenu`; add rail/marker/transition menus |
| `apps/web/src/components/editor/{SaveStatus,ErrorBoundary,FriendlyError,LiveRegion,Hint}.tsx` | Token restyle; wire into StatusBar |
| `apps/web/src/lib/editor/workspace.ts` | Extend persisted keys (rail width, inspector width, timeline height, collapsed, tabs) |
| `apps/web/src/lib/editor/store.ts` | Add `ui` slice + `subscribeUi`/`getUiSnapshot` (no behaviour change to existing slices) |
| `apps/web/src/lib/editor/index.ts` | Export new pure modules |
| `apps/desktop/src/{shell,theme,actions}.rs`, `src/panels/*.rs` | P9 parity per shared spec |
| `docs/UI-UX-AUDIT.md` | This document |

### 23.10 Do not touch (architecture is sound)

`lib/editor/store.ts` existing slices, `history.ts`, `compositor.ts`, `renderer.ts`,
`export-painter.ts`, `export*.ts`, `audioengine.ts`, `audiodsp.ts`, `fx-pipeline.ts`,
`keyframes.ts`, `timemap.ts`, `transitions.ts`, `persistence.ts`, `assets.ts`,
`project.ts` doc model, `types.ts` schema, `crates/**`, `apps/api/**`, plugin platform.

---

## 24. Verification plan (per phase)

| Check | Command | Requirement |
| --- | --- | --- |
| Zero-dep editor invariants | `node scripts/verify-phase0.mjs` … `verify-phase3.mjs`, `verify-desktop26.mjs` | unchanged, green |
| Web unit tests | `node node_modules/vitest/vitest.mjs run` (in `apps/web`) | ≥479 passing, no skips |
| Types | `node node_modules/typescript/bin/tsc --noEmit` (web, api) | clean |
| Build | `node node_modules/vite/bin/vite.js build` (in `apps/web`) | succeeds |
| Desktop | `cargo check -p vicut-core`; `cargo test -p vicut-core` | clean/green (desktop `cargo test` needs MSVC `link.exe`, CI covers) |
| Performance | `node scripts/bench-scale.mjs` | no regression vs pre-redesign baseline |
| New invariants | `scripts/verify-ui.mjs` (NEW, zero-dep) | asserts: no emoji glyphs in editor components; no inline hex in `components/editor/**`; `[data-theme]` CSS exists; every `EditorCommandId` has a menu entry; every exported engine capability has a UI surface or a documented exemption |
| A11y | manual + `@testing-library/react` smoke | roles/labels preserved; focus-visible ring; reduced motion |

---

## 25. Deliberate non-goals for the redesign

- No changes to the document schema, store slices, engine math, export pipeline, or
  plugin architecture.
- No copying of another editor's code, assets, icons, or proprietary design; the IA is
  inspired by the general NLE workflow (menu bar → media rail → monitor → inspector →
  timeline dock), which is a functional pattern, not an asset.
- No fake progress, no placeholder panels, no "coming soon" buttons.
- No new runtime dependency unless it is already installed (lucide/hugeicons/shadcn
  cover the entire surface).

---

## 26. Answers to the 15 audit questions (index)

1. **Entry flow** — §1. Two routes; `/editor?id=`; load matrix IDB → local → missing/corrupt; autosave both layers.
2. **Page/layout hierarchy** — §2. Rendered DOM tree; `max-width:1280` centered page, 2-row flex workspace + 3-column bottom strip.
3. **Panels that exist** — §3. Twelve, all real.
4. **Panels that are stubs** — §3.1/§15. None in web; desktop preview/timeline/inspector are prototypes.
5. **Real controls** — §4.1.
6. **Fake/static/dead controls** — §4.2 (F1–F12).
7. **Core capabilities with no UI** — §5 (adjustment, multicam, compound, motion tracking, templates, proxy, marker rename, ripple mode, timecode input).
8. **Reusable components** — §6.
9. **State management & render behaviour** — §7. Four-slice vanilla store + `useSyncExternalStore`; UI state missing entirely.
10. **Timeline interaction architecture** — §8.
11. **Preview architecture** — §9.
12. **Inspector/property architecture** — §10.
13. **Styling system & tokens** — §11. Tokens exist and are bypassed; dark unreachable.
14. **Icons/components** — §12. Two icon libraries installed, zero used.
15. **Why it looks like a bootstrap app** — §13, ordered by visual impact.

---

## 27. Verdict

VICUT's editor is **functionally deep and visually unfinished** — the inverse of the usual
bootstrap problem. The engine (compositor, audio engine, effects pipeline, keyframes,
time mapping, export parity, scoped state slices, memoized+virtualized timeline) is
substantially more professional than the interface wrapped around it. The gap is a
**surface layer**, not an architecture:

- One dead control blocks the dark theme (`data-theme` vs `.dark`).
- ~54 installed, token-driven primitives are unused while the product uses inline hex.
- Two icon libraries are installed and unused; icons are emoji.
- 14 equal-weight text buttons stand in for a menu bar and toolbar.
- Seven engine capabilities (templates, adjustment layers, multicam, compound, motion
   tracking, proxy, and marker rename) have no surface at all.

Because the state architecture, the compositor, and the timeline hot path are all sound,
the redesign can proceed **additively**: a token layer, an icon system, a `ui` slice, an
app shell, then panel-by-panel chrome replacement — with the existing 479 tests and nine
verify scripts as the safety net at every step. **The critical path is P0 (tokens +
theme) → P1 (shell) → P5 (timeline)**; everything else can ship independently.