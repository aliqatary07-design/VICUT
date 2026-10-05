/**
 * Mission 17 — renderer-level pixel pipeline. Pure + zero-dep + DOM-free.
 *
 * The single source of truth for effect pixels, shared by preview (canvas
 * slow path), the frame renderer, and MP4 export: same inputs always yield
 * the same bytes. Operates on raw RGBA in Float32 (one quantize at the
 * end), effects applied in stack order, each optionally scoped by a mask
 * and scaled by effect opacity. Grain is seeded (clip + source time), so
 * animated grain is stable across preview and export.
 *
 * Mission 19 — professional color lives here too (HSL / curves / wheels /
 * 3D LUT): data-driven grades (curves/wheels/lut) take `amount` as grade
 * intensity (0 = bypass, the grade lives in params), while `hsl` takes hue
 * degrees as `amount`. LUT/scopes helpers live in `lut.ts`/`scopes.ts`.
 *
 * Non-goals: no AI-assisted grading; blur runs on straight
 * (non-premultiplied) alpha — correct for opaque layers, noted for
 * keyed+blurred edges.
 */
import { EFFECT_DEFAULTS } from "./effects.ts";
import { presetLut, sampleLut } from "./lut.ts";
import type { CurvePoint, Effect, EffectMask } from "./types.ts";

// ---------------------------------------------------------------------------
// Deterministic RNG + hashing
// ---------------------------------------------------------------------------

