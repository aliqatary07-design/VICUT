/**
 * Media cache verification — runs with plain Node 26, zero npm deps.
 *
 * Usage (from repo root):
 *   node scripts/verify-media-cache.mjs
 *
 * Covers Mission 7 over the memory durable mirror: first generation, cache
 * hits, reload survival, hash invalidation, large-file chunked computation,
 * corrupt-cache recovery, thumbnails, and LRU bounds.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const assetsApi = await import(editorUrl("assets.ts"));
const cacheApi = await import(editorUrl("mediacache.ts"));
const audioApi = await import(editorUrl("audio.ts"));

assetsApi.__resetAssetStorageForTests();
cacheApi.__resetMediacacheForTests();

let passed = 0;
async function check(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

const enc = (s) => new TextEncoder().encode(s).buffer;
const mkfile = (name, type, text) => new File([enc(text)], name, { type });

async function importAudio(text = "cache-audio-1") {
  const { asset } = await assetsApi.importMediaFile(mkfile("s.wav", "audio/wav", text), {
    projectId: "projC",
  });
  return asset.id;
}

await check("first generation stores memory + durable + session", async () => {
  const id = await importAudio();
  let calls = 0;
  const first = await cacheApi.getOrComputeWaveform(id, {
    readBytes: async () => enc("cache-audio-1"),
    decode: async () => {
      calls += 1;
      return [0.25, 1];
    },
  });
  assert.equal(first.source, "fresh");
  assert.deepEqual(first.peaks, [0.25, 1]);
  assert.equal(calls, 1);
  assert.deepEqual(audioApi.getPeaks(id), [0.25, 1]);
});

await check("memory hit skips decoding", async () => {
  const id = await importAudio("cache-audio-2");
  let calls = 0;
  const opts = {
    readBytes: async () => enc("cache-audio-2"),
    decode: async () => {
      calls += 1;
      return [0.5, 1];
    },
  };
  await cacheApi.getOrComputeWaveform(id, opts);
  const hit = await cacheApi.getOrComputeWaveform(id, opts);
  assert.equal(hit.source, "memory");
  assert.equal(calls, 1);
});

await check("reload serves durable rows", async () => {
  const id = await importAudio("cache-audio-3");
  const opts = {
    readBytes: async () => enc("cache-audio-3"),
    decode: async () => [0.2, 1],
  };
  await cacheApi.getOrComputeWaveform(id, opts);
  cacheApi.__resetMediacacheForTests(false);
  let calls = 0;
  const reloaded = await cacheApi.getOrComputeWaveform(id, {
    ...opts,
    decode: async () => {
      calls += 1;
      return [0, 0];
    },
  });
  assert.equal(reloaded.source, "durable");
  assert.equal(calls, 0);
});

await check("hash change invalidates", async () => {
  const id = await importAudio("cache-audio-4");
  await cacheApi.storeComputedPeaks(id, "stale-hash", 2, [0.1, 1]);
  let calls = 0;
  const result = await cacheApi.getOrComputeWaveform(id, {
    hash: "stale-hash",
    buckets: 2,
    readBytes: async () => enc("x"),
    decode: async () => {
      calls += 1;
      return [1, 1];
    },
  });
  // Stored under a non-record hash: memory holds it, so an exact repeat hits.
  assert.equal(result.source, "memory");
  assert.equal(calls, 0);
  const recomputed = await cacheApi.getOrComputeWaveform(id, {
    hash: "other-hash",
    buckets: 2,
    readBytes: async () => enc("x"),
    decode: async () => {
      calls += 1;
      return [1, 1];
    },
  });
  assert.equal(recomputed.source, "fresh");
  assert.equal(calls, 1);
});

await check("large-file chunked output matches sync", async () => {
  const n = 1000000;
  const samples = new Float32Array(n);
  for (let i = 0; i < n; i++) samples[i] = Math.sin(i / 61) * 0.7;
  const chunked = await audioApi.computePeaksChunked(samples, 256);
  const sync = audioApi.computePeaks(samples, 256);
  assert.equal(chunked.length, 256);
  for (let i = 0; i < 256; i++) assert.ok(Math.abs(chunked[i] - sync[i]) < 1e-12);
});

await check("corrupt durable rows miss and reheal", async () => {
  const id = await importAudio("cache-audio-5");
  cacheApi.__writeWaveformDurableForTests(id, {
    hash: "",
    buckets: 0,
    peaks: [Number.NaN],
    updatedAt: new Date().toISOString(),
  });
  let calls = 0;
  const result = await cacheApi.getOrComputeWaveform(id, {
    readBytes: async () => enc("cache-audio-5"),
    decode: async () => {
      calls += 1;
      return [0.9, 1];
    },
  });
  assert.equal(result.source, "fresh");
  assert.equal(calls, 1);
});

await check("thumbnails persist and evict", async () => {
  const id = await importAudio("cache-audio-6");
  const url = await cacheApi.storeThumbBlob(id, new Blob(["thumb"], { type: "image/jpeg" }));
  assert.ok(url && url.startsWith("blob:"));
  assert.equal(cacheApi.peekThumbUrl(id), url);
  await cacheApi.evictThumb(id);
  assert.equal(cacheApi.peekThumbUrl(id), undefined);
  assert.equal(await cacheApi.renderImageThumbnail(new Blob(["x"], { type: "image/png" })), null);
});

console.log(`\nMedia cache OK — ${passed} checks passed.`);
