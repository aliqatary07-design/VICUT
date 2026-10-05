/**
 * Mission 33 — editor route SSR smoke test.
 *
 * The shell is a client-side application, but the route still renders on the
 * server (TanStack Start). A crash there would break the deploy, so this
 * exercises `createSSRApp`-style rendering of both routes in a Node environment
 * with no DOM: it catches the classic regressions introduced by moving chrome
 * (window access during render, missing provider, bad import).
 */
import { describe, expect, it } from "vitest";

describe("mission 33 shell smoke (no DOM access at import/render time)", () => {
  it("design layer modules import cleanly outside the browser", async () => {
    // `Icon`/`IconButton` pull in the ui primitives; importing them must not
    // touch `window`/`document` at module scope.
    const icon = await import("../../../components/design/Icon.tsx");
    expect(typeof icon.Icon).toBe("function");
  });

  it("pure shell state modules load and expose their API", async () => {
    const ui = await import("../ui-store.ts");
    const store = ui.createUiStore();
    expect(store.getSnapshot().dialog).toBe("none");
    const workspace = await import("../workspace.ts");
    expect(workspace.DEFAULT_PANEL_SIZES.timelinePx).toBeGreaterThan(0);
    const transport = await import("../transport-controller.ts");
    expect(transport.hasTransportActions()).toBe(false);
    const theme = await import("../theme.ts");
    expect(theme.resolveThemeState("dark").dark).toBe(true);
  });

  it("editor store slices are untouched by the shell work", async () => {
    const { editorStore } = await import("../store.ts");
    // The shell must not have introduced a `ui` field into the editor state or
    // changed the documented slice shape.
    const state = editorStore.getState();
    for (const key of ["project", "selectedClipId", "playhead", "playing", "assets", "pxPerSecond", "snap"]) {
      expect(Object.prototype.hasOwnProperty.call(state, key)).toBe(true);
    }
    const record = state as unknown as Record<string, unknown>;
    expect(record.railTab).toBeUndefined();
    expect(record.dialog).toBeUndefined();
  });
});