/** FNV-1a 32-bit (stable across runs and platforms). */
export function hashSeed(input: string): number {
  let hash = 0x811c9dc5;
  for (let i = 0; i < input.length; i++) {
    hash ^= input.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return hash >>> 0;
}

/** Mulberry32 — small, fast, deterministic float stream in [0, 1). */
export function mulberry32(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** Grain seed shared by preview and export: clip + source-media time. */
export function grainSeedFor(clipId: string, sourceTicks: number): number {
  return hashSeed(`${clipId}:${Math.round(sourceTicks)}`);
}

// ---------------------------------------------------------------------------
// Small math helpers
// ---------------------------------------------------------------------------

function smoothstep(edge0: number, edge1: number, x: number): number {
  if (edge1 <= edge0) return x < edge0 ? 0 : 1;
  const t = Math.min(1, Math.max(0, (x - edge0) / (edge1 - edge0)));
  return t * t * (3 - 2 * t);
}

export function parseHexColor(color: string): [number, number, number] {
  const m = /^#([0-9a-fA-F]{6})$/.exec(color);
  if (!m) throw new Error(`bad hex color: ${color}`);
  const hex = m[1];
  return [
    Number.parseInt(hex.slice(0, 2), 16),
    Number.parseInt(hex.slice(2, 4), 16),
    Number.parseInt(hex.slice(4, 6), 16),
  ];
}

/** Rec.709 luma (matches the CSS saturate matrix weights). */
export function luma709(r: number, g: number, b: number): number {
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

// ---------------------------------------------------------------------------
// Mission 19 — color helpers (shared only by the grade kernels below)
// ---------------------------------------------------------------------------

/** RGB (0..255) → HSL (h/s/l in 0..1). */
export function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const mx = Math.max(rn, gn, bn);
  const mn = Math.min(rn, gn, bn);
  const l = (mx + mn) / 2;
  if (mx === mn) return [0, 0, l];
  const d = mx - mn;
  const s = l > 0.5 ? d / (2 - mx - mn) : d / (mx + mn);
  let h = 0;
  if (mx === rn) h = ((gn - bn) / d + (gn < bn ? 6 : 0)) / 6;
  else if (mx === gn) h = ((bn - rn) / d + 2) / 6;
  else h = ((rn - gn) / d + 4) / 6;
  return [h, s, l];
}

function hueRamp(p: number, q: number, t: number): number {
  const tt = ((t % 1) + 1) % 1;
  if (tt < 1 / 6) return p + (q - p) * 6 * tt;
  if (tt < 1 / 2) return q;
  if (tt < 2 / 3) return p + (q - p) * (2 / 3 - tt) * 6;
  return p;
}

/** HSL (0..1) → RGB (0..255). */
export function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  if (s <= 0) {
    const v = l * 255;
    return [v, v, v];
  }
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s;
  const p = 2 * l - q;
  return [hueRamp(p, q, h + 1 / 3) * 255, hueRamp(p, q, h) * 255, hueRamp(p, q, h - 1 / 3) * 255];
}

/**
 * Bake curve points into a 256-entry LUT (piecewise-linear, ends hold).
 * Empty/absent points yield null (channel untouched).
 */
export function buildCurveLut(points: CurvePoint[] | undefined): Float32Array | null {
  if (!points || points.length === 0) return null;
  const sorted = [...points].sort((a, b) => a.x - b.x);
  const lut = new Float32Array(256);
  let seg = 0;
  for (let i = 0; i < 256; i++) {
    const x = i / 255;
    while (seg < sorted.length - 2 && x > sorted[seg + 1].x) seg++;
    const a = sorted[seg];
    const b = sorted[Math.min(sorted.length - 1, seg + 1)];
    const span = b.x - a.x;
    const t = span <= 0 ? 0 : Math.min(1, Math.max(0, (x - a.x) / span));
    lut[i] = (a.y + (b.y - a.y) * t) * 255;
  }
  return lut;
}

// ---------------------------------------------------------------------------
// Masks (analytic coverage, deterministic)
// ---------------------------------------------------------------------------

/**
 * Mask coverage 0..1 at pixel (x, y) of a w×h layer. Fractions of the layer
 * box; feather is edge softness as a fraction of the smaller layer edge.
 */
export function maskCoverage(mask: EffectMask, x: number, y: number, w: number, h: number): number {
  const u = (x + 0.5) / Math.max(1, w);
  const v = (y + 0.5) / Math.max(1, h);
  const featherPx = Math.max(0, mask.feather) * Math.min(Math.max(1, w), Math.max(1, h));
  let outside: number;
  if (mask.kind === "rect") {
    const x0 = mask.x;
    const x1 = mask.x + mask.w;
    const y0 = mask.y;
    const y1 = mask.y + mask.h;
    const dx = Math.max(x0 - u, 0, u - x1) * w;
    const dy = Math.max(y0 - v, 0, v - y1) * h;
    outside = Math.hypot(dx, dy);
  } else {
    const cx = mask.x + mask.w / 2;
    const cy = mask.y + mask.h / 2;
    const rx = Math.max(1e-9, (mask.w / 2) * w);
    const ry = Math.max(1e-9, (mask.h / 2) * h);
    const r = Math.hypot((u - cx) * w / rx, (v - cy) * h / ry);
    outside = Math.max(0, r - 1) * Math.min(rx, ry);
  }
  const coverage = featherPx <= 0 ? (outside <= 0 ? 1 : 0) : 1 - smoothstep(0, featherPx, outside);
  return mask.invert === true ? 1 - coverage : coverage;
}

// ---------------------------------------------------------------------------
// Kernels (each reads `src`, writes `dst`; both Float32 RGBA)
// ---------------------------------------------------------------------------

type Kernel = (
  src: Float32Array,
  dst: Float32Array,
  w: number,
  h: number,
  effect: Effect,
  rng: () => number,
) => void;

function gaussianKernel1D(sigma: number): number[] {
  // Radius capped: beyond ~32 taps the visual difference is negligible while
  // cost grows quadratically (software renderer; documented approximation).
  const radius = Math.min(32, Math.max(1, Math.ceil(sigma * 3)));
  const weights: number[] = [];
  let sum = 0;
  for (let i = -radius; i <= radius; i++) {
    const wgt = Math.exp(-(i * i) / (2 * sigma * sigma));
    weights.push(wgt);
    sum += wgt;
  }
  return weights.map((wgt) => wgt / sum);
}

function blurFloat(
  src: Float32Array,
  dst: Float32Array,
  w: number,
  h: number,
  sigma: number,
  tmp: Float32Array,
): void {
  const kernel = gaussianKernel1D(Math.max(0.3, sigma));
  const radius = (kernel.length - 1) / 2;
  // Horizontal pass (clamp-to-edge, RGBA straight).
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      let r = 0;
      let g = 0;
      let b = 0;
      let a = 0;
      for (let k = -radius; k <= radius; k++) {
        const sx = Math.min(w - 1, Math.max(0, x + k));
        const o = (y * w + sx) * 4;
        const wgt = kernel[k + radius];
        r += src[o] * wgt;
        g += src[o + 1] * wgt;
        b += src[o + 2] * wgt;
        a += src[o + 3] * wgt;
      }
      const o = (y * w + x) * 4;
      tmp[o] = r;
      tmp[o + 1] = g;
      tmp[o + 2] = b;
      tmp[o + 3] = a;
    }
  }
  // Vertical pass.
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      let r = 0;
      let g = 0;
      let b = 0;
      let a = 0;
      for (let k = -radius; k <= radius; k++) {
        const sy = Math.min(h - 1, Math.max(0, y + k));
        const o = (sy * w + x) * 4;
        const wgt = kernel[k + radius];
        r += tmp[o] * wgt;
        g += tmp[o + 1] * wgt;
        b += tmp[o + 2] * wgt;
        a += tmp[o + 3] * wgt;
      }
      const o = (y * w + x) * 4;
      dst[o] = r;
      dst[o + 1] = g;
      dst[o + 2] = b;
      dst[o + 3] = a;
    }
  }
}

