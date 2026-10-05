/**
 * Mission 5 — durable media asset storage (Master Plan F1).
 *
 * Replaces session-only `objectURL` dependence with persistent asset bytes:
 * - Byte backends: OPFS (preferred) → IndexedDB (`assetBlobs` store) → memory.
 *   Bytes are keyed by stable `assetId`, apart from metadata.
 * - Metadata records (`assetMetas` store, IDB; memory fallback without IDB)
 *   carry hash, backend, and explicit `projectIds` links.
 * - SHA-256 content hashing gives hash-based deduplication: importing identical
 *   bytes returns the existing asset instead of storing a duplicate.
 * - Object URL lifecycle is centralized here (cache + revoke on drop/delete).
 * - Missing/corrupt bytes are reported explicitly (`AssetError`), never silent.
 *
 * Zero npm dependencies. Node-safe: every browser API is probed lazily behind
 * `typeof` guards, so unit tests run against the memory backend with real
 * SHA-256 (Node 26 webcrypto).
 *
 * Out of scope (later missions): proxies, transcoding, waveform caching.
 */
import { createMediaAsset, type MediaAsset, type MediaProbe } from "./media.ts";
import { evictDerivedCache } from "./mediacache.ts";
import {
  deleteAssetBlobIDB,
  deleteAssetMetaIDB,
  getAssetBlobIDB,
  isIndexedDBAvailable,
  listAssetMetasIDB,
  persistAssetMetaIDB,
  putAssetBlobIDB,
  type StoredAssetMeta,
} from "./persistence.ts";

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

export type AssetErrorCode =
  | "unavailable"
  | "missing"
  | "corrupt"
  | "quota"
  | "unsupported"
  | "invalid";

export class AssetError extends Error {
  code: AssetErrorCode;

  constructor(code: AssetErrorCode, message: string) {
    super(message);
    this.name = "AssetError";
    this.code = code;
  }
}

function mapStorageError(error: unknown, what: string): AssetError {
  if (error instanceof AssetError) return error;
  const name = error instanceof DOMException ? error.name : "";
  const message = error instanceof Error ? error.message : String(error);
  if (name === "QuotaExceededError" || /quota/i.test(message)) {
    return new AssetError("quota", `${what} failed: browser storage is full`);
  }
  return new AssetError("unavailable", `${what} failed: ${message}`);
}

// ---------------------------------------------------------------------------
// Byte backends
// ---------------------------------------------------------------------------

export type AssetBackendKind = "opfs" | "idb" | "memory";

interface ByteBackend {
  readonly kind: AssetBackendKind;
  put(id: string, data: ArrayBuffer): Promise<void>;
  get(id: string): Promise<ArrayBuffer | null>;
  /**
   * Cheap existence + size check WITHOUT reading content (OPFS file metadata;
   * memory map lookup; full read on IDB which has no metadata path).
   * Returns null when absent.
   */
  probe(id: string): Promise<{ size: number } | null>;
  delete(id: string): Promise<void>;
}

const memoryBlobs = new Map<string, ArrayBuffer>();

const memoryBackend: ByteBackend = {
  kind: "memory",
  put: async (id, data) => {
    memoryBlobs.set(id, data.slice(0));
  },
  get: async (id) => {
    const hit = memoryBlobs.get(id);
    return hit ? hit.slice(0) : null;
  },
  probe: async (id) => {
    const hit = memoryBlobs.get(id);
    return hit ? { size: hit.byteLength } : null;
  },
  delete: async (id) => {
    memoryBlobs.delete(id);
  },
};

const idbBackend: ByteBackend = {
  kind: "idb",
  put: (id, data) => putAssetBlobIDB(id, data),
  get: (id) => getAssetBlobIDB(id),
  // IDB has no metadata-without-value path: probe reads the row once and
  // reports its size (callers avoid a second read by using `get` next).
  probe: async (id) => {
    const data = await getAssetBlobIDB(id);
    return data ? { size: data.byteLength } : null;
  },
  delete: (id) => deleteAssetBlobIDB(id),
};

function opfsAvailable(): boolean {
  try {
    const nav = globalThis.navigator as Navigator | undefined;
    return !!nav?.storage?.getDirectory;
  } catch {
    return false;
  }
}

