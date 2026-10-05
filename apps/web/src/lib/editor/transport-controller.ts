/**
 * Mission 33 — transport command registry.
 *
 * The monitor (`PreviewPanel`) is the single owner of playback orchestration: the
 * rAF clock, the audio engine start/stop and the `audioActive` flag that decides
 * which clock drives the playhead. UI-UX-AUDIT §9 flagged that a second surface
 * calling `editorStore.setPlaying` directly would silently downgrade playback to
 * the silent math clock.
 *
 * Rather than threading callbacks through the shell for every surface that can
 * trigger transport (toolbar, menu, palette, keyboard, future transport bar), the
 * monitor registers its actions here and everyone else dispatches. Same pattern
 * as the existing `audioEngine` / `mp4ExportQueue` singletons.
 *
 * Pure + DOM-free: Node tests can register a stub and assert dispatch behaviour.
 */

export interface TransportActions {
  togglePlay(): void;
  stop(): void;
  step(frames: -1 | 1): void;
  seekTo(ticks: number): void;
  seekToStart(): void;
  seekToEnd(): void;
}

export type TransportAction = keyof TransportActions;

let registered: TransportActions | null = null;

export function registerTransportActions(actions: TransportActions | null): void {
  registered = actions;
}

export function hasTransportActions(): boolean {
  return registered !== null;
}

export function getTransportActions(): TransportActions | null {
  return registered;
}

/**
 * Dispatch a transport action. Returns false when no monitor is mounted, so the
 * caller can report honestly instead of pretending the action happened.
 */
export function dispatchTransport<K extends TransportAction>(
  action: K,
  ...args: Parameters<TransportActions[K]>
): boolean {
  const actions = registered;
  if (!actions) return false;
  const fn = actions[action] as (...a: unknown[]) => void;
  fn(...(args as unknown[]));
  return true;
}

/** Test hook: forget the registered monitor. */
export function __resetTransportActionsForTests(): void {
  registered = null;
}