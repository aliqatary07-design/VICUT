/**
 * Mission 15 — real-pixel compositing painter.
 *
 * Paints a `RenderedFrame` with actual decoded media, mirroring the DOM
 * preview (`PreviewPanel` + `compositor.ts`) pixel-for-pixel in intent:
 *   - background fill (color / gradient / dark default),
 *   - layers bottom → top, each contain-fit, translated by (x, y),
 *     scaled about its center, `globalAlpha = opacity`, `ctx.filter`,
 *   - clips without media resolve to cards (missing → warning card,
 *     hand-made → label card with the same source-time/speed line),
 *   - live captions as a bottom-centered pill (same text + placement).
 *
 * Mission 18 — transitions ride the same baking as preview
 * (`adjustLayerForTransition` in `transitions.ts`): dissolve/fade/slide/zoom
 * arrive pre-baked as opacity/offsets/scales, so they need no painter
 * branches. Wipe clips to the incoming reveal rect (canvas fractions, same
 * as preview `clip-path`) and blur applies `ctx.filter = blur()` (same px
 * preview uses in CSS, scaled to the output canvas).
 *
 * Media bytes stay behind `PaintSourceResolver` (browser wiring creates
 * seeked `<video>` frames / decoded bitmaps; Node tests inject fakes), so
 * this module never touches the network, the bin, or encoder APIs.
 */
import { fitContain } from "./compositor.ts";
import type { RenderPlan } from "./export.ts";
import { grainSeedFor, runFxPipeline } from "./fx-pipeline.ts";
import {
  canvasFontString,
  resolveTextStyle,
  wrapLines,
  type CaptionStyle,
  type TextStyle,
} from "./text.ts";
import { ticksToSeconds } from "./time.ts";
import type { BlendMode, MediaTicks } from "./types.ts";
import type { RenderedFrame, RenderedLayer } from "./renderer.ts";

export interface PaintElement {
  kind: "video" | "image";
  /** Drawable source (video element, bitmap, image — backend's choice). */
  element: CanvasImageSource;
  /** Intrinsic media dimensions (contain-fit input). */
  width: number;
  height: number;
}

export interface PaintSourceResolver {
  /**
   * Resolve a drawable for `assetId` at `sourceTicks` (video backends seek
   * here first). Returns null when the bytes are unavailable — the painter
   * then falls back to the missing-media card, exactly like preview.
   */
  getSource(assetId: string, sourceTicks: MediaTicks): Promise<PaintElement | null>;
}

export interface PaintedLayerReport {
  clipId: string;
  painted: "video" | "image" | "card-missing" | "card-text" | "text";
}

export interface PaintReport {
  layers: PaintedLayerReport[];
  captions: number;
}

/** Minimal scratch-canvas surface (structural: real canvases satisfy it). */
export interface ScratchCanvasLike {
  canvas: { width: number; height: number };
  ctx: {
    drawImage(
      element: CanvasImageSource,
      dx: number,
      dy: number,
      dw: number,
      dh: number,
    ): void;
    getImageData(
      x: number,
      y: number,
      w: number,
      h: number,
    ): { data: Uint8ClampedArray; width: number; height: number };
    putImageData(image: { data: Uint8ClampedArray }, x: number, y: number): void;
  };
}

export type ScratchFactory = (w: number, h: number) => ScratchCanvasLike;

function defaultScratchFactory(w: number, h: number): ScratchCanvasLike {
  if (typeof document === "undefined") {
    throw new Error("pixel effects need a browser canvas (inject a scratch factory in Node)");
  }
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(w));
  canvas.height = Math.max(1, Math.round(h));
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) throw new Error("2d canvas unavailable");
  return { canvas, ctx };
}

export interface PaintOptions {
  /** Scratch-canvas source (defaults to document canvases; fakes in Node). */
  scratch?: ScratchFactory;
}

/** Canvas composite-op per layer blend mode (spec values). */
export function blendToCompositeOperation(blend: BlendMode): GlobalCompositeOperation {
  return blend === "normal" ? "source-over" : blend;
}

