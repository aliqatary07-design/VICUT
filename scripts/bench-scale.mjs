/**
 * MISSION 23 — scale + performance hardening benchmark.
 * Plain Node 26, zero npm deps. Run: node scripts/bench-scale.mjs
 *
 * Measures realistic workloads BEFORE/AFTER optimization:
 *  - 500 / 1000 clips (multi-lane), long timelines, large audio,
 *    many thumbnails (LRU), many keyframes, multiple video layers.
 *
 * Outputs median ms over repeats + ops/sec + heap delta. All pure logic
 * (no DOM/React) so numbers are comparable across runs on this machine.
 */
const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const projectApi = await import(editorUrl("project.ts"));
const timelineApi = await import(editorUrl("timeline.ts"));
const exportApi = await import(editorUrl("export.ts"));
const rendererApi = await import(editorUrl("renderer.ts"));
const compositorApi = await import(editorUrl("compositor.ts"));
const audioApi = await import(editorUrl("audio.ts"));
const keyApi = await import(editorUrl("keyframes.ts"));
const mediaApi = await import(editorUrl("media.ts"));
const motionApi = await import(editorUrl("motion.ts"));
const storeApi = await import(editorUrl("store.ts"));

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

async function measure(fn, repeats = 7, warmup = 2) {
  for (let i = 0; i < warmup; i++) await fn();
  const times = [];
  let result;
  for (let i = 0; i < repeats; i++) {
    const t0 = performance.now();
    result = await fn();
    times.push(performance.now() - t0);
  }
  return { med: median(times), min: Math.min(...times), max: Math.max(...times), result };
}

function fmt(ms) {
  if (ms < 1) return `${(ms * 1000).toFixed(1)}µs`;
  if (ms < 100) return `${ms.toFixed(2)}ms`;
  return `${ms.toFixed(1)}ms`;
}

/** Build a synthetic project: totalClips spread over main+overlays+audio. */
function buildScaleProject(totalClips, opts = {}) {
  const { keyframesPerClip = 0, layers = 3 } = opts;
  let p = projectApi.createProject({ name: `scale-${totalClips}`, width: 1920, height: 1080 });
  // layers-1 overlays + 2 audio lanes (multiple active video layers target)
  for (let i = 1; i < layers; i++) p = projectApi.addTrack(p, { kind: "overlay", name: `Ov${i}` });
  p = projectApi.addTrack(p, { kind: "audio", name: "Au1" });
  p = projectApi.addTrack(p, { kind: "audio", name: "Au2" });
  const videoLanes = [p.tracks.main.id, ...p.tracks.overlay.map((t) => t.id)];
  const audioLanes = p.tracks.audio.map((t) => t.id);
  const CLIP_TICKS = 48000; // 0.4s each -> 500 clips ≈ 200s per lane spread; keeps duration realistic
  let n = 0;
  const perVideo = Math.ceil(totalClips * 0.7 / videoLanes.length);
  for (const trackId of videoLanes) {
    for (let i = 0; i < perVideo && n < totalClips * 0.7; i++, n++) {
      let clip = projectApi.createClip({
        trackId, name: `v-${n}`, start: i * CLIP_TICKS, duration: CLIP_TICKS,
        sourceIn: 0, assetId: `a-v${n % 50}`,
      });
      for (let k = 0; k < keyframesPerClip; k++) {
        clip = keyApi.upsertKeyframe(clip, "x", k * Math.floor(CLIP_TICKS / Math.max(1, keyframesPerClip)), k * 10);
      }
      p = projectApi.addClip(p, clip);
    }
  }
  const perAudio = Math.ceil(totalClips * 0.3 / audioLanes.length);
  for (const trackId of audioLanes) {
    for (let i = 0; i < perAudio && n < totalClips; i++, n++) {
      p = projectApi.addClip(p, projectApi.createClip({
        trackId, name: `a-${n}`, start: i * CLIP_TICKS, duration: CLIP_TICKS,
        sourceIn: 0, assetId: `a-au${n % 50}`,
      }));
    }
  }
  return p;
}

function buildAssets(count) {
  const out = [];
  for (let i = 0; i < count; i++) {
    out.push({ id: `a-v${i}`, name: `v${i}.mp4`, kind: "video", mimeType: "video/mp4", sizeBytes: 1000, durationTicks: 48000, objectUrl: `blob:${i}` });
  }
  for (let i = 0; i < count; i++) {
    out.push({ id: `a-au${i}`, name: `a${i}.wav`, kind: "audio", mimeType: "audio/wav", sizeBytes: 1000, durationTicks: 48000, objectUrl: `blob:au${i}` });
  }
  return out;
}

console.log("# VICUT Mission 23 — scale benchmark (before/after)");
console.log(`node ${process.version} · ${new Date().toISOString()}\n`);

