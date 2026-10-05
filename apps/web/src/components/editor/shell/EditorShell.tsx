import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  applyLayoutPreset,
  editorStore,
  effectiveCollapsed,
  layoutForWidth,
  PANEL_SIZE_LIMITS,
  parseUiState,
  uiStore,
  WORKSPACE_STORAGE_KEYS,
  type LayoutPreset,
  type Preferences,
  type Project,
  type SaveStatus,
} from "#/lib/editor/index.ts";
import { useUiState } from "../useUiState.ts";
import { useDocState, useViewState } from "../useEditor.ts";
import { BrandMark, MenuBar, menuGroup, menuSeparator, type MenuDef } from "./MenuBar.tsx";
import { Toolbar } from "./Toolbar.tsx";
import { StatusBar } from "./StatusBar.tsx";
import { Toaster } from "./Toaster.tsx";
import { Splitter } from "#/components/design/Splitter.tsx";
import { RailPanel } from "./RailPanel.tsx";
import { RailCollapsed } from "./RailCollapsed.tsx";
import { InspectorDock } from "./InspectorDock.tsx";
import { InspectorCollapsed } from "./InspectorCollapsed.tsx";
import { PreviewPanel } from "../PreviewPanel.tsx";
import { TimelineCollapsed, TimelineDock } from "./TimelineDock.tsx";
import { ShellDialogs } from "./ShellDialogs.tsx";
import { MonitorHeader } from "./MonitorHeader.tsx";

/**
 * Mission 33 — the VICUT editor application shell.
 *
 * Architecture (docs/UI-UX-AUDIT.md §16–18):
 * - The shell owns the viewport (`100dvh`, internal scroll regions only). The
 *   previous layout was a centred `max-width:1280` page with page-level scroll,
 *   which is why the editor read as a web page rather than an NLE.
 * - Layout, collapse, dock tabs, dialogs and notices live in the transient UI
 *   store (`lib/editor/ui-store.ts`) — never in this file's state and never in
 *   the editor store. The editor store remains the single source of truth for
 *   the document.
 * - Panels receive callbacks (`onNotice`, `onCommand`) and own no chrome state,
 *   so dragging a splitter or raising a notice cannot re-render timeline lanes.
 * - Menu, toolbar, palette and keyboard all dispatch through the same
 *   `onCommand`, giving exactly one implementation per action.
 */
export interface EditorShellProps {
  project: Project;
  saveStatus: SaveStatus;
  /** Dispatch an `EditorCommandId` (palette, menus, toolbar, shortcuts). */
  onCommand: (commandId: string) => void;
  /** Panel notices → toast stack. */
  onNotice: (message: string) => void;
  /**
   * Run the transport's play/pause. The toolbar and menu must not call
   * `editorStore.setPlaying` directly: the monitor owns the audio engine and the
   * clock-source flag, so bypassing it would silently play silent.
   */
  onTogglePlay: () => void;
  /** Retry a failed/offline durable save (status bar action). */
  onRetrySave?: () => void;
  /** Back the project up as JSON (status bar action). */
  onBackup?: () => void;
  /** Preferences the shell itself needs. */
  showWaveforms: boolean;
  /** Preferences for the preferences dialog (owned by the route). */
  prefs: Preferences;
  onPatchPrefs: (patch: Partial<Preferences>) => void;
}

