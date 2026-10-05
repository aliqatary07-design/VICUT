import { useState } from "react";
import {
  editorStore,
  getEffects,
  LUT_PRESETS,
  parseCube,
  type Clip,
  type Effect,
  type EffectType,
} from "#/lib/editor/index.ts";
import { useDocState } from "./useEditor.ts";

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

export function ColorPanel({ onNotice }: { onNotice: (message: string) => void }) {
  const state = useDocState();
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

  const [, force] = useState(0);

  function fail(error: unknown) {
    onNotice(error instanceof Error ? error.message : "Color update failed");
  }

  function patchEffect(trackId: string, clipId: string, effectId: string, patch: Parameters<typeof editorStore.patchEffect>[3]) {
    try {
      editorStore.patchEffect(trackId, clipId, effectId, patch);
      force((n) => n + 1);
    } catch (error) {
      fail(error);
    }
  }

  function ensureColorEffect(trackId: string, clipId: string, type: EffectType): Effect | undefined {
    const clip = { ...selected?.clip } as Clip;
    const effects = getEffects(clip);
    let effect = effects.find((e) => e.type === type);
    if (!effect) {
      try {
        editorStore.addEffect(trackId, clipId, type);
        force((n) => n + 1);
        const newEffects = getEffects(clip);
        effect = newEffects.find((e) => e.type === type);
      } catch (error) {
        fail(error);
        return undefined;
      }
    }
    return effect;
  }

  if (!selected) {
    return (
      <section aria-label="Color panel" className="p-2">
        <p style={{ opacity: 0.6, fontSize: 12 }}>Select a clip on the timeline to edit color.</p>
      </section>
    );
  }

  const { clip, trackId } = selected;
  const effects = getEffects(clip);

  const wheelsEffect = effects.find((e) => e.type === "wheels");
  const curvesEffect = effects.find((e) => e.type === "curves");
  const hslEffect = effects.find((e) => e.type === "hsl");
  const chromaEffect = effects.find((e) => e.type === "chroma");
  const lutEffect = effects.find((e) => e.type === "lut");

  return (
    <section aria-label="Color panel" className="p-2">
      <div style={{ display: "grid", gap: 12 }}>
        <WheelsSection
          trackId={trackId}
          clipId={clip.id}
          effect={wheelsEffect}
          onEnsure={(type) => ensureColorEffect(trackId, clip.id, type as EffectType)}
          onPatch={patchEffect}
          onNotice={onNotice}
        />
        <CurvesSection
          trackId={trackId}
          clipId={clip.id}
          effect={curvesEffect}
          onEnsure={(type) => ensureColorEffect(trackId, clip.id, type as EffectType)}
          onPatch={patchEffect}
        />
        <HslSection
          trackId={trackId}
          clipId={clip.id}
          effect={hslEffect}
          onEnsure={(type) => ensureColorEffect(trackId, clip.id, type as EffectType)}
          onPatch={patchEffect}
        />
        <ChromaSection
          trackId={trackId}
          clipId={clip.id}
          effect={chromaEffect}
          onEnsure={(type) => ensureColorEffect(trackId, clip.id, type as EffectType)}
          onPatch={patchEffect}
        />
        <LutSection
          trackId={trackId}
          clipId={clip.id}
          effect={lutEffect}
          onEnsure={(type) => ensureColorEffect(trackId, clip.id, type as EffectType)}
          onPatch={patchEffect}
          onNotice={onNotice}
        />
      </div>
    </section>
  );
}

