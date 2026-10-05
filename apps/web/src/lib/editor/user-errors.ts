/**
 * Mission 24 — user-friendly error mapping.
 * Pure: turns thrown values (validation, storage, media, export) into a
 * stable `{code,title,hint,action}` shape the UI can render without leaking
 * stack traces. Unknown errors fall back to a safe generic message that
 * still offers backup/retry actions. No editing logic lives here.
 */

export type UserErrorAction = "retry" | "backup" | "relink" | "fresh" | "none";

export interface UserError {
  code: string;
  title: string;
  hint: string;
  action: UserErrorAction;
}

const GENERIC: UserError = {
  code: "UNKNOWN",
  title: "Something went wrong",
  hint: "Your project is safe. Retry, or back up as JSON before reloading.",
  action: "retry",
};

function messageOf(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (typeof error === "string") return error;
  try {
    return JSON.stringify(error);
  } catch {
    return "unknown error";
  }
}

function codeOf(error: unknown): string {
  if (typeof error === "object" && error !== null && "code" in error) {
    const code = (error as { code?: unknown }).code;
    if (typeof code === "string" && code.length > 0) return code;
  }
  return "";
}

/**
 * Map any thrown value to friendly copy. Matching is deliberately
 * substring-based (storage/DOM errors vary by browser) but deterministic —
 * tests pin the important cases.
 */
export function toUserError(error: unknown): UserError {
  const code = codeOf(error).toUpperCase();
  const message = messageOf(error);
  const lower = message.toLowerCase();

  if (code === "QUOTAEXCEEDEDRROR" || code === "QUOTAEXCEEDEDERROR" || lower.includes("quota")) {
    return {
      code: "STORAGE_FULL",
      title: "Browser storage is full",
      hint: "Free space or back up as JSON — edits stay in memory until storage succeeds.",
      action: "backup",
    };
  }
  if (lower.includes("indexeddb") || lower.includes("idb") || lower.includes("durable")) {
    return {
      code: "DURABLE_UNAVAILABLE",
      title: "Durable storage is unavailable",
      hint: "Private mode or blocked storage — editing continues in memory; use Export JSON to back up.",
      action: "backup",
    };
  }
  if (lower.includes("corrupt") || lower.includes("unreadable") || lower.includes("invalid project")) {
    return {
      code: "PROJECT_CORRUPT",
      title: "Saved project is unreadable",
      hint: "The stored data was left untouched — restore the last good version or start fresh.",
      action: "fresh",
    };
  }
  if (lower.includes("not found") || lower.includes("missing")) {
    return {
      code: "NOT_FOUND",
      title: "Not found",
      hint: "Nothing was created or overwritten. Check the link or start a new project.",
      action: "fresh",
    };
  }
  if (lower.includes("overlap")) {
    return {
      code: "CLIP_OVERLAP",
      title: "Clips would overlap",
      hint: "Move or trim a neighbor first — the edit was rejected, nothing changed.",
      action: "none",
    };
  }
  if (lower.includes("locked")) {
    return {
      code: "TRACK_LOCKED",
      title: "Track is locked",
      hint: "Unlock the lane to edit it. Nothing changed.",
      action: "none",
    };
  }
  if (lower.includes("media") && (lower.includes("decode") || lower.includes("load") || lower.includes("relink"))) {
    return {
      code: "MEDIA_UNAVAILABLE",
      title: "Media is unavailable",
      hint: "Reimport or relink the file in the Browser — clips keep their timing.",
      action: "relink",
    };
  }
  if (lower.includes("export") || lower.includes("render") || lower.includes("encode")) {
    return {
      code: "EXPORT_FAILED",
      title: "Export failed",
      hint: "Try again with a shorter range or lower quality; your timeline is unchanged.",
      action: "retry",
    };
  }
  if (code.startsWith("TRACK_") || code.startsWith("CLIP_") || code === "INCOMPATIBLE_TRACK" || code === "EMPTY_NAME") {
    return {
      code: code || "INVALID_EDIT",
      title: "Edit not allowed",
      hint: message.length > 0 ? message : "The edit was rejected — nothing changed.",
      action: "none",
    };
  }
  if (error instanceof Error && message.length > 0 && message.length <= 240) {
    return { code: code || "ERROR", title: "Something went wrong", hint: message, action: "retry" };
  }
  return GENERIC;
}

/** One-liner for notices/toasts (title + hint, never blank). */
export function userErrorMessage(error: unknown): string {
  const friendly = toUserError(error);
  return `${friendly.title} — ${friendly.hint}`;
}
