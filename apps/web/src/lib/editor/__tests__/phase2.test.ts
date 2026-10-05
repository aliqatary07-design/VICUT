import { describe, expect, it } from "vitest";
import {
  clearPeaks,
  computePeaks,
  decodePeaksFromFile,
  downsamplePeaks,
  getPeaks,
  normalizePeaks,
  setPeaks,
} from "../audio.ts";
import { isIndexedDBAvailable } from "../persistence.ts";
import { createProject, addClip, createClip } from "../project.ts";
import { resolveAnimaticFrame } from "../export-webm.ts";

describe("editor/audio", () => {
  it("computes RMS peaks", () => {
    expect(computePeaks([], 4)).toEqual([0, 0, 0, 0]);
    expect(computePeaks([0, 0, 0, 0], 2)).toEqual([0, 0]);
    const sine = Array.from({ length: 1000 }, (_, i) => Math.sin((i / 1000) * Math.PI * 4));
    const peaks = computePeaks(sine, 8);
    expect(peaks).toHaveLength(8);
    expect(Math.max(...peaks)).toBeGreaterThan(0.3);
  });

  it("normalizes and downsamples", () => {
    expect(normalizePeaks([0, 0])).toEqual([0, 0]);
    expect(normalizePeaks([0, 2, 4])).toEqual([0, 0.5, 1]);
    expect(downsamplePeaks([0, 1, 0, 1], 2)).toEqual([1, 1]);
    expect(downsamplePeaks([1, 2], 8)).toEqual([1, 2]);
  });

  it("caches peaks per asset", () => {
    setPeaks("a1", [0, 0.5]);
    expect(getPeaks("a1")).toEqual([0, 1]);
    clearPeaks("a1");
    expect(getPeaks("a1")).toBeUndefined();
  });

  it("refuses decode outside browsers", async () => {
    await expect(decodePeaksFromFile({} as File)).rejects.toThrow();
  });
});

describe("editor/persistence phase 2", () => {
  it("reports indexedDB unavailable in Node", () => {
    expect(isIndexedDBAvailable()).toBe(false);
  });
});

describe("editor/animatic", () => {
  it("resolves empty / clip / audio-only frames", () => {
    let p = createProject({ name: "Anim" });
    expect(resolveAnimaticFrame(p, 0).empty).toBe(true);
    const mainId = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: mainId, name: "Intro", start: 0, duration: 120_000 }));
    const frame = resolveAnimaticFrame(p, 60_000);
    expect(frame.empty).toBe(false);
    expect(frame.label).toBe("Intro");
    expect(frame.color).toBe("#7c3aed");
  });
});