const kernels: Record<string, Kernel> = {
  brightness: (src, dst, _w, _h, effect) => {
    const b = effect.amount;
    for (let i = 0; i < src.length; i += 4) {
      dst[i] = src[i] * b;
      dst[i + 1] = src[i + 1] * b;
      dst[i + 2] = src[i + 2] * b;
      dst[i + 3] = src[i + 3];
    }
  },
  contrast: (src, dst, _w, _h, effect) => {
    const c = effect.amount;
    for (let i = 0; i < src.length; i += 4) {
      dst[i] = (src[i] - 128) * c + 128;
      dst[i + 1] = (src[i + 1] - 128) * c + 128;
      dst[i + 2] = (src[i + 2] - 128) * c + 128;
      dst[i + 3] = src[i + 3];
    }
  },
  saturate: (src, dst, _w, _h, effect) => {
    // Exact CSS/SVG saturate matrix weights.
    const s = effect.amount;
    const m00 = 0.213 + 0.787 * s;
    const m01 = 0.715 - 0.715 * s;
    const m02 = 0.072 - 0.072 * s;
    const m10 = 0.213 - 0.213 * s;
    const m11 = 0.715 + 0.285 * s;
    const m12 = 0.072 - 0.072 * s;
    const m20 = 0.213 - 0.213 * s;
    const m21 = 0.715 - 0.715 * s;
    const m22 = 0.072 + 0.928 * s;
    for (let i = 0; i < src.length; i += 4) {
      const r = src[i];
      const g = src[i + 1];
      const b = src[i + 2];
      dst[i] = m00 * r + m01 * g + m02 * b;
      dst[i + 1] = m10 * r + m11 * g + m12 * b;
      dst[i + 2] = m20 * r + m21 * g + m22 * b;
      dst[i + 3] = src[i + 3];
    }
  },
  grayscale: (src, dst, w, h, effect, rng) => {
    // Identical to saturate(1 − amount): linear, same code path.
    kernels["saturate"]?.(src, dst, w, h, { ...effect, amount: 1 - effect.amount }, rng);
  },
  exposure: (src, dst, _w, _h, effect) => {
    const mult = 2 ** effect.amount;
    for (let i = 0; i < src.length; i += 4) {
      dst[i] = src[i] * mult;
      dst[i + 1] = src[i + 1] * mult;
      dst[i + 2] = src[i + 2] * mult;
      dst[i + 3] = src[i + 3];
    }
  },
  temperature: (src, dst, _w, _h, effect) => {
    const t = effect.amount;
    const rm = 1 + 0.3 * t;
    const bm = 1 - 0.3 * t;
    for (let i = 0; i < src.length; i += 4) {
      dst[i] = src[i] * rm;
      dst[i + 1] = src[i + 1];
      dst[i + 2] = src[i + 2] * bm;
      dst[i + 3] = src[i + 3];
    }
  },
  tint: (src, dst, _w, _h, effect) => {
    const [cr, cg, cb] = parseHexColor(effect.params?.color ?? "#00ffcc");
    const a = effect.amount;
    for (let i = 0; i < src.length; i += 4) {
      dst[i] = src[i] + (cr - src[i]) * a;
      dst[i + 1] = src[i + 1] + (cg - src[i + 1]) * a;
      dst[i + 2] = src[i + 2] + (cb - src[i + 2]) * a;
      dst[i + 3] = src[i + 3];
    }
  },
  vignette: (src, dst, w, h, effect) => {
    const a = effect.amount;
    const hw = Math.max(1, w) / 2;
    const hh = Math.max(1, h) / 2;
    const diag = Math.hypot(hw, hh);
    for (let y = 0; y < h; y++) {
      for (let x = 0; x < w; x++) {
        const d = Math.hypot(x + 0.5 - hw, y + 0.5 - hh) / diag;
        const falloff = smoothstep(0.3, 1, d);
        const f = 1 - a * falloff;
        const o = (y * w + x) * 4;
        dst[o] = src[o] * f;
        dst[o + 1] = src[o + 1] * f;
        dst[o + 2] = src[o + 2] * f;
        dst[o + 3] = src[o + 3];
      }
    }
  },
  blur: (src, dst, w, h, effect) => {
    blurFloat(src, dst, w, h, effect.amount, new Float32Array(src.length));
  },
  sharpen: (src, dst, w, h, effect) => {
    const tmp = new Float32Array(src.length);
    blurFloat(src, tmp, w, h, 1, new Float32Array(src.length));
    const s = effect.amount;
    for (let i = 0; i < src.length; i += 4) {
      dst[i] = src[i] + s * (src[i] - tmp[i]);
      dst[i + 1] = src[i + 1] + s * (src[i + 1] - tmp[i + 1]);
      dst[i + 2] = src[i + 2] + s * (src[i + 2] - tmp[i + 2]);
      dst[i + 3] = src[i + 3];
    }
  },
  grain: (src, dst, _w, _h, effect, rng) => {
    const amp = effect.amount * 36;
    for (let i = 0; i < src.length; i += 4) {
      const n = (rng() * 2 - 1) * amp;
      dst[i] = src[i] + n;
      dst[i + 1] = src[i + 1] + n;
      dst[i + 2] = src[i + 2] + n;
      dst[i + 3] = src[i + 3];
    }
  },
  chroma: (src, dst, _w, _h, effect) => {
    if (effect.amount <= 0) {
      dst.set(src);
      return;
    }
    const [kr, kg, kb] = parseHexColor(effect.params?.color ?? "#00ff00");
    const t = effect.amount / 1.0;
    const s = effect.params?.smooth ?? 0.15;
    // Distance normalized like a unit RGB cube diagonal.
    for (let i = 0; i < src.length; i += 4) {
      const d =
        Math.hypot(src[i] - kr, src[i + 1] - kg, src[i + 2] - kb) / 441.673;
      const keyed = 1 - smoothstep(Math.max(0, t - s), Math.min(1, t + s), d);
      // Fixed despill: pull green toward its neighbors on keyed pixels.
      const spill = Math.min(src[i + 1], Math.max(src[i], src[i + 2]));
      dst[i] = src[i];
      dst[i + 1] = src[i + 1] + (spill - src[i + 1]) * keyed;
      dst[i + 2] = src[i + 2];
      dst[i + 3] = src[i + 3] * (1 - keyed);
    }
  },
  hsl: (src, dst, _w, _h, effect) => {
    // amount is hue rotation in degrees; saturation/lightness ride params.
    const hueShift = effect.amount / 360;
    const satShift = effect.params?.saturation ?? 0;
    const lightShift = effect.params?.lightness ?? 0;
    for (let i = 0; i < src.length; i += 4) {
      const [h, s, l] = rgbToHsl(src[i], src[i + 1], src[i + 2]);
      const [r, g, b] = hslToRgb(
        h + hueShift,
        Math.min(1, Math.max(0, s + satShift)),
        Math.min(1, Math.max(0, l + lightShift)),
      );
      dst[i] = r;
      dst[i + 1] = g;
      dst[i + 2] = b;
      dst[i + 3] = src[i + 3];
    }
  },
  curves: (src, dst, _w, _h, effect) => {
    // amount is grade intensity (0 = bypass); the shape lives in params.
    const curve = effect.params?.curve;
    const master = buildCurveLut(curve?.master);
    const rl = buildCurveLut(curve?.r);
    const gl = buildCurveLut(curve?.g);
    const bl = buildCurveLut(curve?.b);
    const mix = Math.min(1, Math.max(0, effect.amount));
    const grade = (v: number, lut: Float32Array | null): number => {
      if (!lut) return v;
      return lut[Math.min(255, Math.max(0, Math.round(v)))];
    };
    for (let i = 0; i < src.length; i += 4) {
      for (let c = 0; c < 3; c++) {
        const channelLut = c === 0 ? rl : c === 1 ? gl : bl;
        let v = grade(src[i + c], master);
        v = grade(v, channelLut);
        dst[i + c] = src[i + c] + (v - src[i + c]) * mix;
      }
      dst[i + 3] = src[i + 3];
    }
  },
  wheels: (src, dst, _w, _h, effect) => {
    // Lift/gamma/gain per channel (−1..1 each); amount scales the grade.
    const w = effect.params?.wheels;
    const lift = w?.lift ?? [0, 0, 0];
    const gamma = w?.gamma ?? [0, 0, 0];
    const gain = w?.gain ?? [0, 0, 0];
    const mix = Math.min(1, Math.max(0, effect.amount));
    for (let i = 0; i < src.length; i += 4) {
      for (let c = 0; c < 3; c++) {
        let v = (src[i + c] / 255) * (1 + gain[c]);
        v = Math.pow(Math.max(0, v), 1 / Math.max(1e-3, 1 + gamma[c]));
        v = v + lift[c] * (1 - v);
        const graded = v * 255;
        dst[i + c] = src[i + c] + (graded - src[i + c]) * mix;
      }
      dst[i + 3] = src[i + 3];
    }
  },
  lut: (src, dst, _w, _h, effect) => {
    // Inline table wins, then the named preset, then identity. Amount
    // scales the grade (0 = bypass).
    const inline = effect.params?.lut;
    const lut = inline ?? presetLut(effect.params?.lutPreset ?? "identity");
    const mix = Math.min(1, Math.max(0, effect.amount));
    for (let i = 0; i < src.length; i += 4) {
      const [r, g, b] = sampleLut(
        lut,
        src[i] / 255,
        src[i + 1] / 255,
        src[i + 2] / 255,
      );
      dst[i] = src[i] + (r * 255 - src[i]) * mix;
      dst[i + 1] = src[i + 1] + (g * 255 - src[i + 1]) * mix;
      dst[i + 2] = src[i + 2] + (b * 255 - src[i + 2]) * mix;
      dst[i + 3] = src[i + 3];
    }
  },
};

