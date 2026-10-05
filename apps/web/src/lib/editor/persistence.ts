/**
 * Local persistence — Mission 3 hardened.
 *
 * Layers (fast → durable):
 * 1. Sync cache: localStorage in browsers, in-memory Map in Node/SSR/tests.
 *    `save/load/list/deleteProjectLocal` stay sync so UI + autosave never block.
 * 2. IndexedDB (`vicut-db`): durable mirror of the CURRENT doc, written
 *    debounced after every sync save. `persist/load/list/delete*IDB` are async.
 *
 * Recovery: every successful sync save preserves the previously-saved valid
 * doc under `<key>.lastgood`. Corrupt/missing loads are reported as typed
 * statuses (never `null`-ambiguous) so the UI can offer restore instead of
 * silently replacing work with a blank project.
 *
 * Blob URLs (`objectUrl`) are session-only by design — IDB stores asset
 * METADATA, and the UI marks relinked assets until the file is reimported.
 * Project docs and media blobs stay separate: this module never stores blobs
 * (OPFS/blob work is a later mission).
 */
import { importProjectJSON, validateProject } from "./project.ts";
import { EditorValidationError } from "./types.ts";
import type { MediaAsset } from "./media.ts";
import type { Project } from "./types.ts";

const PREFIX = "vicut.project.";

type MemoryBackend = Map<string, string>;
const memory: MemoryBackend = new Map();

function hasLocalStorage(): boolean {
  try {
    return typeof globalThis.localStorage !== "undefined";
  } catch {
    return false;
  }
}

function writeRaw(key: string, value: string): void {
  if (hasLocalStorage()) {
    globalThis.localStorage.setItem(key, value);
  } else {
    memory.set(key, value);
  }
}

function readRaw(key: string): string | null {
  if (hasLocalStorage()) return globalThis.localStorage.getItem(key);
  return memory.get(key) ?? null;
}

function removeRaw(key: string): void {
  if (hasLocalStorage()) {
    globalThis.localStorage.removeItem(key);
  } else {
    memory.delete(key);
  }
}

function keyFor(id: string): string {
  return `${PREFIX}${id}`;
}

/** Sync-cache key holding the previously-saved valid doc (recovery source). */
function lastGoodKeyFor(id: string): string {
  return `${PREFIX}${id}.lastgood`;
}

function tryParseProject(raw: string): { project: Project } | { error: string } {
  try {
    return { project: importProjectJSON(raw) };
  } catch (error) {
    return { error: error instanceof Error ? error.message : "invalid project data" };
  }
}

/**
 * Save atomically (as far as the platform allows):
 * validate → serialize → write doc → preserve last-good → write index once.
 * Nothing is written when validation/serialization fails; a quota failure on
 * the doc write leaves the previous doc AND index untouched (no phantom
 * entries, no half-written docs).
 */
export function saveProjectLocal(project: Project): void {
  const issues = validateProject(project);
  if (issues.length > 0) {
    const first = issues[0];
    throw new EditorValidationError(first.code, `refusing to save invalid project: ${first.message}`, first.details);
  }
  // Serialize BEFORE touching storage so circular/BigInt payloads fail early.
  const encoded = JSON.stringify(project);
  const previousRaw = readRaw(keyFor(project.id));
  writeRaw(keyFor(project.id), encoded);
  // Preserve the last known valid snapshot for recovery. A corrupt/legacy
  // payload that still imports counts as recoverable history.
  if (previousRaw) {
    const parsed = tryParseProject(previousRaw);
    if ("project" in parsed) {
      try {
        writeRaw(lastGoodKeyFor(project.id), previousRaw);
      } catch {
        // lastgood is best-effort: the current doc is already safe above.
      }
    }
  }
  // Single index write (Mission 3: the old double-write is gone).
  const index = new Set(listProjectIds());
  index.add(project.id);
  writeRaw(`${PREFIX}__index`, JSON.stringify([...index]));
}

export function loadProjectLocal(id: string): Project | null {
  const result = loadProjectLocalDetailed(id);
  return result.status === "ok" ? result.project : null;
}

/** Typed load outcome — callers must handle `corrupt` explicitly. */
export type ProjectLoadResult =
  | { status: "ok"; project: Project }
  | { status: "missing" }
  | { status: "corrupt"; reason: string };

export function loadProjectLocalDetailed(id: string): ProjectLoadResult {
  const raw = readRaw(keyFor(id));
  if (!raw) return { status: "missing" };
  const parsed = tryParseProject(raw);
  if ("project" in parsed) return { status: "ok", project: parsed.project };
  return { status: "corrupt", reason: parsed.error };
}

