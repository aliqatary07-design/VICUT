# VICUT to CapCut UI/UX Parity Plan

Date: 2026-12-16
Status: Proposed (no implementation yet)
Scope: `apps/desktop` (GPUI 0.2.2), `crates/text` strings, `apps/desktop/src/theme.rs` design tokens.

---

## 0. Goal and how "the same as CapCut" is defined

The goal is to make VICUT's desktop editor feel like CapCut desktop in
layout, hierarchy, interaction flow, and visual language, while keeping
VICUT's engine truth (no fake controls), its Indigo brand accent, its
accessibility, and its settings-first architecture.

Parity is defined at four levels:

1. **Screen architecture** - the same primary regions in the same places:
   top action bar, left asset library with an icon rail, center preview
   with transport, contextual right inspector, full-width timeline dock,
   and a project launcher.
2. **Interaction flow** - media-first editing, drag from library to
   timeline, auto-created tracks, selection-driven inspector, hover-reveal
   controls, magnet snapping, and a prominent Export call to action.
3. **Visual language** - neutral dark surfaces, rounded cards, one
   consistent outline icon set, one accent color for primary actions,
   compact typography, and no emoji as iconography.
4. **Feedback and polish** - hover, selection and snap indicators, empty /
   loading / error states for every surface, toasts for transient results,
   and visible progress for long operations.

Explicitly **not** part of parity: CapCut's account system, cloud sync,
template marketplace, mobile gestures, paid feature gating, and any feature
VICUT's engine cannot honestly back (auto speech-to-text captions, for
example, unless the media engine gains it).

---

## 1. CapCut benchmark

### 1.1 Screen map (CapCut desktop)

```
Launcher
  |- Sidebar: Home, Templates, Effects, (account/settings)
  |- Create project card with aspect-ratio choices (16:9, 9:16, 1:1, 4:5...)
  |- Drafts grid: thumbnail, name, modified date, hover actions (rename,
  |  duplicate, delete)
  |- Import project / open file

Editor
  |- Top bar: back, project name, canvas ratio chip, undo/redo, Export (CTA)
  |- Left: icon rail + asset panel (Media, Audio, Text, Stickers, Effects,
  |  Transitions, Captions, Filters, Adjustments, Templates)
  |- Center: preview monitor + transport (skip, frame step, play, timecode,
  |  volume, fullscreen)
  |- Right: contextual inspector for the selection (collapsible sections)
  |- Bottom: timeline dock
  |    |- Toolbar: select/blade, split, delete, undo/redo, snap, link,
  |    |  zoom slider, fit
  |    |- Compact track headers with hover-revealed lock/mute/hide
  |    |- Ruler with timecode, markers, playhead with head and time bubble
  |    |- Clip cards: rounded, thumbnails for video, waveform for audio,
  |    |  color-coded by type, trim handles on selection
  |- Status feedback: inline hints, progress, toasts

Export dialog
  |- File name, format, resolution, frame rate, bitrate, destination
  |- Export button, progress bar, cancel
```

### 1.2 Design language

- Dark neutral surfaces with a clear elevation ladder: window, panel,
  elevated card, popover, overlay scrim.
- One accent color reserved for primary actions and selection; media-type
  colors are separate and semantic.
- Rounded rectangles (roughly 6-10 px), soft borders, minimal shadows.
- Outline icons at a single size, labels optional; text is 11-13 px with
  medium weights and tabular numerals for timecode.
- Controls are compact but touchable (28-36 px heights); generous padding
  inside panels, dense rows inside the timeline.
- Hover and selection states do most of the affordance work; chrome is
  quiet until the pointer is near it.

### 1.3 Interaction signatures worth copying

1. Media-first: the library is always one click away and drops directly
   onto the timeline.
2. Simplified track model: dropping media creates the needed track; the
   user does not manage track lists to get started.
3. Selection-driven inspector: nothing selected shows project/canvas
   settings; a clip selected shows only that clip's relevant sections.
4. Contextual toolbars: the timeline toolbar exposes the few actions that
   apply right now, with the rest in an overflow menu.
5. Direct manipulation in the monitor: move, scale, rotate handles.
6. A single prominent Export button that is always visible.
7. Hover-reveal track controls instead of a permanent wall of buttons.

---

## 2. VICUT today (grounded inventory)

### 2.1 Shell and layout

`apps/desktop/src/shell.rs` renders:

- A 44 px top header: `VICUT` label, project name + dirty dot with inline
  rename, text buttons for Undo / Redo / Settings, and an `Export…` button.
  An FFmpeg-missing banner can appear under it.
- A 4-zone body: Browser (left, `settings.browser_w`, default 280) with a
  draggable vertical divider, Preview (center), Inspector (right,
  `settings.inspector_w`, default 320) with a divider.
- Timeline panel at the bottom (`settings.timeline_h`, default 230).
- A status bar showing `status_line()`.
- Overlays: context menu (bottom-right fixed card), command palette,
  Settings modal (5 tabs).

