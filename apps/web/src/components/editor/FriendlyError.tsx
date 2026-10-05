import { t } from "#/lib/editor/index.ts";
import { toUserError } from "#/lib/editor/index.ts";

/**
 * Mission 24 — user-friendly error + empty states.
 * Never a stack trace: icon + plain-language title + what-to-do-next hint +
 * explicit actions (retry / backup / fresh). Empty states guide toward the
 * next productive step instead of a blank panel.
 *
 * Mission 33 — token colours so these read correctly inside the dark shell.
 */
export function FriendlyError({
  error,
  onRetry,
  onBackup,
}: {
  error: unknown;
  onRetry?: () => void;
  onBackup?: () => void;
}) {
  const friendly = toUserError(error);
  return (
    <div role="alert" className="rounded-md border border-destructive/60 bg-destructive/10 p-3">
      <strong className="text-[12px]">
        <span aria-hidden>⚠ </span>
        {friendly.title}
      </strong>
      <p className="mt-1 mb-2 text-[11px] text-foreground/85">{friendly.hint}</p>
      <div className="flex flex-wrap gap-2">
        {onRetry && (friendly.action === "retry" || friendly.action === "none") ? (
          <button type="button" onClick={onRetry}>
            Retry
          </button>
        ) : null}
        {onBackup ? (
          <button type="button" onClick={onBackup}>
            {t("save.backup")}
          </button>
        ) : null}
      </div>
    </div>
  );
}

export function EmptyState({ title, hint, action }: { title: string; hint: string; action?: React.ReactNode }) {
  return (
    <div
      role="note"
      aria-label={title}
      className="rounded-md border border-dashed border-[var(--vicut-chrome-line-strong)] p-3 text-[11px] text-foreground/85"
    >
      <strong>{title}</strong>
      <p className="mt-1 mb-0">{hint}</p>
      {action ? <div className="mt-2">{action}</div> : null}
    </div>
  );
}