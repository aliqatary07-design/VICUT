/**
 * Preview integration verification — runs with plain Node 26, zero npm deps.
 *
 * Usage (from repo root):
 *   node scripts/verify-preview.mjs
 *
 * Covers Mission 13: deterministic clock selection, video drift policy
 * (30s bound), playback-rate clamping, capability fallbacks, layered
 * composition (9:16, image overlay, mute/solo), and seek-while-playing
 * resync behavior.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const projectApi = await import(editorUrl("project.ts"));
const mediaApi = await import(editorUrl("media.ts"));
const compApi = await import(editorUrl("compositor.ts"));
const clockApi = await import(editorUrl("previewClock.ts"));
const engineApi = await import(editorUrl("audioengine.ts"));

let passed = 0;
async function check(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

const asset = (id, kind, name) =>
  mediaApi.createMediaAsset({
    id,
    name,
    mimeType: kind === "video" ? "video/mp4" : "image/png",
    sizeBytes: 100,
    durationTicks: 240000,
    objectUrl: `blob:${id}`,
  });

function avProject(width = 1920, height = 1080) {
  let p = projectApi.createProject({ name: "Preview", width, height });
  p = projectApi.addTrack(p, { kind: "overlay", name: "Ov" });
  p = projectApi.addTrack(p, { kind: "audio", name: "Au" });
  const mainId = p.tracks.main.id;
  const ovId = p.tracks.overlay[0].id;
  const auId = p.tracks.audio[0].id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "base", start: 0, duration: 240000, assetId: "a-base" }));
  p = projectApi.addClip(p, projectApi.createClip({ trackId: ovId, name: "bug", start: 0, duration: 240000, assetId: "a-top" }));
  p = projectApi.addClip(p, projectApi.createClip({ trackId: auId, name: "bed", start: 0, duration: 240000, assetId: "a-aud" }));
  return p;
}

const ASSETS = [
  asset("a-base", "video", "base.mp4"),
  asset("a-top", "image", "bug.png"),
  asset("a-aud", "audio", "bed.mp3"),
];

await check("clock authority is explicit and total", async () => {
  assert.equal(clockApi.selectClockSource(true), "audio");
  assert.equal(clockApi.selectClockSource(false), "math");
  const caps = clockApi.detectPreviewCapabilities();
  assert.equal(typeof caps.audioContext, "boolean");
  assert.equal(typeof caps.videoPlaybackRate, "boolean");
  assert.equal(typeof caps.raf, "boolean");
});

await check("30s drift stays bounded by the resync policy", async () => {
  const dt = 1 / 60;
  let expected = 0;
  let videoTime = 0;
  let corrections = 0;
  for (let i = 0; i < 1800; i++) {
    expected += dt;
    videoTime += dt * 1.02;
    if (clockApi.needsVideoResync(clockApi.videoDriftSec(videoTime, expected))) {
      videoTime = expected;
      corrections += 1;
    }
  }
  assert.ok(corrections > 0);
  assert.ok(Math.abs(clockApi.videoDriftSec(videoTime, expected)) <= clockApi.VIDEO_RESYNC_THRESHOLD_SEC);
  assert.equal(clockApi.clampPlaybackRate(2), 2);
  assert.equal(clockApi.clampPlaybackRate(0), 1);
});

await check("multiple layers compose in project aspect", async () => {
  for (const [w, h] of [[1920, 1080], [1080, 1920], [1080, 1080]]) {
    const frame = compApi.composeFrame(avProject(w, h), 1000, ASSETS);
    assert.deepEqual([frame.width, frame.height], [w, h]);
    assert.deepEqual(frame.layers.map((l) => l.label), ["base", "bug"]);
    assert.equal(frame.layers[1].assetKind, "image");
  }
});

await check("muted/solo lanes drop out of the composition", async () => {
  let p = avProject();
  const ovId = p.tracks.overlay[0].id;
  p = projectApi.setTrackFlags(p, ovId, { muted: true });
  assert.deepEqual(compApi.composeFrame(p, 1000, ASSETS).layers.map((l) => l.label), ["base"]);
  p = projectApi.setTrackFlags(p, ovId, { muted: false, solo: true });
  assert.deepEqual(compApi.composeFrame(p, 1000, ASSETS).layers.map((l) => l.label), ["bug"]);
});

await check("seek-while-playing restarts the engine mix", async () => {
  const sources = [];
  const ctx = {
    currentTime: 0,
    sampleRate: 44100,
    destination: {},
    state: "running",
    sources,
    tick(s) {
      if (ctx.state === "running") ctx.currentTime += s;
    },
    async decodeAudioData(data) {
      return { duration: data.byteLength / 176400, sampleRate: 44100, numberOfChannels: 1 };
    },
    createBufferSource() {
      const source = {
        buffer: null,
        playbackRate: { value: 1, setValueAtTime() {}, linearRampToValueAtTime() {}, setTargetAtTime() {}, cancelScheduledValues() {} },
        startedWith: null,
        stopped: false,
        connect() {},
        disconnect() {},
        start(w, o, d) {
          source.startedWith = [w, o, d];
        },
        stop() {
          source.stopped = true;
        },
      };
      sources.push(source);
      return source;
    },
    createGain() {
      return { gain: { value: 1, setValueAtTime() {}, linearRampToValueAtTime() {}, setTargetAtTime() {}, cancelScheduledValues() {} }, connect() {}, disconnect() {} };
    },
    createAnalyser() {
      return { fftSize: 2048, connect() {}, disconnect() {}, getFloatTimeDomainData(a) { a.fill(0); } };
    },
    async suspend() {
      ctx.state = "suspended";
    },
    async resume() {
      ctx.state = "running";
    },
    async close() {
      ctx.state = "closed";
    },
  };
  const engine = engineApi.createAudioEngine({
    createContext: () => ctx,
    readBytes: async () => new TextEncoder().encode("pcm").buffer,
    getHash: async () => "h",
    lookaheadSec: 0,
  });
  const p = avProject();
  await engine.play(engineApi.resolveMix(p, 0));
  ctx.tick(2);
  assert.equal(engine.getPlayheadTicks(), 240000);
  await engineApi.resyncEngineAfterSeek(engine, p, 600000);
  ctx.tick(1);
  assert.equal(engine.getPlayheadTicks(), 720000);
  // Rapid repeated scrubs settle exactly.
  for (let i = 1; i <= 10; i++) await engineApi.resyncEngineAfterSeek(engine, p, i * 120000);
  ctx.tick(0.5);
  assert.equal(engine.getPlayheadTicks(), 1200000 + 60000);
  // Pause/resume round-trip on the same graph.
  await engine.pause();
  ctx.tick(5);
  assert.equal(engine.getPlayheadTicks(), null);
  await engine.resume();
  ctx.tick(1);
  assert.equal(engine.getPlayheadTicks(), 1380000);
});

console.log(`\nPreview integration OK — ${passed} checks passed.`);
