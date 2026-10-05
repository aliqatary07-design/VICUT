/**
 * Mission 33 — transient UI store.
 *
 * The editor store (`store.ts`) stays the single source of truth for the
 * *document*: project, selection, transport, bin, view. This store holds only
 * chrome state that is (a) not part of the document and (b) needed by more than
 * one panel — dock sizes/collapse, dock tabs, dialog routing, the transient
 * notice queue that replaces per-panel `onNotice` prop drilling.
 *
 * Design constraints honored here:
 * - Framework-free and DOM-free so it is unit-testable in the Node vitest
 *   project (`vitest.config.ts` runs `src/lib/**` in a node environment).
 * - Same subscribe/getSnapshot shape as the editor store, so React binds it
 *   with `useSyncExternalStore` and slices stay narrow: a dialog opening must
 *   not re-render the timeline.
 * - Persistence is injected by the shell (this module never touches storage),
 *   keeping the store pure and SSR-safe.
 */

import {
  clampPanelSizes,
  DEFAULT_DOCK_TABS,
  DEFAULT_PANEL_COLLAPSED,
  DEFAULT_PANEL_SIZES,
  isInspectorTab,
  isRailTab,
  serializeCollapsed,
  serializeSizes,
  serializeTabs,
  type InspectorTab,
  type PanelCollapsed,
  type PanelSizes,
  type RailTab,
} from "./workspace.ts";

/* -------------------------------------------------------------------------- */
/* Toasts (transient notices)                                                  */
/* -------------------------------------------------------------------------- */

export type ToastTone = "info" | "success" | "warning" | "error";

export interface Toast {
  id: number;
  tone: ToastTone;
  message: string;
  /** Optional single action (e.g. "Retry", "Back up"). */
  action?: { label: string; commandId: string };
  /** Milliseconds before auto-dismiss; 0 keeps it until dismissed. */
  ttlMs: number;
}

export const TOAST_TTL_MS = 3200;
export const TOAST_ERROR_TTL_MS = 8000;
export const MAX_VISIBLE_TOASTS = 4;

/* -------------------------------------------------------------------------- */
/* Dialogs                                                                     */
/* -------------------------------------------------------------------------- */

export const DIALOG_ROUTES = [
  "palette",
  "preferences",
  "shortcuts",
  "export",
  "none",
] as const;
export type DialogRoute = (typeof DIALOG_ROUTES)[number];

export function isDialogRoute(value: unknown): value is DialogRoute {
  return typeof value === "string" && (DIALOG_ROUTES as readonly string[]).includes(value);
}

/* -------------------------------------------------------------------------- */
/* Layout preset + guides                                                      */
/* -------------------------------------------------------------------------- */

export type LayoutPreset = "edit" | "review" | "minimal";

/** Monitor guides. Each is a real overlay drawn by the preview canvas. */
export interface Guides {
  safeArea: boolean;
  thirds: boolean;
}

export const DEFAULT_GUIDES: Guides = { safeArea: false, thirds: false };

/* -------------------------------------------------------------------------- */
/* UI slice                                                                    */
/* -------------------------------------------------------------------------- */

export interface UiState {
  sizes: PanelSizes;
  /** User intent: which docks the user collapsed. */
  collapsed: PanelCollapsed;
  /** Dock forcing from the viewport width (see `effectiveCollapsed`). */
  responsive: { rail: boolean; inspector: boolean };
  /** Panels the user explicitly toggled this session (overrides `responsive`). */
  touched: PanelCollapsed;
  railTab: RailTab;
  inspectorTab: InspectorTab;
  preset: LayoutPreset;
  dialog: DialogRoute;
  guides: Guides;
  /** Loop playback — shared by the toolbar toggle and the transport bar. */
  looping: boolean;
  toasts: Toast[];
}

export const DEFAULT_UI_STATE: UiState = {
  sizes: { ...DEFAULT_PANEL_SIZES },
  collapsed: { ...DEFAULT_PANEL_COLLAPSED },
  responsive: { rail: false, inspector: false },
  touched: { ...DEFAULT_PANEL_COLLAPSED },
  railTab: DEFAULT_DOCK_TABS.rail,
  inspectorTab: DEFAULT_DOCK_TABS.inspector,
  preset: "edit",
  dialog: "none",
  guides: { ...DEFAULT_GUIDES },
  looping: false,
  toasts: [],
};

/**
 * Effective visibility for a dock.
 *
 * A dock is collapsed when the user collapsed it, **or** when the viewport is
 * too narrow for it — unless the user explicitly toggled that dock this
 * session, in which case their intent wins until the viewport changes again.
 * Without this split a narrow window would permanently latch the docks closed
 * (the naive `collapsed || responsive` never clears).
 */
