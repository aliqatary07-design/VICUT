import { useState } from "react";
import {
  editorStore,
  findTrack,
  normalizationGainDb,
  readAssetBytes,
  secondsToTicks,
  ticksToSeconds,
  type AudioFx,
  type Clip,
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

export function AudioPanel({ onNotice }: { onNotice: (message: string) => void }) {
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

  const [targetDb, setTargetDb] = useState("-1");
  const [busy, setBusy] = useState(false);

  function fail(error: unknown) {
    onNotice(error instanceof Error ? error.message : "Audio update failed");
  }

  function patchAudioFx(trackId: string, clipId: string, patch: Partial<AudioFx>) {
    try {
      editorStore.patchAudioFx(trackId, clipId, patch);
    } catch (error) {
      fail(error);
    }
  }

  if (!selected) {
    return (
      <section aria-label="Audio panel" className="p-2">
        <p style={{ opacity: 0.6, fontSize: 12 }}>Select an audio clip on the timeline to edit audio.</p>
      </section>
    );
  }

  const { clip, trackId } = selected;
  const fx = clip.audioFx ?? {};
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
        patchAudioFx(trackId, clip.id, { normGainDb: Math.round(gain * 100) / 100 });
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
    <section aria-label="Audio panel" className="p-2">
      <div style={{ display: "flex", gap: 6, alignItems: "center", marginBottom: 8 }}>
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
            Clear chain
          </button>
        ) : null}
      </div>

      <div style={{ display: "grid", gap: 4, marginBottom: 8 }}>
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

      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", marginBottom: 8 }}>
        <NumberField label="EQ low dB" value={eq.lowDb} step={0.5} min={-15} max={15} onCommit={(v) => patchAudioFx(trackId, clip.id, { eq: { ...eq, lowDb: v } })} />
        <NumberField label="EQ mid dB" value={eq.midDb} step={0.5} min={-15} max={15} onCommit={(v) => patchAudioFx(trackId, clip.id, { eq: { ...eq, midDb: v } })} />
        <NumberField label="EQ high dB" value={eq.highDb} step={0.5} min={-15} max={15} onCommit={(v) => patchAudioFx(trackId, clip.id, { eq: { ...eq, highDb: v } })} />
      </div>

      <details style={{ fontSize: 12, marginBottom: 8 }}>
        <summary style={{ cursor: "pointer" }}>Compressor{comp ? " (on)" : " (off)"}</summary>
        {!comp ? (
          <button
            type="button"
            onClick={() => patchAudioFx(trackId, clip.id, { comp: { thresholdDb: -18, ratio: 3, attackMs: 10, releaseMs: 120 } })}
            style={{ marginTop: 4 }}
          >
            + Enable (−18 dB / 3:1)
          </button>
        ) : (
          <div style={{ display: "flex", gap: 8, flexWrap: "wrap", marginTop: 4 }}>
            <NumberField label="Thr dB" value={comp.thresholdDb} step={1} min={-60} max={0} onCommit={(v) => patchAudioFx(trackId, clip.id, { comp: { ...comp, thresholdDb: v } })} />
            <NumberField label="Ratio" value={comp.ratio} step={0.5} min={1} max={20} onCommit={(v) => patchAudioFx(trackId, clip.id, { comp: { ...comp, ratio: v } })} />
            <NumberField label="Atk ms" value={comp.attackMs} step={1} min={0} max={500} onCommit={(v) => patchAudioFx(trackId, clip.id, { comp: { ...comp, attackMs: v } })} />
            <NumberField label="Rel ms" value={comp.releaseMs} step={10} min={1} max={5000} onCommit={(v) => patchAudioFx(trackId, clip.id, { comp: { ...comp, releaseMs: v } })} />
            <NumberField label="Knee dB" value={comp.kneeDb ?? 0} step={1} min={0} max={24} onCommit={(v) => patchAudioFx(trackId, clip.id, { comp: { ...comp, kneeDb: v } })} />
            <NumberField label="Makeup dB" value={comp.makeupDb ?? 0} step={0.5} min={-24} max={24} onCommit={(v) => patchAudioFx(trackId, clip.id, { comp: { ...comp, makeupDb: v } })} />
            <button type="button" onClick={() => patchAudioFx(trackId, clip.id, { comp: undefined as unknown as AudioFx["comp"] })}>Disable</button>
          </div>
        )}
      </details>

      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center", marginBottom: 8 }}>
        <NumberField
          label="Pitch st"
          value={fx.pitchSt ?? 0}
          step={0.5}
          min={-12}
          max={12}
          onCommit={(v) =>
            patchAudioFx(
              trackId,
              clip.id,
              v === 0 ? { pitchSt: undefined as unknown as number } : { pitchSt: v },
            )
          }
        />
        <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
          <input
            type="checkbox"
            checked={gate !== undefined}
            onChange={(e) =>
              patchAudioFx(
                trackId,
                clip.id,
                e.target.checked ? { gate: { thresholdDb: -40 } } : { gate: undefined as unknown as AudioFx["gate"] },
              )
            }
          />
          Noise gate
        </label>
        {gate ? (
          <NumberField label="Gate thr dB" value={gate.thresholdDb} step={1} min={-80} max={0} onCommit={(v) => patchAudioFx(trackId, clip.id, { gate: { ...gate, thresholdDb: v } })} />
        ) : null}
      </div>

      <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap", marginBottom: 8 }}>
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
          <button type="button" onClick={() => patchAudioFx(trackId, clip.id, { normGainDb: undefined as unknown as number })}>
            Clear norm
          </button>
        ) : null}
      </div>

      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center", marginBottom: 8, paddingTop: 8, borderTop: "1px solid var(--vicut-chrome-line)" }}>
        <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
          <input
            type="checkbox"
            checked={findTrack(project.tracks, trackId)?.muted === true}
            onChange={(e) => {
              try {
                editorStore.setTrackFlags(trackId, { muted: e.target.checked });
              } catch (error) {
                fail(error);
              }
            }}
          />
          Mute (track)
        </label>
        <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 13 }}>
          <input
            type="checkbox"
            checked={findTrack(project.tracks, trackId)?.solo === true}
            onChange={(e) => {
              try {
                editorStore.setTrackFlags(trackId, { solo: e.target.checked });
              } catch (error) {
                fail(error);
              }
            }}
          />
          Solo (track)
        </label>
      </div>

      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center", paddingTop: 8, borderTop: "1px solid var(--vicut-chrome-line)" }}>
        <NumberField
          label="Fade in (s)"
          value={Number(ticksToSeconds(clip.fadeInTicks ?? 0).toFixed(3))}
          step={0.1}
          min={0}
          onCommit={(v) => {
            try {
              editorStore.updateClipPatch(trackId, clip.id, { fadeInTicks: secondsToTicks(Math.max(0, v)) });
            } catch (error) {
              fail(error);
            }
          }}
        />
        <NumberField
          label="Fade out (s)"
          value={Number(ticksToSeconds(clip.fadeOutTicks ?? 0).toFixed(3))}
          step={0.1}
          min={0}
          onCommit={(v) => {
            try {
              editorStore.updateClipPatch(trackId, clip.id, { fadeOutTicks: secondsToTicks(Math.max(0, v)) });
            } catch (error) {
              fail(error);
            }
          }}
        />
        <NumberField
          label="Volume"
          value={clip.volume}
          step={0.1}
          min={0}
          max={2}
          onCommit={(v) => {
            try {
              editorStore.updateClipPatch(trackId, clip.id, { volume: v });
            } catch (error) {
              fail(error);
            }
          }}
        />
        <NumberField
          label="Speed"
          value={clip.speed}
          step={0.25}
          min={0.1}
          onCommit={(v) => {
            try {
              editorStore.updateClipPatch(trackId, clip.id, { speed: v });
            } catch (error) {
              fail(error);
            }
          }}
        />
      </div>

      <p style={{ opacity: 0.6, fontSize: 11, margin: 0 }}>
        Envelope multiplies volume (fades apply too); pitch is varispeed; the gate follows
        decoded audio in preview and export alike. Track-level mute/solo in the timeline.
      </p>
    </section>
  );
}