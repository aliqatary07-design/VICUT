import { describe, expect, it } from "vitest";
import {
  createAudioEngine,
  resolveMix,
  resyncEngineAfterSeek,
  type AudioContextLike,
  type DecodedAudioBuffer,
  type EngineMix,
} from "../audioengine.ts";
import { addClip, addTrack, createClip, createProject } from "../project.ts";
import { createEditorStore } from "../store.ts";
import { EditorValidationError } from "../types.ts";

// ---------------------------------------------------------------------------
// Minimal fake Web Audio surface with a manual clock.
// ---------------------------------------------------------------------------

interface Call {
  method: string;
  args: number[];
}

function makeParam(initial: number) {
  const calls: Call[] = [];
  const param = {
    value: initial,
    calls,
    setValueAtTime(v: number, t: number): void {
      param.value = v;
      calls.push({ method: "setValueAtTime", args: [v, t] });
    },
    linearRampToValueAtTime(v: number, t: number): void {
      param.value = v;
      calls.push({ method: "linearRamp", args: [v, t] });
    },
    setTargetAtTime(v: number, t: number, tau: number): void {
      param.value = v;
      calls.push({ method: "setTarget", args: [v, t, tau] });
    },
    cancelScheduledValues(t: number): void {
      calls.push({ method: "cancel", args: [t] });
    },
  };
  return param;
}

export interface FakeSource {
  buffer: DecodedAudioBuffer | null;
  playbackRate: ReturnType<typeof makeParam>;
  startedWith: number[] | null;
  stopped: boolean;
  connect(dest: unknown): void;
  disconnect(): void;
  start(when?: number, offset?: number, duration?: number): void;
  stop(): void;
}

export interface FakeContext extends AudioContextLike {
  currentTime: number;
  state: string;
  tick(seconds: number): void;
  sources: FakeSource[];
  decoded: number;
}

function makeFakeContext(meterValue = 0): FakeContext {
  const sources: FakeSource[] = [];
  let decoded = 0;
  const ctx: FakeContext = {
    currentTime: 0,
    sampleRate: 44100,
    destination: {},
    state: "running",
    sources,
    get decoded() {
      return decoded;
    },
    tick(seconds: number): void {
      // A suspended/closed clock stands still, like the real thing.
      if (ctx.state === "running") ctx.currentTime += seconds;
    },
    async decodeAudioData(data: ArrayBuffer) {
      decoded += 1;
      return { duration: data.byteLength / 176400, sampleRate: 44100, numberOfChannels: 1 };
    },
    createBufferSource(): FakeSource {
      const source: FakeSource = {
        buffer: null,
        playbackRate: makeParam(1),
        startedWith: null,
        stopped: false,
        connect(): void {},
        disconnect(): void {},
        start(when?: number, offset?: number, duration?: number): void {
          source.startedWith = [when ?? 0, offset ?? 0, duration ?? 0];
        },
        stop(): void {
          source.stopped = true;
        },
      };
      sources.push(source);
      return source as unknown as FakeSource;
    },
    createGain() {
      return { gain: makeParam(1), connect(): void {}, disconnect(): void {} };
    },
    createAnalyser() {
      const analyser = {
        fftSize: 2048,
        connect(): void {},
        disconnect(): void {},
        getFloatTimeDomainData(array: Float32Array): void {
          array.fill(meterValue);
        },
      };
      return analyser;
    },
    async suspend(): Promise<void> {
      ctx.state = "suspended";
    },
    async resume(): Promise<void> {
      ctx.state = "running";
    },
    async close(): Promise<void> {
      ctx.state = "closed";
    },
  };
  return ctx;
}

function audioProject() {
  let p = createProject({ name: "Mix" });
  p = addTrack(p, { kind: "audio", name: "A" });
  p = addTrack(p, { kind: "audio", name: "B" });
  const [a, b] = p.tracks.audio;
  return { p, aId: a.id, bId: b.id };
}

