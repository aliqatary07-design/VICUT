import { useState } from "react";
import {
  areKindsCompatible,
  BLEND_MODES,
  DEFAULT_TEXT_STYLE,
  editorStore,
  getAllTracks,
  getKeyframes,
  lowerThirdPreset,
  normalizationGainDb,
  readAssetBytes,
  secondsToTicks,
  TEXT_FONTS,
  ticksToSeconds,
  TRANSITION_DIRECTIONS,
  TRANSITION_TYPES,
  type AnimatableProp,
  type AudioFx,
  type BlendMode,
  type Clip,
  type ClipTransform,
  type TextAlign,
  type TextStyle,
  type TransitionType,
} from "#/lib/editor/index.ts";
import { EffectEditor } from "./EffectEditor.tsx";
import { KeyframeEditor } from "./KeyframeEditor.tsx";
import { useDocState, useTransportState } from "./useEditor.ts";

function NumberField({
  label,
  value,
  step = 0.1,
  min,
  max,
  onCommit,
}: {
  label: string;
  value: number;
  step?: number;
  min?: number;
  max?: number;
  onCommit: (value: number) => void;
}) {
  const [text, setText] = useState<string | null>(null);
  return (
    <label style={{ display: "flex", gap: 6, alignItems: "center" }}>
      {label}
      <input
        type="number"
        step={step}
        min={min}
        max={max}
        value={text ?? value}
        style={{ width: 90 }}
        onChange={(event) => setText(event.target.value)}
        onBlur={() => {
          if (text === null) return;
          const parsed = Number(text);
          setText(null);
          if (Number.isFinite(parsed)) onCommit(parsed);
        }}
      />
    </label>
  );
}

/**
 * Which surface the inspector renders.
 * - `all` (default): clip properties when something is selected, canvas/project
 *   properties otherwise, plus the transition list.
 * - `canvas`: project-level properties (canvas background, text layer creation)
 *   regardless of selection. Previously these were only reachable through the
 *   "no selection" branch, which made them effectively hidden.
 * - `transitions`: the transition list on its own (Mission 33 dock tab).
 */
export type InspectorSection = "all" | "canvas" | "transitions";