export function EditorShell({
  project,
  saveStatus,
  onCommand,
  onNotice,
  onTogglePlay,
  onRetrySave,
  onBackup,
  showWaveforms,
  prefs,
  onPatchPrefs,
}: EditorShellProps) {
  const ui = useUiState();
  const { selectedClipIds } = useDocState();
  const { pxPerSecond, snap } = useViewState();
  // The toolbar play button is driven by the loop/transport flags already in the
  // UI slice, and the real play/pause goes through `onTogglePlay` → the monitor.
  // The shell deliberately does NOT subscribe to the transport slice: at 60 Hz
  // that would re-render the whole app on every tick.
  const hydrated = useRef(false);
  const bucket = useViewportBucket();

  /* ---- hydrate the persisted workspace once ---- */
  useEffect(() => {
    if (hydrated.current) return;
    hydrated.current = true;
    try {
      // Mission 24 wrote sizes/collapsed/tabs/layout under separate keys;
      // fold them into the combined v2 shape so an existing workspace survives.
      const combined = JSON.stringify({
        sizes: window.localStorage.getItem(WORKSPACE_STORAGE_KEYS.sizes),
        collapsed: window.localStorage.getItem(WORKSPACE_STORAGE_KEYS.collapsed),
        tabs: window.localStorage.getItem(WORKSPACE_STORAGE_KEYS.tabs),
        preset: window.localStorage.getItem(WORKSPACE_STORAGE_KEYS.layout)?.replace(/"/g, ""),
      });
      uiStore.hydrate(parseUiState(combined));
    } catch {
      // Private mode / quota — the store already holds defaults.
    }
  }, []);

  /* ---- persist the workspace (debounced: one write per gesture) ---- */
  useEffect(() => {
    if (!hydrated.current) return;
    const timer = window.setTimeout(() => {
      try {
        window.localStorage.setItem(WORKSPACE_STORAGE_KEYS.sizes, JSON.stringify(ui.sizes));
        window.localStorage.setItem(WORKSPACE_STORAGE_KEYS.collapsed, JSON.stringify(ui.collapsed));
        window.localStorage.setItem(
          WORKSPACE_STORAGE_KEYS.tabs,
          JSON.stringify({ rail: ui.railTab, inspector: ui.inspectorTab }),
        );
        window.localStorage.setItem(WORKSPACE_STORAGE_KEYS.layout, JSON.stringify(ui.preset));
      } catch {
        // Best-effort: layout still works for the session.
      }
    }, 250);
    return () => window.clearTimeout(timer);
  }, [ui.sizes, ui.collapsed, ui.railTab, ui.inspectorTab, ui.preset]);

  /* ---- responsive forcing ---- */
  useEffect(() => {
    const apply = (): void => {
      const hint = layoutForWidth(window.innerWidth);
      uiStore.setResponsive({ rail: hint.collapseRail, inspector: hint.collapseInspector });
    };
    apply();
    window.addEventListener("resize", apply);
    return () => window.removeEventListener("resize", apply);
  }, []);

  /* ---- actions ---- */
  const setPreset = useCallback((preset: LayoutPreset) => {
    const current = uiStore.getSnapshot();
    const next = applyLayoutPreset(preset, { sizes: current.sizes, collapsed: current.collapsed });
    uiStore.setSizes(next.sizes);
    uiStore.setPanelCollapsed("rail", next.collapsed.rail);
    uiStore.setPanelCollapsed("inspector", next.collapsed.inspector);
    uiStore.setPanelCollapsed("timeline", next.collapsed.timeline);
    uiStore.setPreset(preset);
    uiStore.pushToast({ message: `Workspace: ${preset}`, tone: "info", ttlMs: 1500 });
  }, []);

  const togglePanel = useCallback((panel: "rail" | "inspector" | "timeline") => {
    uiStore.toggleCollapsed(panel);
  }, []);

  const toggleGuide = useCallback((key: "safeArea" | "thirds") => {
    uiStore.toggleGuide(key);
  }, []);

  const railHidden = effectiveCollapsed(ui, "rail");
  const inspectorHidden = effectiveCollapsed(ui, "inspector");
  const timelineHidden = effectiveCollapsed(ui, "timeline");

  const menus = useMemo<MenuDef[]>(
    () =>
      buildMenus({
        project,
        preset: ui.preset,
        railHidden,
        inspectorHidden,
        timelineHidden,
        guides: ui.guides,
        canUndo: editorStore.canUndo(),
        canRedo: editorStore.canRedo(),
hasSelection: selectedClipIds.length > 0,
        onCommand,
        onTogglePlay,
        onPreset: setPreset,
        onTogglePanel: togglePanel,
        onToggleGuide: toggleGuide,
        onToggleSnap: () => editorStore.setSnap(!editorStore.getState().snap),
        onToggleWaveforms: () => onCommand("toggle-waveforms"),
      }),
    [
      project,
      ui.preset,
      ui.guides,
      railHidden,
      inspectorHidden,
      timelineHidden,
      selectedClipIds.length,
      onCommand,
      onTogglePlay,
      setPreset,
      togglePanel,
      toggleGuide,
    ],
  );

  return (
    <div className="vicut-app" data-vicut-shell="">
      <MenuBar
        brand={<BrandMark />}
        menus={menus}
        onOpenPalette={() => uiStore.openDialog("palette")}
        trailing={
          <span className="mr-1 hidden items-center gap-2 text-[11px] text-muted-foreground md:flex">
            <span className="max-w-40 truncate" title={project.name}>
              {project.name}
            </span>
            <span className="font-[family-name:var(--vicut-timecode)] tabular-nums">
              {project.width}×{project.height}
            </span>
          </span>
        }
      />

<Toolbar
        canUndo={editorStore.canUndo()}
        canRedo={editorStore.canRedo()}
        hasSelection={selectedClipIds.length > 0}
        hasProject={Boolean(project)}
        snap={snap}
        guides={ui.guides}
        loop={ui.looping}
        onTogglePlay={onTogglePlay}
        onToggleSnap={() => editorStore.setSnap(!editorStore.getState().snap)}
        onToggleGuide={toggleGuide}
        onToggleLoop={() => {
          uiStore.toggleLooping();
          const on = uiStore.getSnapshot().looping;
          uiStore.pushToast({
            message: on ? "Loop playback on" : "Loop playback off",
            tone: "info",
            ttlMs: 1500,
          });
        }}
        onZoom={(direction) => {
          const state = editorStore.getState();
          editorStore.setZoom(direction === "in" ? state.pxPerSecond * 1.25 : state.pxPerSecond / 1.25);
        }}
        onUndo={() => onCommand("undo")}
        onRedo={() => onCommand("redo")}
        onSplit={() => onCommand("split-at-playhead")}
        onDuplicate={() => onCommand("duplicate")}
        onDelete={() => onCommand("delete-selection")}
        onAddMarker={() => onCommand("add-marker")}
        onTogglePanel={togglePanel}
        onOpenPreferences={() => uiStore.openDialog("preferences")}
        onOpenShortcuts={() => uiStore.openDialog("shortcuts")}
      />

      <div className="vicut-app-main">
        {/* ---- left dock ---- */}
        {railHidden ? (
          <RailCollapsed onExpand={() => uiStore.setPanelCollapsed("rail", false)} />
        ) : (
          <>
            <div
              className="vicut-dock"
              style={{ width: ui.sizes.leftPx }}
              role="region"
              aria-label="Media panel"
            >
              <RailPanel
                tab={ui.railTab}
                onTabChange={(tab) => uiStore.setRailTab(tab)}
                onCollapse={() => togglePanel("rail")}
                onNotice={onNotice}
              />
            </div>
            <Splitter
              label="Resize media panel"
              value={ui.sizes.leftPx}
              min={PANEL_SIZE_LIMITS.minSide}
              max={PANEL_SIZE_LIMITS.maxSide}
              orientation="vertical"
              onChange={(leftPx) => uiStore.setSize({ leftPx })}
            />
          </>
        )}

        {/* ---- center: monitor over the timeline dock ---- */}
        <div className="flex min-h-0 min-w-0 flex-col">
          <section className="vicut-dock min-h-0 flex-1" role="region" aria-label="Preview">
            <MonitorHeader
              project={project}
              onOpenExport={() => onCommand("export-mp4")}
              onToggleTimeline={() => togglePanel("timeline")}
              timelineHidden={timelineHidden}
              onSetAspect={(w, h) => {
                editorStore.setProjectDimensions(w, h);
                uiStore.pushToast({ message: `Canvas set to ${w}×${h}`, tone: "info" });
              }}
            />
            <PreviewPanel onNotice={onNotice} />
          </section>

          {timelineHidden ? (
            <TimelineCollapsed onExpand={() => uiStore.setPanelCollapsed("timeline", false)} />
          ) : (
            <>
              <Splitter
                label="Resize timeline panel"
                value={ui.sizes.timelinePx}
                min={PANEL_SIZE_LIMITS.minTimeline}
                max={PANEL_SIZE_LIMITS.maxTimeline}
                orientation="horizontal"
                onChange={(timelinePx) => uiStore.setSize({ timelinePx })}
              />
              <section
                className="vicut-dock shrink-0"
                style={{ height: ui.sizes.timelinePx }}
                role="region"
                aria-label="Timeline dock"
              >
                <TimelineDock
                  snap={snap}
                  onToggleSnap={() => editorStore.setSnap(!editorStore.getState().snap)}
                  onCollapse={() => togglePanel("timeline")}
                  onNotice={onNotice}
                  showWaveforms={showWaveforms}
                />
              </section>
            </>
          )}
        </div>

        {/* ---- right dock ---- */}
        {inspectorHidden ? (
          <InspectorCollapsed onExpand={() => uiStore.setPanelCollapsed("inspector", false)} />
        ) : (
          <>
            <Splitter
              label="Resize inspector panel"
              value={ui.sizes.rightPx}
              min={PANEL_SIZE_LIMITS.minSide}
              max={PANEL_SIZE_LIMITS.maxSide}
              orientation="vertical"
              onChange={(rightPx) => uiStore.setSize({ rightPx })}
            />
            <div
              className="vicut-dock"
              style={{ width: ui.sizes.rightPx }}
              role="region"
              aria-label="Inspector panel"
            >
              <InspectorDock
                tab={ui.inspectorTab}
                onTabChange={(tab) => uiStore.setInspectorTab(tab)}
                onCollapse={() => togglePanel("inspector")}
                onNotice={onNotice}
              />
            </div>
          </>
        )}
      </div>

      <StatusBar
        project={project}
        saveStatus={saveStatus}
        offline={typeof navigator !== "undefined" ? navigator.onLine === false : false}
        selectionCount={selectedClipIds.length}
        pxPerSecond={pxPerSecond}
        viewportBucket={bucket}
        {...(saveStatus.kind === "error" || saveStatus.kind === "offline"
          ? { onRetrySave: onRetrySave, onBackup: onBackup }
          : {})}
      />

      <ShellDialogs
        onCommand={onCommand}
        prefs={prefs}
        onPatchPrefs={onPatchPrefs}
        onNotice={onNotice}
      />
      <Toaster onRunCommand={onCommand} />
    </div>
  );
}

/**
 * Viewport bucket, recomputed only when the bucket changes (a resize listener
 * that fires on every pixel would re-render the shell continuously).
 */
function useViewportBucket(): "compact" | "medium" | "wide" {
  const [bucket, setBucket] = useState<"compact" | "medium" | "wide">(() =>
    typeof window === "undefined" ? "wide" : bucketFor(window.innerWidth),
  );
  useEffect(() => {
    const onResize = (): void => {
      const next = typeof window === "undefined" ? "wide" : bucketFor(window.innerWidth);
      setBucket((prev) => (prev === next ? prev : next));
    };
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  return bucket;
}

function bucketFor(width: number): "compact" | "medium" | "wide" {
  const hint = layoutForWidth(width);
  if (hint.collapseRail) return "compact";
  if (hint.collapseInspector) return "medium";
  return "wide";
}

/* ---------------------------------------------------------------------------
 * Menu definitions.
 *
 * Every entry is wired to a real action or explicitly disabled with a reason.
 * Capabilities that exist in the engine but have no UI yet (templates,
 * adjustment layers, multicam, compound clips, proxy workflow) are intentionally
 * absent rather than present and inert.
 * --------------------------------------------------------------------------- */
function buildMenus(ctx: {
  project: Project;
  preset: LayoutPreset;
  railHidden: boolean;
  inspectorHidden: boolean;
  timelineHidden: boolean;
  guides: { safeArea: boolean; thirds: boolean };
  canUndo: boolean;
  canRedo: boolean;
  hasSelection: boolean;
  onCommand: (id: string) => void;
  onTogglePlay: () => void;
  onPreset: (preset: LayoutPreset) => void;
  onTogglePanel: (panel: "rail" | "inspector" | "timeline") => void;
  onToggleGuide: (key: "safeArea" | "thirds") => void;
  onToggleSnap: () => void;
  onToggleWaveforms: () => void;
}): MenuDef[] {
  return [
    {
      id: "file",
      label: "File",
      items: [
        { label: "New project", onSelect: () => ctx.onCommand("new-project") },
        { label: "Import project JSON…", onSelect: () => ctx.onCommand("import-json") },
        menuSeparator(),
        { label: "Export project JSON", onSelect: () => ctx.onCommand("export-json") },
        { label: "Export edit decision list", onSelect: () => ctx.onCommand("export-edl") },
        { label: "Export MP4…", onSelect: () => ctx.onCommand("export-mp4") },
        {
          label: "Storyboard WebM (debug)",
          onSelect: () => ctx.onCommand("export-webm"),
        },
      ],
    },
    {
      id: "edit",
      label: "Edit",
      items: [
        { label: "Undo", shortcut: "Ctrl+Z", disabled: !ctx.canUndo, onSelect: () => ctx.onCommand("undo") },
        {
          label: "Redo",
          shortcut: "Ctrl+Shift+Z",
          disabled: !ctx.canRedo,
          onSelect: () => ctx.onCommand("redo"),
        },
        menuSeparator(),
        {
          label: "Cut",
          shortcut: "Ctrl+X",
          disabled: !ctx.hasSelection,
          onSelect: () => ctx.onCommand("cut"),
        },
        {
          label: "Copy",
          shortcut: "Ctrl+C",
          disabled: !ctx.hasSelection,
          onSelect: () => ctx.onCommand("copy"),
        },
        { label: "Paste at playhead", shortcut: "Ctrl+V", onSelect: () => ctx.onCommand("paste") },
        {
          label: "Duplicate",
          shortcut: "Ctrl+D",
          disabled: !ctx.hasSelection,
          onSelect: () => ctx.onCommand("duplicate"),
        },
        {
          label: "Delete selection",
          shortcut: "Del",
          destructive: true,
          disabled: !ctx.hasSelection,
          onSelect: () => ctx.onCommand("delete-selection"),
        },
        menuSeparator(),
        { label: "Select all clips", shortcut: "Ctrl+A", onSelect: () => ctx.onCommand("select-all") },
        { label: "Clear selection", shortcut: "Esc", onSelect: () => ctx.onCommand("clear-selection") },
      ],
    },
    {
      id: "clip",
      label: "Clip",
      items: [
        menuGroup("Transport"),
        { label: "Play / pause", shortcut: "Space", onSelect: ctx.onTogglePlay },
        { label: "Stop", onSelect: () => ctx.onCommand("stop") },
        menuSeparator(),
        menuGroup("Timeline"),
        { label: "Add overlay lane", onSelect: () => ctx.onCommand("add-overlay-track") },
        { label: "Add audio lane", onSelect: () => ctx.onCommand("add-audio-track") },
        menuSeparator(),
        {
          label: "Split at playhead",
          shortcut: "S",
          disabled: !ctx.hasSelection,
          onSelect: () => ctx.onCommand("split-at-playhead"),
        },
        {
          label: "Advanced edits (roll · slip · slide · ripple)",
          onSelect: () => ctx.onCommand("focus-advanced-edits"),
        },
        menuSeparator(),
        menuGroup("Markers"),
        { label: "Add marker", shortcut: "M", onSelect: () => ctx.onCommand("add-marker") },
        { label: "Previous marker", shortcut: ";", onSelect: () => ctx.onCommand("prev-marker") },
        { label: "Next marker", shortcut: "'", onSelect: () => ctx.onCommand("next-marker") },
      ],
    },
    {
      id: "sequence",
      label: "Sequence",
      items: [
        menuGroup("Properties"),
        { label: "Project settings", onSelect: () => ctx.onCommand("focus-project-settings") },
        { label: "Canvas background", onSelect: () => ctx.onCommand("focus-canvas-background") },
        menuSeparator(),
        menuGroup("Transitions"),
        { label: "Transition list", onSelect: () => ctx.onCommand("focus-transitions") },
      ],
    },
    {
      id: "view",
      label: "View",
      items: [
        menuGroup("Workspace"),
        { label: "Edit layout", shortcut: "1", onSelect: () => ctx.onPreset("edit") },
        { label: "Review layout", shortcut: "2", onSelect: () => ctx.onPreset("review") },
        { label: "Minimal layout", shortcut: "3", onSelect: () => ctx.onPreset("minimal") },
        menuSeparator(),
        menuGroup("Panels"),
        {
          label: ctx.railHidden ? "Show media panel" : "Hide media panel",
          onSelect: () => ctx.onTogglePanel("rail"),
        },
        {
          label: ctx.inspectorHidden ? "Show inspector" : "Hide inspector",
          onSelect: () => ctx.onTogglePanel("inspector"),
        },
        {
          label: ctx.timelineHidden ? "Show timeline" : "Hide timeline",
          onSelect: () => ctx.onTogglePanel("timeline"),
        },
        menuSeparator(),
        menuGroup("Timeline & monitor"),
        {
          label: ctx.guides.thirds ? "Hide rule of thirds" : "Show rule of thirds",
          onSelect: () => ctx.onToggleGuide("thirds"),
        },
        {
          label: ctx.guides.safeArea ? "Hide title-safe guides" : "Show title-safe guides",
          onSelect: () => ctx.onToggleGuide("safeArea"),
        },
        { label: "Toggle audio waveforms", onSelect: ctx.onToggleWaveforms },
      ],
    },
    {
      id: "window",
      label: "Window",
      items: [
        menuGroup("Docks"),
        {
          label: ctx.railHidden ? "Media ▸ show" : "Media ▸ hide",
          onSelect: () => ctx.onTogglePanel("rail"),
        },
        {
          label: ctx.inspectorHidden ? "Inspector ▸ show" : "Inspector ▸ hide",
          onSelect: () => ctx.onTogglePanel("inspector"),
        },
        {
          label: ctx.timelineHidden ? "Timeline ▸ show" : "Timeline ▸ hide",
          onSelect: () => ctx.onTogglePanel("timeline"),
        },
        menuSeparator(),
        menuGroup("Help"),
        { label: "Command palette", shortcut: "Ctrl+K", onSelect: () => ctx.onCommand("open-palette") },
        { label: "Keyboard shortcuts", shortcut: "?", onSelect: () => ctx.onCommand("toggle-help") },
        { label: "Preferences", shortcut: "Ctrl+,", onSelect: () => ctx.onCommand("open-preferences") },
      ],
    },
  ];
}