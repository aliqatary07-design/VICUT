/**
 * Phase 2 — generic undo/redo journal. Pure + zero-dep.
 * Snapshots are immutable (our project ops always return new objects),
 * so the journal can hold references safely.
 */
import type { Project } from "./types.ts";

/** Timeline-view slice mirrored here to avoid a store↔history import cycle. */
export interface HistoryViewSlice {
  pxPerSecond: number;
  snap: boolean;
}
export interface HistorySnapshot<T> {
  past: T[];
  present: T;
  future: T[];
}

/** Extended state for editor history (project + view). */
export interface DocWithView {
  project: Project | null;
  view: HistoryViewSlice;
}

export interface CommitOptions {
  /**
   * Mission 9 — coalescing key (e.g. `fx:<clip>:<effect>`). Consecutive
   * commits with the same key inside `coalesceWindowMs` replace the top
   * entry instead of pushing, so slider drags undo in one step.
   */
  coalesceKey?: string;
  coalesceWindowMs?: number;
  /** Clock override (tests). */
  now?: () => number;
}

export const DEFAULT_COALESCE_WINDOW_MS = 1000;

export function createHistory<T>(initial: T, limit = 100) {
  let past: T[] = [];
  let present: T = initial;
  let future: T[] = [];
  const cap = Math.max(1, Math.floor(limit));
  let lastKey: string | null = null;
  let lastTime = 0;

  function commit(next: T, opts: CommitOptions = {}): void {
    if (Object.is(next, present)) return;
    const now = opts.now ? opts.now() : Date.now();
    const windowMs = Math.max(0, opts.coalesceWindowMs ?? DEFAULT_COALESCE_WINDOW_MS);
    if (opts.coalesceKey && opts.coalesceKey === lastKey && now - lastTime <= windowMs) {
      // Coalesce: replace the top entry (redo is still cleared — new edit).
      present = next;
      future = [];
      lastTime = now;
      return;
    }
    past = [...past, present].slice(-cap);
    present = next;
    future = [];
    lastKey = opts.coalesceKey ?? null;
    lastTime = now;
  }

  function undo(): T {
    if (past.length === 0) return present;
    const previous = past[past.length - 1];
    future = [present, ...future];
    past = past.slice(0, -1);
    present = previous;
    // MISSION 38 — a new edit after undo must not coalesce across the
    // boundary and silently drop the redo stack entry.
    lastKey = null;
    lastTime = 0;
    return present;
  }

  function redo(): T {
    if (future.length === 0) return present;
    const [next, ...rest] = future;
    past = [...past, present].slice(-cap);
    present = next;
    future = rest;
    lastKey = null;
    lastTime = 0;
    return present;
  }

  function reset(next: T): void {
    past = [];
    present = next;
    future = [];
    lastKey = null;
    lastTime = 0;
  }

  /** Get the head (most recent committed) state. */
  function head(): T {
    return present;
  }

  /**
   * MISSION 38 — patch the present entry in place (view-only sync).
   * Used by zoom/snap so undo doesn't jump to a stale zoom level.
   * Does not create a journal entry and does not clear redo.
   */
  function updatePresent(patch: (current: T) => T): void {
    present = patch(present);
  }

  return {
    commit,
    undo,
    redo,
    reset,
    present: (): T => present,
    head,
    updatePresent,
    canUndo: (): boolean => past.length > 0,
    canRedo: (): boolean => future.length > 0,
    depth: (): { past: number; future: number } => ({ past: past.length, future: future.length }),
  };
}

export type HistoryJournal<T> = ReturnType<typeof createHistory<T>>;
