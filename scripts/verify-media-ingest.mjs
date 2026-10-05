/**
 * Media ingest verification — runs with plain Node 26, zero npm deps.
 *
 * Usage (from repo root):
 *   node scripts/verify-media-ingest.mjs
 *
 * Covers Mission 6: format registry, extended metadata, authoritative
 * placement (no 4s placeholder), identity-only matching, relink under stable
 * ids, and unavailable rows for missing media.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const mediaApi = await import(editorUrl("media.ts"));
const assetsApi = await import(editorUrl("assets.ts"));
const projectApi = await import(editorUrl("project.ts"));
const typesApi = await import(editorUrl("types.ts"));

assetsApi.__resetAssetStorageForTests();

let passed = 0;
async function check(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

const enc = (s) => new TextEncoder().encode(s).buffer;
const mkfile = (name, type, text) => new File([enc(text)], name, { type });

await check("registry preserves formats and routes probes", async () => {
  assert.equal(mediaApi.inferKind("video/mp4", "a.mp4"), "video");
  assert.equal(mediaApi.inferKind("", "c.mov"), "video");
  assert.equal(mediaApi.inferKind("audio/mpeg", "s.mp3"), "audio");
  assert.equal(mediaApi.inferKind("application/zip", "a.zip"), null);
  assert.equal(mediaApi.containerFor("", "c.mov"), "quicktime");
  assert.equal(mediaApi.probeStrategyFor("audio/mpeg", "s.mp3"), "audio-decode");
  assert.ok(mediaApi.acceptAttribute().includes("video/mp4"));
});

await check("placement is authoritative (no placeholder)", async () => {
  const img = mediaApi.createMediaAsset({ name: "p.png", mimeType: "image/png", sizeBytes: 10 });
  assert.equal(mediaApi.placementDuration(img), mediaApi.STILL_HOLD_TICKS);
  const known = mediaApi.createMediaAsset({
    name: "v.mp4",
    mimeType: "video/mp4",
    sizeBytes: 10,
    durationTicks: 240000,
    fps: 30,
  });
  assert.equal(mediaApi.placementDuration(known), 240000);
  const unknown = mediaApi.createMediaAsset({ name: "u.mp4", mimeType: "video/mp4", sizeBytes: 10 });
  assert.throws(() => mediaApi.placementDuration(unknown), typesApi.EditorValidationError);
});

await check("clips match assets by id only", async () => {
  const a = mediaApi.createMediaAsset({ id: "id-a", name: "same.mp4", mimeType: "video/mp4", sizeBytes: 10 });
  const b = mediaApi.createMediaAsset({ id: "id-b", name: "same.mp4", mimeType: "video/mp4", sizeBytes: 10 });
  const clip = projectApi.createClip({ trackId: "t", name: "same.mp4", start: 0, duration: 10, assetId: "id-a" });
  assert.equal(mediaApi.findAssetForClip([a, b], clip)?.id, "id-a");
  const ghost = projectApi.createClip({ trackId: "t", name: "same.mp4", start: 0, duration: 10, assetId: "ghost" });
  assert.equal(mediaApi.findAssetForClip([a, b], ghost), undefined);
});

await check("relink keeps the id and heals playback", async () => {
  assetsApi.__resetAssetStorageForTests();
  const first = await assetsApi.importMediaFile(mkfile("o.mp4", "video/mp4", "original"), {
    projectId: "projR",
    probe: { durationTicks: 240000 },
  });
  await assetsApi.__getMemoryBackendForTests().delete(first.asset.id);
  const relinked = await assetsApi.relinkAsset(first.asset.id, mkfile("n.mp4", "video/mp4", "replacement!!"), {
    durationTicks: 480000,
  });
  assert.equal(relinked.id, first.asset.id);
  assert.equal(Buffer.from(await assetsApi.readAssetBytes(first.asset.id)).toString(), "replacement!!");
  assert.equal(relinked.durationTicks, 480000);
  const rec = await assetsApi.getAssetRecord(first.asset.id);
  assert.deepEqual(rec?.projectIds, ["projR"]);
});

await check("missing media surfaces as unavailable rows", async () => {
  assetsApi.__resetAssetStorageForTests();
  const { asset } = await assetsApi.importMediaFile(mkfile("m.mp4", "video/mp4", "gone"), {
    projectId: "projM",
  });
  await assetsApi.__getMemoryBackendForTests().delete(asset.id);
  const bin = await assetsApi.loadBinForProject("projM");
  assert.deepEqual(bin.assets, []);
  assert.deepEqual(bin.unavailable.map((m) => m.id), [asset.id]);
  assert.equal(bin.unavailable[0].objectUrl, undefined);
});

console.log(`\nMedia ingest OK — ${passed} checks passed.`);