export function paintPlanBackground(
  ctx: CanvasRenderingContext2D,
  outW: number,
  outH: number,
  plan: RenderPlan,
): void {
  const background = plan.background;
  if (background?.kind === "color") {
    ctx.fillStyle = background.color;
    ctx.fillRect(0, 0, outW, outH);
    return;
  }
  if (background?.kind === "gradient") {
    const angle = ((background.angle ?? 135) * Math.PI) / 180;
    const gradient = ctx.createLinearGradient(
      outW / 2 - (Math.cos(angle) * outW) / 2,
      outH / 2 - (Math.sin(angle) * outH) / 2,
      outW / 2 + (Math.cos(angle) * outW) / 2,
      outH / 2 + (Math.sin(angle) * outH) / 2,
    );
    gradient.addColorStop(0, background.from);
    gradient.addColorStop(1, background.to);
    ctx.fillStyle = gradient;
    ctx.fillRect(0, 0, outW, outH);
    return;
  }
  ctx.fillStyle = "#111";
  ctx.fillRect(0, 0, outW, outH);
}

function paintCard(
  ctx: CanvasRenderingContext2D,
  outW: number,
  outH: number,
  title: string,
  sub: string,
): void {  const titleSize = Math.max(16, Math.round(outW / 16));
  ctx.save();
  try {
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillStyle = "rgba(255,255,255,0.92)";
    ctx.font = `600 ${titleSize}px system-ui, sans-serif`;
    ctx.fillText(title.slice(0, 60), outW / 2, outH / 2 - titleSize * 0.4, outW * 0.9);
    ctx.fillStyle = "rgba(255,255,255,0.6)";
    ctx.font = `400 ${Math.max(12, Math.round(outW / 40))}px system-ui, sans-serif`;
    ctx.fillText(sub.slice(0, 80), outW / 2, outH / 2 + titleSize * 0.7, outW * 0.9);
  } finally {
    ctx.restore();
  }
}

/**
 * Mission 21 — styled caption burn-in. Same inputs as the DOM preview
 * (`captionToCss`): resolved `frame.captionStyle`, placement top/bottom,
 * background pill with opacity, stroke/shadow, wrapping to 90% width.
 * Preview/export parity is structural (same style object, same text).
 */