Pane widths and timeline height are already persisted in
`AppSettings`, so the resizable layout foundation exists.

### 2.2 Panels

| Panel | File | Today |
| --- | --- | --- |
| Browser | `panels/browser.rs` | Text tab row `Media / Text / Transitions / Effects / Audio` (`browser.rs:497`), asset rows with import/place/remove, text presets. No rail, search, grid, thumbnails-as-cards, or drag-to-timeline. |
| Preview | `panels/preview.rs` | Real composed monitor (`preview_model.rs`), decoded frames, text overlays, gizmo handles, transport row, layer list. Chrome is a plain panel, not a CapCut-style monitor. |
| Inspector | `panels/inspector/mod.rs` | Tabs `Video / Audio / Effects / Project` (`inspector/mod.rs:76`), long scrolling column, clip controls, lane rows, effects tab, project tab. |
| Timeline | `panels/timeline/*` | Real drag / trim / marquee / scroll. Constants: `HEADER_W = 96`, `RULER_H = 20`, `LANE_H = 48`, `TRIM_HANDLE_W = 8` (`timeline/mod.rs:26-29`). Toolbar is a row of text buttons (`toolbar.rs`). Track headers are permanent text controls. |

### 2.3 Components and tokens

`components/` contains only `Button`, `Badge`, `Label`, `TextInput`,
`ScrubNumber`. `Button` uses a tactile 3D keycap recipe with six variants
and eight sizes; there is no icon system, no tooltip, no slider, no tabs
primitive, no accordion, no toast, and no dropdown menu.

`theme.rs` defines `SemanticColors` (background, card, muted, primary,
border, chart 1-5, sidebar family, ...) plus a single `radius: Rems`. Two
palettes exist: Indigo Studio Dark (default) and Ice White Light, plus
`Auto`. There are no editor-specific tokens for monitor, timeline, track
header, clip types, playhead, snap indicator, elevation, or spacing.

### 2.4 Existing strengths to preserve

- `Entity<EditorState>` single-document architecture and per-panel
  `Subscription` redraws.
- Real media probing, decoding, compositing, audio, and export.
- Timeline interaction math (preview-vs-commit drag transactions).
- Settings persistence and pane resizing.
- Native menus + keymap + command palette + `capcut` shortcut preset
  already selectable (`shell.rs:629`).
- i18n through `vicut_text` (`crates/text`) with English and Arabic.
- Theme tokens as the single source of color truth.

### 2.5 Gap summary

Highest impact first:

1. No icon system. Every action is a text button; CapCut is icon-first.
2. No left icon rail; browser is a permanent column with text tabs.
3. No media cards, search, or drag-and-drop from library to timeline.
4. Timeline toolbar and track headers are dense text rows, not grouped
   icon controls with hover disclosure.
5. Clip cards lack thumbnails, waveform-forward visuals, type colors, and
   hover/selection polish.
6. No snap indicator, playhead handle/time bubble, zoom slider, or fit.
7. Inspector is tab + long-scroll; CapCut is contextual and collapsible.
8. Preview and transport lack monitor framing, zoom/fit, and a centered
   transport cluster.
9. No launcher/home screen; the app opens directly into a demo project.
10. Feedback is a status-bar string; no toasts or per-surface states.
11. No motion or hover language; components feel like form controls.
12. Captions are composed and counted but have no editing surface.

---

## 3. Target design specification

### 3.1 Editor layout

```
+---------------------------------------------------------------------------------------+
| TOP BAR 48   VICUT  [Project name *]  [saved]     [undo] [redo] [overflow] [Export]     |
+--------+--------------------------------------------------------------+---------------+
| RAIL   | PREVIEW MONITOR                                              | INSPECTOR     |
| 48     |   +------------------------------------------------------+   | Clip name     |
| Media  |   |                                                      |   | [Video][Audio]|
| Audio  |   |            stage: aspect-fit, letterboxed            |   | [Speed][Anim] |
| Text   |   |            overlay: ratio, zoom, safe area            |   | [Adjust]      |
| Effects|   |                                                      |   |               |
| Trans. |   +------------------------------------------------------+   | collapsible   |
| Capt.  |   transport: |< << play >> >|  00:00:04:12 / 00:01:12:00  |   sections      |
|        |              volume, loop, fullscreen                       |               |
| PANEL  |                                                              | 280-420       |
| 240-420|                                                              |               |
+--------+--------------------------------------------------------------+---------------+
| TIMELINE DOCK (resizable height, persisted)                                             |
| [V][B] [Split][Delete][Dup]  [Undo][Redo]   [Snap][Link]   zoom ----[]---- fit  [menu]  |
| +----------+-------------------------------------------------------------------------+ |
| | header   | ruler  00:00      00:05      00:10      00:15                           | |
| | 120      | V2  [clip][clip]                                                         | |
| |          | V1  [======][======]                                                     | |
| |          | A1  ~~~~waveform~~~~                                                    | |
| +----------+-------------------------------------------------------------------------+ |
+---------------------------------------------------------------------------------------+
| STATUS BAR 24  contextual hint | engine | resolution | fps | zoom                      |
+---------------------------------------------------------------------------------------+
```