function WheelsSection({
  trackId,
  clipId,
  effect,
  onEnsure,
  onPatch,
  onNotice,
}: {
  trackId: string;
  clipId: string;
  effect: Effect | undefined;
  onEnsure: (trackId: string, clipId: string, type: EffectType) => Effect | undefined;
  onPatch: (trackId: string, clipId: string, effectId: string, patch: Parameters<typeof editorStore.patchEffect>[3]) => void;
  onNotice: (message: string) => void;
}) {
  const wheels = effect?.params?.wheels ?? {};
  const rows = ["lift", "gamma", "gain"] as const;
  const channels = [0, 1, 2] as const;
  const names = ["R", "G", "B"];

  return (
    <details style={{ border: "1px solid var(--vicut-chrome-line)", borderRadius: 6, padding: 8 }}>
      <summary style={{ cursor: "pointer", display: "flex", gap: 6, alignItems: "center" }}>
        <strong>Color Wheels (Lift/Gamma/Gain)</strong>
        <span style={{ flex: 1 }} />
        {!effect && (
          <button
            type="button"
            onClick={() => {
              const e = onEnsure(trackId, clipId, "wheels");
              if (e) onNotice("Added Color Wheels");
            }}
          >
            + Add Wheels
          </button>
        )}
        {effect && (
          <button
            type="button"
            title="Remove Color Wheels effect"
            onClick={() => {
              try {
                editorStore.removeEffect(trackId, clipId, effect.id);
                onNotice("Removed Color Wheels");
              } catch (error) {
                onNotice(error instanceof Error ? error.message : "Remove failed");
              }
            }}
          >
            ✕
          </button>
        )}
      </summary>
      {effect && (
        <div style={{ display: "grid", gap: 4, fontSize: 12, marginTop: 8 }}>
          {rows.map((row) => (
            <div key={row} style={{ display: "flex", gap: 6, alignItems: "center" }}>
              <code style={{ width: 44 }}>{row}</code>
              {channels.map((c) => (
                <label key={c} style={{ display: "flex", gap: 2, alignItems: "center", flex: 1 }}>
                  {names[c]}
                  <input
                    type="range"
                    aria-label={`Wheels ${row} ${names[c]}`}
                    min={-1}
                    max={1}
                    step={0.05}
                    value={wheels[row]?.[c] ?? 0}
                    style={{ flex: 1, minWidth: 40 }}
                    onChange={(event) => {
                      const next = { lift: [0, 0, 0] as [number, number, number], gamma: [0, 0, 0] as [number, number, number], gain: [0, 0, 0] as [number, number, number] };
                      for (const r of rows) {
                        const cur = wheels[r] ?? [0, 0, 0];
                        next[r] = [cur[0], cur[1], cur[2]];
                      }
                      next[row][c] = Number(event.target.value);
                      onPatch(trackId, clipId, effect.id, { params: { wheels: next } });
                    }}
                  />
                </label>
              ))}
            </div>
          ))}
        </div>
      )}
    </details>
  );
}

function CurvesSection({
  trackId,
  clipId,
  effect,
  onEnsure,
  onPatch,
}: {
  trackId: string;
  clipId: string;
  effect: Effect | undefined;
  onEnsure: (trackId: string, clipId: string, type: EffectType) => Effect | undefined;
  onPatch: (trackId: string, clipId: string, effectId: string, patch: Parameters<typeof editorStore.patchEffect>[3]) => void;
}) {
  const [channel, setChannel] = useState<"master" | "r" | "g" | "b">("master");
  const points: { x: number; y: number }[] = effect?.params?.curve?.[channel] ?? [];

  function setPoints(next: typeof points) {
    const curve = { ...(effect?.params?.curve ?? {}) };
    if (next.length === 0) {
      const { [channel]: _dropped, ...rest } = curve;
      void _dropped;
      if (Object.keys(rest).length === 0) {
        onPatch(trackId, clipId, effect!.id, { params: { ...(effect?.params ?? {}), curve: undefined as never } });
      } else {
        onPatch(trackId, clipId, effect!.id, { params: { curve: rest } });
      }
    } else {
      onPatch(trackId, clipId, effect!.id, { params: { curve: { ...curve, [channel]: next } } });
    }
  }

  return (
    <details style={{ border: "1px solid var(--vicut-chrome-line)", borderRadius: 6, padding: 8 }}>
      <summary style={{ cursor: "pointer", display: "flex", gap: 6, alignItems: "center" }}>
        <strong>Curves</strong>
        <span style={{ flex: 1 }} />
        {!effect && (
          <button
            type="button"
            onClick={() => onEnsure(trackId, clipId, "curves")}
          >
            + Add Curves
          </button>
        )}
        {effect && (
          <button
            type="button"
            title="Remove Curves effect"
            onClick={() => editorStore.removeEffect(trackId, clipId, effect.id)}
          >
            ✕
          </button>
        )}
      </summary>
      {effect && (
        <div style={{ display: "grid", gap: 4, fontSize: 12, marginTop: 8 }}>
          <div style={{ display: "flex", gap: 4, alignItems: "center" }}>
            {(["master", "r", "g", "b"] as const).map((c) => (
              <button
                key={c}
                type="button"
                aria-label={`Curves channel ${c}`}
                aria-pressed={channel === c}
                onClick={() => setChannel(c)}
                style={{ fontWeight: channel === c ? "bold" : "normal", fontSize: 11 }}
              >
                {c}
              </button>
            ))}
            <span style={{ flex: 1 }} />
            <button
              type="button"
              onClick={() => {
                const next = [...points, { x: 0.5, y: 0.5 }].sort((a, b) => a.x - b.x);
                for (let i = 1; i < next.length; i++) {
                  if (!(next[i].x > next[i - 1].x)) next[i] = { ...next[i], x: Math.min(1, next[i - 1].x + 0.01) };
                }
                setPoints(next);
              }}
            >
              + Point
            </button>
          </div>
          {points.map((p, i) => (
            <div key={i} style={{ display: "flex", gap: 6, alignItems: "center" }}>
              <code>#{i}</code>
              <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
                In
                <input
                  type="number"
                  aria-label={`Curves ${channel} point ${i} input`}
                  min={0}
                  max={1}
                  step={0.01}
                  value={p.x}
                  style={{ width: 64 }}
                  onChange={(e) => {
                    const v = Number(e.target.value);
                    if (!Number.isFinite(v)) return;
                    const next = points.map((q, j) => (j === i ? { ...q, x: Math.min(1, Math.max(0, v)) } : q));
                    next.sort((a, b) => a.x - b.x);
                    setPoints(next);
                  }}
                />
              </label>
              <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
                Out
                <input
                  type="number"
                  aria-label={`Curves ${channel} point ${i} output`}
                  min={0}
                  max={1}
                  step={0.01}
                  value={p.y}
                  style={{ width: 64 }}
                  onChange={(e) => {
                    const v = Number(e.target.value);
                    if (!Number.isFinite(v)) return;
                    setPoints(points.map((q, j) => (j === i ? { ...q, y: Math.min(1, Math.max(0, v)) } : q)));
                  }}
                />
              </label>
              <button type="button" aria-label={`Remove curves point ${i}`} onClick={() => setPoints(points.filter((_, j) => j !== i))}>
                ✕
              </button>
            </div>
          ))}
        </div>
      )}
    </details>
  );
}

