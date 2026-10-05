/**
 * Mission 15 verification — plain Node 26, zero npm dependencies.
 * Run: node scripts/verify-export-mp4.mjs
 *
 * Covers the pure MP4 export layer (no encoders, no muxer, no browser):
 * settings/spec, frame schedule, validation gate, backend selection,
 * offline audio schedule + PCM chunking, painter ordering, and the queue.
 * Encoder/muxer integration is covered by vitest (`export-mp4.test.ts`).
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const projectApi = await import(editorUrl("project.ts"));
const keyApi = await import(editorUrl("keyframes.ts"));
const fxApi = await import(editorUrl("effects.ts"));
const capApi = await import(editorUrl("captions.ts"));
const compApi = await import(editorUrl("compositor.ts"));
const exportApi = await import(editorUrl("export.ts"));
const rendererApi = await import(editorUrl("renderer.ts"));
const mp4Api = await import(editorUrl("export-mp4.ts"));
const audioApi = await import(editorUrl("export-audio.ts"));
const painterApi = await import(editorUrl("export-painter.ts"));
const queueApi = await import(editorUrl("export-queue.ts"));
const engineApi = await import(editorUrl("audioengine.ts"));

let passed = 0;
async function check(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

const ASSETS = new Set(["v-a", "v-b", "i-logo", "a-bed"]);

function golden() {
  let p = projectApi.createProject({ name: "Golden", width: 1920, height: 1080 });
  p = projectApi.addTrack(p, { kind: "overlay", name: "Ov1" });
  p = projectApi.addTrack(p, { kind: "overlay", name: "Ov2" });
  p = projectApi.addTrack(p, { kind: "audio", name: "Au" });
  const mainId = p.tracks.main.id;
  const [ov1, ov2] = p.tracks.overlay;
  const au = p.tracks.audio[0];
  let camB = projectApi.createClip({
    trackId: ov1.id, name: "cam-b", start: 60000, duration: 120000,
    sourceIn: 12000, assetId: "v-b",
  });
  camB = keyApi.upsertKeyframe(keyApi.upsertKeyframe(camB, "opacity", 0, 0), "opacity", 120000, 1);
  camB = keyApi.upsertKeyframe(camB, "x", 0, 120);
  camB = fxApi.addEffect(fxApi.addEffect(camB, "blur", 3), "brightness", 1.2);
  let logo = projectApi.createClip({
    trackId: ov2.id, name: "logo", start: 120000, duration: 120000, assetId: "i-logo",
  });
  logo = keyApi.upsertKeyframe(logo, "scale", 0, 0.5);
  p = projectApi.addClip(p, projectApi.createClip({
    trackId: mainId, name: "cam-a", start: 0, duration: 240000, assetId: "v-a",
  }));
  p = projectApi.addClip(p, camB);
  p = projectApi.addClip(p, logo);
  p = projectApi.addClip(p, projectApi.createClip({
    trackId: au.id, name: "bed", start: 0, duration: 240000,
    volume: 0.8, assetId: "a-bed", fadeInTicks: 24000, fadeOutTicks: 24000,
  }));
  p = capApi.addCue(p, capApi.createCue({ start: 0, end: 120000, text: "hello" }));
  p = capApi.addCue(p, capApi.createCue({ start: 120000, end: 240000, text: "world" }));
  return { ...p, background: { kind: "color", color: "#0a0a0a" } };
}

const SETTINGS = { ...mp4Api.DEFAULT_MP4_SETTINGS };

await check("spec: source dims, frame count, duration; 720p scales evenly", async () => {
  const plan = exportApi.buildRenderPlan(golden());
  const spec = mp4Api.resolveMp4OutputSpec(plan, SETTINGS);
  assert.deepEqual([spec.width, spec.height, spec.fps, spec.totalFrames], [1920, 1080, 30, 60]);
  assert.ok(Math.abs(spec.durationSec - 2) < 1e-9);
  const hd = mp4Api.resolveMp4OutputSpec(plan, { ...SETTINGS, resolution: "720p" });
  assert.deepEqual([hd.width, hd.height], [1280, 720]);
  const spec60 = mp4Api.resolveMp4OutputSpec(plan, { ...SETTINGS, fps: 60 });
  assert.equal(spec60.totalFrames, 120);
  const ticks = mp4Api.exportFrameTicks(plan.durationTicks, 60);
  assert.equal(ticks.length, 120);
  assert.equal(ticks[0], 0);
  assert.ok(ticks[ticks.length - 1] < plan.durationTicks);
});

await check("validation gates empty/missing/bad-settings, passes golden", async () => {
  const plan = exportApi.buildRenderPlan(golden());
  assert.deepEqual(mp4Api.mp4ValidationErrors(mp4Api.validateMp4Export(plan, SETTINGS, ASSETS)), []);
  const empty = mp4Api.validateMp4Export(exportApi.buildRenderPlan(projectApi.createProject({ name: "E" })), SETTINGS, new Set());
  assert.ok(empty.some((i) => i.level === "error" && i.code === "EMPTY_TIMELINE"));
  const missing = mp4Api.validateMp4Export(plan, SETTINGS, new Set(["v-a"]));
  assert.equal(missing.filter((i) => i.code === "MISSING_MEDIA").length, 3);
  assert.ok(mp4Api.validateMp4Export(plan, { ...SETTINGS, fps: 99 }, ASSETS).some((i) => i.level === "error"));
});

await check("backend selection prefers webcodecs, falls back, or reports none", async () => {
  assert.equal(mp4Api.detectMp4Capabilities({}).preferred, "none");
  assert.equal(mp4Api.chooseMp4Backend(mp4Api.detectMp4Capabilities({ VideoEncoder: class {}, AudioEncoder: class {} })), "webcodecs");
  const mr = mp4Api.detectMp4Capabilities({ MediaRecorder: { isTypeSupported: (m) => m === "video/mp4" } });
  assert.equal(mr.preferred, "mediarecorder");
  assert.equal(mr.mediaRecorderMp4Mime, "video/mp4");
});

await check("offline audio schedule matches the live engine mix", async () => {
  const project = golden();
  const plan = exportApi.buildRenderPlan(project);
  const schedule = audioApi.planOfflineAudioMix(plan);
  const mix = engineApi.resolveMix(project, 0);
  assert.deepEqual(schedule.entries.map((e) => e.clipId), mix.clips.map((c) => c.clipId));
  assert.deepEqual(schedule.trackGains, mix.trackGains);
  const entry = schedule.entries[0];
  assert.deepEqual(
    [entry.startTicks, entry.durationTicks, entry.sourceInTicks, entry.volume, entry.fadeInTicks, entry.fadeOutTicks],
    [0, 240000, 0, 0.8, 24000, 24000],
  );
  const chunks = audioApi.pcmToAudioChunks([new Float32Array(2500).fill(0.5)], 48000);
  assert.equal(chunks.length, 3);
  assert.equal(chunks[1].timestampUs, Math.round((1024 / 48000) * 1e6));
  assert.equal(chunks[2].planes[0][1023], 0);
});

await check("export frames match preview at 24/30/60fps", async () => {
  const project = golden();
  const plan = exportApi.buildRenderPlan(project);
  for (const fps of [24, 30, 60]) {
    for (const at of mp4Api.exportFrameTicks(plan.durationTicks, fps)) {
      const preview = compApi.composeFrame(project, at, []);
      const frame = rendererApi.resolveRenderFrame(plan, at);
      assert.deepEqual(frame.layers.map((l) => l.clipId), preview.layers.map((l) => l.clipId));
      for (let i = 0; i < frame.layers.length; i++) {
        assert.ok(Math.abs(frame.layers[i].opacity - preview.layers[i].opacity) < 1e-9);
        assert.equal(frame.layers[i].filter, preview.layers[i].filter);
      }
    }
  }
});

function recordingCtx() {
  const calls = [];
  const rec = (m, args = []) => calls.push({ m, args });
  return {
    calls,
    fillStyle: "",
    globalAlpha: 1,
    globalCompositeOperation: "source-over",
    filter: "none",
    font: "",
    textAlign: "",
    textBaseline: "",
    fillRect: (...args) => rec("fillRect", args),
    save: () => rec("save"),
    restore: () => rec("restore"),
    translate: (...args) => rec("translate", args),
    scale: (...args) => rec("scale", args),
    rotate: (...args) => rec("rotate", args),
    rect: (...args) => rec("rect", args),
    clip: (...args) => rec("clip", args),
    drawImage: (...args) => rec("drawImage", args),
    fillText: (...args) => rec("fillText", args),
    measureText: (...args) => {
      rec("measureText", args);
      return { width: 100 };
    },
    createLinearGradient: (...args) => {
      rec("createLinearGradient", args);
      return { addColorStop: () => {} };
    },
    beginPath: () => rec("beginPath"),
    fill: () => rec("fill"),
  };
}

/** Capped software scratch (kernels are covered at real sizes by verify-fx). */
function softwareScratch(w, h) {
  const cw = Math.max(1, Math.min(16, Math.round(w)));
  const ch = Math.max(1, Math.min(16, Math.round(h)));
  const data = new Uint8ClampedArray(cw * ch * 4).fill(128);
  return {
    canvas: { width: cw, height: ch },
    ctx: {
      drawImage: () => {},
      getImageData: () => ({ data: data.slice(), width: cw, height: ch }),
      putImageData: () => {},
    },
  };
}

