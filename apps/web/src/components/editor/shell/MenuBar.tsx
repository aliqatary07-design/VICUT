import type { ReactNode } from "react";
import { Search } from "lucide-react";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuShortcut,
  DropdownMenuTrigger,
} from "#/components/ui/dropdown-menu.tsx";
import { Kbd } from "#/components/ui/kbd.tsx";
import { Icon } from "#/components/design/Icon.tsx";
import { cn } from "#/lib/utils.ts";

/**
 * Mission 33 — application menu bar.
 *
 * Items are data, so one definition drives rendering, shortcut hints and the
 * "no dead entries" rule: every item carries either an `onSelect` or an explicit
 * `disabled` + `disabledReason`. The toolbar and the command palette reuse the
 * same command ids, which keeps menu, toolbar, palette and keyboard in
 * agreement instead of drifting apart.
 */
export interface MenuItemDef {
  /** Editor command id when the item maps to one (documentation only). */
  commandId?: string;
  label: string;
  shortcut?: string;
  disabled?: boolean;
  /** Shown in the tooltip when disabled, so a greyed item explains itself. */
  disabledReason?: string;
  destructive?: boolean;
  onSelect?: () => void;
}

export interface MenuDef {
  id: string;
  label: string;
  items: MenuItemDef[];
}

/** Sentinel helpers keep the menu definitions readable. */
export const menuSeparator = (): MenuItemDef => ({ label: "-" });
export const menuGroup = (label: string): MenuItemDef => ({ label: `#${label}` });

export function MenuBar({
  brand,
  menus,
  trailing,
  onOpenPalette,
}: {
  brand: ReactNode;
  menus: MenuDef[];
  trailing?: ReactNode;
  onOpenPalette: () => void;
}) {
  return (
    <div
      role="menubar"
      aria-label="Application menu"
      className="flex h-[var(--vicut-chrome-h)] shrink-0 items-center gap-1 border-b border-[var(--vicut-chrome-line)] bg-[var(--vicut-panel)] px-2"
    >
      {brand}
      <span className="mx-1 h-4 w-px bg-[var(--vicut-chrome-line-strong)]" />
      {menus.map((menu) => (
        <DropdownMenu key={menu.id}>
          <DropdownMenuTrigger
            data-vicut-menu={menu.id}
            className="flex h-6 cursor-default items-center rounded px-2 text-[12px] text-foreground/85 transition-colors hover:bg-[var(--vicut-panel-raised)] data-[popup-open]:bg-[var(--vicut-panel-raised)]"
          >
            {menu.label}
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start" sideOffset={4} className="min-w-52">
            {menu.items.map((item, index) => (
              <MenuRow key={`${menu.id}-${item.label}-${index}`} item={item} />
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      ))}
      <span className="flex-1" />
      {trailing}
      <button
        type="button"
        onClick={onOpenPalette}
        aria-label="Open command palette (Ctrl+K)"
        title="Command palette (Ctrl+K)"
        data-vicut-control="Command palette"
        className="flex h-6 cursor-default items-center gap-1.5 rounded border border-[var(--vicut-chrome-line)] bg-[var(--vicut-sunken)] px-2 text-[11px] text-muted-foreground transition-colors hover:text-foreground"
      >
        <Icon icon={Search} size={12} />
        <span className="hidden sm:inline">Commands</span>
        <Kbd className="h-4 px-1 text-[9px]">Ctrl+K</Kbd>
      </button>
    </div>
  );
}

function MenuRow({ item }: { item: MenuItemDef }) {
  if (item.label === "-") return <DropdownMenuSeparator />;
  if (item.label.startsWith("#")) {
    return <DropdownMenuLabel>{item.label.slice(1)}</DropdownMenuLabel>;
  }
  const title = item.disabled && item.disabledReason ? `${item.label} — ${item.disabledReason}` : item.label;
  return (
    <DropdownMenuItem
      variant={item.destructive ? "destructive" : "default"}
      disabled={item.disabled}
      title={title}
      onSelect={() => item.onSelect?.()}
      className="gap-3"
    >
      <span className="flex-1 truncate">{item.label}</span>
      {item.shortcut ? <DropdownMenuShortcut>{item.shortcut}</DropdownMenuShortcut> : null}
    </DropdownMenuItem>
  );
}

/** VICUT brand block for the menu bar (logo mark + wordmark). */
export function BrandMark({ className }: { className?: string }) {
  return (
    <span className={cn("flex items-center gap-1.5 pr-1", className)}>
      <img src="/favicon.svg" alt="" width={18} height={18} className="shrink-0" />
      <span className="text-[13px] font-semibold tracking-[0.14em] text-foreground">VICUT</span>
    </span>
  );
}