const results = {};
async function bench(name, fn, repeats) {
  const m = await measure(fn, repeats ?? 7);
  results[name] = m.med;
  console.log(`${fmt(m.med).padEnd(10)}  median  (min ${fmt(m.min)}, max ${fmt(m.max)})  ${name}`);
  return m;
}

// ---- 1. project build / plan ----
for (const total of [500, 1000]) {
  const p = buildScaleProject(total);
  const dur = projectApi.getProjectDuration(p);
  console.log(`\n-- project: ${total} clips across ${1 + (3 - 1) + 2} lanes · duration ${(dur / 120000).toFixed(1)}s --`);
  await bench(`layoutTrack x${total} (main lane)`, () => {
    const t = p.tracks.main;
    return timelineApi.layoutTrack(t, { pxPerSecond: 80 });
  }, 15);
  await bench(`collectSnapTargets x${total}`, () => timelineApi.collectSnapTargets(p, {}), 10);
  await bench(`resolveDropTicksFull x${total}`, () =>
    timelineApi.resolveDropTicksFull(1234567, p.fps, true, p, { pxPerSecond: 80, playhead: 0 }), 10);
  await bench(`editPoints x${total}`, () => timelineApi.editPoints(p), 10);
  await bench(`getActiveClips x${total} (mid-timeline)`, () =>
    timelineApi.getActiveClips(p, Math.floor(dur / 2)), 15);
  await bench(`buildRenderPlan x${total}`, () => exportApi.buildRenderPlan(p), 5);
  const plan = exportApi.buildRenderPlan(p);
  await bench(`resolveRenderFrame x${total} (single)`, () =>
    rendererApi.resolveRenderFrame(plan, Math.floor(dur / 2)), 10);
  // scrub simulation: 60 consecutive playheads (playback @60Hz for 1s)
  await bench(`scrub 60x composeFrame x${total}`, () => {
    const assets = [];
    for (let i = 0; i < 60; i++) compositorApi.composeFrame(p, Math.floor((dur * i) / 60), assets);
  }, 5);
  await bench(`scrub 60x resolveRenderFrame x${total}`, () => {
    for (let i = 0; i < 60; i++) rendererApi.resolveRenderFrame(plan, Math.floor((dur * i) / 60), i);
  }, 5);
}

// ---- 2. long timeline ----
{
  console.log("\n-- long timeline: 3h single clip + ruler/edit points --");
  let p = projectApi.createProject({ name: "long" });
  const THREE_H = 3 * 3600 * 120000;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: p.tracks.main.id, name: "long", start: 0, duration: THREE_H }));
  await bench("rulerMarks 3h @10s step", () => timelineApi.rulerMarks(THREE_H, 10), 5);
  await bench("getProjectDuration 3h", () => projectApi.getProjectDuration(p), 15);
  await bench("composeFrame @02:59:00", () => compositorApi.composeFrame(p, THREE_H - 120000, []), 10);
}

// ---- 3. large audio files (peaks) ----
{
  console.log("\n-- large audio: synthetic mono samples --");
  for (const n of [1_000_000, 5_000_000]) {
    const samples = new Float32Array(n);
    for (let i = 0; i < n; i += 7) samples[i] = Math.sin(i * 0.01) * 0.8;
    await bench(`computePeaks ${n.toLocaleString()} samples→512`, () => audioApi.computePeaks(samples, 512), 5);
    const peaks = audioApi.computePeaks(samples, 4096);
    await bench(`downsample 4096→48 (waveform LOD basis)`, () => audioApi.downsamplePeaks(peaks, 48), 15);
    await bench(`downsample 4096→clipWidth LOD x100 clips`, () => {
      for (let c = 0; c < 100; c++) audioApi.downsamplePeaks(peaks, 24 + (c % 48));
    }, 5);
    const t0 = performance.now();
    await audioApi.computePeaksChunked(samples, 512, 64);
    console.log(`${fmt(performance.now() - t0).padEnd(10)}  once     chunked peaks ${(n).toLocaleString()} samples`);
  }
}

// ---- 4. many keyframes ----
{
  console.log("\n-- many keyframes: 1 clip x200 keys, 1000 evals --");
  let clip = projectApi.createClip({ trackId: "t", name: "k", start: 0, duration: 480000 });
  for (let k = 0; k < 200; k++) clip = keyApi.upsertKeyframe(clip, "x", k * 2400, k);
  await bench("evaluateClipProp x1000 (200 keys)", () => {
    for (let i = 0; i < 1000; i++) keyApi.evaluateClipProp(clip, "x", (i * 480) % 480000);
  }, 5);
  await bench("resolveClipMotion x500 (keys+static)", () => {
    for (let i = 0; i < 500; i++) motionApi.resolveClipMotion(clip, (i * 960) % 480000);
  }, 5);
  const p = (() => {
    let q = projectApi.createProject({ name: "keys" });
    for (let i = 0; i < 50; i++) {
      let c = projectApi.createClip({ trackId: q.tracks.main.id, name: `k${i}`, start: i * 48000, duration: 48000 });
      for (let k = 0; k < 20; k++) c = keyApi.upsertKeyframe(c, "opacity", k * 2400, (k % 10) / 10);
      q = projectApi.addClip(q, c);
    }
    return q;
  })();
  const plan = exportApi.buildRenderPlan(p);
  await bench("resolveRenderFrame x50 keyframed clips", () => rendererApi.resolveRenderFrame(plan, 240000), 10);
}

