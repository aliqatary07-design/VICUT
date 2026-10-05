import { isValidElement, type ReactElement, type ReactNode } from "react";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuLabel,
  ContextMenuSeparator,
  ContextMenuShortcut,
  ContextMenuTrigger,
} from "#/components/ui/context-menu.tsx";
import { editorStore, shortcutLabel, uiStore } from "#/lib/editor/index.ts";

/**
 * Compose the trigger without adding a wrapper element: absolutely-positioned
 * timeline clips must stay direct children of the lane, and list rows must
 * stay valid (`ul > li`). Base UI supports this via the `render` prop.
 */
function Trigger({ children }: { children: ReactNode }) {
  if (isValidElement(children)) {
    return <ContextMenuTrigger render={children as ReactElement} />;
  }
  return <ContextMenuTrigger>{children}</ContextMenuTrigger>;
}

/**
 * Mission 24 — context menus (right-click parity with palette + shortcuts).
 * Thin wrappers over the shared ContextMenu primitives: every menu item
 * mirrors a palette action so mouse, touch (long-press), and keyboard users
 * reach the same commands. Handlers dispatch through `editorStore` and
 * report via `onNotice` — never silent, never a stack trace.
 */

function run(label: string, fn: () => void, onNotice: (message: string) => void): void {
  try {
    fn();
  } catch (error) {
    onNotice(error instanceof Error ? `${label} failed: ${error.message}` : `${label} failed`);
  }
}

function Item({
  commandId,
  children,
  onSelect,
  destructive,
  disabled,
}: {
  commandId:
    | "split-at-playhead"
    | "copy"
    | "cut"
    | "paste"
    | "duplicate"
    | "delete-selection"
    | "select-all"
    | "clear-selection"
    | "undo"
    | "add-marker"
    | "ripple-delete"
    | "ripple-trim-start"
    | "ripple-trim-end"
    | "roll-edit"
    | "slip-edit"
    | "slide-edit";
  children: ReactNode;
  onSelect: () => void;
  destructive?: boolean;
  disabled?: boolean;
}) {
  return (
    <ContextMenuItem
      variant={destructive ? "destructive" : "default"}
      disabled={disabled}
      onSelect={onSelect}
    >
      {children}
      <ContextMenuShortcut>{shortcutLabel(commandId)}</ContextMenuShortcut>
    </ContextMenuItem>
  );
}

/** Right-click on a timeline clip: selection-aware edit actions. */
export function ClipContextMenu({
  trackId,
  clipId,
  children,
  onNotice,
}: {
  trackId: string;
  clipId: string;
  children: ReactNode;
  onNotice: (message: string) => void;
}) {
  // MISSION 38 — canPaste() is session-only and read once per render; the
  // menu re-renders on open so the value is fresh then. Never hard-disable:
  // an empty paste throws a friendly "clipboard is empty" via run().
  const canPaste = editorStore.canPaste();
  return (
    <ContextMenu>
      <Trigger>{children}</Trigger>
      <ContextMenuContent>
        <ContextMenuLabel>Clip</ContextMenuLabel>
        <Item commandId="split-at-playhead" onSelect={() => run("Split", () => editorStore.splitClipAt(trackId, clipId), onNotice)}>
          Split at playhead
        </Item>
        <ContextMenuSeparator />
        <Item commandId="copy" onSelect={() => run("Copy", () => { editorStore.selectClip(clipId); editorStore.copySelection(); }, onNotice)}>
          Copy
        </Item>
        <Item commandId="cut" onSelect={() => run("Cut", () => { editorStore.selectClip(clipId); editorStore.cutSelection(); }, onNotice)}>
          Cut
        </Item>
        <Item commandId="paste" disabled={!canPaste} onSelect={() => run("Paste", () => { editorStore.pasteClipboard(); }, onNotice)}>
          Paste at playhead
        </Item>
        <Item commandId="duplicate" onSelect={() => run("Duplicate", () => { editorStore.selectClip(clipId); editorStore.duplicateSelection(); }, onNotice)}>
          Duplicate
        </Item>
        <ContextMenuSeparator />
        <Item commandId="ripple-delete" destructive onSelect={() => run("Ripple Delete", () => { editorStore.selectClip(clipId); editorStore.rippleDelete(trackId, clipId); }, onNotice)}>
          Ripple Delete
        </Item>
        <Item commandId="ripple-trim-start" onSelect={() => run("Ripple Trim Start", () => { editorStore.rippleTrimStart(trackId, clipId, editorStore.getState().playhead); }, onNotice)}>
          Ripple Trim Start
        </Item>
        <Item commandId="ripple-trim-end" onSelect={() => run("Ripple Trim End", () => { editorStore.rippleTrimEnd(trackId, clipId, editorStore.getState().playhead); }, onNotice)}>
          Ripple Trim End
        </Item>
        <ContextMenuSeparator />
        <Item commandId="roll-edit" onSelect={() => run("Roll Edit", () => { editorStore.rollEdit(trackId, clipId, editorStore.getState().playhead); }, onNotice)}>
          Roll Edit
        </Item>
        {/* MISSION 38 — slip/slide with delta 0 are no-ops that toasted success
            while changing nothing (fake controls). They need an explicit amount
            from the Inspector (which computes a real delta), so they are not
            offered here. Use Inspector ▸ Clip for slip/slide. */}
        <ContextMenuSeparator />
        <Item commandId="delete-selection" destructive onSelect={() => run("Delete", () => { editorStore.selectClip(clipId); editorStore.deleteSelection(); }, onNotice)}>
          Delete
        </Item>
      </ContextMenuContent>
    </ContextMenu>
  );
}

