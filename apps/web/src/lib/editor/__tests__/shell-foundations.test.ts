/**
 * Mission 33 — editor shell foundations.
 *
 * Covers the new pure modules that make the app shell work:
 * - theme resolution (the Dark preference now actually paints)
 * - workspace layout presets/collapse/tabs + responsive buckets
 * - the transient UI store (sizes, collapse, tabs, dialogs, toasts, loop)
 * - effective dock visibility (user intent vs viewport forcing)
 * - the transport command registry (monitor owns playback)
 */
import { describe, expect, it } from "vitest";
import {
  applyDocumentTheme,
  isThemeChoice,
  resolveThemeState,
  systemPrefersDark,
  themeBootstrapScript,
} from "../theme.ts";
import {
  DEFAULT_PANEL_COLLAPSED,
  INSPECTOR_TABS,
  PANEL_SIZE_LIMITS,
  RAIL_TABS,
  applyLayoutPreset,
  isInspectorTab,
  isRailTab,
  layoutForWidth,
  parseStoredCollapsed,
  parseStoredTabs,
  serializeCollapsed,
  serializeTabs,
} from "../workspace.ts";
import {
  DIALOG_ROUTES,
  MAX_VISIBLE_TOASTS,
  TOAST_ERROR_TTL_MS,
  TOAST_TTL_MS,
  createUiStore,
  effectiveCollapsed,
  isDialogRoute,
  parseUiState,
  serializeUiState,
  toPersisted,
} from "../ui-store.ts";
import {
  __resetTransportActionsForTests,
  dispatchTransport,
  hasTransportActions,
  registerTransportActions,
} from "../transport-controller.ts";
import { DEFAULT_PREFERENCES } from "../preferences.ts";

describe("mission 33 theme", () => {
  it("resolves the preference into a dark/light decision", () => {
    expect(resolveThemeState("dark", false).dark).toBe(true);
    expect(resolveThemeState("light", true).dark).toBe(false);
    expect(resolveThemeState("system", true).dark).toBe(true);
    expect(resolveThemeState("system", false).dark).toBe(false);
  });

  it("falls back to dark for an unknown preference (never an unreadable light UI)", () => {
    const resolved = resolveThemeState("bogus", false);
    expect(resolved.attribute).toBe("dark");
    expect(resolved.dark).toBe(true);
  });

  it("is dark by default (Mission 33 flipped the default from system)", () => {
    expect(DEFAULT_PREFERENCES.theme).toBe("dark");
  });

  it("validates theme choices", () => {
    expect(isThemeChoice("dark")).toBe(true);
    expect(isThemeChoice("nope")).toBe(false);
  });

  it("never throws without a document (SSR safe)", () => {
    expect(() => applyDocumentTheme({ theme: "dark" })).not.toThrow();
    expect(systemPrefersDark()).toBeTypeOf("boolean");
  });

  it("bootstrap script carries the storage key and the dark class", () => {
    const script = themeBootstrapScript("vicut.preferences.v1");
    expect(script).toContain("vicut.preferences.v1");
    expect(script).toContain("classList.add('dark')");
    expect(script.startsWith("(function()")).toBe(true);
  });
});

