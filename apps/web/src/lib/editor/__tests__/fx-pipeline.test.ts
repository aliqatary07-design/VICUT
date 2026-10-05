import { describe, expect, it } from "vitest";
import {
  addEffect,
  EFFECT_DEFAULTS,
  grainSeedFor,
  hashSeed,
  isIdentityEffect,
  luma709,
  maskCoverage,
  mulberry32,
  parseHexColor,
  patchEffect,
  runFxPipeline,
  validateEffectMask,
  type Effect,
} from "../index.ts";
import { EditorValidationError } from "../types.ts";

function fx(type: Effect["type"], amount: number, extra: Partial<Effect> = {}): Effect {
  return { id: `fx-${type}`, type, amount, ...extra };
}

function run(
  pixels: number[],
  width: number,
  height: number,
  effects: Effect[],
  seed = 1,
): number[] {
  const out = runFxPipeline(
    { data: new Uint8ClampedArray(pixels), width, height },
    effects,
    { seed },
  );
  return [...out];
}

describe("fx/registry", () => {
  it("declares defaults that are identity", () => {
    // Every default amount must be a pipeline no-op (byte-identical).
    // Chroma is the exception with intent: its default (0.4) keys immediately
    // on add, while amount ≤ 0 is the true no-op.
    const px = [10, 130, 250, 255, 200, 30, 90, 128];
    for (const [type, amount] of Object.entries(EFFECT_DEFAULTS)) {
      if (type === "chroma") continue;
      const out = run(px, 2, 1, [fx(type as Effect["type"], amount)]);
      expect(out, type).toEqual(px);
      expect(isIdentityEffect(fx(type as Effect["type"], amount))).toBe(true);
    }
    expect(run(px, 2, 1, [fx("chroma", 0)])).toEqual(px);
    expect(isIdentityEffect(fx("chroma", 0))).toBe(true);
    expect(isIdentityEffect(fx("chroma", 0.4))).toBe(false);
    expect(run(px, 2, 1, [])).toEqual(px);
  });

  it("patches opacity, masks, and params with validation", () => {
    let clip = {
      id: "c", trackId: "t", name: "c", start: 0, duration: 100,
      sourceIn: 0, speed: 1, volume: 1, effects: [] as Effect[],
    };
    clip = { ...clip, ...addEffect(clip, "tint", 0.5) };
    const id = clip.effects[0].id;
    const patched = patchEffect(clip, id, {
      opacity: 0.5,
      mask: { kind: "ellipse", x: 0.25, y: 0.25, w: 0.5, h: 0.5, feather: 0.1 },
      params: { color: "#ff0000" },
    });
    expect(patched.effects?.[0].opacity).toBe(0.5);
    expect(patched.effects?.[0].mask?.kind).toBe("ellipse");
    expect(patched.effects?.[0].params?.color).toBe("#ff0000");
    expect(() => patchEffect(clip, id, { opacity: 9 })).toThrow(EditorValidationError);
    expect(() =>
      patchEffect(clip, id, { mask: { kind: "rect", x: 0, y: 0, w: 0, h: 1, feather: 0 } }),
    ).toThrow(EditorValidationError);
    const cleared = patchEffect(patched, id, { mask: null });
    expect(cleared.effects?.[0].mask).toBeUndefined();
  });
});

