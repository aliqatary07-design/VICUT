import { useEffect, useRef, type ReactNode } from "react";
import { X } from "lucide-react";
import { Button } from "#/components/ui/button.tsx";
import { Icon } from "#/components/design/Icon.tsx";

/**
 * Mission 33 — shared modal frame.
 *
 * The palette, preferences and shortcut sheet each hand-rolled their own
 * overlay with a hardcoded white surface (UI-UX-AUDIT F8), so they could never
 * follow the theme. This frame owns the overlay, focus behaviour and title row;
 * the dialogs own only their content.
 *
 * Focus management: on open the frame focuses its container, Escape is handled
 * by the caller (`ShellDialogs`) so priority is global, and focus returns to the
 * previously focused element on close.
 */
export function ModalFrame({
  title,
  description,
  onClose,
  width = "max-w-lg",
  footer,
  children,
}: {
  title: string;
  description?: string;
  onClose: () => void;
  width?: string;
  footer?: ReactNode;
  children: ReactNode;
}) {
  const panelRef = useRef<HTMLDivElement | null>(null);
  const restoreRef = useRef<Element | null>(null);

  useEffect(() => {
    restoreRef.current = typeof document !== "undefined" ? document.activeElement : null;
    // Move focus into the dialog so the keyboard user is inside the surface.
    panelRef.current?.focus();
    return () => {
      const restore = restoreRef.current;
      if (restore instanceof HTMLElement) restore.focus();
    };
  }, []);

  return (
    <div
      role="presentation"
      onClick={onClose}
      className="fixed inset-0 z-50 flex items-start justify-center bg-black/70 p-6 pt-[10vh] backdrop-blur-[2px]"
    >
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        tabIndex={-1}
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.stopPropagation();
            onClose();
          }
        }}
        className={`vicut-scroll flex max-h-[80vh] w-full ${width} flex-col rounded-lg border border-[var(--vicut-chrome-line-strong)] bg-[var(--vicut-panel)] text-foreground shadow-2xl outline-none`}
      >
        <div className="flex shrink-0 items-start gap-2 border-b border-[var(--vicut-chrome-line)] px-3 py-2">
          <div className="min-w-0 flex-1">
            <h2 className="m-0 truncate text-[13px] font-semibold">{title}</h2>
            {description ? (
              <p className="mt-0.5 mb-0 text-[11px] text-muted-foreground">{description}</p>
            ) : null}
          </div>
          <Button variant="ghost" size="icon-sm" aria-label={`Close ${title}`} onClick={onClose}>
            <Icon icon={X} size={12} />
          </Button>
        </div>
        <div className="min-h-0 flex-1 p-3">{children}</div>
        {footer ? (
          <div className="flex shrink-0 items-center justify-end gap-2 border-t border-[var(--vicut-chrome-line)] px-3 py-2">
            {footer}
          </div>
        ) : null}
      </div>
    </div>
  );
}