/**
 * Last known valid snapshot from before the most recent save.
 * Returns null when there is no usable history (never throws).
 */
export function loadLastGoodLocal(id: string): Project | null {
  const raw = readRaw(lastGoodKeyFor(id));
  if (!raw) return null;
  const parsed = tryParseProject(raw);
  return "project" in parsed ? parsed.project : null;
}

/** Scan the backend for orphaned docs (index missing or corrupt). */
function scanBackendIds(): string[] {
  const ids: string[] = [];
  if (hasLocalStorage()) {
    try {
      const storage = globalThis.localStorage;
      for (let i = 0; i < storage.length; i++) {
        const key = storage.key(i);
        if (key && key.startsWith(PREFIX) && !key.endsWith("__index") && !key.endsWith(".lastgood")) {
          ids.push(key.slice(PREFIX.length));
        }
      }
    } catch {
      return [];
    }
    return ids;
  }
  for (const k of memory.keys()) {
    if (k.startsWith(PREFIX) && !k.endsWith("__index") && !k.endsWith(".lastgood")) {
      ids.push(k.slice(PREFIX.length));
    }
  }
  return ids;
}

function readIndexRaw(): string[] | null {
  const raw = readRaw(`${PREFIX}__index`);
  if (!raw) return null;
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return null;
    return (parsed as unknown[]).filter(
      (entry): entry is string => typeof entry === "string" && entry.length > 0,
    );
  } catch {
    return null;
  }
}

/**
 * Robust listing: index entries (order-preserved, garbage filtered) unioned
 * with a backend scan, so a lost/corrupt index never hides saved projects.
 * Never throws — returns [] only when the backend is truly empty/unreadable.
 */
export function listProjectIds(): string[] {
  const indexed = readIndexRaw();
  const scanned = scanBackendIds();
  if (!indexed) return [...new Set(scanned)];
  const merged = [...indexed];
  for (const id of scanned) {
    if (!merged.includes(id)) merged.push(id);
  }
  return merged;
}

export function deleteProjectLocal(id: string): void {
  removeRaw(keyFor(id));
  try {
    removeRaw(lastGoodKeyFor(id));
  } catch {
    // Best-effort: the current doc is already gone above.
  }
  // Rebuild the index from surviving docs so a corrupt index cannot wipe the
  // listing: the deleted id simply no longer scans.
  const survivors = new Set<string>();
  for (const survivor of readIndexRaw() ?? []) {
    if (survivor !== id && readRaw(keyFor(survivor)) !== null) survivors.add(survivor);
  }
  for (const survivor of scanBackendIds()) {
    if (survivor !== id) survivors.add(survivor);
  }
  writeRaw(`${PREFIX}__index`, JSON.stringify([...survivors]));
}

/** Test/SSR helper — clears the in-memory fallback. */
export function __clearMemoryBackend(): void {
  memory.clear();
}

// ---------------------------------------------------------------------------
// Phase 2 — IndexedDB durable mirror (async).
// ---------------------------------------------------------------------------

const DB_NAME = "vicut-db";
const DB_VERSION = 3;
const PROJECTS_STORE = "projects";
const ASSETS_STORE = "assetMetas";
/** Mission 5 — durable asset bytes, keyed by assetId, separate from metadata. */
const ASSET_BLOBS_STORE = "assetBlobs";
/** Mission 7 — persistent derived data (waveform peaks). */
const WAVEFORM_STORE = "waveformCache";
/** Mission 7 — persistent derived data (image thumbnails). */
const THUMB_STORE = "thumbBlobs";

/** Asset metadata safe to persist (blob URLs never leave the session). */
export type StoredAssetMeta = Omit<MediaAsset, "objectUrl">;

export function toStoredMeta(asset: MediaAsset): StoredAssetMeta {
  const { objectUrl: _dropped, ...meta } = asset;
  return meta;
}

export function isIndexedDBAvailable(): boolean {
  try {
    return typeof globalThis.indexedDB !== "undefined";
  } catch {
    return false;
  }
}

