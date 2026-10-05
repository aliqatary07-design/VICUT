/**
 * Mission 17 — renderer-level effect stack. Pure + zero-dep.
 *
 * The stack is ordered (array order = application order, deterministic) and
 * extensible: each `EffectType` has a range, a default, slider bounds, and
 * optional extras declared in `EFFECT_DEFS`, so adding a type is one table
 * row plus a kernel in `fx-pipeline.ts`. `toCssFilter` keeps feeding the
 * legacy fast paths (storyboard animatic); real pixels always go through
 * the pipeline, which also honors per-effect opacity + masks.
 */
import { generateId } from "./project.ts";
import { isKnownLutPreset, validateLutData } from "./lut.ts";
import {
  EditorValidationError,
  isValidBlendMode,
  type BlendMode,
  type Clip,
  type CurvePoint,
  type Effect,
  type EffectMask,
  type EffectType,
} from "./types.ts";

export { isValidBlendMode };
export type { BlendMode };

export type EffectCategory = "blur" | "color" | "grade" | "stylize" | "keying";

export const EFFECT_CATEGORIES: readonly EffectCategory[] = [
  "blur",
  "color",
  "grade",
  "stylize",
  "keying",
];

export const EFFECT_TYPES: readonly EffectType[] = [
  "blur",
  "brightness",
  "contrast",
  "grayscale",
  "saturate",
  "sharpen",
  "exposure",
  "temperature",
  "tint",
  "vignette",
  "grain",
  "chroma",
  "hsl",
  "curves",
  "wheels",
  "lut",
];

export const BLEND_MODES: readonly BlendMode[] = [
  "normal",
  "multiply",
  "screen",
  "overlay",
  "darken",
  "lighten",
  "difference",
];

export interface EffectDef {
  range: readonly [number, number];
  default: number;
  slider: readonly [number, number, number];
  /** Human-readable primary control label (for UI). */
  label: string;
  /** Category for grouping in the UI. */
  category: EffectCategory;
}

/**
 * One row per effect. Amount semantics:
 * blur px · brightness/contrast/saturate × · grayscale 0..1 · sharpen 0..2 ·
 * exposure stops −3..+3 · temperature −1..+1 · tint strength 0..1 · vignette
 * 0..1 · grain 0..1 · chroma threshold 0..1 · hsl hue −180..180° ·
 * curves/wheels/lut intensity 0..1 (0 = bypass, the grade lives in params).
 */
export const EFFECT_DEFS: Record<EffectType, EffectDef> = {
  blur: { range: [0, 50], default: 0, slider: [0, 50, 0.5], label: "Blur px", category: "blur" },
  brightness: { range: [0, 2], default: 1, slider: [0, 2, 0.05], label: "Brightness", category: "color" },
  contrast: { range: [0, 2], default: 1, slider: [0, 2, 0.05], label: "Contrast", category: "color" },
  grayscale: { range: [0, 1], default: 0, slider: [0, 1, 0.05], label: "Grayscale", category: "color" },
  saturate: { range: [0, 2], default: 1, slider: [0, 2, 0.05], label: "Saturation", category: "color" },
  sharpen: { range: [0, 2], default: 0, slider: [0, 2, 0.05], label: "Sharpen", category: "stylize" },
  exposure: { range: [-3, 3], default: 0, slider: [-3, 3, 0.1], label: "Exposure stops", category: "color" },
  temperature: { range: [-1, 1], default: 0, slider: [-1, 1, 0.05], label: "Temperature", category: "color" },
  tint: { range: [0, 1], default: 0, slider: [0, 1, 0.05], label: "Tint strength", category: "stylize" },
  vignette: { range: [0, 1], default: 0, slider: [0, 1, 0.05], label: "Vignette", category: "stylize" },
  grain: { range: [0, 1], default: 0, slider: [0, 1, 0.05], label: "Grain", category: "stylize" },
  chroma: { range: [0, 1], default: 0.4, slider: [0, 1, 0.05], label: "Key threshold", category: "keying" },
  hsl: { range: [-180, 180], default: 0, slider: [-180, 180, 1], label: "Hue shift°", category: "grade" },
  curves: { range: [0, 1], default: 0, slider: [0, 1, 0.05], label: "Curves intensity", category: "grade" },
  wheels: { range: [0, 1], default: 0, slider: [0, 1, 0.05], label: "Wheels intensity", category: "grade" },
  lut: { range: [0, 1], default: 0, slider: [0, 1, 0.05], label: "LUT intensity", category: "grade" },
};