/** Phase 1 inspector: edit the selected clip's timing + mix properties. */
export function InspectorPanel({
  onNotice,
  section = "all",
}: {
  onNotice: (message: string) => void;
  section?: InspectorSection;
}) {
  // Doc slice only: this form must not re-render on transport ticks.
  // KeyframeEditor below subscribes to the playhead itself.
  const state = useDocState();
  const project = state.project;
  if (!project) return null;

  if (section === "canvas") {
    return (
      <section aria-label="Project properties" className="p-2">
        <CanvasSettings onNotice={onNotice} showTransitions={false} />
      </section>
    );
  }

  if (section === "transitions") {
    return (
      <section aria-label="Transitions" className="p-2">
        <TransitionSection onNotice={onNotice} />
      </section>
    );
  }

  const selected: { trackId: string; clip: Clip; kind: string } | null = (() => {
    // Primary selection = most recently selected clip.
    const ids = state.selectedClipIds;
    const primary = ids.length > 0 ? ids[ids.length - 1] : null;
    if (!primary) return null;
    for (const track of [project.tracks.main, ...project.tracks.overlay, ...project.tracks.audio]) {
      const clip = track.clips.find((c) => c.id === primary);
      if (clip) return { trackId: track.id, clip, kind: track.kind };
    }
    return null;
  })();

  function fail(error: unknown) {
    onNotice(error instanceof Error ? error.message : "Update failed");
  }

  return (
    <section aria-label="Inspector" className="p-2">
      <SectionTitleRow title="Clip properties" />
      {state.selectedClipIds.length > 1 ? (
        <p className="mt-0 mb-2 text-[11px] text-muted-foreground">
          {state.selectedClipIds.length} clips selected — editing the most recent; drags move the whole
          formation.
        </p>
      ) : null}
      {!selected ? (
        <CanvasSettings onNotice={onNotice} />
      ) : (
        <div style={{ display: "grid", gap: 8 }}>
          <label style={{ display: "flex", gap: 6, alignItems: "center" }}>
            Name
            <input
              type="text"
              defaultValue={selected.clip.name}
              key={selected.clip.id}
              onBlur={(event) => {
                try {
                  editorStore.updateClipPatch(selected.trackId, selected.clip.id, {
                    name: event.target.value.trim() || selected.clip.name,
                  });
                } catch (error) {
                  fail(error);
                }
              }}
            />
          </label>
          <NumberField
            label="Start (s)"
            value={Number(ticksToSeconds(selected.clip.start).toFixed(3))}
            onCommit={(v) => {
              try {
                editorStore.moveClip(selected.trackId, selected.clip.id, secondsToTicks(v));
                onNotice(`Start → ${v}s`);
              } catch (error) {
                fail(error);
              }
            }}
          />
          <NumberField
            label="Duration (s)"
            value={Number(ticksToSeconds(selected.clip.duration).toFixed(3))}
            onCommit={(v) => {
              try {
                editorStore.updateClipPatch(selected.trackId, selected.clip.id, {
                  duration: secondsToTicks(v),
                });
                onNotice(`Duration → ${v}s`);
              } catch (error) {
                fail(error);
              }
            }}
          />
          <NumberField
            label="Volume"
            value={selected.clip.volume}
            step={0.1}
            min={0}
            max={2}
            onCommit={(v) => {
              try {
                editorStore.updateClipPatch(selected.trackId, selected.clip.id, { volume: v });
              } catch (error) {
                fail(error);
              }
            }}
          />
          <NumberField
            label="Speed"
            value={selected.clip.speed}
            step={0.25}
            min={0.1}
            onCommit={(v) => {
              try {
                editorStore.updateClipPatch(selected.trackId, selected.clip.id, { speed: v });
              } catch (error) {
                fail(error);
              }
            }}
          />
          <NumberField
            label="Fade in (s)"
            value={Number(ticksToSeconds(selected.clip.fadeInTicks ?? 0).toFixed(3))}
            step={0.1}
            min={0}
            onCommit={(v) => {
              try {
                editorStore.updateClipPatch(selected.trackId, selected.clip.id, {
                  fadeInTicks: secondsToTicks(Math.max(0, v)),
                });
                onNotice(`Fade in → ${v}s`);
              } catch (error) {
                fail(error);
              }
            }}
          />
          <NumberField
            label="Fade out (s)"
            value={Number(ticksToSeconds(selected.clip.fadeOutTicks ?? 0).toFixed(3))}
            step={0.1}
            min={0}
            onCommit={(v) => {
              try {
                editorStore.updateClipPatch(selected.trackId, selected.clip.id, {
                  fadeOutTicks: secondsToTicks(Math.max(0, v)),
                });
                onNotice(`Fade out → ${v}s`);
              } catch (error) {
                fail(error);
              }
            }}
          />
          <label style={{ display: "flex", gap: 6, alignItems: "center" }}>
            Track
            <select
              value={selected.trackId}
              onChange={(event) => {
                const toTrackId = event.target.value;
                if (toTrackId === selected.trackId) return;
                try {
                  editorStore.moveClipToTrack(selected.trackId, selected.clip.id, toTrackId);
                  onNotice("Moved to track");
                } catch (error) {
                  fail(error);
                }
              }}
            >
              {getAllTracks(project.tracks).map((track) => {
                const compatible =
                  track.id === selected.trackId ||
                  areKindsCompatible(
                    getAllTracks(project.tracks).find((t) => t.id === selected.trackId)?.kind ??
                      "main",
                    track.kind,
                  );
                return (
                  <option key={track.id} value={track.id} disabled={!compatible}>
                    {track.name} ({track.kind}){compatible ? "" : " — incompatible"}
                  </option>
                );
              })}
            </select>
          </label>
          <div style={{ display: "flex", gap: 8 }}>
            <button
              type="button"
              onClick={() => {
                try {
                  editorStore.splitClipAt(selected.trackId, selected.clip.id);
                  onNotice("Split at playhead");
                } catch (error) {
                  fail(error);
                }
              }}
            >
              ✂ Split at playhead
            </button>
            <button
              type="button"
              onClick={() => {
                try {
                  editorStore.removeClip(selected.trackId, selected.clip.id);
                  onNotice("Clip removed");
                } catch (error) {
                  fail(error);
                }
              }}
            >
              🗑 Delete
            </button>
            <button
              type="button"
              title="Delete and close the gap (shifts downstream earlier)"
              onClick={() => {
                try {
                  editorStore.rippleDelete(selected.trackId, selected.clip.id);
                  onNotice("Ripple deleted");
                } catch (error) {
                  fail(error);
                }
              }}
            >
              🌊 Ripple delete
            </button>
          </div>
          <details className="border-t border-[var(--vicut-chrome-line)] pt-2">
            <summary style={{ cursor: "pointer", fontSize: 12 }}>
              Advanced edits (roll · slip · slide · ripple trim)
            </summary>
            <div style={{ display: "grid", gap: 8, marginTop: 8 }}>
              <NumberField
                label="Roll boundary (s)"
                value={Number(ticksToSeconds(selected.clip.start + selected.clip.duration).toFixed(3))}
                onCommit={(v) => {
                  try {
                    editorStore.rollEdit(selected.trackId, selected.clip.id, secondsToTicks(v));
                    onNotice(`Rolled to ${v}s`);
                  } catch (error) {
                    fail(error);
                  }
                }}
              />
              <NumberField
                label="Slip source (s)"
                value={Number(ticksToSeconds(selected.clip.sourceIn).toFixed(3))}
                onCommit={(v) => {
                  try {
                    const delta = secondsToTicks(v) - selected.clip.sourceIn;
                    editorStore.slipClip(selected.trackId, selected.clip.id, delta);
                    onNotice(`Slipped to src+${v}s`);
                  } catch (error) {
                    fail(error);
                  }
                }}
              />
              <NumberField
                label="Slide (s)"
                value={0}
                onCommit={(v) => {
                  try {
                    editorStore.slideClip(selected.trackId, selected.clip.id, secondsToTicks(v));
                    onNotice(`Slid ${v}s`);
                  } catch (error) {
                    fail(error);
                  }
                }}
              />
              <NumberField
                label="Ripple end (s)"
                value={Number(ticksToSeconds(selected.clip.start + selected.clip.duration).toFixed(3))}
                onCommit={(v) => {
                  try {
                    editorStore.rippleTrimEnd(selected.trackId, selected.clip.id, secondsToTicks(v));
                    onNotice(`Ripple end → ${v}s`);
                  } catch (error) {
                    fail(error);
                  }
                }}
              />
              <NumberField
                label="Ripple cut head (s)"
                value={Number(ticksToSeconds(selected.clip.start).toFixed(3))}
                onCommit={(v) => {
                  try {
                    editorStore.rippleTrimStart(selected.trackId, selected.clip.id, secondsToTicks(v));
                    onNotice(`Ripple head cut → ${v}s`);
                  } catch (error) {
                    fail(error);
                  }
                }}
              />
              <p style={{ opacity: 0.6, fontSize: 11, margin: 0 }}>
                Roll needs a following clip; slide needs adjacent neighbors. Source
                shifts scale by clip speed; locked lanes reject.
              </p>
            </div>
          </details>
          <TextSection
            trackId={selected.trackId}
            clip={selected.clip}
            kind={selected.kind}
            onNotice={onNotice}
          />
          <KeyframeEditor
            trackId={selected.trackId}
            clip={selected.clip}
            onNotice={onNotice}
          />
          <TransformSection
            trackId={selected.trackId}
            clip={selected.clip}
            onNotice={onNotice}
          />
          <TimeSection
            trackId={selected.trackId}
            clip={selected.clip}
            onNotice={onNotice}
          />
          <EffectEditor trackId={selected.trackId} clip={selected.clip} onNotice={onNotice} />
          {selected.kind === "audio" ? (
            <AudioSection trackId={selected.trackId} clip={selected.clip} onNotice={onNotice} />
          ) : null}
        </div>
      )}
    </section>
  );
}