function openDB(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    if (!isIndexedDBAvailable()) {
      reject(new Error("indexedDB unavailable"));
      return;
    }
    const request = globalThis.indexedDB.open(DB_NAME, DB_VERSION);
    request.onupgradeneeded = () => {
      const db = request.result;
      if (!db.objectStoreNames.contains(PROJECTS_STORE)) {
        db.createObjectStore(PROJECTS_STORE, { keyPath: "id" });
      }
      if (!db.objectStoreNames.contains(ASSETS_STORE)) {
        db.createObjectStore(ASSETS_STORE, { keyPath: "id" });
      }
      // Mission 5 (v2): asset bytes live apart from metadata.
      if (!db.objectStoreNames.contains(ASSET_BLOBS_STORE)) {
        db.createObjectStore(ASSET_BLOBS_STORE, { keyPath: "id" });
      }
      // Mission 7 (v3): derived caches with an updatedAt index for pruning.
      for (const store of [WAVEFORM_STORE, THUMB_STORE]) {
        if (!db.objectStoreNames.contains(store)) {
          const created = db.createObjectStore(store, { keyPath: "id" });
          created.createIndex("byUpdatedAt", "updatedAt", { unique: false });
        }
      }
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error ?? new Error("indexedDB open failed"));
  });
}

function runStore<T>(
  db: IDBDatabase,
  store: string,
  mode: IDBTransactionMode,
  fn: (s: IDBObjectStore) => IDBRequest<T>,
): Promise<T> {
  return new Promise((resolve, reject) => {
    const transaction = db.transaction(store, mode);
    const result = fn(transaction.objectStore(store));
    result.onsuccess = () => resolve(result.result);
    result.onerror = () => reject(result.error ?? new Error("indexedDB request failed"));
    transaction.onabort = () => reject(transaction.error ?? new Error("indexedDB aborted"));
  });
}

