/**
 * Mission 24 — shortcut matching + formatting.
 * Pure (no DOM imports): the editor route feeds real KeyboardEvents in as
 * plain data, and Node tests feed object literals. Keeps the central map in
 * `commands.ts` (single source of truth for ids/titles/keys).
 */
import { EDITOR_COMMANDS, type EditorCommandId } from "./commands.ts";

export interface ShortcutEventLike {
  key: string;
  ctrlKey?: boolean;
  metaKey?: boolean;
  shiftKey?: boolean;
  altKey?: boolean;
}

export interface EditableTargetLike {
  tagName?: string;
  isContentEditable?: boolean;
}

/** Inputs/textareas/selects/contentEditable: single-key shortcuts stay out. */
export function isEditableTarget(target: EditableTargetLike | null | undefined): boolean {
  if (!target) return false;
  const tag = (target.tagName ?? "").toUpperCase();
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return true;
  return target.isContentEditable === true;
}

/** Normalize a KeyboardEvent.key for comparison (" " stays " ", letters lower). */
export function normalizeKey(key: string): string {
  if (key === " ") return " ";
  if (key.length === 1) return key.toLowerCase();
  return key;
}

function chordKey(event: ShortcutEventLike): string {
  const mod = event.ctrlKey === true || event.metaKey === true;
  const shift = event.shiftKey === true;
  const alt = event.altKey === true;
  const key = normalizeKey(event.key);
  if (mod && !alt && !shift) {
    const k = key.toLowerCase();
    if (k === "c") return "mod+c";
    if (k === "x") return "mod+x";
    if (k === "v") return "mod+v";
    if (k === "d") return "mod+d";
    if (k === "a") return "mod+a";
    if (k === "k") return "mod+k";
    if (k === ",") return "mod+,";
    if (k === "z") return "mod+z";
    if (k === "y") return "mod+y";
    if (k === "=" || k === "+") return "mod+plus";
    if (k === "-") return "mod+minus";
    if (k === "0") return "mod+0";
    return "";
  }
  if (mod && shift && !alt) {
    const k = key.toLowerCase();
    if (k === "z") return "mod+shift+z";
    if (k === "f") return "mod+shift+f";
    return "";
  }
  if (alt && !mod && !shift) {
    if (key === "ArrowLeft") return "alt+left";
    if (key === "ArrowRight") return "alt+right";
    if (key === "ArrowUp") return "alt+up";
    if (key === "ArrowDown") return "alt+down";
    return "";
  }
  if (shift && !mod && !alt) {
    if (key === "Delete" || key === "Backspace") return "shift+delete";
    if (key === "[") return "shift+[";
    if (key === "]") return "shift+]";
    if (key.toLowerCase() === "f") return "shift+f";
    if (key === "ArrowLeft") return "shift+left";
    if (key === "ArrowRight") return "shift+right";
    return "";
  }
  if (mod || alt) return "";
  if (key === " ") return "space";
  if (key === "Delete" || key === "Backspace") return "delete";
  if (key === "Escape") return "esc";
  if (key === "?") return "?";
  if (key === "ArrowLeft") return "left";
  if (key === "ArrowRight") return "right";
  if (key === "ArrowUp") return "up";
  if (key === "ArrowDown") return "down";
  const lower = key.toLowerCase();
  if (lower === "s" && !shift) return "s";
  if (lower === "m" && !shift) return "m";
  if (key === ";") return ";";
  if (key === "'") return "'";
  if (key === "+" || key === "=") return "plus";
  if (key === "-") return "minus";
  if (key === "1") return "1";
  if (key === "2") return "2";
  if (key === "3") return "3";
  if (lower === "f") return "f";
  return "";
}

