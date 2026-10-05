import { forwardRef } from "react";
import {
  Gauge,
  Pause,
  Play,
  SkipBack,
  SkipForward,
  StepBack,
  StepForward,
  Square,
} from "lucide-react";
import { Icon } from "#/components/design/Icon.tsx";
import { IconButton } from "#/components/design/IconButton.tsx";
import { Badge } from "#/components/ui/badge.tsx";
import { Slider } from "#/components/ui/slider.tsx";
import {
  formatTimecode,
  getProjectDuration,
  ticksToSeconds,
  type Project,
} from "#/lib/editor/index.ts";

/**
 * Mission 33 — transport bar.
 *
 * Presentational only: every action is a callback into the transport controller
 * that `PreviewPanel` owns (it is the single owner of the audio engine and the
 * rAF clock — see UI-UX-AUDIT §9 "single owner of audioActiveRef"). This keeps
 * the engine orchestration in one place while letting the shell place the
 * transport as its own row under the monitor.
 *
 * Controls are disabled from real state (no project, zero duration, nothing to
 * undo), so no button is ever a dead click target.
 */
export interface TransportBarProps {
  project: Project;
  playhead: number;
  playing: boolean;
  /** Master level 0..1 from the audio engine (0 when idle/silent). */
  masterLevel: number;
  /** Loudness readout, or null while the engine is idle. */
  loudness: { peakDbFS: number; rmsDbFS: number; momentaryLufs: number } | null;
  audioActive: boolean;
  onTogglePlay: () => void;
  onStop: () => void;
  onStep: (frames: -1 | 1) => void;
  onSeekStart: () => void;
  onSeekEnd: () => void;
  onSeek: (ticks: number) => void;
  onToggleLoop: () => void;
  looping: boolean;
}

/**
 * Timecode readout. `data-vicut-timecode` picks up the global tabular-nums
 * rule from styles.css so digits never jitter during playback.
 */
export const Timecode = forwardRef<
  HTMLSpanElement,
  { project: Project; playhead: number; className?: string }
>(function Timecode({ project, playhead, className }, ref) {
  const duration = getProjectDuration(project);
  return (
    <span
      ref={ref}
      data-vicut-timecode=""
      className={className ?? "font-[family-name:var(--vicut-timecode)] text-[12px] text-foreground tabular-nums"}
      title="Current time / total duration"
    >
      {formatTimecode(playhead, project.fps)}
      <span className="text-muted-foreground"> / {formatTimecode(duration, project.fps)}</span>
    </span>
  );
});

export function TransportBar({
  project,
  playhead,
  playing,
  masterLevel,
  loudness,
  audioActive,
  onTogglePlay,
  onStop,
  onStep,
  onSeekStart,
  onSeekEnd,
  onSeek,
  onToggleLoop,
  looping,
}: TransportBarProps) {
  const duration = getProjectDuration(project);
  const atStart = playhead <= 0;
  const atEnd = duration > 0 && playhead >= duration;

  return (
    <div
      role="group"
      aria-label="Playback transport"
      className="flex h-[var(--vicut-toolbar-h)] shrink-0 items-center gap-1 border-t border-[var(--vicut-chrome-line)] bg-[var(--vicut-panel-raised)] px-2"
    >
      <IconButton
        icon={SkipBack}
        label="Go to start"
        title="Go to start (Home)"
        variant="ghost"
        disabled={atStart}
        onClick={onSeekStart}
      />
      <IconButton
        icon={StepBack}
        label="Step one frame back"
        title="Step one frame back (←)"
        variant="ghost"
        disabled={duration === 0}
        onClick={() => onStep(-1)}
      />
      <IconButton
        icon={playing ? Pause : Play}
        label={playing ? "Pause" : "Play"}
        title={playing ? "Pause (Space)" : "Play (Space)"}
        variant="secondary"
        className="w-16"
        disabled={duration === 0}
        onClick={onTogglePlay}
      />
      <IconButton
        icon={Square}
        label="Stop"
        title="Stop"
        variant="ghost"
        disabled={!playing && atStart}
        onClick={onStop}
      />
      <IconButton
        icon={StepForward}
        label="Step one frame forward"
        title="Step one frame forward (→)"
        variant="ghost"
        disabled={duration === 0}
        onClick={() => onStep(1)}
      />
      <IconButton
        icon={SkipForward}
        label="Go to end"
        title="Go to end (End)"
        variant="ghost"
        disabled={atEnd}
        onClick={onSeekEnd}
      />
      <IconButton
        icon={Gauge}
        label={looping ? "Disable loop playback" : "Loop playback"}
        title="Loop the timeline range"
        variant={looping ? "secondary" : "ghost"}
        aria-pressed={looping}
        disabled={duration === 0}
        onClick={onToggleLoop}
      />

      <span className="mx-1 h-5 w-px bg-[var(--vicut-chrome-line-strong)]" />

      <Timecode project={project} playhead={playhead} className="shrink-0 px-1 font-[family-name:var(--vicut-timecode)] text-[12px] text-foreground tabular-nums" />

      <div className="flex min-w-24 flex-1 items-center px-2">
        <Slider
          aria-label="Seek"
          min={0}
          max={Math.max(1, duration)}
          step={1}
          value={[Math.min(playhead, Math.max(1, duration))]}
          onValueChange={(value) => {
            const next = Array.isArray(value) ? value[0] : value;
            if (typeof next === "number") onSeek(next);
          }}
          onValueCommitted={() => onSeekEnd()}
        />
      </div>

      <div className="flex shrink-0 items-center gap-2">
        <span
          role="meter"
          aria-label="Master audio level"
          aria-valuenow={Math.round(masterLevel * 100)}
          aria-valuemin={0}
          aria-valuemax={100}
          title={audioActive ? "Master level (audio engine)" : "Master level (engine idle — playing silently)"}
          className="h-1.5 w-16 overflow-hidden rounded-full bg-[var(--vicut-sunken)]"
        >
          <span
            className="block h-full rounded-full"
            style={{
              width: `${Math.round(masterLevel * 100)}%`,
              background: masterLevel > 0.9 ? "var(--destructive)" : "var(--vicut-track-audio)",
            }}
          />
        </span>
        <Badge
          variant="outline"
          className="h-4 px-1 font-[family-name:var(--vicut-timecode)] text-[10px] tabular-nums"
          title="Peak / RMS / momentary LUFS of the live mix (same math as export)"
        >
          <Icon icon={audioActive ? Gauge : Square} size={10} className="text-muted-foreground" />
          {loudness
            ? `pk ${fmt(loudness.peakDbFS)} · rms ${fmt(loudness.rmsDbFS)} · ${fmt(loudness.momentaryLufs)} LUFS`
            : audioActive
              ? "listening"
              : "engine idle"}
        </Badge>
        <span
          className="font-[family-name:var(--vicut-timecode)] text-[10px] text-muted-foreground tabular-nums"
          title="Playhead position in seconds"
        >
          {ticksToSeconds(playhead).toFixed(2)}s
        </span>
      </div>
    </div>
  );
}

function fmt(value: number): string {
  return Number.isFinite(value) ? value.toFixed(1) : "−∞";
}