const OPFS_DIR = "vicut-assets";

function sanitizeId(id: string): string {
  return id.replace(/[^a-zA-Z0-9_-]/g, "_");
}

async function opfsDir(): Promise<FileSystemDirectoryHandle> {
  const nav = globalThis.navigator as Navigator;
  const root = await nav.storage.getDirectory();
  return root.getDirectoryHandle(OPFS_DIR, { create: true });
}

const opfsBackend: ByteBackend = {
  kind: "opfs",
  put: async (id, data) => {
    const dir = await opfsDir();
    const handle = await dir.getFileHandle(sanitizeId(id), { create: true });
    const writable = await handle.createWritable();
    try {
      await writable.write(data);
    } finally {
      await writable.close();
    }
  },
  get: async (id) => {
    const dir = await opfsDir();
    let handle: FileSystemFileHandle;
    try {
      handle = await dir.getFileHandle(sanitizeId(id));
    } catch {
      return null;
    }
    const file = await handle.getFile();
    return file.arrayBuffer();
  },
  // File metadata only — no content read.
  probe: async (id) => {
    const dir = await opfsDir();
    let handle: FileSystemFileHandle;
    try {
      handle = await dir.getFileHandle(sanitizeId(id));
    } catch {
      return null;
    }
    const file = await handle.getFile();
    return { size: file.size };
  },
  delete: async (id) => {
    const dir = await opfsDir();
    try {
      await dir.removeEntry(sanitizeId(id));
    } catch {
      // Idempotent: absent bytes count as deleted.
    }
  },
};

let testBackendOverride: ByteBackend | null = null;
let resolvedBackend: ByteBackend | null = null;

async function activeBackend(): Promise<ByteBackend> {
  if (testBackendOverride) return testBackendOverride;
  if (resolvedBackend) return resolvedBackend;
  if (opfsAvailable()) {
    try {
      await opfsDir();
      resolvedBackend = opfsBackend;
      return resolvedBackend;
    } catch {
      // OPFS present but unusable (e.g. private mode) — fall through.
    }
  }
  resolvedBackend = isIndexedDBAvailable() ? idbBackend : memoryBackend;
  return resolvedBackend;
}

/** Which byte backend new imports use in this environment. */
export async function getActiveBackendKind(): Promise<AssetBackendKind> {
  return (await activeBackend()).kind;
}

/** Read bytes from the backend recorded on the asset (not the active one). */
function backendFor(kind: AssetBackendKind): ByteBackend {
  if (kind === "opfs") return opfsBackend;
  if (kind === "idb") return idbBackend;
  return memoryBackend;
}

// ---------------------------------------------------------------------------
// Hashing
// ---------------------------------------------------------------------------

/** SHA-256 hex of asset bytes (dedupe key + integrity check). */
export async function sha256Hex(data: ArrayBuffer): Promise<string> {
  try {
    const subtle = globalThis.crypto?.subtle;
    if (!subtle) throw new Error("WebCrypto unavailable");
    const digest = await subtle.digest("SHA-256", data);
    return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
  } catch (error) {
    throw new AssetError(
      "unsupported",
      `hashing unavailable: ${error instanceof Error ? error.message : String(error)}`,
    );
  }
}

// ---------------------------------------------------------------------------
// Metadata records (hash + backend + explicit project links)
// ---------------------------------------------------------------------------

export interface StoredAssetRecord extends StoredAssetMeta {
  /** SHA-256 hex of the stored bytes ("" for pre-storage legacy rows). */
  hash: string;
  /** Where the bytes live ("none" for legacy rows without bytes). */
  backend: AssetBackendKind | "none";
  /** Projects this asset belongs to ([] = shared/legacy, loads everywhere). */
  projectIds: string[];
}

const memoryMetas = new Map<string, StoredAssetRecord>();

