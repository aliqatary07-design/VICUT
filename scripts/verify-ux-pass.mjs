/**
 * Mission 24 UX-pass verification — runs with plain Node 26, zero npm deps.
 *
 * Usage (from repo root):
 *   node scripts/verify-ux-pass.mjs
 *
 * Covers the 12 Mission 24 goals at the pure-logic layer (the React shell in
 * `apps/web/src/components/editor/` is exercised by `tsc` + `vite build`):
 * 1. command palette registry + search, 2. context-menu parity is implied by
 * palette coverage (menus mirror palette actions), 3. tooltips via shortcut
 * labels, 4. resizable panel clamping, 5. workspace layouts, 6. preferences,
 * 7. full shortcut coverage + matching, 8. autosave/recovery status model,
 * 9/10. error boundaries + user-friendly errors (pure mapping), 11. a11y
 * helpers (editable-target detection, live announcements), 12. i18n fallback.
 */
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..");
const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;
const componentPath = (file) => join(root, "apps/web/src/components/editor", file);

const commandsApi = await import(editorUrl("commands.ts"));
const shortcutsApi = await import(editorUrl("shortcuts.ts"));
const workspaceApi = await import(editorUrl("workspace.ts"));
const prefsApi = await import(editorUrl("preferences.ts"));
const i18nApi = await import(editorUrl("i18n.ts"));
const recoveryApi = await import(editorUrl("recovery.ts"));
const errorsApi = await import(editorUrl("user-errors.ts"));
const paletteApi = await import(editorUrl("palette.ts"));

