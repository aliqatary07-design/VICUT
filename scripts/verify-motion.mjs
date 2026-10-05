/**
 * Mission 16 verification — plain Node 26, zero npm dependencies.
 * Run: node scripts/verify-motion.mjs
 *
 * Covers the professional motion system through the public editor surface:
 * static transforms, richer easings, trim/split key rebasing, freeze /
 * reverse / ramps / remap source mapping, shared audio pieces, compositor ↔
 * export parity on the full motion state, plan v3 contents, and the EDL.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const projectApi = await import(editorUrl("project.ts"));
const keyApi = await import(editorUrl("keyframes.ts"));
const timeApi = await import(editorUrl("timemap.ts"));
const motionApi = await import(editorUrl("motion.ts"));
const playbackApi = await import(editorUrl("playback.ts"));
const compApi = await import(editorUrl("compositor.ts"));
const exportApi = await import(editorUrl("export.ts"));
const rendererApi = await import(editorUrl("renderer.ts"));
const engineApi = await import(editorUrl("audioengine.ts"));

let passed = 0;
async function check(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

function clip(overrides = {}) {
  return {
    id: "c1", trackId: "t-main", name: "clip",
    start: 100_000, duration: 120_000, sourceIn: 5_000, speed: 1, volume: 1,
    ...overrides,
  };
}

await check("static transform resolves with zero keyframes", async () => {
  const c = clip({ transform: { x: 30, rotation: 45, scaleX: 1.5, opacity: 0.5 } });
  const m = motionApi.resolveClipMotion(c, 100_000);
  assert.equal(m.x, 30);
  assert.equal(m.rotation, 45);
  assert.equal(m.scaleX, 1.5);
  assert.equal(m.scaleY, 1);
  assert.equal(m.opacity, 0.5);
  assert.equal(m.anchorX, 0.5);
  const css = motionApi.layerTransformCss(m);
  assert.equal(css.transform, "translate(30px, 0px) rotate(45deg) scale(1.5, 1)");
  assert.equal(css.transformOrigin, "50% 50%");
});

await check("richer easings shape curves deterministically", async () => {
  assert.ok(Math.abs(keyApi.applyEasing(0.5, "easeInCubic") - 0.125) < 1e-9);
  assert.ok(Math.abs(keyApi.applyEasing(0.5, "easeOutCubic") - 0.875) < 1e-9);
  assert.ok(Math.abs(keyApi.applyEasing(0.25, "smooth") - 0.15625) < 1e-9);
  const ease = { x1: 0.25, y1: 0.1, x2: 0.25, y2: 1 };
  assert.ok(Math.abs(keyApi.cubicBezierEasing(0.5, ease) - 0.802) < 0.005);
  assert.ok(keyApi.EASINGS.includes("bezier"));
});

await check("leading trims shift keys with the cut, splits divide them", async () => {
  let p = projectApi.createProject({ name: "Trim", width: 640, height: 360 });
  const mainId = p.tracks.main.id;
  let c = projectApi.createClip({ trackId: mainId, name: "a", start: 0, duration: 120000 });
  c = keyApi.upsertKeyframe(keyApi.upsertKeyframe(c, "x", 0, 0), "x", 120000, 100);
  p = projectApi.addClip(p, c);
  const trimmed = projectApi.trimClipStart(p, mainId, c.id, 30000);
  assert.deepEqual(trimmed.tracks.main.clips[0].keyframes["x"].map((k) => k.time), [90000]);
  const { project: split } = projectApi.splitClip(p, mainId, c.id, 60000);
  const halves = split.tracks.main.clips.sort((a, b) => a.start - b.start);
  assert.deepEqual(halves[0].keyframes["x"].map((k) => k.time), [0]);
  assert.deepEqual(halves[1].keyframes["x"].map((k) => k.time), [60000]);
});

await check("freeze/reverse/ramps/remap map source time with precedence", async () => {
  const at = (c, t) => playbackApi.sourceTimeForPlayhead(c, t);
  assert.equal(at(clip({ timeMap: { freeze: true } }), 100_000), 5_000);
  assert.equal(at(clip({ timeMap: { reverse: true } }), 100_000), 125_000);
  const ramped = clip({ timeMap: { speedKeys: [{ id: "a", time: 0, speed: 1 }, { id: "b", time: 120000, speed: 3 }] } });
  assert.equal(at(ramped, 100_000), 5_000);
  assert.equal(at(ramped, 160_000), 95_000);
  const held = clip({ timeMap: { remapKeys: [{ id: "a", time: 0, source: 10000 }, { id: "b", time: 120000, source: 10000 }] } });
  assert.equal(at(held, 150_000), 15_000);
  const both = clip({ timeMap: { freeze: true, freezeOffset: 1000, reverse: true } });
  assert.equal(at(both, 150_000), 6_000);
});

await check("audio pieces cover forward/reversed/ramped/remap/freeze", async () => {
  const kinds = (c) => timeApi.planAudioPieces(c).map((p) => p.kind);
  assert.deepEqual(kinds({ sourceIn: 0, speed: 2, duration: 1000 }), ["forward"]);
  assert.deepEqual(kinds({ sourceIn: 0, speed: 1, duration: 1000, timeMap: { freeze: true } }), []);
  assert.deepEqual(kinds({ sourceIn: 0, speed: 1, duration: 1000, timeMap: { reverse: true } }), ["reversed"]);
  const ramp = timeApi.planAudioPieces({
    sourceIn: 0, speed: 1, duration: 1000,
    timeMap: { speedKeys: [{ id: "a", time: 0, speed: 1 }, { id: "b", time: 1000, speed: 3 }] },
  });
  assert.deepEqual(ramp.map((p) => p.kind), ["ramped"]);
  const reversed = timeApi.reversedSliceCopy([new Float32Array([0, 1, 2, 3, 4])], 1, 3);
  assert.deepEqual([...reversed[0]], [3, 2, 1]);
});

await check("compositor and export agree on the full motion state", async () => {
  let p = projectApi.createProject({ name: "Motion", width: 1280, height: 720 });
  const mainId = p.tracks.main.id;
  let base = projectApi.createClip({ trackId: mainId, name: "base", start: 0, duration: 240000, assetId: "a-base" });
  base = { ...base, transform: { x: 40, rotation: 15, cropLeft: 0.1, flipH: true } };
  p = projectApi.addClip(p, base);
  const plan = exportApi.buildRenderPlan(p);
  assert.equal(plan.version, 4);
  assert.equal(plan.segments[0].transform.x, 40);
  for (const at of [0, 120000, 239999]) {
    const preview = compApi.composeFrame(p, at, []);
    const frame = rendererApi.resolveRenderFrame(plan, at);
    assert.equal(frame.layers[0].rotation, preview.layers[0].rotation);
    assert.equal(frame.layers[0].x, preview.layers[0].x);
    assert.deepEqual(frame.layers[0].crop, preview.layers[0].crop);
    assert.deepEqual(frame.layers[0].flip, preview.layers[0].flip);
  }
  const edl = exportApi.renderPlanToEDL(plan);
  assert.ok(edl.includes("VICUT EDL v4"));
  assert.ok(edl.includes("static x=40"));
});

await check("audio mix carries time maps into the schedule", async () => {
  let p = projectApi.createProject({ name: "Mix", width: 640, height: 360 });
  p = projectApi.addTrack(p, { kind: "audio", name: "Au" });
  const auId = p.tracks.audio[0].id;
  const bed = projectApi.createClip({
    trackId: auId, name: "bed", start: 0, duration: 120000, assetId: "a-bed",
  });
  p = projectApi.addClip(p, { ...bed, timeMap: { reverse: true } });
  const mix = engineApi.resolveMix(p, 0);
  assert.equal(mix.clips[0].timeMap.reverse, true);
});

console.log(`\nMotion OK — ${passed} checks passed.`);
