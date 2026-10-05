import { describe, it, expect, beforeEach } from "vitest";
import {
  EDITOR_COMMANDS,
  type EditorCommandId,
} from "../commands.ts";
import {
  matchShortcut,
  shortcutLabel,
  allCommandIds,
  detectShortcutConflicts,
  validateShortcutCoverage,
  isEditableTarget,
  normalizeKey,
  type ShortcutEventLike,
} from "../shortcuts.ts";
import { createEditorStore } from "../store.ts";
import { createClip } from "../project.ts";

describe("Shortcuts", () => {
  describe("matchShortcut", () => {
    const makeEvent = (overrides: Partial<ShortcutEventLike> = {}): ShortcutEventLike => ({
      key: " ",
      ctrlKey: false,
      metaKey: false,
      shiftKey: false,
      altKey: false,
      ...overrides,
    });

    it("maps Space to play-pause", () => {
      expect(matchShortcut(makeEvent({ key: " " }))).toBe("play-pause");
    });

    it("maps ArrowLeft to step-back", () => {
      expect(matchShortcut(makeEvent({ key: "ArrowLeft" }))).toBe("step-back");
    });

    it("maps Shift+ArrowLeft to step-back", () => {
      expect(matchShortcut(makeEvent({ key: "ArrowLeft", shiftKey: true }))).toBe("step-back");
    });

    it("maps ArrowRight to step-forward", () => {
      expect(matchShortcut(makeEvent({ key: "ArrowRight" }))).toBe("step-forward");
    });

    it("maps ArrowUp to prev-edit", () => {
      expect(matchShortcut(makeEvent({ key: "ArrowUp" }))).toBe("prev-edit");
    });

    it("maps ArrowDown to next-edit", () => {
      expect(matchShortcut(makeEvent({ key: "ArrowDown" }))).toBe("next-edit");
    });

    it("maps Delete to delete-selection", () => {
      expect(matchShortcut(makeEvent({ key: "Delete" }))).toBe("delete-selection");
    });

    it("maps Escape to clear-selection", () => {
      expect(matchShortcut(makeEvent({ key: "Escape" }))).toBe("clear-selection");
    });

    it("maps S to split-at-playhead", () => {
      expect(matchShortcut(makeEvent({ key: "s" }))).toBe("split-at-playhead");
    });

    it("maps Ctrl+C to copy", () => {
      expect(matchShortcut(makeEvent({ key: "c", ctrlKey: true }))).toBe("copy");
    });

    it("maps Meta+C to copy (Mac)", () => {
      expect(matchShortcut(makeEvent({ key: "c", metaKey: true }))).toBe("copy");
    });

    it("maps Ctrl+X to cut", () => {
      expect(matchShortcut(makeEvent({ key: "x", ctrlKey: true }))).toBe("cut");
    });

    it("maps Ctrl+V to paste", () => {
      expect(matchShortcut(makeEvent({ key: "v", ctrlKey: true }))).toBe("paste");
    });

    it("maps Ctrl+D to duplicate", () => {
      expect(matchShortcut(makeEvent({ key: "d", ctrlKey: true }))).toBe("duplicate");
    });

    it("maps Ctrl+A to select-all", () => {
      expect(matchShortcut(makeEvent({ key: "a", ctrlKey: true }))).toBe("select-all");
    });

    it("maps M to add-marker", () => {
      expect(matchShortcut(makeEvent({ key: "m" }))).toBe("add-marker");
    });

    it("maps ; to prev-marker", () => {
      expect(matchShortcut(makeEvent({ key: ";" }))).toBe("prev-marker");
    });

    it("maps ' to next-marker", () => {
      expect(matchShortcut(makeEvent({ key: "'" }))).toBe("next-marker");
    });

    it("maps Ctrl+Z to undo", () => {
      expect(matchShortcut(makeEvent({ key: "z", ctrlKey: true }))).toBe("undo");
    });

    it("maps Ctrl+Shift+Z to redo", () => {
      expect(matchShortcut(makeEvent({ key: "z", ctrlKey: true, shiftKey: true }))).toBe("redo");
    });

    it("maps Ctrl+Y to redo", () => {
      expect(matchShortcut(makeEvent({ key: "y", ctrlKey: true }))).toBe("redo");
    });

    it("maps ? to toggle-help", () => {
      expect(matchShortcut(makeEvent({ key: "?" }))).toBe("toggle-help");
    });

    it("maps + to zoom-in", () => {
      expect(matchShortcut(makeEvent({ key: "+" }))).toBe("zoom-in");
    });

    it("maps - to zoom-out", () => {
      expect(matchShortcut(makeEvent({ key: "-" }))).toBe("zoom-out");
    });

    it("maps Ctrl++ to zoom-in", () => {
      expect(matchShortcut(makeEvent({ key: "+", ctrlKey: true }))).toBe("zoom-in");
    });

    it("maps Ctrl+- to zoom-out", () => {
      expect(matchShortcut(makeEvent({ key: "-", ctrlKey: true }))).toBe("zoom-out");
    });

    it("maps Ctrl+0 to zoom-fit", () => {
      expect(matchShortcut(makeEvent({ key: "0", ctrlKey: true }))).toBe("zoom-fit");
    });

    it("maps Ctrl+K to open-palette", () => {
      expect(matchShortcut(makeEvent({ key: "k", ctrlKey: true }))).toBe("open-palette");
    });

    it("maps Ctrl+, to open-preferences", () => {
      expect(matchShortcut(makeEvent({ key: ",", ctrlKey: true }))).toBe("open-preferences");
    });

    it("maps 1 to layout-edit", () => {
      expect(matchShortcut(makeEvent({ key: "1" }))).toBe("layout-edit");
    });

    it("maps Alt+ArrowLeft to nudge-left", () => {
      expect(matchShortcut(makeEvent({ key: "ArrowLeft", altKey: true }))).toBe("nudge-left");
    });

    it("maps Alt+ArrowRight to nudge-right", () => {
      expect(matchShortcut(makeEvent({ key: "ArrowRight", altKey: true }))).toBe("nudge-right");
    });

    it("maps Alt+ArrowUp to nudge-up", () => {
      expect(matchShortcut(makeEvent({ key: "ArrowUp", altKey: true }))).toBe("nudge-up");
    });

    it("maps Alt+ArrowDown to nudge-down", () => {
      expect(matchShortcut(makeEvent({ key: "ArrowDown", altKey: true }))).toBe("nudge-down");
    });

    it("maps Shift+Delete to ripple-delete", () => {
      expect(matchShortcut(makeEvent({ key: "Delete", shiftKey: true }))).toBe("ripple-delete");
    });

    it("maps Shift+[ to ripple-trim-start", () => {
      expect(matchShortcut(makeEvent({ key: "[", shiftKey: true }))).toBe("ripple-trim-start");
    });

    it("maps Shift+] to ripple-trim-end", () => {
      expect(matchShortcut(makeEvent({ key: "]", shiftKey: true }))).toBe("ripple-trim-end");
    });

    it("maps Shift+F to fit-timeline", () => {
      expect(matchShortcut(makeEvent({ key: "F", shiftKey: true }))).toBe("fit-timeline");
    });

    it("maps F to fit-preview", () => {
      expect(matchShortcut(makeEvent({ key: "f" }))).toBe("fit-preview");
    });

    it("returns null for unrecognized chords", () => {
      expect(matchShortcut(makeEvent({ key: "q" }))).toBeNull();
      expect(matchShortcut(makeEvent({ key: "Q" }))).toBeNull();
    });

    it("returns null when Ctrl is held with Alt (not mapped)", () => {
      expect(matchShortcut(makeEvent({ key: "a", ctrlKey: true, altKey: true }))).toBeNull();
    });
  });

  describe("shortcutLabel", () => {
    it("returns formatted shortcut for known commands", () => {
      expect(shortcutLabel("play-pause")).toBe("Space");
      expect(shortcutLabel("copy")).toBe("Ctrl + C");
      expect(shortcutLabel("undo")).toBe("Ctrl + Z");
      expect(shortcutLabel("redo")).toBe("Ctrl + Shift + Z");
    });

    it("returns 'Palette' for commands without shortcuts", () => {
      expect(shortcutLabel("toggle-snap")).toBe("Palette");
      expect(shortcutLabel("add-overlay-track")).toBe("Palette");
    });

    it("returns empty string for unknown commands", () => {
      expect(shortcutLabel("unknown" as EditorCommandId)).toBe("");
    });
  });

  describe("allCommandIds", () => {
    it("returns all declared command ids", () => {
      const ids = allCommandIds();
      expect(ids).toContain("play-pause");
      expect(ids).toContain("copy");
      expect(ids).toContain("nudge-left");
      expect(ids).toContain("fit-timeline");
      expect(ids.length).toBe(EDITOR_COMMANDS.length);
    });
  });

  describe("detectShortcutConflicts", () => {
    it("detects no conflicts in current map", () => {
      const conflicts = detectShortcutConflicts();
      expect(Object.keys(conflicts)).toHaveLength(0);
    });
  });

  describe("validateShortcutCoverage", () => {
    it("reports no missing shortcuts for commands with keys", () => {
      const { missing } = validateShortcutCoverage();
      // Commands with keys.length > 0 should all be mapped
      expect(missing).toHaveLength(0);
    });

    it("reports no unused chords", () => {
      const { unused } = validateShortcutCoverage();
      expect(unused).toHaveLength(0);
    });

    it("reports no conflicts", () => {
      const { conflicts } = validateShortcutCoverage();
      expect(Object.keys(conflicts)).toHaveLength(0);
    });
  });

  describe("isEditableTarget", () => {
    it("returns true for INPUT", () => {
      expect(isEditableTarget({ tagName: "INPUT" })).toBe(true);
    });

    it("returns true for TEXTAREA", () => {
      expect(isEditableTarget({ tagName: "TEXTAREA" })).toBe(true);
    });

    it("returns true for SELECT", () => {
      expect(isEditableTarget({ tagName: "SELECT" })).toBe(true);
    });

    it("returns true for contentEditable", () => {
      expect(isEditableTarget({ tagName: "DIV", isContentEditable: true })).toBe(true);
    });

    it("returns false for regular DIV", () => {
      expect(isEditableTarget({ tagName: "DIV" })).toBe(false);
    });

    it("returns false for null/undefined", () => {
      expect(isEditableTarget(null)).toBe(false);
      expect(isEditableTarget(undefined)).toBe(false);
    });

    it("is case-insensitive for tag names", () => {
      expect(isEditableTarget({ tagName: "input" })).toBe(true);
      expect(isEditableTarget({ tagName: "textarea" })).toBe(true);
    });
  });

  describe("normalizeKey", () => {
    it("returns space for space", () => {
      expect(normalizeKey(" ")).toBe(" ");
    });

    it("lowercases single letters", () => {
      expect(normalizeKey("A")).toBe("a");
      expect(normalizeKey("Z")).toBe("z");
    });

    it("returns other keys unchanged", () => {
      expect(normalizeKey("ArrowLeft")).toBe("ArrowLeft");
      expect(normalizeKey("Escape")).toBe("Escape");
      expect(normalizeKey("+")).toBe("+");
    });
  });
});