export function effectiveCollapsed(state: UiState, panel: keyof PanelCollapsed): boolean {
  if (state.touched[panel]) return state.collapsed[panel];
  if (panel === "timeline") return state.collapsed.timeline;
  return state.collapsed[panel] || state.responsive[panel];
}

/** Serialized shape used for persistence (no dialog, no toasts). */
export interface PersistedUiState {
  sizes: PanelSizes;
  collapsed: PanelCollapsed;
  railTab: RailTab;
  inspectorTab: InspectorTab;
  preset: LayoutPreset;
  guides: Guides;
  looping: boolean;
}

export function toPersisted(state: UiState): PersistedUiState {
  return {
    sizes: state.sizes,
    collapsed: state.collapsed,
    railTab: state.railTab,
    inspectorTab: state.inspectorTab,
    preset: state.preset,
    guides: state.guides,
    looping: state.looping,
  };
}

export function serializeUiState(state: UiState): string {
  return JSON.stringify({
    sizes: serializeSizes(state.sizes),
    collapsed: serializeCollapsed(state.collapsed),
    tabs: serializeTabs({ rail: state.railTab, inspector: state.inspectorTab }),
    preset: state.preset,
    guides: state.guides,
    looping: state.looping,
  });
}

/**
 * Restore a persisted UI state. Unknown/missing fields fall back to defaults;
 * the dialog and toasts always start clean (never restore an open modal) and
 * `responsive`/`touched` always start clean (viewport state is not persisted).
 */
export function parseUiState(raw: string | null | undefined): UiState {
  const base: UiState = {
    ...DEFAULT_UI_STATE,
    sizes: { ...DEFAULT_PANEL_SIZES },
    collapsed: { ...DEFAULT_PANEL_COLLAPSED },
    responsive: { rail: false, inspector: false },
    touched: { ...DEFAULT_PANEL_COLLAPSED },
    guides: { ...DEFAULT_GUIDES },
    looping: false,
    toasts: [],
  };
  if (typeof raw !== "string" || raw.trim() === "") return base;
  let parsed: Record<string, unknown>;
  try {
    const value: unknown = JSON.parse(raw);
    if (typeof value !== "object" || value === null) return base;
    parsed = value as Record<string, unknown>;
  } catch {
    return base;
  }
  const next: UiState = { ...base };
  if (typeof parsed.sizes === "string") {
    try {
      next.sizes = clampPanelSizes(JSON.parse(parsed.sizes) as Partial<PanelSizes>);
    } catch {
      next.sizes = { ...DEFAULT_PANEL_SIZES };
    }
  }
  if (typeof parsed.collapsed === "string") {
    try {
      const value: unknown = JSON.parse(parsed.collapsed);
      if (typeof value === "object" && value !== null) {
        const record = value as Record<string, unknown>;
        next.collapsed = {
          rail: record.rail === true,
          inspector: record.inspector === true,
          timeline: record.timeline === true,
        };
      }
    } catch {
      next.collapsed = { ...DEFAULT_PANEL_COLLAPSED };
    }
  }
  if (typeof parsed.tabs === "string") {
    try {
      const value: unknown = JSON.parse(parsed.tabs);
      if (typeof value === "object" && value !== null) {
        const record = value as Record<string, unknown>;
        if (isRailTab(record.rail)) next.railTab = record.rail;
        if (isInspectorTab(record.inspector)) next.inspectorTab = record.inspector;
      }
    } catch {
      next.railTab = DEFAULT_DOCK_TABS.rail;
      next.inspectorTab = DEFAULT_DOCK_TABS.inspector;
    }
  }
  if (parsed.preset === "edit" || parsed.preset === "review" || parsed.preset === "minimal") {
    next.preset = parsed.preset;
  }
  if (typeof parsed.guides === "object" && parsed.guides !== null) {
    const record = parsed.guides as Record<string, unknown>;
    next.guides = { safeArea: record.safeArea === true, thirds: record.thirds === true };
  }
  if (parsed.looping === true) next.looping = true;
  return next;
}

/* -------------------------------------------------------------------------- */
/* Store                                                                       */
/* -------------------------------------------------------------------------- */

export type UiListener = (state: UiState) => void;