function HslSection({
  trackId,
  clipId,
  effect,
  onEnsure,
  onPatch,
}: {
  trackId: string;
  clipId: string;
  effect: Effect | undefined;
  onEnsure: (trackId: string, clipId: string, type: EffectType) => Effect | undefined;
  onPatch: (trackId: string, clipId: string, effectId: string, patch: Parameters<typeof editorStore.patchEffect>[3]) => void;
}) {
  return (
    <details style={{ border: "1px solid var(--vicut-chrome-line)", borderRadius: 6, padding: 8 }}>
      <summary style={{ cursor: "pointer", display: "flex", gap: 6, alignItems: "center" }}>
        <strong>HSL (Hue/Saturation/Lightness)</strong>
        <span style={{ flex: 1 }} />
        {!effect && (
          <button type="button" onClick={() => onEnsure(trackId, clipId, "hsl")}>+ Add HSL</button>
        )}
        {effect && (
          <button type="button" title="Remove HSL effect" onClick={() => editorStore.removeEffect(trackId, clipId, effect.id)}>✕</button>
        )}
      </summary>
      {effect && (
        <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center", marginTop: 8, fontSize: 12 }}>
          <NumberField
            label="Hue shift (°)"
            value={effect.amount}
            step={1}
            min={-180}
            max={180}
            onCommit={(v) => onPatch(trackId, clipId, effect.id, { amount: v })}
          />
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Saturation
            <input
              type="range"
              aria-label="HSL saturation shift"
              min={-1}
              max={1}
              step={0.05}
              value={effect.params?.saturation ?? 0}
              style={{ width: 100 }}
              onChange={(event) => onPatch(trackId, clipId, effect.id, { params: { saturation: Number(event.target.value) } })}
            />
          </label>
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Lightness
            <input
              type="range"
              aria-label="HSL lightness shift"
              min={-1}
              max={1}
              step={0.05}
              value={effect.params?.lightness ?? 0}
              style={{ width: 100 }}
              onChange={(event) => onPatch(trackId, clipId, effect.id, { params: { lightness: Number(event.target.value) } })}
            />
          </label>
        </div>
      )}
    </details>
  );
}

