/**
 * Mission 6 — media ingest model.
 * Pure + zero-dep: file picking / object URLs / DOM probing live in
 * components (`BrowserPanel.probeFile`) and durable bytes in `assets.ts`;
 * this module owns the format registry, metadata validation, and
 * asset→clip mapping.
 */
import { generateId } from "./project.ts";
import { EditorValidationError } from "./types.ts";
import type { Clip } from "./types.ts";

export type MediaKind = "video" | "image" | "audio";

export interface MediaAsset {
  id: string;
  name: string;
  kind: MediaKind;
  mimeType: string;
  sizeBytes: number;
  /** For video/audio in ticks; 0 = unknown (stills always use 0 + kind image). */
  durationTicks: number;
  width?: number;
  height?: number;
  /** Video frame rate when determinable (best-effort probe, else undefined). */
  fps?: number;
  /** Codec label when determinable (e.g. from a `codecs=` mime parameter). */
  codec?: string;
  /** Container label (e.g. "mp4", "webm", "wav"). */
  container?: string;
  /** Audio channels / sample rate when determinable, else undefined. */
  audioChannels?: number;
  audioSampleRate?: number;
  /** Blob URL created by the component (not persisted). */
  objectUrl?: string;
  createdAt: string;
  /**
   * Mission 25 — proxy workflow link (absent = no proxy).
   * The lightweight rendition is a normal bin asset referenced by id;
   * preview may decode it when `useProxy`, export always renders the
   * original (see `proxy.ts`). Survives `toStoredMeta` (durable).
   */
  proxy?: ProxyLink;
  /**
   * Mission 25 — marks a bin asset as a proxy rendition of another asset
   * (absent = original media). Proxy-of-proxy chains are rejected.
   */
  proxyFor?: string;
}

/**
 * Mission 25 — proxy link on an original asset. `status` tracks the
 * background transcode (`pending` while generating); only `ready` links
 * with the proxy asset present in the bin resolve for playback.
 */
export interface ProxyLink {
  proxyAssetId: string;
  status: ProxyStatus;
  /** Whether preview/playback prefers the proxy when ready. */
  useProxy: boolean;
  /** Proxy rendition dimensions (informational, absent = unknown). */
  width?: number;
  height?: number;
}

export type ProxyStatus = "pending" | "ready" | "failed";

/**
 * Best-effort probe output. Every field is optional: unknown stays unknown
 * (explicit `undefined`) instead of a placeholder value. `container` defaults
 * from the registry; the rest only when the platform really provided them.
 */
export interface MediaProbe {
  durationTicks?: number;
  width?: number;
  height?: number;
  fps?: number;
  codec?: string;
  container?: string;
  audioChannels?: number;
  audioSampleRate?: number;
}

type ProbeStrategy = "video-element" | "audio-element" | "audio-decode" | "image";

interface FormatEntry {
  kind: MediaKind;
  /** Canonical container label. */
  container: string;
  /** Representative mime types (first = canonical). */
  mimes: string[];
  probe: ProbeStrategy;
}

/**
 * Supported formats. One table drives `inferKind`, the file-picker accept
 * string, container labels, and probe routing — add a row (plus a probe
 * path) to extend support. Unlisted inputs are rejected, never guessed.
 */
const FORMAT_REGISTRY: Record<string, FormatEntry> = {
  mp4: { kind: "video", container: "mp4", mimes: ["video/mp4"], probe: "video-element" },
  webm: { kind: "video", container: "webm", mimes: ["video/webm"], probe: "video-element" },
  mov: { kind: "video", container: "quicktime", mimes: ["video/quicktime"], probe: "video-element" },
  mkv: { kind: "video", container: "matroska", mimes: ["video/x-matroska"], probe: "video-element" },
  ogv: { kind: "video", container: "ogg", mimes: ["video/ogg"], probe: "video-element" },
  png: { kind: "image", container: "png", mimes: ["image/png"], probe: "image" },
  jpg: { kind: "image", container: "jpeg", mimes: ["image/jpeg"], probe: "image" },
  jpeg: { kind: "image", container: "jpeg", mimes: ["image/jpeg"], probe: "image" },
  webp: { kind: "image", container: "webp", mimes: ["image/webp"], probe: "image" },
  gif: { kind: "image", container: "gif", mimes: ["image/gif"], probe: "image" },
  mp3: { kind: "audio", container: "mp3", mimes: ["audio/mpeg"], probe: "audio-decode" },
  wav: { kind: "audio", container: "wav", mimes: ["audio/wav"], probe: "audio-decode" },
  ogg: { kind: "audio", container: "ogg", mimes: ["audio/ogg"], probe: "audio-decode" },
  weba: { kind: "audio", container: "webm", mimes: ["audio/webm"], probe: "audio-decode" },
  m4a: { kind: "audio", container: "mp4", mimes: ["audio/mp4"], probe: "audio-decode" },
  aac: { kind: "audio", container: "aac", mimes: ["audio/aac"], probe: "audio-decode" },
};