Rules:

- The app owns the viewport; no page scroll.
- The left rail is always visible; the panel next to it can collapse.
- Timeline spans the full window width below the three upper panes.
- All widths/heights persist and reset from Settings.

### 3.2 Top bar

- Left: VICUT mark (SVG), project name with inline rename, dirty dot and
  save state.
- Right: undo/redo icon buttons, an overflow menu (Settings, Shortcuts,
  Command palette, About), and a filled accent `Export` button.
- Canvas ratio and resolution move to a compact chip near the preview or
  into project settings, matching CapCut's "set it, then forget it" feel.

### 3.3 Left asset library

- 48 px icon rail: Media, Audio, Text, Transitions, Effects, Captions.
- Panel header with the active tab name, search field, and a filter/sort
  control.
- Media: card grid/list toggle, thumbnail, duration badge, resolution
  badge, import CTA, context menu (Place, Remove, Relink, Reprobe), drag
  payload to timeline.
- Text: visual preset cards rendered with the same text style used in the
  preview, not plain buttons.
- Transitions and Effects: card tiles with a preview strip and apply-to-
  selection affordance.
- Audio: waveform icon cards with duration.
- Captions: cue list editor (add, edit, retime, delete) plus import/export
  placeholders that are honest about engine support.
- Empty states: an illustration, one sentence, and a primary action.

### 3.4 Preview and transport

- Monitor: black rounded stage, centered aspect-fit frame, border and
  subtle inner shadow; no panel chrome competing with the image.
- Overlay chips: resolution and fps, zoom percentage menu
  (Fit / 50 / 100 / 200), safe-area toggle, fullscreen.
- Transport cluster centered under the stage: go to start, previous frame,
  large play/pause, next frame, go to end, loop, volume slider.
- Timecode `current / total` in tabular numerals, always visible.
- Gizmo handles restyled as white circular handles with a thin outline;
  rotation handle above the top edge.
- Snapping guides appear while dragging layers.

### 3.5 Inspector

- Header: selected item name, type icon, multi-selection count.
- Tab strip only for broad groups: `Video`, `Audio`, `Text`, `Effects`,
  `Project`; each tab is a stack of collapsible sections.
- Each section has a title, optional reset icon, and consistent rows:
  label + `ScrubNumber` + optional keyframe diamond.
- No selection shows Canvas/Project settings, matching CapCut.
- Sections collapse and remember state per tab.
- Mixed multi-selection values read `Mixed`.

### 3.6 Timeline

- Toolbar (left to right): select tool, blade tool, split at playhead,
  delete, duplicate, separator, undo, redo, separator, snap magnet toggle,
  link toggle, spacer, zoom out, zoom slider, zoom in, fit, zoom to
  playhead, overflow menu.
- Buttons are icon buttons with tooltips and disabled states; active tools
  use the accent tint, not a filled button.
- Track headers: 120 px, type icon, track name, and hover-revealed
  mute / solo / lock / visibility. Right-click opens the full track menu.
  Drag the bottom edge to change track height; collapse to a thin lane.
- Clip cards: 6 px radius, media-type color stripe or tint, video
  thumbnail strip, audio waveform, text snippet, effect badge; selected
  clip gets a 2 px accent ring and visible trim handles; hover brightens.
- Ruler: `HH:MM:SS:FF`, adaptive tick density, marker diamonds, in/out
  region shading.
- Playhead: 1 px line with a top handle and a timecode bubble while
  scrubbing; follows playback optionally.
- Interactions to add: cross-lane clip drag, Alt+drag duplicate, snap
  indicator line, Ctrl+wheel zoom, drag-to-zoom on ruler, track height
  resize, keyboard nudge and clip-to-clip navigation.
- Keep the existing preview-vs-commit drag transaction model.

### 3.7 Menus, dialogs, feedback

- Keep native menus; add an in-app overflow menu for settings, shortcuts,
  palette, and about.
- Export dialog: file name, destination, format, resolution, fps, quality,
  estimated size, Export CTA, progress with percentage and cancel.
- Toasts (bottom-right stack) for transient results; the status bar keeps
  contextual hints and engine state.
- Every long operation shows progress in place, never a silent freeze.

### 3.8 Launcher

Replace the demo-project boot with a home screen:

- Recent drafts grid (thumbnail, name, modified date, hover rename /
  duplicate / delete).
- New project card with aspect-ratio presets (16:9, 9:16, 1:1, 4:5) that
  set project width/height/fps from Settings defaults.
- Open project, import project.
- Settings entry.

Until the launcher lands, keep `with_demo` behind a developer flag.

### 3.9 Design tokens

Extend `theme.rs` (keep it the only source of color truth):

```rust
pub struct Radii { pub xs: Rems, pub sm: Rems, pub md: Rems, pub lg: Rems, pub xl: Rems }
pub struct Theme {
    pub colors: SemanticColors,
    pub radii: Radii,
}
```

