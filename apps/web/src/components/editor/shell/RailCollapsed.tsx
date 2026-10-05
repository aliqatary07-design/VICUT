import { PanelLeftOpen } from "lucide-react";
import { IconButton } from "#/components/design/IconButton.tsx";
import { CollapsedEdge } from "#/components/design/Splitter.tsx";

/**
 * Mission 33 — collapsed left dock.
 *
 * Collapsing must never remove the only way to bring a panel back, so the
 * collapsed state keeps a 20px edge with the expand control and a rotated
 * label.
 */
export function RailCollapsed({ onExpand }: { onExpand: () => void }) {
  return (
    <CollapsedEdge label="Media panel collapsed" side="left">
      <IconButton icon={PanelLeftOpen} label="Expand media panel" size="icon-sm" onClick={onExpand} />
      <span
        aria-hidden="true"
        className="mt-1 text-[9px] tracking-[0.18em] text-muted-foreground uppercase [writing-mode:vertical-rl]"
      >
        Media
      </span>
    </CollapsedEdge>
  );
}