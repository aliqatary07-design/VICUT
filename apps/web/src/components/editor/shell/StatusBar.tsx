import { CircleAlert, Cloud, CloudOff, Loader } from "lucide-react";
import { Badge } from "#/components/ui/badge.tsx";
import { Button } from "#/components/ui/button.tsx";
import { Icon } from "#/components/design/Icon.tsx";
import type { SaveStatus, Project } from "#/lib/editor/index.ts";

/**
 * Mission 33 — status bar.
 *
 * Persistent, always-visible state that previously only existed as a 2.5 s
 * polite live region (`flash()`): save state, project shape, selection count,
 * offline flag and the viewport bucket the shell collapsed for. Because it is
 * always present it can be read without waiting for a transient message.
 */
export function StatusBar({
  project,
  saveStatus,
  offline,
  selectionCount,
  pxPerSecond,
  viewportBucket,
  onRetrySave,
  onBackup,
}: {
  project: Project;
  saveStatus: SaveStatus;
  offline: boolean;
  selectionCount: number;
  pxPerSecond: number;
  /** `"compact" | "medium" | "wide"` — which docks the shell collapsed for. */
  viewportBucket: "compact" | "medium" | "wide";
  /** Offered when a save failed or is queued offline. */
  onRetrySave?: () => void;
  onBackup?: () => void;
}) {
  return (
    <div
      role="status"
      aria-label="Editor status"
      className="flex h-[var(--vicut-status-h)] shrink-0 items-center gap-3 border-t border-[var(--vicut-chrome-line)] bg-[var(--vicut-panel)] px-3 text-[11px] text-muted-foreground"
    >
      <span className="truncate font-medium text-foreground/90">{project.name}</span>
      <Sep />
      <span className="tabular-nums">
        {project.width}×{project.height} · {project.fps.numerator}/{project.fps.denominator}fps
      </span>
      <Sep />
      <span className="tabular-nums">
        {project.tracks.main.clips.length +
          project.tracks.overlay.reduce((n, t) => n + t.clips.length, 0) +
          project.tracks.audio.reduce((n, t) => n + t.clips.length, 0)}{" "}
        clips
      </span>
      <Sep />
      <span className="tabular-nums">
        {selectionCount} selected
      </span>
      <Sep />
      <span className="tabular-nums" title="Timeline zoom">
        {Math.round(pxPerSecond)} px/s
      </span>

      <span className="flex-1" />

      {offline ? (
        <Badge variant="destructive" className="h-4 gap-1 px-1.5 text-[10px]">
          <Icon icon={CloudOff} size={10} />
          Offline — saves will retry
        </Badge>
      ) : null}
      {saveStatus.kind === "disabled" ? (
        <Badge variant="secondary" className="h-4 gap-1 px-1.5 text-[10px]">
          Autosave off
        </Badge>
      ) : null}
      <SavePill status={saveStatus} />
      {saveStatus.kind === "error" || saveStatus.kind === "offline" ? (
        <>
          {onRetrySave ? (
            <Button variant="ghost" size="xs" className="h-4 px-1 text-[10px] underline" onClick={onRetrySave}>
              Retry save
            </Button>
          ) : null}
          {onBackup ? (
            <Button variant="ghost" size="xs" className="h-4 px-1 text-[10px] underline" onClick={onBackup}>
              Back up JSON
            </Button>
          ) : null}
        </>
      ) : null}
      {viewportBucket !== "wide" ? (
        <Badge variant="outline" className="h-4 px-1.5 text-[10px]" title="Panels collapsed to fit this window">
          {viewportBucket === "compact" ? "Compact layout" : "Medium layout"}
        </Badge>
      ) : null}
    </div>
  );
}

function SavePill({ status }: { status: SaveStatus }) {
  const map = {
    saved: { label: "Saved", icon: Cloud, variant: "outline" as const },
    saving: { label: "Saving…", icon: Loader, variant: "secondary" as const },
    error: { label: "Save failed", icon: CircleAlert, variant: "destructive" as const },
    offline: { label: "Offline", icon: CloudOff, variant: "destructive" as const },
    disabled: { label: "Autosave off", icon: CloudOff, variant: "secondary" as const },
  } as const;
  const entry = map[status.kind];
  const IconComponent = entry.icon;
  return (
    <Badge
      variant={entry.variant}
      className="h-4 gap-1 px-1.5 text-[10px]"
      title={status.kind === "error" || status.kind === "offline" ? status.message ?? "" : undefined}
    >
      <Icon
        icon={IconComponent}
        size={10}
        className={status.kind === "saving" ? "animate-spin" : undefined}
      />
      {entry.label}
    </Badge>
  );
}

function Sep() {
  return <span aria-hidden="true" className="h-3 w-px bg-[var(--vicut-chrome-line-strong)]" />;
}