/** True when the entry is a no-op (skipped byte-identically). */
export function isIdentityEffect(effect: Effect): boolean {
  // Chroma keys by threshold: 0 (or less) means "key nothing".
  if (effect.type === "chroma") return effect.amount <= 0;
  if (effect.type === "hsl") {
    // Hue 0 alone is not enough: saturation/lightness shifts grade alone.
    return (
      effect.amount === 0 &&
      (effect.params?.saturation ?? 0) === 0 &&
      (effect.params?.lightness ?? 0) === 0
    );
  }
  // Data-driven grades (curves/wheels/lut) take amount as intensity:
  // 0 bypasses even when params are set (documented fast path).
  return effect.amount === EFFECT_DEFAULTS[effect.type];
}

export interface FxRunOptions {
  /** Seed for grain (preview and export derive it identically). */
  seed: number;
}

export interface FxPixelInput {
  data: Uint8ClampedArray;
  width: number;
  height: number;
}

/**
 * Run the ordered effect stack over RGBA pixels. Deterministic: same bytes
 * + same stack + same seed → same bytes. Effects at default amounts are
 * skipped (byte-identical fast path).
 */
export function runFxPipeline(
  input: FxPixelInput,
  effects: Effect[],
  options: FxRunOptions,
): Uint8ClampedArray<ArrayBuffer> {
  const { data, width, height } = input;
  const active = effects.filter((e) => !isIdentityEffect(e));
  if (width <= 0 || height <= 0 || data.length === 0) {
    return new Uint8ClampedArray(new ArrayBuffer(0));
  }
  if (active.length === 0) {
    const copy = new Uint8ClampedArray(new ArrayBuffer(data.length));
    copy.set(data);
    return copy;
  }
  let src = new Float32Array(data);
  let dst = new Float32Array(data.length);
  const rng = mulberry32(options.seed);
  for (const effect of active) {
    const kernel = kernels[effect.type];
    if (!kernel) continue;
    kernel(src, dst, width, height, effect, rng);
    // Scope by effect opacity × mask coverage (alpha included).
    const opacity = effect.opacity ?? 1;
    if (opacity >= 1 && effect.mask === undefined) {
      const swap = src;
      src = dst;
      dst = swap;
      continue;
    }
    const mask = effect.mask;
    // Blend kernel output (dst) with the pre-effect pixels (src) into a
    // third buffer: unscoped regions keep the source byte-identically.
    const mixed = new Float32Array(src.length);
    for (let y = 0; y < height; y++) {
      for (let x = 0; x < width; x++) {
        const coverage = mask ? maskCoverage(mask, x, y, width, height) : 1;
        const strength = opacity * coverage;
        const o = (y * width + x) * 4;
        if (strength <= 0) {
          mixed[o] = src[o];
          mixed[o + 1] = src[o + 1];
          mixed[o + 2] = src[o + 2];
          mixed[o + 3] = src[o + 3];
          continue;
        }
        const s = Math.min(1, Math.max(0, strength));
        mixed[o] = src[o] + (dst[o] - src[o]) * s;
        mixed[o + 1] = src[o + 1] + (dst[o + 1] - src[o + 1]) * s;
        mixed[o + 2] = src[o + 2] + (dst[o + 2] - src[o + 2]) * s;
        mixed[o + 3] = src[o + 3] + (dst[o + 3] - src[o + 3]) * s;
      }
    }
    src = mixed;
  }
  const out = new Uint8ClampedArray(new ArrayBuffer(data.length));
  for (let i = 0; i < src.length; i++) {
    const v = src[i];
    out[i] = v < 0 ? 0 : v > 255 ? 255 : Math.round(v);
  }
  return out;
}
