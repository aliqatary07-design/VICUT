import { useSyncExternalStore } from "react";
import {
  editorStore,
  type BinSlice,
  type DocSlice,
  type EditorState,
  type TransportSlice,
  type ViewSlice,
} from "#/lib/editor/index.ts";

/**
 * Legacy full-state subscription — re-renders on ANY slice change
 * (including 60Hz transport ticks). Kept for compatibility; new code
 * should use the slice hooks below.
 */
export function useEditorState(): EditorState {
  return useSyncExternalStore(
    editorStore.subscribe,
    editorStore.getSnapshot,
    editorStore.getSnapshot,
  );
}

/** Document slice: project + selection. Untouched by transport ticks. */
export function useDocState(): DocSlice {
  return useSyncExternalStore(
    editorStore.subscribeDoc,
    editorStore.getDocSnapshot,
    editorStore.getDocSnapshot,
  );
}

/** Transport slice: playhead + playing. The only hook that updates at 60Hz. */
export function useTransportState(): TransportSlice {
  return useSyncExternalStore(
    editorStore.subscribeTransport,
    editorStore.getTransportSnapshot,
    editorStore.getTransportSnapshot,
  );
}

/** Media-bin slice: assets. Untouched by transport ticks. */
export function useBinState(): BinSlice {
  return useSyncExternalStore(
    editorStore.subscribeBin,
    editorStore.getBinSnapshot,
    editorStore.getBinSnapshot,
  );
}

/** Timeline-view slice: zoom + snap. Untouched by transport ticks. */
export function useViewState(): ViewSlice {
  return useSyncExternalStore(
    editorStore.subscribeView,
    editorStore.getViewSnapshot,
    editorStore.getViewSnapshot,
  );
}
