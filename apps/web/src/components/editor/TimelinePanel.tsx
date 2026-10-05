import { memo, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import {
  autoRulerStep,
  clipKeyframeMarks,
  collectSnapTargets,
  downsamplePeaksMemo,
  editorStore,
  formatTimecode,
  getCaptions,
  getMarkers,
  getPeaks,
  getProjectDuration,
  layoutTrack,
  peaksVersion,
  pxToTicks,
  rulerMarks,
  selectClipIdsInRange,
  subscribePeaks,
  SNAP_THRESHOLD_PX,
  snapTicksToTargets,
  ticksToPx,
  ticksToSeconds,
  TICKS_PER_SECOND,
  visibleLayoutRange,
  waveformBarCount,
  type Clip,
  type Track,
} from "#/lib/editor/index.ts";
import { useBinState, useDocState, useTransportState, useViewState } from "./useEditor.ts";
import { ClipContextMenu, LaneContextMenu } from "./EditorContextMenus.tsx";

/**
 * Track header width in px. A single constant because the ruler gutter, the lane
 * header and the scroll width must stay in sync (it used to be the literal `150`
 * repeated in five places).
 */
const TRACK_HEADER_W = 150;

/**
 * Mission 23 — horizontal viewport for timeline virtualization (pixels in
 * lane space). Null = unknown width (SSR/tests) → render everything.
 */
export interface TimelineViewport {
  left: number;
  right: number;
}

/**
 * Mission 23 — transport-only playhead line. This is the ONLY component in
 * a lane that subscribes to the 60Hz transport slice, so clip DOM never
 * re-renders during playback/scrub — only this 2px line moves.
 */
function LanePlayhead() {
  const { playhead } = useTransportState();
  const { pxPerSecond } = useViewState();
  const left = ticksToPx(playhead, { pxPerSecond });
  return (
    <div
      aria-hidden
      style={{
        position: "absolute",
        left,
        top: 0,
        bottom: 0,
        width: 1,
        background: "var(--vicut-playhead)",
        pointerEvents: "none",
        zIndex: 5,
      }}
    />
  );
}

/**
 * RMS bars for audio clips with decoded peaks (CSS only).
 *
 * Mission 23 — waveform LOD: bar count follows the clip's pixel width
 * (one bar per ~3px, 8..96) instead of a fixed 48 for every clip, and the
 * max-pool downsample is memoized per peaks identity + width so the 60Hz
 * scrub path never recomputes it. Memoized: unrelated doc edits skip the
 * strip entirely (peaks arrays are stable until re-decoded).
 */
const WaveformStrip = memo(function WaveformStrip({
  assetId,
  widthPx,
}: {
  assetId: string;
  widthPx: number;
}) {
  useSyncExternalStore(subscribePeaks, peaksVersion, peaksVersion);
  const peaks = getPeaks(assetId);
  const bars = useMemo(
    () => (peaks ? downsamplePeaksMemo(peaks, waveformBarCount(widthPx)) : null),
    [peaks, widthPx],
  );
  if (!bars) return null;
  return (
    <div
      aria-hidden
      style={{ position: "absolute", inset: "16px 14px 2px", display: "flex", gap: 1, alignItems: "center" }}
    >
      {bars.map((v, i) => (
        <span
          key={i}
          style={{
            flex: 1,
            height: `${Math.max(8, Math.round(v * 100))}%`,
            background: "var(--vicut-waveform)",
            borderRadius: 1,
          }}
        />
      ))}
    </div>
  );
});

interface DragState {
  mode: "move" | "trim-start" | "trim-end" | "fade-in" | "fade-out";
  trackId: string;
  clipId: string;
  grabOffsetPx: number;
  pointerId: number;
}

/**
 * Mission 20 — gain-envelope dots for audio clips (one per envelope point
 * along the clip's top edge). Clicking a dot seeks to it; shaping happens
 * in the Inspector (add-at-playhead, per-point gain, delete).
 */
const EnvelopeStrip = memo(function EnvelopeStrip({ clip }: { clip: Clip }) {
  const points = clip.audioFx?.envelope ?? [];
  if (points.length === 0 || clip.duration <= 0) return null;
  return (
    <div
      aria-label={`${points.length} envelope points`}
      style={{ position: "absolute", left: 12, right: 12, top: 2, height: 10, pointerEvents: "none" }}
    >
      {points.map((point, i) => (
        <span
          key={`${point.time}-${i}`}
          title={`gain ${point.gain} @ ${(point.time / 120000).toFixed(2)}s — click to seek`}
          onClick={(event) => {
            event.stopPropagation();
            editorStore.setPlayhead(clip.start + point.time);
          }}
          onPointerDown={(event) => event.stopPropagation()}
          style={{
            position: "absolute",
            left: `calc(${(point.time / clip.duration) * 100}% - 4px)`,
            top: 1,
            width: 8,
            height: 8,
            borderRadius: "50%",
            background: "var(--vicut-snap)",
            border: "1px solid rgba(0,0,0,0.45)",
            pointerEvents: "auto",
            cursor: "pointer",
          }}
        />
      ))}
    </div>
  );
});

/**
 * Mission 16 — visible keyframe representation: one diamond per key
 * (every animated prop plus speed/remap keys) along the clip's bottom edge.
 * Clicking a diamond seeks to it (keys are the animation's landmarks).
 *
 * Mission 23 — diamond LOD: capped at 96 rendered diamonds (clips with
 * hundreds of keys show a "+n" overflow instead of thousands of nodes).
 * Memoized on the clip ref (writers replace the clip on key edits).
 */
const KeyframeStrip = memo(function KeyframeStrip({ clip }: { clip: Clip }) {
  const marks = clipKeyframeMarks(clip);
  if (marks.length === 0 || clip.duration <= 0) return null;
  const MAX_DIAMONDS = 96;
  const shown = marks.length > MAX_DIAMONDS ? marks.slice(0, MAX_DIAMONDS) : marks;
  const hidden = marks.length - shown.length;
  const timeMapped =
    clip.timeMap?.reverse === true ||
    clip.timeMap?.freeze === true ||
    (clip.timeMap?.speedKeys?.length ?? 0) > 0 ||
    (clip.timeMap?.remapKeys?.length ?? 0) > 0;
  return (
    <div
      aria-hidden={false}
      aria-label={`${marks.length} keyframes`}
      style={{
        position: "absolute",
        left: 12,
        right: 12,
        bottom: 2,
        height: 10,
        pointerEvents: "none",
      }}
    >
{timeMapped ? (
          <span
            title="Time mapped (freeze/reverse/ramps/remap)"
            className="absolute top-[-2px] left-0 text-[9px] text-[var(--vicut-snap)]"
          >
            ⏱
          </span>
        ) : null}
      {shown.map((mark, i) => (
        <span
          key={`${mark.prop}-${mark.time}-${i}`}
          title={`${mark.prop} @ ${ticksToSeconds(mark.time).toFixed(2)}s — click to seek`}
          onClick={(event) => {
            event.stopPropagation();
            editorStore.setPlayhead(clip.start + mark.time);
          }}
          onPointerDown={(event) => event.stopPropagation()}
          style={{
            position: "absolute",
            left: `calc(${(mark.time / clip.duration) * 100}% - 4px)`,
            top: 1,
            width: 8,
            height: 8,
            transform: "rotate(45deg)",
            background:
              mark.prop === "speed" || mark.prop === "remap" ? "var(--vicut-snap)" : "#fff",
            border: "1px solid rgba(0,0,0,0.45)",
            borderRadius: 1,
            pointerEvents: "auto",
            cursor: "pointer",
          }}
        />
      ))}
{hidden > 0 ? (
          <span
            title={`${hidden} more keyframes (zoom in to place them precisely)`}
            className="pointer-events-auto absolute top-[-2px] right-0 text-[9px] text-white"
          >
            +{hidden}
          </span>
        ) : null}
    </div>
  );
});

interface MarqueeState {
  anchorPx: number;
  currentPx: number;
}

const MARQUEE_THRESHOLD_PX = 4;

const TRACK_COLORS: Record<Track["kind"], string> = {
  main: "var(--vicut-track-video)",
  overlay: "var(--vicut-track-overlay)",
  audio: "var(--vicut-track-audio)",
};

/** Lane header: name (double-click renames) + mute/solo/lock/eye + reorder + delete. */
/** Mission 20 — sidechain ducking declared on a music lane. */
function DuckingControl({ track, onNotice }: { track: Track; onNotice: (message: string) => void }) {
  const { project } = useDocState();
  if (track.kind !== "audio" || !project) return null;
  const sources = project.tracks.audio.filter((t) => t.id !== track.id);
  const ducking = track.ducking;
  return (
    <div className="flex flex-wrap items-center gap-1 text-[10px] text-muted-foreground">
      <label title="Duck this lane under a dialogue lane" className="flex items-center gap-1">
        <input
          type="checkbox"
          aria-label={`Duck ${track.name} under dialogue`}
          checked={ducking !== undefined}
          onChange={(event) => {
            try {
              if (!event.target.checked) {
                editorStore.setTrackDucking(track.id, undefined);
              } else if (sources.length > 0) {
                editorStore.setTrackDucking(track.id, {
                  sourceTrackId: sources[0].id,
                  depthDb: 6,
                  attackTicks: 12000,
                  releaseTicks: 24000,
                });
              } else {
                onNotice("Add a second audio lane as the dialogue source first");
              }
            } catch (error) {
              onNotice(error instanceof Error ? error.message : "Ducking update failed");
            }
          }}
        />
        Duck
      </label>
      {ducking ? (
        <>
          <select
            aria-label="Ducking dialogue source"
            className="max-w-16 rounded-sm border border-[var(--vicut-chrome-line-strong)] bg-[var(--vicut-sunken)] px-1 text-[10px] text-foreground"
            value={ducking.sourceTrackId}
            onChange={(event) => {
              try {
                editorStore.setTrackDucking(track.id, { ...ducking, sourceTrackId: event.target.value });
              } catch (error) {
                onNotice(error instanceof Error ? error.message : "Ducking update failed");
              }
            }}
          >
            {sources.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name}
              </option>
            ))}
          </select>
          <label title="Ducking depth in dB" style={{ display: "flex", gap: 2, alignItems: "center" }}>
            −
            <input
              type="number"
              aria-label="Ducking depth dB"
              min={0}
              max={24}
              step={1}
              value={ducking.depthDb}
              className="w-10 rounded-sm border border-[var(--vicut-chrome-line-strong)] bg-[var(--vicut-sunken)] px-1 text-[10px] text-foreground"
              onChange={(event) => {
                const v = Number(event.target.value);
                if (!Number.isFinite(v)) return;
                try {
                  editorStore.setTrackDucking(track.id, { ...ducking, depthDb: v });
                } catch (error) {
                  onNotice(error instanceof Error ? error.message : "Ducking update failed");
                }
              }}
            />
            dB
          </label>
        </>
      ) : null}
    </div>
  );
}

