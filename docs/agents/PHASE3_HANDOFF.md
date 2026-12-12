# Phase 3 Handoff — Flagship UI/UX, Direct Manipulation, Bilingual Workspace

Status: implemented in the Phase 3 commit on `main`; A09 rounds
1 FAIL (narrow dead-surface) → 2 PASS. CI verdict pending
user-confirmed green Actions (desktop MSVC build + gpu/media/cli
tests execute there; local evidence below).

## Shipped

- **crates/text**: `Locale{En,Ar}` (`code()`, `from_code()`,
  `direction()`), `StrKey` string table (102 keys, exhaustive
  EN + AR translations), `translate()`, `ALL` key list, i18n parity
  test (every key non-empty in both locales).
- **crates/core**: `Clip.link_group_id` + `color_label`
  (`COLOR_LABELS` palette, validated), keyframe commands
  (`add_keyframe`/`move_keyframe`/`delete_keyframe`/
  `set_keyframe_easing`/`keyframe_index_at`) with
  `validate_easing` wired into clip validation, marker
  next/prev, link-group ops (`set_clip_link_group`,
  `linked_clips`, `link_sync_offset_ticks`), and
  `shortcuts.rs` (4 presets × 18 bindings, `preset_conflicts`,
  `fuzzy_score`/`fuzzy_filter`).
- **Desktop TextInput** (`components/text_input.rs`): adapted from
  gpui-0.2.2 `examples/input.rs` — focus ring, caret, grapheme
  arrows/Home/End, shift-selection, copy/cut/paste, IME
  (`EntityInputHandler`), Enter commit / Esc cancel via handler
  callbacks that resolve the editor's current `TextSubmitTarget`
  at commit time. Fixed entities on `EditorState` (project name,
  marker label, text clip, palette search, scrub typing); wired to
  shell header rename, timeline marker rename, inspector text edit.
- **ScrubNumber** (`components/scrub_number.rs` + editor scrub API):
  drag = live trial-clone preview inside a drag transaction,
  exactly one undo checkpoint on mouse-up (abort restores the
  pre-drag snapshot); right-click = journaled default reset;
  double-click = exact typing. Wired across Inspector transform,
  grade, volume, speed, and transition-duration rows.
- **Preview gizmo**: `canvas()` bounds capture →
  `editor.monitor_rect`; topmost-layer hit-test (axis-aligned
  rects, letterbox-aware); body drag move with center/thirds snap
  guides, corner scale (aspect-locked; Shift = free per-axis), top
  rotation handle (Shift = 15° snap); all through the same
  single-checkpoint transaction. 9:16 safe-area overlay + toggle.
- **Timeline**: 6 tools (Select/Razor/Ripple/Roll/Slip/Slide)
  committing through core ops (`ripple_trim_*`, `roll_edit`,
  `slip_clip`, `slide_clip`) as one edit per drag; edge cursors;
  live delta badge; Ctrl+wheel cursor-centered zoom
  (`timeline_state::zoom_at_cursor`), Shift+wheel pan; Shift+drag
  rubber-band multi-select; track headers (lock/mute/solo/eye/
  reorder-remove); clip color-label colors; filmstrip from cached
  asset thumbnails (zero decode in `render()`); markers row with
  prev/next/add/rename; resizable timeline height.
- **Inspector**: transform scrub section, grade-row scrubs,
  keyframe lane (diamond toggle at playhead, easing-cycle chips
  Linear→…→Bezier, delete), Link/Unlink selected, transition
  duration scrub.
- **Shell/main**: Ctrl+K fuzzy palette (preset shortcut badges,
  dialog actions routed through the shell), right-click context
  menus (clip/track/preview), resizable split panes persisted in
  settings (`browser_w`/`inspector_w`/`timeline_h`), Settings →
  Interface tab (language en/ar with live native-menu rebuild,
  shortcut preset with `NoAction` shadowing of stale keys, safe
  area, pane-layout reset), crash-recovery journal (dirty
  snapshots ≥60s beside `settings.json`, restored at launch,
  cleared on save/open).

## Locked invariants for Phase 4

1. **Typing suppression is double-gated**: TextInput actions bind
   only in the `"TextInput"` key context AND
   `with_editor_enabled` stands down while `text_input_focused`.
   Never bind text-editing keys in the global (`None`) context.
2. **Drags coalesce to one checkpoint**: live moves mutate a trial
   clone inside `begin_drag_transaction`; `drag_mouse_up` commits
   exactly once or aborts to the snapshot. No journaling per
   mousemove, ever.
3. **Presets own their keys exclusively**: GPUI fires ALL matched
   bindings. Base `bind_keys` must never contain a preset-variable
   key; preset switches shadow stale keys with `NoAction`.
4. **Recovery journal never blocks save**: clear on save/open is
   best-effort auxiliary IO; the saved file remains the truth.
5. **i18n seam is `EditorState::t(StrKey)`** + `settings.locale()`;
   new chrome strings go through `StrKey` (both locales or the
   parity test fails). Remaining literal-English panel captions
   are tracked migration debt — see ARCH §7 Phase 3 deviations.
6. Desktop compile remains CI-MSVC-only; every GPUI name/type must
   be verified against registry/core source before writing
   (AGENTS.md blind-edit classes 1–8).
7. `Option<T>::replace` takes the inner `T`; `RenderImage` panel
   caches are `Arc<RenderImage>` with superseded arcs routed to
   `prev_frames_to_drop`.

## Verified metrics (executed locally)

- Scoped `cargo fmt --check` (9 packages): clean.
- `cargo test --locked` (core 78, text 7, engine-api 12, audio 12,
  export 6): **115 passed**, `-D warnings`.
- `cargo check --locked -p vicut-gpu -p vicut-media -p vicut-cli
  --all-targets`: exit 0.
- gpu/media/cli tests + desktop MSVC build: CI-executed only.

## Phase 4 entry criteria

- User-confirmed green Actions on the Phase 3 commit.
- A09 PASS (round 2) — done.
- Known carried items: wholesale literal→`StrKey` migration for
  remaining panel captions; gizmo rotation-aware box outline;
  desktop `#[cfg(test)]` compilation gap (§8 accepted).
