/**
 * Mission 24 — preferences (theme, motion, language, editing defaults).
 * Pure + storage-agnostic: validation/merge work on plain objects, and the
 * load/save helpers accept an injectable string store so Node tests don't
 * need localStorage. The browser shell passes localStorage; Node falls back
 * to an in-memory Map (same pattern as `persistence.ts`).
 */

export type ThemeChoice = "system" | "light" | "dark";
export type MotionChoice = "system" | "full" | "reduced";
export type LocaleChoice = "en";

export interface Preferences {
  theme: ThemeChoice;
  motion: MotionChoice;
  language: LocaleChoice;
  snapDefault: boolean;
  zoomDefault: number;
  showWaveforms: boolean;
  autosave: boolean;
  autosaveDelayMs: number;
  confirmDelete: boolean;
}

/**
 * Mission 33 — the editor is a dark-first tool, so the default theme is `dark`
 * rather than `system`. `resolveThemeState` still honours an explicit
 * `system` preference, and the marketing landing page can opt out via
 * `[data-theme='light']` in styles.css.
 */
export const DEFAULT_PREFERENCES: Preferences = {
  theme: "dark",
  motion: "system",
  language: "en",
  snapDefault: true,
  zoomDefault: 80,
  showWaveforms: true,
  autosave: true,
  autosaveDelayMs: 800,
  confirmDelete: false,
};

export const PREFERENCES_STORAGE_KEY = "vicut.preferences.v1";

const ZOOM_MIN = 8;
const ZOOM_MAX = 800;
const AUTOSAVE_MIN_MS = 200;
const AUTOSAVE_MAX_MS = 10_000;

function isTheme(value: unknown): value is ThemeChoice {
  return value === "system" || value === "light" || value === "dark";
}

function isMotion(value: unknown): value is MotionChoice {
  return value === "system" || value === "full" || value === "reduced";
}

function isLocale(value: unknown): value is LocaleChoice {
  return value === "en";
}

function clampFinite(value: unknown, min: number, max: number, fallback: number): number {
  if (typeof value !== "number" || !Number.isFinite(value)) return fallback;
  return Math.min(max, Math.max(min, Math.round(value)));
}

/** Merge a partial patch over defaults; unknown/invalid fields fall back. */
export function mergePreferences(patch: Partial<Preferences> | null | undefined): Preferences {
  if (!patch || typeof patch !== "object") return { ...DEFAULT_PREFERENCES };
  return {
    theme: isTheme(patch.theme) ? patch.theme : DEFAULT_PREFERENCES.theme,
    motion: isMotion(patch.motion) ? patch.motion : DEFAULT_PREFERENCES.motion,
    language: isLocale(patch.language) ? patch.language : DEFAULT_PREFERENCES.language,
    snapDefault: typeof patch.snapDefault === "boolean" ? patch.snapDefault : DEFAULT_PREFERENCES.snapDefault,
    zoomDefault: clampFinite(patch.zoomDefault, ZOOM_MIN, ZOOM_MAX, DEFAULT_PREFERENCES.zoomDefault),
    showWaveforms:
      typeof patch.showWaveforms === "boolean" ? patch.showWaveforms : DEFAULT_PREFERENCES.showWaveforms,
    autosave: typeof patch.autosave === "boolean" ? patch.autosave : DEFAULT_PREFERENCES.autosave,
    autosaveDelayMs: clampFinite(
      patch.autosaveDelayMs,
      AUTOSAVE_MIN_MS,
      AUTOSAVE_MAX_MS,
      DEFAULT_PREFERENCES.autosaveDelayMs,
    ),
    confirmDelete:
      typeof patch.confirmDelete === "boolean" ? patch.confirmDelete : DEFAULT_PREFERENCES.confirmDelete,
  };
}

/** Parse stored JSON (unknown shape) into valid preferences. Never throws. */
export function parsePreferences(raw: string | null | undefined): Preferences {
  if (typeof raw !== "string" || raw.trim() === "") return { ...DEFAULT_PREFERENCES };
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) return { ...DEFAULT_PREFERENCES };
    return mergePreferences(parsed as Partial<Preferences>);
  } catch {
    return { ...DEFAULT_PREFERENCES };
  }
}

export function serializePreferences(prefs: Preferences): string {
  return JSON.stringify(mergePreferences(prefs));
}

/** Minimal string-store surface (localStorage-compatible subset). */
export interface StringStore {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

const memoryStores = new Map<string, Map<string, string>>();

function memoryStore(namespace: string): StringStore {
  let bucket = memoryStores.get(namespace);
  if (!bucket) {
    bucket = new Map();
    memoryStores.set(namespace, bucket);
  }
  const map = bucket;
  return {
    getItem: (key: string) => map.get(key) ?? null,
    setItem: (key: string, value: string) => {
      map.set(key, value);
    },
  };
}

function browserStore(): StringStore | null {
  try {
    const ls = (globalThis as unknown as { localStorage?: StringStore }).localStorage;
    if (ls && typeof ls.getItem === "function" && typeof ls.setItem === "function") return ls;
    return null;
  } catch {
    return null;
  }
}

/** Load preferences: explicit store wins, else browser, else memory. */
export function loadPreferences(store?: StringStore | null, key = PREFERENCES_STORAGE_KEY): Preferences {
  const active = store ?? browserStore() ?? memoryStore(key);
  try {
    return parsePreferences(active.getItem(key));
  } catch {
    return { ...DEFAULT_PREFERENCES };
  }
}

/** Save preferences (best-effort; quota failures are swallowed by design). */
export function savePreferences(prefs: Preferences, store?: StringStore | null, key = PREFERENCES_STORAGE_KEY): void {
  const active = store ?? browserStore() ?? memoryStore(key);
  try {
    active.setItem(key, serializePreferences(prefs));
  } catch {
    // Best-effort: preferences must never break editing.
  }
}

/** Test hook: clear the in-memory fallback bucket. */
export function __resetPreferencesMemoryForTests(): void {
  memoryStores.clear();
}

/** Resolve whether animations should be reduced (system + explicit). */
export function shouldReduceMotion(
  prefs: Preferences,
  systemPrefersReduced: boolean,
): boolean {
  if (prefs.motion === "reduced") return true;
  if (prefs.motion === "full") return false;
  return systemPrefersReduced;
}
