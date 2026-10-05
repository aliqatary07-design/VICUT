import { useState } from "react";
import {
  DEFAULT_TEXT_STYLE,
  editorStore,
  lowerThirdPreset,
  TEXT_FONTS,
  type Clip,
  type TextAlign,
  type TextStyle,
} from "#/lib/editor/index.ts";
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
    <label style={{ display: "flex", gap: 6, alignItems: "center", fontSize: 13 }}>
      {label}
      <input
        type="number"
        step={step}
        min={min}
        max={max}
        value={text ?? value}
        style={{ width: 80 }}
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

export function TextPanel({ onNotice }: { onNotice: (message: string) => void }) {
  const state = useDocState();
  const { playhead } = useTransportState();
  const project = state.project;
  if (!project) return null;

  const selected: { trackId: string; clip: Clip } | null = (() => {
    const ids = state.selectedClipIds;
    const primary = ids.length > 0 ? ids[ids.length - 1] : null;
    if (!primary) return null;
    for (const track of [project.tracks.main, ...project.tracks.overlay, ...project.tracks.audio]) {
      const clip = track.clips.find((c) => c.id === primary);
      if (clip) return { trackId: track.id, clip };
    }
    return null;
  })();

  function fail(error: unknown) {
    onNotice(error instanceof Error ? error.message : "Text update failed");
  }

  function setTextStyle(trackId: string, clipId: string, patch: Record<string, unknown>) {
    try {
      const project = editorStore.getState().project;
      const clip = project?.tracks.main.clips.find((c) => c.id === clipId)
        ?? project?.tracks.overlay.flatMap((t) => t.clips).find((c) => c.id === clipId)
        ?? project?.tracks.audio.flatMap((t) => t.clips).find((c) => c.id === clipId);
      const baseStyle = clip?.text ?? ({ ...DEFAULT_TEXT_STYLE, text: "Title" } as TextStyle);
      // MISSION 38 — the old code always wrote baseStyle.text, so the Content
      // textarea was a fake control (blur never changed the doc). Honor patch.text.
      const next: TextStyle = {
        text: (patch.text as string) ?? baseStyle.text,
        fontFamily: (patch.fontFamily as string) ?? baseStyle.fontFamily,
        fontSizePx: (patch.fontSizePx as number) ?? baseStyle.fontSizePx,
        fontWeight: (patch.fontWeight as number) ?? baseStyle.fontWeight,
        align: (patch.align as TextAlign) ?? baseStyle.align,
        color: (patch.color as string) ?? baseStyle.color,
        stroke: (patch.stroke as TextStyle["stroke"]) ?? baseStyle.stroke,
        shadow: (patch.shadow as TextStyle["shadow"]) ?? baseStyle.shadow,
        background: (patch.background as TextStyle["background"]) ?? baseStyle.background,
        position: (patch.position as TextStyle["position"]) ?? baseStyle.position,
        maxWidthFrac: (patch.maxWidthFrac as number) ?? baseStyle.maxWidthFrac,
        lineHeight: (patch.lineHeight as number) ?? baseStyle.lineHeight,
      };
      editorStore.setClipText(trackId, clipId, next);
    } catch (error) {
      fail(error);
    }
  }

  if (!selected) {
    return (
      <section aria-label="Text panel" className="p-2">
        <div style={{ display: "grid", gap: 8 }}>
          <p style={{ opacity: 0.6 }}>Select a clip on the timeline to edit text.</p>
          <strong>Create Text Layer</strong>
          <div style={{ display: "flex", gap: 6 }}>
            <input
              type="text"
              aria-label="New text layer content"
              placeholder="Enter text..."
              style={{ flex: 1 }}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  try {
                    editorStore.addTextClip({
                      start: playhead,
                      duration: 240000,
                      text: { ...DEFAULT_TEXT_STYLE, text: e.currentTarget.value || "Title" },
                    });
                    onNotice("Text layer added");
                    e.currentTarget.value = "";
                  } catch (error) {
                    fail(error);
                  }
                }
              }}
            />
            <button
              type="button"
              title="Add a styled text layer at the playhead (2s, animatable via motion)"
              onClick={() => {
                try {
                  editorStore.addTextClip({
                    start: playhead,
                    duration: 240000,
                    text: { ...DEFAULT_TEXT_STYLE, text: "Title" },
                  });
                  onNotice("Text layer added");
                } catch (error) {
                  fail(error);
                }
              }}
            >
              + Text
            </button>
          </div>
        </div>
      </section>
    );
  }

  const { clip, trackId } = selected;
  const text = clip.text;

  return (
    <section aria-label="Text panel" className="p-2">
      {!text ? (
        <div className="grid gap-2">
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
      ) : (
        <div className="grid gap-2">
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
                setTextStyle(trackId, clip.id, { text: e.target.value });
              }}
            />
          </label>

          <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
            <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
              Font
              <select
                aria-label="Text font"
                value={text.fontFamily}
                onChange={(e) => setTextStyle(trackId, clip.id, { fontFamily: e.target.value })}
              >
                {TEXT_FONTS.map((f) => (
                  <option key={f} value={f}>
                    {f}
                  </option>
                ))}
                {!TEXT_FONTS.includes(text.fontFamily) ? (
                  <option value={text.fontFamily}>{text.fontFamily} (custom)</option>
                ) : null}
              </select>
            </label>
            <NumberField
              label="Size"
              value={text.fontSizePx}
              step={1}
              min={8}
              max={500}
              onCommit={(v) => setTextStyle(trackId, clip.id, { fontSizePx: Math.min(500, Math.max(8, Math.round(v))) })}
            />
            <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
              Weight
              <select
                aria-label="Text weight"
                value={text.fontWeight}
                onChange={(e) => setTextStyle(trackId, clip.id, { fontWeight: Number(e.target.value) })}
              >
                {[100, 300, 400, 500, 600, 700, 800, 900].map((w) => (
                  <option key={w} value={w}>
                    {w}
                  </option>
                ))}
              </select>
            </label>
            <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
              Align
              <select
                aria-label="Text align"
                value={text.align}
                onChange={(e) => setTextStyle(trackId, clip.id, { align: e.target.value as TextAlign })}
              >
                <option value="left">left</option>
                <option value="center">center</option>
                <option value="right">right</option>
              </select>
            </label>
            <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
              Color
              <input
                type="color"
                aria-label="Text color"
                value={text.color}
                onChange={(e) => setTextStyle(trackId, clip.id, { color: e.target.value })}
              />
            </label>
          </div>

          <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center", fontSize: 13 }}>
            <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
              <input
                type="checkbox"
                checked={(text.stroke?.widthPx ?? 0) > 0}
                onChange={(e) =>
                  setTextStyle(
                    trackId,
                    clip.id,
                    e.target.checked
                      ? { stroke: { color: text.stroke?.color ?? "#000000", widthPx: 2 } }
                      : { stroke: undefined as unknown as TextStyle["stroke"] },
                  )
                }
              />
              Stroke
            </label>
            {text.stroke && text.stroke.widthPx > 0 ? (
              <>
                <input
                  type="color"
                  aria-label="Stroke color"
                  value={text.stroke.color}
                  onChange={(e) => setTextStyle(trackId, clip.id, { stroke: { ...text.stroke!, color: e.target.value } })}
                />
                <NumberField
                  label="w"
                  value={text.stroke.widthPx}
                  step={0.5}
                  min={0}
                  max={32}
                  onCommit={(v) => setTextStyle(trackId, clip.id, { stroke: { ...text.stroke!, widthPx: v } })}
                />
              </>
            ) : null}
            <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
              <input
                type="checkbox"
                checked={text.shadow !== undefined}
                onChange={(e) =>
                  setTextStyle(
                    trackId,
                    clip.id,
                    e.target.checked
                      ? { shadow: { color: "#000000", blurPx: 8, offsetX: 0, offsetY: 2 } }
                      : { shadow: undefined as unknown as TextStyle["shadow"] },
                  )
                }
              />
              Shadow
            </label>
            {text.shadow ? (
              <>
                <input
                  type="color"
                  aria-label="Shadow color"
                  value={text.shadow.color}
                  onChange={(e) => setTextStyle(trackId, clip.id, { shadow: { ...text.shadow!, color: e.target.value } })}
                />
                <NumberField
                  label="blur"
                  value={text.shadow.blurPx}
                  step={1}
                  min={0}
                  max={64}
                  onCommit={(v) => setTextStyle(trackId, clip.id, { shadow: { ...text.shadow!, blurPx: v } })}
                />
              </>
            ) : null}
            <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
              <input
                type="checkbox"
                checked={text.background !== undefined}
                onChange={(e) =>
                  setTextStyle(
                    trackId,
                    clip.id,
                    e.target.checked
                      ? { background: { color: "#111111", paddingPx: 12, radiusPx: 6 } }
                      : { background: undefined as unknown as TextStyle["background"] },
                  )
                }
              />
              Background
            </label>
            {text.background ? (
              <>
                <input
                  type="color"
                  aria-label="Text background color"
                  value={text.background.color}
                  onChange={(e) => setTextStyle(trackId, clip.id, { background: { ...text.background!, color: e.target.value } })}
                />
                <NumberField
                  label="pad"
                  value={text.background.paddingPx ?? 12}
                  step={1}
                  min={0}
                  max={128}
                  onCommit={(v) => setTextStyle(trackId, clip.id, { background: { ...text.background!, paddingPx: v } })}
                />
              </>
            ) : null}
          </div>

          <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
            <NumberField
              label="Pos X"
              value={Number(text.position.x.toFixed(3))}
              step={0.05}
              min={0}
              max={1}
              onCommit={(v) => setTextStyle(trackId, clip.id, { position: { ...text.position, x: Math.min(1, Math.max(0, v)) } })}
            />
            <NumberField
              label="Pos Y"
              value={Number(text.position.y.toFixed(3))}
              step={0.05}
              min={0}
              max={1}
              onCommit={(v) => setTextStyle(trackId, clip.id, { position: { ...text.position, y: Math.min(1, Math.max(0, v)) } })}
            />
            <NumberField
              label="MaxW"
              value={Number(((text.maxWidthFrac ?? 0.9).toFixed(2)))}
              step={0.05}
              min={0.05}
              max={1}
              onCommit={(v) => setTextStyle(trackId, clip.id, { maxWidthFrac: Math.min(1, Math.max(0.05, v)) })}
            />
          </div>

          <p style={{ opacity: 0.6, fontSize: 11, margin: 0 }}>
            Position is canvas fractions (0..1); motion X/Y + keyframes animate on top.
          </p>

          <details style={{ marginTop: 8 }}>
            <summary style={{ cursor: "pointer", fontSize: 12 }}>Animation / Keyframes</summary>
            <p style={{ opacity: 0.6, fontSize: 11, margin: "8px 0" }}>
              Use the Inspector ▸ Clip tab ▸ Motion section to keyframe Position X/Y, Opacity, Scale, Rotation, etc.
              Text layers animate like any other layer.
            </p>
          </details>
        </div>
      )}
    </section>
  );
}