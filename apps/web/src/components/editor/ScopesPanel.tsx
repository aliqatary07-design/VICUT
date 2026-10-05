import { useCallback, useEffect, useRef, useState } from "react";
import {
  buildRenderPlan,
  computeHistogram,
  computeVectorscope,
  computeWaveform,
  paintCompositedFrame,
  renderColorBars,
  resolveRenderFrame,
  type Histogram,
  type Vectorscope,
  type Waveform,
} from "#/lib/editor/index.ts";
import { createBinPaintResolver } from "./ExportMp4Panel.tsx";
import { useBinState, useDocState, useTransportState } from "./useEditor.ts";

const SCOPE_W = 248;
const SCOPE_H = 120;

/**
 * Mission 19 — read-only scopes (waveform / histogram / vectorscope).
 * Sources: the graded timeline frame (rendered offscreen through the exact
 * export painter, so scopes agree with export by construction) or synthetic
 * color bars (reference + timeline-empty fallback). Analysis runs on paused
 * seeks and on demand — never during playback, never mutating the doc.
 */
export function ScopesPanel({ onNotice }: { onNotice: (message: string) => void }) {
  const { project } = useDocState();
  const { playhead, playing } = useTransportState();
  const { assets } = useBinState();
  const [source, setSource] = useState<"frame" | "bars">("frame");
  const [status, setStatus] = useState("—");
  const waveRef = useRef<HTMLCanvasElement | null>(null);
  const histRef = useRef<HTMLCanvasElement | null>(null);
  const vecRef = useRef<HTMLCanvasElement | null>(null);
  const offscreenRef = useRef<HTMLCanvasElement | null>(null);
  const runId = useRef(0);

  const analyze = useCallback(async () => {
    const id = ++runId.current;
    try {
      let bytes: Uint8ClampedArray;
      let w: number;
      let h: number;
      if (source === "bars" || !project) {
        const bars = renderColorBars(140, 100);
        bytes = bars.data;
        w = bars.width;
        h = bars.height;
        if (id === runId.current) setStatus(source === "bars" ? "color bars (reference)" : "color bars (empty timeline)");
      } else {
        if (typeof document === "undefined") return;
        const plan = buildRenderPlan(project);
        const frame = resolveRenderFrame(plan, Math.round(playhead));
        const outW = 320;
        const outH = Math.max(2, Math.round((outW * plan.height) / Math.max(1, plan.width)));
        let canvas = offscreenRef.current;
        if (!canvas) {
          canvas = document.createElement("canvas");
          offscreenRef.current = canvas;
        }
        canvas.width = outW;
        canvas.height = outH;
        const ctx = canvas.getContext("2d", { willReadFrequently: true });
        if (!ctx) {
          onNotice("Scopes unavailable: no 2d canvas");
          return;
        }
        await paintCompositedFrame(ctx, frame, plan, outW, outH, createBinPaintResolver(assets));
        if (id !== runId.current) return;
        const pixels = ctx.getImageData(0, 0, outW, outH);
        bytes = new Uint8ClampedArray(pixels.data.buffer.slice(0));
        w = outW;
        h = outH;
        setStatus(`frame @ ${(playhead / 120_000).toFixed(2)}s · ${frame.layers.length} layer(s)`);
      }
      if (id !== runId.current) return;
      paintWaveform(waveRef.current, computeWaveform(bytes, w, h));
      paintHistogram(histRef.current, computeHistogram(bytes, w, h));
      paintVectorscope(vecRef.current, computeVectorscope(bytes, w, h));
    } catch (error) {
      if (id === runId.current) {
        onNotice(error instanceof Error ? error.message : "Scope analysis failed");
        setStatus("analysis failed");
      }
    }
  }, [source, project, playhead, assets, onNotice]);

  // Paused seeks re-analyze; playback holds the last result (seeking video
  // per tick would thrash the decoders).
  useEffect(() => {
    if (playing && source === "frame") return;
    void analyze();
  }, [analyze, playing, source]);

  if (typeof document === "undefined") return null;

  return (
    <section aria-label="Scopes" className="rounded-md border border-[var(--vicut-chrome-line)] p-2">
      <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
        <h2 style={{ margin: 0 }}>Scopes</h2>
        <span style={{ flex: 1 }} />
        <select aria-label="Scope source" value={source} onChange={(e) => setSource(e.target.value as "frame" | "bars")}>
          <option value="frame">Timeline frame</option>
          <option value="bars">Color bars</option>
        </select>
        <button type="button" onClick={() => void analyze()}>
          Analyze
        </button>
      </div>
      <p style={{ opacity: 0.6, fontSize: 12, margin: "4px 0 8px" }}>{status} · read-only</p>
      <div style={{ display: "grid", gap: 8 }}>
        <figure style={{ margin: 0 }}>
          <figcaption style={{ fontSize: 12 }}>Waveform (luma)</figcaption>
          <canvas ref={waveRef} width={SCOPE_W} height={SCOPE_H} style={{ width: "100%", background: "#000" }} />
        </figure>
        <figure style={{ margin: 0 }}>
          <figcaption style={{ fontSize: 12 }}>Histogram (RGB)</figcaption>
          <canvas ref={histRef} width={SCOPE_W} height={SCOPE_H} style={{ width: "100%", background: "#000" }} />
        </figure>
        <figure style={{ margin: 0 }}>
          <figcaption style={{ fontSize: 12 }}>Vectorscope (chroma)</figcaption>
          <canvas ref={vecRef} width={SCOPE_W} height={SCOPE_H} style={{ width: "100%", background: "#000" }} />
        </figure>
      </div>
    </section>
  );
}

