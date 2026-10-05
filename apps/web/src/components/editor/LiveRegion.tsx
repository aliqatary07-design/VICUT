/**
 * Mission 24 — polite/assertive live regions for async notices.
 * The editor route keeps a single `notice` string; these regions announce it
 * exactly once (polite for progress, assertive is reserved for errors via
 * `role=alert` in FriendlyError). Rendered always (visually hidden when
 * empty) so screen readers don't miss the first announcement.
 */
export function LiveNotice({ message }: { message: string | null }) {
  return (
    <p
      role="status"
      aria-live="polite"
      aria-atomic="true"
      className="vicut-live"
      style={{ minHeight: message ? undefined : 0, margin: message ? undefined : 0 }}
    >
      {message ? `✅ ${message}` : ""}
    </p>
  );
}

export function SkipLink({ targetId = "timeline-heading" }: { targetId?: string }) {
  return (
    <a
      href={`#${targetId}`}
      className="vicut-skip-link"
      onClick={(event) => {
        event.preventDefault();
        try {
          document.getElementById(targetId)?.focus();
          document.getElementById(targetId)?.scrollIntoView({ block: "start" });
        } catch {
          // Ignore (SSR/tests).
        }
      }}
    >
      Skip to timeline
    </a>
  );
}