const CHORD_TO_COMMAND: Record<string, EditorCommandId> = {
  space: "play-pause",
  left: "step-back",
  right: "step-forward",
  "shift+left": "step-back",
  "shift+right": "step-forward",
  up: "prev-edit",
  down: "next-edit",
  delete: "delete-selection",
  esc: "clear-selection",
  s: "split-at-playhead",
  "mod+c": "copy",
  "mod+x": "cut",
  "mod+v": "paste",
  "mod+d": "duplicate",
  "mod+a": "select-all",
  m: "add-marker",
  ";": "prev-marker",
  "'": "next-marker",
  "mod+z": "undo",
  "mod+shift+z": "redo",
  "mod+y": "redo",
  "?": "toggle-help",
  plus: "zoom-in",
  minus: "zoom-out",
  "mod+plus": "zoom-in",
  "mod+minus": "zoom-out",
  "mod+0": "zoom-fit",
  "mod+k": "open-palette",
  "mod+,": "open-preferences",
  "1": "layout-edit",
  "2": "layout-review",
  "3": "layout-minimal",
  "alt+left": "nudge-left",
  "alt+right": "nudge-right",
  "alt+up": "nudge-up",
  "alt+down": "nudge-down",
  "shift+delete": "ripple-delete",
  "shift+[": "ripple-trim-start",
  "shift+]": "ripple-trim-end",
  "shift+f": "fit-timeline",
  f: "fit-preview",
};

/**
 * Match a key event (as plain data) to a command id.
 * Returns null for editable targets (callers check `isEditableTarget` first
 * when they want mod-keys like Ctrl+Z to still work — this helper only maps
 * the chord; the route decides input policy).
 */
export function matchShortcut(event: ShortcutEventLike): EditorCommandId | null {
  const chord = chordKey(event);
  if (!chord) return null;
  return CHORD_TO_COMMAND[chord] ?? null;
}

/** Every command id has a stable lookup (palette + help + tests). */
const BY_ID = new Map<EditorCommandId, (typeof EDITOR_COMMANDS)[number]>();
for (const command of EDITOR_COMMANDS) {
  if (!BY_ID.has(command.id)) BY_ID.set(command.id, command);
}

export function getCommand(id: EditorCommandId): (typeof EDITOR_COMMANDS)[number] | undefined {
  return BY_ID.get(id);
}

/** Human-readable shortcut label; palette-only commands show "Palette". */
export function shortcutLabel(id: EditorCommandId): string {
  const command = BY_ID.get(id);
  if (!command) return "";
  if (command.keys.length === 0) return "Palette";
  return command.keys.join(" + ");
}

/** All command ids (full coverage assertion helper). */
export function allCommandIds(): EditorCommandId[] {
  return EDITOR_COMMANDS.map((c) => c.id);
}

/** Detect shortcut conflicts: chords that map to multiple commands. */
export function detectShortcutConflicts(): Record<string, EditorCommandId[]> {
  const chordToCommands: Record<string, EditorCommandId[]> = {};
  for (const [chord, cmd] of Object.entries(CHORD_TO_COMMAND)) {
    if (!chordToCommands[chord]) chordToCommands[chord] = [];
    chordToCommands[chord].push(cmd);
  }
  const conflicts: Record<string, EditorCommandId[]> = {};
  for (const [chord, cmds] of Object.entries(chordToCommands)) {
    if (cmds.length > 1) {
      conflicts[chord] = cmds;
    }
  }
  return conflicts;
}

/** Validate shortcut map against declared commands. */
export function validateShortcutCoverage(): {
  missing: EditorCommandId[];
  unused: string[];
  conflicts: Record<string, EditorCommandId[]>;
} {
  const declaredIds = new Set(EDITOR_COMMANDS.map((c) => c.id));
  const mappedIds = new Set(Object.values(CHORD_TO_COMMAND));
  const missing = [...declaredIds].filter((id) => !mappedIds.has(id) && EDITOR_COMMANDS.find((c) => c.id === id)?.keys.length);
  const unused = Object.keys(CHORD_TO_COMMAND).filter((chord) => {
    const cmd = CHORD_TO_COMMAND[chord];
    return !declaredIds.has(cmd);
  });
  return {
    missing,
    unused,
    conflicts: detectShortcutConflicts(),
  };
}
