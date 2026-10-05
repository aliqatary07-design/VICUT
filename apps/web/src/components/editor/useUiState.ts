import { useRef, useSyncExternalStore } from "react";
import { uiStore, type UiState } from "#/lib/editor/index.ts";

/**
 * Mission 33 — React binding for the transient UI store.
 *
 * Mirrors `useEditor.ts`: one hook, one slice. The UI slice changes only on user
 * interaction (splitter drag, tab switch, dialog, notice) — never on playback —
 * so reading it from a panel cannot cause 60 Hz re-renders.
 */
export function useUiState(): UiState {
  return useSyncExternalStore(uiStore.subscribe, uiStore.getSnapshot, uiStore.getSnapshot);
}

/**
 * Selector hook for components that care about a slice of UI state (e.g. the
 * status bar only cares about the notice queue, the toaster only about toasts).
 * The last value that passed `isEqual` is reused so an unstable selector result
 * does not force an extra render.
 */
export function useUiSelector<T>(
  selector: (state: UiState) => T,
  isEqual: (a: T, b: T) => boolean = Object.is,
): T {
  const state = useSyncExternalStore(uiStore.subscribe, uiStore.getSnapshot, uiStore.getSnapshot);
  const selected = selector(state);
  const cache = useRef<{ value: T } | null>(null);
  if (cache.current === null || !isEqual(cache.current.value, selected)) {
    cache.current = { value: selected };
  }
  return cache.current.value;
}