function extensionOf(fileName: string): string {
  return fileName.split(".").pop()?.toLowerCase() ?? "";
}

/** Registry lookup by extension ("" when unlisted). */
export function formatForExtension(ext: string): FormatEntry | null {
  return FORMAT_REGISTRY[ext.toLowerCase()] ?? null;
}

function stripCodecParam(mimeType: string): string {
  return mimeType.split(";")[0]?.trim().toLowerCase() ?? "";
}

/** `codecs="avc1.…"` parameter from a mime type, when present. */
export function codecFromMime(mimeType: string): string | undefined {
  const match = mimeType.match(/codecs\s*=\s*"?([^",;]+)/i);
  const codec = match?.[1]?.trim();
  return codec ? codec : undefined;
}

export function inferKind(mimeType: string, fileName: string): MediaKind | null {
  const mime = stripCodecParam(mimeType);
  for (const entry of Object.values(FORMAT_REGISTRY)) {
    if (entry.mimes.includes(mime)) return entry.kind;
  }
  return formatForExtension(extensionOf(fileName))?.kind ?? null;
}

/** Container label for a file (extension first, mime fallback). */
export function containerFor(mimeType: string, fileName: string): string | undefined {
  const fromExt = formatForExtension(extensionOf(fileName));
  if (fromExt) return fromExt.container;
  const mime = stripCodecParam(mimeType);
  for (const entry of Object.values(FORMAT_REGISTRY)) {
    if (entry.mimes.includes(mime)) return entry.container;
  }
  return undefined;
}

/** Probe routing for a file (null = unsupported). */
export function probeStrategyFor(mimeType: string, fileName: string): ProbeStrategy | null {
  const mime = stripCodecParam(mimeType);
  for (const entry of Object.values(FORMAT_REGISTRY)) {
    if (entry.mimes.includes(mime)) return entry.probe;
  }
  return formatForExtension(extensionOf(fileName))?.probe ?? null;
}

/** File-picker accept attribute derived from the registry (single source). */
export function acceptAttribute(): string {
  const mimes = new Set<string>();
  for (const entry of Object.values(FORMAT_REGISTRY)) {
    for (const mime of entry.mimes) mimes.add(mime);
  }
  return [...mimes].join(",");
}

const MAX_BYTES = 2 * 1024 * 1024 * 1024; // 2 GiB sanity cap

function assertProbeField(value: unknown, what: string, check: (v: number) => boolean): void {
  if (value === undefined) return;
  if (typeof value !== "number" || !check(value)) {
    throw new EditorValidationError("INVALID_DURATION", `invalid probed ${what}`);
  }
}

