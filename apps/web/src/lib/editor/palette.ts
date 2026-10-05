/**
 * Mission 24 — command-palette registry + search.
 * Pure: a static command list (ids reference `commands.ts` shortcut ids by
 * string so there is no import cycle) plus a deterministic ranked search.
 * The React palette renders these; Node tests + the verify script pin the
 * ranking and the coverage (every shortcut id is reachable).
 */
import { EDITOR_COMMANDS } from "./commands.ts";

export interface PaletteCommand {
  /** Stable action id handled by the editor route (e.g. "play-pause"). */
  id: string;
  title: string;
  group: string;
  hint: string;
  keywords: string;
  /** Shortcut id in `commands.ts` (display only; undefined = no key). */
  shortcutId?: string;
}

function entry(
  id: string,
  title: string,
  group: string,
  hint: string,
  keywords: string,
  shortcutId?: string,
): PaletteCommand {
  return { id, title, group, hint, keywords, shortcutId };
}

export const PALETTE_COMMANDS: readonly PaletteCommand[] = [
  entry("open-palette", "Open command palette", "Help", "Ctrl/⌘ + K, then type; Esc closes", "palette command search help", "open-palette"),
  entry("play-pause", "Play / pause", "Transport", "Restarts from 0 at the very end", "play pause space transport", "play-pause"),
  entry("step-back", "Step one frame back", "Transport", "Shift = one second", "frame back left previous", "step-back"),
  entry("step-forward", "Step one frame forward", "Transport", "Shift = one second", "frame forward right next", "step-forward"),
  entry("prev-edit", "Go to previous edit point", "Transport", "Nearest clip boundary before the playhead", "edit point previous up cut boundary", "prev-edit"),
  entry("next-edit", "Go to next edit point", "Transport", "Nearest clip boundary after the playhead", "edit point next down cut boundary", "next-edit"),
  entry("split-at-playhead", "Split clip at playhead", "Editing", "Needs a selected clip under the playhead", "split cut blade divide", "split-at-playhead"),
  entry("copy", "Copy selection", "Editing", "Internal clipboard; keeps lanes + offsets", "copy clipboard", "copy"),
  entry("cut", "Cut selection", "Editing", "Copy + single-entry delete", "cut clipboard remove", "cut"),
  entry("paste", "Paste at playhead", "Editing", "All-or-nothing when lanes are blocked", "paste clipboard insert", "paste"),
  entry("duplicate", "Duplicate selection", "Editing", "Clones right after the selection end", "duplicate clone copy", "duplicate"),
  entry("delete-selection", "Delete selection", "Editing", "One journal entry; undo restores all", "delete remove trash backspace", "delete-selection"),
  entry("select-all", "Select all clips", "Selection", "Every lane", "select all", "select-all"),
  entry("clear-selection", "Clear selection", "Selection", "Deselects all clips", "deselect clear escape", "clear-selection"),
  entry("add-marker", "Add marker at playhead", "Markers", "Auto-named Marker N", "marker flag chapter", "add-marker"),
  entry("prev-marker", "Go to previous marker", "Markers", "Seeks the playhead", "marker previous", "prev-marker"),
  entry("next-marker", "Go to next marker", "Markers", "Seeks the playhead", "marker next", "next-marker"),
  entry("undo", "Undo", "History", "Coalesced drags undo in one step", "undo revert", "undo"),
  entry("redo", "Redo", "History", "Ctrl+Y also works", "redo repeat", "redo"),
  entry("zoom-in", "Zoom timeline in", "View", "Timeline header + / − controls", "zoom in larger", "zoom-in"),
  entry("zoom-out", "Zoom timeline out", "View", "Timeline header + / − controls", "zoom out smaller", "zoom-out"),
  entry("zoom-fit", "Fit timeline to content", "View", "Zoom to show all clips", "zoom fit content all", "zoom-fit"),
  entry("toggle-snap", "Toggle snapping", "View", "Snap checkbox in the Timeline header", "snap magnet grid", "toggle-snap"),
  entry("toggle-waveforms", "Toggle waveforms", "View", "Preferences → show waveforms", "waveform audio peaks", "toggle-waveforms"),
  entry("add-overlay-track", "Add overlay lane", "Editing", "Timeline header button", "track lane overlay video add", "add-overlay-track"),
  entry("add-audio-track", "Add audio lane", "Editing", "Timeline header button", "track lane audio add music", "add-audio-track"),
  entry("export-json", "Export project JSON", "Workspace", "Header button; backup when saves fail", "export json backup download", "export-json"),
  entry("export-edl", "Export edit decision list", "Workspace", "Header button", "export edl list text", "export-edl"),
  entry("export-mp4", "Open MP4 export", "Workspace", "Header Export MP4 button", "export mp4 video render", "export-mp4"),
  entry("open-preferences", "Open preferences", "Workspace", "Theme, motion, language, editing defaults", "preferences settings options theme", "open-preferences"),
  entry("layout-edit", "Workspace: Edit layout", "Workspace", "Browser + preview + inspector", "layout edit workspace panels", "layout-edit"),
  entry("layout-review", "Workspace: Review layout", "Workspace", "Large preview, minimal side panels", "layout review workspace preview", "layout-review"),
  entry("layout-minimal", "Workspace: Minimal layout", "Workspace", "Timeline-first, panels collapsed", "layout minimal workspace timeline", "layout-minimal"),
  entry("toggle-help", "Toggle shortcut help", "Help", "Shift + /", "help shortcuts keys cheatsheet", "toggle-help"),
  entry("ripple-delete", "Ripple delete selection", "Editing", "Deletes and closes the gap", "ripple delete remove gap shift", "ripple-delete"),
  entry("ripple-trim-start", "Ripple trim start", "Editing", "Trims start and closes gap", "ripple trim start head shift", "ripple-trim-start"),
  entry("ripple-trim-end", "Ripple trim end", "Editing", "Trims end and closes gap", "ripple trim end tail shift", "ripple-trim-end"),
  entry("roll-edit", "Roll edit", "Editing", "Rolls the edit point between two clips", "roll edit boundary trim", "roll-edit"),
  entry("slip-edit", "Slip edit", "Editing", "Slips the source within the clip", "slip source offset move", "slip-edit"),
  entry("slide-edit", "Slide edit", "Editing", "Slides the clip without changing its duration", "slide move position shift", "slide-edit"),
  entry("nudge-left", "Nudge selection left", "Editing", "Move clips earlier by one frame", "nudge move left frame earlier", "nudge-left"),
  entry("nudge-right", "Nudge selection right", "Editing", "Move clips later by one frame", "nudge move right frame later", "nudge-right"),
  entry("nudge-up", "Nudge selection up", "Editing", "Move clips to track above", "nudge move up track above", "nudge-up"),
  entry("nudge-down", "Nudge selection down", "Editing", "Move clips to track below", "nudge move down track below", "nudge-down"),
  entry("fit-timeline", "Fit timeline to project", "View", "Zoom to show entire project duration", "fit timeline zoom project duration", "fit-timeline"),
  entry("fit-preview", "Fit preview to content", "View", "Scale preview to fit viewport", "fit preview scale viewport", "fit-preview"),
];

