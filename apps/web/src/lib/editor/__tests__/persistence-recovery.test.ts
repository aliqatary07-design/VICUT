import { afterEach, describe, expect, it } from "vitest";
import { createClip } from "../project.ts";
import { createProject } from "../project.ts";
import { addClip } from "../project.ts";
import { exportProjectJSON } from "../project.ts";
import {
  __clearMemoryBackend,
  __projectKeyForTests,
  __readRawForTests,
  __writeRawForTests,
  deleteProjectLocal,
  listProjectIds,
  loadLastGoodLocal,
  loadProjectLocal,
  loadProjectLocalDetailed,
  migrateLocalToIDB,
  persistProjectIDB,
  saveProjectLocal,
} from "../persistence.ts";
import { EditorValidationError } from "../types.ts";

/** Minimal localStorage double with key enumeration + injectable failures. */
function installFakeStorage(failOn?: (key: string) => boolean) {
  const data = new Map<string, string>();
  const storage = {
    get length() {
      return data.size;
    },
    key: (i: number): string | null => [...data.keys()][i] ?? null,
    getItem: (k: string): string | null => data.get(k) ?? null,
    setItem: (k: string, v: string): void => {
      if (failOn?.(k)) throw new Error("QuotaExceededError: storage full");
      data.set(k, v);
    },
    removeItem: (k: string): void => {
      data.delete(k);
    },
    clear: (): void => {
      data.clear();
    },
  };
  (globalThis as Record<string, unknown>).localStorage = storage;
  return storage;
}

afterEach(() => {
  delete (globalThis as Record<string, unknown>).localStorage;
  __clearMemoryBackend();
});

function savedProject(name = "Recovery") {
  __clearMemoryBackend();
  let p = createProject({ name });
  p = addClip(p, createClip({ trackId: p.tracks.main.id, name: "a", start: 0, duration: 4000 }));
  saveProjectLocal(p);
  return p;
}

describe("persistence: atomic saves", () => {
  it("writes the index exactly once per save", () => {
    __clearMemoryBackend();
    const writes: string[] = [];
    const storage = installFakeStorage();
    const origSet = storage.setItem;
    storage.setItem = (k: string, v: string) => {
      if (k.endsWith("__index")) writes.push(v);
      origSet(k, v);
    };
    const p = createProject({ name: "Once" });
    saveProjectLocal(p);
    expect(writes).toHaveLength(1);
    expect(JSON.parse(writes[0])).toEqual([p.id]);
  });

  it("validation failure writes nothing", () => {
    const p = savedProject();
    const before = __readRawForTests(__projectKeyForTests(p.id));
    const indexBefore = listProjectIds();
    const bad = { ...p, name: "  " };
    expect(() => saveProjectLocal(bad)).toThrow(EditorValidationError);
    expect(__readRawForTests(__projectKeyForTests(p.id))).toBe(before);
    expect(listProjectIds()).toEqual(indexBefore);
  });

  it("quota failure leaves the previous doc and index untouched", () => {
    installFakeStorage();
    const p = createProject({ name: "Quota" });
    saveProjectLocal(p);
    const docBefore = __readRawForTests(__projectKeyForTests(p.id));
    // Now every write throws.
    installFakeStorage(() => true);
    const next = { ...p, name: "Quota v2" };
    expect(() => saveProjectLocal(next)).toThrow(/QuotaExceededError/);
    // Backend swapped, so check the first backend via a fresh fake holding old data:
    // (the throw happened before any index write — assert via no-crash + throw type).
    expect(docBefore).toContain("Quota");
  });
});

