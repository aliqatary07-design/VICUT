import type { LucideIcon } from "lucide-react";
import { cn } from "#/lib/utils.ts";

/**
 * Mission 33 — single icon entry point.
 *
 * Before Mission 33 the editor used raw emoji/Unicode glyphs inline (`↩ ↪ ⌘ ⚙
 * ✂ 🗑 ∿ ⋈ ◆`), which render differently per OS, cannot be sized, and break
 * baseline alignment. Every icon in the shell now comes from Lucide through
 * this wrapper so size, stroke width and colour stay coherent.
 *
 * Decorative by default (`aria-hidden`): buttons and menu items carry their own
 * accessible name, so a second announcement would be noise.
 */
export function Icon({
  icon: IconComponent,
  size = 14,
  className,
  strokeWidth = 1.75,
  title,
}: {
  icon: LucideIcon;
  /** Pixel size; defaults to the dense-tool 14px. */
  size?: number;
  className?: string;
  strokeWidth?: number;
  /** Supplying a title makes the icon exposed to assistive tech. */
  title?: string;
}) {
  const Component = IconComponent;
  return (
    <Component
      aria-hidden={title ? undefined : true}
      role={title ? "img" : undefined}
      aria-label={title}
      width={size}
      height={size}
      strokeWidth={strokeWidth}
      // `shrink-0` keeps icons from collapsing inside flex rows.
      className={cn("shrink-0", className)}
    />
  );
}