function clipOn(trackId: string, extra = {}) {
  return createClip({ trackId, name: "c", start: 0, duration: 120000, ...extra });
}

describe("resolveMix", () => {
  it("resolves one clip with volume, speed, fades, and lane gain", () => {
    let { p, aId } = audioProject();
    p = addClip(
      p,
      clipOn(aId, { assetId: "asset-1", volume: 0.5, speed: 1.5, fadeInTicks: 12000, fadeOutTicks: 24000 }),
    );
    const mix = resolveMix(p, 0);
    expect(mix.clips).toHaveLength(1);
    expect(mix.clips[0]).toMatchObject({
      assetId: "asset-1",
      volume: 0.5,
      speed: 1.5,
      fadeInTicks: 12000,
      fadeOutTicks: 24000,
      trackGain: 1,
    });
    expect(mix.trackGains[aId]).toBe(1);
  });

  it("applies the mute matrix", () => {
    let { p, aId, bId } = audioProject();
    p = addClip(p, clipOn(aId, { assetId: "x" }));
    p = addClip(p, clipOn(bId, { assetId: "y" }));
    const muted = { ...p, tracks: { ...p.tracks, audio: p.tracks.audio.map((t) => (t.id === aId ? { ...t, muted: true } : t)) } };
    const mix = resolveMix(muted, 0);
    expect(mix.trackGains[aId]).toBe(0);
    expect(mix.trackGains[bId]).toBe(1);
  });

  it("applies the solo matrix without video cross-talk", () => {
    let { p, aId, bId } = audioProject();
    p = addClip(p, clipOn(aId, { assetId: "x" }));
    p = addClip(p, clipOn(bId, { assetId: "y" }));
    // No solos: everything audible.
    expect(Object.values(resolveMix(p, 0).trackGains)).toEqual([1, 1]);
    // Solo A: B drops out.
    const soloed = {
      ...p,
      tracks: { ...p.tracks, audio: p.tracks.audio.map((t) => (t.id === aId ? { ...t, solo: true } : t)) },
    };
    const mix = resolveMix(soloed, 0);
    expect(mix.trackGains[aId]).toBe(1);
    expect(mix.trackGains[bId]).toBe(0);
    // A video solo never silences audio lanes.
    let withVideo = addTrack(p, { kind: "overlay", name: "V" });
    withVideo = {
      ...withVideo,
      tracks: { ...withVideo.tracks, overlay: [{ ...withVideo.tracks.overlay[0], solo: true }] },
    };
    expect(Object.values(resolveMix(withVideo, 0).trackGains)).toEqual([1, 1]);
  });

  it("schedules overlapping clips on parallel lanes", () => {
    let { p, aId, bId } = audioProject();
    p = addClip(p, clipOn(aId, { assetId: "x" }));
    p = addClip(p, clipOn(bId, { assetId: "y" }));
    const mix = resolveMix(p, 60000);
    expect(mix.clips).toHaveLength(2);
    // Past clips are excluded from scheduling.
    expect(resolveMix(p, 120000).clips).toHaveLength(0);
    expect(resolveMix(p, 200000).clips).toHaveLength(0);
  });
});

function engineWith(bytes: Record<string, string>, meterValue = 0) {
  const fake = makeFakeContext(meterValue);
  const engine = createAudioEngine({
    createContext: () => fake,
    readBytes: async (id: string) => {
      if (!(id in bytes)) throw new Error(`missing: ${id}`);
      return new TextEncoder().encode(bytes[id]).buffer as ArrayBuffer;
    },
    getHash: async (id: string) => `hash-${id}`,
    lookaheadSec: 0,
  });
  return { engine, fake };
}

function oneClipMix(extra = {}): EngineMix {
  return {
    fromTicks: 0,
    trackGains: { t1: 1 },
    ducking: [],
    clips: [
      {
        clipId: "c1",
        trackId: "t1",
        assetId: "a1",
        volume: 0.8,
        speed: 1,
        startTicks: 0,
        durationTicks: 120000,
        sourceInTicks: 0,
        fadeInTicks: 24000,
        fadeOutTicks: 24000,
        trackGain: 1,
        ...extra,
      },
    ],
  };
}

