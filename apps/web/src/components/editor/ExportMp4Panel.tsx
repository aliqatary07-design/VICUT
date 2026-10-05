import { useEffect, useMemo, useState } from "react";
import {
  buildRenderPlan,
  createExportQueue,
  detectMp4Capabilities,
  enqueueMp4Export,
  mp4ValidationErrors,
  readAssetBytes,
  resolveMp4OutputSpec,
  validateMp4Export,
  type ExportQueueSnapshot,
  type Mp4ExportSettings,
  type Mp4ValidationIssue,
  type OfflineRenderedBuffer,
  type PaintElement,
  type PaintSourceResolver,
  type RecorderAudioGraph,
} from "#/lib/editor/index.ts";
import { useBinState, useDocState } from "./useEditor.ts";

/** App-wide export queue (mirrors the audioEngine singleton pattern). */
export const mp4ExportQueue = createExportQueue();

function seekVideo(el: HTMLVideoElement, t: number): Promise<void> {
  const current = el.currentTime;
  if (Number.isFinite(current) && Math.abs(current - t) < 0.04) return Promise.resolve();
  return new Promise((resolve) => {
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      el.removeEventListener("seeked", finish);
      resolve();
    };
    el.addEventListener("seeked", finish);
    try {
      el.currentTime = Math.max(0, t);
    } catch {
      finish();
    }
    window.setTimeout(finish, 1500);
  });
}

function awaitMetadata(el: HTMLVideoElement): Promise<void> {
  if (el.readyState >= 1) return Promise.resolve();
  return new Promise((resolve) => {
    const finish = () => {
      el.removeEventListener("loadedmetadata", finish);
      resolve();
    };
    el.addEventListener("loadedmetadata", finish);
    window.setTimeout(finish, 3000);
  });
}

async function loadImage(url: string): Promise<PaintElement | null> {
  try {
    if (typeof createImageBitmap === "function") {
      const response = await fetch(url);
      const bitmap = await createImageBitmap(await response.blob());
      return { kind: "image", element: bitmap, width: bitmap.width, height: bitmap.height };
    }
  } catch {
    return null;
  }
  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error("image decode failed"));
      el.src = url;
    });
    return { kind: "image", element: img, width: img.naturalWidth, height: img.naturalHeight };
  } catch {
    return null;
  }
}

/**
 * Browser paint-source resolver from bin assets: seeked `<video>` frames for
 * video clips, decoded bitmaps for stills, null for anything unreadable
 * (the painter then renders the missing-media card, like preview).
 */
export function createBinPaintResolver(
  assets: Array<{ id: string; kind: string; objectUrl?: string }>,
): PaintSourceResolver {
  const byId = new Map(assets.map((a) => [a.id, a]));
  const videos = new Map<string, HTMLVideoElement>();
  const images = new Map<string, Promise<PaintElement | null>>();

  function videoFor(assetId: string, url: string): HTMLVideoElement {
    let el = videos.get(assetId);
    if (!el) {
      el = document.createElement("video");
      el.muted = true;
      el.preload = "auto";
      el.src = url;
      videos.set(assetId, el);
    }
    return el;
  }

  return {
    async getSource(assetId: string, sourceTicks: number): Promise<PaintElement | null> {
      const asset = byId.get(assetId);
      const url = asset?.objectUrl;
      if (!asset || !url) return null;
      try {
        if (asset.kind === "video") {
          const el = videoFor(assetId, url);
          await awaitMetadata(el);
          await seekVideo(el, sourceTicks / 120_000);
          const width = el.videoWidth || 0;
          const height = el.videoHeight || 0;
          if (width <= 0 || height <= 0) return null;
          return { kind: "video", element: el, width, height };
        }
        if (asset.kind === "image") {
          let pending = images.get(assetId);
          if (!pending) {
            pending = loadImage(url);
            images.set(assetId, pending);
          }
          return pending;
        }
        return null;
      } catch {
        return null;
      }
    },
  };
}

async function decodeWithOffline(bytes: ArrayBuffer): Promise<OfflineRenderedBuffer> {
  const ctx = new OfflineAudioContext(1, 44100, 44100);
  const copy = bytes.slice(0);
  const decoded = await ctx.decodeAudioData(copy);
  return {
    sampleRate: decoded.sampleRate,
    numberOfChannels: decoded.numberOfChannels,
    length: decoded.length,
    getChannelData: (channel: number) => decoded.getChannelData(channel),
  };
}

