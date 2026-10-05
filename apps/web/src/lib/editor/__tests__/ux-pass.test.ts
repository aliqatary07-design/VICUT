import { describe, expect, it } from "vitest";
import { EDITOR_COMMANDS } from "../commands.ts";
import { isEditableTarget, matchShortcut, normalizeKey, shortcutLabel } from "../shortcuts.ts";
import { clampPanelSizes, DEFAULT_PANEL_SIZES, parseStoredLayout, parseStoredSizes, resolveLayout } from "../workspace.ts";
import { DEFAULT_PREFERENCES, mergePreferences, parsePreferences, shouldReduceMotion } from "../preferences.ts";
import { allStringKeys, isMissing, normalizeLocale, t } from "../i18n.ts";
import { describeSaveStatus, planRecovery, saveAnnouncement } from "../recovery.ts";
import { toUserError } from "../user-errors.ts";
import { PALETTE_COMMANDS, paletteCoversShortcutIds, searchPalette } from "../palette.ts";

describe("mission 24 ux foundations", () => {
  it("shortcut map has full coverage with no duplicates", () => {
    const ids = EDITOR_COMMANDS.map((c) => c.id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const required of [
      "play-pause", "step-back", "step-forward", "prev-edit", "next-edit",
      "delete-selection", "clear-selection", "select-all", "split-at-playhead",
      "copy", "cut", "paste", "duplicate", "add-marker", "prev-marker",
      "next-marker", "undo", "redo", "toggle-help", "zoom-in", "zoom-out",
      "toggle-snap", "add-overlay-track", "add-audio-track", "export-json",
      "export-edl", "export-mp4", "open-palette", "open-preferences",
      "layout-edit", "layout-review", "layout-minimal", "toggle-waveforms",
    ] as const) {
      expect(ids).toContain(required);
    }
    expect(EDITOR_COMMANDS.every((c) => c.title.length > 0 && c.hint.length > 0)).toBe(true);
  });

  it("matches keyboard chords (mod-agnostic, shift-aware)", () => {
    expect(matchShortcut({ key: " ", ctrlKey: false })).toBe("play-pause");
    expect(matchShortcut({ key: "c", ctrlKey: true })).toBe("copy");
    expect(matchShortcut({ key: "C", metaKey: true })).toBe("copy");
    expect(matchShortcut({ key: "z", ctrlKey: true })).toBe("undo");
    expect(matchShortcut({ key: "Z", ctrlKey: true, shiftKey: true })).toBe("redo");
    expect(matchShortcut({ key: "y", ctrlKey: true })).toBe("redo");
    expect(matchShortcut({ key: "k", ctrlKey: true })).toBe("open-palette");
    expect(matchShortcut({ key: ",", ctrlKey: true })).toBe("open-preferences");
    expect(matchShortcut({ key: "ArrowLeft" })).toBe("step-back");
    expect(matchShortcut({ key: "1" })).toBe("layout-edit");
    expect(matchShortcut({ key: "a", altKey: true })).toBeNull();
    expect(matchShortcut({ key: "F1" })).toBeNull();
    expect(normalizeKey("A")).toBe("a");
    expect(shortcutLabel("copy")).toContain("C");
    expect(shortcutLabel("toggle-snap")).toBe("Palette");
  });

  it("detects editable targets", () => {
    expect(isEditableTarget({ tagName: "INPUT" })).toBe(true);
    expect(isEditableTarget({ tagName: "textarea" })).toBe(true);
    expect(isEditableTarget({ tagName: "DIV", isContentEditable: true })).toBe(true);
    expect(isEditableTarget({ tagName: "DIV" })).toBe(false);
    expect(isEditableTarget(null)).toBe(false);
  });

  it("workspace layouts resolve + sizes clamp", () => {
    expect(resolveLayout("review").id).toBe("review");
    expect(resolveLayout("nope").id).toBe("edit");
    expect(parseStoredLayout('"review"')).toBe("review");
    expect(parseStoredLayout("bogus")).toBe("edit");
    expect(parseStoredSizes('{"leftPx":9999}').leftPx).toBeLessThanOrEqual(480);
    expect(parseStoredSizes("garbage")).toEqual(DEFAULT_PANEL_SIZES);
    expect(clampPanelSizes({ leftPx: 10 }).leftPx).toBe(180);
  });

  it("preferences merge + motion resolution", () => {
    // Mission 33 flipped the default theme to dark (dark-first editor); merging
    // an explicit choice must still win.
    expect(DEFAULT_PREFERENCES.theme).toBe("dark");
    expect(mergePreferences({ theme: "light" }).theme).toBe("light");
    expect(mergePreferences({ theme: "dark" }).theme).toBe("dark");
    expect(mergePreferences({ theme: "nope" as never }).theme).toBe(DEFAULT_PREFERENCES.theme);
    expect(parsePreferences("bogus")).toEqual(DEFAULT_PREFERENCES);
    expect(shouldReduceMotion({ ...DEFAULT_PREFERENCES, motion: "reduced" }, false)).toBe(true);
    expect(shouldReduceMotion({ ...DEFAULT_PREFERENCES, motion: "full" }, true)).toBe(false);
    expect(shouldReduceMotion({ ...DEFAULT_PREFERENCES, motion: "system" }, true)).toBe(true);
  });

  it("i18n falls back to English, never blank", () => {
    expect(t("palette.title", undefined, "en")).toBe("Command palette");
    expect(t("palette.title", undefined, "fr" as never)).toBe("Command palette");
    expect(t("missing.key.xyz")).toBe("missing.key.xyz");
    expect(isMissing("palette.title")).toBe(false);
    expect(isMissing("missing.key.xyz")).toBe(true);
    expect(normalizeLocale("xx")).toBe("en");
    expect(allStringKeys().length).toBeGreaterThan(20);
  });

  it("save status describes + announces", () => {
    expect(describeSaveStatus({ kind: "saved" }).tone).toBe("ok");
    expect(describeSaveStatus({ kind: "error", message: "boom" }).showBackup).toBe(true);
    expect(saveAnnouncement({ kind: "saving" })).toBe("Saving…");
    expect(planRecovery("corrupt", true).showRestore).toBe(true);
    expect(planRecovery("missing", true).showRestore).toBe(false);
  });

  it("user errors are friendly", () => {
    expect(toUserError(new Error("quota exceeded")).code).toBe("STORAGE_FULL");
    expect(toUserError(new Error("clip overlap")).title).toMatch(/overlap/i);
    expect(toUserError("boom").title.length).toBeGreaterThan(0);
  });

  it("palette covers every shortcut and ranks intuitively", () => {
    expect(paletteCoversShortcutIds()).toEqual([]);
    expect(PALETTE_COMMANDS.length).toBeGreaterThanOrEqual(EDITOR_COMMANDS.length);
    expect(searchPalette("")[0]).toBeDefined();
    expect(searchPalette("split")[0]?.id).toBe("split-at-playhead");
    expect(searchPalette("mp4")[0]?.id).toBe("export-mp4");
    expect(searchPalette("zzz-no-match")).toEqual([]);
  });
});
