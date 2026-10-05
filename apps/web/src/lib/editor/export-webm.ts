/**
 * Phase 2 — animatic WebM export (browser only).
 * Renders the timeline as full-frame cards (clip name + timecode over a
 * lane color) on an offscreen canvas and records it with MediaRecorder.
 * This is a storyboard export, NOT a final render — the compositor that
 * decodes real pixels is still future work (see PHASE2.md).
 */
import { getProjectDuration } from "./project.ts";
import { getActiveClips } from "./timeline.ts";
import { topmostActiveClip } from "./compositor.ts";
import { evaluateClipProp } from "./keyframes.ts";
import { resolveClipMotion } from "./motion.ts";
import { toCssFilter } from "./effects.ts";
import { cuesAt, getCaptions } from "./captions.ts";
import { formatTimecode, ticksToSeconds } from "./time.ts";
import { TICKS_PER_SECOND, type MediaTicks, type Project } from "./types.ts";

export interface AnimaticFrame {
  empty: boolean;
  label: string;
  sub: string;
  color: string;
  /** Phase 3 — evaluated motion + filter at this frame. */
  opacity: number;
  filter: string;
  caption: string;
  /** Mission 16 — card rotation (degrees). */
  rotation: number;
}

const LANE_COLORS: Record<string, string> = {
  main: "#7c3aed",
  overlay: "#2563eb",
  audio: "#16a34a",
};

/** Pure: what should frame `at` show? Fully testable in Node. */
export function resolveAnimaticFrame(project: Project, at: MediaTicks): AnimaticFrame {
  const active = getActiveClips(project, at);
  const caption = cuesAt(getCaptions(project), at)
    .map((c) => c.text.split("\n")[0])
    .join(" / ");
  // Mission 11 — top clip from the shared compositor ordering (main bottom,
  // later overlays on top). The old reversed-search picked main over overlay
  // and diverged from preview; both paths agree now.
  const top = topmostActiveClip(project, at);
  if (!top) {
    const audioOnly = active.length > 0;
    return {
      empty: !audioOnly,
      label: audioOnly ? "♪ audio only" : "— empty —",
      sub: formatTimecode(at, project.fps),
      color: "#111111",
      opacity: 1,
      filter: "none",
      caption,
      rotation: 0,
    };
  }
  return {
    empty: false,
    label: top.clip.name,
    sub: `${top.track.name} · ${formatTimecode(at, project.fps)}`,
    color: LANE_COLORS[top.track.kind] ?? "#444444",
    opacity: evaluateClipProp(top.clip, "opacity", at),
    filter: toCssFilter(top.clip.effects),
    caption,
    rotation: resolveClipMotion(top.clip, at).rotation,
  };
}

export interface AnimaticOptions {
  fps?: number;
  maxWidth?: number;
  /** Safety cap so a huge timeline can't hang the tab. */
  maxSeconds?: number;
  onProgress?: (done: number, total: number) => void;
}

