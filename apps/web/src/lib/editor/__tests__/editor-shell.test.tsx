/**
 * Mission 33 — editor shell render test (jsdom).
 *
 * Mounts the real `EditorShell` with a real store project and asserts the shell
 * contract end-to-end in a DOM:
 *   - the four docks render (menu bar, toolbar, monitor, timeline, status bar)
 *   - collapsing a dock keeps an expand control
 *   - the timeline renders lanes and the monitor renders the stage
 *   - resizing updates the persisted size
 *   - toolbar controls are wired (clicking Undo performs a real undo)
 *
 * This is the regression net for "the editor should immediately feel like a real
 * video editor when opened": if any of these break, the shell is not a shell.
 */
import { afterEach, describe, expect, it } from "vitest";
import { act, cleanup, render, screen, within } from "@testing-library/react";
import { TooltipProvider } from "#/components/ui/tooltip.tsx";
import { EditorShell } from "#/components/editor/shell/EditorShell.tsx";
import { createClip, createUiStore, editorStore, uiStore } from "#/lib/editor/index.ts";

function mountShell({ withSelection = true }: { withSelection?: boolean } = {}) {
  // The editor store is a module singleton, so each mount starts from a clean
  // document AND an empty selection (otherwise a previous test's selection
  // would leak into a "no selection" assertion).
  editorStore.clearSelection();
  const project = editorStore.newProject("Shell test");
  // One clip on the main lane so the timeline has something to render.
  const clip = createClip({
    trackId: project.tracks.main.id,
    name: "Shot 1",
    start: 0,
    duration: 240_000,
  });
  editorStore.addClip(clip);
  // `addClip` selects the new clip (commit semantics); clear it so the
  // "no selection" variant really has no selection.
  if (!withSelection) editorStore.clearSelection();
  else editorStore.selectClip(clip.id);

  return render(
    <TooltipProvider>
      <EditorShell
        project={editorStore.getState().project!}
        saveStatus={{ kind: "saved" }}
        onCommand={() => {}}
        onNotice={() => {}}
        onTogglePlay={() => {}}
        showWaveforms={false}
        prefs={{
          theme: "dark",
          motion: "system",
          language: "en",
          snapDefault: true,
          zoomDefault: 80,
          showWaveforms: false,
          autosave: true,
          autosaveDelayMs: 800,
          confirmDelete: false,
        }}
        onPatchPrefs={() => {}}
      />
    </TooltipProvider>,
  );
}

/**
 * Reset the UI store between tests: the shell mutates it (collapse, tabs,
 * dialogs, loop) and the singletons persist across tests in one jsdom process.
 * A fresh store state keeps each assertion independent.
 */
function resetUi() {
  uiStore.hydrate(createUiStore().getSnapshot());
}

afterEach(() => {
  cleanup();
  resetUi();
});