let passed = 0;
async function check(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

await check("command map has full Mission 24 coverage", async () => {
  const ids = new Set(commandsApi.EDITOR_COMMANDS.map((c) => c.id));
  for (const required of [
    "play-pause", "step-back", "step-forward", "prev-edit", "next-edit",
    "delete-selection", "clear-selection", "select-all", "split-at-playhead",
    "copy", "cut", "paste", "duplicate", "add-marker", "prev-marker",
    "next-marker", "undo", "redo", "toggle-help", "zoom-in", "zoom-out",
    "toggle-snap", "add-overlay-track", "add-audio-track", "export-json",
    "export-edl", "export-mp4", "open-palette", "open-preferences",
    "layout-edit", "layout-review", "layout-minimal", "toggle-waveforms",
  ]) {
    assert.ok(ids.has(required), `missing command ${required}`);
  }
  assert.equal(commandsApi.EDITOR_COMMANDS.length, ids.size, "duplicate command ids");
  const groups = new Set(commandsApi.EDITOR_COMMANDS.map((c) => c.group));
  for (const g of ["Transport", "Editing", "Selection", "Markers", "History", "View", "Workspace", "Help"]) {
    assert.ok(groups.has(g), `missing group ${g}`);
  }
});

await check("shortcuts match chords mod-agnostically", async () => {
  assert.equal(shortcutsApi.matchShortcut({ key: " ", ctrlKey: false }), "play-pause");
  assert.equal(shortcutsApi.matchShortcut({ key: "c", ctrlKey: true }), "copy");
  assert.equal(shortcutsApi.matchShortcut({ key: "C", metaKey: true }), "copy");
  assert.equal(shortcutsApi.matchShortcut({ key: "z", ctrlKey: true }), "undo");
  assert.equal(shortcutsApi.matchShortcut({ key: "Z", ctrlKey: true, shiftKey: true }), "redo");
  assert.equal(shortcutsApi.matchShortcut({ key: "k", ctrlKey: true }), "open-palette");
  assert.equal(shortcutsApi.matchShortcut({ key: ",", ctrlKey: true }), "open-preferences");
  assert.equal(shortcutsApi.matchShortcut({ key: "1" }), "layout-edit");
  assert.equal(shortcutsApi.matchShortcut({ key: "F1" }), null);
  assert.equal(shortcutsApi.isEditableTarget({ tagName: "INPUT" }), true);
  assert.equal(shortcutsApi.isEditableTarget({ tagName: "DIV" }), false);
  assert.ok(shortcutsApi.shortcutLabel("copy").includes("C"));
  assert.equal(shortcutsApi.shortcutLabel("toggle-snap"), "Palette");
});

await check("palette covers every shortcut and ranks", async () => {
  assert.deepEqual(paletteApi.paletteCoversShortcutIds(), []);
  assert.ok(paletteApi.PALETTE_COMMANDS.length >= commandsApi.EDITOR_COMMANDS.length);
  assert.equal(paletteApi.searchPalette("split")[0]?.id, "split-at-playhead");
  assert.equal(paletteApi.searchPalette("mp4")[0]?.id, "export-mp4");
  assert.deepEqual(paletteApi.searchPalette("zzz-no-match"), []);
  assert.ok(paletteApi.searchPalette("")[0]);
});

await check("workspace layouts + sizes clamp", async () => {
  assert.equal(workspaceApi.resolveLayout("review").id, "review");
  assert.equal(workspaceApi.resolveLayout("bogus").id, "edit");
  assert.equal(workspaceApi.parseStoredLayout('"minimal"'), "minimal");
  assert.equal(workspaceApi.parseStoredLayout("bogus"), "edit");
  assert.deepEqual(workspaceApi.listLayouts().map((l) => l.id), ["edit", "review", "minimal"]);
  assert.ok(workspaceApi.parseStoredSizes('{"leftPx":9999}').leftPx <= 480);
  assert.deepEqual(workspaceApi.parseStoredSizes("garbage"), workspaceApi.DEFAULT_PANEL_SIZES);
});

await check("preferences merge, persist, and motion", async () => {
  assert.equal(prefsApi.mergePreferences({ theme: "dark" }).theme, "dark");
  assert.equal(prefsApi.mergePreferences({ theme: "nope" }).theme, prefsApi.DEFAULT_PREFERENCES.theme);
  assert.deepEqual(prefsApi.parsePreferences("bogus"), prefsApi.DEFAULT_PREFERENCES);
  const store = new Map();
  const mem = { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => void store.set(k, v) };
  prefsApi.savePreferences({ ...prefsApi.DEFAULT_PREFERENCES, theme: "dark" }, mem);
  assert.equal(prefsApi.loadPreferences(mem).theme, "dark");
  assert.equal(prefsApi.shouldReduceMotion({ ...prefsApi.DEFAULT_PREFERENCES, motion: "reduced" }, false), true);
  assert.equal(prefsApi.shouldReduceMotion({ ...prefsApi.DEFAULT_PREFERENCES, motion: "full" }, true), false);
});

await check("i18n never renders blank (fallback to English)", async () => {
  assert.equal(i18nApi.t("palette.title", undefined, "en"), "Command palette");
  assert.equal(i18nApi.t("palette.title", undefined, "fr"), "Command palette");
  assert.ok(i18nApi.allStringKeys().length > 20);
  assert.equal(i18nApi.isMissing("palette.title"), false);
});

await check("recovery status describes + plans restore", async () => {
  assert.equal(recoveryApi.describeSaveStatus({ kind: "saved" }).tone, "ok");
  assert.equal(recoveryApi.describeSaveStatus({ kind: "error", message: "x" }).showBackup, true);
  assert.equal(recoveryApi.describeSaveStatus({ kind: "disabled" }).showBackup, true);
  assert.ok(recoveryApi.saveAnnouncement({ kind: "saving" }).length > 0);
  assert.equal(recoveryApi.planRecovery("corrupt", true).showRestore, true);
  assert.equal(recoveryApi.planRecovery("missing", true).showRestore, false);
});

await check("user errors are friendly, never stack traces", async () => {
  assert.equal(errorsApi.toUserError(new Error("quota exceeded")).code, "STORAGE_FULL");
  assert.match(errorsApi.toUserError(new Error("clip overlap")).title, /overlap/i);
  assert.ok(errorsApi.userErrorMessage("boom").length > 0);
});

await check("React shell files exist (palette, menus, prefs, workspace, safety)", async () => {
  for (const file of [
    "CommandPalette.tsx",
    "EditorContextMenus.tsx",
    "Hint.tsx",
    // Mission 33 moved EditorWorkspace.tsx → shell/EditorShell.tsx + docks.
    "shell/EditorShell.tsx",
    "shell/Toolbar.tsx",
    "shell/TimelineDock.tsx",
    "PreferencesDialog.tsx",
    "SaveStatus.tsx",
    "ErrorBoundary.tsx",
    "FriendlyError.tsx",
    "LiveRegion.tsx",
    "usePreferences.ts",
  ]) {
    assert.ok(existsSync(componentPath(file)), `missing component ${file}`);
  }
  assert.ok(existsSync(join(root, "apps/web/src/lib/editor/shortcuts.ts")));
  assert.ok(existsSync(join(root, "apps/web/src/lib/editor/workspace.ts")));
  assert.ok(existsSync(join(root, "apps/web/src/lib/editor/preferences.ts")));
  assert.ok(existsSync(join(root, "apps/web/src/lib/editor/i18n.ts")));
  assert.ok(existsSync(join(root, "apps/web/src/lib/editor/recovery.ts")));
  assert.ok(existsSync(join(root, "apps/web/src/lib/editor/user-errors.ts")));
  assert.ok(existsSync(join(root, "apps/web/src/lib/editor/palette.ts")));
});

console.log(`\nUX pass OK — ${passed} checks passed.`);