/** Small heading used by the dock-mounted inspector sections. */
function SectionTitleRow({ title }: { title: string }) {
  return (
    <h2 className="mt-0 mb-2 text-[11px] font-semibold tracking-wide text-muted-foreground uppercase">
      {title}
    </h2>
  );
}

/** Mission 21 — text layer payload (font/size/weight/align/color/stroke/shadow/bg/pos). */
function TextSection({
  trackId,
  clip,
  kind,
  onNotice,
}: {
  trackId: string;
  clip: Clip;
  kind: string;
  onNotice: (message: string) => void;
}) {
  const { playhead } = useTransportState();
  const text = clip.text;
  function fail(error: unknown) {
    onNotice(error instanceof Error ? error.message : "Text update failed");
  }
  function set(patch: Partial<TextStyle>) {
    try {
      const base: TextStyle = text ?? { ...DEFAULT_TEXT_STYLE, text: clip.name };
      editorStore.setClipText(trackId, clip.id, { ...base, ...patch });
    } catch (error) {
      fail(error);
    }
  }
  if (kind === "audio") return null;
  if (!text) {
    return (
      <div className="grid gap-2 border-t border-[var(--vicut-chrome-line)] pt-2">
        <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
          <strong>Text</strong>
          <span style={{ flex: 1 }} />
          <button
            type="button"
            title="Turn this clip into a styled text layer"
            onClick={() => {
              try {
                editorStore.setClipText(trackId, clip.id, { ...DEFAULT_TEXT_STYLE, text: clip.name });
                onNotice("Text layer enabled");
              } catch (error) {
                fail(error);
              }
            }}
          >
            + Make text
          </button>
          <button
            type="button"
            title="Lower-third preset (left-anchored, broadcast-safe)"
            onClick={() => {
              try {
                editorStore.setClipText(trackId, clip.id, lowerThirdPreset(clip.name));
                onNotice("Lower third applied");
              } catch (error) {
                fail(error);
              }
            }}
          >
            Lower third
          </button>
        </div>
        <p style={{ opacity: 0.6, fontSize: 11, margin: 0 }}>
          Plain card today — make it text to style font/size/weight/align/color/stroke/shadow/background. Motion keyframes animate text like any layer.
        </p>
      </div>
    );
  }
  return (
    <div className="grid gap-2 border-t border-[var(--vicut-chrome-line)] pt-2">
      <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
        <strong>Text ✎</strong>
        <span style={{ flex: 1 }} />
        <button
          type="button"
          title="Lower-third preset"
          onClick={() => {
            try {
              editorStore.setClipText(trackId, clip.id, lowerThirdPreset(text.text));
              onNotice("Lower third applied");
            } catch (error) {
              fail(error);
            }
          }}
        >
          Lower third
        </button>
        <button
          type="button"
          title="Remove the text payload (back to a plain card)"
          onClick={() => {
            try {
              editorStore.setClipText(trackId, clip.id, undefined);
              onNotice("Text cleared");
            } catch (error) {
              fail(error);
            }
          }}
        >
          Clear
        </button>
      </div>
      <label style={{ display: "grid", gap: 4, fontSize: 13 }}>
        Content
        <textarea
          aria-label="Text content"
          defaultValue={text.text}
          key={clip.id}
          rows={2}
          style={{ width: "100%" }}
          onBlur={(e) => {
            if (e.target.value === text.text) return;
            set({ text: e.target.value });
          }}
        />
      </label>
      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
        <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
          Font
          <select aria-label="Text font" value={text.fontFamily} onChange={(e) => set({ fontFamily: e.target.value })}>
            {TEXT_FONTS.map((f) => (
              <option key={f} value={f}>{f}</option>
            ))}
            {!TEXT_FONTS.includes(text.fontFamily) ? (
              <option value={text.fontFamily}>{text.fontFamily} (custom)</option>
            ) : null}
          </select>
        </label>
        <NumberField label="Size" value={text.fontSizePx} step={1} min={8} max={500} onCommit={(v) => set({ fontSizePx: Math.min(500, Math.max(8, Math.round(v))) })} />
        <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
          Weight
          <select aria-label="Text weight" value={text.fontWeight} onChange={(e) => set({ fontWeight: Number(e.target.value) })}>
            {[100, 300, 400, 500, 600, 700, 800, 900].map((w) => (
              <option key={w} value={w}>{w}</option>
            ))}
          </select>
        </label>
        <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
          Align
          <select aria-label="Text align" value={text.align} onChange={(e) => set({ align: e.target.value as TextAlign })}>
            <option value="left">left</option>
            <option value="center">center</option>
            <option value="right">right</option>
          </select>
        </label>
        <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
          Color
          <input type="color" aria-label="Text color" value={text.color} onChange={(e) => set({ color: e.target.value })} />
        </label>
      </div>
      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center", fontSize: 13 }}>
        <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
          <input
            type="checkbox"
            checked={(text.stroke?.widthPx ?? 0) > 0}
            onChange={(e) => set(e.target.checked ? { stroke: { color: text.stroke?.color ?? "#000000", widthPx: 2 } } : { stroke: undefined as unknown as TextStyle["stroke"] })}
          />
          Stroke
        </label>
        {text.stroke && text.stroke.widthPx > 0 ? (
          <>
            <input type="color" aria-label="Stroke color" value={text.stroke.color} onChange={(e) => set({ stroke: { ...text.stroke!, color: e.target.value } })} />
            <NumberField label="w" value={text.stroke.widthPx} step={0.5} min={0} max={32} onCommit={(v) => set({ stroke: { ...text.stroke!, widthPx: v } })} />
          </>
        ) : null}
        <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
          <input
            type="checkbox"
            checked={text.shadow !== undefined}
            onChange={(e) => set(e.target.checked ? { shadow: { color: "#000000", blurPx: 8, offsetX: 0, offsetY: 2 } } : { shadow: undefined as unknown as TextStyle["shadow"] })}
          />
          Shadow
        </label>
        {text.shadow ? (
          <>
            <input type="color" aria-label="Shadow color" value={text.shadow.color} onChange={(e) => set({ shadow: { ...text.shadow!, color: e.target.value } })} />
            <NumberField label="blur" value={text.shadow.blurPx} step={1} min={0} max={64} onCommit={(v) => set({ shadow: { ...text.shadow!, blurPx: v } })} />
          </>
        ) : null}
        <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
          <input
            type="checkbox"
            checked={text.background !== undefined}
            onChange={(e) => set(e.target.checked ? { background: { color: "#111111", paddingPx: 12, radiusPx: 6 } } : { background: undefined as unknown as TextStyle["background"] })}
          />
          Background
        </label>
        {text.background ? (
          <>
            <input type="color" aria-label="Text background color" value={text.background.color} onChange={(e) => set({ background: { ...text.background!, color: e.target.value } })} />
            <NumberField label="pad" value={text.background.paddingPx ?? 12} step={1} min={0} max={128} onCommit={(v) => set({ background: { ...text.background!, paddingPx: v } })} />
          </>
        ) : null}
      </div>
      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
        <NumberField label="Pos X" value={Number(text.position.x.toFixed(3))} step={0.05} min={0} max={1} onCommit={(v) => set({ position: { ...text.position, x: Math.min(1, Math.max(0, v)) } })} />
        <NumberField label="Pos Y" value={Number(text.position.y.toFixed(3))} step={0.05} min={0} max={1} onCommit={(v) => set({ position: { ...text.position, y: Math.min(1, Math.max(0, v)) } })} />
        <NumberField label="MaxW" value={Number(((text.maxWidthFrac ?? 0.9).toFixed(2)))} step={0.05} min={0.05} max={1} onCommit={(v) => set({ maxWidthFrac: Math.min(1, Math.max(0.05, v)) })} />
      </div>
      <p style={{ opacity: 0.6, fontSize: 11, margin: 0 }}>
        Position is canvas fractions (0..1); motion X/Y + keyframes animate on top — playhead {((playhead - clip.start) / 120000).toFixed(2)}s into the clip.
      </p>
    </div>
  );
}