function normalizeRecord(row: unknown): StoredAssetRecord | null {
  if (!row || typeof row !== "object") return null;
  const r = row as Record<string, unknown>;
  if (typeof r.id !== "string" || !r.id) return null;
  if (typeof r.name !== "string" || typeof r.mimeType !== "string") return null;
  if (!Number.isFinite(r.sizeBytes) || typeof r.kind !== "string") return null;
  const backend = r.backend;
  const num = (v: unknown): number | undefined =>
    typeof v === "number" && Number.isFinite(v) ? v : undefined;
  const str = (v: unknown): string | undefined =>
    typeof v === "string" && v.trim() ? v : undefined;
  return {
    id: r.id,
    name: r.name,
    kind: r.kind as StoredAssetRecord["kind"],
    mimeType: r.mimeType,
    sizeBytes: r.sizeBytes as number,
    durationTicks: Number.isInteger(r.durationTicks) ? (r.durationTicks as number) : 0,
    width: num(r.width),
    height: num(r.height),
    fps: num(r.fps),
    codec: str(r.codec),
    container: str(r.container),
    audioChannels: num(r.audioChannels),
    audioSampleRate: num(r.audioSampleRate),
    createdAt: typeof r.createdAt === "string" ? r.createdAt : new Date(0).toISOString(),
    hash: typeof r.hash === "string" ? r.hash : "",
    backend: backend === "opfs" || backend === "idb" || backend === "memory" ? backend : "none",
    projectIds: Array.isArray(r.projectIds)
      ? (r.projectIds as unknown[]).filter((x): x is string => typeof x === "string")
      : [],
  };
}

async function readAllRecords(): Promise<StoredAssetRecord[]> {
  if (isIndexedDBAvailable()) {
    const rows = await listAssetMetasIDB();
    const out: StoredAssetRecord[] = [];
    for (const row of rows) {
      const rec = normalizeRecord(row);
      if (rec) out.push(rec);
    }
    return out;
  }
  return [...memoryMetas.values()];
}

async function readRecord(id: string): Promise<StoredAssetRecord | null> {
  if (isIndexedDBAvailable()) {
    const rows = await listAssetMetasIDB();
    const found = rows.find((r) => (r as { id?: string }).id === id);
    return found ? normalizeRecord(found) : null;
  }
  return memoryMetas.get(id) ?? null;
}

async function writeRecord(record: StoredAssetRecord): Promise<void> {
  if (isIndexedDBAvailable()) {
    await persistAssetMetaIDB(record as unknown as Parameters<typeof persistAssetMetaIDB>[0]);
    return;
  }
  memoryMetas.set(record.id, { ...record, projectIds: [...record.projectIds] });
}

async function removeRecord(id: string): Promise<void> {
  if (isIndexedDBAvailable()) {
    await deleteAssetMetaIDB(id);
    return;
  }
  memoryMetas.delete(id);
}

export async function listAssetRecords(): Promise<StoredAssetRecord[]> {
  return readAllRecords();
}

export async function getAssetRecord(id: string): Promise<StoredAssetRecord | null> {
  return readRecord(id);
}

export async function findAssetByHash(hash: string): Promise<StoredAssetRecord | null> {
  if (!hash) return null;
  const records = await readAllRecords();
  return records.find((r) => r.hash === hash) ?? null;
}

export async function linkAssetToProject(assetId: string, projectId: string): Promise<void> {
  const rec = await readRecord(assetId);
  if (!rec) throw new AssetError("missing", `asset not found: ${assetId}`);
  if (rec.projectIds.includes(projectId)) return;
  await writeRecord({ ...rec, projectIds: [...rec.projectIds, projectId] });
}

export async function unlinkAssetFromProject(assetId: string, projectId: string): Promise<void> {
  const rec = await readRecord(assetId);
  if (!rec) throw new AssetError("missing", `asset not found: ${assetId}`);
  if (!rec.projectIds.includes(projectId)) return;
  await writeRecord({ ...rec, projectIds: rec.projectIds.filter((p) => p !== projectId) });
}

// ---------------------------------------------------------------------------
// Object URL lifecycle (session-only, centralized)
// ---------------------------------------------------------------------------

const urlCache = new Map<string, string>();

function createObjectUrl(blob: Blob): string {
  try {
    const create = (globalThis.URL as unknown as { createObjectURL?: (b: Blob) => string })
      .createObjectURL;
    if (typeof create !== "function") throw new Error("URL.createObjectURL unavailable");
    return create.call(globalThis.URL, blob);
  } catch (error) {
    throw new AssetError(
      "unsupported",
      `object URLs unavailable: ${error instanceof Error ? error.message : String(error)}`,
    );
  }
}