await check("painter composites bottom-to-top with cards and captions", async () => {
  const plan = exportApi.buildRenderPlan(golden());
  const frame = rendererApi.resolveRenderFrame(plan, 130000);
  assert.deepEqual(frame.layers.map((l) => l.label), ["cam-a", "cam-b", "logo"]);
  const ctx = recordingCtx();
  const seen = [];
  const report = await painterApi.paintCompositedFrame(ctx, frame, plan, 1280, 720, {
    getSource: async (assetId, sourceTicks) => {
      seen.push(`${assetId}@${sourceTicks}`);
      if (assetId === "v-a") return { kind: "video", element: {}, width: 1920, height: 1080 };
      if (assetId === "v-b") return { kind: "video", element: {}, width: 1280, height: 720 };
      if (assetId === "i-logo") return { kind: "image", element: {}, width: 400, height: 200 };
      return null;
    },
  }, { scratch: softwareScratch });
  assert.deepEqual(report.layers.map((l) => l.painted), ["video", "video", "image"]);
  assert.equal(report.captions, 1);
  const kinds = ctx.calls.map((c) => c.m);
  assert.equal(kinds[0], "fillRect");
  assert.equal(ctx.calls.filter((c) => c.m === "drawImage").length, 3);
  assert.ok(seen.includes("v-b@82000"));
  const missing = await painterApi.paintCompositedFrame(recordingCtx(), frame, plan, 1280, 720, {
    getSource: async () => null,
  });
  assert.deepEqual(missing.layers.map((l) => l.painted), ["card-missing", "card-missing", "card-missing"]);
});