/** Mission 16 — static transform controls (no keyframes required). */
function TransformSection({
  trackId,
  clip,
  onNotice,
}: {
  trackId: string;
  clip: Clip;
  onNotice: (message: string) => void;
}) {
  const t = clip.transform ?? {};
  function set(patch: Partial<ClipTransform>) {
    try {
      editorStore.setTransformPatch(trackId, clip.id, patch);
    } catch (error) {
      onNotice(error instanceof Error ? error.message : "Transform update failed");
    }
  }
  function field(
    label: string,
    prop: AnimatableProp,
    key: keyof ClipTransform,
    fallback: number,
    step: number,
    min?: number,
    max?: number,
  ) {
    const keyed = getKeyframes(clip, prop).length > 0;
    return (
      <NumberField
        label={`${label}${keyed ? " ◆" : ""}`}
        value={typeof t[key] === "number" ? (t[key] as number) : fallback}
        step={step}
        min={min}
        max={max}
        onCommit={(v) => set({ [key]: v } as Partial<ClipTransform>)}
      />
    );
  }
  return (
    <div className="grid gap-2 border-t border-[var(--vicut-chrome-line)] pt-2">
      <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
        <strong>Transform</strong>
        <span style={{ flex: 1 }} />
        <button
          type="button"
          title="Clear the static transform (keyframes are kept)"
          onClick={() => {
            try {
              editorStore.resetTransform(trackId, clip.id);
              onNotice("Transform reset");
            } catch (error) {
              onNotice(error instanceof Error ? error.message : "Reset failed");
            }
          }}
        >
          Reset
        </button>
      </div>
      <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
        {field("X", "x", "x", 0, 1)}
        {field("Y", "y", "y", 0, 1)}
        {field("Scale", "scale", "scale", 1, 0.05, 0.05, 8)}
        {field("Scale X", "scaleX", "scaleX", 1, 0.05, 0.05, 8)}
        {field("Scale Y", "scaleY", "scaleY", 1, 0.05, 0.05, 8)}
        {field("Rotation°", "rotation", "rotation", 0, 1)}
        {field("Anchor X", "anchorX", "anchorX", 0.5, 0.05, 0, 1)}
        {field("Anchor Y", "anchorY", "anchorY", 0.5, 0.05, 0, 1)}
        {field("Opacity", "opacity", "opacity", 1, 0.05, 0, 1)}
      </div>
      <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
        {field("Crop L", "x", "cropLeft", 0, 0.05, 0, 1)}
        {field("Crop T", "y", "cropTop", 0, 0.05, 0, 1)}
        {field("Crop R", "x", "cropRight", 0, 0.05, 0, 1)}
        {field("Crop B", "y", "cropBottom", 0, 0.05, 0, 1)}
        <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
          <input
            type="checkbox"
            checked={t.flipH === true}
            onChange={(e) => set({ flipH: e.target.checked })}
          />
          Flip H
        </label>
        <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
          <input
            type="checkbox"
            checked={t.flipV === true}
            onChange={(e) => set({ flipV: e.target.checked })}
          />
          Flip V
        </label>
        <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
          Blend
          <select
            aria-label="Layer blend mode"
            value={t.blend ?? "normal"}
            onChange={(e) => set({ blend: e.target.value as BlendMode })}
          >
            {BLEND_MODES.map((mode) => (
              <option key={mode} value={mode}>
                {mode}
              </option>
            ))}
          </select>
        </label>
      </div>
      <p style={{ opacity: 0.6, fontSize: 11, margin: 0 }}>
        Static base values — keyframed props (◆) override them. Crop is fractions of the
        fitted media box; anchor is fractions of the layer box.
      </p>
    </div>
  );
}