export function paintStyledCaptions(
  ctx: CanvasRenderingContext2D,
  outW: number,
  outH: number,
  frame: RenderedFrame,
): void {
  if (frame.captions.length === 0) return;
  const style: CaptionStyle = frame.captionStyle;
  const k = outW / Math.max(1, frame.width);
  const text = frame.captions.map((c) => c.text).join("\n").slice(0, 500);
  const fontPx = Math.max(8, style.fontSizePx * k);
  ctx.save();
  try {
    ctx.font = canvasFontString(style.fontFamily, style.fontWeight, style.fontSizePx, k);
    ctx.textBaseline = "middle";
    ctx.textAlign = style.align;
    const maxW = outW * 0.9;
    const lines = wrapLines(ctx, text, maxW).slice(0, 4);
    const lineH = fontPx * 1.3;
    const blockH = lines.length * lineH;
    const yCenter =
      style.placement === "top" ? outH * 0.08 + blockH / 2 : outH * 0.88;
    // Background pill (single rect behind the block, same rgba as preview).
    const widths = lines.map((l) => ctx.measureText(l).width);
    const widest = Math.min(maxW, Math.max(...widths, 0));
    const padX = 12 * k;
    const pillW = Math.min(maxW + padX * 2, widest + 24 * k);
    const r = parseInt(style.backgroundColor.slice(1, 3), 16);
    const g = parseInt(style.backgroundColor.slice(3, 5), 16);
    const b = parseInt(style.backgroundColor.slice(5, 7), 16);
    const alignX =
      style.align === "left" ? outW * 0.05 + pillW / 2 : style.align === "right" ? outW * 0.95 - pillW / 2 : outW / 2;
    ctx.fillStyle = `rgba(${r},${g},${b},${style.backgroundOpacity})`;
    const pillX = alignX - pillW / 2;
    const pillY = yCenter - blockH / 2 - 6 * k;
    const pillH = blockH + 12 * k;
    if (typeof ctx.roundRect === "function") {
      ctx.beginPath();
      ctx.roundRect(pillX, pillY, pillW, pillH, 4 * k);
      ctx.fill();
    } else {
      ctx.fillRect(pillX, pillY, pillW, pillH);
    }
    // Shadow (canvas shadow + CSS text-shadow agree on offsets/blur/color).
    if (style.shadow) {
      ctx.shadowColor = style.shadow.color;
      ctx.shadowBlur = style.shadow.blurPx * k;
      ctx.shadowOffsetX = style.shadow.offsetX * k;
      ctx.shadowOffsetY = style.shadow.offsetY * k;
    } else {
      ctx.shadowColor = "rgba(0,0,0,0.9)";
      ctx.shadowBlur = 4 * k;
      ctx.shadowOffsetX = 0;
      ctx.shadowOffsetY = 1 * k;
    }
    const baseX =
      style.align === "left" ? outW * 0.05 + 12 * k : style.align === "right" ? outW * 0.95 - 12 * k : outW / 2;
    lines.forEach((line, i) => {
      const y = yCenter - blockH / 2 + lineH * (i + 0.5);
      if (style.stroke && style.stroke.widthPx > 0) {
        ctx.lineWidth = Math.max(0.5, style.stroke.widthPx * k);
        ctx.strokeStyle = style.stroke.color;
        ctx.strokeText(line, baseX, y, maxW);
      }
      ctx.fillStyle = style.color;
      ctx.fillText(line, baseX, y, maxW);
    });
  } finally {
    ctx.restore();
  }
}

/** Legacy alias (pre-21 callers). */
function paintCaptions(
  ctx: CanvasRenderingContext2D,
  outW: number,
  outH: number,
  frame: RenderedFrame,
): void {
  paintStyledCaptions(ctx, outW, outH, frame);
}

/**
 * Mission 21 — styled text-layer burn-in. Same inputs as the DOM preview
 * (`textToCss` + positioning): `position` fractions + motion offsets,
 * `anchor` box point, `maxWidthFrac` wrap width, font/stroke/shadow/
 * background. Motion opacity/scale/rotation apply identically to preview.
 */