describe("engine graph", () => {
  it("plays one clip with speed, fades, and lane gain", async () => {
    const { engine, fake } = engineWith({ a1: "pcm-data" });
    const report = await engine.play(oneClipMix());
    expect(report.scheduled).toBe(1);
    expect(report.skipped).toEqual([]);
    expect(engine.getStatus()).toBe("playing");
    expect(fake.sources).toHaveLength(1);
    const source = fake.sources[0];
    expect(source.playbackRate.value).toBe(1);
    expect(source.startedWith?.[0]).toBe(0);
    // Fade automation on the clip gain: 0 → 0.8 over [0, 0.2s], hold,
    // 0.8 → 0 over [0.8s, 1s]. Track gain staged at 1.
    const live = engine.__getLiveGainsForTests();
    expect(live.tracks).toHaveLength(1);
    expect(live.tracks[0].calls).toContainEqual({ method: "setValueAtTime", args: [1, 0] });
    const ramps = live.clips[0].calls.filter((c) => c.method === "linearRamp");
    expect(ramps).toContainEqual({ method: "linearRamp", args: [0.8, 0.2] });
    expect(ramps).toContainEqual({ method: "linearRamp", args: [0, 1] });
  });

  it("reports speed on playbackRate and skips bad clips gracefully", async () => {
    const { engine, fake } = engineWith({ a1: "x", a2: "y" });
    const mix = oneClipMix();
    mix.clips[0].speed = 2;
    mix.clips.push({ ...mix.clips[0], clipId: "c2", assetId: "a2", speed: 0.5 });
    mix.clips.push({ ...mix.clips[0], clipId: "c3", assetId: undefined });
    mix.clips.push({ ...mix.clips[0], clipId: "c4", assetId: "ghost" });
    const report = await engine.play(mix);
    expect(report.scheduled).toBe(2);
    expect(report.skipped.map((s) => s.clipId).sort()).toEqual(["c3", "c4"]);
    const rates = fake.sources.map((s) => s.playbackRate.value).sort();
    expect(rates).toEqual([0.5, 2]);
  });

  it("plays, pauses, resumes, and seeks on the audio clock", async () => {
    const { engine, fake } = engineWith({ a1: "pcm" });
    await engine.play(oneClipMix());
    fake.tick(5);
    expect(engine.getPlayheadTicks()).toBe(600000);
    await engine.pause();
    expect(engine.getStatus()).toBe("paused");
    fake.tick(5);
    // Frozen while suspended.
    expect(engine.getPlayheadTicks()).toBe(null);
    await engine.resume();
    fake.tick(5);
    expect(engine.getPlayheadTicks()).toBe(1200000);
    engine.stop();
    expect(engine.getPlayheadTicks()).toBe(null);
    expect(engine.getStatus()).toBe("stopped");
  });

  it("measures zero drift over a simulated 30 seconds", async () => {
    const { engine, fake } = engineWith({ a1: "pcm" });
    await engine.play(oneClipMix());
    // Simulate ~60Hz rAF ticks for 30 seconds of audio-clock time.
    for (let i = 0; i < 1800; i++) fake.tick(1 / 60);
    expect(fake.currentTime).toBeCloseTo(30, 9);
    expect(engine.getPlayheadTicks()).toBe(3600000);
  });

  it("reports master level from the analyser", async () => {
    const { engine } = engineWith({ a1: "pcm" }, 0.5);
    expect(engine.getMasterLevel()).toBe(0);
    await engine.play(oneClipMix());
    expect(engine.getMasterLevel()).toBeCloseTo(0.5, 9);
    engine.stop();
    expect(engine.getMasterLevel()).toBe(0);
  });

  it("live-updates gains without restarting sources", async () => {
    const { engine, fake } = engineWith({ a1: "pcm" });
    const mix = oneClipMix();
    await engine.play(mix);
    const before = fake.sources.length;
    const applied = engine.applyMix({
      ...mix,
      trackGains: { t1: 0 },
      clips: [{ ...mix.clips[0], volume: 0.25 }],
    });
    expect(applied).toEqual({ tracks: 1, clips: 1 });
    expect(fake.sources.length).toBe(before);
  });

  it("caches decoded buffers per content hash", async () => {
    const { engine, fake } = engineWith({ a1: "pcm" });
    await engine.play(oneClipMix());
    await engine.play(oneClipMix());
    expect(fake.decoded).toBe(1);
    expect(engine.bufferCacheSize()).toBe(1);
    engine.pruneBuffers(new Set());
    expect(engine.bufferCacheSize()).toBe(0);
  });

  it("fails loudly when no context exists", async () => {
    const engine = createAudioEngine({
      createContext: () => {
        throw new Error("no AudioContext");
      },
    });
    await expect(engine.play(oneClipMix())).rejects.toThrow(/unavailable/);
    expect(engine.getStatus()).toBe("unsupported");
    expect(engine.getPlayheadTicks()).toBe(null);
  });
});

