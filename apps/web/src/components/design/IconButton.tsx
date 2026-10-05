import type { VariantProps } from "class-variance-authority";
import type { LucideIcon } from "lucide-react";
import type { ComponentProps } from "react";
import { Button, buttonVariants } from "#/components/ui/button.tsx";
import { Kbd } from "#/components/ui/kbd.tsx";
import { cn } from "#/lib/utils.ts";
import { Icon } from "./Icon.tsx";

type ButtonBase = ComponentProps<typeof Button>;
type ButtonSize = NonNullable<VariantProps<typeof buttonVariants>["size"]>;
type ButtonVariant = NonNullable<VariantProps<typeof buttonVariants>["variant"]>;

/**
 * Mission 33 — toolbar/menu button.
 *
 * Every control in the shell chrome is one of three shapes and nothing else:
 *   - `icon`        square, icon only (the accessible name carries the label)
 *   - `icon-label`  icon + text (primary actions stay readable)
 *   - `label`       text only
 *
 * `shortcut` renders a real <kbd> chip so shortcuts are discoverable in place
 * instead of only in the `?` sheet. Disabled state comes from the store, so a
 * control is never a dead click target.
 */
export function IconButton({
  icon,
  label,
  text,
  shortcut,
  size = "icon",
  variant = "ghost",
  className,
  ...props
}: {
  icon?: LucideIcon;
  /** Accessible name; also the tooltip/inspection label. */
  label: string;
  /** Optional visible text next to the icon. */
  text?: string;
  /** Shortcut hint rendered as a kbd chip (e.g. "Ctrl+K"). */
  shortcut?: string;
  size?: ButtonSize;
  variant?: ButtonVariant;
} & Omit<ButtonBase, "size" | "variant">) {
  const showText = typeof text === "string" && text.length > 0;
  const showIcon = Boolean(icon);
  return (
    <Button
      variant={variant}
      size={showText && size === "icon" ? "sm" : size}
      aria-label={showText ? undefined : label}
      title={showText ? undefined : label}
      data-vicut-control={label}
      className={cn("gap-1.5", className)}
      {...props}
    >
      {showIcon && icon ? <Icon icon={icon} /> : null}
      {showText ? <span className="truncate">{text}</span> : null}
      {shortcut && !showText ? (
        <Kbd className="ml-0.5 hidden h-4 min-w-4 px-1 text-[9px] xl:inline-flex">{shortcut}</Kbd>
      ) : null}
    </Button>
  );
}