function score(command: PaletteCommand, query: string): number {
  const q = query.trim().toLowerCase();
  if (q === "") return 1;
  const title = command.title.toLowerCase();
  const id = command.id.toLowerCase();
  const keywords = command.keywords.toLowerCase();
  const group = command.group.toLowerCase();
  if (title === q || id === q) return 100;
  if (title.startsWith(q)) return 80;
  if (id.startsWith(q)) return 70;
  const words = title.split(/[\s/]+/);
  if (words.some((w) => w.startsWith(q))) return 60;
  if (title.includes(q)) return 50;
  if (keywords.includes(q)) return 30;
  if (group.includes(q)) return 20;
  // Subsequence fallback (e.g. "spl" → "split"): weak but useful.
  let qi = 0;
  for (let i = 0; i < title.length && qi < q.length; i++) {
    if (title[i] === q[qi]) qi++;
  }
  if (qi === q.length) return 10;
  return 0;
}

/** Ranked search (stable: score desc, then title asc). Empty query = all. */
export function searchPalette(query: string, commands: readonly PaletteCommand[] = PALETTE_COMMANDS): PaletteCommand[] {
  const q = query.trim().toLowerCase();
  if (q === "") return [...commands];
  return commands
    .map((command, index) => ({ command, rank: score(command, q), index }))
    .filter((row) => row.rank > 0)
    .sort((a, b) => b.rank - a.rank || a.command.title.localeCompare(b.command.title) || a.index - b.index)
    .map((row) => row.command);
}

export function filterPaletteByGroup(
  group: string,
  commands: readonly PaletteCommand[] = PALETTE_COMMANDS,
): PaletteCommand[] {
  return commands.filter((c) => c.group === group);
}

export function paletteGroups(commands: readonly PaletteCommand[] = PALETTE_COMMANDS): string[] {
  const seen: string[] = [];
  for (const c of commands) {
    if (!seen.includes(c.group)) seen.push(c.group);
  }
  return seen;
}

/** Every shortcut id must be reachable from the palette (tested). */
export function paletteCoversShortcutIds(): string[] {
  const shortcutIds = new Set(EDITOR_COMMANDS.map((c) => c.id));
  const paletteIds = new Set(PALETTE_COMMANDS.map((c) => c.id));
  return [...shortcutIds].filter((id) => !paletteIds.has(id));
}
