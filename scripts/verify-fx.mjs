/**
 * Mission 17 verification — plain Node 26, zero npm dependencies.
 * Run: node scripts/verify-fx.mjs
 *
 * Covers the renderer-level effect system through pure modules (no canvas,
 * no encoders): registry defaults/validation, golden pixels per kernel,
 * deterministic ordering, masks, chroma, seeded grain, blend modes, and
 * plan/EDL carriage. Browser compositing is covered by vitest.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const projectApi = await import(editorUrl("project.ts"));
const fxApi = await import(editorUrl("effects.ts"));
const pipeApi = await import(editorUrl("fx-pipeline.ts"));
const motionApi = await import(editorUrl("motion.ts"));
const exportApi = await import(editorUrl("export.ts"));
const rendererApi = await import(editorUrl("renderer.ts"));

let passed = 0;
async function check(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

const fx = (type, amount, extra = {}) => ({ id: `fx-${type}`, type, amount, ...extra });
const run = (pixels, w, h, effects, seed = 1) =>
  [...pipeApi.runFxPipeline({ data: new Uint8ClampedArray(pixels), width: w, height: h }, effects, { seed })];

await check("registry defaults are pipeline identity (except chroma)", async () => {
  const px = [10, 130, 250, 255, 200, 30, 90, 128];
  for (const [type, amount] of Object.entries(fxApi.EFFECT_DEFAULTS)) {
    if (type === "chroma") continue;
    assert.deepEqual(run(px, 2, 1, [fx(type, amount)]), px, type);
  }
  assert.deepEqual(run(px, 2, 1, [fx("chroma", 0)]), px);
  assert.ok(fxApi.EFFECT_TYPES.includes("vignette") && fxApi.EFFECT_TYPES.includes("chroma"));
});

await check("point kernels hit golden anchors", async () => {
  assert.deepEqual(run([100, 150, 200, 255], 1, 1, [fx("brightness", 2)]), [200, 255, 255, 255]);
  assert.deepEqual(run([100, 150, 200, 255], 1, 1, [fx("contrast", 0)]), [128, 128, 128, 255]);
  assert.deepEqual(run([255, 0, 0, 255], 1, 1, [fx("saturate", 0)]), [54, 54, 54, 255]);
  assert.deepEqual(run([100, 100, 100, 255], 1, 1, [fx("temperature", 1)]), [130, 100, 70, 255]);
  assert.deepEqual(run([0, 0, 0, 255], 1, 1, [fx("tint", 1, { params: { color: "#ff0000" } })]), [255, 0, 0, 255]);
});

await check("vignette spares the center and darkens corners", async () => {
  const white = new Array(3 * 3 * 4).fill(255);
  const out = run(white, 3, 3, [fx("vignette", 1)]);
  assert.deepEqual(out.slice(16, 20), [255, 255, 255, 255]);
  assert.deepEqual(out.slice(0, 4), [118, 118, 118, 255]);
});

await check("stack order is honored and deterministic", async () => {
  const px = [100, 100, 100, 255];
  assert.deepEqual(run(px, 1, 1, [fx("brightness", 2), fx("contrast", 2)]), [255, 255, 255, 255]);
  assert.deepEqual(run(px, 1, 1, [fx("contrast", 2), fx("brightness", 2)]), [144, 144, 144, 255]);
  const big = Array.from({ length: 8 * 8 * 4 }, (_, i) => (i * 37) % 256);
  const stack = [fx("brightness", 1.2), fx("grain", 0.4)];
  assert.deepEqual(run(big, 8, 8, stack, 7), run(big, 8, 8, stack, 7));
  assert.notDeepEqual(run(big, 8, 8, stack, 7), run(big, 8, 8, stack, 8));
});

await check("chroma keys green, keeps red, feathers edges", async () => {
  const key = fx("chroma", 0.4, { params: { color: "#00ff00", smooth: 0.15 } });
  assert.equal(run([0, 255, 0, 255], 1, 1, [key])[3], 0);
  assert.deepEqual(run([255, 0, 0, 255], 1, 1, [key]), [255, 0, 0, 255]);
  const edge = run([90, 200, 90, 255], 1, 1, [key])[3];
  assert.ok(edge > 0 && edge < 255);
});

await check("masks scope effects with feather + invert", async () => {
  const px = new Array(4 * 4).fill(0).flatMap(() => [100, 100, 100, 255]);
  const out = run(px, 4, 1, [
    fx("brightness", 2, { mask: { kind: "rect", x: 0, y: 0, w: 0.5, h: 1, feather: 0 } }),
  ]);
  assert.deepEqual(out.slice(0, 4), [200, 200, 200, 255]);
  assert.deepEqual(out.slice(8, 12), [100, 100, 100, 255]);
  assert.equal(pipeApi.maskCoverage({ kind: "ellipse", x: 0.25, y: 0.25, w: 0.5, h: 0.5, feather: 0 }, 50, 50, 100, 100), 1);
  assert.equal(pipeApi.maskCoverage({ kind: "ellipse", x: 0.25, y: 0.25, w: 0.5, h: 0.5, feather: 0, invert: true }, 50, 50, 100, 100), 0);
});

await check("blend modes resolve and ride the plan into the EDL", async () => {
  assert.equal(motionApi.resolveLayerBlend({}), "normal");
  assert.equal(motionApi.resolveLayerBlend({ transform: { blend: "multiply" } }), "multiply");
  assert.equal(motionApi.resolveLayerBlend({ transform: { blend: "nope" } }), "normal");
  let p = projectApi.createProject({ name: "Blend", width: 640, height: 360 });
  p = projectApi.addTrack(p, { kind: "overlay", name: "Ov" });
  // Invalid blend rejected at the document boundary.
  assert.throws(
    () => projectApi.addClip(p, {
      ...projectApi.createClip({ trackId: p.tracks.main.id, name: "x", start: 0, duration: 100 }),
      transform: { blend: "nope" },
    }),
    /blend/,
  );
  const ok = projectApi.addClip(p, {
    ...projectApi.createClip({ trackId: p.tracks.main.id, name: "x", start: 0, duration: 100, assetId: "v" }),
    transform: { blend: "screen" },
  });
  const plan = exportApi.buildRenderPlan(ok);
  assert.equal(plan.segments[0].transform.blend, "screen");
  const frame = rendererApi.resolveRenderFrame(plan, 10);
  assert.equal(frame.layers[0].blendMode, "screen");
  assert.ok(exportApi.renderPlanToEDL(plan).includes("blend screen"));
});

console.log(`\nEffects OK — ${passed} checks passed.`);