export function paintTextLayer(
  ctx: CanvasRenderingContext2D,
  layer: RenderedLayer,
  style: TextStyle,
  outW: number,
  outH: number,
  planW: number,
  k: number,
): void {
  const s = resolveTextStyle(style);
  const fontPx = Math.max(4, s.fontSizePx * k * Math.max(0.0001, (layer.scaleX + layer.scaleY) / 2));
  ctx.save();
  try {
    ctx.globalAlpha = Math.min(1, Math.max(0, layer.opacity));
    // Base anchor + motion offsets (motion x/y are plan px → output px).
    const baseX = s.position.x * outW + layer.x * k;
    const baseY = s.position.y * outH + layer.y * k;
    ctx.translate(baseX, baseY);
    ctx.rotate((layer.rotation * Math.PI) / 180);
    const uniScale = Math.max(0.0001, (layer.scaleX + layer.scaleY) / 2);
    ctx.scale(uniScale, uniScale);
    ctx.translate(-baseX, -baseY);
    ctx.font = canvasFontString(s.fontFamily, s.fontWeight, s.fontSizePx, k);
    ctx.textBaseline = "middle";
    ctx.textAlign = s.align;
    const maxW = outW * (s.maxWidthFrac ?? 0.9);
    const lines = wrapLines(ctx, s.text, maxW / uniScale).slice(0, 20);
    const lineH = s.fontSizePx * k * (s.lineHeight ?? 1.2);
    const blockH = lines.length * lineH;
    const blockW = Math.min(
      maxW,
      Math.max(...lines.map((l) => ctx.measureText(l).width), 0),
    );
    // Box top-left from anchor (anchor = which box point sits at position).
    const ax = s.anchor?.x ?? 0.5;
    const ay = s.anchor?.y ?? 0.5;
    // Alignment shifts text within the box; anchor shifts the box itself.
    const boxX = baseX - blockW * ax;
    const boxY = baseY - blockH * ay;
    const pad = (s.background?.paddingPx ?? 0) * k;
    if (s.background && pad >= 0 && (s.background.paddingPx === undefined || s.background.paddingPx > 0 || true)) {
      const hasBg = true;
      if (hasBg) {
        ctx.fillStyle = s.background.color;
        const bx = boxX - pad;
        const by = boxY - pad;
        const bw = blockW + pad * 2;
        const bh = blockH + pad * 2;
        const radius = (s.background.radiusPx ?? 0) * k;
        ctx.save();
        try {
          ctx.globalAlpha = Math.min(1, Math.max(0, layer.opacity));
          if (radius > 0 && typeof ctx.roundRect === "function") {
            ctx.beginPath();
            ctx.roundRect(bx, by, Math.max(1, bw), Math.max(1, bh), radius);
            ctx.fill();
          } else {
            ctx.fillRect(bx, by, Math.max(1, bw), Math.max(1, bh));
          }
        } finally {
          ctx.restore();
        }
      }
    }
    if (s.shadow) {
      ctx.shadowColor = s.shadow.color;
      ctx.shadowBlur = s.shadow.blurPx * k;
      ctx.shadowOffsetX = s.shadow.offsetX * k;
      ctx.shadowOffsetY = s.shadow.offsetY * k;
    } else {
      ctx.shadowColor = "transparent";
      ctx.shadowBlur = 0;
      ctx.shadowOffsetX = 0;
      ctx.shadowOffsetY = 0;
    }
    // Text x depends on align within the box.
    const textX = s.align === "left" ? boxX : s.align === "right" ? boxX + blockW : boxX + blockW / 2;
    void planW;
    lines.forEach((line, i) => {
      const y = boxY + lineH * (i + 0.5);
      if (s.stroke && s.stroke.widthPx > 0) {
        ctx.lineWidth = Math.max(0.5, s.stroke.widthPx * k);
        ctx.strokeStyle = s.stroke.color;
        ctx.lineJoin = "round";
        ctx.strokeText(line, textX, y, maxW);
      }
      ctx.fillStyle = s.color;
      ctx.fillText(line, textX, y, maxW);
    });
  } finally {
    ctx.restore();
  }
  void fontPx;
}

/**
 * Paint the decoded-media bitmap for a layer (fit + fx + transform).
 * Shared by plain media layers and text-over-media layers so both agree.
 */
