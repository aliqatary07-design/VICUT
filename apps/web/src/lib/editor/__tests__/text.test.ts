import { describe, expect, it } from "vitest";
import {
  addClip,
  buildRenderPlan,
  composeFrame,
  createProject,
  createTextClip,
  exportProjectJSON,
  fontFamilyCss,
  getCaptions,
  importProjectJSON,
  isKnownFontFamily,
  isTextClip,
  lowerThirdPreset,
  parseSRT,
  parseVTT,
  resolveCaptionStyle,
  resolveRenderFrame,
  serializeSRT,
  serializeVTT,
  setCaptionStyle,
  setClipText,
  stripCaptionTags,
  validateProject,
  DEFAULT_CAPTION_STYLE,
  DEFAULT_TEXT_STYLE,
} from "../index.ts";
import { createCue, addCue, updateCue } from "../captions.ts";
import { upsertKeyframe, evaluateClipProp } from "../keyframes.ts";
import { EditorValidationError } from "../types.ts";

function projectWithText() {
  let p = createProject({ name: "Text21" });
  const mainId = p.tracks.main.id;
  const clip = createTextClip({
    trackId: mainId,
    name: "Lower",
    start: 0,
    duration: 240000,
    text: lowerThirdPreset("Jane Doe\nHost"),
  });
  p = addClip(p, clip);
  return { p, clip };
}

describe("mission21/text-layers", () => {
  it("creates styled lower thirds with full payload", () => {
    const { p, clip } = projectWithText();
    expect(isTextClip(clip)).toBe(true);
    expect(clip.text?.fontFamily).toBe("Inter");
    expect(clip.text?.align).toBe("left");
    expect(clip.text?.position.x).toBeCloseTo(0.08, 6);
    expect(clip.text?.background?.color).toBe("#111111");
    expect(validateProject(p)).toEqual([]);
  });

  it("rejects bad text (empty, bad color, bad size, bad weight)", () => {
    const { p } = projectWithText();
    const clip = p.tracks.main.clips[0];
    expect(() =>
      setClipText(p, clip.trackId, clip.id, { ...DEFAULT_TEXT_STYLE, text: "   " }),
    ).toThrow(EditorValidationError);
    expect(() =>
      setClipText(p, clip.trackId, clip.id, { ...DEFAULT_TEXT_STYLE, text: "hi", color: "red" }),
    ).toThrow(EditorValidationError);
    expect(() =>
      setClipText(p, clip.trackId, clip.id, { ...DEFAULT_TEXT_STYLE, text: "hi", fontSizePx: 2 }),
    ).toThrow(EditorValidationError);
    expect(() =>
      setClipText(p, clip.trackId, clip.id, { ...DEFAULT_TEXT_STYLE, text: "hi", fontWeight: 50 }),
    ).toThrow(EditorValidationError);
  });

  it("animates text through the motion system (keyframes over style)", () => {
    let { p } = projectWithText();
    const clip0 = p.tracks.main.clips[0];
    // Fade + slide the lower third via shared keyframes (no new math).
    let animated = upsertKeyframe(upsertKeyframe(clip0, "opacity", 0, 0), "opacity", 120000, 1);
    animated = upsertKeyframe(animated, "x", 0, -40);
    animated = upsertKeyframe(animated, "x", 120000, 0);
    expect(evaluateClipProp(animated, "opacity", animated.start)).toBe(0);
    expect(evaluateClipProp(animated, "opacity", animated.start + 60000)).toBeCloseTo(0.5, 6);
    expect(evaluateClipProp(animated, "x", animated.start + 120000)).toBe(0);
    // Text payload survives motion edits.
    expect(animated.text?.text).toContain("Jane");
  });

  it("font fallback degrades gracefully (unknown family still valid + stacked)", () => {
    expect(isKnownFontFamily("Inter")).toBe(true);
    expect(isKnownFontFamily("NoSuchFontXYZ")).toBe(false);
    const stack = fontFamilyCss("NoSuchFontXYZ");
    expect(stack).toContain("NoSuchFontXYZ");
    expect(stack).toContain("system-ui");
    const spaced = fontFamilyCss("My Font");
    expect(spaced.startsWith('"My Font"')).toBe(true);
    // Unknown family passes validation (fallback at render).
    const { p } = projectWithText();
    const clip = p.tracks.main.clips[0];
    const next = setClipText(p, clip.trackId, clip.id, {
      ...DEFAULT_TEXT_STYLE,
      text: "Fallback",
      fontFamily: "NoSuchFontXYZ",
    });
    expect(validateProject(next)).toEqual([]);
  });
});

describe("mission21/captions", () => {
  it("edits cue start/end timing (updateCue range checks)", () => {
    let p = createProject({ name: "Cap" });
    p = addCue(p, createCue({ start: 0, end: 120000, text: "hello" }));
    const cue = getCaptions(p)[0];
    p = updateCue(p, cue.id, { start: 60000, end: 180000 });
    expect(getCaptions(p)[0].start).toBe(60000);
    expect(() => updateCue(p, cue.id, { start: 200000, end: 100000 })).toThrow(EditorValidationError);
    expect(() => updateCue(p, cue.id, { text: "   " })).toThrow(EditorValidationError);
  });

  it("styles captions with backward-compatible defaults", () => {
    const p = createProject({ name: "CapStyle" });
    // Absent reads as default.
    expect(resolveCaptionStyle(undefined)).toEqual(DEFAULT_CAPTION_STYLE);
    expect(resolveCaptionStyle(p.captionStyle)).toEqual(DEFAULT_CAPTION_STYLE);
    const styled = setCaptionStyle(p, { ...DEFAULT_CAPTION_STYLE, placement: "top", fontSizePx: 64 });
    expect(styled.captionStyle?.placement).toBe("top");
    expect(validateProject(styled)).toEqual([]);
    expect(() =>
      setCaptionStyle(p, { ...DEFAULT_CAPTION_STYLE, color: "red" }),
    ).toThrow(EditorValidationError);
  });

  it("strips tags to plain text", () => {
    expect(stripCaptionTags("<i>Hello</i>")).toBe("Hello");
    expect(stripCaptionTags("<v Speaker>Hi</v>")).toBe("Hi");
    expect(stripCaptionTags("<c.colorE5E5E5>styled</c>")).toBe("styled");
  });
});

