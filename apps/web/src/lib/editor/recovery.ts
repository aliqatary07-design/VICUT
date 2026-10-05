/**
 * Mission 24 — autosave / recovery status model.
 * Pure: the editor route owns the timers + storage writes; this module turns
 * that state into user-facing labels, tones, and recommended actions so the
 * status pill, tooltips, and live regions stay consistent (and testable).
 */

export type SaveKind = "saved" | "saving" | "error" | "offline" | "disabled";

export interface SaveStatus {
  kind: SaveKind;
  /** User-facing detail (already friendly, e.g. storage error text). */
  message?: string;
  /** Epoch ms of the last successful durable write. */
  savedAt?: number;
}

export interface SaveDescription {
  label: string;
  tone: "ok" | "busy" | "bad" | "muted";
  hint: string;
  showRetry: boolean;
  showBackup: boolean;
}

export function describeSaveStatus(status: SaveStatus): SaveDescription {
  switch (status.kind) {
    case "saved":
      return {
        label: "Saved",
        tone: "ok",
        hint: "All changes saved locally + durably",
        showRetry: false,
        showBackup: false,
      };
    case "saving":
      return {
        label: "Saving…",
        tone: "busy",
        hint: "Writing to durable storage…",
        showRetry: false,
        showBackup: false,
      };
    case "offline":
      return {
        label: "Offline — will retry",
        tone: "muted",
        hint: status.message ?? "Durable storage is unreachable; edits are safe in memory and will retry.",
        showRetry: true,
        showBackup: true,
      };
    case "disabled":
      return {
        label: "Autosave off",
        tone: "muted",
        hint: "Autosave is disabled in Preferences — use Export JSON to back up.",
        showRetry: false,
        showBackup: true,
      };
    case "error":
      return {
        label: "Save failed",
        tone: "bad",
        hint: status.message ?? "Durable save failed — use Export JSON to back up.",
        showRetry: true,
        showBackup: true,
      };
    default:
      return {
        label: "Saving…",
        tone: "busy",
        hint: "Writing to durable storage…",
        showRetry: false,
        showBackup: false,
      };
  }
}

export function isSaveError(status: SaveStatus): boolean {
  return status.kind === "error" || status.kind === "offline";
}

export function shouldOfferBackup(status: SaveStatus): boolean {
  return describeSaveStatus(status).showBackup;
}

/** Live-region announcement for save transitions (polite, never blank). */
export function saveAnnouncement(status: SaveStatus): string {
  const described = describeSaveStatus(status);
  if (status.kind === "error" || status.kind === "offline") {
    return `${described.label}: ${described.hint}`;
  }
  return described.label;
}

/** Recovery banner decision: corrupt/missing loads offer restore when possible. */
export type LoadOutcome = "ready" | "missing" | "corrupt";

export interface RecoveryPlan {
  showRestore: boolean;
  showFresh: boolean;
  headline: string;
}

export function planRecovery(outcome: LoadOutcome, hasLastGood: boolean): RecoveryPlan {
  if (outcome === "missing") {
    return {
      showRestore: false,
      showFresh: true,
      headline: "Project not found",
    };
  }
  if (outcome === "corrupt") {
    return {
      showRestore: hasLastGood,
      showFresh: true,
      headline: "Saved project is unreadable",
    };
  }
  return { showRestore: false, showFresh: false, headline: "" };
}
