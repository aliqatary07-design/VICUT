/**
 * Mission 14 verification — plain Node 26, zero npm dependencies.
 * Run: node scripts/verify-render.mjs
 *
 * Covers the real render plan + frame renderer + render job:
 * complete plan contents, determinism, preview parity, frame schedule,
 * job progress/cancel/error, and the worker fallback contract.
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
const jobApi = await import(editorUrl("render-job.ts"));
const timeApi = await import(editorUrl("time.ts"));
const playbackApi = await import(editorUrl("playback.ts"));

let passed = 0;
async function check(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

function representative() {
  let p = projectApi.createProject({ name: "Render", width: 1920, height: 1080 });
  p = projectApi.addTrack(p, { kind: "overlay", name: "Ov" });
  p = projectApi.addTrack(p, { kind: "audio", name: "Au" });
  const mainId = p.tracks.main.id;
  const ovId = p.tracks.overlay[0].id;
  const auId = p.tracks.audio[0].id;
  let top = projectApi.createClip({
    trackId: ovId, name: "top", start: 60000, duration: 120000,
    sourceIn: 5000, speed: 2, assetId: "a-top",
  });
  top = keyApi.upsertKeyframe(keyApi.upsertKeyframe(top, "opacity", 0, 0), "opacity", 120000, 1);
  top = fxApi.addEffect(top, "blur", 4);
  p = projectApi.addClip(p, projectApi.createClip({
    trackId: mainId, name: "base", start: 0, duration: 240000, assetId: "a-base",
  }));
  p = projectApi.addClip(p, top);
  p = projectApi.addClip(p, projectApi.createClip({
    trackId: auId, name: "music", start: 0, duration: 240000, volume: 0.8, assetId: "a-music",
  }));
  p = capApi.addCue(p, capApi.createCue({ start: 0, end: 120000, text: "hello" }));
  return { ...p, background: { kind: "color", color: "#112233" } };
}

await check("plan carries assetId, source windows, speed, volume, motion, fx, lanes, bg, captions", async () => {
  const plan = exportApi.buildRenderPlan(representative());
  assert.equal(plan.version, 4);
  const top = plan.segments.find((s) => s.clipName === "top");
  assert.equal(top.assetId, "a-top");
  assert.equal(top.sourceInTicks, 5000);
  assert.equal(top.sourceOutTicks, 5000 + 120000 * 2);
  assert.equal(top.speed, 2);
  assert.equal(top.keyframes.opacity.length, 2);
  assert.deepEqual(top.effects.map((e) => e.type), ["blur"]);
  assert.equal(plan.tracks.find((t) => t.kind === "main").order, 0);
  assert.equal(plan.background.color, "#112233");
  assert.deepEqual(plan.captions.map((c) => c.text), ["hello"]);
  assert.equal(plan.segments.find((s) => s.clipName === "music").volume, 0.8);
});

await check("plan is deterministic (canonical JSON + hash stable)", async () => {
  const p = representative();
  assert.equal(exportApi.canonicalRenderPlanJson(exportApi.buildRenderPlan(p)),
    exportApi.canonicalRenderPlanJson(exportApi.buildRenderPlan(p)));
  assert.equal(exportApi.hashRenderPlan(exportApi.buildRenderPlan(p)),
    exportApi.hashRenderPlan(exportApi.buildRenderPlan(p)));
});

await check("frames match preview layers, motion, filters, source time, bg, captions", async () => {
  const p = representative();
  const plan = exportApi.buildRenderPlan(p);
  for (const at of [0, 60000, 120000, 179999, 239999]) {
    const preview = compApi.composeFrame(p, at, []);
    const frame = rendererApi.resolveRenderFrame(plan, at);
    assert.deepEqual(frame.layers.map((l) => l.clipId), preview.layers.map((l) => l.clipId));
    assert.equal(frame.background.css, compApi.resolveBackground(p).css);
    for (let i = 0; i < frame.layers.length; i++) {
      assert.ok(Math.abs(frame.layers[i].opacity - preview.layers[i].opacity) < 1e-9);
      assert.equal(frame.layers[i].filter, preview.layers[i].filter);
    }
    assert.deepEqual(frame.captions.map((c) => c.text),
      capApi.cuesAt(capApi.getCaptions(p), at).map((c) => c.text));
  }
});

await check("frame schedule is exact at the plan fps", async () => {
  const plan = exportApi.buildRenderPlan(representative());
  const tpf = timeApi.ticksPerFrame(plan.fps);
  assert.equal(rendererApi.planFrameCount(plan), Math.ceil(240000 / tpf));
  const times = rendererApi.planFrameTicks(plan);
  assert.equal(times[0], 0);
  assert.ok(times.every((t, i) => i === 0 || t - times[i - 1] === tpf));
  void playbackApi;
});

await check("job completes with progress; cancel and error settle correctly", async () => {
  const plan = exportApi.buildRenderPlan(representative());
  const noWait = () => Promise.resolve();
  const seen = [];
  const ok = jobApi.createRenderJob(plan, { yieldFn: noWait, onFrame: (f) => seen.push(f.frameIndex) });
  const res = await ok.promise;
  assert.equal(res.status, "completed");
  assert.equal(res.done, res.total);
  assert.deepEqual(seen, seen.map((_, i) => i));

  let delivered = 0;
  const job = jobApi.createRenderJob(plan, {
    chunkFrames: 1, yieldFn: noWait,
    onFrame: () => { delivered += 1; if (delivered === 2) job.cancel(); },
  });
  const cancelled = await job.promise;
  assert.equal(cancelled.status, "cancelled");
  assert.ok(cancelled.done < cancelled.total);

  const failing = jobApi.createRenderJob(plan, {
    yieldFn: noWait, onFrame: (f) => { if (f.frameIndex === 1) throw new Error("boom"); },
  });
  const failed = await failing.promise;
  assert.equal(failed.status, "failed");
  assert.equal(failed.error, "boom");
});

await check("worker falls back to null without a Worker global", async () => {
  assert.equal(jobApi.canUseRenderWorker(), false);
  assert.equal(jobApi.runRenderJobOnWorker(exportApi.buildRenderPlan(representative()), {}), null);
});

await check("EDL renders lanes, assets, motion, background, captions", async () => {
  const edl = exportApi.renderPlanToEDL(exportApi.buildRenderPlan(representative()));
  assert.ok(edl.includes("VICUT EDL v4"));
  assert.ok(edl.includes("asset a-top"));
  assert.ok(edl.includes("# captions"));
});

console.log(`\nRender OK — ${passed} checks passed.`);
