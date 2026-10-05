import { useRef, useSyncExternalStore, type ReactNode } from "react";
import { Magnet, PanelBottomOpen } from "lucide-react";
import { PanelHeader } from "#/components/design/PanelHeader.tsx";
import { Icon } from "#/components/design/Icon.tsx";
import { IconButton } from "#/components/design/IconButton.tsx";
import { Tooltip, TooltipContent, TooltipTrigger } from "#/components/ui/tooltip.tsx";
import { TimelinePanel } from "../TimelinePanel.tsx";
import { PanelBoundary } from "../ErrorBoundary.tsx";
import { SkipLink } from "../LiveRegion.tsx";
import { editorStore, formatTimecode } from "#/lib/editor/index.ts";

/**
 * Mission 33 — bottom dock (timeline).
 *
 * The timeline panel itself is untouched (it is the strongest asset in the repo
 * per UI-UX-AUDIT §8): virtualization, memoized clip cards, preview-vs-commit
 * drags and the isolated 60 Hz playhead all stay exactly as they were. This dock
 * only supplies the header, the snap affordance, the collapse control and the
 * skip-link target so the timeline is reachable by keyboard.
 */
export function TimelineDock({
  snap,
  onToggleSnap,
  onCollapse,
  onNotice,
  showWaveforms,
  children,
}: {
  snap: boolean;
  onToggleSnap: () => void;
  onCollapse: () => void;
  onNotice: (message: string) => void;
  showWaveforms: boolean;
  /** Extra dock actions (export/queue indicator) rendered in the header. */
  children?: ReactNode;
}) {
  const headingRef = useRef<HTMLDivElement | null>(null);

  return (
    <>
      <PanelHeader
        icon={Magnet}
        title="Timeline"
        actions={
          <>
            <Tooltip>
              <TooltipTrigger
                render={
                  <IconButton
                    icon={Magnet}
                    label={snap ? "Snapping on" : "Snapping off"}
                    size="icon-xs"
                    variant={snap ? "secondary" : "ghost"}
                    aria-pressed={snap}
                    onClick={onToggleSnap}
                  />
                }
              />
              <TooltipContent side="top" sideOffset={6}>
                {snap ? "Snapping on — clips align to edits, markers and the playhead" : "Snapping off"}
              </TooltipContent>
            </Tooltip>
            {children}
            <IconButton
              icon={PanelBottomOpen}
              label="Collapse timeline panel"
              size="icon-xs"
              onClick={onCollapse}
            />
          </>
        }
      />
      <div
        ref={headingRef}
        id="timeline-heading"
        tabIndex={-1}
        aria-label="Timeline section"
        className="vicut-scroll outline-none"
      >
        <SkipLink targetId="timeline-heading" />
        <PanelBoundary label="timeline">
          <TimelinePanel onNotice={onNotice} showWaveforms={showWaveforms} />
        </PanelBoundary>
      </div>
    </>
  );
}

/**
 * Timeline collapsed strip. The timeline is the primary surface, so collapsing
 * it is opt-in. The strip subscribes to the transport slice itself rather than
 * receiving the playhead as a prop, so the shell never re-renders at 60 Hz.
 */
export function TimelineCollapsed({ onExpand }: { onExpand: () => void }) {
  const transport = useSyncExternalStore(
    editorStore.subscribeTransport,
    editorStore.getTransportSnapshot,
    editorStore.getTransportSnapshot,
  );
  const fps = editorStore.getState().project?.fps;
  return (
    <div className="flex h-7 shrink-0 items-center gap-2 border-t border-[var(--vicut-chrome-line)] bg-[var(--vicut-panel)] px-2">
      <IconButton
        icon={PanelBottomOpen}
        label="Expand timeline panel"
        size="icon-xs"
        onClick={onExpand}
      />
      <span className="text-[10px] tracking-wide text-muted-foreground uppercase">Timeline</span>
      {fps ? (
        <span
          data-vicut-timecode=""
          className="font-[family-name:var(--vicut-timecode)] text-[11px] text-foreground tabular-nums"
          title="Playhead position"
        >
          {formatTimecode(transport.playhead, fps)}
        </span>
      ) : null}
      <span className="flex-1" />
      <Icon icon={Magnet} size={11} className="text-muted-foreground" />
    </div>
  );
}