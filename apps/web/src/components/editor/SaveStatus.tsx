import { describeSaveStatus, saveAnnouncement, type SaveStatus } from "#/lib/editor/index.ts";
import { t } from "#/lib/editor/index.ts";

/**
 * Mission 24 — autosave / recovery status pill.
 * Single live region (polite) so screen readers hear transitions once.
 * Errors offer Retry + Backup actions; the tooltip carries the full hint.
 *
 * Mission 33 — the visible copy of this state now lives in the status bar; this
 * component is kept as the screen-reader announcement channel (and for surfaces
 * outside the shell). Colours come from tokens so it works in dark mode.
 */
export function SaveStatus({
  status,
  onRetry,
  onBackup,
}: {
  status: SaveStatus;
  onRetry?: () => void;
  onBackup?: () => void;
}) {
  const described = describeSaveStatus(status);
  const color =
    described.tone === "ok"
      ? "var(--vicut-track-audio)"
      : described.tone === "bad"
        ? "var(--destructive)"
        : "var(--muted-foreground)";
  const dot = status.kind === "saved" ? "●" : status.kind === "saving" ? "◌" : status.kind === "disabled" ? "○" : "⚠";
  const label =
    status.kind === "saved"
      ? t("save.saved")
      : status.kind === "saving"
        ? t("save.saving")
        : status.kind === "offline"
          ? t("save.offline")
          : status.kind === "disabled"
            ? t("save.disabled")
            : t("save.error");
  return (
    <span
      role="status"
      aria-live="polite"
      aria-label={saveAnnouncement(status)}
      title={described.hint}
      style={{ fontSize: 11, color, display: "inline-flex", gap: 6, alignItems: "center" }}
    >
      <span aria-hidden>{dot}</span>
      <span>{label}</span>
      {described.showRetry && onRetry ? (
        <button
          type="button"
          onClick={onRetry}
          title={described.hint}
          style={{ fontSize: 11, textDecoration: "underline", background: "none", border: "none", cursor: "pointer", color }}
        >
          {t("save.retry")}
        </button>
      ) : null}
      {described.showBackup && onBackup ? (
        <button
          type="button"
          onClick={onBackup}
          style={{ fontSize: 11, textDecoration: "underline", background: "none", border: "none", cursor: "pointer", color }}
        >
          {t("save.backup")}
        </button>
      ) : null}
    </span>
  );
}