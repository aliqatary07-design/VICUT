/**
 * Compositor verification — runs with plain Node 26, zero npm deps.
 *
 * Usage (from repo root):
 *   node scripts/verify-compositor.mjs
 *
 * Covers Mission 11: canvas aspects, deterministic layer order shared by
 * preview and export, motion/filter per layer, statuses, backgrounds, and
 * contain-fit math.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const projectApi = await import(editorUrl("project.ts"));
const mediaApi = await import(editorUrl("media.ts"));
const keyframesApi = await import(editorUrl("keyframes.ts"));
const compApi = await import(editorUrl("compositor.ts"));
const animaticApi = await import(editorUrl("export-webm.ts"));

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

function twoLayer(width = 1920, height = 1080) {
  let p = projectApi.createProject({ name: "Comp", width, height });
  p = projectApi.addTrack(p, { kind: "overlay", name: "Ov" });
  const mainId = p.tracks.main.id;
  const ovId = p.tracks.overlay[0].id;
  p = projectApi.addClip(p, projectApi.createClip({ trackId: mainId, name: "base", start: 0, duration: 120000, assetId: "a-base" }));
  p = projectApi.addClip(p, projectApi.createClip({ trackId: ovId, name: "top", start: 0, duration: 120000, assetId: "a-top" }));
  return p;
}

const ASSETS = [asset("a-base", "video", "base.mp4"), asset("a-top", "image", "top.png")];

await check("canvas follows project aspect (16:9, 9:16, 1:1)", async () => {
  assert.deepEqual(compApi.resolveCanvas(projectApi.createProject({ name: "w" })), { width: 1920, height: 1080 });
  const portrait = twoLayer(1080, 1920);
  const frame = compApi.composeFrame(portrait, 0, []);
  assert.deepEqual([frame.width, frame.height], [1080, 1920]);
  const square = compApi.composeFrame(twoLayer(1080, 1080), 0, []);
  assert.deepEqual([square.width, square.height], [1080, 1080]);
});

await check("two overlapping videos stack main-below-overlay", async () => {
  const frame = compApi.composeFrame(twoLayer(), 1000, ASSETS);
  assert.equal(frame.layers.length, 2);
  assert.deepEqual(frame.layers.map((l) => l.order), [0, 1]);
  assert.equal(compApi.topmostLayer(frame)?.label, "top");
  assert.equal(compApi.topmostActiveClip(twoLayer(), 1000)?.clip.name, "top");
});

await check("preview and export agree on the top clip", async () => {
  const p = twoLayer();
  const top = compApi.topmostActiveClip(p, 1000);
  const edl = animaticApi.resolveAnimaticFrame(p, 1000);
  assert.equal(top.clip.name, "top");
  assert.equal(edl.label, "top");
  assert.equal(edl.empty, false);
});

await check("opacity stacking evaluates per layer", async () => {
  let p = twoLayer();
  const ov = p.tracks.overlay[0];
  const keyed = keyframesApi.upsertKeyframe(
    keyframesApi.upsertKeyframe(ov.clips[0], "opacity", 0, 0),
    "opacity",
    120000,
    1,
  );
  p = { ...p, tracks: { ...p.tracks, overlay: [{ ...ov, clips: [keyed] }] } };
  const frame = compApi.composeFrame(p, 60000, ASSETS);
  assert.equal(frame.layers[0].opacity, 1);
  assert.ok(Math.abs(frame.layers[1].opacity - 0.5) < 1e-9);
});

await check("backgrounds resolve (color, gradient, default)", async () => {
  const p = projectApi.createProject({ name: "Bg" });
  assert.equal(compApi.resolveBackground(p).css, "#111");
  assert.equal(
    compApi.resolveBackground({ ...p, background: { kind: "color", color: "#112233" } }).css,
    "#112233",
  );
  assert.ok(
    compApi.resolveBackground({ ...p, background: { kind: "gradient", from: "#000000", to: "#ffffff", angle: 45 } }).css.includes("linear-gradient"),
  );
});

await check("missing and unattached layers report explicitly", async () => {
  const p = twoLayer();
  const frame = compApi.composeFrame(p, 1000, [ASSETS[0]]);
  assert.deepEqual(frame.layers.map((l) => l.status), ["ready", "missing"]);
  const bare = projectApi.createProject({ name: "Bare" });
  const mainId = bare.tracks.main.id;
  const withClip = projectApi.addClip(bare, projectApi.createClip({ trackId: mainId, name: "hand", start: 0, duration: 1000 }));
  const frame2 = compApi.composeFrame(withClip, 0, []);
  assert.equal(frame2.layers[0].status, "unattached");
  assert.equal(compApi.composeFrame(withClip, 5000, []).layers.length, 0);
});

await check("contain-fit centers letterbox and pillarbox", async () => {
  const pillar = compApi.fitContain(1920, 1080, 1080, 1920);
  assert.ok(Math.abs(pillar.w - 1080) < 1e-9 && Math.abs(pillar.h - 607.5) < 1e-9);
  assert.ok(Math.abs(pillar.x) < 1e-9 && Math.abs(pillar.y - 656.25) < 1e-9);
  assert.deepEqual(compApi.fitContain(0, 0, 1920, 1080), { x: 0, y: 0, w: 1920, h: 1080 });
});

console.log(`\nCompositor OK — ${passed} checks passed.`);