function TrackHeader({ track, onNotice }: { track: Track; onNotice: (message: string) => void }) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(track.name);

  function fail(error: unknown) {
    onNotice(error instanceof Error ? error.message : "Track update failed");
  }

  function flag(
    label: string,
    title: string,
    active: boolean,
    onToggle: () => void,
  ) {
    return (
      <button
        type="button"
        title={title}
        aria-label={title}
        aria-pressed={active}
        onClick={() => {
          try {
            onToggle();
          } catch (error) {
            fail(error);
          }
        }}
        className="h-5 min-w-5 rounded border border-[var(--vicut-chrome-line-strong)] px-1 text-[10px] transition-colors"
        style={{
          fontWeight: active ? 600 : 400,
          background: active ? "var(--vicut-accent)" : "transparent",
          color: active ? "var(--vicut-accent-fg)" : "var(--muted-foreground)",
        }}
      >
        {label}
      </button>
    );
  }

  return (
    <div
      className="grid gap-1 border-r border-[var(--vicut-chrome-line)] bg-[var(--vicut-timeline-header)] px-1.5 py-1 text-[11px]"
      style={{ width: TRACK_HEADER_W }}
    >
      {editing ? (
        <input
          aria-label="Track name"
          autoFocus
          value={draft}
          style={{ width: "100%", fontSize: 12 }}
          onChange={(event) => setDraft(event.target.value)}
          onBlur={() => {
            setEditing(false);
            if (draft.trim() && draft.trim() !== track.name) {
              try {
                editorStore.renameTrack(track.id, draft.trim());
              } catch (error) {
                fail(error);
              }
            }
          }}
          onKeyDown={(event) => {
            if (event.key === "Enter") (event.target as HTMLInputElement).blur();
            if (event.key === "Escape") {
              setDraft(track.name);
              setEditing(false);
            }
          }}
        />
      ) : (
        <strong
          title="Double-click to rename"
          onDoubleClick={() => {
            setDraft(track.name);
            setEditing(true);
          }}
          style={{ cursor: "text", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}
        >
          {track.name}
        </strong>
      )}
      <div className="text-[9px] tracking-wide text-muted-foreground uppercase">{track.kind}</div>
      <div className="flex flex-wrap gap-1">
        {flag("M", track.muted ? "Unmute track" : "Mute track", track.muted, () =>
          editorStore.setTrackFlags(track.id, { muted: !track.muted }),
        )}
        {flag("S", track.solo ? "Unsolo track" : "Solo track", track.solo, () =>
          editorStore.setTrackFlags(track.id, { solo: !track.solo }),
        )}
        {flag("L", track.locked ? "Unlock track" : "Lock track", track.locked, () =>
          editorStore.setTrackFlags(track.id, { locked: !track.locked }),
        )}
        {track.kind !== "audio"
          ? flag(
              "V",
              track.visible !== false ? "Hide track" : "Show track",
              track.visible === false,
              () => editorStore.setTrackFlags(track.id, { visible: !(track.visible !== false) }),
            )
          : null}
        {track.kind !== "main" ? (
          <>
            <button
              type="button"
              title="Move track up"
              aria-label={`Move ${track.name} up`}
              className="h-5 min-w-5 rounded border border-[var(--vicut-chrome-line-strong)] px-1 text-[10px] text-muted-foreground transition-colors hover:text-foreground"
              onClick={() => {
                try {
                  editorStore.moveTrack(track.id, -1);
                } catch (error) {
                  fail(error);
                }
              }}
            >
              ↑
            </button>
            <button
              type="button"
              title="Move track down"
              aria-label={`Move ${track.name} down`}
              className="h-5 min-w-5 rounded border border-[var(--vicut-chrome-line-strong)] px-1 text-[10px] text-muted-foreground transition-colors hover:text-foreground"
              onClick={() => {
                try {
                  editorStore.moveTrack(track.id, 1);
                } catch (error) {
                  fail(error);
                }
              }}
            >
              ↓
            </button>
            <button
              type="button"
              title="Delete track and its clips"
              aria-label={`Delete track ${track.name}`}
              className="h-5 min-w-5 rounded border border-[var(--vicut-chrome-line-strong)] px-1 text-[10px] text-destructive transition-colors hover:bg-destructive/15"
              onClick={() => {
                try {
                  editorStore.removeTrack(track.id);
                  onNotice(`Removed track ${track.name}`);
                } catch (error) {
                  fail(error);
                }
              }}
            >
              ✕
            </button>
          </>
        ) : null}
      </div>
      <DuckingControl track={track} onNotice={onNotice} />
    </div>
  );
}