function paintWaveform(canvas: HTMLCanvasElement | null, wave: Waveform): void {
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  const { width: W, height: H } = canvas;
  ctx.fillStyle = "#000";
  ctx.fillRect(0, 0, W, H);
  ctx.fillStyle = "#4ade80";
  for (let c = 0; c < wave.columns; c++) {
    const x0 = Math.floor((c / wave.columns) * W);
    const x1 = Math.max(x0 + 1, Math.floor(((c + 1) / wave.columns) * W));
    const yTop = H - 1 - Math.round((wave.max[c] / 255) * (H - 1));
    const yBot = H - 1 - Math.round((wave.min[c] / 255) * (H - 1));
    ctx.fillRect(x0, yTop, x1 - x0, Math.max(1, yBot - yTop + 1));
  }
}

function paintHistogram(canvas: HTMLCanvasElement | null, hist: Histogram): void {
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  const { width: W, height: H } = canvas;
  ctx.fillStyle = "#000";
  ctx.fillRect(0, 0, W, H);
  const peak = Math.max(1, ...hist.r, ...hist.g, ...hist.b);
  const series: Array<{ bins: number[]; color: string }> = [
    { bins: hist.r, color: "rgba(248,113,113,0.85)" },
    { bins: hist.g, color: "rgba(74,222,128,0.85)" },
    { bins: hist.b, color: "rgba(96,165,250,0.85)" },
  ];
  for (const { bins, color } of series) {
    ctx.fillStyle = color;
    for (let v = 0; v < 256; v++) {
      const bar = Math.round((bins[v] / peak) * (H - 1));
      if (bar <= 0) continue;
      const x = Math.floor((v / 256) * W);
      ctx.fillRect(x, H - bar, Math.max(1, Math.ceil(W / 256)), bar);
    }
  }
}

function paintVectorscope(canvas: HTMLCanvasElement | null, vec: Vectorscope): void {
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  const { width: W, height: H } = canvas;
  ctx.fillStyle = "#000";
  ctx.fillRect(0, 0, W, H);
  // Graticule: center cross + rim.
  ctx.strokeStyle = "rgba(255,255,255,0.25)";
  ctx.beginPath();
  ctx.moveTo(W / 2, 0);
  ctx.lineTo(W / 2, H);
  ctx.moveTo(0, H / 2);
  ctx.lineTo(W, H / 2);
  ctx.stroke();
  ctx.beginPath();
  ctx.arc(W / 2, H / 2, Math.min(W, H) / 2 - 2, 0, Math.PI * 2);
  ctx.stroke();
  let peak = 1;
  for (const n of vec.cells) if (n > peak) peak = n;
  const gain = 255 / Math.log1p(peak);
  const img = ctx.getImageData(0, 0, W, H);
  for (let cy = 0; cy < vec.size; cy++) {
    for (let cx = 0; cx < vec.size; cx++) {
      const n = vec.cells[cy * vec.size + cx];
      if (n <= 0) continue;
      const v = Math.round(Math.log1p(n) * gain);
      const px = Math.min(W - 1, Math.floor((cx / vec.size) * W));
      const py = Math.min(H - 1, Math.floor((cy / vec.size) * H));
      const o = (py * W + px) * 4;
      img.data[o] = Math.max(img.data[o], v);
      img.data[o + 1] = Math.max(img.data[o + 1], v);
      img.data[o + 2] = Math.max(img.data[o + 2], v);
      img.data[o + 3] = 255;
    }
  }
  ctx.putImageData(img, 0, 0);
}