function revokeObjectUrl(url: string): void {
  try {
    const revoke = (globalThis.URL as unknown as { revokeObjectURL?: (u: string) => void })
      .revokeObjectURL;
    revoke?.call(globalThis.URL, url);
  } catch {
    // Already revoked / unsupported — ignore.
  }
}

/** Read + size-check bytes for a record (throws `missing` / `corrupt`). */
async function readRecordBytes(record: StoredAssetRecord): Promise<ArrayBuffer> {
  if (!record.hash || record.backend === "none") {
    throw new AssetError("missing", `no stored bytes for asset: ${record.id} (reimport required)`);
  }
  const backend = backendFor(record.backend);
  let probed: { size: number } | null;
  try {
    probed = await backend.probe(record.id);
  } catch (error) {
    throw mapStorageError(error, `probe asset ${record.id}`);
  }
  if (!probed) throw new AssetError("missing", `stored bytes vanished for asset: ${record.id}`);
  if (probed.size !== record.sizeBytes) {
    throw new AssetError(
      "corrupt",
      `asset ${record.id} size mismatch: expected ${record.sizeBytes} bytes, found ${probed.size}`,
    );
  }
  let data: ArrayBuffer | null;
  try {
    data = await backend.get(record.id);
  } catch (error) {
    throw mapStorageError(error, `read asset ${record.id}`);
  }
  if (!data) throw new AssetError("missing", `stored bytes vanished for asset: ${record.id}`);
  if (data.byteLength !== record.sizeBytes) {
    throw new AssetError(
      "corrupt",
      `asset ${record.id} size mismatch: expected ${record.sizeBytes} bytes, found ${data.byteLength}`,
    );
  }
  return data;
}

/**
 * Session URL for an asset. Bytes are revalidated (probe + size) on every
 * call — even on cache hits — so a URL is never served for bytes that have
 * vanished or changed since the record was written. Callers that already hold
 * a `MediaAsset` should reuse its `objectUrl` instead of calling per frame.
 */
export async function getAssetObjectUrl(id: string): Promise<string> {
  const record = await readRecord(id);
  if (!record) {
    dropAssetObjectUrl(id);
    throw new AssetError("missing", `asset not found: ${id}`);
  }
  // Single validated read: the buffer in hand is the integrity proof, so it is
  // reused for Blob creation instead of reading twice.
  const data = await readRecordBytes(record);
  const hit = urlCache.get(id);
  if (hit) return hit;
  const url = createObjectUrl(new Blob([data], { type: record.mimeType }));
  urlCache.set(id, url);
  return url;
}

/** Revoke the cached URL for one asset (safe to call when absent). */
export function dropAssetObjectUrl(id: string): void {
  const url = urlCache.get(id);
  if (!url) return;
  urlCache.delete(id);
  revokeObjectUrl(url);
}

/** Revoke all cached URLs (project switch / teardown). */
export function dropAllAssetObjectUrls(): void {
  for (const id of [...urlCache.keys()]) dropAssetObjectUrl(id);
}

function toMediaAsset(record: StoredAssetRecord, objectUrl?: string): MediaAsset {
  return {
    id: record.id,
    name: record.name,
    kind: record.kind,
    mimeType: record.mimeType,
    sizeBytes: record.sizeBytes,
    durationTicks: record.durationTicks,
    width: record.width,
    height: record.height,
    fps: record.fps,
    codec: record.codec,
    container: record.container,
    audioChannels: record.audioChannels,
    audioSampleRate: record.audioSampleRate,
    objectUrl,
    createdAt: record.createdAt,
  };
}

/** Reconstruct a File from stored bytes (waveform decode, downloads). */
export async function getAssetFile(id: string): Promise<File> {
  const record = await readRecord(id);
  if (!record) throw new AssetError("missing", `asset not found: ${id}`);
  const data = await readRecordBytes(record);
  try {
    const Ctor = (globalThis as unknown as { File?: typeof File }).File;
    if (typeof Ctor !== "function") throw new Error("File unavailable");
    return new Ctor([data], record.name, { type: record.mimeType });
  } catch (error) {
    throw new AssetError(
      "unsupported",
      `file reconstruction unavailable: ${error instanceof Error ? error.message : String(error)}`,
    );
  }
}

