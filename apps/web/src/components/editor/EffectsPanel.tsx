import { useState } from "react";
import {
  EFFECT_CATEGORIES,
  EFFECT_DEFS,
  EFFECT_SLIDERS,
  editorStore,
  getEffects,
  LUT_PRESETS,
  parseCube,
  type Clip,
  type Effect,
  type EffectCategory,
  type EffectType,
} from "#/lib/editor/index.ts";
import { useDocState } from "./useEditor.ts";

function categoryLabel(cat: EffectCategory): string {
  return cat.charAt(0).toUpperCase() + cat.slice(1);
}

export function EffectsPanel({ onNotice }: { onNotice: (message: string) => void }) {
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

  const [pick, setPick] = useState<EffectType>("blur");
  const [activeCategory, setActiveCategory] = useState<EffectCategory>("blur");
  const [, force] = useState(0);

  function fail(error: unknown) {
    onNotice(error instanceof Error ? error.message : "Effect update failed");
  }

  if (!selected) {
    return (
      <section aria-label="Effects panel" className="p-2">
        <p style={{ opacity: 0.6, fontSize: 12 }}>Select a clip on the timeline to edit effects.</p>
      </section>
    );
  }

  const effects = getEffects(selected.clip);
  const typesInCategory = Object.entries(EFFECT_DEFS)
    .filter(([, d]) => d.category === activeCategory)
    .map(([type]) => type as EffectType);

  return (
    <section aria-label="Effects panel" className="p-2">
      <div style={{ display: "flex", gap: 6, alignItems: "center", marginBottom: 8 }}>
        <strong>Effects</strong>
        <span style={{ flex: 1 }} />
        {effects.length > 0 && (
          <button
            type="button"
            title="Clear all effects from this clip"
            onClick={() => {
              try {
                for (const effect of effects) {
                  editorStore.removeEffect(selected.trackId, selected.clip.id, effect.id);
                }
                force((n) => n + 1);
                onNotice("All effects cleared");
              } catch (error) {
                fail(error);
              }
            }}
          >
            Clear all
          </button>
        )}
      </div>

      <div style={{ display: "flex", gap: 4, flexWrap: "wrap", marginBottom: 8 }}>
        {EFFECT_CATEGORIES.map((cat) => (
          <button
            key={cat}
            type="button"
            aria-pressed={activeCategory === cat}
            onClick={() => setActiveCategory(cat)}
            style={{
              padding: "4px 8px",
              fontSize: 11,
              borderRadius: 4,
              background: activeCategory === cat ? "var(--vicut-panel)" : "transparent",
              color: activeCategory === cat ? "var(--vicut-foreground)" : "var(--vicut-muted-foreground)",
              border: "1px solid var(--vicut-chrome-line)",
            }}
          >
            {categoryLabel(cat)}
          </button>
        ))}
      </div>

      <div style={{ display: "flex", gap: 6, alignItems: "center", marginBottom: 8, flexWrap: "wrap" }}>
        <select
          aria-label="Effect type"
          value={typesInCategory.includes(pick) ? pick : typesInCategory[0]}
          onChange={(e) => setPick(e.target.value as EffectType)}
          style={{ flex: 1, minWidth: 160 }}
        >
          {typesInCategory.map((t) => (
            <option key={t} value={t}>
              {EFFECT_DEFS[t]?.label ?? t}
            </option>
          ))}
        </select>
        <button
          type="button"
          onClick={() => {
            try {
              editorStore.addEffect(selected.trackId, selected.clip.id, pick);
              force((n) => n + 1);
              onNotice(`Added ${EFFECT_DEFS[pick]?.label ?? pick}`);
            } catch (error) {
              fail(error);
            }
          }}
        >
          + Add
        </button>
      </div>

      {effects.length === 0 ? (
        <p style={{ opacity: 0.6, fontSize: 12, margin: 0 }}>No effects — preview shows source.</p>
      ) : (
        <ul style={{ listStyle: "none", margin: 0, padding: 0, display: "grid", gap: 6 }}>
          {effects.map((effect) => (
            <EffectRow
              key={effect.id}
              trackId={selected.trackId}
              clipId={selected.clip.id}
              effect={effect}
              allEffects={effects}
              onNotice={onNotice}
              onChanged={() => force((n) => n + 1)}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

function EffectRow({
  trackId,
  clipId,
  effect,
  allEffects,
  onNotice,
  onChanged,
}: {
  trackId: string;
  clipId: string;
  effect: Effect;
  allEffects: Effect[];
  onNotice: (message: string) => void;
  onChanged: () => void;
}) {
  const [min, max, step] = EFFECT_SLIDERS[effect.type];
  const def = EFFECT_DEFS[effect.type];

  function fail(error: unknown) {
    onNotice(error instanceof Error ? error.message : "Effect update failed");
  }

  function commitAmount(value: number) {
    try {
      editorStore.setEffectAmount(trackId, clipId, effect.id, value);
    } catch (error) {
      fail(error);
    }
  }

  function patch(patch: Parameters<typeof editorStore.patchEffect>[3]) {
    try {
      editorStore.patchEffect(trackId, clipId, effect.id, patch);
      onChanged();
    } catch (error) {
      fail(error);
    }
  }

  const effectIndex = allEffects.findIndex((e) => e.id === effect.id);

  return (
    <li style={{ display: "grid", gap: 4, border: "1px solid var(--vicut-chrome-line)", borderRadius: 6, padding: 8 }}>
      <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
        <code style={{ width: 100 }}>{def?.label ?? effect.type}</code>
        <input
          type="range"
          aria-label={`${def?.label ?? effect.type} amount`}
          min={min}
          max={max}
          step={step}
          value={effect.amount}
          style={{ flex: 1 }}
          onChange={(event) => {
            try {
              // Mission 38 — clamp slider value to valid range during preview
              const [minV, maxV] = EFFECT_SLIDERS[effect.type];
              const clamped = Math.min(maxV, Math.max(minV, Number(event.target.value)));
              editorStore.setEffectAmountPreview(trackId, clipId, effect.id, clamped);
              onChanged();
            } catch (error) {
              fail(error);
            }
          }}
          onPointerUp={(event) => commitAmount(Number((event.target as HTMLInputElement).value))}
          onBlur={(event) => commitAmount(Number((event.target as HTMLInputElement).value))}
        />
        <span style={{ fontSize: 12, width: 44 }}>{effect.amount}</span>
        <button type="button" aria-label="Move up" onClick={moveUp} title="Move up" disabled={effectIndex === 0}>▲</button>
        <button type="button" aria-label="Move down" onClick={moveDown} title="Move down" disabled={effectIndex === allEffects.length - 1}>▼</button>
        <button
          type="button"
          aria-label={`Remove ${def?.label ?? effect.type}`}
          onClick={() => {
            try {
              editorStore.removeEffect(trackId, clipId, effect.id);
              onChanged();
            } catch (error) {
              fail(error);
            }
          }}
        >
          ✕
        </button>
      </div>
      <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap", fontSize: 12 }}>
        <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
          Mix
          <input
            type="range"
            aria-label={`${def?.label ?? effect.type} mix`}
            min={0}
            max={1}
            step={0.05}
            value={effect.opacity ?? 1}
            style={{ width: 80 }}
            onChange={(event) => patch({ opacity: Number(event.target.value) })}
          />
        </label>
        {(effect.type === "tint" || effect.type === "chroma") && (
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Color
            <input
              type="color"
              aria-label={`${effect.type} color`}
              value={effect.params?.color ?? (effect.type === "tint" ? "#00ffcc" : "#00ff00")}
              onChange={(event) => patch({ params: { color: event.target.value } })}
            />
          </label>
        )}
        {effect.type === "chroma" && (
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Edge
            <input
              type="range"
              aria-label="Chroma edge softness"
              min={0}
              max={0.5}
              step={0.05}
              value={effect.params?.smooth ?? 0.15}
              style={{ width: 80 }}
              onChange={(event) => patch({ params: { smooth: Number(event.target.value) } })}
            />
          </label>
        )}
        {effect.type === "hsl" && (
          <>
            <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
              Sat
              <input
                type="range"
                aria-label="HSL saturation shift"
                min={-1}
                max={1}
                step={0.05}
                value={effect.params?.saturation ?? 0}
                style={{ width: 80 }}
                onChange={(event) => patch({ params: { saturation: Number(event.target.value) } })}
              />
            </label>
            <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
              Light
              <input
                type="range"
                aria-label="HSL lightness shift"
                min={-1}
                max={1}
                step={0.05}
                value={effect.params?.lightness ?? 0}
                style={{ width: 80 }}
                onChange={(event) => patch({ params: { lightness: Number(event.target.value) } })}
              />
            </label>
          </>
        )}
      </div>
      {effect.type === "curves" && <CurvesEditor effect={effect} onPatch={patch} />}
      {effect.type === "wheels" && <WheelsEditor effect={effect} onPatch={patch} />}
      {effect.type === "lut" && <LutEditor effect={effect} onPatch={patch} onNotice={onNotice} />}
      <MaskEditor effect={effect} onPatch={patch} />
    </li>
  );

  function moveUp() {
    try {
      // Move effect up in the stack by swapping with previous
      if (effectIndex > 0) {
        const newEffects = [...allEffects];
        [newEffects[effectIndex - 1], newEffects[effectIndex]] = [newEffects[effectIndex], newEffects[effectIndex - 1]];
        editorStore.replaceClipEffects(trackId, clipId, newEffects);
        onChanged();
      }
    } catch (error) {
      fail(error);
    }
  }

  function moveDown() {
    try {
      // Move effect down in the stack by swapping with next
      if (effectIndex < allEffects.length - 1) {
        const newEffects = [...allEffects];
        [newEffects[effectIndex], newEffects[effectIndex + 1]] = [newEffects[effectIndex + 1], newEffects[effectIndex]];
        editorStore.replaceClipEffects(trackId, clipId, newEffects);
        onChanged();
      }
    } catch (error) {
      fail(error);
    }
  }
}

function CurvesEditor({
  effect,
  onPatch,
}: {
  effect: Effect;
  onPatch: (patch: Parameters<typeof editorStore.patchEffect>[3]) => void;
}) {
  const [channel, setChannel] = useState<"master" | "r" | "g" | "b">("master");
  const points = effect.params?.curve?.[channel] ?? [];

  function setPoints(next: typeof points) {
    const curve = { ...(effect.params?.curve ?? {}) };
    if (next.length === 0) {
      const { [channel]: _dropped, ...rest } = curve;
      void _dropped;
      if (Object.keys(rest).length === 0) {
        onPatch({ params: { ...(effect.params ?? {}), curve: undefined as never } });
      } else {
        onPatch({ params: { curve: rest } });
      }
    } else {
      onPatch({ params: { curve: { ...curve, [channel]: next } } });
    }
  }

  return (
    <div style={{ display: "grid", gap: 4, fontSize: 12, marginTop: 8, paddingTop: 8, borderTop: "1px solid var(--vicut-chrome-line)" }}>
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
  );
}

function WheelsEditor({
  effect,
  onPatch,
}: {
  effect: Effect;
  onPatch: (patch: Parameters<typeof editorStore.patchEffect>[3]) => void;
}) {
  const wheels = effect.params?.wheels ?? {};
  const rows = ["lift", "gamma", "gain"] as const;
  const channels = [0, 1, 2] as const;
  const names = ["R", "G", "B"];

  return (
    <div style={{ display: "grid", gap: 4, fontSize: 12, marginTop: 8, paddingTop: 8, borderTop: "1px solid var(--vicut-chrome-line)" }}>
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
                  onPatch({ params: { wheels: next } });
                }}
              />
            </label>
          ))}
        </div>
      ))}
    </div>
  );
}

