/**
 * Mission 9 — central command map for editor keyboard shortcuts.
 * Mission 24 — extended to full coverage: every toolbar/palette action has
 * a documented command (transport, editing, selection, markers, history,
 * view, workspace, help). Data-only (no store imports): `routes/editor.tsx`
 * implements the handlers, the help dialog + palette render this table, and
 * tests assert coverage of every workflow feature. `keys` uses
 * Control/Shift/Alt-agnostic labels where the handler accepts both Ctrl and
 * Cmd. Commands without a direct keybinding use `keys: []` and remain
 * palette/menu-accessible (still keyboard-operable via the palette).
 */

export type EditorCommandId =
  | "play-pause"
  | "step-back"
  | "step-forward"
  | "prev-edit"
  | "next-edit"
  | "delete-selection"
  | "clear-selection"
  | "select-all"
  | "split-at-playhead"
  | "copy"
  | "cut"
  | "paste"
  | "duplicate"
  | "add-marker"
  | "prev-marker"
  | "next-marker"
  | "undo"
  | "redo"
  | "toggle-help"
  | "zoom-in"
  | "zoom-out"
  | "zoom-fit"
  | "toggle-snap"
  | "add-overlay-track"
  | "add-audio-track"
  | "export-json"
  | "export-edl"
  | "export-mp4"
  | "open-palette"
  | "open-preferences"
  | "layout-edit"
  | "layout-review"
  | "layout-minimal"
  | "toggle-waveforms"
  | "ripple-delete"
  | "ripple-trim-start"
  | "ripple-trim-end"
  | "roll-edit"
  | "slip-edit"
  | "slide-edit"
  | "nudge-left"
  | "nudge-right"
  | "nudge-up"
  | "nudge-down"
  | "fit-timeline"
  | "fit-preview";

export interface EditorCommand {
  id: EditorCommandId;
  title: string;
  /** Human-readable key labels, e.g. ["Ctrl", "C"]. Empty = palette/menu only. */
  keys: string[];
  hint: string;
  group: "Transport" | "Editing" | "Selection" | "Markers" | "History" | "View" | "Workspace" | "Help";
}

