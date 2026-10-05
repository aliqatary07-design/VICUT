import { isValidElement, type ReactElement, type ReactNode } from "react";
import { Tooltip, TooltipContent, TooltipTrigger } from "#/components/ui/tooltip.tsx";

/**
 * Mission 24 — accessible tooltip wrapper.
 * Every icon-only / abbreviated control gets a visible `title` fallback AND
 * a screen-reader `aria-label`, plus a hover/focus tooltip with its shortcut.
 * Respects reduced motion via CSS (see styles.css) — no JS animation here.
 *
 * Base UI `Tooltip.Trigger` renders a `<button>` by default, so a `<button>`
 * child would nest buttons (invalid HTML + broken clicks). When the child is
 * an element we compose via `render` instead — no wrapper element is added.
 */
export function Hint({
  label,
  shortcut,
  children,
  side = "top",
}: {
  label: string;
  shortcut?: string;
  children: ReactNode;
  side?: "top" | "bottom" | "left" | "right";
}) {
  const trigger = isValidElement(children) ? (
    <TooltipTrigger render={children as ReactElement} />
  ) : (
    <TooltipTrigger data-hint={label}>{children}</TooltipTrigger>
  );
  return (
    <Tooltip>
      {trigger}
      <TooltipContent side={side}>
        <span>{label}</span>
        {shortcut ? (
          <kbd
            data-slot="kbd"
            style={{
              marginLeft: 6,
              fontSize: 10,
              opacity: 0.8,
              border: "1px solid currentColor",
              borderRadius: 3,
              padding: "0 4px",
            }}
          >
            {shortcut}
          </kbd>
        ) : null}
      </TooltipContent>
    </Tooltip>
  );
}
