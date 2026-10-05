import { useEffect, useMemo, useRef, useState, type MutableRefObject } from "react";
import {
  assetIndexFor,
  captionToCss,
  clampPlaybackRate,
  containFractions,
  composeFrame,
  detectPreviewCapabilities,
  fontFamilyCss,
  grainSeedFor,
  hasActiveTimeMap,
  layerTransformCss,
  needsVideoResync,
  PAUSED_SEEK_TOLERANCE_SEC,
  runFxPipeline,
  textToCss,
  ticksToSeconds,
  VIDEO_RESYNC_THRESHOLD_SEC,
  videoDriftSec,
  type Guides,
  type MediaAsset,
  type Project,
} from "#/lib/editor/index.ts";

/**
 * Mission 33 — extraction of the preview stage out of `PreviewPanel`.
 *
 * The compositor contract is unchanged: `composeFrame()` still builds the frame,
 * layers keep the fast DOM path vs. the canvas pixel path, and the video-glue +
 * pixel-pipeline effects stay driven by the same dependencies as before, so
 * playback behaviour is untouched. Only the surrounding chrome moved.
 *
 * Pure render component: every input arrives as a prop and the engine refs are
 * owned by the caller, so the shell can place the monitor anywhere without
 * owning editor logic.
 */
export interface PreviewCanvasProps {
  project: Project;
  playhead: number;
  playing: boolean;
  assets: MediaAsset[];
  guides?: Guides;
  videoRefs: MutableRefObject<Map<string, HTMLVideoElement>>;
  imgRefs: MutableRefObject<Map<string, HTMLImageElement>>;
  canvasRefs: MutableRefObject<Map<string, HTMLCanvasElement>>;
}