async function paintMediaBitmap(
  ctx: CanvasRenderingContext2D,
  layer: RenderedLayer,
  src: PaintElement,
  width: number,
  height: number,
  k: number,
  wipe: { x: number; y: number; w: number; h: number } | undefined,
  blurOut: number,
  opts: PaintOptions,
): Promise<void> {
  const fit = fitContain(src.width, src.height, width, height);
  const fittedW = Math.max(1, Math.round(fit.w));
  const fittedH = Math.max(1, Math.round(fit.h));
  let bitmap: CanvasImageSource = src.element;
  if (layer.effects.length > 0) {
    const scratch = (opts.scratch ?? defaultScratchFactory)(fittedW, fittedH);
    scratch.ctx.drawImage(src.element, 0, 0, fittedW, fittedH);
    const pixels = scratch.ctx.getImageData(0, 0, fittedW, fittedH);
    const processed = runFxPipeline(
      { data: pixels.data, width: pixels.width, height: pixels.height },
      layer.effects,
      { seed: grainSeedFor(layer.clipId, layer.sourceTicks) },
    );
    scratch.ctx.putImageData({ data: processed } as ImageData, 0, 0);
    bitmap = scratch.canvas as unknown as CanvasImageSource;
  }
  const originX = fit.x + layer.anchorX * fit.w;
  const originY = fit.y + layer.anchorY * fit.h;
  const flipSignX = layer.flip.flipH ? -1 : 1;
  const flipSignY = layer.flip.flipV ? -1 : 1;
  const crop = layer.crop;
  ctx.save();
  try {
    ctx.globalAlpha = Math.min(1, Math.max(0, layer.opacity));
    ctx.globalCompositeOperation = blendToCompositeOperation(layer.blendMode);
    if (wipe) {
      ctx.beginPath();
      ctx.rect(wipe.x * width, wipe.y * height, wipe.w * width, wipe.h * height);
      ctx.clip();
    }
    const prevFilter = ctx.filter;
    if (blurOut > 0.001) ctx.filter = `blur(${blurOut.toFixed(3)}px)`;
    try {
      ctx.translate(originX + layer.x * k, originY + layer.y * k);
      ctx.rotate((layer.rotation * Math.PI) / 180);
      ctx.scale(
        Math.max(0.0001, layer.scaleX) * flipSignX,
        Math.max(0.0001, layer.scaleY) * flipSignY,
      );
      ctx.translate(-originX, -originY);
      if (crop.left > 0 || crop.top > 0 || crop.right > 0 || crop.bottom > 0) {
        ctx.beginPath();
        ctx.rect(
          fit.x + crop.left * fit.w,
          fit.y + crop.top * fit.h,
          fit.w * (1 - crop.left - crop.right),
          fit.h * (1 - crop.top - crop.bottom),
        );
        ctx.clip();
      }
      ctx.drawImage(bitmap as CanvasImageSource, fit.x, fit.y, fit.w, fit.h);
    } finally {
      if (blurOut > 0.001) ctx.filter = prevFilter;
    }
  } finally {
    ctx.restore();
  }
  ctx.globalAlpha = 1;
}

/**
 * Paint one fully-composited output frame. `outW/outH` is the export canvas
 * (may differ from plan dims — transforms scale proportionally).
 */
