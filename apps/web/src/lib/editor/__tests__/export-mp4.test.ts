import { describe, expect, it } from "vitest";
import { ArrayBufferTarget, Muxer } from "mp4-muxer";
import {
  addCue,
  createCue,
  cuesAt,
  getCaptions,
  addClip,
  addEffect,
  addTrack,
  buildRenderPlan,
  composeFrame,
  createClip,
  createExportQueue,
  createProject,
  DEFAULT_MP4_SETTINGS,
  detectMp4Capabilities,
  enqueueMp4Export,
  exportFrameTicks,
  exportMp4ViaRecorder,
  exportMp4ViaWebCodecs,
  isMp4ExportCancelled,
  mp4ValidationErrors,
  paintCompositedFrame,
  pcmToAudioChunks,
  planOfflineAudioMix,
  renderOfflineMix,
  resolveMp4OutputSpec,
  resolveRenderFrame,
  runMp4Export,
  selectRecorderMime,
  sourceTimeForPlayhead,
  upsertKeyframe,
  validateMp4Export,
  COMMON_RATES,
  type Mp4ExportSettings,
  type OfflineAudioContextLike,
  type OfflineRenderedBuffer,
  type PaintSourceResolver,
  type Project,
  type RenderPlan,
  type EncoderCtorLike,
  type VideoFrameCtorLike,
  type AudioDataCtorLike,
  type MuxerCtorLike,
  type MuxerTargetCtorLike,
  type RecorderCtorLike,
} from "../index.ts";
import { resolveMix } from "../audioengine.ts";

// ---------------------------------------------------------------------------
// Golden project: two videos, image overlay, audio bed, transforms,
// captions, opacity, fades, effects.
// ---------------------------------------------------------------------------

const GOLDEN_ASSETS = new Set(["v-a", "v-b", "i-logo", "a-bed"]);

function golden(): Project {
  let p = createProject({ name: "Golden", width: 1920, height: 1080, fps: COMMON_RATES.fps30 });
  p = addTrack(p, { kind: "overlay", name: "Ov1" });
  p = addTrack(p, { kind: "overlay", name: "Ov2" });
  p = addTrack(p, { kind: "audio", name: "Au" });
  const mainId = p.tracks.main.id;
  const [ov1, ov2] = p.tracks.overlay;
  const au = p.tracks.audio[0];

  const camA = createClip({
    trackId: mainId, name: "cam-a", start: 0, duration: 240_000, assetId: "v-a",
  });
  let camB = createClip({
    trackId: ov1.id, name: "cam-b", start: 60_000, duration: 120_000,
    sourceIn: 12_000, speed: 1, assetId: "v-b",
  });
  camB = upsertKeyframe(upsertKeyframe(camB, "opacity", 0, 0), "opacity", 120_000, 1);
  camB = upsertKeyframe(camB, "x", 0, 120);
  camB = addEffect(camB, "blur", 3);
  camB = addEffect(camB, "brightness", 1.2);
  let logo = createClip({
    trackId: ov2.id, name: "logo", start: 120_000, duration: 120_000, assetId: "i-logo",
  });
  logo = upsertKeyframe(logo, "scale", 0, 0.5);
  const bed = createClip({
    trackId: au.id, name: "bed", start: 0, duration: 240_000,
    volume: 0.8, assetId: "a-bed", fadeInTicks: 24_000, fadeOutTicks: 24_000,
  });

  p = addClip(p, camA);
  p = addClip(p, camB);
  p = addClip(p, logo);
  p = addClip(p, bed);
  p = addCue(p, createCue({ id: "cue-1", start: 0, end: 120_000, text: "hello\ngolden" }));
  p = addCue(p, createCue({ id: "cue-2", start: 120_000, end: 240_000, text: "world" }));
  return { ...p, background: { kind: "color", color: "#0a0a0a" } };
}

const SETTINGS_30: Mp4ExportSettings = { ...DEFAULT_MP4_SETTINGS };

// ---------------------------------------------------------------------------
// Settings + output spec
// ---------------------------------------------------------------------------

describe("mp4 output spec", () => {
  it("keeps source dims, exact frame count and container duration", () => {
    const plan = buildRenderPlan(golden());
    const spec = resolveMp4OutputSpec(plan, SETTINGS_30);
    expect([spec.width, spec.height]).toEqual([1920, 1080]);
    expect(spec.fps).toBe(30);
    expect(spec.totalFrames).toBe(60);
    expect(spec.durationSec).toBeCloseTo(2, 9);
    expect(spec.audioEnabled).toBe(true);
    expect(spec.videoCodec).toBe("avc1.640028");
    expect(spec.audioCodec).toBe("mp4a.40.2");
  });

  it("scales presets down preserving aspect with even dims", () => {
    const plan = buildRenderPlan(golden());
    const spec = resolveMp4OutputSpec(plan, { ...SETTINGS_30, resolution: "720p" });
    expect([spec.width, spec.height]).toEqual([1280, 720]);
    expect(spec.totalFrames).toBe(60);
  });

  it("resamples the schedule at the export fps", () => {
    const plan = buildRenderPlan(golden());
    const spec = resolveMp4OutputSpec(plan, { ...SETTINGS_30, fps: 60 });
    expect(spec.totalFrames).toBe(120);
    const ticks = exportFrameTicks(plan.durationTicks, 60);
    expect(ticks).toHaveLength(120);
    expect(ticks[0]).toBe(0);
    expect(ticks[ticks.length - 1]).toBeLessThan(plan.durationTicks);
    expect(ticks[1] - ticks[0]).toBe(2_000);
    expect(exportFrameTicks(0, 30)).toEqual([]);
  });

  it("maps quality tiers to bitrate and honors custom values", () => {
    const plan = buildRenderPlan(golden());
    const low = resolveMp4OutputSpec(plan, { ...SETTINGS_30, quality: "low" });
    const med = resolveMp4OutputSpec(plan, SETTINGS_30);
    const high = resolveMp4OutputSpec(plan, { ...SETTINGS_30, quality: "high" });
    expect(low.videoBitsPerSecond).toBeLessThan(med.videoBitsPerSecond);
    expect(med.videoBitsPerSecond).toBeLessThan(high.videoBitsPerSecond);
    const custom = resolveMp4OutputSpec(plan, {
      ...SETTINGS_30, quality: "custom", videoBitsPerSecond: 2_000_000,
    });
    expect(custom.videoBitsPerSecond).toBe(2_000_000);
  });
});