describe("fx/point kernels", () => {
  it("matches brightness/contrast/exposure anchors", () => {
    expect(run([100, 150, 200, 255], 1, 1, [fx("brightness", 2)])).toEqual([200, 255, 255, 255]);
    expect(run([100, 150, 200, 255], 1, 1, [fx("contrast", 0)])).toEqual([128, 128, 128, 255]);
    expect(run([100, 150, 200, 255], 1, 1, [fx("exposure", 1)])).toEqual([200, 255, 255, 255]);
    expect(run([100, 150, 200, 255], 1, 1, [fx("exposure", -1)])).toEqual([50, 75, 100, 255]);
    // Alpha is preserved by color kernels.
    expect(run([100, 100, 100, 128], 1, 1, [fx("brightness", 2)])[3]).toBe(128);
  });

  it("saturates with the CSS matrix (red → 54 gray)", () => {
    expect(run([255, 0, 0, 255], 1, 1, [fx("saturate", 0)])).toEqual([54, 54, 54, 255]);
    expect(run([255, 0, 0, 255], 1, 1, [fx("grayscale", 1)])).toEqual([54, 54, 54, 255]);
    expect(luma709(255, 255, 255)).toBeCloseTo(255, 6);
  });

  it("shifts temperature warm/cool and washes tint", () => {
    expect(run([100, 100, 100, 255], 1, 1, [fx("temperature", 1)])).toEqual([130, 100, 70, 255]);
    expect(run([100, 100, 100, 255], 1, 1, [fx("temperature", -1)])).toEqual([70, 100, 130, 255]);
    expect(run([0, 0, 0, 255], 1, 1, [fx("tint", 1, { params: { color: "#ff0000" } })])).toEqual([
      255, 0, 0, 255,
    ]);
    expect(run([100, 100, 100, 255], 1, 1, [fx("tint", 0.5, { params: { color: "#ff0000" } })])).toEqual([
      178, 50, 50, 255,
    ]);
  });

  it("darkens vignette corners but not the center", () => {
    const white = new Array(3 * 3 * 4).fill(255);
    const out = run(white, 3, 3, [fx("vignette", 1)]);
    // Center pixel untouched.
    expect(out.slice(16, 20)).toEqual([255, 255, 255, 255]);
    // Corner darkened to the documented falloff (≈118).
    expect(out.slice(0, 4)).toEqual([118, 118, 118, 255]);
  });
});

describe("fx/spatial kernels", () => {
  it("leaves flat areas alone (blur + sharpen)", () => {
    const flat = new Array(5 * 5 * 4).fill(0).map((_, i) => (i % 4 === 3 ? 255 : 100));
    expect(run(flat, 5, 5, [fx("blur", 4)])).toEqual(flat);
    expect(run(flat, 5, 5, [fx("sharpen", 1.5)])).toEqual(flat);
  });

  it("blurs symmetrically with preserved energy", () => {
    const px = new Array(5 * 5 * 4).fill(0);
    px[48] = 255;
    px[49] = 255;
    px[50] = 255;
    px[51] = 255;
    const out = run(px, 5, 5, [fx("blur", 1.5)]);
    const center = (y: number, x: number) => out[(y * 5 + x) * 4];
    // Symmetric spread, center is the peak, energy ~preserved.
    expect(center(2, 2)).toBeGreaterThan(center(2, 1));
    expect(center(2, 1)).toBe(center(2, 3));
    expect(center(1, 2)).toBe(center(3, 2));
    expect(center(2, 1)).toBe(center(1, 2));
    let sum = 0;
    for (let i = 0; i < out.length; i += 4) sum += out[i];
    expect(sum).toBeGreaterThan(200);
    expect(sum).toBeLessThan(310);
  });

  it("sharpens edges and stays identity at 0", () => {
    // Left half black, right half white: edge pixels move apart.
    const px: number[] = [];
    for (let y = 0; y < 3; y++) {
      for (let x = 0; x < 6; x++) {
        const v = x < 3 ? 0 : 255;
        px.push(v, v, v, 255);
      }
    }
    const soft = run(px, 6, 3, [fx("blur", 1)]);
    const sharp = run(px, 6, 3, [fx("sharpen", 1)]);
    // Blur pulls the step inward from both sides…
    expect(soft[(1 * 6 + 2) * 4]).toBeGreaterThan(0);
    expect(soft[(1 * 6 + 3) * 4]).toBeLessThan(255);
    // …sharpen pushes it outward (overshoot both ways).
    expect(sharp[(1 * 6 + 2) * 4]).toBeLessThan(soft[(1 * 6 + 2) * 4]);
    expect(sharp[(1 * 6 + 3) * 4]).toBeGreaterThan(soft[(1 * 6 + 3) * 4]);
  });
});

describe("fx/grain", () => {
  it("is deterministic per seed and amount-gated", () => {
    const px = new Array(4 * 4 * 4).fill(128);
    px.forEach((_, i) => {
      if (i % 4 === 3) px[i] = 255;
    });
    const a = run(px, 4, 4, [fx("grain", 0.8)], 42);
    const b = run(px, 4, 4, [fx("grain", 0.8)], 42);
    expect(a).toEqual(b);
    const c = run(px, 4, 4, [fx("grain", 0.8)], 43);
    expect(c).not.toEqual(a);
    // Alpha untouched, luma perturbed both ways.
    expect(a.filter((_, i) => i % 4 === 3).every((v) => v === 255)).toBe(true);
    expect(a.some((v, i) => i % 4 !== 3 && v !== 128)).toBe(true);
    expect(grainSeedFor("clip", 1200)).toBe(grainSeedFor("clip", 1200));
    expect(grainSeedFor("clip", 1200)).not.toBe(grainSeedFor("clip", 1201));
  });
});