// ---------------------------------------------------------------------------
// Import (bytes → hash → dedupe → persist)
// ---------------------------------------------------------------------------

export interface ImportMediaOptions {
  /** Owning project, or null for a shared (unlinked) bin entry. */
  projectId: string | null;
  /** Best-effort probe output (unknown stays unknown, never placeholder). */
  probe?: MediaProbe;
}

export interface ImportMediaResult {
  asset: MediaAsset;
  /** True when identical bytes were already stored (no duplicate written). */
  deduped: boolean;
}

export async function importMediaFile(file: File, opts: ImportMediaOptions): Promise<ImportMediaResult> {
  let data: ArrayBuffer;
  try {
    data = await file.arrayBuffer();
  } catch (error) {
    throw new AssetError(
      "invalid",
      `cannot read file ${file.name}: ${error instanceof Error ? error.message : String(error)}`,
    );
  }
  if (data.byteLength === 0) {
    throw new AssetError("invalid", `cannot import empty file: ${file.name}`);
  }
  const hash = await sha256Hex(data);

  const existing = await findAssetByHash(hash);
  if (existing) {
    if (opts.projectId) {
      try {
        await linkAssetToProject(existing.id, opts.projectId);
      } catch {
        // Link is best-effort; the stored asset itself is intact.
      }
    }
    const url = await getAssetObjectUrl(existing.id);
    return { asset: toMediaAsset(existing, url), deduped: true };
  }

  // Validate metadata BEFORE persisting any bytes.
  const staged = createMediaAsset({
    name: file.name,
    mimeType: file.type || "application/octet-stream",
    sizeBytes: file.size,
    durationTicks: opts.probe?.durationTicks,
    width: opts.probe?.width,
    height: opts.probe?.height,
    fps: opts.probe?.fps,
    codec: opts.probe?.codec,
    container: opts.probe?.container,
    audioChannels: opts.probe?.audioChannels,
    audioSampleRate: opts.probe?.audioSampleRate,
  });

  const backend = await activeBackend();
  try {
    await backend.put(staged.id, data);
  } catch (error) {
    throw mapStorageError(error, `store asset ${staged.id}`);
  }
  const record: StoredAssetRecord = {
    id: staged.id,
    name: staged.name,
    kind: staged.kind,
    mimeType: staged.mimeType,
    sizeBytes: staged.sizeBytes,
    durationTicks: staged.durationTicks,
    width: staged.width,
    height: staged.height,
    fps: staged.fps,
    codec: staged.codec,
    container: staged.container,
    audioChannels: staged.audioChannels,
    audioSampleRate: staged.audioSampleRate,
    createdAt: staged.createdAt,
    hash,
    backend: backend.kind,
    projectIds: opts.projectId ? [opts.projectId] : [],
  };
  try {
    await writeRecord(record);
  } catch (error) {
    try {
      await backend.delete(staged.id);
    } catch {
      // Best-effort rollback; the write error below is what matters.
    }
    throw mapStorageError(error, `store asset ${staged.id} metadata`);
  }
  const url = await getAssetObjectUrl(staged.id);
  return { asset: toMediaAsset(record, url), deduped: false };
}

// ---------------------------------------------------------------------------
// Read / verify / reconcile / delete
// ---------------------------------------------------------------------------

/** Raw bytes for an asset (throws `missing` / `corrupt` explicitly). */
export async function readAssetBytes(id: string): Promise<ArrayBuffer> {
  const record = await readRecord(id);
  if (!record) throw new AssetError("missing", `asset not found: ${id}`);
  return readRecordBytes(record);
}

/**
 * Relink a missing/legacy asset to a new file. Bytes are replaced UNDER THE
 * SAME stable id, so clips referencing `assetId` keep working — no project
 * data is rewritten. Metadata (name/size/probe/hash/backend) follows the new
 * file; project links and creation time are preserved.
 */
