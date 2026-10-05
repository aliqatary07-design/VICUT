import { describe, expect, it } from "vitest";
import {
  addClip,
  addTrack,
  buildRenderPlan,
  createAudioEngine,
  createClip,
  createProject,
  createVoiceoverRecorder,
  isVoiceoverSupported,
  normalizationGainDb,
  planOfflineAudioMix,
  renderOfflineMix,
  resolveMix,
  setTrackDucking,
  VOICEOVER_MIME_CANDIDATES,
  type AudioContextLike,
  type EngineMix,
  type OfflineAudioContextLike,
  type OfflineRenderedBuffer,
  type VoiceoverBlobPart,
} from "../index.ts";
import { createEditorStore } from "../store.ts";
import { EditorValidationError } from "../types.ts";

// ---------------------------------------------------------------------------
// Fakes: Web Audio surface + biquad/comp nodes + channel-data buffers.
// ---------------------------------------------------------------------------

interface Call {
  method: string;
  args: number[];
}

function recParam(initial: number) {
  const calls: Call[] = [];
  const param = {
    value: initial,
    calls,
    setValueAtTime(v: number, t: number): void {
      param.value = v;
      calls.push({ method: "set", args: [v, t] });
    },
    linearRampToValueAtTime(v: number, t: number): void {
      param.value = v;
      calls.push({ method: "ramp", args: [v, t] });
    },
    setTargetAtTime(v: number, t: number, tau: number): void {
      param.value = v;
      calls.push({ method: "target", args: [v, t, tau] });
    },
    cancelScheduledValues(t: number): void {
      calls.push({ method: "cancel", args: [t] });
    },
  };
  return param;
}

interface FakeNodes {
  biquads: Array<{ type: string; freq: number; q: number; db: number }>;
  comps: Array<{ threshold: number; knee: number; ratio: number; attack: number; release: number }>;
}

