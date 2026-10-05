import { afterEach, describe, expect, it } from "vitest";
import {
  AssetError,
  __getMemoryBackendForTests,
  __resetAssetStorageForTests,
  deleteStoredAsset,
  findAssetByHash,
  getActiveBackendKind,
  getAssetFile,
  getAssetObjectUrl,
  getAssetRecord,
  importMediaFile,
  linkAssetToProject,
  loadBinForProject,
  readAssetBytes,
  reconcileProjectAssets,
  sha256Hex,
  unlinkAssetFromProject,
  verifyAsset,
} from "../assets.ts";
import { createEditorStore } from "../store.ts";

afterEach(() => {
  __resetAssetStorageForTests();
});

function bytes(text: string): ArrayBuffer {
  return new TextEncoder().encode(text).buffer as ArrayBuffer;
}

function file(name: string, type: string, text: string): File {
  return new File([bytes(text)], name, { type });
}

describe("asset storage: import + retrieval", () => {
  it("stores bytes durably and reads them back identically", async () => {
    const { asset, deduped } = await importMediaFile(file("a.mp4", "video/mp4", "frame-data-1"), {
      projectId: "projA",
    });
    expect(deduped).toBe(false);
    expect(asset.name).toBe("a.mp4");
    expect(asset.kind).toBe("video");
    expect(asset.objectUrl).toBeTruthy();

    const back = await readAssetBytes(asset.id);
    expect(Buffer.from(back).toString()).toBe("frame-data-1");

    const record = await getAssetRecord(asset.id);
    expect(record?.hash).toBe(await sha256Hex(bytes("frame-data-1")));
    expect(record?.projectIds).toEqual(["projA"]);
  });

  it("rejects invalid files by construction", async () => {
    await expect(
      importMediaFile(file("x.zip", "application/zip", "nope"), { projectId: null }),
    ).rejects.toThrow();
    await expect(
      importMediaFile(new File([], "empty.mp4", { type: "video/mp4" }), { projectId: null }),
    ).rejects.toThrow();
  });

  it("uses the memory backend in Node (no OPFS/IDB)", async () => {
    expect(await getActiveBackendKind()).toBe("memory");
  });
});

describe("asset storage: reload survival", () => {
  it("assets resolve fresh URLs after a simulated reload", async () => {
    const first = await importMediaFile(file("r.mp4", "video/mp4", "reload-me"), {
      projectId: "projR",
    });
    // Simulate reload: drop session URLs + bin, keep durable backends.
    const { dropAllAssetObjectUrls } = await import("../assets.ts");
    dropAllAssetObjectUrls();
    const store = createEditorStore(null);
    store.newProject("R");
    store.setBinAssets([]);

    const bin = await loadBinForProject("projR");
    expect(bin.assets).toHaveLength(1);
    expect(bin.missing).toEqual([]);
    expect(bin.corrupt).toEqual([]);
    expect(bin.assets[0].id).toBe(first.asset.id);
    expect(bin.assets[0].objectUrl).toBeTruthy();
    const back = await readAssetBytes(first.asset.id);
    expect(Buffer.from(back).toString()).toBe("reload-me");
  });
});

describe("asset storage: duplicates", () => {
  it("identical bytes dedupe to the existing asset", async () => {
    const first = await importMediaFile(file("one.mp4", "video/mp4", "same-bytes"), {
      projectId: "projA",
    });
    const second = await importMediaFile(file("two.mp4", "video/mp4", "same-bytes"), {
      projectId: "projA",
    });
    expect(second.deduped).toBe(true);
    expect(second.asset.id).toBe(first.asset.id);

    // Linking a second project shares the bytes explicitly.
    const third = await importMediaFile(file("three.mp4", "video/mp4", "same-bytes"), {
      projectId: "projB",
    });
    expect(third.asset.id).toBe(first.asset.id);
    const record = await getAssetRecord(first.asset.id);
    expect(record?.projectIds.slice().sort()).toEqual(["projA", "projB"]);
  });

  it("findAssetByHash locates stored bytes", async () => {
    const { asset } = await importMediaFile(file("h.mp4", "video/mp4", "hash-me"), {
      projectId: null,
    });
    const record = await getAssetRecord(asset.id);
    expect(await findAssetByHash(record?.hash ?? "")).not.toBeNull();
    expect(await findAssetByHash("deadbeef")).toBeNull();
  });
});