export function createUiStore(initial: UiState = DEFAULT_UI_STATE) {
  let state: UiState = initial;
  const listeners = new Set<UiListener>();
  let nextToastId = 1;

  function emit(): void {
    for (const listener of listeners) listener(state);
  }

  function set(patch: Partial<UiState>): UiState {
    state = { ...state, ...patch };
    emit();
    return state;
  }

  return {
    subscribe(listener: UiListener): () => void {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    getSnapshot(): UiState {
      return state;
    },

    /* ---- sizes (always clamped; the timeline height is live now) ---- */
    setSize(patch: Partial<PanelSizes>): UiState {
      return set({ sizes: clampPanelSizes({ ...state.sizes, ...patch }) });
    },
    setSizes(sizes: PanelSizes): UiState {
      return set({ sizes: clampPanelSizes(sizes) });
    },

    /* ---- collapse (user intent; `responsive` forces a dock closed) ---- */
    setCollapsed(patch: Partial<PanelCollapsed>): UiState {
      const touched = { ...state.touched };
      for (const key of Object.keys(patch) as Array<keyof PanelCollapsed>) {
        if (typeof patch[key] === "boolean") touched[key] = true;
      }
      return set({ collapsed: { ...state.collapsed, ...patch }, touched });
    },
    /** Flip a dock and record it as an explicit user choice. */
    toggleCollapsed(key: keyof PanelCollapsed): UiState {
      const current = effectiveCollapsed(state, key);
      return set({
        collapsed: { ...state.collapsed, [key]: !current },
        touched: { ...state.touched, [key]: true },
      });
    },
    /** Set an explicit value (used by layout presets). */
    setPanelCollapsed(key: keyof PanelCollapsed, value: boolean): UiState {
      return set({
        collapsed: { ...state.collapsed, [key]: value },
        touched: { ...state.touched, [key]: true },
      });
    },
    /** Viewport forcing, recomputed on resize. Never marks a panel touched. */
    setResponsive(patch: { rail?: boolean; inspector?: boolean }): UiState {
      return set({
        responsive: {
          rail: patch.rail ?? state.responsive.rail,
          inspector: patch.inspector ?? state.responsive.inspector,
        },
      });
    },

    /* ---- transport-adjacent UI flag ---- */
    setLooping(looping: boolean): UiState {
      return state.looping === looping ? state : set({ looping });
    },
    toggleLooping(): UiState {
      return set({ looping: !state.looping });
    },

    /* ---- tabs ---- */
    setRailTab(tab: unknown): UiState {
      if (!isRailTab(tab)) return state;
      return set({ railTab: tab });
    },
    setInspectorTab(tab: unknown): UiState {
      if (!isInspectorTab(tab)) return state;
      return set({ inspectorTab: tab });
    },

    /* ---- preset ---- */
    setPreset(preset: LayoutPreset): UiState {
      return set({ preset });
    },

    /* ---- dialogs ---- */
    openDialog(dialog: DialogRoute): UiState {
      if (!isDialogRoute(dialog) || dialog === "none") return set({ dialog: "none" });
      return set({ dialog });
    },
    closeDialog(): UiState {
      return state.dialog === "none" ? state : set({ dialog: "none" });
    },
    toggleDialog(dialog: DialogRoute): UiState {
      if (!isDialogRoute(dialog) || dialog === "none") return state;
      return set({ dialog: state.dialog === dialog ? "none" : dialog });
    },

    /* ---- guides ---- */
    toggleGuide(key: keyof Guides): UiState {
      return set({ guides: { ...state.guides, [key]: !state.guides[key] } });
    },

    /* ---- toasts ---- */
    /**
     * Raise a transient notice. Replaces the old `flash()` prop chain: any
     * component can call this without owning a callback prop.
     */
    pushToast(input: {
      message: string;
      tone?: ToastTone;
      ttlMs?: number;
      action?: Toast["action"];
    }): number {
      const tone: ToastTone = input.tone ?? "info";
      const toast: Toast = {
        id: nextToastId++,
        tone,
        message: input.message,
        ttlMs:
          input.ttlMs ?? (tone === "error" ? TOAST_ERROR_TTL_MS : TOAST_TTL_MS),
        ...(input.action ? { action: input.action } : {}),
      };
      // Cap the stack so a burst of notices cannot cover the monitor.
      const kept = state.toasts.length >= MAX_VISIBLE_TOASTS ? state.toasts.slice(1) : state.toasts;
      set({ toasts: [...kept, toast] });
      return toast.id;
    },
    dismissToast(id: number): UiState {
      if (!state.toasts.some((t) => t.id === id)) return state;
      return set({ toasts: state.toasts.filter((t) => t.id !== id) });
    },
    clearToasts(): UiState {
      return state.toasts.length === 0 ? state : set({ toasts: [] });
    },

    /* ---- hydration (used once by the shell on mount) ---- */
    hydrate(next: UiState): UiState {
      state = {
        ...next,
        dialog: "none",
        toasts: [],
        responsive: { rail: false, inspector: false },
        touched: { rail: false, inspector: false, timeline: false },
      };
      emit();
      return state;
    },
  };
}

export type UiStore = ReturnType<typeof createUiStore>;

/** App-wide UI store instance (mirrors the `editorStore` singleton pattern). */
export const uiStore = createUiStore();