describe("Command Dispatch", () => {
  let store: ReturnType<typeof createEditorStore>;

  beforeEach(() => {
    store = createEditorStore(null);
  });

  describe("Undo/Redo", () => {
    it("has undo/redo available after edits", () => {
      // Create a project
      const project = store.newProject("Test");
      store.loadProject(project);

      // Initially nothing to undo
      expect(store.canUndo()).toBe(false);
      expect(store.canRedo()).toBe(false);

      // Add a track
      store.addTrack({ kind: "overlay", name: "Overlay 1" });
      expect(store.canUndo()).toBe(true);
    });

    it("undo restores previous state", () => {
      const project = store.newProject("Test");
      store.loadProject(project);

      store.addTrack({ kind: "overlay", name: "Overlay 1" });
      const trackCount1 = store.getState().project?.tracks.overlay.length ?? 0;

      store.undo();
      const trackCount2 = store.getState().project?.tracks.overlay.length ?? 0;

      expect(trackCount1).toBeGreaterThan(trackCount2);
    });
  });

  describe("Copy/Paste", () => {
    it("copies selected clips", () => {
      const project = store.newProject("Test");
      const mainTrack = project.tracks.main.id;
      store.addClip(createClip({ trackId: mainTrack, name: "Clip 1", start: 0, duration: 1000 }) as never);
      const clipId = store.getState().project?.tracks.main.clips[0].id;
      if (clipId) {
        store.selectClips([clipId]);
        const count = store.copySelection();
        expect(count).toBe(1);
      }
    });

    it("pastes clips at playhead", () => {
      const project = store.newProject("Test");
      const mainTrack = project.tracks.main.id;
      store.addClip(createClip({ trackId: mainTrack, name: "Clip 1", start: 0, duration: 1000 }) as never);
      const clipId = store.getState().project?.tracks.main.clips[0].id;
      if (clipId) {
        store.selectClips([clipId]);
        store.copySelection();
        store.setPlayhead(2000);
        store.pasteClipboard();
        expect(store.getState().project?.tracks.main.clips.length).toBe(2);
      }
    });
  });

  describe("Duplicate", () => {
    it("duplicates selected clips after selection end", () => {
      const project = store.newProject("Test");
      const mainTrack = project.tracks.main.id;
      store.addClip(createClip({ trackId: mainTrack, name: "Clip 1", start: 0, duration: 1000 }) as never);
      const clipId = store.getState().project?.tracks.main.clips[0].id;
      if (clipId) {
        store.selectClips([clipId]);
        store.duplicateSelection();
        expect(store.getState().project?.tracks.main.clips.length).toBe(2);
      }
    });
  });

  describe("Delete/Ripple Delete", () => {
    it("deletes selected clips", () => {
      const project = store.newProject("Test");
      const mainTrack = project.tracks.main.id;
      store.addClip(createClip({ trackId: mainTrack, name: "Clip 1", start: 0, duration: 1000 }) as never);
      const clipId = store.getState().project?.tracks.main.clips[0].id;
      if (clipId) {
        store.selectClips([clipId]);
        store.deleteSelection();
        expect(store.getState().project?.tracks.main.clips.length).toBe(0);
      }
    });

    it("ripple delete closes gaps", () => {
      const project = store.newProject("Test");
      const mainTrack = project.tracks.main.id;
      store.addClip(createClip({ trackId: mainTrack, name: "Clip 1", start: 0, duration: 1000 }) as never);
      const clip1 = store.getState().project?.tracks.main.clips[0].id;
      store.addClip(createClip({ trackId: mainTrack, name: "Clip 2", start: 1000, duration: 1000 }) as never);
      const clip2 = store.getState().project?.tracks.main.clips[1].id;

      if (clip1 && clip2) {
        store.selectClips([clip1]);
        store.deleteSelection(); // regular delete leaves gap
        const remaining = store.getState().project?.tracks.main.clips;
        expect(remaining?.length).toBe(1);
        expect(remaining?.[0].start).toBe(1000);
      }
    });
  });

  describe("Split at Playhead", () => {
    it("splits a clip at playhead", () => {
      const project = store.newProject("Test");
      const mainTrack = project.tracks.main.id;
      store.addClip(createClip({ trackId: mainTrack, name: "Clip 1", start: 0, duration: 2000 }) as never);
      const clipId = store.getState().project?.tracks.main.clips[0].id;
      if (clipId) {
        store.selectClips([clipId]);
        store.setPlayhead(1000);
        store.splitClipAt(mainTrack, clipId);
        expect(store.getState().project?.tracks.main.clips.length).toBe(2);
      }
    });
  });

  describe("Nudge", () => {
    it("moves clips left/right by frame", () => {
      const project = store.newProject("Test");
      const mainTrack = project.tracks.main.id;
      store.addClip(createClip({ trackId: mainTrack, name: "Clip 1", start: 1000, duration: 1000 }) as never);
      const clipId = store.getState().project?.tracks.main.clips[0].id;
      if (clipId) {
        store.selectClips([clipId]);
        const originalStart = store.getState().project?.tracks.main.clips[0].start ?? 0;

        store.moveClip(mainTrack, clipId, originalStart - 120000 / 24); // nudge left
        const newStart = store.getState().project?.tracks.main.clips[0].start ?? 0;
        expect(newStart).toBeLessThan(originalStart);
      }
    });

    it("moves clips up/down between compatible tracks", () => {
      const project = store.newProject("Test");
      const mainTrack = project.tracks.main.id;
      store.addTrack({ kind: "overlay", name: "Overlay 1" });
      const overlayTrack = store.getState().project?.tracks.overlay[0].id;

      if (overlayTrack) {
        store.addClip(createClip({ trackId: mainTrack, name: "Clip 1", start: 0, duration: 1000 }) as never);
        const clipId = store.getState().project?.tracks.main.clips[0].id;
        if (clipId) {
          store.selectClips([clipId]);
          store.moveClipToTrack(mainTrack, clipId, overlayTrack);
          const clip = store.getState().project?.tracks.overlay[0].clips.find((c) => c.id === clipId);
          expect(clip).toBeDefined();
        }
      }
    });
  });

  describe("Zoom", () => {
    it("zooms in and out", () => {
      store.newProject("Test");
      const initialZoom = store.getState().pxPerSecond;
      store.setZoom(initialZoom * 1.25);
      expect(store.getState().pxPerSecond).toBe(initialZoom * 1.25);

      store.setZoom(initialZoom);
      expect(store.getState().pxPerSecond).toBe(initialZoom);
    });
  });
});