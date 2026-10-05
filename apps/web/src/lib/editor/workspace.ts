/**
 * Mission 24 — workspace layouts + resizable panel sizes.
 * Mission 33 — extended for the real NLE shell: timeline height is now live,
 * rail/inspector collapse is persisted, and layout presets drive the whole dock
 * arrangement (previously `panels.preview` was declared but never read).
 *
 * Pure (no DOM): layouts decide which editor panels are visible, sizes are
 * persisted pixel widths/heights clamped to sane ranges. The React shell
 * (`components/editor/shell/EditorShell.tsx`) applies these; Node tests + the
 * zero-dep verify script exercise the pure helpers.
 */

export type LayoutId = "edit" | "review" | "minimal";

export interface LayoutPanels {
  browser: boolean;
  preview: boolean;
  inspector: boolean;
  timeline: boolean;
  bottom: boolean;
}

export interface LayoutDef {
  id: LayoutId;
  name: string;
  description: string;
  panels: LayoutPanels;
}

export const LAYOUTS: readonly LayoutDef[] = [
  {
    id: "edit",
    name: "Edit",
    description: "Browser + preview + inspector over the full timeline.",
    panels: { browser: true, preview: true, inspector: true, timeline: true, bottom: true },
  },
  {
    id: "review",
    name: "Review",
    description: "Large preview with inspector; browser and bottom panels hidden.",
    panels: { browser: false, preview: true, inspector: true, timeline: true, bottom: false },
  },
  {
    id: "minimal",
    name: "Minimal",
    description: "Timeline-first: side panels collapsed for small screens.",
    panels: { browser: false, preview: true, inspector: false, timeline: true, bottom: false },
  },
];

export const DEFAULT_LAYOUT: LayoutId = "edit";

export function isLayoutId(value: unknown): value is LayoutId {
  return value === "edit" || value === "review" || value === "minimal";
}

export function resolveLayout(id: unknown): LayoutDef {
  const found = LAYOUTS.find((l) => l.id === id);
  if (found) return found;
  return LAYOUTS[0] as LayoutDef;
}

export function listLayouts(): LayoutDef[] {
  return [...LAYOUTS];
}

/** Resizable shell sizes (px). Timeline height is the vertical split. */
export interface PanelSizes {
  leftPx: number;
  rightPx: number;
  timelinePx: number;
  /**
   * Mission 33 — `leftPx`/`rightPx` are the historical names for the rail and
   * inspector widths. They stay authoritative (and keep their original clamp
   * bounds) so existing stored sizes and tests keep working.
   */
}

export const DEFAULT_PANEL_SIZES: PanelSizes = {
  leftPx: 280,
  rightPx: 280,
  timelinePx: 320,
};

const MIN_SIDE = 180;
const MAX_SIDE = 480;
const MIN_TIMELINE = 180;
const MAX_TIMELINE = 720;

function clampNumber(value: number, min: number, max: number, fallback: number): number {
  if (!Number.isFinite(value)) return fallback;
  return Math.min(max, Math.max(min, Math.round(value)));
}

export function clampPanelSizes(input: Partial<PanelSizes> | null | undefined): PanelSizes {
  if (!input) return { ...DEFAULT_PANEL_SIZES };
  return {
    leftPx: clampNumber(
      input.leftPx ?? DEFAULT_PANEL_SIZES.leftPx,
      MIN_SIDE,
      MAX_SIDE,
      DEFAULT_PANEL_SIZES.leftPx,
    ),
    rightPx: clampNumber(
      input.rightPx ?? DEFAULT_PANEL_SIZES.rightPx,
      MIN_SIDE,
      MAX_SIDE,
      DEFAULT_PANEL_SIZES.rightPx,
    ),
    timelinePx: clampNumber(
      input.timelinePx ?? DEFAULT_PANEL_SIZES.timelinePx,
      MIN_TIMELINE,
      MAX_TIMELINE,
      DEFAULT_PANEL_SIZES.timelinePx,
    ),
  };
}

export function mergePanelSizes(base: PanelSizes, patch: Partial<PanelSizes>): PanelSizes {
  return clampPanelSizes({ ...base, ...patch });
}

/** Clamp bounds exposed for the shell's splitters and tests. */
export const PANEL_SIZE_LIMITS = {
  minSide: MIN_SIDE,
  maxSide: MAX_SIDE,
  minTimeline: MIN_TIMELINE,
  maxTimeline: MAX_TIMELINE,
} as const;

/* ---------------------------------------------------------------------------
   Mission 33 — dock collapse state. Persisted with the sizes so a reload
   restores the exact working arrangement.
   --------------------------------------------------------------------------- */

export interface PanelCollapsed {
  rail: boolean;
  inspector: boolean;
  timeline: boolean;
}

export const DEFAULT_PANEL_COLLAPSED: PanelCollapsed = {
  rail: false,
  inspector: false,
  timeline: false,
};

export function parseStoredCollapsed(raw: string | null | undefined): PanelCollapsed {
  if (typeof raw !== "string" || raw.trim() === "") return { ...DEFAULT_PANEL_COLLAPSED };
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) return { ...DEFAULT_PANEL_COLLAPSED };
    const record = parsed as Record<string, unknown>;
    return {
      rail: record.rail === true,
      inspector: record.inspector === true,
      timeline: record.timeline === true,
    };
  } catch {
    return { ...DEFAULT_PANEL_COLLAPSED };
  }
}

