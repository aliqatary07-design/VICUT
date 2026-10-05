import { Download, MonitorPlay, PanelBottom, Maximize2, Minimize2, RotateCw } from "lucide-react";
import { PanelHeader } from "#/components/design/PanelHeader.tsx";
import { IconButton } from "#/components/design/IconButton.tsx";
import { Tooltip, TooltipContent, TooltipTrigger } from "#/components/ui/tooltip.tsx";
import type { Project } from "#/lib/editor/index.ts";

/**
 * Mission 35 — monitor dock header with aspect ratio presets.
 */
function getAspectLabel(w: number, h: number): string {
  const gcd = (a: number, b: number): number => (b === 0 ? a : gcd(b, a % b));
  const d = gcd(w, h);
  return `${w / d}:${h / d}`;
}

export function MonitorHeader({
  project,
  onOpenExport,
  onToggleTimeline,
  timelineHidden,
  onSetAspect,
}: {
  project: Project;
  onOpenExport: () => void;
  onToggleTimeline: () => void;
  timelineHidden: boolean;
  onSetAspect: (w: number, h: number) => void;
}) {
  const currentAspect = getAspectLabel(project.width, project.height);

  return (
    <PanelHeader
      icon={MonitorPlay}
      title="Monitor"
      trailing={`${project.width}×${project.height} · ${project.fps.numerator}/${project.fps.denominator}fps`}
      actions={
        <>
          <div className="flex items-center gap-1">
            <span className="px-2 py-0.5 text-[10px] font-mono text-muted-foreground bg-[var(--vicut-sunken)] rounded">
              {currentAspect}
            </span>
            <Tooltip>
              <TooltipTrigger
                render={
                  <IconButton
                    icon={Maximize2}
                    label="Set 16:9 (1920×1080)"
                    size="icon-xs"
                    onClick={() => onSetAspect(1920, 1080)}
                  />
                }
              />
              <TooltipContent side="bottom" sideOffset={6}>16:9 (1920×1080)</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger
                render={
                  <IconButton
                    icon={RotateCw}
                    label="Set 9:16 (1080×1920)"
                    size="icon-xs"
                    onClick={() => onSetAspect(1080, 1920)}
                  />
                }
              />
              <TooltipContent side="bottom" sideOffset={6}>9:16 (1080×1920)</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger
                render={
                  <IconButton
                    icon={Minimize2}
                    label="Set 1:1 (1080×1080)"
                    size="icon-xs"
                    onClick={() => onSetAspect(1080, 1080)}
                  />
                }
              />
              <TooltipContent side="bottom" sideOffset={6}>1:1 (1080×1080)</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger
                render={
                  <IconButton
                    label="Set 4:3 (1440×1080)"
                    size="icon-xs"
                    onClick={() => onSetAspect(1440, 1080)}
                  >
                    📺
                  </IconButton>
                }
              />
              <TooltipContent side="bottom" sideOffset={6}>4:3 (1440×1080)</TooltipContent>
            </Tooltip>
          </div>
          <Tooltip>
            <TooltipTrigger
              render={
                <IconButton
                  icon={PanelBottom}
                  label={timelineHidden ? "Show timeline" : "Hide timeline"}
                  size="icon-xs"
                  aria-pressed={!timelineHidden}
                  onClick={onToggleTimeline}
                />
              }
            />
            <TooltipContent side="bottom" sideOffset={6}>
              {timelineHidden ? "Show timeline" : "Hide timeline"}
            </TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger
              render={
                <IconButton
                  icon={Download}
                  label="Export MP4"
                  size="icon-xs"
                  onClick={onOpenExport}
                />
              }
            />
            <TooltipContent side="bottom" sideOffset={6}>
              Export MP4 (H.264/AAC) with settings, validation and queue
            </TooltipContent>
          </Tooltip>
        </>
      }
    />
  );
}