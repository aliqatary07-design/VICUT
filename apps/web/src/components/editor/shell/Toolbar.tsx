import {
  Copy,
  Diamond,
  Gauge,
  Grid2x2,
  Keyboard,
  Magnet,
  MonitorPlay,
  PanelBottom,
  PanelLeft,
  PanelRight,
  Play,
  Redo2,
  Scissors,
  Settings,
  Trash2,
  Undo2,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { IconButton } from "#/components/design/IconButton.tsx";
import { Separator } from "#/components/ui/separator.tsx";
import { Tooltip, TooltipContent, TooltipTrigger } from "#/components/ui/tooltip.tsx";

/**
 * Mission 33 — editor action bar.
 *
 * Every control is wired to a real store/UI action and disabled from real state
 * (no selection, nothing to undo, no project). Where a capability exists in the
 * engine but has no UI yet, the item is simply absent rather than present and
 * inert — Mission 33 must not ship dead controls.
 */
export interface ToolbarProps {
  /** Editing actions. */
  canUndo: boolean;
  canRedo: boolean;
  hasSelection: boolean;
  hasProject: boolean;
  /** View state. */
  snap: boolean;
  /** Layout/UI state. */
  guides: { safeArea: boolean; thirds: boolean };
  loop: boolean;
  onTogglePlay: () => void;
  onToggleSnap: () => void;
  onToggleGuide: (key: "safeArea" | "thirds") => void;
  onToggleLoop: () => void;
  onZoom: (direction: "in" | "out") => void;
  onUndo: () => void;
  onRedo: () => void;
  onSplit: () => void;
  onDuplicate: () => void;
  onDelete: () => void;
  onAddMarker: () => void;
  onTogglePanel: (panel: "rail" | "inspector" | "timeline") => void;
  onOpenPreferences: () => void;
  onOpenShortcuts: () => void;
}

export function Toolbar(props: ToolbarProps) {
  return (
    <div
      role="toolbar"
      aria-label="Editor actions"
      className="flex h-[var(--vicut-toolbar-h)] shrink-0 items-center gap-1 border-b border-[var(--vicut-chrome-line)] bg-[var(--vicut-panel)] px-2"
    >
      <ToolbarButton icon={Scissors} label="Split at playhead" shortcut="S" disabled={!props.hasSelection || !props.hasProject} onClick={props.onSplit} />
      <ToolbarButton icon={Copy} label="Duplicate selection" shortcut="Ctrl+D" disabled={!props.hasSelection} onClick={props.onDuplicate} />
      <ToolbarButton icon={Trash2} label="Delete selection" shortcut="Del" destructive disabled={!props.hasSelection} onClick={props.onDelete} />
      <Separator orientation="vertical" className="mx-1 h-5" />
      <ToolbarButton icon={Undo2} label="Undo" shortcut="Ctrl+Z" disabled={!props.canUndo} onClick={props.onUndo} />
      <ToolbarButton icon={Redo2} label="Redo" shortcut="Ctrl+Shift+Z" disabled={!props.canRedo} onClick={props.onRedo} />
      <Separator orientation="vertical" className="mx-1 h-5" />

      <ToolbarButton
        icon={Magnet}
        label={props.snap ? "Snapping on" : "Snapping off"}
        shortcut="palette"
        pressed={props.snap}
        onClick={props.onToggleSnap}
      />
      <ToolbarButton
        icon={Gauge}
        label={props.loop ? "Loop playback on" : "Loop playback off"}
        pressed={props.loop}
        onClick={props.onToggleLoop}
      />
      <ToolbarButton icon={Diamond} label="Add marker at playhead" shortcut="M" disabled={!props.hasProject} onClick={props.onAddMarker} />
      <Separator orientation="vertical" className="mx-1 h-5" />

      <ToolbarButton icon={Play} label="Play / pause" shortcut="Space" onClick={props.onTogglePlay} />
      <ToolbarButton icon={ZoomOut} label="Zoom timeline out" shortcut="-" onClick={() => props.onZoom("out")} />
      <ToolbarButton icon={ZoomIn} label="Zoom timeline in" shortcut="+" onClick={() => props.onZoom("in")} />
      <Separator orientation="vertical" className="mx-1 h-5" />

      <ToolbarButton
        icon={Grid2x2}
        label={props.guides.thirds ? "Hide rule of thirds" : "Show rule of thirds"}
        pressed={props.guides.thirds}
        onClick={() => props.onToggleGuide("thirds")}
      />
      <ToolbarButton
        icon={MonitorPlay}
        label={props.guides.safeArea ? "Hide title-safe guides" : "Show title-safe guides"}
        pressed={props.guides.safeArea}
        onClick={() => props.onToggleGuide("safeArea")}
      />
      <Separator orientation="vertical" className="mx-1 h-5" />

      <ToolbarButton icon={PanelLeft} label="Toggle media panel" onClick={() => props.onTogglePanel("rail")} />
      <ToolbarButton icon={PanelRight} label="Toggle inspector panel" onClick={() => props.onTogglePanel("inspector")} />
      <ToolbarButton icon={PanelBottom} label="Toggle timeline panel" onClick={() => props.onTogglePanel("timeline")} />
      <span className="flex-1" />

      <ToolbarButton icon={Keyboard} label="Keyboard shortcuts" shortcut="?" onClick={props.onOpenShortcuts} />
      <ToolbarButton icon={Settings} label="Preferences" shortcut="Ctrl+," onClick={props.onOpenPreferences} />
    </div>
  );
}

/**
 * Toolbar item with a real tooltip (label + shortcut) — the tooltip replaces
 * the old `Hint` wrapper for icon-only chrome buttons.
 */
function ToolbarButton({
  icon,
  label,
  shortcut,
  onClick,
  disabled,
  pressed,
  destructive,
}: {
  icon: LucideIcon;
  label: string;
  shortcut?: string;
  onClick: () => void;
  disabled?: boolean;
  pressed?: boolean;
  destructive?: boolean;
}) {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <IconButton
            icon={icon}
            label={label}
            variant={pressed ? "secondary" : destructive ? "destructive" : "ghost"}
            disabled={disabled}
            aria-pressed={pressed}
            onClick={onClick}
          />
        }
      />
      <TooltipContent side="bottom" sideOffset={6}>
        <span>{label}</span>
        {shortcut && shortcut !== "palette" ? (
          <kbd className="ml-1.5 font-[family-name:var(--vicut-timecode)] text-[10px] opacity-80">
            {shortcut}
          </kbd>
        ) : null}
      </TooltipContent>
    </Tooltip>
  );
}