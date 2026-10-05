import { memo, useEffect, useRef, useState, useSyncExternalStore } from "react";
import {
  AssetError,
  acceptAttribute,
  codecFromMime,
  containerFor,
  createVoiceoverRecorder,
  deleteStoredAsset,
  editorStore,
  formatBytes,
  getAssetFile,
  getOrComputeWaveform,
  getThumbUrl,
  importMediaFile,
  isVoiceoverSupported,
  linkAssetToProject,
  peekThumbUrlClean,
  probeStrategyFor,
  relinkAsset,
  renderImageThumbnail,
  secondsToTicks,
  storeThumbBlob,
  subscribeThumbs,
  thumbsVersion,
  updateAssetProbe,
  type MediaAsset,
  type MediaProbe,
  type VoiceoverRecorder,
} from "#/lib/editor/index.ts";
import { useBinState } from "./useEditor.ts";
import { AssetContextMenu } from "./EditorContextMenus.tsx";
import { EmptyState } from "./FriendlyError.tsx";
import { t } from "#/lib/editor/index.ts";

/** Upper bound for full-decode audio probing (metadata only beyond this). */
const AUDIO_PROBE_DECODE_LIMIT = 100 * 1024 * 1024;

/** Best-effort video fps from the capture-stream track settings. */
function probeVideoFps(el: HTMLVideoElement): number | undefined {
  try {
    const capture = (
      el as HTMLVideoElement & { captureStream?: () => MediaStream }
    ).captureStream;
    if (typeof capture !== "function") return undefined;
    const tracks = capture.call(el).getVideoTracks();
    const fps = tracks[0]?.getSettings?.().frameRate;
    for (const t of tracks) t.stop();
    if (typeof fps === "number" && Number.isFinite(fps) && fps > 0) return fps;
    return undefined;
  } catch {
    return undefined;
  }
}

/** Audio channels/rate via decode (guarded: huge files keep unknown). */
async function probeAudioFormat(
  file: File,
): Promise<Pick<MediaProbe, "audioChannels" | "audioSampleRate" | "durationTicks">> {
  if (file.size > AUDIO_PROBE_DECODE_LIMIT) return {};
  try {
    const Ctor = window.AudioContext;
    if (typeof Ctor !== "function") return {};
    const ctx = new Ctor();
    try {
      const buffer = await ctx.decodeAudioData(await file.arrayBuffer());
      return {
        audioChannels: buffer.numberOfChannels,
        audioSampleRate: buffer.sampleRate,
        durationTicks: secondsToTicks(buffer.duration || 0),
      };
    } finally {
      void ctx.close().catch(() => {});
    }
  } catch {
    return {};
  }
}

/**
 * Mission 6 probe: duration, dimensions, fps (best-effort), container/codec
 * labels, and audio channels/rate where the platform provides them. Unknown
 * stays `undefined` — never a placeholder.
 */
function probeFile(file: File, url: string): Promise<MediaProbe> {
  return new Promise((resolve) => {
    const finish = (patch: MediaProbe): void => {
      resolve({
        container: containerFor(file.type, file.name),
        codec: codecFromMime(file.type),
        ...patch,
      });
    };
    const strategy = probeStrategyFor(file.type, file.name);
    if (strategy === "image") {
      const img = new Image();
      img.onload = () =>
        finish({ width: img.naturalWidth, height: img.naturalHeight, durationTicks: 0 });
      img.onerror = () => finish({});
      img.src = url;
      return;
    }
    if (strategy !== "video-element" && strategy !== "audio-element" && strategy !== "audio-decode") {
      finish({});
      return;
    }
    const kind = strategy === "video-element" ? "video" : "audio";
    const el = document.createElement(kind);
    el.preload = "metadata";
    const done = (patch: MediaProbe) => {
      URL.revokeObjectURL(el.src);
      resolve(patch);
    };
    el.onloadedmetadata = () => {
      const video = kind === "video" ? (el as HTMLVideoElement) : null;
      const base: MediaProbe = {
        durationTicks: secondsToTicks(el.duration || 0),
        width: video ? video.videoWidth || undefined : undefined,
        height: video ? video.videoHeight || undefined : undefined,
        fps: video ? probeVideoFps(video) : undefined,
      };
      if (kind === "audio") {
        void probeAudioFormat(file).then((audio) => {
          done({ ...base, ...audio });
        });
      } else {
        done(base);
      }
    };
    el.onerror = () => done({});
    el.src = url;
  });
}

/**
 * Mission 23 — memoized bin row. The panel re-renders on every thumb
 * arrival (`thumbsVersion`); without memo, N assets rebuild N rows per
 * arrival (O(N²) DOM churn for N imports). Rows compare asset ref +
 * thumbnail URL only — callbacks are behavior-stable (store singleton +
 * setState-backed notices), so excluding them from the comparison is safe.
 */