describe("mission 33 workspace layout", () => {
  it("exposes stable panel-size limits", () => {
    expect(PANEL_SIZE_LIMITS.minSide).toBeGreaterThan(0);
    expect(PANEL_SIZE_LIMITS.maxTimeline).toBeGreaterThan(PANEL_SIZE_LIMITS.minTimeline);
  });

  it("layout presets really collapse/restore docks (the old flags were advisory)", () => {
    const base = { sizes: { leftPx: 280, rightPx: 280, timelinePx: 320 }, collapsed: { ...DEFAULT_PANEL_COLLAPSED } };
    expect(applyLayoutPreset("edit", base).collapsed).toEqual({ rail: false, inspector: false, timeline: false });
    expect(applyLayoutPreset("review", base).collapsed.rail).toBe(true);
    expect(applyLayoutPreset("review", base).collapsed.inspector).toBe(false);
    expect(applyLayoutPreset("minimal", base).collapsed.rail).toBe(true);
    expect(applyLayoutPreset("minimal", base).collapsed.inspector).toBe(true);
  });

  it("clamps preset sizes to the same bounds as manual drags", () => {
    const wide = { sizes: { leftPx: 9999, rightPx: 9999, timelinePx: 9999 }, collapsed: { ...DEFAULT_PANEL_COLLAPSED } };
    const applied = applyLayoutPreset("review", wide).sizes;
    expect(applied.leftPx).toBeLessThanOrEqual(PANEL_SIZE_LIMITS.maxSide);
    expect(applied.timelinePx).toBeLessThanOrEqual(PANEL_SIZE_LIMITS.maxTimeline);
  });

  it("responsive buckets collapse the docks a narrow viewport cannot fit", () => {
    expect(layoutForWidth(1600)).toEqual({ collapseRail: false, collapseInspector: false });
    expect(layoutForWidth(1000)).toEqual({ collapseRail: false, collapseInspector: true });
    expect(layoutForWidth(800)).toEqual({ collapseRail: true, collapseInspector: true });
  });

  it("round-trips collapse state and rejects junk", () => {
    const collapsed = { rail: true, inspector: false, timeline: true };
    expect(parseStoredCollapsed(serializeCollapsed(collapsed))).toEqual(collapsed);
    expect(parseStoredCollapsed("garbage")).toEqual(DEFAULT_PANEL_COLLAPSED);
    expect(parseStoredCollapsed(null)).toEqual(DEFAULT_PANEL_COLLAPSED);
  });

  it("dock tab ids are validated", () => {
    for (const tab of RAIL_TABS) expect(isRailTab(tab)).toBe(true);
    for (const tab of INSPECTOR_TABS) expect(isInspectorTab(tab)).toBe(true);
    expect(isRailTab("templates")).toBe(false);
    expect(isInspectorTab("audio")).toBe(false);
  });

  it("round-trips dock tabs and falls back per field", () => {
    const tabs: { rail: "scopes"; inspector: "transitions" } = {
      rail: "scopes",
      inspector: "transitions",
    };
    expect(parseStoredTabs(serializeTabs(tabs))).toEqual(tabs);
    expect(parseStoredTabs(JSON.stringify({ rail: "bogus", inspector: "project" }))).toEqual({
      rail: "media",
      inspector: "project",
    });
  });
});

