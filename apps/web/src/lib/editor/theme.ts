/**
 * Mission 33 — theme resolution.
 *
 * Mission 24 wrote `document.documentElement.dataset.theme = prefs.theme`
 * but no stylesheet rule ever matched `[data-theme]`, so the Dark preference
 * was a dead control (UI-UX-AUDIT F1). This module is the single place that
 * turns a stored preference into the DOM state the stylesheet reads:
 *
 *   - `.dark` class on <html>  → the dark token block in styles.css
 *   - `data-theme` attribute   → keeps the observable preference for tests
 *   - `data-motion` / `lang`   → motion + language side effects
 *
 * Pure decision function (`resolveThemeState`) so it is unit-testable in Node;
 * `applyDocumentTheme` is the only DOM-touching function and is SSR-safe.
 */

import type { ThemeChoice } from "./preferences.ts";

export type { ThemeChoice };
export type ResolvedTheme = "light" | "dark";

export interface ThemeState {
  /** Value written to `data-theme` (echoes the preference for tests/devtools). */
  attribute: ThemeChoice;
  /** Whether the dark token block must be active. */
  dark: boolean;
}

export function isThemeChoice(value: unknown): value is ThemeChoice {
  return value === "system" || value === "light" || value === "dark";
}

/**
 * Resolve the preference against the OS setting.
 * Unknown preferences fall back to dark: VICUT is a dark-first tool, and a
 * broken preference must never produce an unreadable light surface.
 */
export function resolveThemeState(preference: unknown, systemPrefersDark = true): ThemeState {
  const attribute: ThemeChoice = isThemeChoice(preference) ? preference : "dark";
  const dark = attribute === "dark" || (attribute === "system" && systemPrefersDark);
  return { attribute, dark };
}

/** Read the OS preference without assuming `matchMedia` exists (SSR/tests). */
export function systemPrefersDark(): boolean {
  try {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return true;
    return window.matchMedia("(prefers-color-scheme: dark)").matches;
  } catch {
    return true;
  }
}

/**
 * Apply theme + language + motion to the document. Safe to call during SSR and
 * inside tests (no-ops without a document). Returns the applied state so
 * callers can assert on it.
 */
export function applyDocumentTheme(input: {
  theme: unknown;
  language?: string;
  reducedMotion?: boolean;
}): ThemeState {
  const resolved = resolveThemeState(input.theme, systemPrefersDark());
  try {
    if (typeof document === "undefined") return resolved;
    const root = document.documentElement;
    root.dataset.theme = resolved.attribute;
    root.classList.toggle("dark", resolved.dark);
    root.style.colorScheme = resolved.dark ? "dark" : "light";
    if (input.language) root.lang = input.language;
    if (typeof input.reducedMotion === "boolean") {
      root.dataset.motion = input.reducedMotion ? "reduced" : "full";
    }
  } catch {
    // Private mode / no document — the shell still renders with token defaults.
  }
  return resolved;
}

/**
 * Inline bootstrap snippet: applies the stored theme before first paint so the
 * shell never flashes light. Kept as a string (used by <head> script) and
 * guarded so it is a no-op when storage is unavailable.
 */
export function themeBootstrapScript(storageKey = "vicut.preferences"): string {
  return `(function(){try{var r=document.documentElement;var raw=null;try{raw=window.localStorage.getItem(${JSON.stringify(storageKey)});}catch(e){}
var t='dark';if(raw){try{var p=JSON.parse(raw);if(p&&(p.theme==='light'||p.theme==='dark'||p.theme==='system')){t=p.theme;}}catch(e){}}
var dark=t==='dark'||(t==='system'&&(typeof window.matchMedia!=='function'||window.matchMedia('(prefers-color-scheme: dark)').matches));
r.dataset.theme=t;if(dark){r.classList.add('dark');}r.style.colorScheme=dark?'dark':'light';}catch(e){}})();`;
}