const BrowserRow = memo(
  function BrowserRow({
    asset,
    thumbUrl,
    onNotice,
    onRequestRelink,
  }: {
    asset: MediaAsset;
    thumbUrl: string | undefined;
    onNotice: (message: string) => void;
    onRequestRelink: (assetId: string) => void;
  }) {
    const [decoding, setDecoding] = useState(false);

    async function reprobe(): Promise<void> {
      try {
        const file = await getAssetFile(asset.id);
        const url = URL.createObjectURL(file);
        try {
          const probe = await probeFile(file, url);
          const updated = await updateAssetProbe(asset.id, probe);
          editorStore.updateAsset(asset.id, updated);
          onNotice(`Reprobed ${updated.name}`);
        } finally {
          URL.revokeObjectURL(url);
        }
      } catch (error) {
        onNotice(error instanceof Error ? error.message : "Reprobe failed");
      }
    }

    const thumb = asset.kind === "image" ? (thumbUrl ?? asset.objectUrl) : undefined;
    function place(): void {
      try {
        editorStore.placeAssetAtPlayhead(asset.id);
        const projectId = editorStore.getState().project?.id;
        if (projectId) {
          void linkAssetToProject(asset.id, projectId).catch(() => {});
        }
        onNotice(`Placed ${asset.name}`);
      } catch (error) {
        onNotice(error instanceof Error ? error.message : "Place failed");
      }
    }
    return (
      <li style={{ margin: "8px 0" }}>
      <AssetContextMenu assetId={asset.id} assetName={asset.name} onNotice={onNotice} onPlace={place}>
      <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
        {asset.kind === "image" && thumb ? (
          <img src={thumb} alt="" width={48} height={32} style={{ objectFit: "cover" }} />
        ) : (
          <span
            className="inline-flex items-center justify-center text-[10px] text-muted-foreground uppercase"
            style={{
              width: 48,
              height: 32,
              background: "var(--vicut-sunken)",
              border: "1px solid var(--vicut-chrome-line)",
              borderRadius: 3,
            }}
          >
            {asset.kind}
          </span>
        )}
        <span style={{ flex: 1, minWidth: 0 }}>
          <span style={{ display: "block", overflow: "hidden", textOverflow: "ellipsis" }}>
            {asset.name}
            {!asset.objectUrl ? (
              <span style={{ opacity: 0.6, fontSize: 11 }}> (offline)</span>
            ) : null}
          </span>
          <span style={{ opacity: 0.6, fontSize: 12 }}>
            {formatBytes(asset.sizeBytes)}
            {asset.width ? ` · ${asset.width}×${asset.height}` : ""}
            {asset.fps ? ` · ${asset.fps}fps` : ""}
            {asset.container ? ` · ${asset.container}` : ""}
            {asset.codec ? ` · ${asset.codec}` : ""}
            {asset.audioChannels ? ` · ${asset.audioChannels}ch` : ""}
            {asset.audioSampleRate ? ` · ${(asset.audioSampleRate / 1000).toFixed(1)}kHz` : ""}
          </span>
        </span>
        {!asset.objectUrl ? (
          <button
            type="button"
            title="Relink to a file (keeps timeline clips — same asset id)"
            onClick={() => onRequestRelink(asset.id)}
          >
            ⛓ Relink
          </button>
        ) : null}
        {asset.objectUrl && (asset.kind === "audio" || asset.kind === "video") && asset.durationTicks === 0 ? (
          <button type="button" title="Re-probe stored bytes for missing metadata" onClick={() => void reprobe()}>
            ↻ Reprobe
          </button>
        ) : null}
        <button
          type="button"
          title="Place at playhead"
          aria-label={`Place ${asset.name} at playhead`}
          onClick={place}
        >
          Place ▶
        </button>
        {asset.kind === "audio" || asset.kind === "video" ? (
          <button
            type="button"
            title="Waveform (cached after first decode)"
            aria-label={`Decode waveform for ${asset.name}`}
            disabled={decoding}
            onClick={() => {
              setDecoding(true);
              // Cached pipeline: stored bytes decode once, then memory +
              // durable cache serve instantly — including after reloads.
              void getOrComputeWaveform(asset.id)
                .then(({ peaks, source }) => {
                  onNotice(`Waveform: ${peaks.length} buckets (${source})`);
                })
                .catch((error: unknown) =>
                  onNotice(error instanceof Error ? error.message : "Decode failed"),
                )
                .finally(() => setDecoding(false));
            }}
          >
            {decoding ? "…" : "∿"}
          </button>
        ) : null}
        <button
          type="button"
          title="Delete stored asset (bytes + metadata)"
          aria-label={`Remove ${asset.name} from bin`}
          onClick={() => {
            editorStore.removeAsset(asset.id);
            // Durable delete surfaces failures instead of dropping silently.
            void deleteStoredAsset(asset.id).catch((error: unknown) =>
              onNotice(error instanceof Error ? error.message : "Stored delete failed"),
            );
          }}
        >
          ✕
        </button>
      </div>
      </AssetContextMenu>
      </li>
    );
  },
  (prev, next) => prev.asset === next.asset && prev.thumbUrl === next.thumbUrl,
);