/** Mission 16 — freeze / reverse / speed ramps / time remapping. */
function TimeSection({
  trackId,
  clip,
  onNotice,
}: {
  trackId: string;
  clip: Clip;
  onNotice: (message: string) => void;
}) {
  const { playhead } = useTransportState();
  const tm = clip.timeMap;
  const [rampSpeed, setRampSpeed] = useState("0.5");
  const [remapSource, setRemapSource] = useState("0");
  function fail(error: unknown) {
    onNotice(error instanceof Error ? error.message : "Time update failed");
  }
  function patch(p: Parameters<typeof editorStore.setTimeMapPatch>[2]) {
    try {
      editorStore.setTimeMapPatch(trackId, clip.id, p);
    } catch (error) {
      fail(error);
    }
  }
  const rel = Math.min(Math.max(0, Math.round(playhead - clip.start)), Math.max(0, clip.duration));
  return (
    <div className="grid gap-2 border-t border-[var(--vicut-chrome-line)] pt-2">
      <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
        <strong>Time</strong>
        <span style={{ flex: 1 }} />
        {tm ? (
          <button
            type="button"
            title="Clear all time mapping (freeze/reverse/ramps/remap)"
            onClick={() => {
              try {
                editorStore.clearTimeMap(trackId, clip.id);
                onNotice("Time mapping cleared");
              } catch (error) {
                fail(error);
              }
            }}
          >
            Clear
          </button>
        ) : null}
      </div>
      <div style={{ display: "flex", gap: 12, flexWrap: "wrap", fontSize: 13 }}>
        <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
          <input
            type="checkbox"
            checked={tm?.reverse === true}
            onChange={(e) => patch({ reverse: e.target.checked })}
          />
          Reverse
        </label>
        <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
          <input
            type="checkbox"
            checked={tm?.freeze === true}
            onChange={(e) => patch({ freeze: e.target.checked })}
          />
          Freeze frame
        </label>
        {tm?.freeze === true ? (
          <NumberField
            label="Hold at src+ (s)"
            value={Number(ticksToSeconds(tm.freezeOffset ?? 0).toFixed(3))}
            step={0.1}
            min={0}
            onCommit={(v) => patch({ freezeOffset: secondsToTicks(Math.max(0, v)) })}
          />
        ) : null}
      </div>
      <div style={{ display: "grid", gap: 4 }}>
        <span style={{ fontSize: 12, opacity: 0.7 }}>
          Speed ramps {(tm?.speedKeys?.length ?? 0) > 0 ? `(${(tm?.speedKeys ?? []).map((k) => k.speed).join("→")})` : "(linear)"}
        </span>
        <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
          <input
            type="number"
            aria-label="Ramp speed"
            title="Speed at playhead"
            value={rampSpeed}
            step={0.25}
            min={0.01}
            style={{ width: 72 }}
            onChange={(e) => setRampSpeed(e.target.value)}
          />
          <button
            type="button"
            title="Add a speed key at the playhead"
            onClick={() => {
              const v = Number(rampSpeed);
              if (!Number.isFinite(v)) return;
              try {
                editorStore.upsertSpeedKey(trackId, clip.id, playhead, v);
                onNotice(`Ramp ${v}x @ ${ticksToSeconds(rel).toFixed(2)}s`);
              } catch (error) {
                fail(error);
              }
            }}
          >
            ⏱+
          </button>
          {(tm?.speedKeys ?? []).map((k) => (
            <span key={k.id} style={{ fontSize: 12 }}>
              {ticksToSeconds(k.time).toFixed(2)}s={k.speed}x
              <button
                type="button"
                aria-label="Delete speed key"
                title="Delete speed key"
                onClick={() => {
                  try {
                    editorStore.removeSpeedKey(trackId, clip.id, k.id);
                  } catch (error) {
                    fail(error);
                  }
                }}
              >
                ✕
              </button>
            </span>
          ))}
        </div>
      </div>
      <div style={{ display: "grid", gap: 4 }}>
        <span style={{ fontSize: 12, opacity: 0.7 }}>
          Time remap (timeline → source, overrides speed/reverse)
        </span>
        <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
          <input
            type="number"
            aria-label="Remap source seconds"
            title="Source offset (s, relative to sourceIn)"
            value={remapSource}
            step={0.1}
            style={{ width: 72 }}
            onChange={(e) => setRemapSource(e.target.value)}
          />
          <button
            type="button"
            title="Add a remap key at the playhead"
            onClick={() => {
              const v = Number(remapSource);
              if (!Number.isFinite(v)) return;
              try {
                editorStore.upsertRemapKey(trackId, clip.id, playhead, secondsToTicks(v));
                onNotice(`Remap @ ${ticksToSeconds(rel).toFixed(2)}s → src+${v}s`);
              } catch (error) {
                fail(error);
              }
            }}
          >
            🕘+
          </button>
          {(tm?.remapKeys ?? []).map((k) => (
            <span key={k.id} style={{ fontSize: 12 }}>
              {ticksToSeconds(k.time).toFixed(2)}s→+{ticksToSeconds(k.source).toFixed(2)}s
              <button
                type="button"
                aria-label="Delete remap key"
                title="Delete remap key"
                onClick={() => {
                  try {
                    editorStore.removeRemapKey(trackId, clip.id, k.id);
                  } catch (error) {
                    fail(error);
                  }
                }}
              >
                ✕
              </button>
            </span>
          ))}
        </div>
      </div>
      <p style={{ opacity: 0.6, fontSize: 11, margin: 0 }}>
        Freeze holds one frame (audio: silence). Reverse mirrors playback. Ramps interpolate
        linearly; remap pieces schedule constant-rate audio each. All honored by export.
      </p>
    </div>
  );
}

