import { useState } from "react";
import {
  TRANSITION_TYPES,
  TRANSITION_DIRECTIONS,
  editorStore,
  findDanglingTransitions,
  secondsToTicks,
  ticksToSeconds,
  type TransitionDirection,
  type TransitionType,
} from "#/lib/editor/index.ts";
import { useDocState, useTransportState } from "./useEditor.ts";

export function TransitionsPanel({ onNotice }: { onNotice: (message: string) => void }) {
  const state = useDocState();
  const { playhead } = useTransportState();
  const project = state.project;
  if (!project) return null;

  const [type, setType] = useState<TransitionType>("cross-dissolve");
  const [durationSec, setDurationSec] = useState("0.5");
  const [atSec, setAtSec] = useState<string | null>(null);
  const [atFocused, setAtFocused] = useState(false);
  const [atDirty, setAtDirty] = useState(false);
  const [direction, setDirection] = useState<TransitionDirection>("left");
  const [trackId, setTrackId] = useState<string>("");

  const transitions = [...(project.transitions ?? [])].sort((a, b) => a.at - b.at);
  const videoTracks = [project.tracks.main, ...project.tracks.overlay];
  // MISSION 39 — persistent dangling badges (the store toast is transient;
  // the list must show which entries render as hard cuts).
  const danglingIds = new Set(findDanglingTransitions(project).map((t) => t.id));

  function fail(error: unknown) {
    onNotice(error instanceof Error ? error.message : "Transition update failed");
  }

  const activeTrackId = videoTracks.some((t) => t.id === trackId) ? trackId : (videoTracks[0]?.id ?? "");

  return (
    <section aria-label="Transitions panel" className="p-2">
      <div style={{ display: "flex", gap: 6, alignItems: "center", marginBottom: 8 }}>
        <strong>Transitions ⋈</strong>
      </div>

      <p style={{ opacity: 0.6, fontSize: 11, marginBottom: 8 }}>
        Centered on the cut (each side gives half). Needs adjacent clips with fitting
        handles; trims/ripples carry the cut, moves leave transitions behind (like
        markers).
      </p>

      {transitions.length === 0 ? (
        <p style={{ opacity: 0.6, fontSize: 12, margin: 0 }}>No transitions — hard cuts everywhere.</p>
      ) : (
        <ul style={{ listStyle: "none", margin: 0, padding: 0, display: "grid", gap: 4 }}>
          {transitions.map((t) => (
            <li
              key={t.id}
              style={{
                display: "flex",
                gap: 6,
                alignItems: "center",
                fontSize: 12,
                flexWrap: "wrap",
                padding: 6,
                border: danglingIds.has(t.id)
                  ? "1px dashed var(--vicut-warning, #b45309)"
                  : "1px solid var(--vicut-chrome-line)",
                borderRadius: 4,
              }}
            >
              <code>
                {t.type}
                {t.direction ? ` ${t.direction}` : ""} @ {ticksToSeconds(t.at).toFixed(2)}s ±{" "}
                {ticksToSeconds(t.durationTicks).toFixed(2)}s
              </code>
              {danglingIds.has(t.id) ? (
                <span
                  title="No matching cut — renders as a hard cut. Move a clip edge back to this time or remove the transition."
                  style={{ fontSize: 11, fontWeight: 700 }}
                >
                  ⚠ dangling — hard cut
                </span>
              ) : null}
              <span style={{ flex: 1 }} />
              <button
                type="button"
                title="Seek to transition center"
                onClick={() => editorStore.setPlayhead(t.at)}
              >
                Seek
              </button>
              <button
                type="button"
                title="Remove transition"
                onClick={() => {
                  try {
                    editorStore.removeTransition(t.id);
                    onNotice("Transition removed");
                  } catch (error) {
                    fail(error);
                  }
                }}
              >
                ✕
              </button>
            </li>
          ))}
        </ul>
      )}

      <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center", marginTop: 12, paddingTop: 8, borderTop: "1px solid var(--vicut-chrome-line)" }}>
        <select
          aria-label="Transition track"
          value={activeTrackId}
          onChange={(e) => setTrackId(e.target.value)}
          style={{ minWidth: 140 }}
        >
          {videoTracks.map((t) => (
            <option key={t.id} value={t.id}>
              {t.name}
            </option>
          ))}
        </select>

        <select
          aria-label="Transition type"
          value={type}
          onChange={(e) => setType(e.target.value as TransitionType)}
        >
          {TRANSITION_TYPES.map((tt) => (
            <option key={tt} value={tt}>
              {tt}
            </option>
          ))}
        </select>

        {(type === "wipe" || type === "slide") ? (
          <select
            aria-label="Transition direction"
            value={direction}
            onChange={(e) => setDirection(e.target.value as TransitionDirection)}
          >
            {TRANSITION_DIRECTIONS.map((d) => (
              <option key={d} value={d}>
                {d}
              </option>
            ))}
          </select>
        ) : null}

        <input
          type="number"
          aria-label="Transition at seconds"
          title="Cut time in seconds (must equal a clip boundary)"
          // MISSION 39 — freeze the playhead default while focused so typing
          // doesn't race the 60Hz transport during playback.
          value={atSec ?? (atFocused ? "" : Number(ticksToSeconds(Math.round(playhead)).toFixed(3)))}
          step={0.1}
          min={0}
          style={{ width: 80 }}
          onChange={(e) => {
            setAtSec(e.target.value);
            setAtDirty(true);
          }}
          onFocus={() => {
            setAtFocused(true);
            // Snapshot the playhead once so typing never races the 60Hz
            // transport; a pristine blur restores live-follow (below).
            if (atSec === null) setAtSec(String(Number(ticksToSeconds(Math.round(playhead)).toFixed(3))));
          }}
          onBlur={() => {
            setAtFocused(false);
            // Pristine focus (no keystrokes) → resume live playhead follow so
            // a later Add can't reuse a stale snapshot. Typed values persist
            // through the Add-button click (blur precedes onClick).
            if (!atDirty) setAtSec(null);
          }}
        />

        <input
          type="number"
          aria-label="Transition duration seconds"
          title="Total window in seconds"
          value={durationSec}
          step={0.1}
          min={0.05}
          style={{ width: 70 }}
          onChange={(e) => setDurationSec(e.target.value)}
        />

        <button
          type="button"
          title="Add transition at the cut"
          onClick={() => {
            const at = atSec === null ? Math.round(playhead) : secondsToTicks(Number(atSec));
            const dur = secondsToTicks(Number(durationSec));
            if (!Number.isFinite(at) || !Number.isFinite(dur)) {
              onNotice("Bad transition time/duration");
              return;
            }
            try {
              editorStore.addTransition({
                trackId: activeTrackId,
                at,
                durationTicks: Math.max(1, dur),
                type,
                ...(type === "wipe" || type === "slide" ? { direction } : {}),
              });
              onNotice(`Transition ${type} added`);
              setAtSec(null);
              setAtDirty(false);
            } catch (error) {
              fail(error);
            }
          }}
        >
          + Add
        </button>
      </div>

      <div style={{ marginTop: 12, paddingTop: 8, borderTop: "1px solid var(--vicut-chrome-line)" }}>
        <strong style={{ fontSize: 12 }}>Placement Validation</strong>
        <div style={{ marginTop: 4, fontSize: 11, opacity: 0.7 }}>
          <p>• Cross-dissolve / Wipe / Slide / Zoom / Blur: need clips on both sides of the cut</p>
          <p>• Fade: works at clip start (Fade In) or end (Fade Out) with single clip</p>
          <p>• Duration must fit within available handles (half on each side for cross)</p>
          <p>• Shift-click a ⋈ badge on the timeline to delete</p>
        </div>
      </div>
    </section>
  );
}