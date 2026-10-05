import { t, type Preferences } from "#/lib/editor/index.ts";

/**
 * Preferences dialog (theme, motion, language, editing defaults).
 * Native-fieldset semantics (`role=dialog`, labelled controls, Esc closes).
 * Changes apply immediately and persist to the browser via `usePreferences`.
 *
 * Mission 33 — the Theme control now actually works: `usePreferences` routes
 * through `applyDocumentTheme`, which sets the `.dark` class the stylesheet
 * reads (before Mission 33 it wrote a `data-theme` attribute nothing matched, so
 * selecting "Dark" did nothing). Colours use the editor tokens.
 */
export function PreferencesDialog({
  open,
  prefs,
  onPatch,
  onClose,
}: {
  open: boolean;
  prefs: Preferences;
  onPatch: (patch: Partial<Preferences>) => void;
  onClose: () => void;
}) {
  if (!open) return null;
  const fieldset =
    "mt-3 rounded-md border border-[var(--vicut-chrome-line)] p-3 text-[12px]";
  return (
    <div
      role="presentation"
      onClick={onClose}
      className="fixed inset-0 z-50 flex justify-center bg-black/70 pt-[10vh] backdrop-blur-[2px]"
    >
      <section
        role="dialog"
        aria-modal="true"
        aria-label={t("prefs.title")}
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Escape") onClose();
        }}
        className="max-h-[80vh] w-[min(480px,calc(100vw-2rem))] overflow-y-auto rounded-lg border border-[var(--vicut-chrome-line-strong)] bg-[var(--vicut-panel)] p-4 text-foreground"
      >
        <div className="flex items-baseline gap-2">
          <h2 className="m-0 text-[13px] font-semibold">{t("prefs.title")}</h2>
          <span className="flex-1" />
          <button type="button" onClick={onClose} aria-label={t("prefs.close")}>
            ✕
          </button>
        </div>
        <fieldset className={fieldset}>
          <legend className="px-1 text-[10px] tracking-wide text-muted-foreground uppercase">Appearance</legend>
          <label className="mt-1 flex items-center gap-2">
            {t("prefs.theme")}
            <select
              aria-label={t("prefs.theme")}
              value={prefs.theme}
              onChange={(event) => onPatch({ theme: event.target.value as Preferences["theme"] })}
            >
              <option value="system">System</option>
              <option value="light">Light</option>
              <option value="dark">Dark</option>
            </select>
          </label>
          <label className="mt-2 flex items-center gap-2">
            {t("prefs.motion")}
            <select
              aria-label={t("prefs.motion")}
              value={prefs.motion}
              onChange={(event) => onPatch({ motion: event.target.value as Preferences["motion"] })}
            >
              <option value="system">System</option>
              <option value="full">Full motion</option>
              <option value="reduced">Reduced motion</option>
            </select>
          </label>
          <label className="mt-2 flex items-center gap-2">
            {t("prefs.language")}
            <select
              aria-label={t("prefs.language")}
              value={prefs.language}
              onChange={(event) => onPatch({ language: event.target.value as Preferences["language"] })}
            >
              <option value="en">English</option>
            </select>
          </label>
        </fieldset>
        <fieldset className={fieldset}>
          <legend className="px-1 text-[10px] tracking-wide text-muted-foreground uppercase">Editing</legend>
          <label className="mt-1 flex items-center gap-2">
            <input
              type="checkbox"
              checked={prefs.snapDefault}
              onChange={(event) => onPatch({ snapDefault: event.target.checked })}
            />
            {t("prefs.snap")}
          </label>
          <label className="mt-2 flex items-center gap-2">
            {t("prefs.zoom")}
            <input
              type="number"
              aria-label={t("prefs.zoom")}
              min={8}
              max={800}
              step={10}
              value={prefs.zoomDefault}
              className="w-16"
              onChange={(event) => {
                const value = Number(event.target.value);
                if (Number.isFinite(value)) onPatch({ zoomDefault: value });
              }}
            />
          </label>
          <label className="mt-2 flex items-center gap-2">
            <input
              type="checkbox"
              checked={prefs.showWaveforms}
              onChange={(event) => onPatch({ showWaveforms: event.target.checked })}
            />
            {t("prefs.waveforms")}
          </label>
          <label className="mt-2 flex items-center gap-2">
            <input
              type="checkbox"
              checked={prefs.confirmDelete}
              onChange={(event) => onPatch({ confirmDelete: event.target.checked })}
            />
            {t("prefs.confirmDelete")}
          </label>
        </fieldset>
        <fieldset className={fieldset}>
          <legend className="px-1 text-[10px] tracking-wide text-muted-foreground uppercase">Autosave</legend>
          <label className="mt-1 flex items-center gap-2">
            <input
              type="checkbox"
              checked={prefs.autosave}
              onChange={(event) => onPatch({ autosave: event.target.checked })}
            />
            {t("prefs.autosave")}
          </label>
          <label className="mt-2 flex items-center gap-2">
            {t("prefs.autosaveDelay")}
            <input
              type="number"
              aria-label={t("prefs.autosaveDelay")}
              min={200}
              max={10000}
              step={100}
              value={prefs.autosaveDelayMs}
              disabled={!prefs.autosave}
              className="w-20"
              onChange={(event) => {
                const value = Number(event.target.value);
                if (Number.isFinite(value)) onPatch({ autosaveDelayMs: value });
              }}
            />
          </label>
        </fieldset>
        <p role="status" className="mt-3 mb-0 text-[11px] text-muted-foreground">
          {t("prefs.saved")}
        </p>
        <div className="mt-2 flex justify-end">
          <button type="button" onClick={onClose}>
            {t("prefs.close")} (Esc)
          </button>
        </div>
      </section>
    </div>
  );
}