export async function relinkAsset(
  assetId: string,
  file: File,
  probe?: MediaProbe,
): Promise<MediaAsset> {
  const record = await readRecord(assetId);
  if (!record) throw new AssetError("missing", `asset not found: ${assetId}`);
  let data: ArrayBuffer;
  try {
    data = await file.arrayBuffer();
  } catch (error) {
    throw new AssetError(
      "invalid",
      `cannot read file ${file.name}: ${error instanceof Error ? error.message : String(error)}`,
    );
  }
  if (data.byteLength === 0) {
    throw new AssetError("invalid", `cannot relink to empty file: ${file.name}`);
  }
  const kind = record.kind;
  const staged = createMediaAsset({
    id: record.id,
    name: file.name,
    mimeType: file.type || record.mimeType,
    sizeBytes: file.size,
    durationTicks: probe?.durationTicks,
    width: probe?.width,
    height: probe?.height,
    fps: probe?.fps,
    codec: probe?.codec ?? record.codec,
    container: probe?.container,
    audioChannels: probe?.audioChannels,
    audioSampleRate: probe?.audioSampleRate,
  });
  if (staged.kind !== kind) {
    throw new AssetError(
      "invalid",
      `relink kind mismatch: asset is ${kind}, file is ${staged.kind}`,
    );
  }
  const hash = await sha256Hex(data);
  const backend = await activeBackend();
  try {
    await backend.put(record.id, data);
  } catch (error) {
    throw mapStorageError(error, `relink asset ${record.id}`);
  }
  // New content → stale peaks/thumbs must never serve again.
  await evictDerivedCache(record.id);
  const next: StoredAssetRecord = {
    ...record,
    name: staged.name,
    mimeType: staged.mimeType,
    sizeBytes: staged.sizeBytes,
    durationTicks: staged.durationTicks,
    width: staged.width,
    height: staged.height,
    fps: staged.fps,
    codec: staged.codec,
    container: staged.container,
    audioChannels: staged.audioChannels,
    audioSampleRate: staged.audioSampleRate,
    hash,
    backend: backend.kind,
  };
  try {
    await writeRecord(next);
  } catch (error) {
    throw mapStorageError(error, `relink asset ${record.id} metadata`);
  }
  dropAssetObjectUrl(record.id);
  const url = await getAssetObjectUrl(record.id);
  return toMediaAsset(next, url);
}

/**
 * Refresh stored probe fields from a fresh probe WITHOUT replacing bytes
 * (heals "unknown duration" once metadata becomes available). Clips are
 * never touched — already-placed durations stay as the user left them.
 */
export async function updateAssetProbe(assetId: string, probe: MediaProbe): Promise<MediaAsset> {
  const record = await readRecord(assetId);
  if (!record) throw new AssetError("missing", `asset not found: ${assetId}`);
  const next: StoredAssetRecord = {
    ...record,
    durationTicks:
      probe.durationTicks !== undefined && probe.durationTicks > 0
        ? Math.round(probe.durationTicks)
        : record.durationTicks,
    width: probe.width ?? record.width,
    height: probe.height ?? record.height,
    fps: probe.fps ?? record.fps,
    codec: probe.codec ?? record.codec,
    container: probe.container ?? record.container,
    audioChannels: probe.audioChannels ?? record.audioChannels,
    audioSampleRate: probe.audioSampleRate ?? record.audioSampleRate,
  };
  await writeRecord(next);
  return toMediaAsset(next, urlCache.get(assetId));
}

export type AssetHealth = "ok" | "missing" | "corrupt" | "legacy";

export interface AssetHealthReport {
  id: string;
  name: string;
  health: AssetHealth;
  detail?: string;
}

/** Full integrity re-check (size + SHA-256) for one asset. */
export async function verifyAsset(id: string): Promise<AssetHealthReport> {
  const record = await readRecord(id);
  if (!record) return { id, name: id, health: "missing", detail: "no metadata record" };
  if (!record.hash || record.backend === "none") {
    return { id, name: record.name, health: "legacy", detail: "pre-storage metadata, reimport required" };
  }
  let data: ArrayBuffer;
  try {
    data = await readRecordBytes(record);
  } catch (error) {
    return toAbsentReport(record.id, record.name, error);
  }
  const hash = await sha256Hex(data);
  if (hash !== record.hash) {
    return { id, name: record.name, health: "corrupt", detail: "SHA-256 mismatch" };
  }
  return { id, name: record.name, health: "ok" };
}

