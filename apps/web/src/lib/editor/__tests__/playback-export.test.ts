import { describe, expect, it } from "vitest";
import { COMMON_RATES } from "../types.ts";
import { createProject, addClip, createClip } from "../project.ts";
import { advancePlayhead, clampPlayhead, sourceTimeForPlayhead, stepFrame } from "../playback.ts";
import { buildRenderPlan, renderPlanToEDL } from "../export.ts";

describe("editor/playback+export", () => {
  it("clamps and steps the playhead", () => {
    expect(clampPlayhead(-5, 100)).toBe(0);
    expect(clampPlayhead(500, 100)).toBe(100);
    expect(stepFrame(0, COMMON_RATES.fps30, 1)).toBe(4_000);
    expect(advancePlayhead(0, 0.5)).toBe(60_000);
  });

  it("maps playhead to source time with speed", () => {
    const clip = createClip({ trackId: "t", name: "a", start: 10_000, duration: 8_000, speed: 2 });
    expect(sourceTimeForPlayhead(clip, 12_000)).toBe(4_000);
  });

  it("builds a sorted render plan + EDL", () => {
    let p = createProject({ name: "EDL" });
    const mainId = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: mainId, name: "b", start: 8_000, duration: 4_000 }));
    p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 4_000 }));
    const plan = buildRenderPlan(p);
    expect(plan.segments.map((s) => s.clipName)).toEqual(["a", "b"]);
    expect(plan.durationTicks).toBe(12_000);
    const edl = renderPlanToEDL(plan);
    expect(edl).toContain("VICUT EDL");
    expect(edl).toContain("timeline 0.000→0.033s");
  });
});