/**
 * Mission 23 — lane drag actions shared with memoized clip cards via a
 * stable ref (cards skip re-render on unrelated edits; the ref always
 * points at the latest closures).
 */
interface LaneActions {
  seekFromPointer(clientX: number): void;
  startDrag(
    event: React.PointerEvent,
    mode: DragState["mode"],
    clip: Clip,
    clipLeftPx: number,
  ): void;
  commitDrag(clientX: number, final: boolean, clipId: string): void;
  clearDrag(clipId: string): void;
}

/**
 * Mission 23 — memoized clip card. Re-renders only when the clip ref,
 * geometry, selection, missing state, lane kind, or zoom changes (untouched
 * clips keep stable refs across commits via structural sharing, so typing
 * in the Inspector or dragging one clip no longer re-renders the other
 * 999). Drag callbacks arrive via a stable ref and are excluded from the
 * comparison.
 */
const ClipCard = memo(
  function ClipCard({
    clip,
    leftPx,
    widthPx,
    selected,
    missing,
    trackKind,
    pxPerSecond,
    showWaveforms,
    actionsRef,
    dragRef,
  }: {
    clip: Clip;
    leftPx: number;
    widthPx: number;
    selected: boolean;
    missing: boolean;
    trackKind: Track["kind"];
    pxPerSecond: number;
    showWaveforms: boolean;
    actionsRef: React.RefObject<LaneActions>;
    dragRef: React.RefObject<DragState | null>;
  }) {
    const scale = { pxPerSecond };
    function dragMove(event: React.PointerEvent) {
      if (dragRef.current?.clipId === clip.id && event.buttons > 0) {
        actionsRef.current?.commitDrag(event.clientX, false, clip.id);
      }
    }
    function dragUp(event: React.PointerEvent) {
      if (dragRef.current?.clipId === clip.id) {
        actionsRef.current?.commitDrag(event.clientX, true, clip.id);
        actionsRef.current?.clearDrag(clip.id);
      }
    }
    return (
      <div
        role="button"
        aria-label={missing ? `${clip.name} (missing media)` : clip.name}
        aria-pressed={selected}
        tabIndex={0}
        title={`${clip.name} — ${ticksToSeconds(clip.start).toFixed(2)}s + ${ticksToSeconds(clip.duration).toFixed(2)}s${missing ? " — ⚠ missing media, relink in Browser" : ""} (drag to move, edges to trim; Enter selects, Shift+Enter adds)`}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            event.stopPropagation();
            if (event.shiftKey) editorStore.toggleClipSelection(clip.id);
            else editorStore.selectClip(clip.id);
          }
        }}
        style={{
          position: "absolute",
          left: leftPx,
          width: widthPx,
          top: 8,
          bottom: 8,
          background: selected ? TRACK_COLORS[trackKind] : `color-mix(in oklch, ${TRACK_COLORS[trackKind]} 62%, var(--vicut-panel))`,
          color: "var(--vicut-track-clip-fg)",
          borderRadius: 4,
          fontSize: 11,
          overflow: "hidden",
          cursor: "grab",
          border: selected
            ? "2px solid var(--vicut-selection)"
            : missing
              ? "2px dashed var(--destructive)"
              : "1px solid color-mix(in oklch, var(--vicut-chrome-line-strong) 60%, transparent)",
          opacity: missing ? 0.55 : 1,
          touchAction: "none",
        }}
        onClick={(event) => {
          event.stopPropagation();
          // Shift-click toggles multi-select; plain click selects + seeks.
          if (event.shiftKey) {
            editorStore.toggleClipSelection(clip.id);
          } else {
            editorStore.selectClip(clip.id);
            actionsRef.current?.seekFromPointer(event.clientX);
          }
        }}
        onPointerDown={(event) => {
          // Shift-click toggles without starting a drag.
          if (event.shiftKey) return;
          actionsRef.current?.startDrag(event, "move", clip, leftPx);
        }}
        onPointerMove={dragMove}
        onPointerUp={dragUp}
      >
        <div
