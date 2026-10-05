/**
 * Phase 3 verification — plain Node 26, zero npm dependencies.
 * Run: node scripts/verify-phase3.mjs
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const types = await import(editorUrl("types.ts"));
const projectApi = await import(editorUrl("project.ts"));
const keyApi = await import(editorUrl("keyframes.ts"));
const fxApi = await import(editorUrl("effects.ts"));
const capApi = await import(editorUrl("captions.ts"));
const scriptApi = await import(editorUrl("scripting.ts"));
const animaticApi = await import(editorUrl("export-webm.ts"));
const exportApi = await import(editorUrl("export.ts"));
const storeApi = await import(editorUrl("store.ts"));

let passed = 0;
function check(name, fn) {
  fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

const clip = (name = "a") =>
  projectApi.createClip({ trackId: "t", name, start: 0, duration: 120000 });

// --- keyframes ---
check("keyframe eval + easings", () => {
  assert.equal(keyApi.evaluateKeyframes([], 5), undefined);
  let c = keyApi.upsertKeyframe(keyApi.upsertKeyframe(clip(), "opacity", 0, 0), "opacity", 120000, 1);
  assert.ok(Math.abs(keyApi.evaluateClipProp(c, "opacity", 60000) - 0.5) < 1e-9);
  assert.ok(Math.abs(keyApi.applyEasing(0.5, "easeIn") - 0.25) < 1e-9);
  assert.equal(keyApi.applyEasing(0.5, "step"), 0);
});

check("keyframe upsert/move/remove + validation", () => {
  let c = keyApi.upsertKeyframe(clip(), "scale", 10, 1);
  c = keyApi.upsertKeyframe(c, "scale", 10, 2);
  assert.equal(c.keyframes.scale.length, 1);
  const id = c.keyframes.scale[0].id;
  c = keyApi.moveKeyframeTime(c, "scale", id, 50);
  assert.equal(c.keyframes.scale[0].time, 50);
  c = keyApi.removeKeyframe(c, "scale", id);
  assert.equal((c.keyframes.scale ?? []).length, 0);
  assert.throws(() => keyApi.upsertKeyframe(clip(), "opacity", 0, 9), types.EditorValidationError);
});

// --- effects ---
check("effect stack + css filter", () => {
  assert.equal(fxApi.toCssFilter(undefined), "none");
  let c = fxApi.addEffect(clip(), "blur");
  assert.equal(fxApi.toCssFilter(c.effects), "none");
  c = fxApi.updateEffectAmount(c, c.effects[0].id, 4);
  assert.equal(fxApi.toCssFilter(c.effects), "blur(4px)");
  assert.throws(() => fxApi.addEffect(clip(), "blur", 999), types.EditorValidationError);
});

// --- captions ---
check("SRT/VTT round-trip", () => {
  const srt = "1\n00:00:01,000 --> 00:00:02,500\nHello\n\n2\n00:00:03,000 --> 00:00:04,000\nWorld\n";
  const cues = capApi.parseSRT(srt);
  assert.equal(cues.length, 2);
  assert.equal(cues[0].start, 120000);
  assert.ok(capApi.serializeSRT(cues).includes("00:00:01,000 --> 00:00:02,500"));
  assert.equal(capApi.cuesAt(cues, 150000).length, 1);
  const vtt = capApi.parseVTT("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHi\n");
  assert.equal(vtt[0].text, "Hi");
  assert.throws(() => capApi.createCue({ start: 5, end: 5, text: "x" }), types.EditorValidationError);
});

// --- scripting ---
check("script runs journaled + undo", () => {
  const store = storeApi.createEditorStore(null);
  store.newProject("Scripted");
  const logs = [];
  const api = scriptApi.createScriptApi(store, (l) => logs.push(l));
  const r = scriptApi.runUserScript(`api.log("hi");\nconst id = api.addTextClip("A", 0, 2);\nreturn api.clipCount();`, api);
  assert.equal(r.error, undefined);
  assert.equal(r.returnValue, 1);
  assert.ok(logs.join(" ").includes("hi"));
  assert.equal(store.undo(), true);
});

check("script screening", () => {
  const store = storeApi.createEditorStore(null);
  store.newProject("S");
  const api = scriptApi.createScriptApi(store, () => {});
  assert.match(scriptApi.runUserScript("while(true) {}", api).error, /blocked/);
  assert.equal(scriptApi.runUserScript("throw new Error('boom')", api).error, "boom");
});

// --- background ---
check("canvas background validation", () => {
  const store = storeApi.createEditorStore(null);
  store.newProject("BG");
  store.setBackground({ kind: "color", color: "#1a1a2e" });
  assert.equal(store.getState().project.background.color, "#1a1a2e");
  assert.throws(() => store.setBackground({ kind: "color", color: "red" }), /rrggbb/);
  store.clearBackground();
  assert.equal(store.getState().project.background, undefined);
});

// --- animatic + EDL phase 3 ---
check("animatic frame motion/filter/caption", () => {
  let p = projectApi.createProject({ name: "A3" });
  p = projectApi.addClip(p, projectApi.createClip({ trackId: p.tracks.main.id, name: "I", start: 0, duration: 120000 }));
  const withFx = fxApi.addEffect(p.tracks.main.clips[0], "blur");
  const withKey = keyApi.upsertKeyframe(withFx, "opacity", 0, 0);
  p = projectApi.updateClip(p, p.tracks.main.id, withKey.id, { effects: withKey.effects, keyframes: withKey.keyframes });
  const f = animaticApi.resolveAnimaticFrame(p, 60000);
  assert.equal(f.filter, "none"); // blur default 0 → inactive
  assert.ok(f.opacity >= 0 && f.opacity <= 1);
  p = capApi.addCue(p, capApi.createCue({ start: 0, end: 120000, text: "Hey" }));
  assert.equal(animaticApi.resolveAnimaticFrame(p, 1000).caption, "Hey");
  const edl = exportApi.renderPlanToEDL(exportApi.buildRenderPlan(p));
  assert.ok(edl.includes("# captions"));
});

console.log(`\nPhase 3 OK — ${passed} checks passed.`);
