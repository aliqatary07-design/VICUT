/**
 * Mission 24 — localization foundation (English-first, extensible).
 * Pure dictionary + `t()` interpolation. Only `en` ships today; every other
 * locale falls back to English so the UI never renders a blank string. The
 * key namespace is flat (`section.key`) to keep the zero-dep verify script
 * simple; a nested ICU-style system would be overkill before translators
 * exist.
 */

export type Locale = "en";

export const DEFAULT_LOCALE: Locale = "en";
export const SUPPORTED_LOCALES: readonly Locale[] = ["en"] as const;

const EN: Record<string, string> = {
  "app.tagline": "Free open-source video editor",
  "palette.title": "Command palette",
  "palette.placeholder": "Type a command… (? for help)",
  "palette.empty": "No matching commands.",
  "palette.hint": "↑↓ to move · Enter to run · Esc to close",
  "prefs.title": "Preferences",
  "prefs.theme": "Theme",
  "prefs.motion": "Motion",
  "prefs.language": "Language",
  "prefs.snap": "Snap clips by default",
  "prefs.zoom": "Default zoom (px/s)",
  "prefs.waveforms": "Show audio waveforms",
  "prefs.autosave": "Autosave to this browser",
  "prefs.autosaveDelay": "Autosave delay (ms)",
  "prefs.confirmDelete": "Confirm before deleting clips",
  "prefs.close": "Close preferences",
  "prefs.saved": "Preferences saved in this browser.",
  "layout.label": "Workspace",
  "layout.edit": "Edit",
  "layout.review": "Review",
  "layout.minimal": "Minimal",
  "save.saved": "Saved",
  "save.saving": "Saving…",
  "save.error": "Save failed",
  "save.offline": "Offline — will retry",
  "save.disabled": "Autosave off",
  "save.retry": "Retry save",
  "save.backup": "Back up as JSON",
  "error.panelTitle": "This panel hit a problem",
  "error.panelHint": "Your project is safe — only this panel stopped.",
  "error.retry": "Retry panel",
  "error.copy": "Copy details",
  "error.copied": "Error details copied.",
  "empty.timelineTitle": "Timeline is empty",
  "empty.timelineHint": "Import media in the Browser, then Place at playhead — or press 1 for the Edit layout.",
  "empty.binTitle": "No media yet",
  "empty.binHint": "Import video, image, or audio to start cutting.",
  "a11y.skip": "Skip to timeline",
  "help.title": "Keyboard shortcuts",
  "help.close": "Close (Esc)",
};

export const STRINGS: Record<Locale, Record<string, string>> = {
  en: EN,
};

export function isSupportedLocale(value: unknown): value is Locale {
  return value === "en";
}

export function normalizeLocale(value: unknown): Locale {
  return isSupportedLocale(value) ? value : DEFAULT_LOCALE;
}

export function listLocales(): Array<{ id: Locale; label: string }> {
  return [{ id: "en", label: "English" }];
}

/** Translate a key; unknown locales/keys fall back to English, then the key. */
export function t(key: string, vars?: Record<string, string | number>, locale?: unknown): string {
  const active = normalizeLocale(locale);
  const table = STRINGS[active] ?? STRINGS.en;
  const template = table[key] ?? STRINGS.en[key] ?? key;
  if (!vars) return template;
  let out = template;
  for (const [name, value] of Object.entries(vars)) {
    out = out.split(`{${name}}`).join(String(value));
  }
  return out;
}

/** True when a key has no translation (used to catch blank UI in tests). */
export function isMissing(key: string, locale?: unknown): boolean {
  const active = normalizeLocale(locale);
  const table = STRINGS[active] ?? {};
  return !(key in table) && !(key in STRINGS.en);
}

/** All keys (palette/prefs/save/error/empty/a11y namespaces stay covered). */
export function allStringKeys(): string[] {
  return Object.keys(STRINGS.en);
}