function LutEditor({
  effect,
  onPatch,
  onNotice,
}: {
  effect: Effect;
  onPatch: (patch: Parameters<typeof editorStore.patchEffect>[3]) => void;
  onNotice: (message: string) => void;
}) {
  return (
    <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap", fontSize: 12, marginTop: 8, paddingTop: 8, borderTop: "1px solid var(--vicut-chrome-line)" }}>
      <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
        Preset
        <select
          aria-label="LUT preset"
          value={effect.params?.lutPreset ?? "identity"}
          onChange={(event) => onPatch({ params: { lutPreset: event.target.value } })}
        >
          {LUT_PRESETS.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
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
                  onPatch({ params: { lut: { size: lut.size, table: lut.table, ...(lut.title ? { title: lut.title } : {}) } } });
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
        <button type="button" onClick={() => onPatch({ params: { lut: undefined } as never })}>
          Clear custom
        </button>
      ) : null}
      <span style={{ opacity: 0.6 }}>{effect.params?.lut ? `custom ${effect.params.lut.size}³` : "preset"}</span>
    </div>
  );
}

function MaskEditor({
  effect,
  onPatch,
}: {
  effect: Effect;
  onPatch: (patch: Parameters<typeof editorStore.patchEffect>[3]) => void;
}) {
  const mask = effect.mask;

  return (
    <details style={{ fontSize: 12, marginTop: 8 }}>
      <summary style={{ cursor: "pointer" }}>
        Mask{mask ? ` (${mask.kind} ${Math.round(mask.x * 100)}%,${Math.round(mask.y * 100)}%)` : " (off)"}
      </summary>
      <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap", marginTop: 4 }}>
        {!mask ? (
          <button type="button" onClick={() => onPatch({ mask: { kind: "ellipse", x: 0.25, y: 0.25, w: 0.5, h: 0.5, feather: 0.1 } })}>
            + Ellipse
          </button>
        ) : null}
        {!mask ? (
          <button type="button" onClick={() => onPatch({ mask: { kind: "rect", x: 0.25, y: 0.25, w: 0.5, h: 0.5, feather: 0.1 } })}>
            + Rect
          </button>
        ) : null}
        {mask ? (
          <>
            <select
              aria-label="Mask shape"
              value={mask.kind}
              onChange={(e) => onPatch({ mask: { ...mask, kind: e.target.value as "ellipse" | "rect" } })}
            >
              <option value="ellipse">ellipse</option>
              <option value="rect">rect</option>
            </select>
            {(
              [
                ["x", "X"],
                ["y", "Y"],
                ["w", "W"],
                ["h", "H"],
                ["feather", "Feather"],
              ] as const
            ).map(([field, label]) => (
              <label key={field} style={{ display: "flex", gap: 4, alignItems: "center" }}>
                {label}
                <input
                  type="number"
                  aria-label={`Mask ${label}`}
                  min={0}
                  max={1}
                  step={0.05}
                  value={mask[field as keyof typeof mask] as number}
                  style={{ width: 60 }}
                  onChange={(e) => {
                    const v = Number(e.target.value);
                    if (Number.isFinite(v)) onPatch({ mask: { ...mask, [field]: v } });
                  }}
                />
              </label>
            ))}
            <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
              <input
                type="checkbox"
                checked={mask.invert === true}
                onChange={(e) => onPatch({ mask: { ...mask, invert: e.target.checked } })}
              />
              Invert
            </label>
            <button type="button" onClick={() => onPatch({ mask: null })}>Clear</button>
          </>
        ) : null}
      </div>
    </details>
  );
}