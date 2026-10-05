import { useMemo } from "react";
import { EDITOR_COMMANDS, formatShortcut } from "#/lib/editor/index.ts";
import { Kbd } from "#/components/ui/kbd.tsx";
import { Button } from "#/components/ui/button.tsx";
import { ModalFrame } from "./ModalFrame.tsx";

/**
 * Mission 33 — keyboard shortcut reference.
 *
 * Replaces the inline `<section>` grid that the route rendered above the
 * workspace: it is now a real dialog routed through the UI store, built from the
 * single `EDITOR_COMMANDS` table, so the list can never drift from the actual
 * keymap.
 */
export function ShortcutSheet({ onClose }: { onClose: () => void }) {
  const groups = useMemo(() => {
    const byGroup = new Map<string, typeof EDITOR_COMMANDS>();
    for (const command of EDITOR_COMMANDS) {
      const list = byGroup.get(command.group);
      if (list) list.push(command);
      else byGroup.set(command.group, [command]);
    }
    return [...byGroup.entries()];
  }, []);

  return (
    <ModalFrame
      title="Keyboard shortcuts"
      description="Every command is also in the command palette (Ctrl+K) and the menus."
      onClose={onClose}
      width="max-w-3xl"
      footer={<Button variant="secondary" onClick={onClose}>Close (Esc)</Button>}
    >
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-3">
        {groups.map(([group, commands]) => (
          <section key={group} aria-label={group}>
            <h3 className="m-0 mb-1.5 text-[10px] font-semibold tracking-wide text-muted-foreground uppercase">
              {group}
            </h3>
            <ul className="m-0 flex list-none flex-col gap-1 p-0">
              {commands.map((command) => (
                <li key={command.id} className="flex items-center gap-2 text-[12px]" title={command.hint}>
                  <span className="min-w-0 flex-1 truncate text-foreground/90">{command.title}</span>
                  {command.keys.length > 0 ? (
                    <Kbd className="h-4 shrink-0 px-1 text-[9px]">{formatShortcut(command.keys)}</Kbd>
                  ) : (
                    <span className="shrink-0 text-[10px] text-muted-foreground">palette</span>
                  )}
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
    </ModalFrame>
  );
}