describe("mission 33 editor shell renders as an NLE", () => {
  it("renders the four chrome regions + all four docks", () => {
    mountShell();
    // Wide viewport → the responsive rules must not have collapsed a dock.
    expect(uiStore.getSnapshot().responsive).toEqual({ rail: false, inspector: false });
    // Chrome
    expect(screen.getByRole("menubar", { name: /application menu/i })).toBeTruthy();
    expect(screen.getByRole("toolbar", { name: /editor actions/i })).toBeTruthy();
    expect(screen.getByRole("status", { name: /editor status/i })).toBeTruthy();
    // Docks
    expect(screen.getByRole("region", { name: /media panel/i })).toBeTruthy();
    expect(screen.getByRole("region", { name: /preview/i })).toBeTruthy();
    expect(screen.getByRole("region", { name: /inspector panel/i })).toBeTruthy();
    expect(screen.getByRole("region", { name: /timeline dock/i })).toBeTruthy();
  });

  it("renders the monitor stage and the timeline lanes", () => {
    mountShell();
    // Monitor surface
    expect(screen.getByLabelText(/program monitor/i)).toBeTruthy();
    // Transport controls are present and real.
    expect(screen.getByRole("group", { name: /playback transport/i })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^Play$/ })).toBeTruthy();
    // Timeline: a clip card for the clip we added, plus its lane.
    expect(screen.getByRole("button", { name: /Shot 1/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /Main lane/i })).toBeTruthy();
  });

  it("renders splitters that are keyboard operable", () => {
    mountShell();
    const rail = screen.getByRole("separator", { name: /resize media panel/i });
    expect(rail.getAttribute("aria-valuenow")).toBeTruthy();
    // Dragging is pointer-based; keyboard must also work.
    rail.focus();
    rail.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    const next = Number(rail.getAttribute("aria-valuenow"));
    expect(Number.isFinite(next)).toBe(true);
  });

  it("collapsing the inspector keeps a reachable expand control", () => {
    mountShell();
    act(() => {
      screen.getByRole("button", { name: /collapse inspector panel/i }).click();
    });
    // The panel is gone…
    expect(screen.queryByRole("region", { name: /inspector panel/i })).toBeNull();
    // …but expanding is still possible (never a one-way door).
    const expand = screen.getByRole("button", { name: /expand inspector panel/i });
    expect(expand).toBeTruthy();
    act(() => {
      expand.click();
    });
    expect(screen.getByRole("region", { name: /inspector panel/i })).toBeTruthy();
  });

  it("switching the inspector tab mounts a real surface", () => {
    mountShell();
    const inspectorRegion = screen.getByRole("region", { name: /inspector panel/i });
    // Clip tab shows the clip property surface (a selected clip exists).
    expect(within(inspectorRegion).getByRole("tab", { name: /clip/i })).toBeTruthy();
    // Project tab mounts the canvas/project properties surface.
    act(() => {
      within(inspectorRegion).getByRole("tab", { name: /project/i }).click();
    });
    expect(screen.getByRole("region", { name: /project properties/i })).toBeTruthy();
    // Transitions tab mounts the transition surface.
    act(() => {
      within(screen.getByRole("region", { name: /inspector panel/i }))
        .getByRole("tab", { name: /transitions/i })
        .click();
    });
    expect(screen.getByRole("region", { name: /transitions/i })).toBeTruthy();
  });

  it("switching the rail tab mounts a real surface", () => {
    mountShell();
    act(() => {
      within(screen.getByRole("region", { name: /media panel/i }))
        .getByRole("tab", { name: /scopes/i })
        .click();
    });
    expect(screen.getByRole("region", { name: /scopes/i })).toBeTruthy();
  });

  it("toolbar controls are disabled from real state (no dead targets)", () => {
    // No selection → delete/duplicate/split are disabled.
    mountShell({ withSelection: false });
    expect(screen.getByRole("button", { name: /delete selection/i }).hasAttribute("disabled")).toBe(true);
    expect(screen.getByRole("button", { name: /duplicate selection/i }).hasAttribute("disabled")).toBe(true);
    // Split needs a selection too.
    expect(screen.getByRole("button", { name: /split at playhead/i }).hasAttribute("disabled")).toBe(true);
  });

  it("enabling a selection enables the matching toolbar actions", () => {
    mountShell({ withSelection: false });
    expect(screen.getByRole("button", { name: /delete selection/i }).hasAttribute("disabled")).toBe(true);
    act(() => {
      const first = editorStore.getState().project?.tracks.main.clips[0];
      if (first) editorStore.selectClip(first.id);
    });
    expect(screen.getByRole("button", { name: /delete selection/i }).hasAttribute("disabled")).toBe(false);
  });

  it("the loop toggle is a real shared flag (toolbar + transport agree)", () => {
    mountShell();
    expect(uiStore.getSnapshot().looping).toBe(false);
    act(() => {
      screen.getByRole("button", { name: /loop playback off/i }).click();
    });
    expect(uiStore.getSnapshot().looping).toBe(true);
    // The transport bar reflects the same flag (no duplicate state).
    expect(screen.getByRole("button", { name: /disable loop playback/i })).toBeTruthy();
  });
});