function createRecorderAudioGraph(pcm: OfflineRenderedBuffer): Promise<RecorderAudioGraph | null> {
  const Ctx = window.AudioContext;
  if (typeof Ctx !== "function") return Promise.resolve(null);
  const ctx = new Ctx({ sampleRate: pcm.sampleRate });
  const buffer = ctx.createBuffer(pcm.numberOfChannels, pcm.length, pcm.sampleRate);
  for (let ch = 0; ch < pcm.numberOfChannels; ch++) {
    buffer.getChannelData(ch).set(pcm.getChannelData(ch).subarray(0, pcm.length));
  }
  const source = ctx.createBufferSource();
  source.buffer = buffer;
  const dest = ctx.createMediaStreamDestination();
  source.connect(dest);
  return Promise.resolve({
    stream: dest.stream,
    start: () => {
      try {
        source.start(0);
      } catch {
        // Already started — ignore.
      }
    },
    stop: () => {
      try {
        source.stop();
      } catch {
        // Never started — ignore.
      }
      void ctx.close().catch(() => {});
    },
  });
}

const RESOLUTIONS = [
  { id: "source", label: "Source" },
  { id: "720p", label: "720p" },
  { id: "1080p", label: "1080p" },
  { id: "2160p", label: "2160p" },
] as const;