export const EFFECT_DEFAULTS: Record<EffectType, number> = {
  blur: 0,
  brightness: 1,
  contrast: 1,
  grayscale: 0,
  saturate: 1,
  sharpen: 0,
  exposure: 0,
  temperature: 0,
  tint: 0,
  vignette: 0,
  grain: 0,
  chroma: 0.4,
  hsl: 0,
  curves: 0,
  wheels: 0,
  lut: 0,
};

/** Slider bounds for UI (min, max, step). */
export const EFFECT_SLIDERS: Record<EffectType, readonly [number, number, number]> = {
  blur: [0, 50, 0.5],
  brightness: [0, 2, 0.05],
  contrast: [0, 2, 0.05],
  grayscale: [0, 1, 0.05],
  saturate: [0, 2, 0.05],
  sharpen: [0, 2, 0.05],
  exposure: [-3, 3, 0.1],
  temperature: [-1, 1, 0.05],
  tint: [0, 1, 0.05],
  vignette: [0, 1, 0.05],
  grain: [0, 1, 0.05],
  chroma: [0, 1, 0.05],
  hsl: [-180, 180, 1],
  curves: [0, 1, 0.05],
  wheels: [0, 1, 0.05],
  lut: [0, 1, 0.05],
};

export const DEFAULT_TINT_COLOR = "#00ffcc";
export const DEFAULT_CHROMA_COLOR = "#00ff00";
export const DEFAULT_CHROMA_SMOOTH = 0.15;

const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;

export function validateHexColor(color: unknown): void {
  if (typeof color !== "string" || !HEX_COLOR.test(color)) {
    throw new EditorValidationError("INVALID_EFFECT", `effect color must be #rrggbb, got ${String(color)}`);
  }
}

export function validateEffectAmount(type: EffectType, amount: number): void {
  const def = EFFECT_DEFS[type];
  if (!def) throw new EditorValidationError("INVALID_EFFECT", `unknown effect: ${type}`);
  const [min, max] = def.range;
  if (!Number.isFinite(amount) || amount < min || amount > max) {
    throw new EditorValidationError("INVALID_EFFECT", `${type} must be ${min}..${max}`);
  }
}

export function validateEffectOpacity(opacity: number): void {
  if (!Number.isFinite(opacity) || opacity < 0 || opacity > 1) {
    throw new EditorValidationError("INVALID_EFFECT", `effect opacity must be 0..1, got ${opacity}`);
  }
}

export function validateEffectMask(mask: EffectMask): void {
  if (!mask || typeof mask !== "object" || Array.isArray(mask)) {
    throw new EditorValidationError("INVALID_EFFECT", "effect mask must be an object");
  }
  if (mask.kind !== "rect" && mask.kind !== "ellipse") {
    throw new EditorValidationError("INVALID_EFFECT", `unknown mask kind: ${String((mask as { kind?: unknown }).kind)}`);
  }
  for (const field of ["x", "y", "w", "h", "feather"] as const) {
    const v = mask[field];
    if (typeof v !== "number" || !Number.isFinite(v) || v < 0 || v > 1) {
      throw new EditorValidationError("INVALID_EFFECT", `mask ${field} must be 0..1`);
    }
  }
  if (mask.w <= 0 || mask.h <= 0) {
    throw new EditorValidationError("INVALID_EFFECT", "mask w/h must be > 0");
  }
  if (mask.invert !== undefined && typeof mask.invert !== "boolean") {
    throw new EditorValidationError("INVALID_EFFECT", "mask invert must be a boolean");
  }
}

export function validateEffectParams(type: EffectType, params: NonNullable<Effect["params"]>): void {
  if (!params || typeof params !== "object" || Array.isArray(params)) {
    throw new EditorValidationError("INVALID_EFFECT", "effect params must be an object");
  }
  if (params.color !== undefined) validateHexColor(params.color);
  if (params.smooth !== undefined) {
    if (!Number.isFinite(params.smooth) || params.smooth < 0 || params.smooth > 0.5) {
      throw new EditorValidationError("INVALID_EFFECT", "chroma smooth must be 0..0.5");
    }
  }
  if (params.saturation !== undefined) {
    if (type !== "hsl" || !Number.isFinite(params.saturation) || params.saturation < -1 || params.saturation > 1) {
      throw new EditorValidationError("INVALID_EFFECT", "hsl saturation shift must be -1..1");
    }
  }
  if (params.lightness !== undefined) {
    if (type !== "hsl" || !Number.isFinite(params.lightness) || params.lightness < -1 || params.lightness > 1) {
      throw new EditorValidationError("INVALID_EFFECT", "hsl lightness shift must be -1..1");
    }
  }
  if (params.curve !== undefined) {
    if (type !== "curves") {
      throw new EditorValidationError("INVALID_EFFECT", "curve maps are only valid for curves");
    }
    validateCurveMap(params.curve);
  }
  if (params.wheels !== undefined) {
    if (type !== "wheels") {
      throw new EditorValidationError("INVALID_EFFECT", "wheels are only valid for wheels");
    }
    validateWheels(params.wheels);
  }
  if (params.lutPreset !== undefined) {
    if (type !== "lut" || !isKnownLutPreset(params.lutPreset)) {
      throw new EditorValidationError("INVALID_EFFECT", `unknown LUT preset: ${String(params.lutPreset)}`);
    }
  }
  if (params.lut !== undefined) {
    if (type !== "lut") {
      throw new EditorValidationError("INVALID_EFFECT", "inline LUT tables are only valid for lut");
    }
    validateLutData(params.lut);
  }
}