async function withDB<T>(store: string, mode: IDBTransactionMode, fn: (s: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const db = await openDB();
  try {
    return await runStore(db, store, mode, fn);
  } finally {
    db.close();
  }
}

/** Durable write — surfaces quota/unavailable errors to the caller (no silent drops). */
export async function persistProjectIDB(project: Project): Promise<void> {
  const issues = validateProject(project);
  if (issues.length > 0) {
    const first = issues[0];
    throw new EditorValidationError(
      first.code,
      `refusing to persist invalid project: ${first.message}`,
      first.details,
    );
  }
  await withDB(PROJECTS_STORE, "readwrite", (s) =>
    s.put({ id: project.id, doc: project, updatedAt: project.updatedAt }),
  );
}

export async function loadProjectIDB(id: string): Promise<Project | null> {
  const result = await loadProjectIDBDetailed(id);
  return result.status === "ok" ? result.project : null;
}

/** Typed IDB load outcome — mirrors the sync cache. Rejects only when IDB itself fails. */
export async function loadProjectIDBDetailed(id: string): Promise<ProjectLoadResult> {
  const row = await withDB<{ id: string; doc: Project } | undefined>(
    PROJECTS_STORE,
    "readonly",
    (s) => s.get(id),
  );
  if (!row) return { status: "missing" };
  const parsed = tryParseProject(JSON.stringify(row.doc));
  if ("project" in parsed) return { status: "ok", project: parsed.project };
  return { status: "corrupt", reason: parsed.error };
}

export async function listProjectIdsIDB(): Promise<string[]> {
  const keys = await withDB<IDBValidKey[]>(PROJECTS_STORE, "readonly", (s) => s.getAllKeys());
  return keys.filter((k): k is string => typeof k === "string");
}

export async function deleteProjectIDB(id: string): Promise<void> {
  await withDB(PROJECTS_STORE, "readwrite", (s) => s.delete(id));
}

export async function persistAssetMetaIDB(asset: MediaAsset): Promise<void> {
  await withDB(ASSETS_STORE, "readwrite", (s) => s.put({ ...toStoredMeta(asset), id: asset.id }));
}

export async function listAssetMetasIDB(): Promise<StoredAssetMeta[]> {
  const rows = await withDB<StoredAssetMeta[]>(ASSETS_STORE, "readonly", (s) => s.getAll());
  return Array.isArray(rows) ? rows : [];
}

export async function deleteAssetMetaIDB(id: string): Promise<void> {
  await withDB(ASSETS_STORE, "readwrite", (s) => s.delete(id));
}

// ---------------------------------------------------------------------------
// Mission 5 — durable asset bytes (IDB fallback backend).
// Bytes are stored under `{ id, data: ArrayBuffer }`, apart from metadata.
// ---------------------------------------------------------------------------

/** Store asset bytes (IDB backend). Rejects when IDB is unavailable/quota-hit. */
export async function putAssetBlobIDB(id: string, data: ArrayBuffer): Promise<void> {
  await withDB(ASSET_BLOBS_STORE, "readwrite", (s) => s.put({ id, data }));
}

/** Retrieve asset bytes, or null when absent. Rejects when IDB itself fails. */
export async function getAssetBlobIDB(id: string): Promise<ArrayBuffer | null> {
  const row = await withDB<{ id: string; data: ArrayBuffer } | undefined>(
    ASSET_BLOBS_STORE,
    "readonly",
    (s) => s.get(id),
  );
  if (!row) return null;
  return row.data instanceof ArrayBuffer ? row.data : null;
}

export async function deleteAssetBlobIDB(id: string): Promise<void> {
  await withDB(ASSET_BLOBS_STORE, "readwrite", (s) => s.delete(id));
}

// ---------------------------------------------------------------------------
// Mission 7 — persistent derived caches (waveforms + thumbnails).
// Rows carry `updatedAt` so caches prune oldest-first under their caps.
// ---------------------------------------------------------------------------

export interface StoredWaveformRow {
  /** Asset id (store keyPath). */
  id: string;
  /** Content hash the peaks were computed from (invalidation key). */
  hash: string;
  buckets: number;
  peaks: number[];
  updatedAt: string;
  /** Row format version (reject unknown futures). */
  v: 1;
}

export interface StoredThumbRow {
  /** Asset id (store keyPath). */
  id: string;
  blob: Blob;
  mimeType: string;
  updatedAt: string;
}

export async function putWaveformRowIDB(row: StoredWaveformRow): Promise<void> {
  await withDB(WAVEFORM_STORE, "readwrite", (s) => s.put(row));
}

export async function getWaveformRowIDB(id: string): Promise<StoredWaveformRow | null> {
  const row = await withDB<StoredWaveformRow | undefined>(WAVEFORM_STORE, "readonly", (s) =>
    s.get(id),
  );
  return row ?? null;
}

export async function deleteWaveformRowIDB(id: string): Promise<void> {
  await withDB(WAVEFORM_STORE, "readwrite", (s) => s.delete(id));
}

export async function listWaveformRowsIDB(): Promise<StoredWaveformRow[]> {
  const rows = await withDB<StoredWaveformRow[]>(WAVEFORM_STORE, "readonly", (s) => s.getAll());
  return Array.isArray(rows) ? rows : [];
}

export async function putThumbRowIDB(row: StoredThumbRow): Promise<void> {
  await withDB(THUMB_STORE, "readwrite", (s) => s.put(row));
}

export async function getThumbRowIDB(id: string): Promise<StoredThumbRow | null> {
  const row = await withDB<StoredThumbRow | undefined>(THUMB_STORE, "readonly", (s) => s.get(id));
  return row ?? null;
}

export async function deleteThumbRowIDB(id: string): Promise<void> {
  await withDB(THUMB_STORE, "readwrite", (s) => s.delete(id));
}

export async function listThumbRowsIDB(): Promise<StoredThumbRow[]> {
  const rows = await withDB<StoredThumbRow[]>(THUMB_STORE, "readonly", (s) => s.getAll());
  return Array.isArray(rows) ? rows : [];
}

/**
 * One-time upgrade: copy every sync-cached project into IndexedDB.
 * Safe to call repeatedly — `put` overwrites. Corrupt entries are reported
 * (never silently dropped, never migrated).
 *
 * MISSION 38 — asset blobs: there is no legacy localStorage/OPFS blob store
 * in this codebase (blobs live only in IDB via putAssetBlobIDB, metas via
 * listAssetMetasIDB). The old loop re-copied IDB→IDB and inflated the
 * `assets` count. It now counts existing IDB blobs without rewriting them.
 */
export async function migrateLocalToIDB(): Promise<{ projects: number; assets: number; corrupt: string[] }> {
  let count = 0, assets = 0;
  const corrupt: string[] = [];
  for (const id of listProjectIds()) {
    const result = loadProjectLocalDetailed(id);
    if (result.status === "ok") {
      await persistProjectIDB(result.project);
      count += 1;
    } else if (result.status === "corrupt") {
      corrupt.push(id);
    }
  }
  for (const meta of await listAssetMetasIDB()) {
    try {
      const blob = await getAssetBlobIDB(meta.id);
      if (blob) assets += 1;
    } catch {
      // Best-effort: individual blob failures don't block migration.
    }
  }
  return { projects: count, assets, corrupt };
}

/** Test helpers — raw backend access for failure injection (see tests). */
export function __projectKeyForTests(id: string): string {
  return keyFor(id);
}

export function __writeRawForTests(key: string, value: string): void {
  writeRaw(key, value);
}

export function __readRawForTests(key: string): string | null {
  return readRaw(key);
}