await check("queue runs FIFO, cancels, and reports failures", async () => {
  const queue = queueApi.createExportQueue();
  const order = [];
  const releases = [];
  for (const name of ["a", "b"]) {
    queue.enqueue(name, async () => {
      order.push(`start-${name}`);
      await new Promise((resolve) => releases.push(resolve));
      order.push(`end-${name}`);
      return { mime: "video/mp4", bytes: 1, backend: "test", frames: 1 };
    });
  }
  await new Promise((r) => setTimeout(r, 10));
  assert.deepEqual(order, ["start-a"]);
  releases[0]();
  await new Promise((r) => setTimeout(r, 10));
  assert.deepEqual(order, ["start-a", "end-a", "start-b"]);
  releases[1]();
  await new Promise((r) => setTimeout(r, 10));
  assert.deepEqual(queue.getSnapshot().jobs.map((j) => `${j.name}:${j.status}`), ["a:completed", "b:completed"]);

  const failing = queue.enqueue("boom", async () => {
    throw new Error("encode blew up");
  });
  void failing;
  await new Promise((r) => setTimeout(r, 20));
  const failed = queue.getSnapshot().jobs.find((j) => j.name === "boom");
  assert.equal(failed.status, "failed");
  assert.equal(failed.error, "encode blew up");
});

console.log(`\nExport MP4 OK — ${passed} checks passed.`);
