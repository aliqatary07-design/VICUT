import { useRef, useState } from "react";
import {
  captionToCss,
  cuesAt,
  DEFAULT_CAPTION_STYLE,
  editorStore,
  getCaptions,
  parseSRT,
  parseVTT,
  resolveCaptionStyle,
  secondsToTicks,
  serializeSRT,
  serializeVTT,
  TEXT_FONTS,
  ticksToSeconds,
  type CaptionStyle,
} from "#/lib/editor/index.ts";
import { useDocState, useTransportState } from "./useEditor.ts";

/** Mission 21 — subtitle cues: list, add at playhead, edit timing + text, style, import/export. */
export function CaptionsPanel({ onNotice }: { onNotice: (message: string) => void }) {
  const state = useDocState();
  const { playhead } = useTransportState();
  const project = state.project;
  const [draft, setDraft] = useState("New caption");
  const fileRef = useRef<HTMLInputElement>(null);
  if (!project) return null;

  const captions = getCaptions(project);
  const live = cuesAt(captions, playhead);
  const style = resolveCaptionStyle(project.captionStyle);
  const css = captionToCss(style);

  function fail(error: unknown) {
    onNotice(error instanceof Error ? error.message : "Caption update failed");
  }

  function download(filename: string, text: string) {
    const blob = new Blob([text], { type: "text/plain" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = filename;
    a.click();
    URL.revokeObjectURL(url);
  }

  function setStyle(patch: Partial<CaptionStyle>) {
    try {
      editorStore.setCaptionStyle({ ...style, ...patch });
      onNotice("Caption style updated");
    } catch (error) {
      fail(error);
    }
  }

  return (
    <section aria-label="Captions" className="rounded-md border border-[var(--vicut-chrome-line)] p-2">
      <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
        <h2 style={{ margin: 0 }}>Captions</h2>
        <span style={{ opacity: 0.6, fontSize: 12 }}>{captions.length} cues</span>
        <span style={{ flex: 1 }} />
        <button
          type="button"
          onClick={() => {
            try {
              const id = editorStore.addCaption(draft || "New caption", playhead, playhead + secondsToTicks(2));
              onNotice(`Cue added (${id.slice(0, 12)}…)`);
            } catch (error) {
              fail(error);
            }
          }}
        >
          + At playhead (2s)
        </button>
        <label className="cursor-pointer rounded border border-[var(--vicut-chrome-line-strong)] bg-[var(--vicut-panel-raised)] px-2 py-1 text-[11px]">
          Import .srt/.vtt
          <input
            ref={fileRef}
            type="file"
            accept=".srt,.vtt,text/plain"
            hidden
            onChange={(event) => {
              const file = event.target.files?.[0];
              if (!file) return;
              void file
                .text()
                .then((text) => {
                  // Extension hint first, content sniff fallback (VTT needs
                  // the WEBVTT header; otherwise try SRT).
                  const lower = file.name.toLowerCase();
                  let cues;
                  if (lower.endsWith(".vtt")) {
                    cues = parseVTT(text);
                  } else if (lower.endsWith(".srt")) {
                    cues = parseSRT(text);
                  } else {
                    cues = text.trimStart().startsWith("WEBVTT") || text.charCodeAt(0) === 0xfeff
                      ? parseVTT(text)
                      : parseSRT(text);
                  }
                  editorStore.importCaptions(cues);
                  onNotice(`Imported ${cues.length} cues`);
                })
                .catch((error: unknown) => fail(error))
                .finally(() => {
                  if (fileRef.current) fileRef.current.value = "";
                });
            }}
          />
        </label>
        {captions.length > 0 ? (
          <>
            <button
              type="button"
              onClick={() => {
                download(`${project.name.replace(/\s+/g, "-").toLowerCase()}.srt`, serializeSRT(captions));
                onNotice("Exported .srt");
              }}
            >
              Export .srt
            </button>
            <button
              type="button"
              onClick={() => {
                download(`${project.name.replace(/\s+/g, "-").toLowerCase()}.vtt`, serializeVTT(captions));
                onNotice("Exported .vtt");
              }}
            >
              Export .vtt
            </button>
          </>
        ) : null}
      </div>

      <div style={{ display: "flex", gap: 6, marginTop: 8 }}>
        <input
          type="text"
          aria-label="New cue text"
          value={draft}
          style={{ flex: 1 }}
          onChange={(e) => setDraft(e.target.value)}
        />
      </div>

      {live.length > 0 ? (
        <p style={{ background: css.background as string, color: css.color, padding: "4px 8px", fontFamily: css.fontFamily }}>
          ▶ {live.map((c) => c.text).join(" / ")}
        </p>
      ) : null}

      {captions.length === 0 ? (
        <p style={{ opacity: 0.6 }}>No cues — add one at the playhead or import a file.</p>
      ) : (
        <ul style={{ listStyle: "none", margin: "8px 0 0", padding: 0, display: "grid", gap: 6, maxHeight: 260, overflowY: "auto" }}>
          {captions.map((cue) => (
            <li
              key={cue.id}
              style={{
                display: "grid",
                gap: 4,
                border: playhead >= cue.start && playhead < cue.end ? "2px solid #2563eb" : "1px solid #eee",
                padding: 6,
              }}
            >
              <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                <button
                  type="button"
                  title="Seek to cue"
                  onClick={() => editorStore.setPlayhead(cue.start)}
                >
                  {ticksToSeconds(cue.start).toFixed(2)}s → {ticksToSeconds(cue.end).toFixed(2)}s
                </button>
                <span style={{ flex: 1 }} />
                <button
                  type="button"
                  aria-label="Delete cue"
                  onClick={() => {
                    try {
                      editorStore.removeCaption(cue.id);
                    } catch (error) {
                      fail(error);
                    }
                  }}
                >
                  ✕
                </button>
              </div>
              <input
                type="text"
                aria-label="Cue text"
                defaultValue={cue.text}
                // MISSION 38 — stable key preserves focus across commits.
                // The old key included cue.text/start so every keystroke-commit
                // remounted the input and dropped focus/keyboard state.
                key={cue.id}
                style={{ width: "100%" }}
                onBlur={(event) => {
                  if (event.target.value === cue.text) return;
                  try {
                    editorStore.updateCaption(cue.id, { text: event.target.value });
                  } catch (error) {
                    fail(error);
                  }
                }}
                onKeyDown={(event) => {
                  // MISSION 38 — Enter commits (blur), Escape reverts.
                  if (event.key === "Enter") (event.target as HTMLInputElement).blur();
                  if (event.key === "Escape") {
                    (event.target as HTMLInputElement).value = cue.text;
                    (event.target as HTMLInputElement).blur();
                  }
                }}
              />
              <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
                <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 12 }}>
                  Start (s)
                  <input
                    type="number"
                    aria-label={`Cue ${cue.id} start seconds`}
                    defaultValue={Number(ticksToSeconds(cue.start).toFixed(3))}
                    key={`s:${cue.id}`}
                    step={0.1}
                    min={0}
                    style={{ width: 80 }}
                    onBlur={(event) => {
                      const v = Number(event.target.value);
                      if (!Number.isFinite(v)) return;
                      if (secondsToTicks(v) === cue.start) return;
                      try {
                        editorStore.updateCaption(cue.id, { start: secondsToTicks(v) });
                        onNotice(`Cue start → ${v}s`);
                      } catch (error) {
                        fail(error);
                      }
                    }}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") (event.target as HTMLInputElement).blur();
                      if (event.key === "Escape") {
                        (event.target as HTMLInputElement).value = String(Number(ticksToSeconds(cue.start).toFixed(3)));
                        (event.target as HTMLInputElement).blur();
                      }
                    }}
                  />
                </label>
                <label style={{ display: "flex", gap: 4, alignItems: "center", fontSize: 12 }}>
                  End (s)
                  <input
                    type="number"
                    aria-label={`Cue ${cue.id} end seconds`}
                    defaultValue={Number(ticksToSeconds(cue.end).toFixed(3))}
                    key={`e:${cue.id}`}
                    step={0.1}
                    min={0}
                    style={{ width: 80 }}
                    onBlur={(event) => {
                      const v = Number(event.target.value);
                      if (!Number.isFinite(v)) return;
                      if (secondsToTicks(v) === cue.end) return;
                      try {
                        editorStore.updateCaption(cue.id, { end: secondsToTicks(v) });
                        onNotice(`Cue end → ${v}s`);
                      } catch (error) {
                        fail(error);
                      }
                    }}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") (event.target as HTMLInputElement).blur();
                      if (event.key === "Escape") {
                        (event.target as HTMLInputElement).value = String(Number(ticksToSeconds(cue.end).toFixed(3)));
                        (event.target as HTMLInputElement).blur();
                      }
                    }}
                  />
                </label>
              </div>
            </li>
          ))}
        </ul>
      )}

      <details className="mt-2 border-t border-[var(--vicut-chrome-line)] pt-2">
        <summary style={{ cursor: "pointer", fontSize: 12 }}>Caption style (burn-in)</summary>
        <div style={{ display: "flex", gap: 8, flexWrap: "wrap", marginTop: 8, fontSize: 13 }}>
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Font
            <select
              aria-label="Caption font"
              value={style.fontFamily}
              onChange={(e) => setStyle({ fontFamily: e.target.value })}
            >
              {TEXT_FONTS.map((f) => (
                <option key={f} value={f}>{f}</option>
              ))}
              {!TEXT_FONTS.includes(style.fontFamily) ? (
                <option value={style.fontFamily}>{style.fontFamily} (custom)</option>
              ) : null}
            </select>
          </label>
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Size
            <input
              type="number"
              aria-label="Caption size"
              value={style.fontSizePx}
              min={8}
              max={500}
              step={1}
              style={{ width: 64 }}
              onChange={(e) => {
                const v = Number(e.target.value);
                if (Number.isFinite(v)) {
                  try {
                    editorStore.setCaptionStyle({ ...style, fontSizePx: Math.min(500, Math.max(8, Math.round(v))) });
                  } catch (error) {
                    fail(error);
                  }
                }
              }}
            />
          </label>
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Weight
            <select
              aria-label="Caption weight"
              value={style.fontWeight}
              onChange={(e) => setStyle({ fontWeight: Number(e.target.value) })}
            >
              {[100, 300, 400, 500, 600, 700, 900].map((w) => (
                <option key={w} value={w}>{w}</option>
              ))}
            </select>
          </label>
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Align
            <select
              aria-label="Caption align"
              value={style.align}
              onChange={(e) => setStyle({ align: e.target.value as CaptionStyle["align"] })}
            >
              <option value="left">left</option>
              <option value="center">center</option>
              <option value="right">right</option>
            </select>
          </label>
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Placement
            <select
              aria-label="Caption placement"
              value={style.placement}
              onChange={(e) => setStyle({ placement: e.target.value as CaptionStyle["placement"] })}
            >
              <option value="bottom">bottom</option>
              <option value="top">top</option>
            </select>
          </label>
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Text
            <input
              type="color"
              aria-label="Caption text color"
              value={style.color}
              onChange={(e) => setStyle({ color: e.target.value })}
            />
          </label>
          <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
            Bg
            <input
              type="color"
              aria-label="Caption background color"
              value={style.backgroundColor}
              onChange={(e) => setStyle({ backgroundColor: e.target.value })}
            />
          </label>
          <button
            type="button"
            title="Reset to defaults"
            onClick={() => {
              try {
                editorStore.setCaptionStyle({ ...DEFAULT_CAPTION_STYLE });
                onNotice("Caption style reset");
              } catch (error) {
                fail(error);
              }
            }}
          >
            Reset
          </button>
        </div>
        <p style={{ opacity: 0.6, fontSize: 11, margin: "4px 0 0" }}>
          Same style burns into preview + export. Tags like &lt;i&gt; in imported files strip to plain text.
        </p>
      </details>
    </section>
  );
}
