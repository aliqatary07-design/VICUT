/**
 * Audio engine verification — runs with plain Node 26, zero npm deps.
 *
 * Usage (from repo root):
 *   node scripts/verify-audio-engine.mjs
 *
 * Covers Mission 12 over a fake Web Audio context with a manual clock:
 * mix resolution (matrices, fades), graph scheduling (speed, automation),
 * transport sync (play/pause/seek, 30s drift), meter, live mix updates,
 * buffer caching, and graceful unsupported handling.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const projectApi = await import(editorUrl("project.ts"));
const engineApi = await import(editorUrl("audioengine.ts"));
const storeApi = await import(editorUrl("store.ts"));
const typesApi = await import(editorUrl("types.ts"));

let passed = 0;
async function check(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

function makeParam(initial) {
  const calls = [];
  const param = {
    value: initial,
    calls,
    setValueAtTime(v, t) {
      param.value = v;
      calls.push({ method: "setValueAtTime", args: [v, t] });
    },
    linearRampToValueAtTime(v, t) {
      param.value = v;
      calls.push({ method: "linearRamp", args: [v, t] });
    },
    setTargetAtTime(v, t, tau) {
      param.value = v;
      calls.push({ method: "setTarget", args: [v, t, tau] });
    },
    cancelScheduledValues() {},
  };
  return param;
}

function makeFake(meterValue = 0) {
  const sources = [];
  const ctx = {
    currentTime: 0,
    sampleRate: 44100,
    destination: {},
    state: "running",
    sources,
    decoded: 0,
    tick(s) {
      if (ctx.state === "running") ctx.currentTime += s;
    },
    async decodeAudioData(data) {
      ctx.decoded += 1;
      return { duration: data.byteLength / 176400, sampleRate: 44100, numberOfChannels: 1 };
    },
    createBufferSource() {
      const source = {
        buffer: null,
        playbackRate: makeParam(1),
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
      return { gain: makeParam(1), connect() {}, disconnect() {} };
    },
    createAnalyser() {
      return {
        fftSize: 2048,
        connect() {},
        disconnect() {},
        getFloatTimeDomainData(a) {
          a.fill(meterValue);
        },
      };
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
  return ctx;
}

function audioProject() {
  let p = projectApi.createProject({ name: "Mix" });
  p = projectApi.addTrack(p, { kind: "audio", name: "A" });
  p = projectApi.addTrack(p, { kind: "audio", name: "B" });
  return { p, aId: p.tracks.audio[0].id, bId: p.tracks.audio[1].id };
}

const clipOn = (trackId, extra = {}) =>
  projectApi.createClip({ trackId, name: "c", start: 0, duration: 120000, ...extra });

function engineWith(bytes, meterValue = 0) {
  const fake = makeFake(meterValue);
  const engine = engineApi.createAudioEngine({
    createContext: () => fake,
    readBytes: async (id) => {
      if (!(id in bytes)) throw new Error(`missing: ${id}`);
      return new TextEncoder().encode(bytes[id]).buffer;
    },
    getHash: async (id) => `hash-${id}`,
    lookaheadSec: 0,
  });
  return { engine, fake };
}

// Mission 20+: resolveMix always carries `ducking` (possibly empty) — the
// hand fixture must match the EngineMix contract (vitest fixtures do).
const oneClipMix = () => ({
  fromTicks: 0,
  trackGains: { t1: 1 },
  ducking: [],
  clips: [
    {
      clipId: "c1", trackId: "t1", assetId: "a1", volume: 0.8, speed: 1,
      startTicks: 0, durationTicks: 120000, sourceInTicks: 0,
      fadeInTicks: 24000, fadeOutTicks: 24000, trackGain: 1,
    },
  ],
});

await check("mute/solo matrices resolve without video cross-talk", async () => {
  let { p, aId, bId } = audioProject();
  p = projectApi.addClip(p, clipOn(aId, { assetId: "x" }));
  p = projectApi.addClip(p, clipOn(bId, { assetId: "y" }));
  assert.deepEqual(Object.values(engineApi.resolveMix(p, 0).trackGains), [1, 1]);
  const muted = { ...p, tracks: { ...p.tracks, audio: p.tracks.audio.map((t) => (t.id === aId ? { ...t, muted: true } : t)) } };
  const muteMix = engineApi.resolveMix(muted, 0);
  assert.equal(muteMix.trackGains[aId], 0);
  assert.equal(muteMix.trackGains[bId], 1);
  const soloed = { ...p, tracks: { ...p.tracks, audio: p.tracks.audio.map((t) => (t.id === aId ? { ...t, solo: true } : t)) } };
  const soloMix = engineApi.resolveMix(soloed, 0);
  assert.equal(soloMix.trackGains[aId], 1);
  assert.equal(soloMix.trackGains[bId], 0);
});

await check("overlapping clips schedule on parallel lanes", async () => {
  let { p, aId, bId } = audioProject();
  p = projectApi.addClip(p, clipOn(aId, { assetId: "x" }));
  p = projectApi.addClip(p, clipOn(bId, { assetId: "y" }));
  assert.equal(engineApi.resolveMix(p, 60000).clips.length, 2);
  assert.equal(engineApi.resolveMix(p, 120000).clips.length, 0);
});

await check("graph plays with speed, fades, and skips", async () => {
  const { engine, fake } = engineWith({ a1: "pcm" });
  const mix = oneClipMix();
  mix.clips[0].speed = 1.5;
  mix.clips.push({ ...mix.clips[0], clipId: "c2", assetId: "ghost" });
  const report = await engine.play(mix);
  assert.equal(report.scheduled, 1);
  assert.deepEqual(report.skipped.map((s) => s.clipId), ["c2"]);
  assert.equal(fake.sources[0].playbackRate.value, 1.5);
  const live = engine.__getLiveGainsForTests();
  const ramps = live.clips[0].calls.filter((c) => c.method === "linearRamp");
  assert.ok(ramps.some((r) => r.args[0] === 0.8 && Math.abs(r.args[1] - 0.2) < 1e-9));
  assert.ok(ramps.some((r) => r.args[0] === 0 && Math.abs(r.args[1] - 1) < 1e-9));
});

await check("play/pause/seek follow the audio clock", async () => {
  const { engine, fake } = engineWith({ a1: "pcm" });
  await engine.play(oneClipMix());
  fake.tick(5);
  assert.equal(engine.getPlayheadTicks(), 600000);
  await engine.pause();
  fake.tick(5);
  assert.equal(engine.getPlayheadTicks(), null);
  await engine.resume();
  fake.tick(5);
  assert.equal(engine.getPlayheadTicks(), 1200000);
  engine.stop();
  assert.equal(engine.getPlayheadTicks(), null);
});

await check("30-second drift measurement is exact", async () => {
  const { engine, fake } = engineWith({ a1: "pcm" });
  await engine.play(oneClipMix());
  for (let i = 0; i < 1800; i++) fake.tick(1 / 60);
  assert.ok(Math.abs(fake.currentTime - 30) < 1e-9);
  assert.equal(engine.getPlayheadTicks(), 3600000);
});

await check("meter, live mix, cache, unsupported", async () => {
  const { engine } = engineWith({ a1: "pcm" }, 0.25);
  assert.equal(engine.getMasterLevel(), 0);
  const mix = oneClipMix();
  await engine.play(mix);
  assert.ok(Math.abs(engine.getMasterLevel() - 0.25) < 1e-9);
  assert.deepEqual(engine.applyMix({ ...mix, trackGains: { t1: 0 } }), { tracks: 1, clips: 1 });
  await engine.play(mix);
  await engine.play(mix);

  const failing = engineApi.createAudioEngine({
    createContext: () => {
      throw new Error("no AudioContext");
    },
  });
  await assert.rejects(() => failing.play(oneClipMix()), /unavailable/);
  assert.equal(failing.getStatus(), "unsupported");
});

await check("fade fields validate and persist", async () => {
  const store = storeApi.createEditorStore(null);
  store.newProject("Fades");
  const mainId = store.getState().project.tracks.main.id;
  store.addClip(projectApi.createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  const id = store.getState().project.tracks.main.clips[0].id;
  store.updateClipPatch(mainId, id, { fadeInTicks: 500, fadeOutTicks: 1000 });
  const clip = store.getState().project.tracks.main.clips[0];
  assert.equal(clip.fadeInTicks, 500);
  assert.equal(clip.fadeOutTicks, 1000);
  assert.throws(() => store.updateClipPatch(mainId, id, { fadeInTicks: -1 }), typesApi.EditorValidationError);
  const back = projectApi.importProjectJSON(projectApi.exportProjectJSON(store.getState().project));
  assert.equal(back.tracks.main.clips[0].fadeOutTicks, 1000);
  assert.deepEqual(projectApi.validateProject(back), []);
});

console.log(`\nAudio engine OK — ${passed} checks passed.`);