function drawAnimaticFrame(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
  frame: AnimaticFrame,
  background?: Project["background"],
): void {
  // Canvas backdrop first (Phase 3), lane card on top.
  if (background?.kind === "color") {
    ctx.fillStyle = background.color;
    ctx.fillRect(0, 0, width, height);
  } else if (background?.kind === "gradient") {
    const angle = ((background.angle ?? 135) * Math.PI) / 180;
    const gradient = ctx.createLinearGradient(
      width / 2 - (Math.cos(angle) * width) / 2,
      height / 2 - (Math.sin(angle) * height) / 2,
      width / 2 + (Math.cos(angle) * width) / 2,
      height / 2 + (Math.sin(angle) * height) / 2,
    );
    gradient.addColorStop(0, background.from);
    gradient.addColorStop(1, background.to);
    ctx.fillStyle = gradient;
    ctx.fillRect(0, 0, width, height);
  } else {
    ctx.fillStyle = frame.color;
    ctx.fillRect(0, 0, width, height);
  }
  ctx.save();
  try {
    ctx.globalAlpha = Math.min(1, Math.max(0, frame.opacity));
    if (frame.filter !== "none") ctx.filter = frame.filter;
    if (frame.rotation !== 0) {
      ctx.translate(width / 2, height / 2);
      ctx.rotate((frame.rotation * Math.PI) / 180);
      ctx.translate(-width / 2, -height / 2);
    }
    if (background) {
      // Card inset so the backdrop stays visible at the edges.
      const inset = Math.round(Math.min(width, height) * 0.06);
      ctx.fillStyle = frame.color;
      ctx.beginPath();
      ctx.roundRect(inset, inset, width - inset * 2, height - inset * 2, Math.round(inset / 2));
      ctx.fill();
    }
    ctx.fillStyle = "rgba(255,255,255,0.92)";
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    const titleSize = Math.max(16, Math.round(width / 16));
    ctx.font = `600 ${titleSize}px system-ui, sans-serif`;
    ctx.fillText(frame.label.slice(0, 60), width / 2, height / 2 - titleSize * 0.4, width * 0.9);
    ctx.font = `400 ${Math.max(12, Math.round(width / 40))}px system-ui, sans-serif`;
    ctx.fillStyle = "rgba(255,255,255,0.75)";
    ctx.fillText(frame.sub.slice(0, 80), width / 2, height / 2 + titleSize * 0.7, width * 0.9);
    if (frame.caption) {
      ctx.font = `500 ${Math.max(14, Math.round(width / 28))}px system-ui, sans-serif`;
      ctx.fillStyle = "#ffffff";
      ctx.fillText(frame.caption.slice(0, 80), width / 2, height - titleSize * 1.2, width * 0.9);
    }
  } finally {
    ctx.restore();
  }
  ctx.filter = "none";
  ctx.globalAlpha = 1;
}

export async function exportAnimaticWebM(
  project: Project,
  opts: AnimaticOptions = {},
): Promise<Blob> {
  if (typeof document === "undefined") throw new Error("animatic export needs a browser");
  const fps = Math.min(60, Math.max(1, Math.round(opts.fps ?? 30)));
  const durationSec = Math.min(
    Math.max(0, ticksToSeconds(getProjectDuration(project))),
    Math.max(1, opts.maxSeconds ?? 120),
  );
  const totalFrames = Math.max(1, Math.round(durationSec * fps));
  const scale = Math.min(1, (opts.maxWidth ?? 1280) / Math.max(1, project.width));
  const width = Math.max(2, Math.round(project.width * scale));
  const height = Math.max(2, Math.round(project.height * scale));

  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("2d canvas unavailable");
  const stream = canvas.captureStream(0);
  const [track] = stream.getVideoTracks();
  const capturer = track as (CanvasCaptureMediaStreamTrack & { requestFrame?: () => void }) | undefined;
  if (!capturer || typeof capturer.requestFrame !== "function") {
    throw new Error("frame-exact capture is unsupported in this browser");
  }
  if (typeof MediaRecorder === "undefined") throw new Error("MediaRecorder is unsupported");
  const mime =
    ["video/webm;codecs=vp9", "video/webm;codecs=vp8", "video/webm"].find((m) =>
      MediaRecorder.isTypeSupported(m),
    ) ?? "";
  if (!mime) throw new Error("no supported webm mime type");

  const recorder = new MediaRecorder(stream, { mimeType: mime, videoBitsPerSecond: 8_000_000 });
  const chunks: Blob[] = [];
  const stopped = new Promise<void>((resolve, reject) => {
    recorder.ondataavailable = (event: BlobEvent) => {
      if (event.data.size > 0) chunks.push(event.data);
    };
    recorder.onerror = () => reject(new Error("recording failed"));
    recorder.onstop = () => resolve();
  });
  recorder.start();
  const frameDur = TICKS_PER_SECOND / fps;
  try {
    for (let i = 0; i < totalFrames; i++) {
      drawAnimaticFrame(
        ctx,
        width,
        height,
        resolveAnimaticFrame(project, Math.round(i * frameDur)),
        project.background,
      );
      capturer.requestFrame();
      if (i % 15 === 0) {
        opts.onProgress?.(i, totalFrames);
        await new Promise((r) => setTimeout(r, 0));
      }
    }
    opts.onProgress?.(totalFrames, totalFrames);
  } finally {
    recorder.stop();
  }
  await stopped;
  for (const t of stream.getTracks()) t.stop();
  return new Blob(chunks, { type: "video/webm" });
}