describe("mission 33 ui store", () => {
  it("clamps sizes on every write", () => {
    const store = createUiStore();
    store.setSize({ leftPx: 10 });
    expect(store.getSnapshot().sizes.leftPx).toBe(PANEL_SIZE_LIMITS.minSide);
    store.setSizes({ leftPx: 5000, rightPx: 280, timelinePx: 320 });
    expect(store.getSnapshot().sizes.leftPx).toBe(PANEL_SIZE_LIMITS.maxSide);
  });

  it("records an explicit toggle so viewport forcing cannot override it", () => {
    const store = createUiStore();
    store.setResponsive({ rail: true });
    expect(effectiveCollapsed(store.getSnapshot(), "rail")).toBe(true);
    store.toggleCollapsed("rail");
    expect(effectiveCollapsed(store.getSnapshot(), "rail")).toBe(false);
  });

  it("a resize can collapse a dock the user never touched", () => {
    const store = createUiStore();
    store.setResponsive({ inspector: true });
    expect(effectiveCollapsed(store.getSnapshot(), "inspector")).toBe(true);
    store.setResponsive({ inspector: false });
    expect(effectiveCollapsed(store.getSnapshot(), "inspector")).toBe(false);
  });

  it("routes exactly one dialog at a time and toggles cleanly", () => {
    const store = createUiStore();
    expect(store.getSnapshot().dialog).toBe("none");
    store.openDialog("palette");
    expect(store.getSnapshot().dialog).toBe("palette");
    store.openDialog("export");
    expect(store.getSnapshot().dialog).toBe("export");
    store.toggleDialog("export");
    expect(store.getSnapshot().dialog).toBe("none");
    store.openDialog("not-a-dialog" as never);
    expect(store.getSnapshot().dialog).toBe("none");
  });

  it("validates dialog routes", () => {
    for (const route of DIALOG_ROUTES) expect(isDialogRoute(route)).toBe(true);
    expect(isDialogRoute("nope")).toBe(false);
  });

  it("caps the toast stack and errors live longer than info", () => {
    const store = createUiStore();
    for (let i = 0; i < MAX_VISIBLE_TOASTS + 3; i += 1) {
      store.pushToast({ message: `n${i}` });
    }
    const toasts = store.getSnapshot().toasts;
    expect(toasts.length).toBeLessThanOrEqual(MAX_VISIBLE_TOASTS);
    store.pushToast({ message: "boom", tone: "error" });
    const error = store.getSnapshot().toasts.at(-1);
    expect(error?.tone).toBe("error");
    expect(error?.ttlMs).toBe(TOAST_ERROR_TTL_MS);
    expect(store.getSnapshot().toasts[0]?.ttlMs).toBe(TOAST_TTL_MS);
  });

  it("dismisses a toast by id and clears the stack", () => {
    const store = createUiStore();
    const id = store.pushToast({ message: "hello" });
    store.dismissToast(id);
    expect(store.getSnapshot().toasts).toHaveLength(0);
    store.pushToast({ message: "a" });
    store.clearToasts();
    expect(store.getSnapshot().toasts).toHaveLength(0);
  });

  it("guides and loop are togglable state", () => {
    const store = createUiStore();
    store.toggleGuide("safeArea");
    expect(store.getSnapshot().guides.safeArea).toBe(true);
    store.toggleGuide("safeArea");
    expect(store.getSnapshot().guides.safeArea).toBe(false);
    store.toggleLooping();
    expect(store.getSnapshot().looping).toBe(true);
  });

  it("notifies subscribers on every change", () => {
    const store = createUiStore();
    let calls = 0;
    const off = store.subscribe(() => {
      calls += 1;
    });
    store.setRailTab("scopes");
    store.setInspectorTab("project");
    off();
    store.setRailTab("media");
    expect(calls).toBe(2);
  });

  it("hydrates persisted state without restoring an open dialog or toasts", () => {
    const source = createUiStore();
    source.setRailTab("captions");
    source.setInspectorTab("project");
    source.setSizes({ leftPx: 420, rightPx: 300, timelinePx: 420 });
    source.setPanelCollapsed("rail", true);
    source.openDialog("palette");
    source.pushToast({ message: "stale" });

    const target = createUiStore();
    target.hydrate(parseUiState(serializeUiState(source.getSnapshot())));
    const hydrated = target.getSnapshot();
    expect(hydrated.railTab).toBe("captions");
    expect(hydrated.inspectorTab).toBe("project");
    expect(hydrated.sizes.leftPx).toBe(420);
    expect(hydrated.collapsed.rail).toBe(true);
    expect(hydrated.dialog).toBe("none");
    expect(hydrated.toasts).toHaveLength(0);
    // Hydration must clear viewport forcing/touched flags.
    expect(hydrated.responsive).toEqual({ rail: false, inspector: false });
    expect(hydrated.touched).toEqual({ rail: false, inspector: false, timeline: false });
  });

  it("parses junk into defaults without throwing", () => {
    const store = createUiStore();
    store.hydrate(parseUiState("{not json"));
    expect(store.getSnapshot().railTab).toBe("media");
    expect(store.getSnapshot().sizes.timelinePx).toBeGreaterThan(0);
    expect(toPersisted(store.getSnapshot()).guides).toEqual({ safeArea: false, thirds: false });
  });

  it("serialized state survives a round-trip", () => {
    const store = createUiStore();
    store.setSize({ timelinePx: 500 });
    store.toggleLooping();
    const restored = parseUiState(serializeUiState(store.getSnapshot()));
    expect(restored.sizes.timelinePx).toBe(500);
    expect(restored.looping).toBe(true);
  });
});

describe("mission 33 transport registry", () => {
  it("reports when no monitor is mounted instead of pretending", () => {
    __resetTransportActionsForTests();
    expect(hasTransportActions()).toBe(false);
    expect(dispatchTransport("togglePlay")).toBe(false);
  });

  it("forwards actions to the registered monitor and unregisters on cleanup", () => {
    __resetTransportActionsForTests();
    const calls: string[] = [];
    registerTransportActions({
      togglePlay: () => calls.push("play"),
      stop: () => calls.push("stop"),
      step: (frames) => calls.push(`step${frames}`),
      seekTo: (ticks) => calls.push(`seek${ticks}`),
      seekToStart: () => calls.push("start"),
      seekToEnd: () => calls.push("end"),
    });
    expect(hasTransportActions()).toBe(true);
    expect(dispatchTransport("togglePlay")).toBe(true);
    dispatchTransport("step", -1);
    dispatchTransport("seekTo", 1200);
    expect(calls).toEqual(["play", "step-1", "seek1200"]);
    registerTransportActions(null);
    expect(hasTransportActions()).toBe(false);
    __resetTransportActionsForTests();
  });
});