import { useEffect } from "react";
import { CircleAlert, CircleCheck, Info, TriangleAlert, X } from "lucide-react";
import { Button } from "#/components/ui/button.tsx";
import { Icon } from "#/components/design/Icon.tsx";
import { useUiSelector } from "../useUiState.ts";
import { uiStore, type Toast, type ToastTone } from "#/lib/editor/index.ts";

/**
 * Mission 33 — notice toaster.
 *
 * Replaces the `flash()` prop chain (Mission 24 threaded an `onNotice` callback
 * through twelve components and showed a 2.5 s polite live region). Panels now
 * call `uiStore.pushToast(...)` directly, and the stack is visible in the corner
 * instead of replacing itself. Auto-dismiss timers are per toast and are cleared
 * on unmount; a toast with an action keeps a button instead of a timer.
 */
export function Toaster({ onRunCommand }: { onRunCommand: (commandId: string) => void }) {
  const toasts = useUiSelector((s) => s.toasts, (a, b) => a.length === b.length && a.every((t, i) => t.id === b[i]?.id));

  if (toasts.length === 0) return null;
  return (
    <div
      // `assertive` only when an error is present so failures interrupt while
      // routine confirmations stay polite.
      aria-live={toasts.some((t) => t.tone === "error") ? "assertive" : "polite"}
      aria-atomic="false"
      className="pointer-events-none absolute right-3 bottom-3 z-40 flex w-80 max-w-[calc(100vw-1.5rem)] flex-col gap-1.5"
    >
      {toasts.map((toast) => (
        <ToastRow key={toast.id} toast={toast} onRunCommand={onRunCommand} />
      ))}
    </div>
  );
}

const TONE_ICON: Record<ToastTone, typeof Info> = {
  info: Info,
  success: CircleCheck,
  warning: TriangleAlert,
  error: CircleAlert,
};

const TONE_CLASS: Record<ToastTone, string> = {
  info: "border-[var(--vicut-chrome-line-strong)] bg-[var(--vicut-panel-raised)]",
  success: "border-[var(--vicut-track-audio)] bg-[var(--vicut-panel-raised)]",
  warning: "border-[var(--vicut-snap)] bg-[var(--vicut-panel-raised)]",
  error: "border-destructive bg-[var(--vicut-panel-raised)]",
};

function ToastRow({ toast, onRunCommand }: { toast: Toast; onRunCommand: (commandId: string) => void }) {
  // Auto-dismiss. Errors and action-bearing toasts stay until resolved.
  useEffect(() => {
    if (toast.ttlMs <= 0) return;
    const timer = window.setTimeout(() => uiStore.dismissToast(toast.id), toast.ttlMs);
    return () => window.clearTimeout(timer);
  }, [toast.id, toast.ttlMs]);

  const IconComponent = TONE_ICON[toast.tone];
  return (
    <div
      role={toast.tone === "error" ? "alert" : undefined}
      data-vicut-toast={toast.tone}
      className={`pointer-events-auto flex items-start gap-2 rounded-md border px-2.5 py-1.5 text-[12px] text-foreground shadow-lg ${TONE_CLASS[toast.tone]}`}
    >
      <Icon
        icon={IconComponent}
        size={13}
        className={
          toast.tone === "error"
            ? "mt-px text-destructive"
            : toast.tone === "warning"
              ? "mt-px text-[var(--vicut-snap)]"
              : "mt-px text-muted-foreground"
        }
      />
      <span className="min-w-0 flex-1 break-words">{toast.message}</span>
      {toast.action ? (
        <Button
          variant="ghost"
          size="xs"
          className="h-5 shrink-0 px-1.5 text-[11px] underline"
          onClick={() => {
            onRunCommand(toast.action?.commandId ?? "");
            uiStore.dismissToast(toast.id);
          }}
        >
          {toast.action.label}
        </Button>
      ) : null}
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label="Dismiss notice"
        className="mt-px h-5 w-5 shrink-0"
        onClick={() => uiStore.dismissToast(toast.id)}
      >
        <Icon icon={X} size={11} />
      </Button>
    </div>
  );
}