export function createMediaAsset(input: {
  id?: string;
  name: string;
  mimeType: string;
  sizeBytes: number;
  durationTicks?: number;
  width?: number;
  height?: number;
  fps?: number;
  codec?: string;
  container?: string;
  audioChannels?: number;
  audioSampleRate?: number;
  objectUrl?: string;
}): MediaAsset {
  const name = input.name.trim();
  if (!name) throw new EditorValidationError("EMPTY_NAME", "asset name must not be empty");
  const kind = inferKind(input.mimeType, input.name);
  if (!kind) {
    throw new EditorValidationError("INVALID_CANVAS", `unsupported media type: ${input.mimeType || "unknown"}`);
  }
  if (!Number.isFinite(input.sizeBytes) || input.sizeBytes < 0 || input.sizeBytes > MAX_BYTES) {
    throw new EditorValidationError("INVALID_CANVAS", "invalid file size");
  }
  const durationTicks = Math.max(0, Math.round(input.durationTicks ?? 0));
  assertProbeField(input.fps, "fps", (v) => Number.isFinite(v) && v > 0);
  if (input.codec !== undefined && !input.codec.trim()) {
    throw new EditorValidationError("INVALID_DURATION", "probed codec must be a non-empty string");
  }
  if (input.container !== undefined && !input.container.trim()) {
    throw new EditorValidationError("INVALID_DURATION", "probed container must be a non-empty string");
  }
  assertProbeField(input.audioChannels, "audio channels", (v) => Number.isInteger(v) && v > 0);
  assertProbeField(input.audioSampleRate, "audio sample rate", (v) => Number.isInteger(v) && v > 0);
  if (input.width !== undefined && (!Number.isInteger(input.width) || input.width <= 0)) {
    throw new EditorValidationError("INVALID_DURATION", "probed width must be a positive integer");
  }
  if (input.height !== undefined && (!Number.isInteger(input.height) || input.height <= 0)) {
    throw new EditorValidationError("INVALID_DURATION", "probed height must be a positive integer");
  }
  return {
    id: input.id ?? generateId("asset"),
    name,
    kind,
    mimeType: input.mimeType,
    sizeBytes: Math.round(input.sizeBytes),
    durationTicks,
    width: input.width,
    height: input.height,
    fps: input.fps,
    codec: input.codec?.trim() || undefined,
    container: input.container?.trim() || undefined,
    audioChannels: input.audioChannels,
    audioSampleRate: input.audioSampleRate,
    objectUrl: input.objectUrl,
    createdAt: new Date().toISOString(),
  };
}

/** Default hold for stills placed on the timeline (5s editorial policy). */
export const STILL_HOLD_TICKS = 600_000;

/**
 * Duration a placed clip should get for this asset.
 * Stills hold 5s by policy; A/V uses the probed duration. An unknown A/V
 * duration is an explicit error (reprobe/reimport) — Mission 6 removed the
 * old permanent 4s placeholder that silently baked guesses into timelines.
 */
export function placementDuration(asset: MediaAsset): number {
  if (asset.kind === "image") return STILL_HOLD_TICKS;
  if (asset.durationTicks > 0) return asset.durationTicks;
  throw new EditorValidationError(
    "INVALID_DURATION",
    `unknown duration for ${asset.name} — reprobe or reimport before placing`,
    { assetId: asset.id },
  );
}

/** Preferred lane for a new asset. */
export function preferredLane(asset: MediaAsset): "main" | "audio" {
  return asset.kind === "audio" ? "audio" : "main";
}

/**
 * Clip→asset resolution by stable identity ONLY. Clips without an `assetId`
 * (hand-made/scripted) resolve to `undefined` so callers render a name card;
 * same-name assets never match (Mission 6 removed the name fallback).
 */
export function findAssetForClip(assets: MediaAsset[], clip: Clip): MediaAsset | undefined {
  if (!clip.assetId) return undefined;
  return assets.find((a) => a.id === clip.assetId);
}

/**
 * Mission 23 — O(1) asset index for hot per-frame lookups (preview layers,
 * compositor, export painter). Build once per asset-array identity and
 * reuse across the 60Hz scrub path instead of scanning the bin per layer.
 * WeakMap-keyed so replaced bins never pin old arrays.
 */
const assetIndexCache = new WeakMap<MediaAsset[], Map<string, MediaAsset>>();

export function assetIndexFor(assets: MediaAsset[]): Map<string, MediaAsset> {
  const cached = assetIndexCache.get(assets);
  if (cached) return cached;
  const index = new Map<string, MediaAsset>();
  for (const a of assets) {
    if (!index.has(a.id)) index.set(a.id, a);
  }
  assetIndexCache.set(assets, index);
  return index;
}

/** Indexed variant of `findAssetForClip` (identical semantics, O(1)). */
export function findAssetForClipIndexed(
  index: Map<string, MediaAsset>,
  clip: Pick<Clip, "assetId">,
): MediaAsset | undefined {
  if (!clip.assetId) return undefined;
  return index.get(clip.assetId);
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value >= 100 ? 0 : 1)} ${units[unit]}`;
}