function liveContext(channels: Record<string, Float32Array> = {}, meterValue = 0) {
  const sources: Array<{ rate: number; startedWith: number[] | null }> = [];
  const nodes: FakeNodes = { biquads: [], comps: [] };
  let decoded = 0;
  const ctx = {
    currentTime: 0,
    sampleRate: 48000,
    destination: {},
    state: "running",
    sources,
    nodes,
    get decoded() {
      return decoded;
    },
    tick(seconds: number): void {
      if (ctx.state === "running") ctx.currentTime += seconds;
    },
    async decodeAudioData(data: ArrayBuffer) {
      decoded += 1;
      const channel = new Float32Array(48000 * 4);
      return {
        duration: data.byteLength / 176400,
        sampleRate: 48000,
        numberOfChannels: 1,
        length: channel.length,
        getChannelData: () => channel,
      };
    },
    createBufferSource() {
      const source = {
        buffer: null,
        playbackRate: recParam(1),
        startedWith: null as number[] | null,
        stopped: false,
        connect(): void {},
        disconnect(): void {},
        start(when?: number, offset?: number, duration?: number): void {
          source.startedWith = [when ?? 0, offset ?? 0, duration ?? 0];
          sources.push({ rate: source.playbackRate.value, startedWith: source.startedWith });
        },
        stop(): void {
          source.stopped = true;
        },
      };
      return source;
    },
    createGain() {
      return { gain: recParam(1), connect(): void {}, disconnect(): void {} };
    },
    createBiquadFilter() {
      const slot = { type: "", freq: 0, q: 0, db: 0 };
      nodes.biquads.push(slot);
      const recording = (field: "freq" | "q" | "db") => {
        const param = recParam(0);
        const orig = param.setValueAtTime.bind(param);
        param.setValueAtTime = (v: number, t: number): void => {
          slot[field] = v;
          orig(v, t);
        };
        return param;
      };
      return {
        set type(v: string) {
          slot.type = v;
        },
        get type() {
          return slot.type;
        },
        frequency: recording("freq"),
        Q: recording("q"),
        gain: recording("db"),
        connect(): void {},
        disconnect(): void {},
      };
    },
    createDynamicsCompressor() {
      const node = {
        threshold: recParam(0),
        knee: recParam(0),
        ratio: recParam(1),
        attack: recParam(0),
        release: recParam(0),
        connect(): void {},
        disconnect(): void {},
      };
      nodes.comps.push({ threshold: 0, knee: 0, ratio: 0, attack: 0, release: 0 });
      const slot = nodes.comps[nodes.comps.length - 1];
      for (const [key, field] of [["threshold", "threshold"], ["knee", "knee"], ["ratio", "ratio"], ["attack", "attack"], ["release", "release"]] as const) {
        const param = node[key];
        const orig = param.setValueAtTime.bind(param);
        param.setValueAtTime = (v: number, t: number) => {
          slot[field] = v;
          orig(v, t);
        };
      }
      return node;
    },
    createAnalyser() {
      return {
        fftSize: 2048,
        connect(): void {},
        disconnect(): void {},
        getFloatTimeDomainData(array: Float32Array): void {
          array.fill(meterValue);
        },
      };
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
  void channels;
  return ctx;
}

function engineWith(bytes: Record<string, string>, meterValue = 0) {
  const fake = liveContext({}, meterValue);
  const engine = createAudioEngine({
    createContext: () => fake as unknown as AudioContextLike,
    readBytes: async (id: string) => {
      if (!(id in bytes)) throw new Error(`missing: ${id}`);
      return new TextEncoder().encode(bytes[id]).buffer as ArrayBuffer;
    },
    getHash: async (id: string) => `hash-${id}`,
    lookaheadSec: 0,
  });
  return { engine, fake };
}

function speechProject() {
  // Music bed (10s) + dialogue hit (2s at 4s) on separate lanes.
  let p = createProject({ name: "Duck" });
  p = addTrack(p, { kind: "audio", name: "Music" });
  p = addTrack(p, { kind: "audio", name: "Voice" });
  const [music, voice] = p.tracks.audio;
  p = addClip(p, createClip({ trackId: music.id, name: "bed", start: 0, duration: 1_200_000, assetId: "bed" }));
  p = addClip(p, createClip({ trackId: voice.id, name: "line", start: 480000, duration: 240000, assetId: "vox" }));
  return { p, musicId: music.id, voiceId: voice.id };
}

// ---------------------------------------------------------------------------
// resolveMix: audioFx carriage + ducking resolution (+mute/solo interplay)
// ---------------------------------------------------------------------------

describe("mix/audiofx-carriage", () => {
  it("carries a deep copy of the chain (no aliasing)", () => {
    let { p, musicId } = speechProject();
    const clipId = p.tracks.audio[0].clips[0].id;
    p = {
      ...p,
      tracks: {
        ...p.tracks,
        audio: p.tracks.audio.map((t) =>
          t.id === musicId
            ? {
              ...t,
              clips: t.clips.map((c) =>
                c.id === clipId
                  ? { ...c, audioFx: { eq: { lowDb: 3, midDb: 0, highDb: -2 }, pitchSt: 2 } }
                  : c,
              ),
            }
            : t,
        ),
      },
    };
    const mix = resolveMix(p, 0);
    expect(mix.clips[0].audioFx).toEqual({ eq: { lowDb: 3, midDb: 0, highDb: -2 }, pitchSt: 2 });
    // Mutating the mix never touches the doc.
    if (mix.clips[0].audioFx?.eq) mix.clips[0].audioFx.eq.lowDb = 99;
    expect(p.tracks.audio[0].clips[0].audioFx?.eq?.lowDb).toBe(3);
  });

  it("resolves ducking only for audible, existing, non-self sources", () => {
    const { p, musicId, voiceId } = speechProject();
    const ducked = setTrackDucking(p, musicId, {
      sourceTrackId: voiceId, depthDb: 12, attackTicks: 0, releaseTicks: 0,
    });
    expect(resolveMix(ducked, 0).ducking).toEqual([
      { musicTrackId: musicId, sourceTrackId: voiceId, depthDb: 12, attackTicks: 0, releaseTicks: 0 },
    ]);
    // Dangling source: no ducking (preserved for reactivation).
    const dangling = setTrackDucking(p, musicId, {
      sourceTrackId: "ghost", depthDb: 12, attackTicks: 0, releaseTicks: 0,
    });
    expect(resolveMix(dangling, 0).ducking).toEqual([]);
    // Self-ducking is ignored.
    expect(resolveMix(setTrackDucking(p, musicId, {
      sourceTrackId: musicId, depthDb: 12, attackTicks: 0, releaseTicks: 0,
    }), 0).ducking).toEqual([]);
    // Muted or solo-excluded dialogue sources never duck.
    const mutedVoice = {
      ...ducked,
      tracks: { ...ducked.tracks, audio: ducked.tracks.audio.map((t) => (t.id === voiceId ? { ...t, muted: true } : t)) },
    };
    expect(resolveMix(mutedVoice, 0).ducking).toEqual([]);
    const soloMusic = {
      ...ducked,
      tracks: { ...ducked.tracks, audio: ducked.tracks.audio.map((t) => (t.id === musicId ? { ...t, solo: true } : t)) },
    };
    expect(resolveMix(soloMusic, 0).ducking).toEqual([]);
  });
});

// ---------------------------------------------------------------------------
// Live engine: envelopes, EQ/comp nodes, pitch, gate, ducking, loudness
// ---------------------------------------------------------------------------

describe("engine/audio-depth", () => {
  function fxMix(): EngineMix {
    return {
      fromTicks: 0,
      trackGains: { t1: 1 },
      ducking: [],
      clips: [
        {
          clipId: "c1", trackId: "t1", assetId: "a1", volume: 0.8, speed: 1,
          startTicks: 0, durationTicks: 120000, sourceInTicks: 0,
          fadeInTicks: 0, fadeOutTicks: 0, trackGain: 1,
        },
      ],
    };
  }

  it("automates gain envelopes on the clip gain", async () => {
    const { engine } = engineWith({ a1: "pcm" });
    const mix = fxMix();
    mix.clips[0].audioFx = { envelope: [{ time: 0, gain: 0 }, { time: 120000, gain: 1 }] };
    const report = await engine.play(mix);
    expect(report.scheduled).toBe(1);
    const live = engine.__getLiveGainsForTests();
    const calls = live.clips[0].calls;
    expect(calls).toContainEqual({ method: "set", args: [0, 0] });
    expect(calls).toContainEqual({ method: "ramp", args: [0.8, 1] });
  });

  it("inserts EQ bands and compressor with exact params", async () => {
    const { engine, fake } = engineWith({ a1: "pcm" });
    const mix = fxMix();
    mix.clips[0].audioFx = {
      eq: { lowDb: 6, midDb: 0, highDb: -3 },
      comp: { thresholdDb: -18, ratio: 4, attackMs: 10, releaseMs: 200, kneeDb: 6 },
    };
    await engine.play(mix);
    expect(fake.nodes.biquads.map((b) => b.type)).toEqual(["lowshelf", "highshelf"]);
    expect(fake.nodes.biquads[0]).toMatchObject({ freq: 200, q: 0.7, db: 6 });
    expect(fake.nodes.biquads[1]).toMatchObject({ freq: 4000, db: -3 });
    expect(fake.nodes.comps).toEqual([
      { threshold: -18, knee: 6, ratio: 4, attack: 0.01, release: 0.2 },
    ]);
  });

  it("renders dry when factories are absent or stages are identity", async () => {
    const bare = liveContext();
    const { createBiquadFilter: _b, createDynamicsCompressor: _c, ...rest } = bare;
    void _b;
    void _c;
    const engine = createAudioEngine({
      createContext: () => rest as unknown as AudioContextLike,
      readBytes: async () => new TextEncoder().encode("x").buffer as ArrayBuffer,
      getHash: async (id: string) => `hash-${id}`,
      lookaheadSec: 0,
    });
    const mix = fxMix();
    mix.clips[0].audioFx = { eq: { lowDb: 6, midDb: 0, highDb: 0 }, comp: { thresholdDb: -12, ratio: 2, attackMs: 5, releaseMs: 50 } };
    const report = await engine.play(mix);
    expect(report.scheduled).toBe(1);
    // Identity chain also renders without nodes.
    const mix2 = fxMix();
    mix2.clips[0].audioFx = { eq: { lowDb: 0, midDb: 0, highDb: 0 } };
    await engine.play(mix2);
    expect(bare.nodes.biquads).toEqual([]);
  });

  it("scales playbackRate for pitch (varispeed)", async () => {
    const { engine, fake } = engineWith({ a1: "pcm" });
    const mix = fxMix();
    mix.clips[0].audioFx = { pitchSt: 12 };
    await engine.play(mix);
    expect(fake.sources.map((s) => s.rate)).toEqual([2]);
    const mixDown = fxMix();
    mixDown.clips[0].audioFx = { pitchSt: -12 };
    await engine.play(mixDown);
    expect(fake.sources.map((s) => s.rate)).toEqual([2, 0.5]);
  });

  it("ducks the music lane under dialogue windows", async () => {
    const { engine } = engineWith({ bed: "pcm", vox: "pcm" });
    const { p, musicId, voiceId } = speechProject();
    const ducked = setTrackDucking(p, musicId, {
      sourceTrackId: voiceId, depthDb: 12, attackTicks: 0, releaseTicks: 0,
    });
    const report = await engine.play(resolveMix(ducked, 0));
    expect(report.scheduled).toBe(2);
    const live = engine.__getLiveGainsForTests();
    const music = live.tracks.find((t) => t.trackId === musicId);
    expect(music).toBeDefined();
    const duckGain = 10 ** (-12 / 20);
    // Base 1 at t0, instant drop at 4s (set hold + same-timestamp ramp),
    // hold through 6s, instant rise, hold to the end.
    expect(music?.calls).toContainEqual({ method: "set", args: [1, 0] });
    expect(music?.calls).toContainEqual({ method: "set", args: [1, 4] });
    expect(music?.calls).toContainEqual({ method: "ramp", args: [duckGain, 4] });
    expect(music?.calls).toContainEqual({ method: "set", args: [duckGain, 6] });
    expect(music?.calls).toContainEqual({ method: "ramp", args: [1, 6] });
  });

  it("refreshes ducking on applyMix without restarting", async () => {
    const { engine, fake } = engineWith({ bed: "pcm", vox: "pcm" });
    const { p, musicId, voiceId } = speechProject();
    const ducked = setTrackDucking(p, musicId, {
      sourceTrackId: voiceId, depthDb: 12, attackTicks: 0, releaseTicks: 0,
    });
    const mix = resolveMix(ducked, 0);
    await engine.play(mix);
    fake.tick(5);
    const applied = engine.applyMix(mix);
    expect(applied.tracks).toBe(2);
    // Re-resolved from the 5s playhead: inside dialogue → the refresh
    // cancels stale ramps and holds the duck from now.
    const live = engine.__getLiveGainsForTests();
    const music = live.tracks.find((t) => t.trackId === musicId);
    expect(music?.calls).toContainEqual({ method: "cancel", args: [5] });
    expect(music?.calls).toContainEqual({ method: "set", args: [10 ** (-12 / 20), 5] });
  });

  it("reports loudness from the analyser block", async () => {
    const { engine } = engineWith({ a1: "pcm" }, 0.5);
    expect(engine.getLoudness()).toBeNull();
    await engine.play(fxMix());
    const loud = engine.getLoudness();
    expect(loud?.peakDbFS).toBeCloseTo(20 * Math.log10(0.5), 6);
    expect(loud?.rmsDbFS).toBeCloseTo(20 * Math.log10(0.5), 6);
    expect(typeof loud?.momentaryLufs).toBe("number");
    engine.stop();
    expect(engine.getLoudness()).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// Offline mixdown: same automation, nodes, ducking, sync
// ---------------------------------------------------------------------------

function offlineContext() {
  const paramCalls: Array<{ method: string; args: number[] }> = [];
  const starts: number[][] = [];
  const rates: number[] = [];
  const filters: Array<{ type: string }> = [];
  const comps: Array<{ threshold: number; ratio: number }> = [];
  const fakeParam = () => ({
    value: 0,
    setValueAtTime(value: number, time: number): void {
      paramCalls.push({ method: "set", args: [value, time] });
    },
    linearRampToValueAtTime(value: number, time: number): void {
      paramCalls.push({ method: "ramp", args: [value, time] });
    },
    cancelScheduledValues(time: number): void {
      paramCalls.push({ method: "cancel", args: [time] });
    },
  });
  const ctx: OfflineAudioContextLike = {
    sampleRate: 48000,
    destination: {},
    decodeAudioData: async (): Promise<OfflineRenderedBuffer> => ({
      sampleRate: 48000,
      numberOfChannels: 1,
      length: 48000 * 12,
      getChannelData: () => new Float32Array(48000 * 12).fill(0.5),
    }),
    createBufferSource: () => ({
      playbackRate: {
        setValueAtTime: (v: number) => rates.push(v),
        linearRampToValueAtTime: (v: number) => rates.push(v),
      },
      buffer: null,
      connect: () => {},
      start: (when: number, offset: number, duration: number) => {
        starts.push([when, offset, duration]);
      },
    }),
    createGain: () => ({ gain: fakeParam(), connect: () => {} }),
    createBiquadFilter: () => {
      const node = { type: "", frequency: fakeParam(), Q: fakeParam(), gain: fakeParam(), connect: () => {} };
      filters.push({ type: "" });
      const slot = filters[filters.length - 1];
      return new Proxy(node, {
        set(target, prop, value) {
          if (prop === "type" && typeof value === "string") slot.type = value;
          return Reflect.set(target, prop, value);
        },
      });
    },
    createDynamicsCompressor: () => {
      const slot = { threshold: 0, ratio: 0 };
      const track = (v: number, field: "threshold" | "ratio"): void => {
        slot[field] = v;
      };
      const param = (field: "threshold" | "ratio") => ({
        value: 0,
        setValueAtTime: (v: number, t: number): void => {
          track(v, field);
          paramCalls.push({ method: `comp-${field}`, args: [v, t] });
        },
        linearRampToValueAtTime: () => {},
        cancelScheduledValues: () => {},
      });
      comps.push(slot);
      return {
        threshold: param("threshold"),
        knee: fakeParam(),
        ratio: param("ratio"),
        attack: fakeParam(),
        release: fakeParam(),
        connect: () => {},
      };
    },
    startRendering: async () => ({
      sampleRate: 48000,
      numberOfChannels: 2,
      length: 96000,
      getChannelData: () => new Float32Array(96000),
    }),
  };
  return { ctx, paramCalls, starts, rates, filters, comps };
}

describe("mixdown/audio-depth", () => {
  it("carries audioFx + ducking field-for-field with the live mix", () => {
    const { p, musicId, voiceId } = speechProject();
    const clipId = p.tracks.audio[0].clips[0].id;
    const store = createEditorStore(null);
    store.loadProject(p);
    store.updateClipPatch(musicId, clipId, {
      audioFx: { eq: { lowDb: 2, midDb: 0, highDb: 0 }, pitchSt: -2 },
    });
    store.setTrackDucking(musicId, { sourceTrackId: voiceId, depthDb: 6, attackTicks: 12000, releaseTicks: 12000 });
    const project = store.getState().project;
    if (!project) throw new Error("no project");
    const plan = buildRenderPlan(project);
    const schedule = planOfflineAudioMix(plan);
    const mix = resolveMix(project, 0);
    expect(schedule.entries[0].audioFx).toEqual(mix.clips[0].audioFx);
    expect(schedule.ducking).toEqual(mix.ducking);
    expect(schedule.ducking).toHaveLength(1);
  });

  it("realizes envelope + pitch + EQ/comp with live-identical calls", async () => {
    const { p, musicId } = speechProject();
    const clipId = p.tracks.audio[0].clips[0].id;
    const store = createEditorStore(null);
    store.loadProject(p);
    store.updateClipPatch(musicId, clipId, {
      volume: 1,
      audioFx: {
        envelope: [{ time: 0, gain: 0 }, { time: 600000, gain: 1 }],
        eq: { lowDb: 6, midDb: 0, highDb: 0 },
        comp: { thresholdDb: -12, ratio: 3, attackMs: 5, releaseMs: 50 },
        pitchSt: 12,
      },
    });
    const project = store.getState().project;
    if (!project) throw new Error("no project");
    const plan = buildRenderPlan(project);
    const schedule = planOfflineAudioMix(plan);
    const { ctx, paramCalls, starts, rates, filters, comps } = offlineContext();
    const report = await renderOfflineMix(plan, schedule, {
      readBytes: async () => new ArrayBuffer(16),
      createContext: () => ctx,
    });
    expect(report.scheduled).toBe(2);
    // Pitch composes into the playback rate (varispeed).
    expect(rates).toContain(2);
    // Envelope corners ride the clip automation (0 at 0s, full by 5s).
    expect(paramCalls).toContainEqual({ method: "set", args: [0, 0] });
    expect(paramCalls).toContainEqual({ method: "ramp", args: [1, 5] });
    // One active EQ band + one compressor with exact params.
    expect(filters.map((f) => f.type)).toEqual(["lowshelf"]);
    expect(comps[0]).toMatchObject({ threshold: -12, ratio: 3 });
    // Export audio stays in sync: music bed starts at 0 with its full span.
    expect(starts[0][0]).toBe(0);
  });

  it("ducks music under dialogue with the same knots as live", async () => {
    const { p, musicId, voiceId } = speechProject();
    const ducked = setTrackDucking(p, musicId, {
      sourceTrackId: voiceId, depthDb: 12, attackTicks: 0, releaseTicks: 0,
    });
    const plan = buildRenderPlan(ducked);
    const schedule = planOfflineAudioMix(plan);
    const { ctx, paramCalls } = offlineContext();
    await renderOfflineMix(plan, schedule, {
      readBytes: async () => new ArrayBuffer(16),
      createContext: () => ctx,
    });
    const duckGain = 10 ** (-12 / 20);
    expect(paramCalls).toContainEqual({ method: "ramp", args: [duckGain, 4] });
    expect(paramCalls).toContainEqual({ method: "set", args: [duckGain, 6] });
    expect(paramCalls).toContainEqual({ method: "ramp", args: [1, 6] });
  });
});

// ---------------------------------------------------------------------------
// Store: audioFx patching, envelopes, ducking, normalization hooks
// ---------------------------------------------------------------------------

describe("store/audio-depth", () => {
  function twoLane() {
    const store = createEditorStore(null);
    store.newProject("AudioDepth");
    const mainId = store.getState().project?.tracks.main.id as string;
    store.addTrack({ kind: "audio", name: "Music" });
    store.addTrack({ kind: "audio", name: "Voice" });
    const project = store.getState().project;
    if (!project) throw new Error("no project");
    const [music, voice] = project.tracks.audio;
    store.addClip(createClip({ trackId: music.id, name: "bed", start: 0, duration: 240000 }));
    void mainId;
    return { store, musicId: music.id, voiceId: voice.id };
  }

  it("patches and clears the chain as one undoable edit", () => {
    const { store, musicId } = twoLane();
    const clipId = store.getState().project?.tracks.audio[0].clips[0].id as string;
    store.patchAudioFx(musicId, clipId, { eq: { lowDb: 2, midDb: 0, highDb: 0 } });
    expect(store.getState().project?.tracks.audio[0].clips[0].audioFx?.eq?.lowDb).toBe(2);
    store.patchAudioFx(musicId, clipId, { pitchSt: -2 });
    expect(store.getState().project?.tracks.audio[0].clips[0].audioFx?.pitchSt).toBe(-2);
    expect(store.getState().project?.tracks.audio[0].clips[0].audioFx?.eq?.lowDb).toBe(2);
    expect(() => store.patchAudioFx(musicId, clipId, { eq: { lowDb: 99, midDb: 0, highDb: 0 } })).toThrow(
      EditorValidationError,
    );
    store.clearAudioFx(musicId, clipId);
    expect(store.getState().project?.tracks.audio[0].clips[0].audioFx).toBeUndefined();
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.audio[0].clips[0].audioFx?.pitchSt).toBe(-2);
  });

  it("edits envelope points through the store", () => {
    const { store, musicId } = twoLane();
    const clipId = store.getState().project?.tracks.audio[0].clips[0].id as string;
    const clip = store.getState().project?.tracks.audio[0].clips[0];
    if (!clip) throw new Error("no clip");
    store.upsertGainPoint(musicId, clipId, clip.start + 60000, 0.25);
    expect(store.getState().project?.tracks.audio[0].clips[0].audioFx?.envelope).toEqual([
      { time: 60000, gain: 0.25 },
    ]);
    store.removeGainPoint(musicId, clipId, clip.start + 60000);
    expect(store.getState().project?.tracks.audio[0].clips[0].audioFx).toBeUndefined();
    expect(store.undo()).toBe(true);
  });

  it("previews fades without journaling, commits on release", () => {
    const { store, musicId } = twoLane();
    const clipId = store.getState().project?.tracks.audio[0].clips[0].id as string;
    store.setFadeRaw(musicId, clipId, { fadeInTicks: 12000 });
    expect(store.getState().project?.tracks.audio[0].clips[0].fadeInTicks).toBe(12000);
    // The preview rides outside history: undo steps past it to the addClip
    // commit, and redo restores the clip without the previewed fade.
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.audio[0].clips).toHaveLength(0);
    expect(store.redo()).toBe(true);
    expect(store.getState().project?.tracks.audio[0].clips[0].fadeInTicks).toBeUndefined();
    store.updateClipPatch(musicId, clipId, { fadeOutTicks: 24000 });
    expect(store.getState().project?.tracks.audio[0].clips[0].fadeOutTicks).toBe(24000);
    expect(store.undo()).toBe(true);
    expect(store.getState().project?.tracks.audio[0].clips[0].fadeOutTicks).toBeUndefined();
  });

  it("scales automation by the normalization offset in both schedulers", async () => {
    const { engine } = engineWith({ a1: "pcm" });
    const mix: EngineMix = {
      fromTicks: 0,
      trackGains: { t1: 1 },
      ducking: [],
      clips: [{
        clipId: "c1", trackId: "t1", assetId: "a1", volume: 0.5, speed: 1,
        startTicks: 0, durationTicks: 120000, sourceInTicks: 0,
        fadeInTicks: 0, fadeOutTicks: 0, trackGain: 1,
        audioFx: { normGainDb: 6 },
      }],
    };
    await engine.play(mix);
    const live = engine.__getLiveGainsForTests();
    expect(live.clips[0].calls).toContainEqual({
      method: "set", args: [0.5 * 10 ** (6 / 20), 0],
    });
  });

  it("sets ducking (allowed on locked lanes) with validation", () => {
    const { store, musicId, voiceId } = twoLane();
    store.setTrackDucking(musicId, { sourceTrackId: voiceId, depthDb: 6, attackTicks: 12000, releaseTicks: 12000 });
    expect(store.getState().project?.tracks.audio[0].ducking?.depthDb).toBe(6);
    expect(() =>
      store.setTrackDucking(musicId, { sourceTrackId: voiceId, depthDb: 99, attackTicks: 0, releaseTicks: 0 }),
    ).toThrow(EditorValidationError);
    expect(() =>
      store.setTrackDucking(musicId, { sourceTrackId: "  ", depthDb: 6, attackTicks: 0, releaseTicks: 0 }),
    ).toThrow(EditorValidationError);
    store.setTrackFlags(musicId, { locked: true });
    store.setTrackDucking(musicId, undefined);
    expect(store.getState().project?.tracks.audio[0].ducking).toBeUndefined();
    expect(store.undo()).toBe(true);
  });

  it("normalizes by measured peak through a norm patch", () => {
    const { store, musicId } = twoLane();
    const clipId = store.getState().project?.tracks.audio[0].clips[0].id as string;
    const pcm = new Float32Array([0.1, -0.25, 0.05]);
    const gain = normalizationGainDb(pcm, -1);
    if (gain === null) throw new Error("expected a gain");
    store.patchAudioFx(musicId, clipId, { normGainDb: Math.round(gain * 100) / 100 });
    const stored = store.getState().project?.tracks.audio[0].clips[0].audioFx?.normGainDb;
    expect(stored).toBeCloseTo(-1 - 20 * Math.log10(0.25), 2);
  });
});

// ---------------------------------------------------------------------------
// Voiceover: support gating + injectable recording flow
// ---------------------------------------------------------------------------

describe("voiceover", () => {
  function fakes() {
    const stopped: string[] = [];
    const stream = { getTracks: () => [{ stop: () => void stopped.push("mic") }] };
    let recorder: {
      mimeType: string;
      state: string;
      ondataavailable: ((event: { data: VoiceoverBlobPart }) => void) | null;
      onstop: (() => void) | null;
      start: () => void;
      stop: () => void;
    } | null = null;
    return {
      stopped,
      stream,
      getRecorder: () => recorder,
      deps: {
        hasMediaDevices: () => true,
        getUserMedia: async () => stream,
        createRecorder: () => {
          recorder = {
            mimeType: VOICEOVER_MIME_CANDIDATES[0],
            state: "inactive",
            ondataavailable: null,
            onstop: null,
            start(): void {
              if (!recorder) throw new Error("gone");
              recorder.state = "recording";
              recorder.ondataavailable?.({ data: "chunk-a" });
              recorder.ondataavailable?.({ data: "chunk-b" });
            },
            stop(): void {
              if (!recorder) throw new Error("gone");
              recorder.state = "inactive";
              recorder.onstop?.();
            },
          };
          return recorder;
        },
        createBlob: (parts: unknown[], mimeType: string) =>
          new Blob(parts as BlobPart[], { type: mimeType }),
        now: (() => {
          let t = 1000;
          return () => (t += 500);
        })(),
      },
    };
  }

  it("gates on platform support (false in bare Node)", () => {
    expect(isVoiceoverSupported()).toBe(false);
    expect(isVoiceoverSupported({ hasMediaDevices: () => false })).toBe(false);
    expect(isVoiceoverSupported(fakes().deps)).toBe(true);
    expect(VOICEOVER_MIME_CANDIDATES.length).toBeGreaterThan(0);
  });

  it("records a take and releases the microphone", async () => {
    const { deps, stopped, getRecorder } = fakes();
    const rec = createVoiceoverRecorder(deps);
    expect(rec.state).toBe("inactive");
    await rec.start();
    expect(rec.state).toBe("recording");
    expect(getRecorder()?.mimeType).toBe(VOICEOVER_MIME_CANDIDATES[0]);
    const take = await rec.stop();
    expect(take.mimeType).toBe(VOICEOVER_MIME_CANDIDATES[0]);
    expect(take.durationMs).toBe(500);
    expect(await take.blob.text()).toBe("chunk-achunk-b");
    expect(stopped).toEqual(["mic"]);
    expect(rec.state).toBe("inactive");
  });

  it("rejects misuse and disposes cleanly", async () => {
    const { deps } = fakes();
    const rec = createVoiceoverRecorder(deps);
    await expect(rec.stop()).rejects.toThrow(/not recording/);
    await rec.start();
    await expect(rec.start()).rejects.toThrow(/already recording/);
    rec.dispose();
    expect(rec.state).toBe("inactive");
    await expect(rec.stop()).rejects.toThrow(/not recording/);
  });
});
