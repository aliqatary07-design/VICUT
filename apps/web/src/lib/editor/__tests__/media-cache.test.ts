import { afterEach, describe, expect, it } from "vitest";
import { computePeaks, getPeaks } from "../audio.ts";
import {
  __resetAssetStorageForTests,
  importMediaFile,
} from "../assets.ts";
import {
  __durableWaveformCountForTests,
  __resetMediacacheForTests,
  __waveformMemorySizeForTests,
  __writeWaveformDurableForTests,
  evictDerivedCache,
  evictThumb,
  evictWaveform,
  getOrComputeWaveform,
  getThumbUrl,
  peekThumbUrl,
  renderImageThumbnail,
  storeComputedPeaks,
  storeThumbBlob,
  WAVEFORM_MEMORY_CAP,
} from "../mediacache.ts";

afterEach(() => {
  __resetMediacacheForTests();
  __resetAssetStorageForTests();
});

function bytes(text: string): ArrayBuffer {
  return new TextEncoder().encode(text).buffer as ArrayBuffer;
}

function file(name: string, type: string, text: string): File {
  return new File([bytes(text)], name, { type });
}

async function importAudio(projectId = "projW"): Promise<string> {
  const { asset } = await importMediaFile(file("s.wav", "audio/wav", "audio-bytes-1"), {
    projectId,
  });
  return asset.id;
}

const fakeDecode = (peaks: number[]) => async () => [...peaks];

describe("waveform cache: first generation", () => {
  it("decodes once, stores memory + durable, populates session peaks", async () => {
    const id = await importAudio();
    let calls = 0;
    const decode = async () => {
      calls += 1;
      return [0, 0.5, 1];
    };
    const first = await getOrComputeWaveform(id, {
      readBytes: async () => bytes("audio-bytes-1"),
      decode,
    });
    expect(first.source).toBe("fresh");
    expect(first.peaks).toEqual([0, 0.5, 1]);
    expect(calls).toBe(1);
    expect(getPeaks(id)).toEqual([0, 0.5, 1]);
    expect(__waveformMemorySizeForTests()).toBe(1);
    expect(__durableWaveformCountForTests()).toBe(1);
  });

  it("rejects invalid inputs", async () => {
    const id = await importAudio();
    await expect(getOrComputeWaveform("ghost", {})).rejects.toThrow(/not found/);
    await expect(getOrComputeWaveform(id, { buckets: 0 })).rejects.toThrow(/buckets/);
    await expect(storeComputedPeaks(id, "h", 4, [0, 1])).rejects.toThrow();
    await expect(storeComputedPeaks(id, "", 2, [0, 1])).rejects.toThrow();
  });
});

describe("waveform cache: hits", () => {
  it("serves memory hits without decoding again", async () => {
    const id = await importAudio();
    let calls = 0;
    const opts = {
      readBytes: async () => bytes("audio-bytes-1"),
      decode: async () => {
        calls += 1;
        return [0.25, 1];
      },
    };
    await getOrComputeWaveform(id, opts);
    const hit = await getOrComputeWaveform(id, opts);
    expect(hit.source).toBe("memory");
    expect(hit.peaks).toEqual([0.25, 1]);
    expect(calls).toBe(1);
  });

  it("shares one in-flight decode between concurrent requests", async () => {
    const id = await importAudio();
    let calls = 0;
    const opts = {
      readBytes: async () => bytes("audio-bytes-1"),
      decode: async () => {
        calls += 1;
        await new Promise((r) => setTimeout(r, 20));
        return [1, 0];
      },
    };
    const [a, b] = await Promise.all([getOrComputeWaveform(id, opts), getOrComputeWaveform(id, opts)]);
    expect(calls).toBe(1);
    expect(a.peaks).toEqual(b.peaks);
  });
});

describe("waveform cache: reload", () => {
  it("durable rows survive session-cache loss", async () => {
    const id = await importAudio();
    let calls = 0;
    const opts = {
      readBytes: async () => bytes("audio-bytes-1"),
      decode: async () => {
        calls += 1;
        return [0.2, 0.5, 1];
      },
    };
    await getOrComputeWaveform(id, opts);
    // Simulate reload: drop the LRU, keep durable rows.
    __resetMediacacheForTests(false);
    expect(__waveformMemorySizeForTests()).toBe(0);
    const reloaded = await getOrComputeWaveform(id, opts);
    expect(reloaded.source).toBe("durable");
    expect(reloaded.peaks).toEqual([0.2, 0.5, 1]);
    expect(calls).toBe(1);
    expect(getPeaks(id)).toEqual([0.2, 0.5, 1]);
  });
});