function validateCurvePoints(points: CurvePoint[], channel: string): void {
  if (!Array.isArray(points) || points.length < 2 || points.length > 64) {
    throw new EditorValidationError(
      "INVALID_EFFECT",
      `curves ${channel} needs 2..64 points`,
    );
  }
  let prev = -Infinity;
  for (const point of points) {
    if (
      !point ||
      typeof point !== "object" ||
      !Number.isFinite(point.x) ||
      !Number.isFinite(point.y) ||
      point.x < 0 ||
      point.x > 1 ||
      point.y < 0 ||
      point.y > 1
    ) {
      throw new EditorValidationError(
        "INVALID_EFFECT",
        `curves ${channel} points must be {x,y} in 0..1`,
      );
    }
    if (!(point.x > prev)) {
      throw new EditorValidationError(
        "INVALID_EFFECT",
        `curves ${channel} x must strictly increase`,
      );
    }
    prev = point.x;
  }
}

function validateCurveMap(curve: NonNullable<NonNullable<Effect["params"]>["curve"]>): void {
  if (!curve || typeof curve !== "object" || Array.isArray(curve)) {
    throw new EditorValidationError("INVALID_EFFECT", "curves map must be an object");
  }
  const channels = ["master", "r", "g", "b"] as const;
  if (!channels.some((c) => curve[c] !== undefined)) {
    throw new EditorValidationError("INVALID_EFFECT", "curves map needs at least one channel");
  }
  for (const channel of channels) {
    const points = curve[channel];
    if (points !== undefined) validateCurvePoints(points, channel);
  }
}

function validateWheelTriple(value: unknown, name: string): void {
  if (!Array.isArray(value) || value.length !== 3) {
    throw new EditorValidationError("INVALID_EFFECT", `wheels ${name} must be [r,g,b]`);
  }
  for (const v of value) {
    if (typeof v !== "number" || !Number.isFinite(v) || v < -1 || v > 1) {
      throw new EditorValidationError("INVALID_EFFECT", `wheels ${name} values must be -1..1`);
    }
  }
}

function validateWheels(wheels: NonNullable<NonNullable<Effect["params"]>["wheels"]>): void {
  if (!wheels || typeof wheels !== "object" || Array.isArray(wheels)) {
    throw new EditorValidationError("INVALID_EFFECT", "wheels must be an object");
  }
  if (wheels.lift === undefined && wheels.gamma === undefined && wheels.gain === undefined) {
    throw new EditorValidationError("INVALID_EFFECT", "wheels need at least one of lift/gamma/gain");
  }
  if (wheels.lift !== undefined) validateWheelTriple(wheels.lift, "lift");
  if (wheels.gamma !== undefined) validateWheelTriple(wheels.gamma, "gamma");
  if (wheels.gain !== undefined) validateWheelTriple(wheels.gain, "gain");
}

/** Full entry validation (also called from project field checks). */
export function assertValidEffectEntry(effect: Effect): void {
  if (!effect || typeof effect !== "object") {
    throw new EditorValidationError("INVALID_EFFECT", "invalid effect entry");
  }
  if (typeof effect.id !== "string" || !effect.id.trim()) {
    throw new EditorValidationError("INVALID_EFFECT", "effect id must be non-empty");
  }
  validateEffectAmount(effect.type, effect.amount);
  if (effect.opacity !== undefined) validateEffectOpacity(effect.opacity);
  if (effect.mask !== undefined) validateEffectMask(effect.mask);
  if (effect.params !== undefined) validateEffectParams(effect.type, effect.params);
}

export function getEffects(clip: Clip): Effect[] {
  return [...(clip.effects ?? [])];
}