export function BrowserPanel({ onNotice }: { onNotice: (message: string) => void }) {
  // Bin slice only: placing uses the playhead lazily inside the store action,
  // so transport ticks must not re-render this panel. The project id is read
  // imperatively at click time (no doc subscription) for the same reason.
  // Bin loading itself is owned by the route (see routes/editor.tsx), which
  // replaces the bin per project — bins never mix across projects.
  const { assets } = useBinState();
  // Thumbnail sessions: re-render when a generated thumb lands so rows swap
  // the full image URL for the small cached thumbnail (same visuals).
  useSyncExternalStore(subscribeThumbs, thumbsVersion, thumbsVersion);

  // Warm cached thumbnails after reloads: durable rows publish session URLs
  // without regenerating (video posters stay deferred — no seek pipeline yet).
  // Mission 23 — the skip-check uses the non-touching read so warming never
  // churns LRU order as a side effect; `getThumbUrl` records real recency.
  useEffect(() => {
    let cancelled = false;
    void (async () => {
      for (const a of assets) {
        if (cancelled) return;
        if (a.kind === "image" && !peekThumbUrlClean(a.id)) {
          try {
            await getThumbUrl(a.id);
          } catch {
            // No stored thumb — the row keeps the full object URL.
          }
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [assets]);
  const [busy, setBusy] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  /** Relink target: which unavailable asset the hidden picker resolves. */
  const relinkInputRef = useRef<HTMLInputElement>(null);
  const relinkTargetRef = useRef<string | null>(null);

  function requestRelink(assetId: string): void {
    relinkTargetRef.current = assetId;
    relinkInputRef.current?.click();
  }

  /** Relink flow: replacement bytes under the SAME id — clips keep working. */
  async function handleRelinkFiles(files: FileList | null): Promise<void> {
    const targetId = relinkTargetRef.current;
    relinkTargetRef.current = null;
    if (relinkInputRef.current) relinkInputRef.current.value = "";
    if (!files || files.length === 0 || !targetId) return;
    const file = files[0];
    const url = URL.createObjectURL(file);
    try {
      const probe = await probeFile(file, url);
      const asset = await relinkAsset(targetId, file, probe);
      editorStore.updateAsset(targetId, asset);
      onNotice(`Relinked ${asset.name} — timeline clips restored`);
    } catch (error) {
      onNotice(error instanceof Error ? error.message : "Relink failed");
    } finally {
      URL.revokeObjectURL(url);
    }
  }

  async function handleFiles(files: FileList | null) {
    if (!files || files.length === 0) return;
    setBusy(true);
    try {
      const projectId = editorStore.getState().project?.id ?? null;
      let imported = 0;
      let deduped = 0;
      for (const file of Array.from(files)) {
        const url = URL.createObjectURL(file);
        try {
          const meta = await probeFile(file, url);
          const { asset, deduped: dup } = await importMediaFile(file, {
            projectId,
            probe: {
              durationTicks: meta.durationTicks,
              width: meta.width,
              height: meta.height,
              fps: meta.fps,
              codec: meta.codec,
              container: meta.container,
              audioChannels: meta.audioChannels,
              audioSampleRate: meta.audioSampleRate,
            },
          });
          if (dup) deduped += 1;
          else imported += 1;
          const known = new Set(editorStore.getState().assets.map((a) => a.id));
          if (!known.has(asset.id)) {
            editorStore.addAsset(asset);
          }
          // Thumbnails for images generate from the import bytes (no re-read)
          // and persist for instant post-reload display.
          if (asset.kind === "image" && !dup) {
            void renderImageThumbnail(file)
              .then((thumb) => (thumb ? storeThumbBlob(asset.id, thumb) : null))
              .catch(() => {});
          }
        } catch (error) {
          onNotice(
            error instanceof AssetError
              ? `Rejected ${file.name}: ${error.message}`
              : error instanceof Error
                ? error.message
                : `Rejected ${file.name}`,
          );
        } finally {
          URL.revokeObjectURL(url);
        }
      }
      const parts: string[] = [];
      if (imported > 0) parts.push(`Imported ${imported} file(s) — bytes stored durably`);
      if (deduped > 0) parts.push(`${deduped} duplicate(s) linked to the stored asset`);
      onNotice(parts.length > 0 ? parts.join(" · ") : "Nothing imported");
    } finally {
      setBusy(false);
      if (inputRef.current) inputRef.current.value = "";
    }
  }

  return (
    <section aria-label="Media browser" className="rounded-md border border-[var(--vicut-chrome-line)] p-2">
      <h2 style={{ marginTop: 0 }}>Browser</h2>
      <label className="cursor-pointer rounded border border-[var(--vicut-chrome-line-strong)] bg-[var(--vicut-panel-raised)] px-2.5 py-1.5 text-[11px]">
        {busy ? "Storing…" : "+ Import media"}
        <input
          ref={inputRef}
          type="file"
          accept={acceptAttribute()}
          multiple
          hidden
          disabled={busy}
          onChange={(event) => void handleFiles(event.target.files)}
        />
      </label>
      <input
        ref={relinkInputRef}
        type="file"
        accept={acceptAttribute()}
        hidden
        onChange={(event) => void handleRelinkFiles(event.target.files)}
      />
      <VoiceoverSection onNotice={onNotice} />
      {assets.length === 0 ? (
        <EmptyState title={t("empty.binTitle")} hint={t("empty.binHint")} />
      ) : (
        <ul style={{ listStyle: "none", padding: 0 }}>
          {assets.map((asset) => (
            <BrowserRow
              key={asset.id}
              asset={asset}
              thumbUrl={
                asset.kind === "image" ? (peekThumbUrlClean(asset.id) ?? asset.objectUrl) : undefined
              }
              onNotice={onNotice}
              onRequestRelink={requestRelink}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

/**
 * Mission 20 — voiceover recording (platform-gated). Records through the
 * microphone, imports the take as a bin asset, and places it on an audio
 * lane at the playhead. Unsupported platforms get an honest note instead
 * of a dead button.
 */
function VoiceoverSection({ onNotice }: { onNotice: (message: string) => void }) {
  const [supported] = useState(() => {
    try {
      return isVoiceoverSupported();
    } catch {
      return false;
    }
  });
  const [recording, setRecording] = useState(false);
  const [busy, setBusy] = useState(false);
  const recRef = useRef<VoiceoverRecorder | null>(null);

  async function toggle(): Promise<void> {
    if (busy) return;
    if (recording) {
      const rec = recRef.current;
      if (!rec) {
        setRecording(false);
        return;
      }
      setBusy(true);
      try {
        const take = await rec.stop();
        recRef.current = null;
        setRecording(false);
        const file = new File([take.blob], `voiceover-${new Date().toISOString().replace(/[:.]/g, "-")}.webm`, {
          type: take.mimeType,
        });
        const url = URL.createObjectURL(file);
        try {
          const meta = await probeFile(file, url);
          const projectId = editorStore.getState().project?.id ?? null;
          const { asset } = await importMediaFile(file, {
            projectId,
            probe: {
              durationTicks: meta.durationTicks,
              width: meta.width,
              height: meta.height,
              fps: meta.fps,
              codec: meta.codec,
              container: meta.container,
              audioChannels: meta.audioChannels,
              audioSampleRate: meta.audioSampleRate,
            },
          });
          const known = new Set(editorStore.getState().assets.map((a) => a.id));
          if (!known.has(asset.id)) editorStore.addAsset(asset);
          editorStore.placeAssetAtPlayhead(asset.id);
          onNotice(`Voiceover placed (${(take.durationMs / 1000).toFixed(1)}s take)`);
        } finally {
          URL.revokeObjectURL(url);
        }
      } catch (error) {
        onNotice(error instanceof Error ? error.message : "Voiceover stop failed");
      } finally {
        setBusy(false);
      }
      return;
    }
    try {
      const rec = createVoiceoverRecorder();
      recRef.current = rec;
      await rec.start();
      setRecording(true);
      onNotice("Recording voiceover — press stop to place the take");
    } catch (error) {
      recRef.current = null;
      onNotice(error instanceof Error ? error.message : "Microphone unavailable");
    }
  }

  useEffect(() => {
    return () => {
      try {
        recRef.current?.dispose();
      } catch {
        // Ignore teardown failures.
      }
      recRef.current = null;
    };
  }, []);

  if (!supported) {
    return <p style={{ opacity: 0.6, fontSize: 12 }}>Voiceover unavailable on this platform.</p>;
  }
  return (
    <div style={{ marginTop: 8, display: "flex", gap: 8, alignItems: "center" }}>
      <button type="button" disabled={busy} onClick={() => void toggle()}>
        {recording ? "⏹ Stop voiceover" : "🎙 Record voiceover"}
      </button>
      {recording ? <span className="text-[11px] text-destructive">● recording…</span> : null}
    </div>
  );
}