export function ExportMp4Panel({ onNotice }: { onNotice: (message: string) => void }) {
  const { project } = useDocState();
  const { assets } = useBinState();
  const [settings, setSettings] = useState<Mp4ExportSettings>({
    resolution: "source",
    fps: 30,
    quality: "medium",
    audio: true,
    audioBitsPerSecond: 128_000,
  });
  const [customBitrateMbps, setCustomBitrateMbps] = useState("12");
  const [issues, setIssues] = useState<Mp4ValidationIssue[] | null>(null);
  const [snap, setSnap] = useState<ExportQueueSnapshot>(() => mp4ExportQueue.getSnapshot());
  const [downloads, setDownloads] = useState<Record<string, string>>({});

  useEffect(() => mp4ExportQueue.subscribe(() => setSnap(mp4ExportQueue.getSnapshot())), []);
  useEffect(
    () => () => {
      for (const url of Object.values(downloads)) URL.revokeObjectURL(url);
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [],
  );

  const capabilities = useMemo(() => detectMp4Capabilities(), []);
  const playableIds = useMemo(
    () => new Set(assets.filter((a) => a.objectUrl).map((a) => a.id)),
    [assets],
  );

  if (!project) return null;
  const projectName = project.name;
  const plan = buildRenderPlan(project);
  const effectiveSettings: Mp4ExportSettings = {
    ...settings,
    videoBitsPerSecond:
      settings.quality === "custom" ? Math.round(Number(customBitrateMbps) * 1_000_000) : undefined,
  };
  const spec = resolveMp4OutputSpec(plan, effectiveSettings);

  function runValidation(): Mp4ValidationIssue[] {
    const found = validateMp4Export(plan, effectiveSettings, playableIds, project);
    setIssues(found);
    return found;
  }

  function handleExport(): void {
    const found = runValidation();
    const errors = mp4ValidationErrors(found);
    if (errors.length > 0) {
      onNotice(`Export blocked: ${errors[0].message}`);
      return;
    }
    const effective: Mp4ExportSettings = effectiveSettings;
    const result = enqueueMp4Export(mp4ExportQueue, {
      name: `${projectName} (${spec.width}x${spec.height}@${spec.fps})`,
      plan,
      settings: effective,
      assetIds: playableIds,
      // MISSION 38 — pass the live project so the queue can reject stale
      // plans (relink/edit after plan build) at enqueue AND at run time.
      project,
      deps: {
        resolver: createBinPaintResolver(assets),
        audio: {
          readBytes: (id) => readAssetBytes(id),
          decodeAudio: async (_id, bytes) => decodeWithOffline(bytes),
          createContext: (length, channels, rate) => {
            const ctx = new OfflineAudioContext(channels, Math.max(1, length), rate);
            return {
              sampleRate: ctx.sampleRate,
              destination: ctx.destination,
                decodeAudioData: (data: ArrayBuffer) =>
                ctx.decodeAudioData(data).then((decoded) => ({
                  sampleRate: decoded.sampleRate,
                  numberOfChannels: decoded.numberOfChannels,
                  length: decoded.length,
                  getChannelData: (channel: number) => decoded.getChannelData(channel),
                })),
              createBufferSource: () => {
                const source = ctx.createBufferSource();
                return {
                  playbackRate: {
                    setValueAtTime: (value: number, time: number) =>
                      source.playbackRate.setValueAtTime(value, time),
                    linearRampToValueAtTime: (value: number, time: number) =>
                      source.playbackRate.linearRampToValueAtTime(value, time),
                  },
                  get buffer() {
                    return source.buffer;
                  },
                  set buffer(value: unknown) {
                    source.buffer = value as AudioBuffer;
                  },
                  connect: (dest: unknown) => source.connect(dest as AudioNode),
                  start: (when: number, offset: number, duration: number) =>
                    source.start(when, offset, duration),
                };
              },
              createGain: () => {
                const node = ctx.createGain();
                return {
                  gain: {
                    setValueAtTime: (value: number, time: number) =>
                      node.gain.setValueAtTime(value, time),
                    linearRampToValueAtTime: (value: number, time: number) =>
                      node.gain.linearRampToValueAtTime(value, time),
                    cancelScheduledValues: (time: number) => node.gain.cancelScheduledValues(time),
                  },
                  connect: (dest: unknown) => node.connect(dest as AudioNode),
                };
              },
              startRendering: () =>
                ctx.startRendering().then((rendered) => ({
                  sampleRate: rendered.sampleRate,
                  numberOfChannels: rendered.numberOfChannels,
                  length: rendered.length,
                  getChannelData: (channel: number) => rendered.getChannelData(channel),
                })),
            };
          },
        },
        recorder: {
          createAudioGraph: (pcm) => createRecorderAudioGraph(pcm),
        },
      },
    });
    if (!result.accepted) {
      setIssues(result.issues);
      onNotice(`Export blocked: ${result.issues[0]?.message ?? "invalid export"}`);
      return;
    }
    if (result.warnings.length > 0) {
      onNotice(`Export queued with ${result.warnings.length} warning(s)`);
    } else {
      onNotice("Export queued");
    }
  }

  function downloadFor(jobId: string): void {
    const job = mp4ExportQueue.getSnapshot().jobs.find((j) => j.id === jobId);
    const blob = (job?.result as { blob?: Blob } | undefined)?.blob;
    if (!blob) return;
    const url = URL.createObjectURL(blob);
    setDownloads((prev) => ({ ...prev, [jobId]: url }));
    const a = document.createElement("a");
    a.href = url;
    a.download = `${projectName.replace(/\s+/g, "-").toLowerCase()}.mp4`;
    a.click();
  }

  const backendLabel =
    capabilities.preferred === "webcodecs"
      ? "H.264/AAC via WebCodecs (frame-exact)"
      : capabilities.preferred === "mediarecorder"
        ? `MP4 via MediaRecorder (${capabilities.mediaRecorderMp4Mime})`
        : "No MP4 backend — WebM storyboard fallback only";

  return (
    <section aria-label="Export MP4" className="mt-2 rounded-md border border-[var(--vicut-chrome-line)] p-2">
      <h2 style={{ marginTop: 0 }}>Export MP4</h2>
      <p style={{ fontSize: 12, opacity: 0.75, margin: "0 0 8px" }}>{backendLabel}</p>
      <div style={{ display: "flex", gap: 12, flexWrap: "wrap", alignItems: "end" }}>
        <label style={{ fontSize: 13 }}>
          Resolution
          <select
            value={settings.resolution}
            onChange={(e) => setSettings({ ...settings, resolution: e.target.value as Mp4ExportSettings["resolution"] })}
            style={{ display: "block" }}
          >
            {RESOLUTIONS.map((r) => (
              <option key={r.id} value={r.id}>
                {r.label}
              </option>
            ))}
          </select>
        </label>
        <label style={{ fontSize: 13 }}>
          FPS
          <select
            value={settings.fps}
            onChange={(e) => setSettings({ ...settings, fps: Number(e.target.value) })}
            style={{ display: "block" }}
          >
            {[24, 25, 30, 60].map((fps) => (
              <option key={fps} value={fps}>
                {fps}
              </option>
            ))}
          </select>
        </label>
        <label style={{ fontSize: 13 }}>
          Quality
          <select
            value={settings.quality}
            onChange={(e) => setSettings({ ...settings, quality: e.target.value as Mp4ExportSettings["quality"] })}
            style={{ display: "block" }}
          >
            <option value="low">Low</option>
            <option value="medium">Medium</option>
            <option value="high">High</option>
            <option value="custom">Custom</option>
          </select>
        </label>
        {settings.quality === "custom" ? (
          <label style={{ fontSize: 13 }}>
            Bitrate (Mbps)
            <input
              type="number"
              min={0.1}
              max={100}
              step={0.5}
              value={customBitrateMbps}
              onChange={(e) => setCustomBitrateMbps(e.target.value)}
              style={{ display: "block", width: 90 }}
            />
          </label>
        ) : null}
        <label style={{ fontSize: 13, display: "flex", gap: 4, alignItems: "center" }}>
          <input
            type="checkbox"
            checked={settings.audio}
            onChange={(e) => setSettings({ ...settings, audio: e.target.checked })}
          />
          Audio (AAC)
        </label>
        <span style={{ fontSize: 12, opacity: 0.75 }}>
          {spec.width}×{spec.height} · {spec.totalFrames} frames · {spec.durationSec.toFixed(2)}s
        </span>
      </div>
      <div style={{ display: "flex", gap: 8, marginTop: 8, flexWrap: "wrap" }}>
        <button type="button" onClick={runValidation}>
          Validate
        </button>
        <button
          type="button"
          disabled={capabilities.preferred === "none" || snap.jobs.some((j) => j.status === "running")}
          onClick={handleExport}
        >
          Export MP4
        </button>
        {snap.runningId ? (
          <button type="button" onClick={() => mp4ExportQueue.cancel(snap.runningId as string)}>
            Cancel running
          </button>
        ) : null}
      </div>
      {issues ? (
        <ul style={{ fontSize: 13, margin: "8px 0 0", paddingLeft: 18 }}>
          {issues.length === 0 ? <li>✅ Ready — no issues found.</li> : null}
          {issues.map((issue, i) => (
            <li key={i} style={{ color: issue.level === "error" ? "var(--destructive)" : "#92400e" }}>
              {issue.level === "error" ? "⛔" : "⚠️"} {issue.message}
            </li>
          ))}
        </ul>
      ) : null}
      {snap.jobs.length > 0 ? (
        <div style={{ marginTop: 8 }}>
          <strong style={{ fontSize: 13 }}>Render queue</strong>
          <ul style={{ fontSize: 13, margin: "4px 0 0", paddingLeft: 18 }}>
            {snap.jobs.map((job) => (
              <li key={job.id}>
                {job.name} — {job.status}
                {job.status === "running" || job.status === "queued"
                  ? ` (${job.progress.done}/${job.progress.total} ${job.progress.phase})`
                  : null}
                {job.status === "failed" && job.error ? ` — ${job.error}` : null}
                {job.result ? ` — ${(job.result.bytes / 1024).toFixed(0)} KB via ${job.result.backend}` : null}{" "}
                {job.status === "completed" && !downloads[job.id] ? (
                  <button type="button" onClick={() => downloadFor(job.id)}>
                    Download
                  </button>
                ) : null}
                {downloads[job.id] ? <a href={downloads[job.id]} download={`${projectName}.mp4`}>save again</a> : null}{" "}
                {job.status === "queued" || job.status === "running" ? (
                  <button type="button" onClick={() => mp4ExportQueue.cancel(job.id)}>
                    Cancel
                  </button>
                ) : null}
              </li>
            ))}
          </ul>
          <button type="button" onClick={() => mp4ExportQueue.clearFinished()} style={{ marginTop: 4 }}>
            Clear finished
          </button>
        </div>
      ) : null}
    </section>
  );
}