export function serializeCollapsed(collapsed: PanelCollapsed): string {
  return JSON.stringify({
    rail: collapsed.rail === true,
    inspector: collapsed.inspector === true,
    timeline: collapsed.timeline === true,
  });
}

/* ---------------------------------------------------------------------------
   Mission 33 — dock tabs. Each dock shows one surface at a time; only tabs
   whose capability exists are listed (no placeholder entries).
   --------------------------------------------------------------------------- */

export const RAIL_TABS = ["media", "effects", "transitions", "text", "audio", "color", "captions", "scopes", "script"] as const;
export type RailTab = (typeof RAIL_TABS)[number];

export const INSPECTOR_TABS = ["clip", "project", "transitions"] as const;
export type InspectorTab = (typeof INSPECTOR_TABS)[number];

export const DEFAULT_RAIL_TAB: RailTab = "media";
export const DEFAULT_INSPECTOR_TAB: InspectorTab = "clip";

export function isRailTab(value: unknown): value is RailTab {
  return typeof value === "string" && (RAIL_TABS as readonly string[]).includes(value);
}

export function isInspectorTab(value: unknown): value is InspectorTab {
  return typeof value === "string" && (INSPECTOR_TABS as readonly string[]).includes(value);
}

export interface DockTabs {
  rail: RailTab;
  inspector: InspectorTab;
}

export const DEFAULT_DOCK_TABS: DockTabs = {
  rail: DEFAULT_RAIL_TAB,
  inspector: DEFAULT_INSPECTOR_TAB,
};

export function parseStoredTabs(raw: string | null | undefined): DockTabs {
  if (typeof raw !== "string" || raw.trim() === "") return { ...DEFAULT_DOCK_TABS };
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) return { ...DEFAULT_DOCK_TABS };
    const record = parsed as Record<string, unknown>;
    return {
      rail: isRailTab(record.rail) ? record.rail : DEFAULT_RAIL_TAB,
      inspector: isInspectorTab(record.inspector) ? record.inspector : DEFAULT_INSPECTOR_TAB,
    };
  } catch {
    return { ...DEFAULT_DOCK_TABS };
  }
}

export function serializeTabs(tabs: DockTabs): string {
  return JSON.stringify({
    rail: isRailTab(tabs.rail) ? tabs.rail : DEFAULT_RAIL_TAB,
    inspector: isInspectorTab(tabs.inspector) ? tabs.inspector : DEFAULT_INSPECTOR_TAB,
  });
}

export const WORKSPACE_STORAGE_KEYS = {
  layout: "vicut.workspace.layout",
  sizes: "vicut.workspace.sizes",
  /** Mission 33 */
  collapsed: "vicut.workspace.collapsed",
  tabs: "vicut.workspace.tabs",
} as const;

export function parseStoredLayout(raw: string | null | undefined): LayoutId {
  if (typeof raw !== "string") return DEFAULT_LAYOUT;
  const trimmed = raw.trim().replace(/^"|"$/g, "");
  return isLayoutId(trimmed) ? trimmed : DEFAULT_LAYOUT;
}

export function parseStoredSizes(raw: string | null | undefined): PanelSizes {
  if (typeof raw !== "string" || raw.trim() === "") return { ...DEFAULT_PANEL_SIZES };
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) return { ...DEFAULT_PANEL_SIZES };
    return clampPanelSizes(parsed as Partial<PanelSizes>);
  } catch {
    return { ...DEFAULT_PANEL_SIZES };
  }
}

export function serializeSizes(sizes: PanelSizes): string {
  return JSON.stringify(clampPanelSizes(sizes));
}

/**
 * Mission 33 — apply a layout preset to concrete shell state. Presets now do
 * real work (the old `panels` flags were advisory only): each preset collapses
 * or restores the docks and nudges their sizes.
 */
export function applyLayoutPreset(
  id: LayoutId,
  current: { sizes: PanelSizes; collapsed: PanelCollapsed },
): { sizes: PanelSizes; collapsed: PanelCollapsed } {
  switch (id) {
    case "review":
      return {
        sizes: clampPanelSizes({ ...current.sizes, leftPx: 320, rightPx: 320 }),
        collapsed: { rail: true, inspector: false, timeline: false },
      };
    case "minimal":
      return {
        sizes: clampPanelSizes(current.sizes),
        collapsed: { rail: true, inspector: true, timeline: false },
      };
    case "edit":
    default:
      return {
        sizes: clampPanelSizes(current.sizes),
        collapsed: { ...DEFAULT_PANEL_COLLAPSED },
      };
  }
}

/**
 * Mission 33 — responsive dock arrangement for a given viewport width. The
 * shell calls this on mount and on resize: below the thresholds the side docks
 * start collapsed so the monitor and timeline keep the usable area (the old
 * layout had no responsive behaviour at all).
 */
export function layoutForWidth(widthPx: number): {
  collapseRail: boolean;
  collapseInspector: boolean;
} {
  const w = Number.isFinite(widthPx) ? widthPx : DEFAULT_PANEL_SIZES.leftPx * 6;
  return {
    // Under 900px there is no room for three columns beside the timeline.
    collapseRail: w < 900,
    // Under 1180px the inspector gives up its width first (rail stays, it
    // carries the media the user needs to keep working).
    collapseInspector: w < 1180,
  };
}