/** Mission 20 — clip audio chain: envelope, 3-band EQ, compressor, pitch, gate, normalize. */
function AudioSection({
  trackId,
  clip,
  onNotice,
}: {
  trackId: string;
  clip: Clip;
  onNotice: (message: string) => void;
}) {
  const { playhead } = useTransportState();
  const [targetDb, setTargetDb] = useState("-1");
  const [busy, setBusy] = useState(false);
  const fx = clip.audioFx ?? {};
  function fail(error: unknown) {
    onNotice(error instanceof Error ? error.message : "Audio update failed");
  }
  function patch(patch: Partial<AudioFx>) {
    try {
      editorStore.patchAudioFx(trackId, clip.id, patch);
    } catch (error) {
      fail(error);
    }
  }
  const rel = Math.min(Math.max(0, Math.round(playhead - clip.start)), Math.max(0, clip.duration));
  async function normalize() {
    if (!clip.assetId) {
      onNotice("Normalize needs clip media — import audio first");
      return;
    }
    const target = Number(targetDb);
    if (!Number.isFinite(target)) {
      onNotice("Normalize target must be a number (dBFS)");
      return;
    }
    setBusy(true);
    try {
      const AC = (window as unknown as { AudioContext?: new () => AudioContext }).AudioContext;
      if (typeof AC !== "function") throw new Error("Web Audio is unavailable on this platform");
      const bytes = await readAssetBytes(clip.assetId);
      const ctx = new AC();
      try {
        const buffer = await ctx.decodeAudioData(bytes.slice(0));
        const gain = normalizationGainDb(buffer.getChannelData(0), target);
        if (gain === null) {
          onNotice("Clip is silent — nothing to normalize");
          return;
        }
        patch({ normGainDb: Math.round(gain * 100) / 100 });
        onNotice(`Normalized ${(gain >= 0 ? "+" : "") + gain.toFixed(2)} dB → ${target} dBFS peak`);
      } finally {
        try {
          await ctx.close();
        } catch {
          // Ignore teardown failures.
        }
      }
    } catch (error) {
      fail(error);
    } finally {
      setBusy(false);
    }
  }
  const eq = fx.eq ?? { lowDb: 0, midDb: 0, highDb: 0 };
  const comp = fx.comp;
  const gate = fx.gate;
  return (
    <div className="grid gap-2 border-t border-[var(--vicut-chrome-line)] pt-2">
      <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
        <strong>Audio</strong>
        <span style={{ flex: 1 }} />
        {clip.audioFx ? (
          <button
            type="button"
            title="Drop the whole audio chain (back to volume × fades)"
            onClick={() => {
              try {
                editorStore.clearAudioFx(trackId, clip.id);
                onNotice("Audio chain cleared");
              } catch (error) {
                fail(error);
              }
            }}
          >
            Clear
          </button>
        ) : null}
      </div>
      <div style={{ display: "grid", gap: 4 }}>
        <span style={{ fontSize: 12, opacity: 0.7 }}>
          Gain envelope ({(fx.envelope ?? []).length} pts — yellow dots on the lane)
        </span>
        {(fx.envelope ?? []).map((point) => (
          <div key={point.time} style={{ display: "flex", gap: 6, alignItems: "center", fontSize: 12 }}>
            <code>{(point.time / 120000).toFixed(2)}s</code>
            <span style={{ flex: 1 }} />
            <NumberField
              label="Gain"
              value={point.gain}
              step={0.05}
              min={0}
              max={2}
              onCommit={(v) => {
                try {
                  editorStore.upsertGainPoint(trackId, clip.id, clip.start + point.time, v);
                } catch (error) {
                  fail(error);
                }
              }}
            />
            <button
              type="button"
              aria-label={`Delete envelope point at ${(point.time / 120000).toFixed(2)}s`}
              onClick={() => {
                try {
                  editorStore.removeGainPoint(trackId, clip.id, clip.start + point.time);
                } catch (error) {
                  fail(error);
                }
              }}
            >
              ✕
            </button>
          </div>
        ))}
        <div>
          <button
            type="button"
            title="Add an envelope point at the playhead (gain 1)"
            onClick={() => {
              try {
                editorStore.upsertGainPoint(trackId, clip.id, playhead, 1);
                onNotice(`Envelope point @ ${(rel / 120000).toFixed(2)}s`);
              } catch (error) {
                fail(error);
              }
            }}
          >
            + Point at playhead
          </button>
        </div>
      </div>
      <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
        <NumberField label="EQ low dB" value={eq.lowDb} step={0.5} min={-15} max={15} onCommit={(v) => patch({ eq: { ...eq, lowDb: v } })} />
        <NumberField label="EQ mid dB" value={eq.midDb} step={0.5} min={-15} max={15} onCommit={(v) => patch({ eq: { ...eq, midDb: v } })} />
        <NumberField label="EQ high dB" value={eq.highDb} step={0.5} min={-15} max={15} onCommit={(v) => patch({ eq: { ...eq, highDb: v } })} />
      </div>
      <details style={{ fontSize: 12 }}>
        <summary style={{ cursor: "pointer" }}>Compressor{comp ? " (on)" : " (off)"}</summary>
        {!comp ? (
          <button
            type="button"
            onClick={() => patch({ comp: { thresholdDb: -18, ratio: 3, attackMs: 10, releaseMs: 120 } })}
          >
            + Enable (−18 dB / 3:1)
          </button>
        ) : (
          <div style={{ display: "flex", gap: 8, flexWrap: "wrap", marginTop: 4 }}>
            <NumberField label="Thr dB" value={comp.thresholdDb} step={1} min={-60} max={0} onCommit={(v) => patch({ comp: { ...comp, thresholdDb: v } })} />
            <NumberField label="Ratio" value={comp.ratio} step={0.5} min={1} max={20} onCommit={(v) => patch({ comp: { ...comp, ratio: v } })} />
            <NumberField label="Atk ms" value={comp.attackMs} step={1} min={0} max={500} onCommit={(v) => patch({ comp: { ...comp, attackMs: v } })} />
            <NumberField label="Rel ms" value={comp.releaseMs} step={10} min={1} max={5000} onCommit={(v) => patch({ comp: { ...comp, releaseMs: v } })} />
            <NumberField label="Knee dB" value={comp.kneeDb ?? 0} step={1} min={0} max={24} onCommit={(v) => patch({ comp: { ...comp, kneeDb: v } })} />
            <NumberField label="Makeup dB" value={comp.makeupDb ?? 0} step={0.5} min={-24} max={24} onCommit={(v) => patch({ comp: { ...comp, makeupDb: v } })} />
            <button type="button" onClick={() => patch({ comp: undefined as unknown as AudioFx["comp"] })}>
              Disable
            </button>
          </div>
        )}
      </details>
      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
        <NumberField
          label="Pitch st"
          value={fx.pitchSt ?? 0}
          step={0.5}
          min={-12}
          max={12}
          onCommit={(v) => patch(v === 0 ? { pitchSt: undefined as unknown as number } : { pitchSt: v })}
        />
        <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
          <input
            type="checkbox"
            checked={gate !== undefined}
            onChange={(e) => patch(e.target.checked ? { gate: { thresholdDb: -40 } } : { gate: undefined as unknown as AudioFx["gate"] })}
          />
          Noise gate
        </label>
        {gate ? (
          <NumberField label="Gate thr dB" value={gate.thresholdDb} step={1} min={-80} max={0} onCommit={(v) => patch({ gate: { ...gate, thresholdDb: v } })} />
        ) : null}
      </div>
      <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
        <input
          type="number"
          aria-label="Normalize target dBFS"
          title="Peak target in dBFS"
          value={targetDb}
          step={0.5}
          style={{ width: 64 }}
          onChange={(e) => setTargetDb(e.target.value)}
        />
        <button type="button" disabled={busy} onClick={() => void normalize()}>
          {busy ? "Analyzing…" : `Normalize${fx.normGainDb !== undefined ? ` (${fx.normGainDb} dB)` : ""}`}
        </button>
        {fx.normGainDb !== undefined ? (
          <button type="button" onClick={() => patch({ normGainDb: undefined as unknown as number })}>
            Clear norm
          </button>
        ) : null}
      </div>
      <p style={{ opacity: 0.6, fontSize: 11, margin: 0 }}>
        Envelope multiplies volume (fades apply too); pitch is varispeed;
        the gate follows decoded audio in preview and export alike.
      </p>
    </div>
  );
}

