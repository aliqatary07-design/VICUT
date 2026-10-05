import { describe, expect, it } from "vitest";
import {
  clampPlaybackRate,
  detectPreviewCapabilities,
  MAX_PLAYBACK_RATE,
  MIN_PLAYBACK_RATE,
  needsVideoResync,
  PAUSED_SEEK_TOLERANCE_SEC,
  selectClockSource,
  ticksToClockSeconds,
  videoDriftSec,
  VIDEO_RESYNC_THRESHOLD_SEC,
} from "../previewClock.ts";

describe("preview clock strategy", () => {
  it("selects exactly one clock authority", () => {
    expect(selectClockSource(true)).toBe("audio");
    expect(selectClockSource(false)).toBe("math");
  });

  it("measures signed drift, tolerating non-finite inputs", () => {
    expect(videoDriftSec(1.2, 1.0)).toBeCloseTo(0.2, 12);
    expect(videoDriftSec(0.8, 1.0)).toBeCloseTo(-0.2, 12);
    expect(videoDriftSec(Number.NaN, 1.0)).toBe(0);
    expect(videoDriftSec(1.0, Number.POSITIVE_INFINITY)).toBe(0);
  });

  it("resyncs only past the threshold", () => {
    expect(needsVideoResync(0.2)).toBe(true);
    expect(needsVideoResync(-0.2)).toBe(true);
    expect(needsVideoResync(0.1)).toBe(false);
    expect(needsVideoResync(VIDEO_RESYNC_THRESHOLD_SEC)).toBe(false);
    expect(needsVideoResync(Number.NaN)).toBe(false);
    expect(needsVideoResync(10, 0)).toBe(false);
    expect(needsVideoResync(10, -5)).toBe(false);
    expect(needsVideoResync(0.05, 0.01)).toBe(true);
  });

  it("clamps playback rates into the safe browser range", () => {
    expect(clampPlaybackRate(1)).toBe(1);
    expect(clampPlaybackRate(2)).toBe(2);
    expect(clampPlaybackRate(0.5)).toBe(0.5);
    expect(clampPlaybackRate(0)).toBe(1);
    expect(clampPlaybackRate(-2)).toBe(1);
    expect(clampPlaybackRate(Number.NaN)).toBe(1);
    expect(clampPlaybackRate(100)).toBe(MAX_PLAYBACK_RATE);
    expect(clampPlaybackRate(0.001)).toBe(MIN_PLAYBACK_RATE);
  });

  it("probes capabilities without throwing (Node-safe)", () => {
    const caps = detectPreviewCapabilities();
    expect(typeof caps.audioContext).toBe("boolean");
    expect(typeof caps.videoPlaybackRate).toBe("boolean");
    expect(typeof caps.raf).toBe("boolean");
  });

  it("documents the paused-seek tolerance (~1 frame at 24fps)", () => {
    expect(PAUSED_SEEK_TOLERANCE_SEC).toBeCloseTo(1 / 24, 2);
  });

  it("converts ticks to clock seconds", () => {
    expect(ticksToClockSeconds(120000)).toBe(1);
    expect(ticksToClockSeconds(60000)).toBe(0.5);
  });
});

describe("30s A/V drift bound", () => {
  it("hard resyncs keep a +2% fast video within threshold", () => {
    const dt = 1 / 60;
    let expected = 0;
    let videoTime = 0;
    let corrections = 0;
    let maxResidual = 0;
    for (let i = 0; i < 1800; i++) {
      expected += dt;
      videoTime += dt * 1.02;
      const drift = videoDriftSec(videoTime, expected);
      maxResidual = Math.max(maxResidual, Math.abs(drift));
      if (needsVideoResync(drift)) {
        videoTime = expected;
        corrections += 1;
      }
    }
    // Without the policy the video would end 0.6s ahead.
    expect(1800 * dt * 0.02).toBeCloseTo(0.6, 9);
    expect(corrections).toBeGreaterThan(0);
    expect(Math.abs(videoDriftSec(videoTime, expected))).toBeLessThanOrEqual(
      VIDEO_RESYNC_THRESHOLD_SEC,
    );
    // Residual never exceeds one frame-ish beyond the threshold.
    expect(maxResidual).toBeLessThan(VIDEO_RESYNC_THRESHOLD_SEC + dt * 1.02 + 1e-9);
  });

  it("a locked video clock never triggers resyncs", () => {
    const dt = 1 / 60;
    let expected = 0;
    let videoTime = 0;
    let corrections = 0;
    for (let i = 0; i < 1800; i++) {
      expected += dt;
      videoTime += dt;
      if (needsVideoResync(videoDriftSec(videoTime, expected))) {
        videoTime = expected;
        corrections += 1;
      }
    }
    expect(corrections).toBe(0);
    expect(videoDriftSec(videoTime, expected)).toBeCloseTo(0, 12);
  });
});
