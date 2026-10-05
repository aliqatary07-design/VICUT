/**
 * Asset storage verification — runs with plain Node 26, zero npm deps.
 *
 * Usage (from repo root):
 *   node scripts/verify-asset-store.mjs
 *
 * Covers Mission 5 over the memory backend (real SHA-256): import, durable
 * retrieval, reload survival, duplicates/dedupe, missing/corrupt triage,
 * deletion, per-project bins, and URL lifecycle.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const assetsApi = await import(editorUrl("assets.ts"));
const storeApi = await import(editorUrl("store.ts"));

assetsApi.__resetAssetStorageForTests();

let passed = 0;
async function check(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

const enc = (s) => new TextEncoder().encode(s).buffer;
const mkfile = (name, type, text) => new File([enc(text)], name, { type });

await check("import stores bytes + metadata", async () => {
  const { asset, deduped } = await assetsApi.importMediaFile(mkfile("a.mp4", "video/mp4", "bytes-1"), {
    projectId: "projA",
  });
  assert.equal(deduped, false);
  assert.equal(asset.kind, "video");
  assert.ok(asset.objectUrl);
  const back = await assetsApi.readAssetBytes(asset.id);
  assert.equal(Buffer.from(back).toString(), "bytes-1");
  assert.equal(await assetsApi.getActiveBackendKind(), "memory");
});

await check("reload resolves fresh URLs from durable bytes", async () => {
  const first = await assetsApi.importMediaFile(mkfile("r.mp4", "video/mp4", "reload-me"), {
    projectId: "projR",
  });
  assetsApi.dropAllAssetObjectUrls();
  const bin = await assetsApi.loadBinForProject("projR");
  assert.equal(bin.assets.length, 1);
  assert.equal(bin.assets[0].id, first.asset.id);
  assert.ok(bin.assets[0].objectUrl);
  assert.deepEqual(bin.missing, []);
  assert.deepEqual(bin.corrupt, []);
});

await check("identical bytes dedupe", async () => {
  assetsApi.__resetAssetStorageForTests();
  const first = await assetsApi.importMediaFile(mkfile("one.mp4", "video/mp4", "same"), {
    projectId: "projA",
  });
  const second = await assetsApi.importMediaFile(mkfile("two.mp4", "video/mp4", "same"), {
    projectId: "projA",
  });
  assert.equal(second.deduped, true);
  assert.equal(second.asset.id, first.asset.id);
});

await check("missing + corrupt triage", async () => {
  assetsApi.__resetAssetStorageForTests();
  const { asset } = await assetsApi.importMediaFile(mkfile("m.mp4", "video/mp4", "here-today"), {
    projectId: "projM",
  });
  const mem = assetsApi.__getMemoryBackendForTests();
  await mem.delete(asset.id);
  const report = await assetsApi.verifyAsset(asset.id);
  assert.equal(report.health, "missing");
  const bin = await assetsApi.loadBinForProject("projM");
  assert.deepEqual(bin.assets, []);
  assert.deepEqual(bin.missing.map((m) => m.id), [asset.id]);

  const tampered = await assetsApi.importMediaFile(mkfile("c.mp4", "video/mp4", "pristine-16-chars!"), {
    projectId: "projC",
  });
  await mem.put(tampered.asset.id, enc("tampered-content!!!"));
  assert.equal((await assetsApi.verifyAsset(tampered.asset.id)).health, "corrupt");
});

await check("deletion removes bytes + metadata + URL", async () => {
  assetsApi.__resetAssetStorageForTests();
  const { asset } = await assetsApi.importMediaFile(mkfile("d.mp4", "video/mp4", "bye"), {
    projectId: "projD",
  });
  await assetsApi.deleteStoredAsset(asset.id);
  assert.equal(await assetsApi.getAssetRecord(asset.id), null);
  await assert.rejects(() => assetsApi.readAssetBytes(asset.id));
});

await check("bins never mix across projects", async () => {
  assetsApi.__resetAssetStorageForTests();
  const a = await assetsApi.importMediaFile(mkfile("a.mp4", "video/mp4", "AAA"), { projectId: "pA" });
  const b = await assetsApi.importMediaFile(mkfile("b.mp4", "video/mp4", "BBB"), { projectId: "pB" });
  assert.deepEqual((await assetsApi.loadBinForProject("pA")).assets.map((x) => x.id), [a.asset.id]);
  assert.deepEqual((await assetsApi.loadBinForProject("pB")).assets.map((x) => x.id), [b.asset.id]);
  const store = storeApi.createEditorStore(null);
  store.newProject("Bin");
  store.setBinAssets((await assetsApi.loadBinForProject("pA")).assets);
  assert.deepEqual(store.getState().assets.map((x) => x.id), [a.asset.id]);
});

console.log(`\nAsset storage OK — ${passed} checks passed.`);
