import { useEffect, useState } from "react";
import {
  applyDocumentTheme,
  loadPreferences,
  savePreferences,
  shouldReduceMotion,
  type Preferences,
} from "#/lib/editor/index.ts";

/**
 * Mission 33 — preferences hook (theme/motion/language/editing defaults).
 * Loads once (localStorage or memory fallback), persists on change, and applies
 * the DOM side effects through `applyDocumentTheme` so the **dark** preference
 * actually paints the dark token block (Mission 24 wrote a `data-theme`
 * attribute that no stylesheet rule read — see UI-UX-AUDIT F1).
 * Components read `prefs` directly; the editor route owns the single instance
 * and passes it down so panels never diverge.
 */
export function usePreferences(): {
  prefs: Preferences;
  setPrefs: (patch: Partial<Preferences>) => void;
} {
  const [prefs, setPrefsState] = useState<Preferences>(() => {
    try {
      return loadPreferences();
    } catch {
      return {
        theme: "dark",
        motion: "system",
        language: "en",
        snapDefault: true,
        zoomDefault: 80,
        showWaveforms: true,
        autosave: true,
        autosaveDelayMs: 800,
        confirmDelete: false,
      } satisfies Preferences;
    }
  });

  useEffect(() => {
    try {
      savePreferences(prefs);
    } catch {
      // Best-effort (see preferences.ts).
    }
    let systemReduced = false;
    try {
      systemReduced =
        typeof window.matchMedia === "function" &&
        window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    } catch {
      systemReduced = false;
    }
    applyDocumentTheme({
      theme: prefs.theme,
      language: prefs.language,
      reducedMotion: shouldReduceMotion(prefs, systemReduced),
    });
  }, [prefs]);

  // Follow the OS while the preference is "system" (no reload needed).
  useEffect(() => {
    if (prefs.theme !== "system") return;
    let mql: MediaQueryList | null = null;
    try {
      if (typeof window === "undefined" || typeof window.matchMedia !== "function") return;
      mql = window.matchMedia("(prefers-color-scheme: dark)");
    } catch {
      return;
    }
    const onChange = (): void => {
      let systemReduced = false;
      try {
        systemReduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      } catch {
        systemReduced = false;
      }
      applyDocumentTheme({
        theme: prefs.theme,
        language: prefs.language,
        reducedMotion: shouldReduceMotion(prefs, systemReduced),
      });
    };
    mql.addEventListener?.("change", onChange);
    return () => {
      mql?.removeEventListener?.("change", onChange);
    };
  }, [prefs]);

  function setPrefs(patch: Partial<Preferences>): void {
    setPrefsState((prev) => ({ ...prev, ...patch }));
  }

  return { prefs, setPrefs };
}