/**
 * Bytes that cannot be read are `missing` unless the size/hash proof shows
 * tampering (`corrupt`). An unreachable backend also reads as `missing` —
 * the asset cannot play either way, and the detail names the backend.
 */
function toAbsentReport(id: string, name: string, error: unknown): AssetHealthReport {
  if (
    error instanceof AssetError &&
    (error.code === "missing" || error.code === "corrupt" || error.code === "unavailable")
  ) {
    return {
      id,
      name,
      health: error.code === "corrupt" ? "corrupt" : "missing",
      detail: error.message,
    };
  }
  throw error;
}

/**
 * Health of every asset visible to a project (explicit links + shared/legacy).
 * Never throws for data problems — each asset reports its own status.
 */
export async function reconcileProjectAssets(projectId: string): Promise<AssetHealthReport[]> {
  const records = await readAllRecords();
  const out: AssetHealthReport[] = [];
  for (const record of records) {
    if (record.projectIds.length > 0 && !record.projectIds.includes(projectId)) continue;
    if (!record.hash || record.backend === "none") {
      out.push({
        id: record.id,
        name: record.name,
        health: "legacy",
        detail: "pre-storage metadata, reimport required",
      });
      continue;
    }
    try {
      await readRecordBytes(record);
      out.push({ id: record.id, name: record.name, health: "ok" });
    } catch (error) {
      out.push(toAbsentReport(record.id, record.name, error));
    }
  }
  return out;
}

export interface ProjectBin {
  /** Playable assets with fresh session URLs. */
  assets: MediaAsset[];
  /**
   * Scoped records WITHOUT playable bytes (missing/corrupt/legacy) as
   * URL-less rows, so the UI can render relink actions for them.
   */
  unavailable: MediaAsset[];
  missing: AssetHealthReport[];
  corrupt: AssetHealthReport[];
  legacy: AssetHealthReport[];
}

/**
 * Bin contents for a project after reload: playable assets resolve fresh
 * object URLs from stored bytes; missing/corrupt/legacy surface both as
 * URL-less `unavailable` rows (for relink UI) and as typed reports.
 */
export async function loadBinForProject(projectId: string): Promise<ProjectBin> {
  const records = await readAllRecords();
  const bin: ProjectBin = { assets: [], unavailable: [], missing: [], corrupt: [], legacy: [] };
  for (const record of records) {
    if (record.projectIds.length > 0 && !record.projectIds.includes(projectId)) continue;
    if (!record.hash || record.backend === "none") {
      const report: AssetHealthReport = {
        id: record.id,
        name: record.name,
        health: "legacy",
        detail: "pre-storage metadata, reimport required",
      };
      bin.legacy.push(report);
      bin.unavailable.push(toMediaAsset(record));
      continue;
    }
    try {
      const url = await getAssetObjectUrl(record.id);
      bin.assets.push(toMediaAsset(record, url));
    } catch (error) {
      const report = toAbsentReport(record.id, record.name, error);
      if (report.health === "corrupt") bin.corrupt.push(report);
      else bin.missing.push(report);
      bin.unavailable.push(toMediaAsset(record));
    }
  }
  return bin;
}

/** Delete bytes (all backends, best-effort) + metadata + cached URL + derived caches. */
export async function deleteStoredAsset(id: string): Promise<void> {
  dropAssetObjectUrl(id);
  await evictDerivedCache(id);
  for (const backend of [opfsBackend, idbBackend, memoryBackend]) {
    try {
      await backend.delete(id);
    } catch {
      // Byte deletion is idempotent; keep going.
    }
  }
  await removeRecord(id);
}

// ---------------------------------------------------------------------------
// Test hooks
// ---------------------------------------------------------------------------

export function __setByteBackendForTests(backend: ByteBackend | null): void {
  testBackendOverride = backend;
  resolvedBackend = null;
}

/** Shared memory backend (corruption/missing injection in tests). */
export function __getMemoryBackendForTests(): ByteBackend {
  return memoryBackend;
}

export function __resetAssetStorageForTests(): void {
  testBackendOverride = null;
  resolvedBackend = null;
  memoryBlobs.clear();
  memoryMetas.clear();
  for (const id of [...urlCache.keys()]) {
    urlCache.delete(id);
  }
}

export type { ByteBackend };
