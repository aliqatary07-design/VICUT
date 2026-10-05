import { PanelRightOpen } from "lucide-react";
import { IconButton } from "#/components/design/IconButton.tsx";
import { CollapsedEdge } from "#/components/design/Splitter.tsx";

/**
 * Mission 33 — collapsed right dock. Keeps the expand control reachable so a
 * collapsed inspector can always be brought back.
 */
export function InspectorCollapsed({ onExpand }: { onExpand: () => void }) {
  return (
    <CollapsedEdge label="Inspector panel collapsed" side="right">
      <IconButton icon={PanelRightOpen} label="Expand inspector panel" size="icon-sm" onClick={onExpand} />
      <span
        aria-hidden="true"
        className="mt-1 text-[9px] tracking-[0.18em] text-muted-foreground uppercase [writing-mode:vertical-rl]"
      >
        Inspector
      </span>
    </CollapsedEdge>
  );
}