// ---------------------------------------------------------------------------
// Validation gate
// ---------------------------------------------------------------------------

describe("mp4 validation", () => {
  it("passes the golden project with no errors", () => {
    const issues = validateMp4Export(buildRenderPlan(golden()), SETTINGS_30, GOLDEN_ASSETS);
    expect(mp4ValidationErrors(issues)).toEqual([]);
  });

  it("rejects empty timelines", () => {
    const issues = validateMp4Export(
      buildRenderPlan(createProject({ name: "Empty" })), SETTINGS_30, new Set(),
    );
    expect(issues.some((i) => i.level === "error" && i.code === "EMPTY_TIMELINE")).toBe(true);
  });

  it("reports each missing-media clip", () => {
    const issues = validateMp4Export(buildRenderPlan(golden()), SETTINGS_30, new Set(["v-a"]));
    const missing = issues.filter((i) => i.code === "MISSING_MEDIA");
    expect(missing).toHaveLength(3);
    expect(missing.some((i) => i.message.includes("cam-b"))).toBe(true);
  });

  it("rejects bad settings", () => {
    const plan = buildRenderPlan(golden());
    expect(validateMp4Export(plan, { ...SETTINGS_30, fps: 0 }, GOLDEN_ASSETS).some(
      (i) => i.level === "error",
    )).toBe(true);
    expect(validateMp4Export(plan, { ...SETTINGS_30, quality: "custom" }, GOLDEN_ASSETS).some(
      (i) => i.code === "INVALID_BITRATE",
    )).toBe(true);
    expect(validateMp4Export(
      plan, { ...SETTINGS_30, audioBitsPerSecond: 1 }, GOLDEN_ASSETS,
    ).some((i) => i.code === "INVALID_AUDIO_BITRATE")).toBe(true);
  });

  it("warns on placeholder cards and silent audio, flags hidden video", () => {
    let p = golden();
    p = addClip(p, createClip({ trackId: p.tracks.main.id, name: "gap-card", start: 240_000, duration: 120_000 }));
    const issues = validateMp4Export(buildRenderPlan(p), SETTINGS_30, GOLDEN_ASSETS);
    expect(issues.some((i) => i.code === "PLACEHOLDER_CARDS" && i.level === "warning")).toBe(true);
    const noAudio = validateMp4Export(buildRenderPlan(golden()), SETTINGS_30, new Set(["v-a", "v-b", "i-logo"]));
    expect(noAudio.some((i) => i.code === "NO_AUDIBLE_AUDIO" && i.level === "warning")).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// Frame-level correctness at export fps (preview parity)
// ---------------------------------------------------------------------------

describe("golden frame correctness", () => {
  for (const fps of [24, 30, 60]) {
    it(`matches preview at every ${fps}fps export tick`, () => {
      const project = golden();
      const plan = buildRenderPlan(project);
      const ticks = exportFrameTicks(plan.durationTicks, fps);
      expect(ticks.length).toBe(Math.ceil(240_000 / (120_000 / fps)));
      const clips = [
        ...project.tracks.overlay.flatMap((t) => t.clips),
        ...project.tracks.main.clips,
      ];
      for (const at of ticks) {
        const preview = composeFrame(project, at, []);
        const frame = resolveRenderFrame(plan, at);
        expect(frame.layers.map((l) => l.clipId)).toEqual(preview.layers.map((l) => l.clipId));
        for (let i = 0; i < frame.layers.length; i++) {
          expect(frame.layers[i].opacity).toBeCloseTo(preview.layers[i].opacity, 9);
          expect(frame.layers[i].x).toBeCloseTo(preview.layers[i].x, 9);
          expect(frame.layers[i].scale).toBeCloseTo(preview.layers[i].scale, 9);
          expect(frame.layers[i].filter).toBe(preview.layers[i].filter);
          const clip = clips.find((c) => c.id === frame.layers[i].clipId);
          expect(frame.layers[i].sourceTicks).toBe(sourceTimeForPlayhead(clip!, at));
        }
        expect(frame.captions.map((c) => c.text)).toEqual(
          cuesAt(getCaptions(project), at).map((c) => c.text),
        );
      }
    });
  }
});

// ---------------------------------------------------------------------------
// Offline audio schedule (parity with the live engine)
// ---------------------------------------------------------------------------

describe("offline audio mix", () => {
  it("matches resolveMix field-for-field", () => {
    const project = golden();
    const plan = buildRenderPlan(project);
    const schedule = planOfflineAudioMix(plan);
    const mix = resolveMix(project, 0);
    expect(schedule.entries.map((e) => e.clipId)).toEqual(mix.clips.map((c) => c.clipId));
    expect(schedule.trackGains).toEqual(mix.trackGains);
    for (let i = 0; i < schedule.entries.length; i++) {
      const entry = schedule.entries[i];
      const clip = mix.clips[i];
      expect(entry.startTicks).toBe(clip.startTicks);
      expect(entry.durationTicks).toBe(clip.durationTicks);
      expect(entry.sourceInTicks).toBe(clip.sourceInTicks);
      expect(entry.volume).toBe(clip.volume);
      expect(entry.speed).toBe(clip.speed);
      expect(entry.fadeInTicks).toBe(clip.fadeInTicks);
      expect(entry.fadeOutTicks).toBe(clip.fadeOutTicks);
      expect(entry.trackGain).toBe(clip.trackGain);
    }
  });

  it("realizes engine-identical start() args and fade automation", async () => {
    const plan = buildRenderPlan(golden());
    const schedule = planOfflineAudioMix(plan);
    const paramCalls: Array<{ method: string; args: number[] }> = [];
    const starts: number[][] = [];
    const rates: number[] = [];
    const fakeParam = (v: number) => ({
      value: v,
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
    const fakeCtx: OfflineAudioContextLike = {
      sampleRate: 48000,
      destination: {},
      decodeAudioData: async () => ({
        sampleRate: 48000, numberOfChannels: 1, length: 192_000,
        getChannelData: () => new Float32Array(192_000),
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
      createGain: () => ({ gain: fakeParam(1), connect: () => {} }),
      startRendering: async () => ({
        sampleRate: 48000, numberOfChannels: 2, length: 96_000,
        getChannelData: () => new Float32Array(96_000),
      }),
    };
    const report = await renderOfflineMix(plan, schedule, {
      readBytes: async () => new ArrayBuffer(16),
      createContext: () => fakeCtx,
    });
    expect(report.scheduled).toBe(1);
    expect(report.skipped).toEqual([]);
    expect(report.pcm?.numberOfChannels).toBe(2);
    // Engine-identical buffer-time args: start 0, offset 0, duration 2s.
    expect(starts).toEqual([[0, 0, 2]]);
    expect(rates).toEqual([1]);
    // Track gain (1) is set first, then the clip automation:
    // fade in 0→0.8 over [0, 0.2], hold, fade out over [1.8, 2].
    expect(paramCalls).toEqual([
      { method: "set", args: [1, 0] },
      { method: "cancel", args: [0] },
      { method: "set", args: [0, 0] },
      { method: "ramp", args: [0.8, 0.2] },
      { method: "set", args: [0.8, 1.8] },
      { method: "ramp", args: [0, 2] },
    ]);
  });

  it("skips assetless clips and slices encoder-sized chunks", async () => {
    const plan = buildRenderPlan(golden());
    const schedule = planOfflineAudioMix(plan);
    const report = await renderOfflineMix(
      { ...plan, segments: plan.segments.map((s) => ({ ...s, assetId: undefined })) },
      { ...schedule, entries: schedule.entries.map((e) => ({ ...e, assetId: undefined })) },
      { readBytes: async () => new ArrayBuffer(8), createContext: () => { throw new Error("unused"); } },
    );
    expect(report.pcm).toBeNull();
    expect(report.skipped).toEqual([{ clipId: schedule.entries[0].clipId, reason: "no-bytes" }]);

    const left = new Float32Array(2500).fill(0.5);
    const right = new Float32Array(2500).fill(-0.25);
    const chunks = pcmToAudioChunks([left, right], 48000);
    expect(chunks).toHaveLength(3);
    expect(chunks.map((c) => c.frames)).toEqual([1024, 1024, 1024]);
    expect(chunks[0].timestampUs).toBe(0);
    expect(chunks[1].timestampUs).toBe(Math.round((1024 / 48000) * 1_000_000));
    // Tail is silence-padded to a full AAC frame.
    expect(chunks[2].planes[0][1023]).toBe(0);
    expect(chunks[2].planes[0][451]).toBeCloseTo(0.5, 6);
    expect(pcmToAudioChunks([], 48000)).toEqual([]);
  });
});

// ---------------------------------------------------------------------------
// Painter: order, transforms, cards, captions
// ---------------------------------------------------------------------------

function makeRecordingCtx() {
  const calls: Array<{ m: string; args: unknown[] }> = [];
  const rec = (m: string, args: unknown[] = []) => calls.push({ m, args });
  const gradient = { addColorStop: (...args: unknown[]) => rec("addColorStop", args) };
  const ctx = {
    calls,
    fillStyle: "",
    globalAlpha: 1,
    filter: "none",
    font: "",
    textAlign: "",
    textBaseline: "",
    fillRect: (...args: unknown[]) => rec("fillRect", args),
    save: () => rec("save"),
    restore: () => rec("restore"),
    translate: (...args: unknown[]) => rec("translate", args),
    scale: (...args: unknown[]) => rec("scale", args),
    rotate: (...args: unknown[]) => rec("rotate", args),
    rect: (...args: unknown[]) => rec("rect", args),
    clip: (...args: unknown[]) => rec("clip", args),
    drawImage: (...args: unknown[]) => rec("drawImage", args),
    fillText: (...args: unknown[]) => rec("fillText", args),
    measureText: (...args: unknown[]) => {
      rec("measureText", args);
      return { width: 200 };
    },
    createLinearGradient: (...args: unknown[]) => {
      rec("createLinearGradient", args);
      return gradient;
    },
    beginPath: () => rec("beginPath"),
    roundRect: (...args: unknown[]) => rec("roundRect", args),
    fill: () => rec("fill"),
  };
  return ctx;
}

function fakeElement(v: string): CanvasImageSource {
  return { v } as unknown as CanvasImageSource;
}

/**
 * Software scratch canvas, capped at 16px for test speed (the pipeline
 * kernels are covered at real sizes by fx-pipeline.test.ts).
 */
function makeScratchTracker() {
  const calls: string[] = [];
  const scratch = (w: number, h: number) => {
    const cw = Math.max(1, Math.min(16, Math.round(w)));
    const ch = Math.max(1, Math.min(16, Math.round(h)));
    const data = new Uint8ClampedArray(cw * ch * 4).fill(128);
    return {
      canvas: { width: cw, height: ch },
      ctx: {
        drawImage: () => {
          calls.push("drawImage-scratch");
        },
        getImageData: () => {
          calls.push("getImageData");
          return { data: data.slice(), width: cw, height: ch };
        },
        putImageData: () => {
          calls.push("putImageData");
        },
      },
    };
  };
  return { calls, scratch };
}

function goldenResolver(seen: string[]): PaintSourceResolver {
  return {
    getSource: async (assetId: string, sourceTicks: number) => {
      seen.push(`${assetId}@${sourceTicks}`);
      if (assetId === "v-a") return { kind: "video", element: fakeElement("a"), width: 1920, height: 1080 };
      if (assetId === "v-b") return { kind: "video", element: fakeElement("b"), width: 1280, height: 720 };
      if (assetId === "i-logo") return { kind: "image", element: fakeElement("logo"), width: 400, height: 200 };
      return null;
    },
  };
}

describe("compositing painter", () => {
  it("paints background, layers bottom-to-top, then captions", async () => {
    const plan = buildRenderPlan(golden());
    // At t=130000: cam-a (main) + cam-b (overlay, opacity ramp) + logo (overlay).
    const frame = resolveRenderFrame(plan, 130_000);
    expect(frame.layers.map((l) => l.label)).toEqual(["cam-a", "cam-b", "logo"]);
    const ctx = makeRecordingCtx();
    const seen: string[] = [];
    const tracker = makeScratchTracker();
    const report = await paintCompositedFrame(
      ctx as unknown as CanvasRenderingContext2D, frame, plan, 1280, 720,
      goldenResolver(seen),
      { scratch: tracker.scratch },
    );
    expect(report.layers.map((l) => l.painted)).toEqual(["video", "video", "image"]);
    expect(report.captions).toBe(1);
    const kinds = ctx.calls.map((c) => c.m);
    // Background fill comes before any drawImage.
    expect(kinds[0]).toBe("fillRect");
    const firstDraw = kinds.indexOf("drawImage");
    expect(firstDraw).toBeGreaterThan(0);
    expect(ctx.calls.filter((c) => c.m === "drawImage")).toHaveLength(3);
    // Only the effected layer (cam-b blur) runs the pixel pipeline.
    expect(tracker.calls.filter((c) => c === "getImageData")).toHaveLength(1);
    expect(tracker.calls.filter((c) => c === "putImageData")).toHaveLength(1);
    // Caption pill + text come after the last layer.
    expect(kinds.lastIndexOf("fillText")).toBeGreaterThan(kinds.lastIndexOf("drawImage"));
    // Video resolver was consulted with buffer-time source ticks.
    expect(seen.some((s) => s.startsWith("v-a@"))).toBe(true);
    expect(seen).toContain("v-b@82000");
  });

  it("applies opacity, filter and translate/scale like preview", async () => {
    const plan = buildRenderPlan(golden());
    // cam-b at 120000: opacity 0.5 (ramp midpoint), x=120, blur+brightness.
    const frame = resolveRenderFrame(plan, 120_000);
    const camB = frame.layers.find((l) => l.label === "cam-b");
    expect(camB?.opacity).toBeCloseTo(0.5, 6);
    expect(camB?.filter).toBe("blur(3px) brightness(1.2)");
    const ctx = makeRecordingCtx();
    const alphas: number[] = [];
    const proxied = new Proxy(ctx, {
      set: (target, prop, value) => {
        if (prop === "globalAlpha") alphas.push(value);
        return Reflect.set(target, prop, value);
      },
    });
    const tracker = makeScratchTracker();
    await paintCompositedFrame(
      proxied as unknown as CanvasRenderingContext2D, frame, plan, 1920, 1080,
      goldenResolver([]),
      { scratch: tracker.scratch },
    );
    expect(alphas).toContain(0.5);
    // Renderer-level effects replace ctx.filter: the blur string must NOT
    // reach the canvas — the pipeline ran instead (putImageData recorded).
    expect(tracker.calls.filter((c) => c === "putImageData")).toHaveLength(1);
    // translate carries the x offset: per layer the painter emits
    // translate(origin + offset) then translate(-origin) — cam-b is layer 1.
    const translates = ctx.calls.filter((c) => c.m === "translate").map((c) => c.args);
    expect(translates).toHaveLength(6);
    // cam-b: centered 1280x720-fit in 1920x1080 → origin (960, 540), +120 x-shift.
    expect(translates[2]).toEqual([960 + 120, 540]);
    expect(translates[3]).toEqual([-960, -540]);
    const scales = ctx.calls.filter((c) => c.m === "scale").map((c) => c.args);
    expect(scales[2]).toEqual([0.5, 0.5]);
  });

  it("falls back to cards for missing and assetless clips", async () => {
    const plan = buildRenderPlan(golden());
    const frame = resolveRenderFrame(plan, 130_000);
    const ctx = makeRecordingCtx();
    const report = await paintCompositedFrame(
      ctx as unknown as CanvasRenderingContext2D, frame, plan, 1280, 720,
      { getSource: async () => null },
    );
    expect(report.layers.map((l) => l.painted)).toEqual(["card-missing", "card-missing", "card-missing"]);
    const texts = ctx.calls.filter((c) => c.m === "fillText").map((c) => String(c.args[0]));
    expect(texts.some((t) => t.includes("Missing media"))).toBe(true);

    // Hand-made clips (no assetId) render as label cards with source info.
    let bare = createProject({ name: "Bare", width: 640, height: 360 });
    bare = addClip(bare, createClip({ trackId: bare.tracks.main.id, name: "title", start: 0, duration: 120_000 }));
    const barePlan = buildRenderPlan(bare);
    const bareCtx = makeRecordingCtx();
    const bareReport = await paintCompositedFrame(
      bareCtx as unknown as CanvasRenderingContext2D,
      resolveRenderFrame(barePlan, 1000),
      barePlan,
      640,
      360,
      { getSource: async () => null },
    );
    expect(bareReport.layers.map((l) => l.painted)).toEqual(["card-text"]);
    const bareTexts = bareCtx.calls.filter((c) => c.m === "fillText").map((c) => String(c.args[0]));
    expect(bareTexts).toContain("title");
  });

  it("composites blend modes and runs masked pipelines", async () => {
    let p = createProject({ name: "Blend", width: 640, height: 360 });
    p = addTrack(p, { kind: "overlay", name: "Ov" });
    const mainId = p.tracks.main.id;
    const ovId = p.tracks.overlay[0].id;
    p = addClip(p, createClip({ trackId: mainId, name: "base", start: 0, duration: 120_000, assetId: "v-a" }));
    let top = createClip({ trackId: ovId, name: "top", start: 0, duration: 120_000, assetId: "v-b" });
    top = {
      ...top,
      transform: { blend: "multiply" },
      effects: [
        {
          id: "fx1", type: "brightness", amount: 1.5,
          mask: { kind: "rect", x: 0, y: 0, w: 0.5, h: 1, feather: 0 },
        },
      ],
    };
    p = addClip(p, top);
    const plan = buildRenderPlan(p);
    const frame = resolveRenderFrame(plan, 10_000);
    expect(frame.layers[1].blendMode).toBe("multiply");
    const ctx = makeRecordingCtx();
    const gcos: string[] = [];
    const proxied = new Proxy(ctx, {
      set: (target, prop, value) => {
        if (prop === "globalCompositeOperation") gcos.push(value as string);
        return Reflect.set(target, prop, value);
      },
    });
    const tracker = makeScratchTracker();
    const report = await paintCompositedFrame(
      proxied as unknown as CanvasRenderingContext2D, frame, plan, 640, 360,
      goldenResolver([]),
      { scratch: tracker.scratch },
    );
    expect(report.layers.map((l) => l.painted)).toEqual(["video", "video"]);
    // Layer blend reaches the canvas composite op, in order.
    expect(gcos).toEqual(["source-over", "multiply"]);
    // The masked brightness ran through the pixel pipeline.
    expect(tracker.calls.filter((c) => c === "putImageData")).toHaveLength(1);
    expect(plan.segments.find((s) => s.clipName === "top")?.transform?.blend).toBe("multiply");
  });
});

// ---------------------------------------------------------------------------
// WebCodecs backend with fakes + real mp4-muxer duration check
// ---------------------------------------------------------------------------

interface FakeChunk {
  type: "key" | "delta";
  timestamp: number;
  duration: number;
  byteLength: number;
  copyTo: (dest: Uint8Array) => void;
}

function makeFakeEncoders() {
  const videoEncodes: Array<{ keyFrame?: boolean }> = [];
  const audioEncodes: number[] = [];
  const videoChunks: FakeChunk[] = [];
  const audioChunks: FakeChunk[] = [];
  let videoConfig: unknown = null;
  let audioConfig: unknown = null;
  let finalized = false;
  const muxer = {
    videoChunks,
    audioChunks,
    addVideoChunk: (chunk: unknown) => videoChunks.push(chunk as FakeChunk),
    addAudioChunk: (chunk: unknown) => audioChunks.push(chunk as FakeChunk),
    finalize: () => {
      finalized = true;
    },
  };
  const VideoEncoder = class {
    static instances: unknown[] = [];
    constructor(public init: { output: (c: unknown, m: unknown) => void }) {
      VideoEncoder.instances.push(this);
    }
    configure(c: unknown): void {
      videoConfig = c;
    }
    encode(frame: { timestamp: number; duration: number }, opts?: { keyFrame?: boolean }): void {
      videoEncodes.push({ keyFrame: opts?.keyFrame });
      this.init.output(
        {
          type: opts?.keyFrame ? "key" : "delta",
          timestamp: frame.timestamp,
          duration: frame.duration,
          byteLength: 8,
          copyTo: (dest: Uint8Array) => dest.fill(1),
        },
        { decoderConfig: { codec: "avc1.640028" } },
      );
    }
    async flush(): Promise<void> {}
    close(): void {}
  };
  const AudioEncoder = class {
    constructor(public init: { output: (c: unknown, m: unknown) => void }) {}
    configure(c: unknown): void {
      audioConfig = c;
    }
    encode(data: { timestamp: number }): void {
      audioEncodes.push(data.timestamp);
      this.init.output(
        { type: "key", timestamp: data.timestamp, duration: 21333, byteLength: 8, copyTo: (d: Uint8Array) => d.fill(2) },
        { decoderConfig: { codec: "mp4a.40.2" } },
      );
    }
    async flush(): Promise<void> {}
    close(): void {}
  };
  const VideoFrame = class {
    constructor(public canvas: unknown, public init: { timestamp: number; duration: number }) {}
    get timestamp(): number {
      return this.init.timestamp;
    }
    get duration(): number {
      return this.init.duration;
    }
    close(): void {}
  };
  const AudioData = class {
    constructor(public init: Record<string, unknown>) {}
    get timestamp(): number {
      return this.init["timestamp"] as number;
    }
    close(): void {}
  };
  return {
    VideoEncoder: VideoEncoder as unknown as EncoderCtorLike,
    AudioEncoder: AudioEncoder as unknown as EncoderCtorLike,
    VideoFrame: VideoFrame as unknown as VideoFrameCtorLike,
    AudioData: AudioData as unknown as AudioDataCtorLike,
    Muxer: class {
      constructor(_opts: unknown) {
        return muxer;
      }
    } as unknown as MuxerCtorLike,
    Target: class {
      buffer = new ArrayBuffer(16);
    } as unknown as MuxerTargetCtorLike,
    canvas: {
      createCanvas: () => ({ canvas: { fake: true }, ctx: makeRecordingCtx() as unknown as CanvasRenderingContext2D }),
    },
    videoEncodes,
    audioEncodes,
    muxer,
    get videoConfig(): unknown {
      return videoConfig;
    },
    get audioConfig(): unknown {
      return audioConfig;
    },
    get finalized(): boolean {
      return finalized;
    },
  };
}

function stereoPcm(frames: number): OfflineRenderedBuffer {
  return {
    sampleRate: 48000,
    numberOfChannels: 2,
    length: frames,
    getChannelData: (ch: number) => new Float32Array(frames).fill(ch === 0 ? 0.25 : -0.25),
  };
}

describe("webcodecs backend", () => {
  it("encodes every frame with exact timestamps plus AAC audio, then finalizes", async () => {
    const plan = buildRenderPlan(golden());
    const spec = resolveMp4OutputSpec(plan, SETTINGS_30);
    const fakes = makeFakeEncoders();
    const phases: string[] = [];
    const { blob, stats } = await exportMp4ViaWebCodecs(
      {
        plan,
        spec,
        resolver: goldenResolver([]),
        pcm: stereoPcm(96_000),
        onProgress: (p) => phases.push(p.phase),
        scratch: makeScratchTracker().scratch,
      },
      { ...fakes, yieldFn: () => Promise.resolve() },
    );
    expect(blob.type).toBe("video/mp4");
    expect(stats).toMatchObject({ backend: "webcodecs", frames: 60, width: 1920, height: 1080, fps: 30, audioTrack: true });
    expect(stats.bytes).toBe(16);
    // 60 video chunks, microsecond timestamps, exact frame duration.
    expect(fakes.muxer.videoChunks).toHaveLength(60);
    expect(fakes.muxer.videoChunks[0]).toMatchObject({ type: "key", timestamp: 0 });
    expect(fakes.muxer.videoChunks[1]).toMatchObject({ type: "delta", timestamp: 33333 });
    expect(fakes.muxer.videoChunks[59].timestamp).toBe(Math.round(59 * (1_000_000 / 30)));
    // Keyframe every 60 frames (2s default) → only frame 0 here.
    expect(fakes.videoEncodes.filter((e) => e.keyFrame)).toHaveLength(1);
    // 96000 samples → 94 AAC chunks of 1024 with contiguous timestamps.
    expect(fakes.muxer.audioChunks.length).toBeGreaterThan(90);
    expect(fakes.audioEncodes[0]).toBe(0);
    expect(fakes.finalized).toBe(true);
    expect(phases[0]).toBe("video");
    expect(phases).toContain("audio");
    expect(phases[phases.length - 1]).toBe("done");
    const config = fakes.videoConfig as Record<string, unknown>;
    expect(config["codec"]).toBe("avc1.640028");
    expect(config["width"]).toBe(1920);
  });

  it("cancels mid-render and surfaces config failures", async () => {
    const plan = buildRenderPlan(golden());
    const spec = resolveMp4OutputSpec(plan, SETTINGS_30);
    const fakes = makeFakeEncoders();
    const controller = new AbortController();
    await expect(
      exportMp4ViaWebCodecs(
        {
          plan,
          spec,
          resolver: goldenResolver([]),
          pcm: null,
          signal: controller.signal,
          onProgress: () => controller.abort(),
          scratch: makeScratchTracker().scratch,
        },
        { ...fakes, yieldFn: () => Promise.resolve() },
      ),
    ).rejects.toSatisfy(isMp4ExportCancelled);

    const badEncoder = {
      ...fakes,
      VideoEncoder: class {
        static async isConfigSupported(): Promise<{ supported: boolean }> {
          return { supported: false };
        }
        constructor(public init: unknown) {}
        configure(): void {}
        encode(): void {}
        async flush(): Promise<void> {}
        close(): void {}
      } as unknown as EncoderCtorLike,
    };
    await expect(
      exportMp4ViaWebCodecs({ plan, spec, resolver: goldenResolver([]), pcm: null }, badEncoder),
    ).rejects.toMatchObject({ name: "Mp4ExportError", phase: "preparing" });
  });
});

describe("real mp4 container", () => {
  it("muxes synthetic A/V into a valid MP4 with the timeline duration", () => {
    const target = new ArrayBufferTarget();
    const muxer = new Muxer({
      target,
      video: { codec: "avc", width: 1920, height: 1080, frameRate: 30 },
      audio: { codec: "aac", sampleRate: 48000, numberOfChannels: 2 },
      fastStart: "in-memory",
    });
    const avcC = new Uint8Array([1, 100, 0, 40, 255, 225, 0, 4, 1, 2, 3, 4, 1, 0, 2, 5, 6]);
    const asc = new Uint8Array([0x12, 0x10]);
    for (let i = 0; i < 60; i++) {
      muxer.addVideoChunkRaw(new Uint8Array([1, 2, 3]), i === 0 ? "key" : "delta",
        Math.round((i * 1_000_000) / 30), Math.round(1_000_000 / 30),
        { decoderConfig: { codec: "avc1.640028", description: avcC } });
    }
    for (let i = 0; i < 94; i++) {
      muxer.addAudioChunkRaw(new Uint8Array(10).fill(7), "key",
        Math.round((i * 1024 * 1_000_000) / 48000), Math.round((1024 * 1_000_000) / 48000),
        { decoderConfig: { codec: "mp4a.40.2", sampleRate: 48000, description: asc, numberOfChannels: 2 } });
    }
    muxer.finalize();
    const buf = new Uint8Array(target.buffer);
    const dv = new DataView(target.buffer);
    const walk = (start: number, end: number): Array<{ t: string; o: number; s: number }> => {
      const out: Array<{ t: string; o: number; s: number }> = [];
      let o = start;
      while (o + 8 <= end) {
        const s = dv.getUint32(o);
        const t = String.fromCharCode(buf[o + 4], buf[o + 5], buf[o + 6], buf[o + 7]);
        if (s === 1 || s < 8) break;
        out.push({ t, o, s });
        o += s;
      }
      return out;
    };
    const top = walk(0, buf.length).map((b) => b.t);
    expect(top).toContain("ftyp");
    expect(top).toContain("moov");
    expect(top).toContain("mdat");
    const moov = walk(0, buf.length).find((b) => b.t === "moov");
    const kids = walk(moov!.o + 8, moov!.o + moov!.s);
    expect(kids.filter((k) => k.t === "trak")).toHaveLength(2);
    const mvhd = kids.find((k) => k.t === "mvhd");
    const version = buf[mvhd!.o + 8];
    const timescale = version === 0 ? dv.getUint32(mvhd!.o + 20) : dv.getUint32(mvhd!.o + 32);
    const duration = version === 0 ? dv.getUint32(mvhd!.o + 24) : Number(dv.getBigUint64(mvhd!.o + 36));
    // 60 frames @30fps = 2.0s container duration.
    expect(duration / timescale).toBeCloseTo(2, 2);
  });
});

// ---------------------------------------------------------------------------
// Recorder fallback, capabilities, queue, dispatcher
// ---------------------------------------------------------------------------

function makeRecorderFakes() {
  const requested: number[] = [];
  const canvas = {
    captureStream: (_fps: number) => ({
      getVideoTracks: () => [{ requestFrame: () => requested.push(1) }],
      getTracks: () => [{ stop: () => {} }],
    }),
  };
  const instances: Array<{ mime?: string; stopped: boolean }> = [];
  const MediaRecorder = class {
    ondataavailable: ((e: { data: Blob }) => void) | null = null;
    onerror: (() => void) | null = null;
    onstop: (() => void) | null = null;
    constructor(_stream: unknown, public opts?: { mimeType?: string }) {
      instances.push({ mime: opts?.mimeType, stopped: false });
    }
    start(): void {}
    stop(): void {
      instances[instances.length - 1]!.stopped = true;
      this.ondataavailable?.({ data: new Blob([new Uint8Array(32)]) });
      this.onstop?.();
    }
  };
  return {
    MediaRecorder: MediaRecorder as unknown as RecorderCtorLike,
    canvas: { createCanvas: () => ({ canvas, ctx: makeRecordingCtx() as unknown as CanvasRenderingContext2D }) },
    instances,
    requested,
  };
}

describe("recorder fallback + capabilities", () => {
  it("selects the first supported MP4 mime", () => {
    expect(selectRecorderMime((m) => m === "video/mp4", ["video/mp4", "other"])).toBe("video/mp4");
    expect(selectRecorderMime(() => false, ["video/mp4"])).toBeNull();
    expect(selectRecorderMime(undefined, ["video/mp4"])).toBeNull();
  });

  it("paints every frame into the recorder and reports stats", async () => {
    const plan = buildRenderPlan(golden());
    const spec = resolveMp4OutputSpec(plan, { ...SETTINGS_30, audio: false });
    const fakes = makeRecorderFakes();
    const { blob, stats } = await exportMp4ViaRecorder(
      {
        plan,
        spec,
        resolver: goldenResolver([]),
        pcm: null,
        mimeType: "video/mp4",
        scratch: makeScratchTracker().scratch,
      },
      { ...fakes, yieldFn: () => Promise.resolve() },
    );
    expect(blob.type).toBe("video/mp4");
    expect(blob.size).toBe(32);
    expect(fakes.requested).toHaveLength(60);
    expect(stats).toMatchObject({ backend: "mediarecorder", frames: 60, audioTrack: false });
    expect(fakes.instances[0]?.mime).toBe("video/mp4");
  });

  it("detects capabilities per host", () => {
    expect(detectMp4Capabilities({})).toMatchObject({ preferred: "none" });
    expect(detectMp4Capabilities({ VideoEncoder: class {}, AudioEncoder: class {} }).preferred).toBe("webcodecs");
    const mr = { isTypeSupported: (m: string) => m === "video/mp4" };
    const caps = detectMp4Capabilities({ MediaRecorder: mr });
    expect(caps.preferred).toBe("mediarecorder");
    expect(caps.mediaRecorderMp4Mime).toBe("video/mp4");
  });
});

describe("queue + dispatcher", () => {
  it("runs jobs sequentially in FIFO order", async () => {
    const queue = createExportQueue();
    const order: string[] = [];
    const gate = (name: string) => {
      let release!: () => void;
      const started = new Promise<void>((r) => {
        release = r;
      });
      queue.enqueue(name, async () => {
        order.push(`start-${name}`);
        await started;
        order.push(`end-${name}`);
        return { mime: "video/mp4", bytes: 1, backend: "test", frames: 1 };
      });
      return release;
    };
    const releaseA = gate("a");
    const releaseB = gate("b");
    await new Promise((r) => setTimeout(r, 10));
    expect(order).toEqual(["start-a"]);
    releaseA();
    await new Promise((r) => setTimeout(r, 10));
    expect(order).toEqual(["start-a", "end-a", "start-b"]);
    releaseB();
    await new Promise((r) => setTimeout(r, 10));
    const snap = queue.getSnapshot();
    expect(snap.jobs.map((j) => `${j.name}:${j.status}`)).toEqual(["a:completed", "b:completed"]);
  });

  it("gates invalid exports before queueing and reports failures", async () => {
    const queue = createExportQueue();
    const emptyPlan = buildRenderPlan(createProject({ name: "Empty" }));
    const rejected = enqueueMp4Export(queue, {
      name: "bad",
      plan: emptyPlan,
      settings: SETTINGS_30,
      assetIds: new Set(),
      deps: { resolver: { getSource: async () => null } },
    });
    expect(rejected.accepted).toBe(false);
    if (!rejected.accepted) {
      expect(rejected.issues.some((i) => i.code === "EMPTY_TIMELINE")).toBe(true);
    }
    expect(queue.getSnapshot().jobs).toHaveLength(0);

    const id = queue.enqueue("boom", async () => {
      throw new Error("encode blew up");
    });
    await new Promise((r) => setTimeout(r, 10));
    const job = queue.getSnapshot().jobs.find((j) => j.id === id);
    expect(job?.status).toBe("failed");
    expect(job?.error).toBe("encode blew up");
    expect(queue.remove(id)).toBe(true);
    expect(queue.getSnapshot().jobs).toHaveLength(0);
  });

  it("cancels running jobs and refuses invalid/no-backend runs", async () => {
    const queue = createExportQueue();
    let observedAbort = false;
    const id = queue.enqueue("long", async ({ signal }) => {
      await new Promise<void>((_, reject) => {
        signal.addEventListener("abort", () => {
          observedAbort = true;
          reject(new DOMException("aborted", "AbortError"));
        });
      });
      return { mime: "video/mp4", bytes: 0, backend: "test", frames: 0 };
    });
    await new Promise((r) => setTimeout(r, 10));
    expect(queue.cancel(id)).toBe(true);
    await new Promise((r) => setTimeout(r, 10));
    expect(observedAbort).toBe(true);
    expect(queue.getSnapshot().jobs.find((j) => j.id === id)?.status).toBe("cancelled");

    // Dispatcher: validation errors throw before backends are touched.
    const throwingResolver: PaintSourceResolver = {
      getSource: async () => {
        throw new Error("must not be called");
      },
    };
    await expect(
      runMp4Export(
        buildRenderPlan(createProject({ name: "Empty" })),
        SETTINGS_30,
        new Set(),
        { resolver: throwingResolver },
      ),
    ).rejects.toMatchObject({ name: "Mp4ExportError", code: "INVALID_EXPORT" });

    // Dispatcher: no backend available.
    const plan: RenderPlan = buildRenderPlan(golden());
    await expect(
      runMp4Export(plan, { ...SETTINGS_30, audio: false }, GOLDEN_ASSETS, {
        resolver: throwingResolver,
        capabilities: { webcodecsVideo: false, webcodecsAudio: false, mediaRecorderMp4Mime: null, preferred: "none" },
      }),
    ).rejects.toMatchObject({ name: "Mp4ExportError", code: "NO_BACKEND" });
  });
});
