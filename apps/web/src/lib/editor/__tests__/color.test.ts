import { describe, expect, it } from "vitest";
import {
  addEffect,
  buildCurveLut,
  computeHistogram,
  computeVectorscope,
  computeWaveform,
  EFFECT_DEFAULTS,
  hslToRgb,
  identityLut,
  isIdentityEffect,
  isKnownLutPreset,
  LUT_PRESETS,
  luma8,
  parseCube,
  patchEffect,
  presetLut,
  renderColorBars,
  rgbToHsl,
  runFxPipeline,
  sampleLut,
  validateLutData,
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

describe("color/identity", () => {
  it("treats every new default as a byte-identical bypass", () => {
    const px = [10, 130, 250, 255, 200, 30, 90, 128];
    for (const type of ["hsl", "curves", "wheels", "lut"] as const) {
      const out = run(px, 2, 1, [fx(type, EFFECT_DEFAULTS[type])]);
      expect(out, type).toEqual(px);
      expect(isIdentityEffect(fx(type, EFFECT_DEFAULTS[type]))).toBe(true);
    }
    // HSL with neutral shifts is identity even through the kernel; any
    // shift makes it live.
    expect(run(px, 2, 1, [fx("hsl", 0, { params: { saturation: 0, lightness: 0 } })])).toEqual(px);
    expect(isIdentityEffect(fx("hsl", 0, { params: { saturation: 0.5 } }))).toBe(false);
  });

  it("reproduces inputs through an identity LUT at full intensity", () => {
    const bars = renderColorBars(70, 20);
    const table = identityLut(16);
    const out = runFxPipeline(
      { data: bars.data, width: bars.width, height: bars.height },
      [fx("lut", 1, { params: { lut: { size: table.size, table: table.table } } })],
      { seed: 7 },
    );
    expect([...out]).toEqual([...bars.data]);
    // Trilinear sampling of the identity lattice is exact everywhere.
    for (const v of [0, 1, 7, 128, 200, 255]) {
      const [r, g, b] = sampleLut(table, v / 255, v / 255, v / 255);
      expect(Math.round(r * 255)).toBe(v);
      expect(Math.round(g * 255)).toBe(v);
      expect(Math.round(b * 255)).toBe(v);
    }
  });

  it("keeps diagonal curves and neutral wheels identical at full intensity", () => {
    const bars = renderColorBars(70, 20);
    const diagonal = {
      curve: { master: [{ x: 0, y: 0 }, { x: 1, y: 1 }] },
    };
    const curved = runFxPipeline(
      { data: bars.data, width: bars.width, height: bars.height },
      [fx("curves", 1, { params: diagonal })],
      { seed: 7 },
    );
    expect([...curved]).toEqual([...bars.data]);
    const neutral = { wheels: { lift: [0, 0, 0] as [number, number, number], gamma: [0, 0, 0] as [number, number, number], gain: [0, 0, 0] as [number, number, number] } };
    const wheeled = runFxPipeline(
      { data: bars.data, width: bars.width, height: bars.height },
      [fx("wheels", 1, { params: neutral })],
      { seed: 7 },
    );
    expect([...wheeled]).toEqual([...bars.data]);
  });
});

describe("color/hsl", () => {
  it("round-trips RGB through HSL", () => {
    for (const [r, g, b] of [[255, 0, 0], [0, 255, 0], [0, 0, 255], [123, 45, 200], [0, 0, 0], [255, 255, 255]] as const) {
      const [h, s, l] = rgbToHsl(r, g, b);
      const [r2, g2, b2] = hslToRgb(h, s, l);
      expect(Math.round(r2)).toBe(r);
      expect(Math.round(g2)).toBe(g);
      expect(Math.round(b2)).toBe(b);
    }
  });

  it("rotates red +120° to green and desaturates to gray", () => {
    expect(run([255, 0, 0, 255], 1, 1, [fx("hsl", 120)])).toEqual([0, 255, 0, 255]);
    expect(run([255, 0, 0, 255], 1, 1, [fx("hsl", -120)])).toEqual([0, 0, 255, 255]);
    // Full desaturation via params matches the saturate(0) anchor (54).
    expect(run([255, 0, 0, 255], 1, 1, [fx("hsl", 0, { params: { saturation: -1 } })])).toEqual([
      128, 128, 128, 255,
    ]);
    // Alpha preserved.
    expect(run([255, 0, 0, 128], 1, 1, [fx("hsl", 120)])[3]).toBe(128);
  });

  it("rejects out-of-range hsl params", () => {
    let clip = {
      id: "c", trackId: "t", name: "c", start: 0, duration: 100,
      sourceIn: 0, speed: 1, volume: 1, effects: [] as Effect[],
    };
    clip = { ...clip, ...addEffect(clip, "hsl", 10) };
    const id = clip.effects[0].id;
    expect(() => patchEffect(clip, id, { params: { saturation: 2 } })).toThrow(EditorValidationError);
    expect(() => addEffect(clip, "hsl", 200)).toThrow(EditorValidationError);
  });
});

describe("color/curves-wheels", () => {
  it("bakes monotone curve LUTs and inverts through them", () => {
    const lut = buildCurveLut([{ x: 0, y: 0 }, { x: 1, y: 1 }]);
    expect(lut?.[0]).toBe(0);
    expect(lut?.[255]).toBe(255);
    expect(buildCurveLut(undefined)).toBeNull();
    // Invert curve: red bar becomes cyan.
    const invert = { curve: { master: [{ x: 0, y: 1 }, { x: 1, y: 0 }] } };
    expect(run([255, 0, 0, 255], 1, 1, [fx("curves", 1, { params: invert })])).toEqual([
      0, 255, 255, 255,
    ]);
    // Half intensity meets in the middle.
    expect(run([255, 0, 0, 255], 1, 1, [fx("curves", 0.5, { params: invert })])).toEqual([
      128, 128, 128, 255,
    ]);
  });

  it("applies lift/gain per channel", () => {
    const gain = { wheels: { gain: [1, 0, 0] as [number, number, number] } };
    // Gain ×2 on red clips white hotter but leaves green/blue alone.
    expect(run([100, 100, 100, 255], 1, 1, [fx("wheels", 1, { params: gain })])).toEqual([
      200, 100, 100, 255,
    ]);
    const lift = { wheels: { lift: [1, 1, 1] as [number, number, number] } };
    expect(run([0, 0, 0, 255], 1, 1, [fx("wheels", 1, { params: lift })])).toEqual([
      255, 255, 255, 255,
    ]);
  });
});

describe("color/cube", () => {
  const IDENTITY_CUBE = `TITLE "identity"
LUT_3D_SIZE 2
DOMAIN_MIN 0.0 0.0 0.0
DOMAIN_MAX 1.0 1.0 1.0
0.0 0.0 0.0
1.0 0.0 0.0
0.0 1.0 0.0
1.0 1.0 0.0
0.0 0.0 1.0
1.0 0.0 1.0
0.0 1.0 1.0
1.0 1.0 1.0
`;

  it("parses an identity cube and validates tables", () => {
    const lut = parseCube(IDENTITY_CUBE);
    expect(lut.size).toBe(2);
    expect(lut.title).toBe("identity");
    expect(lut.table).toHaveLength(24);
    validateLutData(lut);
    expect(() => validateLutData({ size: 2, table: [0] })).toThrow(EditorValidationError);
    expect(() => validateLutData({ size: 99, table: [] })).toThrow(EditorValidationError);
  });

  it("normalizes non-unit domains and rejects malformed cubes", () => {
    const scaled = parseCube(`LUT_3D_SIZE 2
0 0 0
10 0 0
0 10 0
10 10 0
0 0 10
10 0 10
0 10 10
10 10 10
`);
    // Missing DOMAIN lines default to 0..1, so raw 10s stay 10 (out of
    // range but finite — sampling clamps at the lattice edge).
    expect(scaled.table[3]).toBe(10);
    const withDomain = parseCube(`LUT_3D_SIZE 2
DOMAIN_MIN 0 0 0
DOMAIN_MAX 10 10 10
0 0 0
10 0 0
0 10 0
10 10 0
0 0 10
10 0 10
0 10 10
10 10 10
`);
    expect(withDomain.table[3]).toBe(1);
    expect(() => parseCube("TITLE only")).toThrow(EditorValidationError);
    expect(() => parseCube("LUT_1D_SIZE 4\n0\n1\n2\n3")).toThrow(EditorValidationError);
    expect(() => parseCube("LUT_3D_SIZE 2\n0 0 0")).toThrow(EditorValidationError);
    expect(() => parseCube("LUT_3D_SIZE 200")).toThrow(EditorValidationError);
  });

  it("offers deterministic presets that differ from identity", () => {
    expect(LUT_PRESETS.map((p) => p.id)).toContain("identity");
    expect(isKnownLutPreset("noir")).toBe(true);
    expect(isKnownLutPreset("vaporwave")).toBe(false);
    const a = presetLut("warm");
    const b = presetLut("warm");
    expect(a.table).toEqual(b.table);
    // Identity preset reproduces color bars at full intensity.
    const bars = renderColorBars(70, 20);
    const id = presetLut("identity");
    const out = runFxPipeline(
      { data: bars.data, width: bars.width, height: bars.height },
      [fx("lut", 1, { params: { lutPreset: "identity", lut: { size: id.size, table: id.table } } })],
      { seed: 3 },
    );
    expect([...out]).toEqual([...bars.data]);
    // Noir desaturates the red bar to gray.
    const noir = run([192, 0, 0, 255], 1, 1, [fx("lut", 1, { params: { lutPreset: "noir" } })]);
    expect(noir[0]).toBe(noir[1]);
    expect(noir[1]).toBe(noir[2]);
    // Unknown presets fall back to identity in the kernel (validation
    // rejects them at edit time, so this path is defensive only).
    expect(run([10, 20, 30, 255], 1, 1, [fx("lut", 1, { params: { lutPreset: "nope" } })])).toEqual([
      10, 20, 30, 255,
    ]);
  });
});

describe("color/bars", () => {
  it("renders deterministic 7-bar references", () => {
    const a = renderColorBars(140, 100);
    const b = renderColorBars(140, 100);
    expect([...a.data]).toEqual([...b.data]);
    expect(a.bars).toHaveLength(7);
    expect(a.bars[5]).toEqual([192, 0, 0]);
    expect(a.data).toHaveLength(140 * 100 * 4);
    // First body pixel is the gray bar; endcap row splits black/white.
    expect([...a.data.slice(0, 4)]).toEqual([192, 192, 192, 255]);
    const lastRow = (100 - 1) * 140 * 4;
    expect([...a.data.slice(lastRow, lastRow + 4)]).toEqual([0, 0, 0, 255]);
    expect([...a.data.slice(lastRow + (140 - 1) * 4, lastRow + 140 * 4)]).toEqual([255, 255, 255, 255]);
  });
});

describe("scopes", () => {
  it("histograms count exact channel hits", () => {
    // 2×1: red + green.
    const data = new Uint8ClampedArray([255, 0, 0, 255, 0, 255, 0, 255]);
    const hist = computeHistogram(data, 2, 1);
    expect(hist.r[255]).toBe(1);
    expect(hist.r[0]).toBe(1);
    expect(hist.g[255]).toBe(1);
    expect(hist.b[0]).toBe(2);
    // Color bars: every channel totals w×h hits.
    const bars = renderColorBars(70, 20);
    const full = computeHistogram(bars.data, bars.width, bars.height);
    const total = bars.width * bars.height;
    expect(full.r.reduce((a, n) => a + n, 0)).toBe(total);
    expect(full.g.reduce((a, n) => a + n, 0)).toBe(total);
    expect(full.b.reduce((a, n) => a + n, 0)).toBe(total);
    expect(() => computeHistogram(new Uint8ClampedArray(3), 1, 1)).toThrow();
  });

  it("waveforms track luma floors and ceilings", () => {
    // Left black, right white.
    const data = new Uint8ClampedArray([0, 0, 0, 255, 255, 255, 255, 255]);
    const wave = computeWaveform(data, 2, 1, 2);
    expect(wave.min[0]).toBe(0);
    expect(wave.max[0]).toBe(0);
    expect(wave.min[1]).toBe(255);
    expect(wave.max[1]).toBe(255);
    // Gray bars: min ≤ max and mid-gray sits mid-scale.
    const bars = renderColorBars(140, 100);
    const full = computeWaveform(bars.data, bars.width, bars.height, 7);
    for (let c = 0; c < 7; c++) expect(full.min[c]).toBeLessThanOrEqual(full.max[c]);
    expect(luma8(192, 192, 192)).toBeCloseTo(192, 6);
  });

  it("vectorscopes center gray and rim primaries", () => {
    const gray = new Uint8ClampedArray([128, 128, 128, 255]);
    const size = 120;
    const centered = computeVectorscope(gray, 1, 1, size);
    const middle = Math.floor(size / 2);
    expect(centered.cells[middle * size + middle]).toBe(1);
    // Pure red has strong +V: lands below center (larger row).
    const red = new Uint8ClampedArray([255, 0, 0, 255]);
    const scoped = computeVectorscope(red, 1, 1, size);
    let hot = 0;
    for (let i = 1; i < scoped.cells.length; i++) if (scoped.cells[i] > scoped.cells[hot]) hot = i;
    const row = Math.floor(hot / size);
    expect(row).toBeGreaterThan(middle);
    // Blue pushes −V: lands above center.
    const blue = new Uint8ClampedArray([0, 0, 255, 255]);
    const scopedBlue = computeVectorscope(blue, 1, 1, size);
    let hotBlue = 0;
    for (let i = 1; i < scopedBlue.cells.length; i++) if (scopedBlue.cells[i] > scopedBlue.cells[hotBlue]) hotBlue = i;
    expect(Math.floor(hotBlue / size)).toBeLessThan(middle);
  });
});