function CanvasSettings({
  onNotice,
  showTransitions = true,
}: {
  onNotice: (message: string) => void;
  /** Mission 33 — the transitions dock tab owns the transition list. */
  showTransitions?: boolean;
}) {
  const state = useDocState();
  const { playhead } = useTransportState();
  const background = state.project?.background;
  const [color, setColor] = useState("#1a1a2e");
  const [from, setFrom] = useState("#1a1a2e");
  const [to, setTo] = useState("#16213e");
  const [textDraft, setTextDraft] = useState("Lower third");

  return (
    <div style={{ display: "grid", gap: 8 }}>
      <p style={{ opacity: 0.6 }}>Select a clip on the timeline to edit it.</p>
      <strong>Text layer</strong>
      <div style={{ display: "flex", gap: 6 }}>
        <input
          type="text"
          aria-label="New text layer content"
          value={textDraft}
          style={{ flex: 1 }}
          onChange={(e) => setTextDraft(e.target.value)}
        />
        <button
          type="button"
          title="Add a styled text layer at the playhead (2s, animatable via motion)"
          onClick={() => {
            try {
              editorStore.addTextClip({
                start: Math.round(playhead),
                duration: 240000,
                text: { ...DEFAULT_TEXT_STYLE, text: textDraft || "Title" },
              });
              onNotice("Text layer added");
            } catch (error) {
              onNotice(error instanceof Error ? error.message : "Add text failed");
            }
          }}
        >
          + Text
        </button>
      </div>
      <strong>Canvas background</strong>
      <div style={{ display: "flex", gap: 6 }}>
        <button
          type="button"
          onClick={() => {
            try {
              editorStore.setBackground({ kind: "color", color });
              onNotice(`Canvas → ${color}`);
            } catch (error) {
              onNotice(error instanceof Error ? error.message : "Bad color");
            }
          }}
        >
          Solid
        </button>
        <input
          type="color"
          aria-label="Solid canvas color"
          value={color}
          onChange={(e) => setColor(e.target.value)}
        />
        <span style={{ fontSize: 12, opacity: 0.7 }}>{background?.kind === "color" ? background.color : "—"}</span>
      </div>
      <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
        <button
          type="button"
          onClick={() => {
            try {
              editorStore.setBackground({ kind: "gradient", from, to, angle: 135 });
              onNotice("Canvas → gradient");
            } catch (error) {
              onNotice(error instanceof Error ? error.message : "Bad color");
            }
          }}
        >
          Gradient
        </button>
        <input type="color" aria-label="Gradient from" value={from} onChange={(e) => setFrom(e.target.value)} />
        <input type="color" aria-label="Gradient to" value={to} onChange={(e) => setTo(e.target.value)} />
      </div>
      {background ? (
        <button
          type="button"
          onClick={() => {
            editorStore.clearBackground();
            onNotice("Canvas background cleared");
          }}
        >
          Clear background
        </button>
      ) : null}
      {showTransitions ? <TransitionSection onNotice={onNotice} /> : null}
    </div>
  );
}