export async function paintCompositedFrame(
  ctx: CanvasRenderingContext2D,
  frame: RenderedFrame,
  plan: RenderPlan,
  outW: number,
  outH: number,
  resolver: PaintSourceResolver,
  opts: PaintOptions = {},
): Promise<PaintReport> {
  const width = Math.max(2, Math.round(outW));
  const height = Math.max(2, Math.round(outH));
  paintPlanBackground(ctx, width, height, plan);
  // Plan px → output px (uniform: output preserves plan aspect by spec).
  const k = width / Math.max(1, plan.width);
  const layers: PaintedLayerReport[] = [];

  for (const layer of frame.layers) {
    const src = layer.assetId ? await resolveLayerSource(resolver, layer) : null;
    // Mission 18 — wipe reveal rect (canvas fractions, same as preview
    // clip-path) clips in output space, outside the layer transform; blur
    // rides ctx.filter (same px preview uses in CSS, scaled to output).
    const wipe = layer.transitionWipe;
    const blurPx = layer.transitionBlurPx ?? 0;
    const blurOut = blurPx > 0.001 ? Math.max(0, blurPx * k) : 0;
    // Mission 21 — text layers burn their styled text (over media when the
    // clip also carries an asset, e.g. lower thirds over video; alone when
    // hand-made). Motion opacity/x/y/scale/rotation ride identically to
    // preview via `paintTextLayer`.
    if (layer.text) {
      if (src) {
        // Paint the media underneath first (same path as non-text layers,
        // without an early `continue` so the text overlays it).
        await paintMediaBitmap(ctx, layer, src, width, height, k, wipe, blurOut, opts);
      }
      ctx.save();
      try {
        ctx.globalCompositeOperation = blendToCompositeOperation(layer.blendMode);
        if (wipe) {
          ctx.beginPath();
          ctx.rect(wipe.x * width, wipe.y * height, wipe.w * width, wipe.h * height);
          ctx.clip();
        }
        const prevFilter = ctx.filter;
        if (blurOut > 0.001) ctx.filter = `blur(${blurOut.toFixed(3)}px)`;
        try {
          paintTextLayer(ctx, layer, layer.text, width, height, plan.width, k);
        } finally {
          if (blurOut > 0.001) ctx.filter = prevFilter;
        }
      } finally {
        ctx.restore();
      }
      ctx.globalAlpha = 1;
      layers.push({ clipId: layer.clipId, painted: "text" });
      continue;
    }
    if (!src) {
      // Placeholder cards honor translate/rotate/scale/opacity like media
      // (crop/flip need pixels, so they are media-only).
      ctx.save();
      try {
        ctx.globalAlpha = Math.min(1, Math.max(0, layer.opacity));
        ctx.globalCompositeOperation = blendToCompositeOperation(layer.blendMode);
        if (wipe) {
          ctx.beginPath();
          ctx.rect(wipe.x * width, wipe.y * height, wipe.w * width, wipe.h * height);
          ctx.clip();
        }
        const prevFilter = ctx.filter;
        if (blurOut > 0.001) ctx.filter = `blur(${blurOut.toFixed(3)}px)`;
        try {
          applyCardTransform(ctx, width, height, layer, k);
          paintCard(
            ctx,
            width,
            height,
            layer.assetId ? `⚠ Missing media: ${layer.label}` : layer.label,
            layer.assetId
              ? "The source file is unavailable — relink it in the Browser."
              : `src+${ticksToSeconds(layer.sourceTicks).toFixed(2)}s · ${layerSpeed(plan, layer)}x`,
          );
        } finally {
          if (blurOut > 0.001) ctx.filter = prevFilter;
        }
      } finally {
        ctx.restore();
      }
      ctx.globalAlpha = 1;
      layers.push({ clipId: layer.clipId, painted: layer.assetId ? "card-missing" : "card-text" });
      continue;
    }
    await paintMediaBitmap(ctx, layer, src, width, height, k, wipe, blurOut, opts);
    layers.push({ clipId: layer.clipId, painted: src.kind });
  }

  if (frame.layers.length === 0) {
    const audioOnly = plan.segments.some(
      (s) => s.trackKind === "audio" && frame.atTicks >= s.startTicks && frame.atTicks < s.endTicks,
    );
    if (frame.captions.length === 0) {
      paintCard(ctx, width, height, audioOnly ? "♪ audio only" : "— empty —", "");
    }
  }
  paintCaptions(ctx, width, height, frame);
  return { layers, captions: frame.captions.length };
}

/** Card transform: full-canvas geometry about the anchor (no crop/flip). */
function applyCardTransform(
  ctx: CanvasRenderingContext2D,
  outW: number,
  outH: number,
  layer: RenderedLayer,
  k: number,
): void {
  const originX = layer.anchorX * outW;
  const originY = layer.anchorY * outH;
  ctx.translate(originX + layer.x * k, originY + layer.y * k);
  ctx.rotate((layer.rotation * Math.PI) / 180);
  ctx.scale(Math.max(0.0001, layer.scaleX), Math.max(0.0001, layer.scaleY));
  ctx.translate(-originX, -originY);
}

async function resolveLayerSource(
  resolver: PaintSourceResolver,
  layer: RenderedLayer,
): Promise<PaintElement | null> {
  if (!layer.assetId) return null;
  try {
    const src = await resolver.getSource(layer.assetId, layer.sourceTicks);
    if (!src || !Number.isFinite(src.width) || !Number.isFinite(src.height)) return null;
    if (src.width <= 0 || src.height <= 0) return null;
    return src;
  } catch {
    return null;
  }
}

function layerSpeed(plan: RenderPlan, layer: RenderedLayer): number {
  const segment = plan.segments.find((s) => s.clipId === layer.clipId);
  return segment?.speed ?? 1;
}
