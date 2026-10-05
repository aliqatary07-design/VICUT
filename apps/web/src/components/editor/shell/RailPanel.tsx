import { Captions, Gauge, ListVideo, PanelLeftOpen, TerminalSquare, SlidersHorizontal, Sparkles, Type, Volume2, Palette } from "lucide-react";
import { PanelHeader } from "#/components/design/PanelHeader.tsx";
import { Icon } from "#/components/design/Icon.tsx";
import { IconButton } from "#/components/design/IconButton.tsx";
import { BrowserPanel } from "../BrowserPanel.tsx";
import { CaptionsPanel } from "../CaptionsPanel.tsx";
import { ScopesPanel } from "../ScopesPanel.tsx";
import { ScriptPanel } from "../ScriptPanel.tsx";
import { EffectsPanel } from "../EffectsPanel.tsx";
import { TransitionsPanel } from "../TransitionsPanel.tsx";
import { TextPanel } from "../TextPanel.tsx";
import { AudioPanel } from "../AudioPanel.tsx";
import { ColorPanel } from "../ColorPanel.tsx";
import { PanelBoundary } from "../ErrorBoundary.tsx";
import { RAIL_TABS, type RailTab } from "#/lib/editor/index.ts";

/**
 * Mission 33 — left dock (media + secondary surfaces).
 *
 * One dock with four tabs, replacing the old bottom strip that showed captions,
 * scripting and scopes as three equal-weight boxes below the timeline. Every tab
 * is a capability that already works — no placeholder entries.
 */
const RAIL_META: Record<RailTab, { label: string; icon: typeof ListVideo }> = {
  media: { label: "Media", icon: ListVideo },
  effects: { label: "Effects", icon: SlidersHorizontal },
  transitions: { label: "Transitions", icon: Sparkles },
  text: { label: "Text", icon: Type },
  audio: { label: "Audio", icon: Volume2 },
  color: { label: "Color", icon: Palette },
  captions: { label: "Captions", icon: Captions },
  scopes: { label: "Scopes", icon: Gauge },
  script: { label: "Script", icon: TerminalSquare },
};

export function RailPanel({
  tab,
  onTabChange,
  onCollapse,
  onNotice,
}: {
  tab: RailTab;
  onTabChange: (tab: RailTab) => void;
  onCollapse: () => void;
  onNotice: (message: string) => void;
}) {
  const meta = RAIL_META[tab];
  return (
    <>
      <PanelHeader
        icon={meta.icon}
        title={meta.label}
        actions={
          <IconButton icon={PanelLeftOpen} label="Collapse media panel" size="icon-xs" onClick={onCollapse} />
        }
      >
        <div role="tablist" aria-label="Media panel sections" className="flex gap-0.5 px-1.5 pb-1">
          {RAIL_TABS.map((id) => {
            const item = RAIL_META[id];
            const IconComponent = item.icon;
            const active = id === tab;
            return (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={active}
                data-vicut-tab={`rail-${id}`}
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

      <div className="vicut-scroll p-2">
        <PanelBoundary label={`rail-${tab}`}>
          {tab === "media" ? <BrowserPanel onNotice={onNotice} /> : null}
          {tab === "effects" ? <EffectsPanel onNotice={onNotice} /> : null}
          {tab === "transitions" ? <TransitionsPanel onNotice={onNotice} /> : null}
          {tab === "text" ? <TextPanel onNotice={onNotice} /> : null}
          {tab === "audio" ? <AudioPanel onNotice={onNotice} /> : null}
          {tab === "color" ? <ColorPanel onNotice={onNotice} /> : null}
          {tab === "captions" ? <CaptionsPanel onNotice={onNotice} /> : null}
          {tab === "scopes" ? <ScopesPanel onNotice={onNotice} /> : null}
          {tab === "script" ? <ScriptPanel onNotice={onNotice} /> : null}
        </PanelBoundary>
      </div>
    </>
  );
}