// ---- 5. many thumbnails / assets ----
{
  console.log("\n-- many thumbnails: asset resolution + LRU --");
  const p500 = buildScaleProject(500);
  const assets = buildAssets(50);
  await bench("composeFrame asset-resolve x500 clips/100 assets", () =>
    compositorApi.composeFrame(p500, 24000, assets), 10);
  // LRU touch cost: simulate mediacache map behavior with 200 thumbs
  const lru = new Map();
  for (let i = 0; i < 200; i++) lru.set(`t${i}`, { url: `blob:${i}` });
  await bench("LRU touch x1000 (thumb peek)", () => {
    for (let i = 0; i < 1000; i++) {
      const k = `t${i % 200}`;
      const hit = lru.get(k);
      lru.delete(k); lru.set(k, hit);
    }
  }, 10);
  // findAssetForClip linear scan with 500 assets
  const many = [];
  for (let i = 0; i < 500; i++) many.push({ id: `id-${i}`, name: `${i}`, kind: "video", objectUrl: `b:${i}` });
  const clip = { assetId: "id-499" };
  await bench("findAssetForClip scan 500 assets x1000", () => {
    for (let i = 0; i < 1000; i++) mediaApi.findAssetForClip(many, clip);
  }, 5);
}

// ---- 6. multiple active video layers ----
{
  console.log("\n-- multiple active video layers: 5 stacked lanes --");
  let p = projectApi.createProject({ name: "layers" });
  for (let i = 0; i < 4; i++) p = projectApi.addTrack(p, { kind: "overlay", name: `Ov${i}` });
  const lanes = [p.tracks.main.id, ...p.tracks.overlay.map((t) => t.id)];
  lanes.forEach((trackId, li) => {
    for (let i = 0; i < 100; i++) {
      p = projectApi.addClip(p, projectApi.createClip({
        trackId, name: `l${li}-${i}`, start: i * 48000, duration: 48000, assetId: `a-${li}-${i % 10}`,
      }));
    }
  });
  const plan = exportApi.buildRenderPlan(p);
  await bench("composeFrame 5 layers x100 clips each", () => compositorApi.composeFrame(p, 240000, []), 10);
  await bench("resolveRenderFrame 5 layers x100 clips each", () => rendererApi.resolveRenderFrame(plan, 240000), 10);
}

// ---- 7. store / memory pressure ----
{
  console.log("\n-- store + memory: commits/history on 1000-clip project --");
  const p1000 = buildScaleProject(1000);
  const store = storeApi.createEditorStore(p1000);
  await bench("store.scrubTo x120 (transport-only)", () => {
    for (let i = 0; i < 120; i++) store.scrubTo(i * 4000);
  }, 5);
  await bench("store.moveClipRaw x20 (1000-clip doc copy)", () => {
    const trackId = p1000.tracks.main.id;
    const clipId = p1000.tracks.main.clips[0]?.id;
    if (!clipId) return;
    for (let i = 0; i < 20; i++) store.moveClipRaw(trackId, clipId, 1000 + i);
  }, 3);
  if (globalThis.gc) globalThis.gc();
  const heap0 = process.memoryUsage().heapUsed;
  {
    const s = storeApi.createEditorStore(p1000);
    const trackId = p1000.tracks.main.id;
    for (let i = 0; i < 50; i++) {
      const clip = p1000.tracks.main.clips[i % p1000.tracks.main.clips.length];
      if (!clip) break;
      try { s.moveClip(trackId, clip.id, clip.start + ((i % 2) ? 120 : -120) + 100000 + i); } catch { /* overlap: skip */ }
      try { s.undo(); } catch { /* ignore */ }
    }
  }
  if (globalThis.gc) globalThis.gc();
  const heap1 = process.memoryUsage().heapUsed;
  console.log(`heap delta after 50 journaled edits+undo on 1000 clips: ${((heap1 - heap0) / 1048576).toFixed(2)} MB`);
}

console.log("\n--- summary (median ms) ---");
for (const [k, v] of Object.entries(results)) console.log(`${v.toFixed(3)}\t${k}`);
console.log("\nBench OK.");