/** Mission 18 — track-local transitions (clip-identity-independent). */
function TransitionSection({ onNotice }: { onNotice: (message: string) => void }) {
  const { project } = useDocState();
  const { playhead } = useTransportState();
  const [type, setType] = useState<TransitionType>("cross-dissolve");
  const [durationSec, setDurationSec] = useState("0.5");
  const [atSec, setAtSec] = useState<string | null>(null);
  const [direction, setDirection] = useState<string>("left");
  const [trackId, setTrackId] = useState<string>("");
  if (!project) return null;
  const videoTracks = [project.tracks.main, ...project.tracks.overlay];
  const activeTrackId = videoTracks.some((t) => t.id === trackId) ? trackId : (videoTracks[0]?.id ?? "");
  const transitions = [...(project.transitions ?? [])].sort((a, b) => a.at - b.at);
  function fail(error: unknown) {
    onNotice(error instanceof Error ? error.message : "Transition update failed");
  }
  return (
    <div className="grid gap-2 border-t border-[var(--vicut-chrome-line)] pt-2">
      <strong>Transitions ⋈</strong>
      <p style={{ opacity: 0.6, fontSize: 11, margin: 0 }}>
        Centered on the cut (each side gives half). Needs adjacent clips with fitting
        handles; trims/ripples carry the cut, moves leave transitions behind (like
        markers), shift-click a ⋈ badge to delete.
      </p>
      {transitions.length === 0 ? (
        <span style={{ fontSize: 12, opacity: 0.6 }}>No transitions — hard cuts everywhere.</span>
      ) : (
        transitions.map((t) => (
          <div key={t.id} style={{ display: "flex", gap: 6, alignItems: "center", fontSize: 12, flexWrap: "wrap" }}>
            <code>
              {t.type}
              {t.direction ? ` ${t.direction}` : ""} @ {ticksToSeconds(t.at).toFixed(2)}s ±{" "}
              {ticksToSeconds(t.durationTicks).toFixed(2)}s
            </code>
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
          </div>
        ))
      )}
      <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
        <select aria-label="Transition track" value={activeTrackId} onChange={(e) => setTrackId(e.target.value)}>
          {videoTracks.map((t) => (
            <option key={t.id} value={t.id}>
              {t.name}
            </option>
          ))}
        </select>
        <select aria-label="Transition type" value={type} onChange={(e) => setType(e.target.value as TransitionType)}>
          {TRANSITION_TYPES.map((tt) => (
            <option key={tt} value={tt}>
              {tt}
            </option>
          ))}
        </select>
        {(type === "wipe" || type === "slide") ? (
          <select aria-label="Transition direction" value={direction} onChange={(e) => setDirection(e.target.value)}>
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
          value={atSec ?? Number(ticksToSeconds(Math.round(playhead)).toFixed(3))}
          step={0.1}
          min={0}
          style={{ width: 80 }}
          onChange={(e) => setAtSec(e.target.value)}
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
                ...(type === "wipe" || type === "slide" ? { direction: direction as never } : {}),
              });
              onNotice(`Transition ${type} added`);
              setAtSec(null);
            } catch (error) {
              fail(error);
            }
          }}
        >
          + Add
        </button>
      </div>
    </div>
  );
}