export function defaultParamsFor(type: EffectType): NonNullable<Effect["params"]> | undefined {
  if (type === "tint") return { color: DEFAULT_TINT_COLOR };
  if (type === "chroma") return { color: DEFAULT_CHROMA_COLOR, smooth: DEFAULT_CHROMA_SMOOTH };
  // Identity-but-editable grades: a fresh curves/wheels entry renders
  // byte-identically until the user shapes it (amount 0 bypasses anyway).
  if (type === "curves") {
    const diagonal = [
      { x: 0, y: 0 },
      { x: 1, y: 1 },
    ];
    return { curve: { master: diagonal } };
  }
  if (type === "wheels") {
    return { wheels: { lift: [0, 0, 0], gamma: [0, 0, 0], gain: [0, 0, 0] } };
  }
  return undefined;
}

export function addEffect(
  clip: Clip,
  type: EffectType,
  amount?: number,
  params?: NonNullable<Effect["params"]>,
): Clip {
  const value = amount ?? EFFECT_DEFAULTS[type];
  validateEffectAmount(type, value);
  const merged = { ...(defaultParamsFor(type) ?? {}), ...(params ?? {}) };
  if (Object.keys(merged).length > 0) validateEffectParams(type, merged);
  const effect: Effect = {
    id: generateId("fx"),
    type,
    amount: value,
    ...(Object.keys(merged).length > 0 ? { params: merged } : {}),
  };
  return { ...clip, effects: [...getEffects(clip), effect] };
}

export function updateEffectAmount(clip: Clip, effectId: string, amount: number): Clip {
  const effects = getEffects(clip);
  const found = effects.find((e) => e.id === effectId);
  if (!found) {
    throw new EditorValidationError("INVALID_EFFECT", `effect not found: ${effectId}`, {
      effectId,
    });
  }
  validateEffectAmount(found.type, amount);
  return { ...clip, effects: effects.map((e) => (e.id === effectId ? { ...e, amount } : e)) };
}

export interface EffectPatch {
  amount?: number;
  opacity?: number;
  /** Replace the mask, or `null` to clear it. */
  mask?: EffectMask | null;
  /** Merged over existing params (shallow); `color`/`smooth` may be set. */
  params?: NonNullable<Effect["params"]>;
  /** Clear params entirely. */
  clearParams?: boolean;
}

/** Generic patch for opacity / mask / extras (journaled as one edit). */
export function patchEffect(clip: Clip, effectId: string, patch: EffectPatch): Clip {
  const effects = getEffects(clip);
  const found = effects.find((e) => e.id === effectId);
  if (!found) {
    throw new EditorValidationError("INVALID_EFFECT", `effect not found: ${effectId}`, {
      effectId,
    });
  }
  let next: Effect = { ...found };
  if (patch.amount !== undefined) {
    validateEffectAmount(found.type, patch.amount);
    next = { ...next, amount: patch.amount };
  }
  if (patch.opacity !== undefined) {
    validateEffectOpacity(patch.opacity);
    next = { ...next, opacity: patch.opacity };
  }
  if (patch.mask !== undefined) {
    if (patch.mask === null) {
      const { mask: _dropped, ...rest } = next;
      void _dropped;
      next = rest;
    } else {
      validateEffectMask(patch.mask);
      next = { ...next, mask: { ...patch.mask } };
    }
  }
  if (patch.clearParams === true) {
    const { params: _dropped, ...rest } = next;
    void _dropped;
    next = rest;
  } else if (patch.params !== undefined) {
    const merged = { ...(next.params ?? {}), ...patch.params };
    validateEffectParams(found.type, merged);
    next = { ...next, params: merged };
  }
  return { ...clip, effects: effects.map((e) => (e.id === effectId ? next : e)) };
}

export function removeEffect(clip: Clip, effectId: string): Clip {
  const effects = getEffects(clip);
  if (!effects.some((e) => e.id === effectId)) {
    throw new EditorValidationError("INVALID_EFFECT", `effect not found: ${effectId}`, {
      effectId,
    });
  }
  return { ...clip, effects: effects.filter((e) => e.id !== effectId) };
}

export function replaceClipEffects(clip: Clip, effects: Effect[]): Clip {
  return { ...clip, effects };
}

/** CSS filter string for the legacy five; "none" when nothing is active. */
export function toCssFilter(effects?: Effect[]): string {
  const parts: string[] = [];
  for (const effect of effects ?? []) {
    const def = EFFECT_DEFAULTS[effect.type];
    if (effect.amount === def) continue;
    switch (effect.type) {
      case "blur":
        parts.push(`blur(${effect.amount}px)`);
        break;
      case "brightness":
        parts.push(`brightness(${effect.amount})`);
        break;
      case "contrast":
        parts.push(`contrast(${effect.amount})`);
        break;
      case "grayscale":
        parts.push(`grayscale(${effect.amount})`);
        break;
      case "saturate":
        parts.push(`saturate(${effect.amount})`);
        break;
      default:
        break;
    }
  }
  return parts.length > 0 ? parts.join(" ") : "none";
}
