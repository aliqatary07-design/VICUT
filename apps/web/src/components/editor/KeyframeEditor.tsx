import { useState } from "react";
import {
  ANIMATABLE_PROPS,
  EASINGS,
  editorStore,
  evaluateClipProp,
  getKeyframes,
  PROP_DEFAULTS,
  sampleCurve,
  secondsToTicks,
  ticksToSeconds,
  type AnimatableProp,
  type BezierHandles,
  type Clip,
  type Easing,
} from "#/lib/editor/index.ts";
import { useTransportState } from "./useEditor.ts";

/** Mission 16 — per-property keyframe editor with curve previews. */
export function KeyframeEditor({
  trackId,
  clip,
  onNotice,
}: {
  trackId: string;
  clip: Clip;
  onNotice: (message: string) => void;
}) {
  // Transport slice only for the playhead readout: the parent Inspector stays
  // on the doc slice so the form does not re-render on every playback tick.
  const { playhead } = useTransportState();
  const [, force] = useState(0);

  function fail(error: unknown) {
    onNotice(error instanceof Error ? error.message : "Keyframe update failed");
  }

  function refresh() {
    force((n) => n + 1);
  }

  return (
    <div className="grid gap-2 border-t border-[var(--vicut-chrome-line)] pt-2">
      <strong>Keyframes</strong>
      {ANIMATABLE_PROPS.map((prop: AnimatableProp) => {
        const keys = getKeyframes(clip, prop);
        const current = evaluateClipProp(clip, prop, playhead);
        return (
          <div key={prop} style={{ display: "grid", gap: 4 }}>
            <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
              <code style={{ width: 64 }}>{prop}</code>
              <span style={{ fontSize: 12, opacity: 0.7 }}>
                @{ticksToSeconds(playhead - clip.start).toFixed(2)}s = {current.toFixed(3)}
              </span>
              <span style={{ flex: 1 }} />
              <button
                type="button"
                title={`Key ${prop} at playhead with current value`}
                onClick={() => {
                  try {
                    editorStore.upsertKeyframe(trackId, clip.id, prop, playhead, current);
                    refresh();
                  } catch (error) {
                    fail(error);
                  }
                }}
              >
                ◆+
              </button>
            </div>
            <CurvePreview clip={clip} prop={prop} />
            {keys.length === 0 ? null : (
              <ul style={{ listStyle: "none", margin: 0, padding: 0, display: "grid", gap: 4 }}>
                {keys.map((key) => (
                  <li
                    key={key.id}
                    style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 12 }}
                  >
                    <span>◆</span>
                    <input
                      type="number"
                      aria-label={`${prop} key time (s, absolute)`}
                      title="Absolute time (s)"
                      step={0.05}
                      style={{ width: 64 }}
                      defaultValue={Number(ticksToSeconds(clip.start + key.time).toFixed(3))}
                      key={`${key.id}-${key.time}`}
                      onBlur={(event) => {
                        const v = Number(event.target.value);
                        if (!Number.isFinite(v)) return;
                        try {
                          editorStore.moveKeyframe(trackId, clip.id, prop, key.id, secondsToTicks(v));
                          refresh();
                        } catch (error) {
                          fail(error);
                        }
                      }}
                    />
                    <input
                      type="number"
                      aria-label={`${prop} key value`}
                      step={prop === "opacity" ? 0.05 : 0.1}
                      style={{ width: 64 }}
                      defaultValue={key.value}
                      key={`${key.id}-${key.value}`}
                      onBlur={(event) => {
                        const v = Number(event.target.value);
                        if (!Number.isFinite(v)) return;
                        try {
                          editorStore.upsertKeyframe(
                            trackId,
                            clip.id,
                            prop,
                            clip.start + key.time,
                            v,
                            key.easing,
                            key.handles,
                          );
                          refresh();
                        } catch (error) {
                          fail(error);
                        }
                      }}
                    />
                    <select
                      aria-label="Easing"
                      value={key.easing}
                      onChange={(event) => {
                        const easing = event.target.value as Easing;
                        try {
                          editorStore.setKeyframeEasing(
                            trackId,
                            clip.id,
                            prop,
                            key.id,
                            easing,
                            easing === "bezier"
                              ? (key.handles ?? { x1: 0.25, y1: 0.1, x2: 0.25, y2: 1 })
                              : undefined,
                          );
                          refresh();
                        } catch (error) {
                          fail(error);
                        }
                      }}
                    >
                      {EASINGS.map((e) => (
                        <option key={e} value={e}>
                          {e}
                        </option>
                      ))}
                    </select>
                    {key.easing === "bezier" ? (
                      <BezierFields
                        trackId={trackId}
                        clip={clip}
                        prop={prop}
                        keyId={key.id}
                        handles={key.handles ?? { x1: 0.25, y1: 0.1, x2: 0.25, y2: 1 }}
                        onNotice={onNotice}
                        onDone={refresh}
                      />
                    ) : null}
                    <button
                      type="button"
                      aria-label="Delete keyframe"
                      onClick={() => {
                        try {
                          editorStore.removeKeyframe(trackId, clip.id, prop, key.id);
                          refresh();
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
          </div>
        );
      })}
      <p style={{ opacity: 0.6, fontSize: 11, margin: 0 }}>
        Defaults when empty: opacity 1 · scale 1 · x/y 0 · rotation 0 · anchor 0.5.
        Times are absolute seconds; stored relative to the clip (default {PROP_DEFAULTS.scale}x).
      </p>
    </div>
  );
}

/** Mission 16 — numeric bezier-handle editing (the curve-editing surface). */
function BezierFields({
  trackId,
  clip,
  prop,
  keyId,
  handles,
  onNotice,
  onDone,
}: {
  trackId: string;
  clip: Clip;
  prop: AnimatableProp;
  keyId: string;
  handles: BezierHandles;
  onNotice: (message: string) => void;
  onDone: () => void;
}) {
  function setHandle(name: keyof BezierHandles, raw: string) {
    const v = Number(raw);
    if (!Number.isFinite(v)) return;
    try {
      editorStore.setKeyframeHandles(trackId, clip.id, prop, keyId, { ...handles, [name]: v });
      onDone();
    } catch (error) {
      onNotice(error instanceof Error ? error.message : "Handle update failed");
    }
  }
  return (
    <span style={{ display: "inline-flex", gap: 2, alignItems: "center" }} title="Cubic-bezier handles (x in 0..1)">
      {(["x1", "y1", "x2", "y2"] as const).map((name) => (
        <input
          key={name}
          type="number"
          aria-label={`Bezier ${name}`}
          title={`Bezier ${name}`}
          step={0.05}
          style={{ width: 52 }}
          defaultValue={handles[name]}
          onBlur={(event) => setHandle(name, event.target.value)}
        />
      ))}
    </span>
  );
}

/** Mission 16 — sampled value-curve sparkline (read-only curve view). */
function CurvePreview({ clip, prop }: { clip: Clip; prop: AnimatableProp }) {
  const keys = getKeyframes(clip, prop);
  if (keys.length === 0 || clip.duration <= 0) return null;
  const W = 150;
  const H = 26;
  const values = sampleCurve(keys, PROP_DEFAULTS[prop], clip.duration, 40);
  const lo = Math.min(...values);
  const hi = Math.max(...values);
  const span = hi - lo > 1e-9 ? hi - lo : 1;
  const pts = values
    .map((v, i) => `${((i / (values.length - 1)) * W).toFixed(1)},${(H - 3 - ((v - lo) / span) * (H - 6)).toFixed(1)}`)
    .join(" ");
  return (
    <svg
      width={W}
      height={H}
      viewBox={`0 0 ${W} ${H}`}
      role="img"
      aria-label={`${prop} animation curve`}
      style={{ background: "var(--vicut-sunken)", borderRadius: 3 }}
    >
      <polyline points={pts} fill="none" stroke="var(--vicut-selection)" strokeWidth={1.5} />
      {keys.map((k) => (
        <circle
          key={k.id}
          cx={(k.time / clip.duration) * W}
          cy={H - 3 - (((k.value - lo) / span) * (H - 6) || 0)}
          r={2.5}
          fill="var(--vicut-selection)"
        />
      ))}
    </svg>
  );
}