function ChromaSection({
  trackId,
  clipId,
  effect,
  onEnsure,
  onPatch,
}: {
  trackId: string;
  clipId: string;
  effect: Effect | undefined;
  onEnsure: (trackId: string, clipId: string, type: EffectType) => Effect | undefined;
  onPatch: (trackId: string, clipId: string, effectId: string, patch: Parameters<typeof editorStore.patchEffect>[3]) => void;
}) {
  return (
    <details style={{ border: "1px solid var(--vicut-chrome-line)", borderRadius: 6, padding: 8 }}>
      <summary style={{ cursor: "pointer", display: "flex", gap: 6, alignItems: "center" }}>
        <strong>Chroma Key</strong>
        <span style={{ flex: 1 }} />
        {!effect && (
          <button type="button" onClick={() => onEnsure(trackId, clipId, "chroma")}>+ Add Chroma Key</button>
        )}
        {effect && (
          <button type="button" title="Remove Chroma Key effect" onClick={() => editorStore.removeEffect(trackId, clipId, effect.id)}>✕</button>
        )}
      </summary>
      {effect && (
        <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center", marginTop: 8, fontSize: 12 }}>
          <NumberField
            label="Threshold"
            value={effect.amount}
            step={0.05}
            min={0}
            max={1}
            onCommit={(v) => onPatch(trackId, clipId, effect.id, { amount: v })}
          />
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Key Color
            <input
              type="color"
              aria-label="Chroma key color"
              value={effect.params?.color ?? "#00ff00"}
              onChange={(event) => onPatch(trackId, clipId, effect.id, { params: { color: event.target.value } })}
            />
          </label>
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Edge Softness
            <input
              type="range"
              aria-label="Chroma edge softness"
              min={0}
              max={0.5}
              step={0.05}
              value={effect.params?.smooth ?? 0.15}
              style={{ width: 100 }}
              onChange={(event) => onPatch(trackId, clipId, effect.id, { params: { smooth: Number(event.target.value) } })}
            />
          </label>
        </div>
      )}
    </details>
  );
}

function LutSection({
  trackId,
  clipId,
  effect,
  onEnsure,
  onPatch,
  onNotice,
}: {
  trackId: string;
  clipId: string;
  effect: Effect | undefined;
  onEnsure: (trackId: string, clipId: string, type: EffectType) => Effect | undefined;
  onPatch: (trackId: string, clipId: string, effectId: string, patch: Parameters<typeof editorStore.patchEffect>[3]) => void;
  onNotice: (message: string) => void;
}) {
  return (
    <details style={{ border: "1px solid var(--vicut-chrome-line)", borderRadius: 6, padding: 8 }}>
      <summary style={{ cursor: "pointer", display: "flex", gap: 6, alignItems: "center" }}>
        <strong>LUT (Look-Up Table)</strong>
        <span style={{ flex: 1 }} />
        {!effect && (
          <button type="button" onClick={() => onEnsure(trackId, clipId, "lut")}>+ Add LUT</button>
        )}
        {effect && (
          <button type="button" title="Remove LUT effect" onClick={() => editorStore.removeEffect(trackId, clipId, effect.id)}>✕</button>
        )}
      </summary>
      {effect && (
        <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap", fontSize: 12, marginTop: 8 }}>
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Preset
            <select
              aria-label="LUT preset"
              value={effect.params?.lutPreset ?? "identity"}
              onChange={(event) => onPatch(trackId, clipId, effect.id, { params: { lutPreset: event.target.value } })}
            >
              {LUT_PRESETS.map((p) => (
                <option key={p.id} value={p.id}>{p.name}</option>
              ))}
            </select>
          </label>
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Import .cube
            <input
              type="file"
              aria-label="Import .cube LUT"
              accept=".cube"
              onChange={(event) => {
                const file = event.target.files?.[0];
                if (!file) return;
                void file.text().then(
                  (text) => {
                    try {
                      const lut = parseCube(text);
                      onPatch(trackId, clipId, effect.id, {
                        params: { lut: { size: lut.size, table: lut.table, ...(lut.title ? { title: lut.title } : {}) } },
                      });
                      onNotice(`LUT "${lut.title ?? file.name}" loaded (${lut.size}³)`);
                    } catch (error) {
                      onNotice(error instanceof Error ? error.message : "LUT import failed");
                    }
                  },
                  () => onNotice("LUT import failed"),
                );
                event.target.value = "";
              }}
            />
          </label>
          {effect.params?.lut ? (
            <button type="button" onClick={() => onPatch(trackId, clipId, effect.id, { params: { lut: undefined } as never })}>Clear custom</button>
          ) : null}
          <span style={{ opacity: 0.6 }}>{effect.params?.lut ? `custom ${effect.params.lut.size}³` : "preset"}</span>
          <NumberField
            label="Intensity"
            value={effect.amount}
            step={0.05}
            min={0}
            max={1}
            onCommit={(v) => onPatch(trackId, clipId, effect.id, { amount: v })}
          />
        </div>
      )}
    </details>
  );
}