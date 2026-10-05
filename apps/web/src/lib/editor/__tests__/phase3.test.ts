import { describe, expect, it } from "vitest";
import { createClip } from "../project.ts";
import { EditorValidationError } from "../types.ts";
import {
  applyEasing,
  evaluateClipProp,
  evaluateKeyframes,
  moveKeyframeTime,
  PROP_DEFAULTS,
  removeKeyframe,
  upsertKeyframe,
} from "../keyframes.ts";
import {
  addEffect,
  EFFECT_DEFAULTS,
  removeEffect,
  toCssFilter,
  updateEffectAmount,
} from "../effects.ts";
import {
  addCue,
  createCue,
  cuesAt,
  parseSRT,
  parseVTT,
  serializeSRT,
  updateCue,
} from "../captions.ts";
import { createEditorStore } from "../store.ts";
import { createScriptApi, runUserScript } from "../scripting.ts";

function testClip() {
  return createClip({ trackId: "t", name: "a", start: 0, duration: 120_000 });
}

describe("editor/keyframes", () => {
  it("evaluates holds + linear interpolation", () => {
    expect(evaluateKeyframes([], 500)).toBeUndefined();
    const clip = upsertKeyframe(upsertKeyframe(testClip(), "opacity", 0, 0), "opacity", 120_000, 1);
    expect(evaluateClipProp(clip, "opacity", -100)).toBe(0);
    expect(evaluateClipProp(clip, "opacity", 60_000)).toBeCloseTo(0.5, 9);
    expect(evaluateClipProp(clip, "opacity", 999_000)).toBe(1);
    expect(PROP_DEFAULTS.opacity).toBe(1);
  });

  it("applies easings", () => {
    expect(applyEasing(0.5, "linear")).toBeCloseTo(0.5, 9);
    expect(applyEasing(0.5, "easeIn")).toBeCloseTo(0.25, 9);
    expect(applyEasing(0.5, "easeOut")).toBeCloseTo(0.75, 9);
    expect(applyEasing(0.5, "step")).toBe(0);
    const clip = upsertKeyframe(testClip(), "x", 0, 0, "step");
    const moved = upsertKeyframe(clip, "x", 100, 10, "linear");
    expect(evaluateClipProp(moved, "x", 50)).toBe(0);
  });

  it("replaces same-time keys and moves/removes", () => {
    let clip = upsertKeyframe(testClip(), "scale", 10, 1);
    clip = upsertKeyframe(clip, "scale", 10, 2);
    expect(clip.keyframes?.scale).toHaveLength(1);
    const id = clip.keyframes?.scale?.[0].id as string;
    clip = moveKeyframeTime(clip, "scale", id, 50);
    expect(clip.keyframes?.scale?.[0].time).toBe(50);
    clip = removeKeyframe(clip, "scale", id);
    expect(clip.keyframes?.scale ?? []).toHaveLength(0);
    expect(() => removeKeyframe(clip, "scale", id)).toThrow(EditorValidationError);
  });

  it("validates ranges", () => {
    expect(() => upsertKeyframe(testClip(), "opacity", 0, 5)).toThrow(EditorValidationError);
    expect(() => upsertKeyframe(testClip(), "scale", 0, 0)).toThrow(EditorValidationError);
  });
});

describe("editor/effects", () => {
  it("builds css filters skipping defaults", () => {
    expect(toCssFilter(undefined)).toBe("none");
    expect(toCssFilter([])).toBe("none");
    let clip = addEffect(testClip(), "blur");
    expect(toCssFilter(clip.effects)).toBe("none");
    clip = updateEffectAmount(clip, clip.effects?.[0].id as string, 4);
    expect(toCssFilter(clip.effects)).toBe("blur(4px)");
    expect(EFFECT_DEFAULTS.brightness).toBe(1);
    clip = removeEffect(clip, clip.effects?.[0].id as string);
    expect(clip.effects ?? []).toHaveLength(0);
    expect(() => addEffect(testClip(), "blur", 999)).toThrow(EditorValidationError);
  });
});

describe("editor/captions", () => {
  it("parses SRT round-trip", () => {
    const srt = "1\n00:00:01,000 --> 00:00:02,500\nHello\n\n2\n00:00:03,000 --> 00:00:04,000\nWorld\n";
    const cues = parseSRT(srt);
    expect(cues).toHaveLength(2);
    expect(cues[0].start).toBe(120_000);
    expect(cues[0].end).toBe(300_000);
    expect(serializeSRT(cues)).toContain("00:00:01,000 --> 00:00:02,500");
    expect(cuesAt(cues, 150_000)).toHaveLength(1);
    expect(cuesAt(cues, 2_900_000)).toHaveLength(0);
  });

  it("parses VTT", () => {
    const cues = parseVTT("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHi\n");
    expect(cues).toHaveLength(1);
    expect(cues[0].text).toBe("Hi");
    expect(() => parseVTT("no header")).toThrow(EditorValidationError);
  });

  it("validates cue ranges", () => {
    expect(() => createCue({ start: 5, end: 5, text: "x" })).toThrow(EditorValidationError);
    expect(() => createCue({ start: 0, end: 10, text: "  " })).toThrow(EditorValidationError);
    expect(updateCue).toBeDefined();
    expect(addCue).toBeDefined();
  });
});

describe("editor/scripting", () => {
  it("runs scripts against the store (journaled)", () => {
    const store = createEditorStore(null);
    store.newProject("Scripted");
    const logs: string[] = [];
    const api = createScriptApi(store, (line) => logs.push(line));
    const result = runUserScript(
      `api.log("hello", api.projectName());\nconst id = api.addTextClip("A", 0, 2);\napi.setClipVolume(id, 0.25);\nreturn api.clipCount();`,
      api,
    );
    expect(result.error).toBeUndefined();
    expect(result.returnValue).toBe(1);
    expect(logs.join(" ")).toContain("hello Scripted");
    expect(store.getState().project?.tracks.main.clips[0].volume).toBe(0.25);
    expect(store.undo()).toBe(true);
  });

  it("blocks dangerous patterns and reports errors", () => {
    const store = createEditorStore(null);
    store.newProject("S");
    const api = createScriptApi(store, () => {});
    expect(runUserScript("while(true) {}", api).error).toMatch(/blocked/);
    expect(runUserScript("throw new Error('boom')", api).error).toBe("boom");
    expect(runUserScript("a".repeat(30_000), api).error).toMatch(/too long/);
  });
});