describe("asset storage: missing + corrupt", () => {
  it("vanished bytes report missing explicitly", async () => {
    const { asset } = await importMediaFile(file("m.mp4", "video/mp4", "here-today"), {
      projectId: "projM",
    });
    await __getMemoryBackendForTests().delete(asset.id);

    await expect(readAssetBytes(asset.id)).rejects.toMatchObject({ name: "AssetError" });
    const report = await verifyAsset(asset.id);
    expect(report.health).toBe("missing");

    const bin = await loadBinForProject("projM");
    expect(bin.assets).toEqual([]);
    expect(bin.missing.map((m) => m.id)).toEqual([asset.id]);
  });

  it("tampered bytes report corrupt explicitly", async () => {
    const { asset } = await importMediaFile(file("c.mp4", "video/mp4", "pristine-content"), {
      projectId: "projC",
    });
    // Same length, different bytes → SHA-256 mismatch (size check passes).
    await __getMemoryBackendForTests().put(asset.id, bytes("tampered-content!!"));
    const report = await verifyAsset(asset.id);
    expect(report.health).toBe("corrupt");

    const bin = await loadBinForProject("projC");
    expect(bin.assets).toEqual([]);
    expect(bin.corrupt.map((m) => m.id)).toEqual([asset.id]);

    // Truncated bytes → size-mismatch corrupt.
    await __getMemoryBackendForTests().put(asset.id, bytes("short"));
    await expect(readAssetBytes(asset.id)).rejects.toMatchObject({ code: "corrupt" });
  });

  it("unknown ids are missing, not crashes", async () => {
    await expect(readAssetBytes("ghost")).rejects.toBeInstanceOf(AssetError);
    expect((await verifyAsset("ghost")).health).toBe("missing");
    expect(await getAssetRecord("ghost")).toBeNull();
  });
});

describe("asset storage: deletion", () => {
  it("deletes bytes + metadata + cached URL", async () => {
    const { asset } = await importMediaFile(file("d.mp4", "video/mp4", "bye"), {
      projectId: "projD",
    });
    const url = await getAssetObjectUrl(asset.id);
    expect(url.startsWith("blob:")).toBe(true);

    await deleteStoredAsset(asset.id);
    expect(await getAssetRecord(asset.id)).toBeNull();
    expect(await findAssetByHash(await sha256Hex(bytes("bye")))).toBeNull();
    await expect(readAssetBytes(asset.id)).rejects.toMatchObject({ code: "missing" });
    // URL cache dropped: resolving again fails instead of returning a stale URL.
    await expect(getAssetObjectUrl(asset.id)).rejects.toMatchObject({ code: "missing" });
  });

  it("deleting an unknown asset is a no-op success", async () => {
    await expect(deleteStoredAsset("ghost")).resolves.toBeUndefined();
  });
});

describe("asset storage: project scoping", () => {
  it("bins never mix across projects", async () => {
    const a = await importMediaFile(file("a.mp4", "video/mp4", "AAA"), { projectId: "projA" });
    const b = await importMediaFile(file("b.mp4", "video/mp4", "BBB"), { projectId: "projB" });

    const binA = await loadBinForProject("projA");
    const binB = await loadBinForProject("projB");
    expect(binA.assets.map((x) => x.id)).toEqual([a.asset.id]);
    expect(binB.assets.map((x) => x.id)).toEqual([b.asset.id]);

    await linkAssetToProject(b.asset.id, "projA");
    expect((await loadBinForProject("projA")).assets.map((x) => x.id).sort()).toEqual(
      [a.asset.id, b.asset.id].sort(),
    );
    await unlinkAssetFromProject(b.asset.id, "projA");
    expect((await loadBinForProject("projA")).assets.map((x) => x.id)).toEqual([a.asset.id]);
  });

  it("unlinked imports are shared (backward compatible)", async () => {
    const { asset } = await importMediaFile(file("s.mp4", "video/mp4", "shared"), {
      projectId: null,
    });
    expect((await loadBinForProject("any-project")).assets.map((x) => x.id)).toEqual([asset.id]);
  });

  it("reconcile reports per-asset health without throwing", async () => {
    const ok = await importMediaFile(file("ok.mp4", "video/mp4", "fine"), { projectId: "projH" });
    const gone = await importMediaFile(file("gone.mp4", "video/mp4", "vanish"), {
      projectId: "projH",
    });
    await __getMemoryBackendForTests().delete(gone.asset.id);
    const report = await reconcileProjectAssets("projH");
    expect(report.find((r) => r.id === ok.asset.id)?.health).toBe("ok");
    expect(report.find((r) => r.id === gone.asset.id)?.health).toBe("missing");
  });
});

describe("asset storage: session files + store bin", () => {
  it("reconstructs Files from stored bytes (post-reload decode path)", async () => {
    const { asset } = await importMediaFile(file("f.wav", "audio/wav", "RIFF-data"), {
      projectId: "projF",
    });
    const f = await getAssetFile(asset.id);
    expect(f.name).toBe("f.wav");
    expect(await f.text()).toBe("RIFF-data");
  });

  it("setBinAssets replaces the bin for project switches", async () => {
    const store = createEditorStore(null);
    store.newProject("Bin");
    const a = await importMediaFile(file("a.mp4", "video/mp4", "AAA"), { projectId: "p1" });
    const b = await importMediaFile(file("b.mp4", "video/mp4", "BBB"), { projectId: "p2" });
    store.setBinAssets([a.asset]);
    expect(store.getState().assets.map((x) => x.id)).toEqual([a.asset.id]);
    store.setBinAssets([b.asset]);
    expect(store.getState().assets.map((x) => x.id)).toEqual([b.asset.id]);
  });
});
