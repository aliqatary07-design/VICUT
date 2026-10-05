import { describe, expect, it } from "vitest";
import { COMMON_RATES } from "../types.ts";
import {
  formatTimecode,
  framesToTicks,
  secondsToTicks,
  snapToFrame,
  ticksPerFrame,
  ticksToSeconds,
} from "../time.ts";

describe("editor/time", () => {
  it("matches Rust ticks-per-frame values", () => {
    expect(ticksPerFrame(COMMON_RATES.fps30)).toBe(4_000);
    expect(ticksPerFrame(COMMON_RATES.fps29_97)).toBe(4_004);
    expect(ticksPerFrame(COMMON_RATES.fps23_976)).toBe(5_005);
    expect(ticksPerFrame(COMMON_RATES.fps24)).toBe(5_000);
    expect(ticksPerFrame(COMMON_RATES.fps25)).toBe(4_800);
    expect(ticksPerFrame(COMMON_RATES.fps60)).toBe(2_000);
  });

  it("converts seconds <-> ticks", () => {
    expect(secondsToTicks(1.5)).toBe(180_000);
    expect(ticksToSeconds(180_000)).toBeCloseTo(1.5, 9);
  });

  it("converts frames <-> ticks", () => {
    expect(framesToTicks(10, COMMON_RATES.fps30)).toBe(40_000);
  });

  it("snaps down to frame boundary", () => {
    expect(snapToFrame(4_001, COMMON_RATES.fps30)).toBe(4_000);
  });

  it("formats timecode", () => {
    expect(formatTimecode(0, COMMON_RATES.fps30)).toBe("00:00:00:00");
    expect(formatTimecode(framesToTicks(90, COMMON_RATES.fps30), COMMON_RATES.fps30)).toBe(
      "00:00:03:00",
    );
  });
});
