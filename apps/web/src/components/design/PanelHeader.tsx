import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { Icon } from "./Icon.tsx";
import { cn } from "#/lib/utils.ts";

/**
 * Mission 33 — dock panel header.
 *
 * Every dock in the shell (rail, preview, inspector, timeline) is a
 * `PanelHeader` + scrollable body. The header is the only place a dock exposes
 * its collapse toggle, so collapse state is discoverable and never traps the
 * user behind a hidden panel.
 */
export function PanelHeader({
  icon,
  title,
  actions,
  trailing,
  className,
  children,
}: {
  icon?: LucideIcon;
  title: string;
  /** Right-aligned controls (collapse, menus). */
  actions?: ReactNode;
  /** Right-aligned read-only text (counts, timecode). */
  trailing?: ReactNode;
  className?: string;
  /** Tab strip rendered under the title row. */
  children?: ReactNode;
}) {
  return (
    <header
      className={cn(
        "flex shrink-0 flex-col border-b border-[var(--vicut-chrome-line)] bg-[var(--vicut-panel-raised)]",
        className,
      )}
    >
      <div className="flex h-7 shrink-0 items-center gap-1.5 px-2">
        {icon ? <Icon icon={icon} size={13} className="text-muted-foreground" /> : null}
        <h2 className="m-0 text-[11px] font-semibold tracking-wide text-foreground/90 uppercase">
          {title}
        </h2>
        {trailing ? (
          <span className="ml-1 truncate text-[10px] text-muted-foreground tabular-nums">{trailing}</span>
        ) : null}
        <span className="flex-1" />
        {actions ? <span className="flex shrink-0 items-center gap-0.5">{actions}</span> : null}
      </div>
      {children}
    </header>
  );
}

/**
 * Compact in-panel section heading used by the inspector and rail bodies.
 * `action` renders on the right (reset/add affordances).
 */
export function SectionTitle({
  title,
  action,
  className,
}: {
  title: string;
  action?: ReactNode;
  className?: string;
}) {
  return (
    <div className={cn("flex h-6 items-center gap-1.5", className)}>
      <h3 className="m-0 text-[10px] font-semibold tracking-wide text-muted-foreground uppercase">
        {title}
      </h3>
      <span className="flex-1" />
      {action}
    </div>
  );
}