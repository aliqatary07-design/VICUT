import { Layers, PanelRightOpen, Settings2, Sparkles } from "lucide-react";
import { PanelHeader } from "#/components/design/PanelHeader.tsx";
import { Icon } from "#/components/design/Icon.tsx";
import { IconButton } from "#/components/design/IconButton.tsx";
import { InspectorPanel } from "../InspectorPanel.tsx";
import { PanelBoundary } from "../ErrorBoundary.tsx";
import { INSPECTOR_TABS, type InspectorTab } from "#/lib/editor/index.ts";
import { useDocState } from "../useEditor.ts";

/**
 * Mission 33 — right dock (properties).
 *
 * The inspector ships as one long column; Mission 33 splits it across three real
 * tabs (clip / project / transitions) so the dock header carries navigation
 * instead of the user scrolling 1300 lines. All editing logic stays inside
 * `InspectorPanel` — the tab only selects which of its existing surfaces is
 * mounted, so nothing is stubbed and no capability is lost.
 */
const TAB_META: Record<InspectorTab, { label: string; icon: typeof Layers }> = {
  clip: { label: "Clip", icon: Layers },
  project: { label: "Project", icon: Settings2 },
  transitions: { label: "Transitions", icon: Sparkles },
};

export function InspectorDock({
  tab,
  onTabChange,
  onCollapse,
  onNotice,
}: {
  tab: InspectorTab;
  onTabChange: (tab: InspectorTab) => void;
  onCollapse: () => void;
  onNotice: (message: string) => void;
}) {
  const { selectedClipIds } = useDocState();
  const selectionCount = selectedClipIds.length;

  return (
    <>
      <PanelHeader
        icon={TAB_META[tab].icon}
        title="Inspector"
        trailing={tab === "clip" && selectionCount > 0 ? `${selectionCount} selected` : undefined}
        actions={
          <IconButton
            icon={PanelRightOpen}
            label="Collapse inspector panel"
            size="icon-xs"
            onClick={onCollapse}
          />
        }
      >
        <div role="tablist" aria-label="Inspector sections" className="flex gap-0.5 px-1.5 pb-1">
          {INSPECTOR_TABS.map((id) => {
            const item = TAB_META[id];
            const IconComponent = item.icon;
            const active = id === tab;
            return (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={active}
                data-vicut-tab={`inspector-${id}`}
                onClick={() => onTabChange(id)}
                className={`flex h-5 flex-1 cursor-default items-center justify-center gap-1 rounded text-[11px] transition-colors ${
                  active
                    ? "bg-[var(--vicut-panel)] text-foreground"
                    : "text-muted-foreground hover:text-foreground"
                }`}
              >
                <Icon icon={IconComponent} size={11} />
                <span className="truncate">{item.label}</span>
              </button>
            );
          })}
        </div>
      </PanelHeader>

      <div className="vicut-scroll">
        <PanelBoundary label={`inspector-${tab}`}>
          {tab === "clip" ? <InspectorPanel onNotice={onNotice} /> : null}
          {tab === "project" ? <InspectorPanel onNotice={onNotice} section="canvas" /> : null}
          {tab === "transitions" ? <InspectorPanel onNotice={onNotice} section="transitions" /> : null}
        </PanelBoundary>
      </div>
    </>
  );
}