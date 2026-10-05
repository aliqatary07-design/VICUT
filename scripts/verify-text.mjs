/**
 * Mission 21 verification — plain Node, zero npm dependencies.
 * Run: node scripts/verify-text.mjs
 * Covers: styled lower thirds, captions, font fallback, SRT/VTT round-trip,
 * preview/export parity, backward compat.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const types = await import(editorUrl("types.ts"));
const projectApi = await import(editorUrl("project.ts"));
const keyApi = await import(editorUrl("keyframes.ts"));
const capApi = await import(editorUrl("captions.ts"));
const textApi = await import(editorUrl("text.ts"));
const compApi = await import(editorUrl("compositor.ts"));
const exportApi = await import(editorUrl("export.ts"));
const rendererApi = await import(editorUrl("renderer.ts"));
const storeApi = await import(editorUrl("store.ts"));

let passed = 0;
function check(name, fn) {
  fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

// --- styled lower thirds ---
check("text layer: lower-third preset + validation", () => {
  const style = textApi.lowerThirdPreset("Jane Doe");
  assert.equal(style.align, "left");
  assert.equal(style.position.x, 0.08);
  textApi.assertValidTextStyle(style);
  assert.throws(
    () => textApi.assertValidTextStyle({ ...textApi.DEFAULT_TEXT_STYLE, text: "   " }),
    types.EditorValidationError,
  );
  let p = projectApi.createProject({ name: "T" });
  const clip = projectApi.createTextClip({
    trackId: p.tracks.main.id,
    name: "LT",
    start: 0,
    duration: 240000,
    text: style,
  });
  assert.equal(projectApi.isTextClip(clip), true);
  p = projectApi.addClip(p, clip);
  assert.deepEqual(projectApi.validateProject(p), []);
});

// --- text animation via motion ---
check("text animation uses motion keyframes", () => {
  let p = projectApi.createProject({ name: "Anim" });
  let clip = projectApi.createTextClip({
    trackId: p.tracks.main.id,
    start: 0,
    duration: 120000,
    text: { ...textApi.DEFAULT_TEXT_STYLE, text: "Title" },
  });
  clip = keyApi.upsertKeyframe(keyApi.upsertKeyframe(clip, "opacity", 0, 0), "opacity", 120000, 1);
  assert.ok(Math.abs(keyApi.evaluateClipProp(clip, "opacity", 60000) - 0.5) < 1e-9);
  assert.equal(clip.text.text, "Title");
});

// --- font fallback ---
check("font fallback stack", () => {
  const stack = textApi.fontFamilyCss("NoSuchFontXYZ");
  assert.ok(stack.includes("NoSuchFontXYZ"));
  assert.ok(stack.includes("system-ui"));
  assert.equal(textApi.isKnownFontFamily("Inter"), true);
  assert.equal(textApi.isKnownFontFamily("NoSuchFontXYZ"), false);
});

// --- captions + timing + style ---
check("caption timing editable + style defaults", () => {
  let p = projectApi.createProject({ name: "Cap" });
  p = capApi.addCue(p, capApi.createCue({ start: 0, end: 120000, text: "hi" }));
  const id = capApi.getCaptions(p)[0].id;
  p = capApi.updateCue(p, id, { start: 60000, end: 180000 });
  assert.equal(capApi.getCaptions(p)[0].start, 60000);
  assert.deepEqual(textApi.resolveCaptionStyle(undefined), textApi.DEFAULT_CAPTION_STYLE);
  p = projectApi.setCaptionStyle(p, { ...textApi.DEFAULT_CAPTION_STYLE, placement: "top" });
  assert.equal(p.captionStyle.placement, "top");
  assert.deepEqual(projectApi.validateProject(p), []);
});

// --- SRT round trip ---
check("SRT round-trip", () => {
  const srt = "1\n00:00:01,000 --> 00:00:02,500\nHello\n\n2\n00:00:03,000 --> 00:00:04,000\nWorld\n";
  const cues = capApi.parseSRT(srt);
  assert.equal(cues.length, 2);
  assert.equal(cues[0].start, 120000);
  const again = capApi.parseSRT(capApi.serializeSRT(cues));
  assert.deepEqual(
    again.map((c) => [c.start, c.end, c.text]),
    cues.map((c) => [c.start, c.end, c.text]),
  );
  // Robust: BOM + tags + dot separator.
  const robust = capApi.parseSRT("﻿00:00:01.000 --> 00:00:02.000\n<i>Hi</i>\n");
  assert.equal(robust[0].text, "Hi");
});

// --- VTT round trip ---
check("VTT round-trip (NOTE/STYLE/settings/tags)", () => {
  const vtt =
    "WEBVTT\n\nNOTE hi\n\nSTYLE\n::cue{}\n\n00:00:01.000 --> 00:00:02.000 align:center\n<b>Hey</b>\n";
  const cues = capApi.parseVTT(vtt);
  assert.equal(cues.length, 1);
  assert.equal(cues[0].text, "Hey");
  const back = capApi.serializeVTT(cues);
  assert.ok(back.startsWith("WEBVTT"));
  const again = capApi.parseVTT(back);
  assert.deepEqual(
    again.map((c) => [c.start, c.end, c.text]),
    cues.map((c) => [c.start, c.end, c.text]),
  );
});

// --- preview/export parity ---
check("preview/export parity (text + captions + style)", () => {
  let p = projectApi.createProject({ name: "Parity" });
  p = projectApi.addClip(
    p,
    projectApi.createTextClip({
      trackId: p.tracks.main.id,
      start: 0,
      duration: 240000,
      text: textApi.lowerThirdPreset("Jane"),
    }),
  );
  p = capApi.addCue(p, capApi.createCue({ start: 0, end: 240000, text: "burn" }));
  const plan = exportApi.buildRenderPlan(p);
  assert.ok(plan.segments[0].text);
  const at = 60000;
  const frame = compApi.composeFrame(p, at, []);
  const rendered = rendererApi.resolveRenderFrame(plan, at);
  assert.deepEqual(
    frame.captions.map((c) => c.text),
    rendered.captions.map((c) => c.text),
  );
  assert.deepEqual(frame.captionStyle, rendered.captionStyle);
  assert.equal(rendered.layers[0].text.text, frame.layers[0].clip.text.text);
  assert.ok(Math.abs(rendered.layers[0].opacity - frame.layers[0].opacity) < 1e-9);
});

// --- backward compat ---
check("backward compat with pre-21 caption projects", () => {
  let old = projectApi.createProject({ name: "Legacy" });
  old = capApi.addCue(old, capApi.createCue({ start: 0, end: 60000, text: "legacy" }));
  const legacy = JSON.parse(JSON.stringify(old));
  delete legacy.captionStyle;
  assert.deepEqual(projectApi.validateProject(legacy), []);
  const back = projectApi.importProjectJSON(projectApi.exportProjectJSON(legacy));
  assert.equal(capApi.getCaptions(back)[0].text, "legacy");
});

// --- store journaling ---
check("store text + caption style journaled", () => {
  const store = storeApi.createEditorStore(null);
  store.newProject("S21");
  store.addTextClip({ text: { ...textApi.DEFAULT_TEXT_STYLE, text: "Hello" } });
  assert.equal(store.getState().project.tracks.main.clips.length, 1);
  assert.ok(store.getState().project.tracks.main.clips[0].text);
  store.setCaptionStyle({ ...textApi.DEFAULT_CAPTION_STYLE, placement: "top" });
  assert.equal(store.getState().project.captionStyle.placement, "top");
  assert.equal(store.undo(), true);
  assert.equal(store.undo(), true);
});

console.log(`\nMission 21 OK — ${passed} checks passed.`);