New semantic color tokens (names, not final hex):

- Surfaces: `window`, `panel`, `panel_elevated`, `popover`, `overlay_scrim`,
  `monitor_background`, `timeline_background`, `track_header`.
- Interaction: `accent`, `accent_hover`, `accent_pressed`, `accent_tint`,
  `selection`, `focus_ring`.
- Text: `text_primary`, `text_secondary`, `text_muted`, `text_disabled`.
- Timeline: `playhead`, `snap_indicator`, `ruler`, `lane_alt`,
  `clip_video`, `clip_audio`, `clip_text`, `clip_effect`,
  `clip_transition`, `clip_caption`.
- Feedback: `success`, `warning`, `danger`, `info`.

Recommended visual direction: adopt CapCut's neutral graphite surface
ladder but keep VICUT's Indigo `#4F46E5` as the single action accent
(Indigo is already the brand and is already tokenized). A full CapCut-blue
accent is an open decision, not a default.

Spacing and sizing scale: 2, 4, 8, 12, 16, 24, 32 (8 px grid); control
heights 24 / 28 / 32 / 36; icon sizes 14 / 16 / 20; timeline lane heights
40 / 48 / 56 / 72.

### 3.10 Component inventory to add

In `apps/desktop/src/components/`:

| Component | Purpose |
| --- | --- |
| `icon.rs` | SVG icon set + `Icon` element + `IconButton` |
| `tooltip.rs` | Hover tooltip for icon buttons |
| `tabs.rs` | Underline/pill tab strip |
| `segmented.rs` | Segmented tool groups |
| `slider.rs` | Horizontal slider (zoom, volume, opacity) |
| `section.rs` | Collapsible inspector section with reset |
| `menu.rs` | Dropdown / context menu primitive |
| `toast.rs` | Toast queue rendering |
| `empty_state.rs` | Illustration + copy + action |
| `media_tile.rs` | Asset card with thumbnail and badges |
| `clip_card.rs` | Timeline clip visual shell |
| `track_header.rs` | Timeline track header shell |

Icons: add `assets/icons/*.svg` and register an asset source in
`main.rs`. Verify the exact GPUI 0.2.2 `svg()` and `AssetSource` API in
the cached registry source before coding; CI is the only compiler.

Restyle `Button` to a flat rounded control (radius from tokens, no 3D
keycap lip) with `Primary`, `Secondary`, `Ghost`, `Danger`, `Icon`
variants to match the CapCut feel. The tactile recipe can remain a
`Tactile` variant if desired.

---

## 4. Parity matrix

| # | Area | CapCut pattern | VICUT today | Target | Phase |
| --- | --- | --- | --- | --- | --- |
| 1 | App shell | 3 columns + full-width timeline dock | 44 px header, browser/preview/inspector row, timeline, status bar (`shell.rs`) | Same regions, icon rail, collapsible panels, resizable timeline height | 1 |
| 2 | Top bar | Brand, project, undo/redo, Export CTA | Text buttons: Undo, Redo, Settings, Export (`shell.rs:682-784`) | Icon buttons + overflow + filled Export; save state | 1 |
| 3 | Left rail | Icon rail for asset categories | Text tab row inside browser (`browser.rs:497`) | 48 px rail + panel tabs | 1, 3 |
| 4 | Media library | Grid of thumbnails, search, drag to timeline | Asset rows with action buttons | Cards/grid, search, context menu, drag payload | 3 |
| 5 | Text library | Template cards with previews | Plain preset buttons | Rendered preset cards | 3 |
| 6 | Effects/transitions | Visual tiles, apply to selection | Thin tab content | Preview tiles + apply action | 3 |
| 7 | Captions | Dedicated tab and cue editing | Composed and counted only (`preview_model.rs:395`, `inspector/tracks.rs:165`) | Cue list editor with retime/delete and honest import/export | 3 |
| 8 | Preview | Framed monitor + overlay controls | Panel with stage, layer list, transport row (`panels/preview.rs`) | Monitor framing, zoom/fit, safe area, resolution chip | 4 |
| 9 | Transport | Centered cluster with timecode and volume | Button row + progress | Centered cluster, tabular timecode, volume, loop | 4 |
| 10 | Inspector | Contextual collapsible sections | 4 tabs + long scroll (`inspector/mod.rs`) | Contextual groups + collapsible sections + reset | 5 |
| 11 | Timeline toolbar | Grouped icons with tooltips | Text buttons (`toolbar.rs:11+`) | Icon groups, zoom slider, overflow, disabled states | 2 |
| 12 | Track headers | Compact, hover controls | Permanent text controls, 96 px (`headers.rs`, `timeline/mod.rs:26`) | 120 px, type icon, hover actions, height resize | 2 |
| 13 | Clip visuals | Rounded cards, thumbnails, waveform, type colors | Flat labeled blocks | Thumbnail strip, waveform-forward, badges, selection ring | 2 |
| 14 | Ruler/playhead | Timecode ruler, playhead handle + bubble | Ruler exists; playhead simple | Timecode ruler, handle, scrub bubble, marker strip | 2 |
| 15 | Snapping | Magnet toggle + snap guide | Toggle exists (`timeline-snap`) | Snap indicator line and edge highlight | 2 |
| 16 | Timeline zoom | Slider + fit + wheel | Zoom + / - buttons only | Slider, fit, zoom-to-playhead, Ctrl+wheel | 2 |
| 17 | Cross-lane drag | Default behavior | Verify in `timeline/drag.rs` | Cross-lane move with track highlight | 2 |
| 18 | Selection | Clip + multi-select inspector | Timeline multi-select exists | Selection ring, multi-select summary in inspector | 2, 5 |
| 19 | Feedback | Toasts + inline progress | Status-bar string | Toast queue + per-surface busy/progress | 0, 7 |
| 20 | Home | Drafts launcher | Opens demo project (`main.rs:78`) | Launcher with recent projects and ratio presets | 6 |
| 21 | Export | Dedicated dialog with settings + progress | Export modal exists (`dialogs.rs`) | CapCut-style export sheet with progress and cancel | 6 |
| 22 | Icons | One outline set everywhere | None; text only | SVG icon set + IconButton | 0 |
| 23 | Theme | Neutral dark, elevation ladder | Indigo Dark, one radius, flat tokens | Extended surface/editor tokens + radii; keep Indigo accent | 0 |
| 24 | Motion | Hover/press transitions | None | Hover/press/selection transitions where GPUI supports animation | 7 |
| 25 | Empty/loading/error | Designed per surface | Plain text | Illustrated states per panel | 7 |
| 26 | Keyboard | Shortcuts everywhere | Menus, keymap, palette, capcut preset | Tooltip shortcut chips, timeline navigation, in/out | 2, 7 |
| 27 | i18n | Localized UI | `vicut_text` en/ar | All new labels as `StrKey` entries in both locales | every phase |