export function PreviewCanvas({
  project,
  playhead,
  playing,
  assets,
  guides,
  videoRefs,
  imgRefs,
  canvasRefs,
}: PreviewCanvasProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const [box, setBox] = useState({ w: 0, h: 0 });

  // Measure the monitor area, then fit the canvas inside it. Computing the fit
  // in JS (instead of relying on aspect-ratio + max-* juggling) keeps the stage
  // pixel-exact, which the effect canvases depend on.
  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const update = () => setBox({ w: el.clientWidth, h: el.clientHeight });
    update();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const frame = useMemo(() => composeFrame(project, playhead, assets), [project, playhead, assets]);
  // O(1) per-layer asset lookups (the bin scan per layer per 60 Hz render cost
  // 3.5 ms per 1000 lookups at 500 assets in benchmarks).
  const assetIndex = useMemo(() => assetIndexFor(assets), [assets]);
  // MISSION 38 — layerKey must bust the video-glue + pixel-pipeline effects
  // whenever anything they paint changes. The old key used effects.length
  // only, so amount/param/opacity/mask/order edits reused a stale frame.
  // Include a compact hash of the full stack plus transitions/captions/
  // background/canvas (all feed the painted pixels).
  const layerKey = frame
    ? frame.layers
        .map((l) => {
          const fx = (l.clip.effects ?? [])
            .map((e) => `${e.id}:${e.type}:${e.amount}:${e.opacity ?? 1}:${JSON.stringify(e.params ?? null)}:${JSON.stringify(e.mask ?? null)}`)
            .join(",");
          return `${l.clipId}:${l.url ?? l.status}:${fx}:${l.clip.text ? JSON.stringify(l.clip.text) : ""}`;
        })
        .join("|") +
      `|t:${(frame.activeTransitions ?? []).map((t) => `${t.transitionId}:${t.type}:${t.progress.toFixed(3)}`).join(",")}` +
      `|c:${frame.captions.length}:${frame.width}x${frame.height}:${frame.background.css}`
    : "";

  // Capability probing is SSR-safe and runs once per mount.
  const capabilitiesRef = useRef(detectPreviewCapabilities());

  // Keep every visible <video> layer glued to its source frame.
  // Mission 13 policy: paused → exact seek; playing → free-run with a hard
  // resync past the threshold; clip speed always drives playbackRate. Time-mapped
  // clips (freeze/reverse/ramp/remap) preview as a flipbook because playbackRate
  // cannot express them.
  useEffect(() => {
    if (!frame) return;
    for (const layer of frame.layers) {
      if (layer.status !== "ready" || layer.assetKind !== "video" || !layer.url) continue;
      const video = videoRefs.current.get(layer.clipId);
      if (!video) continue;
      const flipbook = hasActiveTimeMap(layer.clip);
      if (capabilitiesRef.current.videoPlaybackRate && !flipbook) {
        try {
          video.playbackRate = clampPlaybackRate(layer.clip.speed);
        } catch {
          // Read-only/unsupported rate: speed stays display-only.
        }
      }
      // Mission 25 — angle/proxy-aware source time comes from the layer
      // (multicam resolves through the active angle).
      const expected = ticksToSeconds(layer.sourceTicks);
      if (flipbook || !playing) {
        video.pause();
        if (Number.isFinite(expected) && Math.abs(video.currentTime - expected) > PAUSED_SEEK_TOLERANCE_SEC) {
          try {
            video.currentTime = Math.max(0, Math.min(expected, video.duration || expected));
          } catch {
            // Metadata not loaded yet — the seek applies on the next tick.
          }
        }
        continue;
      }
      void video.play().catch(() => {
        // Autoplay policy — the user already pressed play; stay quiet.
      });
      // AV drift elimination: the audio clock owns the playhead, so a video that
      // wandered off is snapped back to its source frame.
      if (Number.isFinite(expected) && needsVideoResync(videoDriftSec(video.currentTime, expected), VIDEO_RESYNC_THRESHOLD_SEC)) {
        try {
          video.currentTime = Math.max(0, Math.min(expected, video.duration || expected));
        } catch {
          // Metadata not loaded yet — retry on the next tick.
        }
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [playhead, playing, layerKey]);

  // Paint effected layers: draw the hidden source into the layer canvas and run
  // the shared pixel pipeline (identical to export).
  useEffect(() => {
    if (!frame || !project) return;
    for (const layer of frame.layers) {
      const fxStack = layer.clip.effects ?? [];
      if (fxStack.length === 0 || !layer.url) continue;
      const canvas = canvasRefs.current.get(layer.clipId);
      if (!canvas || canvas.width < 1 || canvas.height < 1) continue;
      const fw = canvas.width;
      const fh = canvas.height;
      let source: CanvasImageSource | null = null;
      if (layer.assetKind === "video") {
        const video = videoRefs.current.get(layer.clipId);
        if (!video || video.readyState < 2) continue;
        source = video;
      } else {
        const img = imgRefs.current.get(layer.clipId);
        if (!img || !img.complete || img.naturalWidth === 0) continue;
        source = img;
      }
      const ctx = canvas.getContext("2d");
      if (!ctx) continue;
      try {
        ctx.drawImage(source, 0, 0, fw, fh);
        const pixels = ctx.getImageData(0, 0, fw, fh);
        const out = runFxPipeline(
          { data: pixels.data, width: fw, height: fh },
          fxStack,
          { seed: grainSeedFor(layer.clipId, layer.sourceTicks) },
        );
        ctx.putImageData(new ImageData(out, fw, fh), 0, 0);
      } catch {
        // Tainted canvas (cross-origin source): leave the last good frame.
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [playhead, playing, layerKey, box.w, box.h, project.id, project]);

  if (!frame) return null;

  // Fit the project frame inside the measured monitor area.
  const fitScale =
    box.w > 0 && box.h > 0
      ? Math.min(box.w / frame.width, box.h / frame.height)
      : 0;
  const stageW = fitScale > 0 ? Math.max(1, Math.floor(frame.width * fitScale)) : 0;
  const stageH = fitScale > 0 ? Math.max(1, Math.floor(frame.height * fitScale)) : 0;

  const liveCues = frame.captions;
  const captionCss = captionToCss(frame.captionStyle);

  return (
    <div
      ref={containerRef}
      className="relative flex min-h-0 flex-1 items-center justify-center overflow-hidden bg-[var(--vicut-monitor-letterbox)]"
    >
      <div
        data-vicut-monitor=""
        aria-label="Program monitor"
        role="img"
        className="relative overflow-hidden"
        style={{
          width: stageW || undefined,
          height: stageH || undefined,
          aspectRatio: `${frame.width} / ${frame.height}`,
          background: frame.background.css,
          color: "#fff",
          boxShadow: "0 0 0 1px var(--vicut-chrome-line-strong)",
        }}
      >
        {frame.layers.map((layer) => {
          // The transform wrapper IS the fitted content box, so the anchor (%)
          // matches the export painter exactly. Crop cuts a window via overflow
          // + oversized media; flip folds into the scale.
          const asset = layer.assetId ? assetIndex.get(layer.assetId) : undefined;
          const mediaW = asset?.width ?? 0;
          const mediaH = asset?.height ?? 0;
          const fit = containFractions(mediaW, mediaH, frame.width, frame.height);
          const fx = layer.flip.flipH ? -1 : 1;
          const fy = layer.flip.flipV ? -1 : 1;
          const { transform, transformOrigin } = layerTransformCss({
            x: layer.x,
            y: layer.y,
            scaleX: layer.scaleX * fx,
            scaleY: layer.scaleY * fy,
            scale: layer.scale,
            rotation: layer.rotation,
            anchorX: layer.anchorX,
            anchorY: layer.anchorY,
            opacity: layer.opacity,
          });
          const c = layer.crop;
          const cropW = 1 - c.left - c.right;
          const cropH = 1 - c.top - c.bottom;
          const box2 = fit ?? { left: 0, top: 0, w: 1, h: 1 };
          // Any effect runs through the pixel pipeline (same as export): the
          // source stays mounted hidden as the draw source and a canvas shows
          // the effected pixels. Effect-free layers keep the cheap DOM + CSS
          // filter path.
          const fxStack = layer.clip.effects ?? [];
          const slow = fxStack.length > 0 && layer.status === "ready" && layer.url !== undefined;
          // Wipes clip at the full-canvas level (same fractions the export
          // painter uses); blur rides CSS (fast) or canvas-overlay CSS (slow).
          const wipe = layer.transitionWipe;
          const wipeClipPath = wipe
            ? `inset(${(wipe.y * 100).toFixed(4)}% ${((1 - wipe.x - wipe.w) * 100).toFixed(4)}% ${((1 - wipe.y - wipe.h) * 100).toFixed(4)}% ${(wipe.x * 100).toFixed(4)}%)`
            : undefined;
          const transitionBlurCss =
            layer.transitionBlurPx !== undefined && layer.transitionBlurPx > 0.001
              ? `blur(${layer.transitionBlurPx.toFixed(3)}px)`
              : "none";
          const fwPx = Math.max(1, Math.round(box2.w * (stageW || frame.width)));
          const fhPx = Math.max(1, Math.round(box2.h * (stageH || frame.height)));
          const media =
            layer.status === "ready" && layer.url
              ? layer.assetKind === "video"
                ? (
                  <>
                    <video
                      key={`${layer.url}:${layer.clipId}`}
                      ref={(el) => {
                        if (el) videoRefs.current.set(layer.clipId, el);
                        else videoRefs.current.delete(layer.clipId);
                      }}
                      src={layer.url}
                      muted
                      playsInline
                      preload="auto"
                      style={
                        slow
                          ? { display: "none" }
                          : { width: "100%", height: "100%", objectFit: "fill", background: "#000" }
                      }
                    />
                    {slow ? (
                      <canvas
                        key={`fx:${layer.clipId}`}
                        ref={(el) => {
                          if (el) canvasRefs.current.set(layer.clipId, el);
                          else canvasRefs.current.delete(layer.clipId);
                        }}
                        width={fwPx}
                        height={fhPx}
                        style={{ width: "100%", height: "100%", background: "#000" }}
                      />
                    ) : null}
                  </>
                )
                : (
                  <>
                    <img
                      ref={(el) => {
                        if (el) imgRefs.current.set(layer.clipId, el);
                        else imgRefs.current.delete(layer.clipId);
                      }}
                      src={layer.url}
                      alt=""
                      style={
                        slow
                          ? { display: "none" }
                          : { width: "100%", height: "100%", objectFit: "fill" }
                      }
                    />
                    {slow ? (
                      <canvas
                        key={`fx:${layer.clipId}`}
                        ref={(el) => {
                          if (el) canvasRefs.current.set(layer.clipId, el);
                          else canvasRefs.current.delete(layer.clipId);
                        }}
                        width={fwPx}
                        height={fhPx}
                        style={{ width: "100%", height: "100%" }}
                      />
                    ) : null}
                  </>
                )
              : null;

          // Styled text overlay (same style object the export painter burns).
          const textOverlay = (() => {
            const ts = layer.clip.text;
            if (!ts) return null;
            const css = textToCss(ts);
            const scaleK = (stageW || frame.width) / frame.width;
            const pos = ts.position;
            const anchor = ts.anchor ?? { x: 0.5, y: 0.5 };
            const fontPx = Math.max(4, css.fontSizePx * scaleK);
            return (
              <div
                style={{
                  position: "absolute",
                  left: `${pos.x * 100}%`,
                  top: `${pos.y * 100}%`,
                  maxWidth: `${((ts.maxWidthFrac ?? 0.9) * 100).toFixed(2)}%`,
                  opacity: layer.opacity,
                  transform: `translate(${-anchor.x * 100}%, ${-anchor.y * 100}%) translate(${(layer.x * scaleK).toFixed(2)}px, ${(layer.y * scaleK).toFixed(2)}px) rotate(${layer.rotation}deg) scale(${layer.scaleX}, ${layer.scaleY})`,
                  transformOrigin: "0 0",
                  filter: transitionBlurCss !== "none" ? transitionBlurCss : undefined,
                  mixBlendMode: layer.blendMode,
                  pointerEvents: "none",
                  fontFamily: fontFamilyCss(ts.fontFamily),
                  fontSize: `${fontPx}px`,
                  fontWeight: css.fontWeight,
                  textAlign: css.textAlign,
                  color: css.color,
                  lineHeight: css.lineHeight,
                  whiteSpace: "pre-wrap",
                  overflowWrap: "break-word",
                  ...(css.webkitTextStroke ? { WebkitTextStroke: css.webkitTextStroke } : {}),
                  ...(css.textShadow ? { textShadow: css.textShadow } : {}),
                  ...(css.background ? { background: css.background } : {}),
                  ...(css.padding ? { padding: css.padding } : {}),
                  ...(css.borderRadius ? { borderRadius: css.borderRadius } : {}),
                }}
              >
                {ts.text}
              </div>
            );
          })();
          const hasText = layer.clip.text !== undefined;

          return (
            <div
              key={layer.clipId}
              style={{
                position: "absolute",
                inset: 0,
                overflow: "hidden",
                pointerEvents: "none",
                ...(wipeClipPath ? { clipPath: wipeClipPath } : {}),
              }}
            >
              {!hasText ? (
                <div
                  style={{
                    position: "absolute",
                    left: `${box2.left * 100}%`,
                    top: `${box2.top * 100}%`,
                    width: `${box2.w * 100}%`,
                    height: `${box2.h * 100}%`,
                    opacity: layer.opacity,
                    transform,
                    transformOrigin,
                    filter: slow ? transitionBlurCss : layer.filter,
                    mixBlendMode: layer.blendMode,
                  }}
                >
                  {media ? (
                    <div
                      style={{
                        position: "absolute",
                        left: `${c.left * 100}%`,
                        top: `${c.top * 100}%`,
                        width: `${cropW * 100}%`,
                        height: `${cropH * 100}%`,
                        overflow: "hidden",
                      }}
                    >
                      <div
                        style={{
                          position: "absolute",
                          width: `${(100 / cropW).toFixed(4)}%`,
                          height: `${(100 / cropH).toFixed(4)}%`,
                          left: `${((-c.left / cropW) * 100).toFixed(4)}%`,
                          top: `${((-c.top / cropH) * 100).toFixed(4)}%`,
                        }}
                      >
                        {media}
                      </div>
                    </div>
                  ) : layer.status === "missing" ? (
                    <div style={{ textAlign: "center", padding: 16 }}>
                      <div style={{ fontSize: 13, fontWeight: 600 }}>Missing media</div>
                      <div style={{ opacity: 0.75, fontSize: 11 }}>
                        {layer.label} — relink it in Media to restore playback.
                      </div>
                    </div>
                  ) : (
                    <div
                      style={{
                        width: "100%",
                        height: "100%",
                        display: "flex",
                        flexDirection: "column",
                        alignItems: "center",
                        justifyContent: "center",
                        textAlign: "center",
                        padding: 16,
                      }}
                    >
                      <div style={{ fontSize: 13 }}>{layer.label}</div>
                      <div style={{ opacity: 0.6, fontSize: 11 }}>
                        src+{ticksToSeconds(layer.sourceTicks).toFixed(2)}s · {layer.clip.speed}x
                      </div>
                    </div>
                  )}
                </div>
              ) : (
                <>
                  {media ? (
                    <div
                      style={{
                        position: "absolute",
                        left: `${box2.left * 100}%`,
                        top: `${box2.top * 100}%`,
                        width: `${box2.w * 100}%`,
                        height: `${box2.h * 100}%`,
                        opacity: layer.opacity,
                        transform,
                        transformOrigin,
                        filter: slow ? transitionBlurCss : layer.filter,
                        mixBlendMode: layer.blendMode,
                      }}
                    >
                      <div
                        style={{
                          position: "absolute",
                          left: `${c.left * 100}%`,
                          top: `${c.top * 100}%`,
                          width: `${cropW * 100}%`,
                          height: `${cropH * 100}%`,
                          overflow: "hidden",
                        }}
                      >
                        <div
                          style={{
                            position: "absolute",
                            width: `${(100 / cropW).toFixed(4)}%`,
                            height: `${(100 / cropH).toFixed(4)}%`,
                            left: `${((-c.left / cropW) * 100).toFixed(4)}%`,
                            top: `${((-c.top / cropH) * 100).toFixed(4)}%`,
                          }}
                        >
                          {media}
                        </div>
                      </div>
                    </div>
                  ) : null}
                  {textOverlay}
                </>
              )}
            </div>
          );
        })}

        {frame.activeTransitions.length > 0 ? (
          <div
            style={{
              position: "absolute",
              top: 8,
              left: 8,
              background: "rgba(0,0,0,0.65)",
              color: "#fff",
              fontSize: 11,
              padding: "2px 8px",
              borderRadius: 4,
              pointerEvents: "none",
            }}
          >
            {frame.activeTransitions
              .map((t) => `${t.type} ${Math.round(t.progress * 100)}%`)
              .join(" · ")}
          </div>
        ) : null}

        {frame.layers.length === 0 ? (
          <div className="absolute inset-0 flex items-center justify-center">
            <span className="text-[12px] text-white/50">Nothing at the playhead</span>
          </div>
        ) : null}

        {/* Mission 33 — monitor guides (real overlays, toggled from View). */}
        {guides?.safeArea ? (
          <>
            <div
              className="pointer-events-none absolute"
              style={{ inset: "5%", border: "1px dashed var(--vicut-safe-area)" }}
            />
            <div
              className="pointer-events-none absolute"
              style={{ inset: "10%", border: "1px dashed var(--vicut-safe-area)" }}
            />
          </>
        ) : null}
        {guides?.thirds ? (
          <>
            <div
              className="pointer-events-none absolute top-0 bottom-0 left-1/3 w-px"
              style={{ background: "var(--vicut-safe-area)" }}
            />
            <div
              className="pointer-events-none absolute top-0 bottom-0 left-2/3 w-px"
              style={{ background: "var(--vicut-safe-area)" }}
            />
            <div
              className="pointer-events-none absolute right-0 left-0 top-1/3 h-px"
              style={{ background: "var(--vicut-safe-area)" }}
            />
            <div
              className="pointer-events-none absolute right-0 left-0 top-2/3 h-px"
              style={{ background: "var(--vicut-safe-area)" }}
            />
          </>
        ) : null}

        {liveCues.length > 0 ? (
          <div
            style={{
              position: "absolute",
              ...(captionCss.placement === "top" ? { top: 12 } : { bottom: 12 }),
              left: 0,
              right: 0,
              textAlign: captionCss.textAlign,
              pointerEvents: "none",
            }}
          >
            <span
              style={{
                background: captionCss.background,
                padding: "4px 12px",
                borderRadius: 4,
                fontFamily: captionCss.fontFamily,
                fontSize: Math.max(10, captionCss.fontSizePx * ((stageW || frame.width) / frame.width)),
                fontWeight: captionCss.fontWeight,
                color: captionCss.color,
                ...(captionCss.webkitTextStroke ? { WebkitTextStroke: captionCss.webkitTextStroke } : {}),
                ...(captionCss.textShadow ? { textShadow: captionCss.textShadow } : {}),
                whiteSpace: "pre-wrap",
              }}
            >
              {liveCues.map((c) => c.text).join("\n")}
            </span>
          </div>
        ) : null}
      </div>
    </div>
  );
}