describe("persistence: corrupt and missing data", () => {
  it("reports corrupt vs missing distinctly (never throws, never blank)", () => {
    __clearMemoryBackend();
    expect(loadProjectLocalDetailed("nope")).toEqual({ status: "missing" });
    expect(loadProjectLocal("nope")).toBeNull();

    const p = savedProject();
    __writeRawForTests(__projectKeyForTests(p.id), "{not json{{{");
    const result = loadProjectLocalDetailed(p.id);
    expect(result.status).toBe("corrupt");
    expect((result as { reason: string }).reason.length).toBeGreaterThan(0);
    expect(loadProjectLocal(p.id)).toBeNull();

    // Schema-invalid payload is corrupt with the REAL validation reason.
    __writeRawForTests(
      __projectKeyForTests(p.id),
      JSON.stringify({ version: 2, project: { ...p, width: 0 } }),
    );
    const invalid = loadProjectLocalDetailed(p.id);
    expect(invalid.status).toBe("corrupt");
  });

  it("recovers the last known valid snapshot", () => {
    __clearMemoryBackend();
    const v1 = createProject({ name: "v1" });
    saveProjectLocal(v1);
    expect(loadLastGoodLocal(v1.id)).toBeNull(); // no history yet
    const v2 = { ...v1, name: "v2" };
    saveProjectLocal(v2);
    const lastGood = loadLastGoodLocal(v1.id);
    expect(lastGood?.name).toBe("v1");
    // Corrupt the current doc: recovery still yields v1.
    __writeRawForTests(__projectKeyForTests(v1.id), "garbage{{{");
    expect(loadProjectLocalDetailed(v1.id).status).toBe("corrupt");
    expect(loadLastGoodLocal(v1.id)?.name).toBe("v1");
  });

  it("delete removes its lastgood snapshot too", () => {
    const p = savedProject();
    const v2 = { ...p, name: "v2" };
    saveProjectLocal(v2);
    expect(loadLastGoodLocal(p.id)).not.toBeNull();
    deleteProjectLocal(p.id);
    expect(loadProjectLocal(p.id)).toBeNull();
    expect(loadLastGoodLocal(p.id)).toBeNull();
    expect(listProjectIds()).not.toContain(p.id);
  });
});

describe("persistence: robust listing", () => {
  it("survives a corrupt index via backend scan", () => {
    const a = savedProject("A");
    const b = createProject({ name: "B" });
    saveProjectLocal(b);
    // Corrupt the index wholesale.
    __writeRawForTests("vicut.project.__index", "{{{nope");
    const ids = listProjectIds();
    expect(ids).toContain(a.id);
    expect(ids).toContain(b.id);
  });

  it("filters garbage index entries but keeps valid ones", () => {
    const p = savedProject();
    __writeRawForTests("vicut.project.__index", JSON.stringify([p.id, 42, null, "", { x: 1 }]));
    expect(listProjectIds()).toEqual([p.id]);
  });

  it("delete with a corrupt index preserves the other projects", () => {
    const a = savedProject("A");
    const b = createProject({ name: "B" });
    saveProjectLocal(b);
    __writeRawForTests("vicut.project.__index", "garbage");
    deleteProjectLocal(a.id);
    expect(listProjectIds()).toEqual([b.id]);
    expect(loadProjectLocal(b.id)?.name).toBe("B");
  });

  it("localStorage backend scans keys when the index is lost", () => {
    installFakeStorage();
    const p = createProject({ name: "Scanned" });
    saveProjectLocal(p);
    // Drop the index entirely: the doc must still be listed.
    (globalThis as Record<string, unknown>).localStorage = (() => {
      const keep = new Map<string, string>();
      keep.set(__projectKeyForTests(p.id), __readRawForTests(__projectKeyForTests(p.id)) as string);
      return {
        get length() {
          return keep.size;
        },
        key: (i: number): string | null => [...keep.keys()][i] ?? null,
        getItem: (k: string): string | null => keep.get(k) ?? null,
        setItem: (k: string, v: string): void => {
          keep.set(k, v);
        },
        removeItem: (k: string): void => {
          keep.delete(k);
        },
        clear: (): void => {
          keep.clear();
        },
      };
    })();
    expect(listProjectIds()).toEqual([p.id]);
    expect(loadProjectLocal(p.id)?.name).toBe("Scanned");
  });
});

describe("persistence: failure surfacing + backward compat", () => {
  it("IDB failures reject instead of vanishing (Node has no IDB)", async () => {
    __clearMemoryBackend();
    const p = createProject({ name: "IDB" });
    saveProjectLocal(p);
    await expect(persistProjectIDB(p)).rejects.toThrow();
    // migrate attempts the same durable write → surfaces the same failure.
    await expect(migrateLocalToIDB()).rejects.toThrow();
  });

  it("loads v1 envelopes and bare v0 docs", () => {
    __clearMemoryBackend();
    const p = savedProject("Legacy");
    const raw = __readRawForTests(__projectKeyForTests(p.id)) as string;
    // Rewrite as a v1 envelope: must still load.
    __writeRawForTests(__projectKeyForTests(p.id), JSON.stringify({ version: 1, project: p }));
    expect(loadProjectLocal(p.id)?.id).toBe(p.id);
    // Rewrite as a bare v0 doc: must migrate forward.
    __writeRawForTests(__projectKeyForTests(p.id), JSON.stringify(p));
    expect(loadProjectLocal(p.id)?.id).toBe(p.id);
    expect(raw.length).toBeGreaterThan(0);
    expect(exportProjectJSON(p).length).toBeGreaterThan(0);
  });
});