---

## 5. Phased implementation plan

Each phase must be shippable on its own and must pass the mandatory
pre-push desktop audit from `AGENTS.md` (no speculative fields, no dead
code, exact GPUI signatures verified, `-D warnings` clean in CI).

### Phase 0 - Design foundation (size: M)

Goal: tokens, icons, and primitives that every later phase consumes.
No layout change yet.

Work:

1. `theme.rs`: add `Radii` and the new semantic tokens listed in 3.9 for
   both dark and light palettes; keep existing fields until all call
   sites migrate, then remove dead ones.
2. `settings.rs`: add theme migration for the new mode names; add
   `left_rail_open`, `inspector_open`, `browser_view` (list/grid),
   `timeline_track_height`, `follow_playhead`, `show_toasts` defaults.
3. `components/icon.rs`: SVG icon registry, `Icon`, `IconButton` with
   tooltip slot. Add `assets/icons/` with the first 24 icons
   (undo, redo, play, pause, skip, frame, split, blade, delete,
   duplicate, snap, link, zoom, fit, settings, export, media, audio,
   text, effects, transitions, captions, search, more).
4. `components/tooltip.rs`, `tabs.rs`, `segmented.rs`, `slider.rs`,
   `section.rs`, `toast.rs`, `empty_state.rs`.
5. Restyle `button.rs` to flat token-driven variants; add an `Icon`
   size path that composes `IconButton`.
6. Storybook-style dev screen or a `Gallery` debug panel to inspect every
   primitive in both themes (can be a hidden developer view).
7. Verify GPUI 0.2.2 APIs for SVG assets, hover, drag-and-drop, animation,
   sliders, and text measurement in the cached registry source.

Acceptance:

- `theme.rs` is still the only file with literal color hex values for UI
  chrome.
- All primitives render in dark and light without hardcoded colors.
- Existing panels still build and behave unchanged (no visual regression
  beyond button restyle).
- `cargo test -p vicut-core -p vicut-media -p vicut-cli` passes; desktop
  compiles in CI.

### Phase 1 - Shell parity (size: L)

Goal: the CapCut region layout.

Work:

1. Refactor `shell.rs` into `shell/mod.rs`, `shell/top_bar.rs`,
   `shell/status_bar.rs` (render functions) to keep each file readable.
2. Left icon rail (48 px) + collapsible browser panel; rail state in
   `EditorState`/settings.
3. Top bar: SVG brand mark, project name inline rename (already exists),
   save state, icon undo/redo, overflow menu, filled Export CTA.
4. Horizontal divider between the upper workspace and the timeline,
   persisting `timeline_h` on release (mirror the existing vertical
   divider pattern in `shell.rs:96-117`).
5. Panel headers consistent across browser, preview, inspector.
6. Status bar slimmed to 24 px with contextual hint, engine state,
   resolution/fps, zoom.
7. Settings modal restyled to the new primitives; keep all existing rows.
8. Keep command palette and context menu functional; restyle them.

Acceptance:

- Layout persists across restarts (all pane sizes + rail state).
- No text-button clusters remain in the top bar (Export is the only
  labeled primary action).
- 1280x720 window shows all regions without clipping or page scroll.
- All colors from tokens; no new hex in `shell.rs`.

### Phase 2 - Timeline parity (size: XL)

Goal: the timeline looks and feels like CapCut's.

Work:

1. `timeline/toolbar.rs` rewrite: grouped icon buttons with tooltips,
   active tool tint, separator groups, zoom slider + fit + zoom to
   playhead, overflow menu, disabled states driven by selection.
2. `timeline/headers.rs` rewrite: 120 px headers, type icon and name,
   hover-revealed mute/solo/lock/eye, right-click full menu, drag bottom
   edge to resize track height, collapse toggle.
3. `timeline/render.rs` and `lanes.rs`: new clip card visuals:
   - video: thumbnail strip (cached, LOD by width), name, type tint;
   - audio: waveform-forward card;
   - text: text snippet with text icon;
   - effect/transition: badge style.
   Selected ring, hover state, trim handles, fade triangles styled.
4. `timeline_state.rs`: add `track_height`, `snap_indicator`,
   `follow_playhead`, `in_out`, `zoom_fit_pending`, `hovered_track`.
5. `timeline/interactions.rs` and `drag.rs`:
   - cross-lane drag with target track highlight;
   - Alt+drag duplicate;
   - snap indicator line during drags and trims;
   - Ctrl+wheel zoom around pointer, ruler drag-to-zoom;
   - playhead drag with timecode bubble;
   - marquee styling to accent tint;
   - keyboard nudge, clip-to-clip navigation, in/out marking.
6. Ruler: timecode labels `HH:MM:SS:FF`, adaptive density, marker
   diamonds, in/out shading.
7. Playhead: top handle + line + scrub bubble; optional follow during
   playback without fighting user scroll.
8. Vertical scroll and virtualization checks with 50+ tracks/clips;
   keep playback redraws out of the timeline beyond the playhead element.

Acceptance:

- Toolbar fits at 1280 px without wrapping; overflow holds the rest.
- Drag, trim, marquee, cross-lane, snap, zoom, and playhead all work with
  one undo checkpoint per committed edit.
- Clip visuals stay 60 fps during playback and scrolling (no decode in
  `render`).
- Track height and follow-playhead persist in settings.
- No `#[allow(dead_code)]` additions; every field has a reader.

### Phase 3 - Media library parity (size: L)

Goal: the CapCut left panel.

Work:

1. Split `panels/browser.rs` into `panels/browser/mod.rs` plus
   `media.rs`, `text.rs`, `effects.rs`, `transitions.rs`, `audio.rs`,
   `captions.rs`.
2. Rail-driven tabs with icons; keep `left_tab` state or replace with a
   typed enum (`BrowserTab`) - typed enum preferred.
3. Media tab: header with search, sort, list/grid toggle; asset cards with
   thumbnail, duration, resolution, kind badge; import CTA; context menu;
   drag payload.
4. Timeline drop target: accept browser drags, highlight lane, insert at
   pointer position on the target track (GPUI drag-and-drop APIs verified
   first).
5. Text tab: preset cards rendered with the actual style.
6. Effects/transitions: preview tiles; apply to selection when possible.
7. Audio tab: waveform icon cards.
8. Captions tab: cue list with add/edit/retime/delete; import/export only
   where the engine supports it, otherwise a disabled control with an
   explanatory tooltip.
9. Empty/loading/error states for each tab.
10. `vicut_text`: add every new label as `StrKey` with English + Arabic.

Acceptance:

- Drag from media library to timeline creates/uses the right track.
- Search filters instantly; grid/list persists.
- No tab is a dead end: each has either content or an honest empty state.
- All strings localized.

### Phase 4 - Preview and transport parity (size: M)

Goal: the CapCut monitor.

Work:

1. Split `panels/preview.rs` into `preview/mod.rs`, `stage.rs`,
   `transport.rs`, `overlays.rs` if it stays above a manageable size.
2. Monitor framing: letterboxed stage, border, centered, responsive.
3. Overlay chips: resolution/fps, zoom menu (Fit / 50 / 100 / 200),
   safe-area toggle, fullscreen if GPUI 0.2.2 supports it.
4. Transport: centered cluster with skip-to-start, prev frame, play,
   next frame, skip-to-end, loop, volume slider, tabular timecode.
5. Restyle gizmo handles; add snapping guides during transform drags.
6. Keep the real decode path untouched; verify no extra redraws.

Acceptance:

- Preview remains parity-correct with export at the same playhead.
- Transport controls all map to real editor actions.
- Playback still 60 fps; no decode inside `render`.
- Zoom and safe-area persist in settings.

### Phase 5 - Inspector parity (size: L)

Goal: contextual, collapsible, CapCut-style properties.

Work:

1. Restructure `panels/inspector/mod.rs` around a typed tab enum and
   section registry.