describe("fade model", () => {
  it("validates fade fields and round-trips", () => {
    const store = createEditorStore(null);
    store.newProject("Fades");
    const mainId = store.getState().project?.tracks.main.id as string;
    store.addClip(createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
    const id = store.getState().project?.tracks.main.clips[0].id as string;
    store.updateClipPatch(mainId, id, { fadeInTicks: 500, fadeOutTicks: 1000 });
    const clip = store.getState().project?.tracks.main.clips[0];
    expect(clip?.fadeInTicks).toBe(500);
    expect(clip?.fadeOutTicks).toBe(1000);
    expect(() => store.updateClipPatch(mainId, id, { fadeInTicks: -1 })).toThrow(
      EditorValidationError,
    );
    expect(() => store.updateClipPatch(mainId, id, { fadeOutTicks: 1.5 })).toThrow(
      EditorValidationError,
    );
    expect(store.undo()).toBe(true);
  });
});

describe("engine resync (seek while playing)", () => {
  function seekProject() {
    let p = createProject({ name: "Seek" });
    p = addTrack(p, { kind: "audio", name: "A" });
    const aId = p.tracks.audio[0].id;
    p = addClip(p, createClip({ trackId: aId, name: "s", start: 0, duration: 2400000, assetId: "a1" }));
    return p;
  }

  it("restarts the mix at the seek target", async () => {
    const { engine, fake } = engineWith({ a1: "pcm-bytes" });
    const p = seekProject();
    await engine.play({ ...oneClipMix(), fromTicks: 0 });
    void p;
    fake.tick(2);
    expect(engine.getPlayheadTicks()).toBe(240000);
    await resyncEngineAfterSeek(engine, seekProject(), 600000);
    expect(engine.getStatus()).toBe("playing");
    fake.tick(1);
    expect(engine.getPlayheadTicks()).toBe(720000);
  });

  it("repeated scrubs settle exactly on the last target", async () => {
    const { engine, fake } = engineWith({ a1: "pcm-bytes" });
    const p = seekProject();
    await engine.play({ ...oneClipMix(), fromTicks: 0 });
    for (let i = 1; i <= 20; i++) {
      await resyncEngineAfterSeek(engine, p, i * 120000);
    }
    fake.tick(0.5);
    expect(engine.getPlayheadTicks()).toBe(2400000 + 60000);
  });

  it("no-ops when the engine is idle", async () => {
    const { engine, fake } = engineWith({ a1: "pcm-bytes" });
    await resyncEngineAfterSeek(engine, seekProject(), 999000);
    expect(engine.getStatus()).toBe("stopped");
    expect(engine.getPlayheadTicks()).toBe(null);
    expect(fake.sources).toHaveLength(0);
  });
});