style={{
          position: "absolute",
          left: 0,
          top: 0,
          bottom: 0,
          width: 10,
          cursor: "ew-resize",
          background: "rgba(255,255,255,0.22)",
        }}
        onPointerDown={(event) => actionsRef.current?.startDrag(event, "trim-start", clip, leftPx)}
          onPointerMove={dragMove}
          onPointerUp={dragUp}
        />
        <div style={{ padding: "4px 14px", whiteSpace: "nowrap" }}>{clip.name}</div>
        {showWaveforms && trackKind === "audio" && clip.assetId ? (
          <WaveformStrip assetId={clip.assetId} widthPx={widthPx} />
        ) : null}
        <KeyframeStrip clip={clip} />
        {trackKind === "audio" ? <EnvelopeStrip clip={clip} /> : null}
        {trackKind === "audio" ? (
          <>
            <div
              title={`Fade in ${((clip.fadeInTicks ?? 0) / 120000).toFixed(2)}s — drag to adjust`}
              style={{
                position: "absolute",
                left: 10,
                top: 0,
                width: Math.max(8, ticksToPx(clip.fadeInTicks ?? 0, scale)),
                height: 12,
                cursor: "ew-resize",
                background: "linear-gradient(to right, rgba(253,230,138,0.9), rgba(253,230,138,0))",
                clipPath: "polygon(0 0, 100% 0, 0 100%)",
              }}
              onPointerDown={(event) => actionsRef.current?.startDrag(event, "fade-in", clip, leftPx)}
              onPointerMove={dragMove}
              onPointerUp={dragUp}
            />
            <div
              title={`Fade out ${((clip.fadeOutTicks ?? 0) / 120000).toFixed(2)}s — drag to adjust`}
              style={{
                position: "absolute",
                right: 10,
                top: 0,
                width: Math.max(8, ticksToPx(clip.fadeOutTicks ?? 0, scale)),
                height: 12,
                cursor: "ew-resize",
                background: "linear-gradient(to left, rgba(253,230,138,0.9), rgba(253,230,138,0))",
                clipPath: "polygon(0 0, 100% 0, 100% 100%)",
              }}
              onPointerDown={(event) => actionsRef.current?.startDrag(event, "fade-out", clip, leftPx)}
              onPointerMove={dragMove}
              onPointerUp={dragUp}
            />
          </>
        ) : null}
        <div
style={{
          position: "absolute",
          right: 0,
          top: 0,
          bottom: 0,
          width: 10,
          cursor: "ew-resize",
          background: "rgba(255,255,255,0.22)",
        }}
        onPointerDown={(event) => actionsRef.current?.startDrag(event, "trim-end", clip, leftPx)}
          onPointerMove={dragMove}
          onPointerUp={dragUp}
        />
      </div>
    );
  },
  (prev, next) =>
    prev.clip === next.clip &&
    prev.leftPx === next.leftPx &&
    prev.widthPx === next.widthPx &&
    prev.selected === next.selected &&
    prev.missing === next.missing &&
    prev.trackKind === next.trackKind &&
    prev.pxPerSecond === next.pxPerSecond &&
    prev.showWaveforms === next.showWaveforms,
);