/** Right-click on a lane background: lane + timeline actions. */
export function LaneContextMenu({
  children,
  onNotice,
}: {
  children: ReactNode;
  onNotice?: (message: string) => void;
}) {
  const canPaste = editorStore.canPaste();
  // The timeline lane has no panel-level notice channel of its own; fall back to
  // a toast so a rejected action is still reported (never silent).
  const report = onNotice ?? ((message: string) => uiStore.pushToast({ message, tone: "info" }));
  return (
    <ContextMenu>
      <Trigger>{children}</Trigger>
      <ContextMenuContent>
        <ContextMenuLabel>Timeline</ContextMenuLabel>
        <Item commandId="paste" disabled={!canPaste} onSelect={() => run("Paste", () => { editorStore.pasteClipboard(); }, report)}>
          Paste at playhead
        </Item>
        <Item commandId="select-all" onSelect={() => run("Select all", () => {
          const project = editorStore.getState().project;
          if (!project) return;
          const ids: string[] = [];
          for (const track of [project.tracks.main, ...project.tracks.overlay, ...project.tracks.audio]) {
            for (const clip of track.clips) ids.push(clip.id);
          }
          editorStore.selectClips(ids);
        }, report)}>
          Select all clips
        </Item>
        <Item commandId="clear-selection" onSelect={() => run("Clear", () => editorStore.clearSelection(), report)}>
          Clear selection
        </Item>
        <ContextMenuSeparator />
        <Item commandId="add-marker" onSelect={() => run("Marker", () => { editorStore.addMarker(); }, report)}>
          Add marker here
        </Item>
        <Item commandId="undo" onSelect={() => run("Undo", () => { if (!editorStore.undo()) report("Nothing to undo"); }, report)}>
          Undo
        </Item>
        <ContextMenuSeparator />
        <Item commandId="ripple-delete" disabled={!editorStore.getDocSnapshot().selectedClipIds?.length} destructive onSelect={() => run("Ripple Delete", () => { editorStore.rippleDeleteSelection(); }, report)}>
          Ripple Delete Selection
        </Item>
        <Item commandId="ripple-trim-start" onSelect={() => run("Ripple Trim Start", () => {
          const selection = editorStore.getDocSnapshot().selectedClipIds;
          if (selection.length === 0) return;
          const project = editorStore.getState().project;
          if (!project) return;
          const clipId = selection[selection.length - 1];
          for (const track of [project.tracks.main, ...project.tracks.overlay, ...project.tracks.audio]) {
            const clip = track.clips.find((c) => c.id === clipId);
            if (clip) {
              editorStore.rippleTrimStart(track.id, clipId, editorStore.getState().playhead);
              break;
            }
          }
        }, report)}>
          Ripple Trim Start
        </Item>
        <Item commandId="ripple-trim-end" onSelect={() => run("Ripple Trim End", () => {
          const selection = editorStore.getDocSnapshot().selectedClipIds;
          if (selection.length === 0) return;
          const project = editorStore.getDocSnapshot().project;
          if (!project) return;
          const clipId = selection[selection.length - 1];
          for (const track of [project.tracks.main, ...project.tracks.overlay, ...project.tracks.audio]) {
            const clip = track.clips.find((c) => c.id === clipId);
            if (clip) {
              editorStore.rippleTrimEnd(track.id, clipId, editorStore.getState().playhead);
              break;
            }
          }
        }, report)}>
          Ripple Trim End
        </Item>
        <ContextMenuSeparator />
        <Item commandId="add-marker" onSelect={() => run("Marker", () => { editorStore.addMarker(); }, report)}>
          Add marker here
        </Item>
        <Item commandId="undo" onSelect={() => run("Undo", () => { if (!editorStore.undo()) report("Nothing to undo"); }, report)}>
          Undo
        </Item>
      </ContextMenuContent>
    </ContextMenu>
  );
}

/** Right-click on a browser asset row: place / remove. */
export function AssetContextMenu({
  assetId,
  assetName,
  children,
  onPlace,
  onNotice,
}: {
  assetId: string;
  assetName: string;
  children: ReactNode;
  onPlace: () => void;
  onNotice: (message: string) => void;
}) {
  return (
    <ContextMenu>
      <Trigger>{children}</Trigger>
      <ContextMenuContent>
        <ContextMenuLabel>{assetName}</ContextMenuLabel>
        <ContextMenuItem onSelect={onPlace}>Place at playhead</ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem
          variant="destructive"
          onSelect={() => run("Remove", () => editorStore.removeAsset(assetId), onNotice)}
        >
          Remove from bin
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}
