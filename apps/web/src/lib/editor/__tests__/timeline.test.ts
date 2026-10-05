import { describe, expect, it } from "vitest";
import { COMMON_RATES } from "../types.ts";
import {
  createProject,
  addClip,
  createClip,
  getProjectDuration,
} from "../project.ts";
import {
  autoRulerStep,
  clampScale,
  getActiveClips,
  getClipAtTime,
  layoutTrack,
  pxToTicks,
  resolveDropTicks,
  rulerMarks,
  ticksToPx,
} from "../timeline.ts";
import { snapToFrame } from "../time.ts";

describe("editor/timeline", () => {
  it("converts ticks <-> px", () => {
    expect(ticksToPx(120_000, { pxPerSecond: 80 })).toBe(80);
    expect(pxToTicks(80, { pxPerSecond: 80 })).toBe(120_000);
    expect(pxToTicks(-10, { pxPerSecond: 80 })).toBe(0);
  });

  it("clamps zoom", () => {
    expect(clampScale(1e9)).toBeLessThanOrEqual(800);
    expect(clampScale(-5)).toBeGreaterThanOrEqual(8);
    expect(clampScale(Number.NaN)).toBe(80);
  });

  it("lays out clips in px", () => {
    let p = createProject({ name: "T" });
    p = addClip(
      p,
      createClip({ trackId: p.tracks.main.id, name: "a", start: 0, duration: 120_000 }),
    );
    const [layout] = layoutTrack(p.tracks.main, { pxPerSecond: 100 });
    expect(layout.leftPx).toBe(0);
    expect(layout.widthPx).toBe(100);
  });

  it("hit-tests clips and actives", () => {
    let p = createProject({ name: "T" });
    p = addClip(
      p,
      createClip({ trackId: p.tracks.main.id, name: "a", start: 0, duration: 8_000 }),
    );
    expect(getClipAtTime(p.tracks.main, 4_000)?.name).toBe("a");
    expect(getClipAtTime(p.tracks.main, 8_000)).toBeUndefined();
    expect(getActiveClips(p, 4_000)).toHaveLength(1);
    expect(getActiveClips(p, 100_000)).toHaveLength(0);
    expect(getProjectDuration(p)).toBe(8_000);
  });

  it("snaps drops to frames when enabled", () => {
    const snapped = resolveDropTicks(4_001, COMMON_RATES.fps30, true);
    expect(snapped).toBe(snapToFrame(4_001, COMMON_RATES.fps30));
    expect(resolveDropTicks(4_001, COMMON_RATES.fps30, false)).toBe(4_001);
  });

  it("builds ruler marks with auto steps", () => {
    expect(autoRulerStep(400)).toBe(1);
    expect(autoRulerStep(10)).toBe(10);
    const marks = rulerMarks(1_200_000, 5);
    expect(marks[0]).toBe(0);
    expect(marks.length).toBeGreaterThan(2);
  });
});