export const EDITOR_COMMANDS: EditorCommand[] = [
  { id: "play-pause", title: "Play / pause", keys: ["Space"], hint: "Restarts from 0 at the very end", group: "Transport" },
  { id: "step-back", title: "Step one frame back", keys: ["←"], hint: "Shift = one second", group: "Transport" },
  { id: "step-forward", title: "Step one frame forward", keys: ["→"], hint: "Shift = one second", group: "Transport" },
  { id: "prev-edit", title: "Go to previous edit point", keys: ["↑"], hint: "Nearest clip boundary before the playhead", group: "Transport" },
  { id: "next-edit", title: "Go to next edit point", keys: ["↓"], hint: "Nearest clip boundary after the playhead", group: "Transport" },
  { id: "delete-selection", title: "Delete selection", keys: ["Delete"], hint: "One journal entry; undo restores all", group: "Editing" },
  { id: "split-at-playhead", title: "Split primary clip at playhead", keys: ["S"], hint: "Needs a selected clip under the playhead", group: "Editing" },
  { id: "copy", title: "Copy selection", keys: ["Ctrl", "C"], hint: "Internal clipboard; keeps lanes + offsets", group: "Editing" },
  { id: "cut", title: "Cut selection", keys: ["Ctrl", "X"], hint: "Copy + single-entry delete", group: "Editing" },
  { id: "paste", title: "Paste at playhead", keys: ["Ctrl", "V"], hint: "All-or-nothing when lanes are blocked", group: "Editing" },
  { id: "duplicate", title: "Duplicate selection", keys: ["Ctrl", "D"], hint: "Clones right after the selection end", group: "Editing" },
  { id: "clear-selection", title: "Clear selection", keys: ["Esc"], hint: "Deselects all clips", group: "Selection" },
  { id: "select-all", title: "Select all clips", keys: ["Ctrl", "A"], hint: "Every lane", group: "Selection" },
  { id: "add-marker", title: "Add marker at playhead", keys: ["M"], hint: "Auto-named Marker N", group: "Markers" },
  { id: "prev-marker", title: "Go to previous marker", keys: [";"], hint: "Seeks the playhead", group: "Markers" },
  { id: "next-marker", title: "Go to next marker", keys: ["'"], hint: "Seeks the playhead", group: "Markers" },
  { id: "undo", title: "Undo", keys: ["Ctrl", "Z"], hint: "Coalesced drags undo in one step", group: "History" },
  { id: "redo", title: "Redo", keys: ["Ctrl", "Shift", "Z"], hint: "Ctrl+Y also works", group: "History" },
  { id: "toggle-help", title: "Toggle this shortcut help", keys: ["?"], hint: "Shift + /", group: "Help" },
  { id: "zoom-in", title: "Zoom timeline in", keys: ["+"], hint: "Also Ctrl + = ; palette always works", group: "View" },
  { id: "zoom-out", title: "Zoom timeline out", keys: ["-"], hint: "Also Ctrl + - ; palette always works", group: "View" },
  { id: "zoom-fit", title: "Fit timeline to content", keys: ["Ctrl", "0"], hint: "Zoom to show all clips", group: "View" },
  { id: "toggle-snap", title: "Toggle snapping", keys: [], hint: "Snap checkbox in the Timeline header", group: "View" },
  { id: "add-overlay-track", title: "Add overlay lane", keys: [], hint: "Timeline header button", group: "Editing" },
  { id: "add-audio-track", title: "Add audio lane", keys: [], hint: "Timeline header button", group: "Editing" },
  { id: "export-json", title: "Export project JSON", keys: [], hint: "Header button; backup when saves fail", group: "Workspace" },
  { id: "export-edl", title: "Export edit decision list", keys: [], hint: "Header button", group: "Workspace" },
  { id: "export-mp4", title: "Open MP4 export", keys: [], hint: "Header Export MP4 button", group: "Workspace" },
  { id: "open-palette", title: "Open command palette", keys: ["Ctrl", "K"], hint: "Ctrl/⌘ + K, then type; Esc closes", group: "Help" },
  { id: "open-preferences", title: "Open preferences", keys: ["Ctrl", ","], hint: "Theme, motion, language, editing defaults", group: "Workspace" },
  { id: "layout-edit", title: "Workspace: Edit layout", keys: ["1"], hint: "Browser + preview + inspector", group: "Workspace" },
  { id: "layout-review", title: "Workspace: Review layout", keys: ["2"], hint: "Large preview, minimal side panels", group: "Workspace" },
  { id: "layout-minimal", title: "Workspace: Minimal layout", keys: ["3"], hint: "Timeline-first, panels collapsed", group: "Workspace" },
  { id: "toggle-waveforms", title: "Toggle waveforms", keys: [], hint: "Preferences → show waveforms", group: "View" },
  { id: "ripple-delete", title: "Ripple delete selection", keys: ["Shift", "Delete"], hint: "Deletes and closes the gap", group: "Editing" },
  { id: "ripple-trim-start", title: "Ripple trim start", keys: ["Shift", "["], hint: "Trims start and closes gap", group: "Editing" },
  { id: "ripple-trim-end", title: "Ripple trim end", keys: ["Shift", "]"], hint: "Trims end and closes gap", group: "Editing" },
  { id: "roll-edit", title: "Roll edit", keys: [], hint: "Rolls the edit point between two clips", group: "Editing" },
  { id: "slip-edit", title: "Slip edit", keys: [], hint: "Slips the source within the clip", group: "Editing" },
  { id: "slide-edit", title: "Slide edit", keys: [], hint: "Slides the clip without changing its duration", group: "Editing" },
  { id: "nudge-left", title: "Nudge selection left", keys: ["Alt", "←"], hint: "Move clips earlier by one frame", group: "Editing" },
  { id: "nudge-right", title: "Nudge selection right", keys: ["Alt", "→"], hint: "Move clips later by one frame", group: "Editing" },
  { id: "nudge-up", title: "Nudge selection up", keys: ["Alt", "↑"], hint: "Move clips to track above", group: "Editing" },
  { id: "nudge-down", title: "Nudge selection down", keys: ["Alt", "↓"], hint: "Move clips to track below", group: "Editing" },
  { id: "fit-timeline", title: "Fit timeline to project", keys: ["Shift", "F"], hint: "Zoom to show entire project duration", group: "View" },
  { id: "fit-preview", title: "Fit preview to content", keys: ["F"], hint: "Scale preview to fit viewport", group: "View" },
];

/** Every workflow feature has a documented command (tested). */
export const COMMAND_IDS = new Set(EDITOR_COMMANDS.map((c) => c.id));

export function formatShortcut(keys: string[]): string {
  return keys.join(" + ");
}