describe("mission21/srt-vtt", () => {
  it("SRT round-trips start/end/text exactly", () => {
    const srt =
      "1\n00:00:01,000 --> 00:00:02,500\nHello\n\n2\n00:00:03,000 --> 00:00:04,000\nWorld\nline two\n";
    const cues = parseSRT(srt);
    expect(cues).toHaveLength(2);
    expect(cues[0].start).toBe(120000);
    expect(cues[1].text).toBe("World\nline two");
    const back = serializeSRT(cues);
    const again = parseSRT(back);
    expect(again.map((c) => [c.start, c.end, c.text])).toEqual(
      cues.map((c) => [c.start, c.end, c.text]),
    );
  });

  it("SRT tolerates BOM, dots, missing numbers, and tags", () => {
    const srt = "﻿00:00:01.000 --> 00:00:02.000\n<i>Hi</i>\n\n00:00:03,000 --> 00:00:04,000\nBye\n";
    const cues = parseSRT(srt);
    expect(cues).toHaveLength(2);
    expect(cues[0].text).toBe("Hi");
  });

  it("VTT round-trips and skips NOTE/STYLE with settings + tags", () => {
    const vtt =
      "WEBVTT - title\n\nNOTE a comment\n\nSTYLE\n::cue { color: white }\n\n" +
      "cue-1\n00:00:01.000 --> 00:00:02.500 align:center line:90%\n<c.colorE5E5E5>Hello</c>\n\n" +
      "00:01.500 --> 00:02.000\nShort\n";
    const cues = parseVTT(vtt);
    expect(cues).toHaveLength(2);
    expect(cues[0].text).toBe("Hello");
    expect(cues[1].start).toBe(180000);
    const back = serializeVTT(cues);
    expect(back.startsWith("WEBVTT")).toBe(true);
    const again = parseVTT(back);
    expect(again.map((c) => [c.start, c.end, c.text])).toEqual(
      cues.map((c) => [c.start, c.end, c.text]),
    );
  });

  it("VTT requires header and rejects garbage", () => {
    expect(() => parseVTT("no header")).toThrow(EditorValidationError);
    expect(() => parseSRT("no timing here")).toThrow(EditorValidationError);
    expect(() => parseSRT("")).toThrow(EditorValidationError);
  });
});

describe("mission21/preview-export-parity", () => {
  it("compositor and renderer agree on text + captions + style", () => {
    let { p } = projectWithText();
    p = addCue(p, createCue({ start: 0, end: 240000, text: "burn me" }));
    p = setCaptionStyle(p, { ...DEFAULT_CAPTION_STYLE, placement: "bottom" });
    const plan = buildRenderPlan(p);
    expect(plan.segments[0].text?.text).toContain("Jane");
    expect(plan.captionStyle?.placement).toBe("bottom");

    const at = 60000;
    const frame = composeFrame(p, at, []);
    const rendered = resolveRenderFrame(plan, at);
    // Same live cues + same style object.
    expect(frame.captions.map((c) => c.text)).toEqual(rendered.captions.map((c) => c.text));
    expect(frame.captionStyle).toEqual(rendered.captionStyle);
    // Same motion for the text layer (opacity/x/rotation).
    expect(frame.layers).toHaveLength(1);
    expect(rendered.layers).toHaveLength(1);
    expect(rendered.layers[0].text?.text).toBe(frame.layers[0].clip.text?.text);
    expect(rendered.layers[0].opacity).toBeCloseTo(frame.layers[0].opacity, 9);
    expect(rendered.layers[0].x).toBeCloseTo(frame.layers[0].x, 9);
  });

  it("preserves backward compatibility with pre-21 caption projects", () => {
    let old = createProject({ name: "Legacy" });
    old = addCue(old, createCue({ start: 0, end: 60000, text: "legacy" }));
    // Strip the new fields to simulate a pre-21 doc.
    const legacy = { ...old };
    delete (legacy as { captionStyle?: unknown }).captionStyle;
    for (const t of [legacy.tracks.main, ...legacy.tracks.overlay]) {
      for (const c of t.clips) delete (c as { text?: unknown }).text;
    }
    expect(validateProject(legacy)).toEqual([]);
    const json = exportProjectJSON(legacy as never);
    const back = importProjectJSON(json);
    expect(validateProject(back)).toEqual([]);
    expect(getCaptions(back)[0].text).toBe("legacy");
    // Default style resolves for old docs.
    expect(resolveCaptionStyle(back.captionStyle)).toEqual(DEFAULT_CAPTION_STYLE);
    // Plan from legacy doc carries null style (default at render).
    const plan = buildRenderPlan(back);
    expect(plan.captionStyle).toBeNull();
    const rendered = resolveRenderFrame(plan, 1000);
    expect(rendered.captionStyle).toEqual(DEFAULT_CAPTION_STYLE);
  });
});