function TrackLane({
  track,
  viewTicks,
  transitions,
  viewport,
  showWaveforms,
  onNotice,
}: {
  track: Track;
  viewTicks: number;
  transitions: Array<{ id: string; at: number; durationTicks: number; type: string }>;
  /** Mission 23 — horizontal window for clip virtualization (null = render all). */
  viewport: TimelineViewport | null;
  showWaveforms: boolean;
  onNotice: (message: string) => void;
}) {
  // Mission 23 — lanes subscribe to doc (clips + selection), view (zoom)
  // and bin (missing-media dimming) only. The 60Hz transport slice lives
  // exclusively in <LanePlayhead/>, so playback/scrub never re-renders clip
  // DOM. Bin changes are rare, so this stays quiet during playback.
  const { selectedClipIds } = useDocState();
  const { pxPerSecond, snap } = useViewState();
  const { assets } = useBinState();
  const laneRef = useRef<HTMLDivElement>(null);
  const dragRef = useRef<DragState | null>(null);
  const marqueeAnchorRef = useRef<number | null>(null);
  const [marquee, setMarquee] = useState<MarqueeState | null>(null);
  // Mission 34 — snap indicator state for visual feedback during drag
  const [snapIndicator, setSnapIndicator] = useState<{ x: number; label: string } | null>(null);
  const selectionSet = useMemo(() => new Set(selectedClipIds), [selectedClipIds]);
  const scale = useMemo(() => ({ pxPerSecond }), [pxPerSecond]);
  // Assets with playable bytes, by stable id (identity only, never names).
  const playableIds = useMemo(() => {
    const ids = new Set<string>();
    for (const a of assets) {
      if (a.objectUrl) ids.add(a.id);
    }
    return ids;
  }, [assets]);
  const layouts = layoutTrack(track, scale);
  const laneWidth = Math.max(1, ticksToPx(viewTicks, scale));
  // Mission 23 — timeline virtualization: only clips intersecting the
  // viewport (+overscan) mount DOM nodes. Absolute positions are preserved,
  // so scroll width and drag math are unchanged; without a known viewport
  // (SSR/tests) every clip renders as before.
  const range = useMemo(
    () => (viewport ? visibleLayoutRange(layouts, viewport.left, viewport.right) : null),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [layouts, viewport?.left, viewport?.right],
  );
  const visibleLayouts = range ? layouts.slice(range.start, range.end) : layouts;
  const visibleTransitions = useMemo(() => {
    if (!viewport) return transitions;
    const lo = viewport.left - 20;
    const hi = viewport.right + 20;
    return transitions.filter((t) => {
      const x = ticksToPx(t.at, scale);
      return x >= lo && x <= hi;
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [transitions, viewport?.left, viewport?.right, pxPerSecond]);

  function lanePx(clientX: number): number {
    const rect = laneRef.current?.getBoundingClientRect();
    if (!rect) return 0;
    return clientX - rect.left;
  }

  function seekFromPointer(clientX: number) {
    editorStore.setPlayhead(pxToTicks(lanePx(clientX), scale));
  }

  function commitDrag(clientX: number, final: boolean, clipId?: string) {
    const drag = dragRef.current;
    if (!drag) return;
    if (clipId !== undefined && drag.clipId !== clipId) return;
    const pointerPx = lanePx(clientX);
    try {
      if (drag.mode === "move") {
        const newStart = pxToTicks(Math.max(0, pointerPx - drag.grabOffsetPx), scale);
        // Mission 34 — show snap indicator during drag preview
        if (!final && snap) {
          const project = editorStore.getState().project;
          if (project) {
            const targets = collectSnapTargets(project, {
              excludeClipIds: [drag.clipId],
              playhead: editorStore.getState().playhead,
            });
            const threshold = Math.max(0, Math.round((SNAP_THRESHOLD_PX / pxPerSecond) * TICKS_PER_SECOND));
            const target = snapTicksToTargets(newStart, targets, threshold);
            if (target !== newStart) {
              const snapX = ticksToPx(target, scale);
              setSnapIndicator({ x: snapX, label: `snap ${ticksToSeconds(Math.abs(target - newStart)).toFixed(2)}s` });
            } else {
              setSnapIndicator(null);
            }
          }
        }
        if (final) editorStore.moveClip(drag.trackId, drag.clipId, newStart);
        else editorStore.moveClipRaw(drag.trackId, drag.clipId, newStart);
      } else if (drag.mode === "trim-start") {
        // Mission 9 preview-vs-commit: mousemoves preview, release journals once.
        // Mission 34 — show snap indicator during trim preview
        if (!final && snap) {
          const project = editorStore.getState().project;
          if (project) {
            const trimTicks = pxToTicks(pointerPx, scale);
            const targets = collectSnapTargets(project, {
              excludeClipIds: [drag.clipId],
              playhead: editorStore.getState().playhead,
            });
            const threshold = Math.max(0, Math.round((SNAP_THRESHOLD_PX / pxPerSecond) * TICKS_PER_SECOND));
            const target = snapTicksToTargets(trimTicks, targets, threshold);
            if (target !== trimTicks) {
              const snapX = ticksToPx(target, scale);
              setSnapIndicator({ x: snapX, label: `snap ${ticksToSeconds(Math.abs(target - trimTicks)).toFixed(2)}s` });
            } else {
              setSnapIndicator(null);
            }
          }
        }
        if (final) editorStore.trimClipStart(drag.trackId, drag.clipId, pxToTicks(pointerPx, scale));
        else editorStore.trimClipStartRaw(drag.trackId, drag.clipId, pxToTicks(pointerPx, scale));
      } else if (drag.mode === "trim-end") {
        // Mission 34 — show snap indicator during trim preview
        if (!final && snap) {
          const project = editorStore.getState().project;
          if (project) {
            const trimTicks = pxToTicks(pointerPx, scale);
            const targets = collectSnapTargets(project, {
              excludeClipIds: [drag.clipId],
              playhead: editorStore.getState().playhead,
            });
            const threshold = Math.max(0, Math.round((SNAP_THRESHOLD_PX / pxPerSecond) * TICKS_PER_SECOND));
            const target = snapTicksToTargets(trimTicks, targets, threshold);
            if (target !== trimTicks) {
              const snapX = ticksToPx(target, scale);
              setSnapIndicator({ x: snapX, label: `snap ${ticksToSeconds(Math.abs(target - trimTicks)).toFixed(2)}s` });
            } else {
              setSnapIndicator(null);
            }
          }
        }
        if (final) editorStore.trimClipEnd(drag.trackId, drag.clipId, pxToTicks(pointerPx, scale));
        else editorStore.trimClipEndRaw(drag.trackId, drag.clipId, pxToTicks(pointerPx, scale));
      } else if (drag.mode === "fade-in" || drag.mode === "fade-out") {
        // Mission 20 — fade handles: drag length in clip-relative ticks,
        // clamped to the clip span. Moves preview, release journals once.
        const st = editorStore.getState();
        const host = st.project ? [...st.project.tracks.overlay, st.project.tracks.main, ...st.project.tracks.audio].find((t) => t.id === drag.trackId) : undefined;
        const clip = host?.clips.find((c) => c.id === drag.clipId);
        if (clip) {
          const rel = Math.min(Math.max(0, Math.round(pxToTicks(pointerPx, scale) - (drag.mode === "fade-in" ? clip.start : 0))), Math.max(0, clip.duration));
          const patch = drag.mode === "fade-in"
            ? { fadeInTicks: rel }
            : { fadeOutTicks: Math.min(Math.max(0, Math.round(clip.start + clip.duration - pxToTicks(pointerPx, scale))), Math.max(0, clip.duration)) };
          if (final) {
            try {
              editorStore.updateClipPatch(drag.trackId, drag.clipId, patch);
            } catch (error) {
              onNotice(error instanceof Error ? error.message : "Edit rejected");
              return;
            }
          } else {
            editorStore.setFadeRaw(drag.trackId, drag.clipId, patch);
          }
          return;
        }
      }
    } catch (error) {
      if (final) onNotice(error instanceof Error ? error.message : "Edit rejected");
    }
  }

  function startDrag(
    event: React.PointerEvent,
    mode: DragState["mode"],
    clip: Clip,
    clipLeftPx: number,
  ) {
    event.stopPropagation();
    if (track.locked) {
      onNotice(`Track ${track.name} is locked`);
      return;
    }
    (event.target as HTMLElement).setPointerCapture?.(event.pointerId);
    dragRef.current = {
      mode,
      trackId: track.id,
      clipId: clip.id,
      grabOffsetPx: lanePx(event.clientX) - clipLeftPx,
      pointerId: event.pointerId,
    };
    // Grabbing an already-selected clip keeps a multi-selection intact for
    // formation drags; otherwise the grab becomes the single selection.
    if (!selectionSet.has(clip.id)) {
      editorStore.selectClip(clip.id);
    }
  }

  function clearDrag(clipId: string) {
    if (dragRef.current?.clipId === clipId) {
      dragRef.current = null;
      setSnapIndicator(null);
    }
  }

  // Stable handle for memoized cards (refreshed every lane render).
  const actionsRef = useRef<LaneActions>({
    seekFromPointer: () => {},
    startDrag: () => {},
    commitDrag: () => {},
    clearDrag: () => {},
  });
  actionsRef.current.seekFromPointer = seekFromPointer;
  actionsRef.current.startDrag = startDrag;
  actionsRef.current.commitDrag = commitDrag;
  actionsRef.current.clearDrag = clearDrag;

  function onBackgroundPointerDown(event: React.PointerEvent): void {
    marqueeAnchorRef.current = lanePx(event.clientX);
    setMarquee(null);
  }

  function onBackgroundPointerMove(event: React.PointerEvent): void {
    if (marqueeAnchorRef.current === null || dragRef.current) return;
    if (!(event.buttons > 0)) {
      // Released outside the lane: cancel a stale marquee.
      marqueeAnchorRef.current = null;
      setMarquee(null);
      return;
    }
    const current = lanePx(event.clientX);
    if (Math.abs(current - marqueeAnchorRef.current) < MARQUEE_THRESHOLD_PX) return;
    setMarquee({ anchorPx: marqueeAnchorRef.current, currentPx: current });
  }

  function onBackgroundPointerUp(event: React.PointerEvent): void {
    const anchor = marqueeAnchorRef.current;
    marqueeAnchorRef.current = null;
    if (anchor === null) return;
    if (marquee) {
      // Marquee/box select within this lane (no seek on release).
      const ids = selectClipIdsInRange(layoutTrack(track, scale), anchor, lanePx(event.clientX));
      editorStore.selectClips(ids);
      setMarquee(null);
    } else {
      seekFromPointer(event.clientX);
    }
  }

  return (
    <div className="flex">
      <TrackHeader track={track} onNotice={onNotice} />
      <LaneContextMenu>
      <div
        ref={laneRef}
        role="button"
        aria-label={`${track.name} lane`}
        tabIndex={0}
        className="relative flex-1 cursor-crosshair overflow-hidden"
        style={{
          height: 56,
          background: track.locked ? "var(--vicut-lane-locked)" : "var(--vicut-lane)",
        }}
        onPointerDown={onBackgroundPointerDown}
        onPointerMove={onBackgroundPointerMove}
        onPointerUp={onBackgroundPointerUp}
      >
        {/* Mission 33 — the lane background is a right-click target for the
            timeline actions that `LaneContextMenu` already implemented but was
            never mounted (UI-UX-AUDIT F2). It must sit under the clips so clip
            context menus keep priority. */}
        {marquee ? (
          <div
            aria-hidden
            style={{
              position: "absolute",
              left: Math.min(marquee.anchorPx, marquee.currentPx),
              width: Math.max(2, Math.abs(marquee.currentPx - marquee.anchorPx)),
              top: 4,
              bottom: 4,
              background: "color-mix(in oklch, var(--vicut-selection) 26%, transparent)",
              border: "1px solid var(--vicut-selection)",
              pointerEvents: "none",
            }}
          />
        ) : null}
        {visibleLayouts.map(({ clip, leftPx, widthPx }) => {
          const selected = selectionSet.has(clip.id);
          // Missing media: assetId with no playable bytes (identity only).
          const missing = Boolean(clip.assetId && !playableIds.has(clip.assetId));
          return (
            <ClipContextMenu key={clip.id} trackId={track.id} clipId={clip.id} onNotice={onNotice}>
              <ClipCard
                clip={clip}
                leftPx={leftPx}
                widthPx={widthPx}
                selected={selected}
                missing={missing}
                trackKind={track.kind}
                pxPerSecond={pxPerSecond}
                showWaveforms={showWaveforms}
                actionsRef={actionsRef}
                dragRef={dragRef}
              />
            </ClipContextMenu>
          );
        })}
        {range && layouts.length > visibleLayouts.length ? (
          <span
            aria-hidden
            className="absolute top-5 left-2 text-[10px] text-muted-foreground"
          >
            +{layouts.length - visibleLayouts.length} off-screen
          </span>
        ) : null}
        {/* Mission 23 — legacy inline card removed (see memoized ClipCard above). */}
        {visibleTransitions.map((t) => (
          <button
            key={t.id}
            type="button"
            title={`${t.type} ${ticksToSeconds(t.durationTicks).toFixed(2)}s — click to seek, shift-click to delete`}
            aria-label={`${t.type} transition — click to seek, shift-click to delete`}
            onClick={(event) => {
              event.stopPropagation();
              if (event.shiftKey) {
                try {
                  editorStore.removeTransition(t.id);
                  onNotice(`Transition removed`);
                } catch (error) {
                  onNotice(error instanceof Error ? error.message : "Delete failed");
                }
                return;
              }
              editorStore.setPlayhead(t.at);
            }}
            className="absolute h-3.5 w-3.5 rounded-sm border text-[8px] leading-[10px] text-white"
            style={{
              left: ticksToPx(t.at, scale) - 7,
              top: 0,
              background: "var(--vicut-transition)",
              borderColor: "color-mix(in oklch, var(--vicut-transition) 70%, black)",
            }}
          >
            ⋈
          </button>
        ))}
        {/* Mission 23 — transport-only playhead (60Hz ticks re-render this line alone). */}
        <LanePlayhead />
        {/* Mission 34 — snap indicator overlay showing when dragging near a snap target */}
        {snapIndicator && (
          <div
            aria-hidden
            className="pointer-events-none absolute top-0 bottom-0 w-px"
            style={{
              left: snapIndicator.x,
              background: "var(--vicut-snap)",
              boxShadow: "0 0 4px var(--vicut-snap)",
              zIndex: 10,
            }}
          >
            <div
              className="absolute -top-6 left-1/2 -translate-x-1/2 text-[9px] font-medium text-white bg-[var(--vicut-snap)] px-1 rounded"
            >
              {snapIndicator.label}
            </div>
          </div>
        )}
        <div style={{ position: "absolute", width: laneWidth, height: 0 }} />
      </div>
      </LaneContextMenu>
    </div>
  );
}

/** Mission 9 — marker blocks (click seeks, ✕ deletes). */
function MarkerLane({ onNotice }: { onNotice: (message: string) => void }) {
  // Mission 23 — doc + view only; the playhead line is the transport-only
  // <LanePlayhead/> so marker DOM never re-renders during playback.
  const { project } = useDocState();
  const { pxPerSecond } = useViewState();
  if (!project) return null;
  const markers = getMarkers(project);
  if (markers.length === 0) return null;
  const scale = { pxPerSecond };
  return (
    <div className="flex" style={{ width: TRACK_HEADER_W }}>
      <div className="border-r border-[var(--vicut-chrome-line)] bg-[var(--vicut-timeline-header)] px-1.5 py-1 text-[11px]">
        <strong>Markers</strong>
        <div className="text-[9px] text-muted-foreground">M adds · ; / ' jump</div>
      </div>
      <div className="relative h-7 flex-1 overflow-hidden bg-[var(--vicut-sunken)]">
        {markers.map((marker) => (
          <span
            key={marker.id}
            title={`${marker.name} — click to seek`}
            onClick={() => editorStore.setPlayhead(marker.time)}
            className="absolute top-1 bottom-1 inline-flex cursor-pointer items-center gap-1 overflow-hidden rounded-sm border-none px-1 text-[10px] whitespace-nowrap text-white"
            style={{
              left: ticksToPx(marker.time, scale),
              background: "var(--vicut-marker)",
            }}
          >
            ◆ {marker.name}
            <button
              type="button"
              aria-label={`Delete marker ${marker.name}`}
              onClick={(event) => {
                event.stopPropagation();
                try {
                  editorStore.removeMarker(marker.id);
                } catch (error) {
                  onNotice(error instanceof Error ? error.message : "Delete failed");
                }
              }}
              className="cursor-pointer border-none bg-transparent p-0 text-[10px] text-white"
            >
              ✕
            </button>
          </span>
        ))}
        <LanePlayhead />
      </div>
    </div>
  );
}

/** Phase 3 — subtitle blocks under the lanes (click seeks). */
function CaptionLane() {
  // Mission 23 — doc + view only (see MarkerLane); playhead is isolated.
  const { project } = useDocState();
  const { pxPerSecond } = useViewState();
  if (!project) return null;
  const captions = getCaptions(project);
  if (captions.length === 0) return null;
  const scale = { pxPerSecond };
  return (
    <div className="flex" style={{ width: TRACK_HEADER_W }}>
      <div className="border-r border-[var(--vicut-chrome-line)] bg-[var(--vicut-timeline-header)] px-1.5 py-1 text-[11px]">
        <strong>Captions</strong>
        <div className="text-[9px] text-muted-foreground">subtitles</div>
      </div>
      <div className="relative h-7 flex-1 overflow-hidden bg-[var(--vicut-sunken)]">
        {captions.map((cue) => (
          <button
            key={cue.id}
            type="button"
            title={`${cue.text} — click to seek`}
            onClick={() => editorStore.setPlayhead(cue.start)}
            className="absolute top-1 bottom-1 cursor-pointer overflow-hidden rounded-sm border-none px-1 text-left text-[10px] whitespace-nowrap text-black"
            style={{
              left: ticksToPx(cue.start, scale),
              width: Math.max(4, ticksToPx(cue.end - cue.start, scale)),
              background: "var(--vicut-caption)",
            }}
          >
            {cue.text.split("\n")[0]}
          </button>
        ))}
        <LanePlayhead />
      </div>
    </div>
  );
}

export function TimelinePanel({
  onNotice,
  showWaveforms = true,
}: {
  onNotice: (message: string) => void;
  /** Mission 24 — Preferences toggle; hidden strips keep layout stable. */
  showWaveforms?: boolean;
}) {
  const { project } = useDocState();
  /*
   * Mission 33 — the header timecode follows the playhead, but ONLY here: this is
   * the panel shell rendering one small text node. Lanes, clip cards, track
   * headers, markers and captions stay off the 60 Hz slice — their playhead line
   * is the isolated <LanePlayhead/> line.
   */
  const { playhead } = useTransportState();
  const { pxPerSecond, snap } = useViewState();

  // Mission 38 — hook drag preview errors and transition warnings to toast
  useEffect(() => {
    editorStore.setDragPreviewErrorCallback(onNotice);
    editorStore.setTransitionWarningCallback(onNotice);
    return () => {
      editorStore.setDragPreviewErrorCallback(null);
      editorStore.setTransitionWarningCallback(null);
    };
  }, [onNotice]);
  // Mission 23 — viewport for clip/ruler virtualization. Tracked from the
  // scroll container (rAF-throttled); null until measured (SSR/tests render
  // everything, matching legacy behavior).
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [viewport, setViewport] = useState<TimelineViewport | null>(null);
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    let queued = false;
    const update = () => {
      queued = false;
      const width = el.clientWidth - TRACK_HEADER_W;
      if (width <= 0) {
        setViewport(null);
        return;
      }
      setViewport((prev) => {
        const next = { left: el.scrollLeft, right: el.scrollLeft + width };
        if (prev && Math.abs(prev.left - next.left) < 1 && Math.abs(prev.right - next.right) < 1) {
          return prev;
        }
        return next;
      });
    };
    const onScroll = () => {
      if (queued) return;
      queued = true;
      try {
        requestAnimationFrame(update);
      } catch {
        update();
      }
    };
    update();
    el.addEventListener("scroll", onScroll, { passive: true });
    let ro: ResizeObserver | null = null;
    try {
      if (typeof ResizeObserver !== "undefined") {
        ro = new ResizeObserver(onScroll);
        ro.observe(el);
      }
    } catch {
      ro = null;
    }
    return () => {
      el.removeEventListener("scroll", onScroll);
      try {
        ro?.disconnect();
      } catch {
        // Ignore teardown failures.
      }
    };
  }, [project?.id]);
  if (!project) return null;

  const duration = getProjectDuration(project);
  const viewTicks = Math.max(duration, playhead + 600_000, 1_200_000);
  const scale = { pxPerSecond };
  const step = autoRulerStep(pxPerSecond);
  const marks = rulerMarks(viewTicks, step);
  const rulerWidth = Math.max(1, ticksToPx(viewTicks, scale));
  // Mission 23 — ruler virtualization: long timelines produce 1000+ marks;
  // only the visible window (+overscan) mounts nodes.
  const visibleMarks = viewport
    ? marks.filter((t) => {
        const x = ticksToPx(t, scale);
        return x >= viewport.left - 60 && x <= viewport.right + 60;
      })
    : marks;

  const tracks: Track[] = [...project.tracks.overlay, project.tracks.main, ...project.tracks.audio];

  return (
    <section aria-label="Timeline" className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 flex-wrap items-center gap-1.5 border-b border-[var(--vicut-chrome-line)] px-2 py-1">
        <code
          data-vicut-timecode=""
          className="font-[family-name:var(--vicut-timecode)] text-[11px] text-foreground tabular-nums"
          title="Playhead / duration"
        >
          {formatTimecode(playhead, project.fps)} / {formatTimecode(duration, project.fps)}
        </code>
        <span className="flex-1" />
        <button
          type="button"
          className="h-5 rounded border border-[var(--vicut-chrome-line-strong)] bg-[var(--vicut-panel-raised)] px-1.5 text-[10px] text-foreground/85 transition-colors hover:bg-[var(--vicut-sunken)]"
          title="Add overlay lane"
          onClick={() => {
            try {
              editorStore.addTrack({ kind: "overlay", name: `Overlay ${project.tracks.overlay.length + 1}` });
            } catch (error) {
              onNotice(error instanceof Error ? error.message : "Add track failed");
            }
          }}
        >
          + Overlay
        </button>
        <button
          type="button"
          className="h-5 rounded border border-[var(--vicut-chrome-line-strong)] bg-[var(--vicut-panel-raised)] px-1.5 text-[10px] text-foreground/85 transition-colors hover:bg-[var(--vicut-sunken)]"
          title="Add audio lane"
          onClick={() => {
            try {
              editorStore.addTrack({ kind: "audio", name: `Audio ${project.tracks.audio.length + 1}` });
            } catch (error) {
              onNotice(error instanceof Error ? error.message : "Add track failed");
            }
          }}
        >
          + Audio
        </button>
        <button
          type="button"
          className="h-5 rounded border border-[var(--vicut-chrome-line-strong)] bg-[var(--vicut-panel-raised)] px-1.5 text-[10px] text-foreground/85 transition-colors hover:bg-[var(--vicut-sunken)]"
          title="Zoom timeline out (-)"
          onClick={() => editorStore.setZoom(pxPerSecond / 1.25)}
        >
          −
        </button>
        <span className="text-[10px] text-muted-foreground tabular-nums" title="Timeline zoom">
          {Math.round(pxPerSecond)} px/s
        </span>
        <button
          type="button"
          className="h-5 rounded border border-[var(--vicut-chrome-line-strong)] bg-[var(--vicut-panel-raised)] px-1.5 text-[10px] text-foreground/85 transition-colors hover:bg-[var(--vicut-sunken)]"
          title="Zoom timeline in (+)"
          onClick={() => editorStore.setZoom(pxPerSecond * 1.25)}
        >
          +
        </button>
        <label className="flex items-center gap-1 text-[10px] text-foreground/85">
          <input
            type="checkbox"
            checked={snap}
            onChange={(event) => editorStore.setSnap(event.target.checked)}
          />
          Snap
        </label>
      </div>

      <div ref={scrollRef} className="vicut-scroll">
        <div style={{ minWidth: rulerWidth + TRACK_HEADER_W }}>
          <div className="flex">
            <div style={{ width: TRACK_HEADER_W }} />
            <div
              role="button"
              aria-label="Time ruler — click to seek"
              tabIndex={0}
              className="relative h-5 cursor-pointer border-b border-[var(--vicut-chrome-line)] bg-[var(--vicut-ruler)]"
              onClick={(event) => {
                const rect = event.currentTarget.getBoundingClientRect();
                editorStore.setPlayhead(pxToTicks(event.clientX - rect.left, scale));
              }}
            >
              {visibleMarks.map((t) => (
                <span
                  key={t}
                  className="absolute border-l border-[var(--vicut-chrome-line-strong)] pl-1 font-[family-name:var(--vicut-timecode)] text-[9px] text-muted-foreground"
                  style={{ left: ticksToPx(t, scale) }}
                >
                  {formatTimecode(t, project.fps)}
                </span>
              ))}
              <LanePlayhead />
            </div>
          </div>
          {tracks.map((track) => (
            <TrackLane
              key={track.id}
              track={track}
              viewTicks={viewTicks}
              transitions={(project.transitions ?? []).filter((t) => t.trackId === track.id)}
              viewport={viewport}
              showWaveforms={showWaveforms}
              onNotice={onNotice}
            />
          ))}
          <MarkerLane onNotice={onNotice} />
          <CaptionLane />
        </div>
      </div>
    </section>
  );
}