2. Header with selection name, type icon, multi-select count.
3. Sections: Basic, Transform, Crop, Blend, Speed, Animation, Audio,
   Effects, Text, Transition, Project.
4. `components/section.rs` for collapse/reset; persist collapse state
   per tab (settings or view state).
5. Use `ScrubNumber` for every numeric property; keyframe diamond next to
   animatable rows.
6. Multi-selection: show shared fields, `Mixed` for differing values,
   apply-to-all on edit.
7. No selection: Canvas/Project settings (resolution, fps, background),
   matching CapCut.
8. Keep every control wired to a real editor method; no placeholders.

Acceptance:

- Every existing inspector control is still reachable.
- Sections collapse and remember state.
- No fake controls; unsupported values show an honest disabled state.
- `build()`/render functions stay small with extracted widget structs.

### Phase 6 - Launcher and export (size: L)

Goal: CapCut's bookends.

Work:

1. New `screens/home.rs` (or `home.rs`) with recent drafts, create-project
   ratio presets, open/import project, settings.
2. App routing: `AppScreen::Home | Editor`; remove demo boot behind a
   `--demo` or debug flag.
3. Draft metadata persistence (path, thumbnail, modified, duration) next
   to the existing project autosave.
4. Export dialog redesign in `dialogs.rs`: destination, format,
   resolution, fps, quality, estimated size, progress, cancel.
5. Keep export engine truth: settings that the engine ignores are not
   shown.

Acceptance:

- Launch shows Home; opening/creating a project enters the editor.
- Recent list reflects real files and survives restarts.
- Export dialog settings map 1:1 to the export job; progress and cancel
  work; failures surface with an actionable message.

### Phase 7 - Polish and QA (size: M)

Goal: make it feel finished.

Work:

1. Hover, press, selection, and panel transitions where GPUI supports
   animation; respect reduced motion if the OS exposes it.
2. Empty/loading/error states for every panel; toast queue for transient
   results; progress for every long job.
3. Focus rings, tab order, and keyboard reachability for icon controls.
4. Tooltip shortcut chips for every action with a binding.
5. i18n audit: no hardcoded English in new UI.
6. Performance pass: 60 fps playback, smooth timeline scroll at 100+ clips,
   bounded thumbnail/waveform caches.
7. Visual QA checklist across 1280x720, 1920x1080, and 2560x1440; dark and
   light themes; UI scale 1.0/1.25/1.5.
8. Update `docs/ARCHITECTURE_V2.md` if module layout changed.
9. Full pre-push audit and CI green.

Acceptance:

- The parity checklist in section 7 is fully checked or explicitly
  deferred with a reason.
- No warnings in CI; no dead code; no hardcoded chrome colors.

---

## 6. Engineering guardrails and risks

| Risk | Why it hurts | Mitigation |
| --- | --- | --- |
| Desktop cannot compile locally (no MSVC) | Blind edits fail in CI | Verify every GPUI name/signature in the cached registry source; keep changes small; follow the pre-push audit; one phase per push |
| GPUI 0.2.2 lacks a web-style API | Design blocked late | Phase 0 API spike for SVG, drag/drop, tooltips, animation, sliders before committing the design |
| Timeline thumbnails/waveforms cost frames | Playback stutters | Cache thumbnails by asset + LOD; decode outside `render`; LRU caps from settings; measure |
| Token migration touches everything | Long-lived mixed styling | Keep old fields during migration, migrate phase by phase, delete dead tokens at the end |
| Settings migration breaks users | Lost layout/prefs | Versioned settings fallback; unknown values keep defaults (existing pattern in `settings.rs`) |
| Scope creep into engine features | Fake controls | Every CapCut feature is either backed by the engine or marked deferred in this document |
| i18n debt | Half-translated UI | Add `StrKey` entries in the same commit as the label; Arabic layout tested |
| Design drift | Panels invent their own hex | Review rule: `theme.rs` is the only source of UI color; grep in the pre-push audit |

Performance invariants to protect:

- Playback redraw stays confined to the preview and playhead elements.
- No media probing/decoding inside `render()`.
- Clip thumbnails and waveforms are cached with LOD and bounded memory.
- The timeline keeps its preview-vs-commit transaction (one undo entry per
  committed edit).

Settings-first rule: every new preference (rail open, inspector open,
browser view mode, track height, follow playhead, zoom preset, toasts)
is an `AppSettings` field with a default and a Settings UI control.

---

## 7. Definition of done - CapCut parity checklist

Layout and chrome:

- [ ] Top bar with brand, project, save state, undo/redo, overflow, Export CTA
- [ ] Left icon rail plus collapsible asset panel
- [ ] Center monitor with overlay chips and centered transport
- [ ] Contextual right inspector with collapsible sections
- [ ] Full-width timeline dock with persisted, resizable height
- [ ] Slim status bar with contextual hints
- [ ] All pane sizes and modes persist across restarts

Timeline:

- [ ] Grouped icon toolbar with tooltips, zoom slider, fit, overflow
- [ ] Compact track headers with hover controls and height resize
- [ ] Clip cards with thumbnails/waveforms/type colors/selection ring
- [ ] Timecode ruler, playhead handle and scrub bubble, markers
- [ ] Snap indicator, cross-lane drag, Alt+drag duplicate, Ctrl+wheel zoom
- [ ] Keyboard navigation and in/out marking

Library:

- [ ] Icon tabs for Media, Audio, Text, Transitions, Effects, Captions
- [ ] Search, grid/list, asset cards, context menus, drag to timeline
- [ ] Text preset cards, effect/transition preview tiles
- [ ] Caption cue editor

Inspector:

- [ ] Contextual tabs and collapsible sections with reset
- [ ] Scrub numbers and keyframe affordances on every animatable row
- [ ] Multi-selection with Mixed values
- [ ] Project settings when nothing is selected

Workflow:

- [ ] Launcher with recent drafts and ratio presets
- [ ] CapCut-style export dialog with progress and cancel
- [ ] Toast feedback and per-surface empty/loading/error states
- [ ] English and Arabic strings for every new label
- [ ] All GPUI/CI guardrails green

---

## 8. Deliberate non-goals and deferred items

| CapCut feature | VICUT decision |
| --- | --- |
| Account, cloud sync, marketplace | Not applicable; VICUT is local-first |
| Template marketplace | Deferred; local templates only if the engine gains them |
| Auto speech-to-text captions | Deferred until the media engine provides it; manual captions only |
| Mobile/touch gesture layout | Not applicable to the desktop product |
| Paid feature gating | Never |
| Stickers, commercial music library | Deferred; asset import covers local files |
| Multicam, compound clips, motion tracking | Engine capabilities exist in core but no UI; out of scope for this parity plan, tracked separately |
| Proxy workflow UI | Out of scope; engine work first |

---

## 9. Open decisions

1. **Accent color**: keep VICUT Indigo `#4F46E5` (recommended) or adopt a
   CapCut-like blue for stronger visual parity?
2. **Button language**: fully flat CapCut-style controls (recommended) or
   keep the tactile keycap look as an optional variant?
3. **Track model**: keep explicit track lists and auto-create tracks on
   drop (recommended), or hide track management entirely like CapCut?
4. **Launcher**: build the home screen now (Phase 6) or keep the editor
   direct-boot until the editor parity phases land?
5. **Timeline default height**: CapCut favors a taller timeline; keep
   `230` or raise the default to `280` after the redesign?
6. **Captions**: is a cue editor enough, or should caption styling live in
   the inspector (both are possible)?

Recommended defaults are marked above; the plan can proceed on them
unless the product direction says otherwise.

---

## 8. Implementation status (2026-12-16)

Phases 0-6 are implemented and committed; Phase 7 is partially complete.

Done:

- Foundation: theme token/Radii extension, flat component set (icon,
  tooltip, tabs, segmented, slider, section, menu, toast, empty state,
  button/badge/label restyle), 41 SVG icons with an embedded asset source.
- Shell: 48px top bar, 24px status bar, icon-rail browser column,
  collapsible/resizable timeline dock, inspector toggle, toast queue,
  settings controls for every new preference, MenuList context menu.
- Panels: CapCut-style browser (rail, search, grid/list, thumbnails),
  zoom-aware preview monitor with transport, sectioned inspector with
  sliders, timeline toolbar/track headers/clip cards/playhead/snap
  indicator.
- Launcher home screen with in-place project routing; export sheet with
  real presets, path picker, progress/success/error states.
- Drag from browser to timeline (lane highlight, kind compatibility,
  snap indicator).
- Full EN/AR i18n: 344 `StrKey` entries, parity test green.
- Desktop test target repaired: 62 tests pass.

Verification:

- `cargo check -p vicut-desktop` - zero warnings.
- `cargo test -p vicut-desktop` - 62 passed; `cargo test -p vicut-text` -
  7 passed; `cargo test -p vicut-core -p vicut-media -p vicut-cli` - 199
  passed.
- `rustfmt --edition 2024 --check` clean on all changed files.

Explicitly deferred:

- Desktop release binary must be built by CI (`build-desktop.yml`):
  gpui's release build script requires `fxc.exe` from the Windows SDK,
  which is not installed on this machine. The artifact is produced on
  push to `main`.
- Headless verification cannot cover the 60 fps playback target, 100+
  clip scroll smoothness, or the visual QA matrix (1280x720/1920x1080/
  2560x1440, dark/light, UI scale 1.0/1.25/1.5) - needs a human pass on
  the running app.
- Arabic pluralization for count summaries needs an ICU-style plural
  contract.
- Asset drops insert through the existing place-asset API, so they land
  at the end of the target lane rather than the exact pointer tick (no
  place-at(track, tick) editor API yet).
- Track flag buttons hide below 46px track height; the track context
  menu still exposes them.
- Open Project switches to the editor before the native picker resolves
  (dialog API has no completion callback).
- Engine error text and technical value codes remain English by design.