describe("fx/chroma", () => {
  const greenKey = fx("chroma", 0.4, { params: { color: "#00ff00", smooth: 0.15 } });

  it("keys green to transparent and keeps red", () => {
    expect(run([0, 255, 0, 255], 1, 1, [greenKey])[3]).toBe(0);
    expect(run([255, 0, 0, 255], 1, 1, [greenKey])).toEqual([255, 0, 0, 255]);
  });

  it("softens edges with the smooth band", () => {
    // d ≈ 0.31 lands inside the [0.25, 0.55] band: partially transparent.
    const out = run([90, 200, 90, 255], 1, 1, [greenKey]);
    expect(out[3]).toBeGreaterThan(0);
    expect(out[3]).toBeLessThan(255);
  });
});

describe("fx/masks", () => {
  it("scopes effects to rect halves with hard edges", () => {
    const px = new Array(4 * 1 * 4).fill(100);
    px.forEach((_, i) => {
      if (i % 4 === 3) px[i] = 255;
    });
    const out = run(px, 4, 1, [
      fx("brightness", 2, { mask: { kind: "rect", x: 0, y: 0, w: 0.5, h: 1, feather: 0 } }),
    ]);
    expect(out.slice(0, 4)).toEqual([200, 200, 200, 255]);
    expect(out.slice(4, 8)).toEqual([200, 200, 200, 255]);
    expect(out.slice(8, 12)).toEqual([100, 100, 100, 255]);
    expect(out.slice(12, 16)).toEqual([100, 100, 100, 255]);
  });

  it("feathers ellipse edges and inverts", () => {
    const mask = { kind: "ellipse" as const, x: 0.25, y: 0.25, w: 0.5, h: 0.5, feather: 0 };
    expect(maskCoverage(mask, 50, 50, 100, 100)).toBe(1);
    expect(maskCoverage(mask, 0, 0, 100, 100)).toBe(0);
    const soft = { ...mask, feather: 0.4 };
    // Just outside the ellipse (r ≈ 1.4) lands inside the feather band.
    const edge = maskCoverage(soft, 85, 50, 100, 100);
    expect(edge).toBeGreaterThan(0);
    expect(edge).toBeLessThan(1);
    expect(maskCoverage({ ...mask, invert: true }, 50, 50, 100, 100)).toBe(0);
    expect(maskCoverage({ ...mask, invert: true }, 0, 0, 100, 100)).toBe(1);
    expect(() => validateEffectMask({ kind: "rect", x: 0, y: 0, w: 0, h: 1, feather: 0 })).toThrow(
      EditorValidationError,
    );
  });

  it("scales by effect opacity", () => {
    expect(run([100, 100, 100, 255], 1, 1, [fx("brightness", 2, { opacity: 0.5 })])).toEqual([
      150, 150, 150, 255,
    ]);
  });
});

describe("fx/ordering + determinism", () => {
  it("honors stack order (brightness/contrast do not commute)", () => {
    const px = [100, 100, 100, 255];
    const a = run(px, 1, 1, [fx("brightness", 2), fx("contrast", 2)]);
    const b = run(px, 1, 1, [fx("contrast", 2), fx("brightness", 2)]);
    expect(a).toEqual([255, 255, 255, 255]);
    expect(b).toEqual([144, 144, 144, 255]);
  });

  it("is byte-identical across runs", () => {
    const px = Array.from({ length: 8 * 8 * 4 }, (_, i) => (i * 37) % 256);
    const stack = [
      fx("brightness", 1.2),
      fx("saturate", 1.5),
      fx("vignette", 0.6),
      fx("grain", 0.4),
    ];
    expect(run(px, 8, 8, stack, 7)).toEqual(run(px, 8, 8, stack, 7));
  });

  it("parses colors and hashes stably", () => {
    expect(parseHexColor("#00ffcc")).toEqual([0, 255, 204]);
    expect(() => parseHexColor("red")).toThrow();
    expect(hashSeed("abc")).toBe(hashSeed("abc"));
    const rng = mulberry32(1);
    expect(rng()).toBeGreaterThanOrEqual(0);
    expect(rng()).toBeLessThan(1);
  });
});