describe("waveform cache: invalidation", () => {
  it("hash changes recompute instead of serving stale peaks", async () => {
    const id = await importAudio();
    await storeComputedPeaks(id, "hash-old", 2, [0.5, 1]);
    // Content changed (relink): stored hash no longer matches.
    await storeComputedPeaks(id, "hash-new", 2, [1, 0.75]);
    let calls = 0;
    const hit = await getOrComputeWaveform(id, {
      hash: "hash-new",
      buckets: 2,
      readBytes: async () => bytes("x"),
      decode: fakeDecode([0, 0]),
    });
    // Memory now holds hash-new; a stale-hash request must miss and recompute.
    expect(hit.source).toBe("memory");
    expect(hit.peaks).toEqual([1, 0.75]);
    const stale = await getOrComputeWaveform(id, {
      hash: "hash-old",
      buckets: 2,
      readBytes: async () => bytes("x"),
      decode: async () => {
        calls += 1;
        return [0.3, 0.3];
      },
    });
    expect(stale.source).toBe("fresh");
    expect(stale.peaks).toEqual([1, 1]);
    expect(calls).toBe(1);
  });

  it("bucket-count changes recompute", async () => {
    const id = await importAudio();
    const opts = { readBytes: async () => bytes("audio-bytes-1"), decode: fakeDecode([0.5, 0.5]) };
    await getOrComputeWaveform(id, { ...opts, buckets: 2 });
    let calls = 0;
    const other = await getOrComputeWaveform(id, {
      ...opts,
      buckets: 4,
      decode: async () => {
        calls += 1;
        return [1, 1, 1, 1];
      },
    });
    expect(other.source).toBe("fresh");
    expect(calls).toBe(1);
  });
});

describe("waveform cache: corrupt + missing", () => {
  it("garbage durable rows are treated as misses", async () => {
    const id = await importAudio();
    __writeWaveformDurableForTests(id, {
      hash: "",
      buckets: 0,
      peaks: [Number.NaN],
      updatedAt: new Date().toISOString(),
    });
    let calls = 0;
    const result = await getOrComputeWaveform(id, {
      readBytes: async () => bytes("audio-bytes-1"),
      decode: async () => {
        calls += 1;
        return [0.7, 0.7];
      },
    });
    expect(result.source).toBe("fresh");
    expect(calls).toBe(1);
  });

  it("eviction drops memory + durable state", async () => {
    const id = await importAudio();
    await storeComputedPeaks(id, "h1", 2, [0.1, 0.2]);
    expect(__durableWaveformCountForTests()).toBe(1);
    await evictWaveform(id);
    expect(__waveformMemorySizeForTests()).toBe(0);
    expect(__durableWaveformCountForTests()).toBe(0);
  });
});

describe("waveform cache: bounds", () => {
  it("memory LRU evicts oldest entries", async () => {
    const { asset } = await importMediaFile(file("lru.wav", "audio/wav", "lru-bytes"), {
      projectId: null,
    });
    const { getAssetRecord: getRecord } = await import("../assets.ts");
    const hash = (await getRecord(asset.id))?.hash as string;
    await storeComputedPeaks(asset.id, hash, 2, [0.5, 1]);
    // Push the real entry out of the 64-slot memory LRU with synthetics.
    for (let i = 0; i < WAVEFORM_MEMORY_CAP + 5; i++) {
      await storeComputedPeaks(`w-${i}`, `hash-${i}`, 2, [0.1, 0.2]);
    }
    expect(__waveformMemorySizeForTests()).toBe(WAVEFORM_MEMORY_CAP);
    // Evicted from memory but still durable: no decode, durable hit.
    let calls = 0;
    const hit = await getOrComputeWaveform(asset.id, {
      buckets: 2,
      readBytes: async () => bytes("x"),
      decode: async () => {
        calls += 1;
        return [9, 9];
      },
    });
    expect(hit.source).toBe("durable");
    expect(hit.peaks).toEqual([0.5, 1]);
    expect(calls).toBe(0);
  });

  it("chunked computation matches sync output on large inputs", async () => {
    const { computePeaksChunked } = await import("../mediacache.ts");
    const n = 2_000_000;
    const samples = new Float32Array(n);
    for (let i = 0; i < n; i++) samples[i] = Math.sin(i / 97) * 0.8;
    const [sync, chunked] = [computePeaks(samples, 512), await computePeaksChunked(samples, 512)];
    expect(chunked).toHaveLength(512);
    for (let i = 0; i < 512; i++) expect(chunked[i]).toBeCloseTo(sync[i], 12);
  });
});

describe("thumbnail cache", () => {
  it("stores, serves, and evicts thumbnail blobs", async () => {
    const id = await importAudio();
    const blob = new Blob(["thumb-bytes"], { type: "image/jpeg" });
    const url = await storeThumbBlob(id, blob);
    expect(typeof url).toBe("string");
    expect(url?.startsWith("blob:")).toBe(true);
    expect(peekThumbUrl(id)).toBe(url);
    expect((await getThumbUrl(id))?.url).toBe(url);
    await evictThumb(id);
    expect(peekThumbUrl(id)).toBeUndefined();
    expect(await getThumbUrl(id)).toBeNull();
  });

  it("thumbnail generation needs a browser (null in Node)", async () => {
    const blob = new Blob(["fake-png"], { type: "image/png" });
    expect(await renderImageThumbnail(blob)).toBeNull();
  });
});

describe("derived cache eviction on relink/delete", () => {
  it("evictDerivedCache clears peaks and thumbs", async () => {
    const { asset } = await importMediaFile(file("e.wav", "audio/wav", "evict-me"), {
      projectId: null,
    });
    await storeComputedPeaks(asset.id, "he", 2, [0.4, 0.4]);
    expect(__durableWaveformCountForTests()).toBe(1);
    await evictDerivedCache(asset.id);
    expect(__durableWaveformCountForTests()).toBe(0);
    expect(__waveformMemorySizeForTests()).toBe(0);
    expect(getPeaks(asset.id)).toBeUndefined();
  });
});
