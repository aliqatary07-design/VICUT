/**
 * Mission 19 — `.cube` LUT support. Pure + zero-dep + DOM-free.
 *
 * `LutData` is a 3D lattice (`size` per axis, `size^3 × 3` floats in 0..1,
 * red-fastest order per the Adobe `.cube` spec). Sampling is trilinear, so
 * an identity lattice reproduces every input bit-exactly (the identity
 * function interpolates exactly), which the identity tests pin.
 *
 * Presets are referenced by id (`params.lutPreset`) and generated on demand
 * so project JSON stays small; custom `.cube` imports store an inline table
 * (`params.lut`). The pipeline prefers the inline table, then the preset.
 */
import { EditorValidationError } from "./types.ts";

export interface LutData {
  size: number;
  /** `size^3 × 3` floats in 0..1, red-fastest (`r + size*(g + size*b)`). */
  table: number[];
  title?: string;
}

/** Hard cap for inline tables (64^3 × 3 floats ≈ 786k numbers). */
export const MAX_LUT_SIZE = 64;
export const MIN_LUT_SIZE = 2;

/** Identity lattice: output == input for every sample. */
export function identityLut(size: number): LutData {
  if (!Number.isInteger(size) || size < MIN_LUT_SIZE || size > MAX_LUT_SIZE) {
    throw new EditorValidationError(
      "INVALID_EFFECT",
      `LUT size must be an integer ${MIN_LUT_SIZE}..${MAX_LUT_SIZE}`,
    );
  }
  const table = new Array<number>(size * size * size * 3);
  let o = 0;
  for (let b = 0; b < size; b++) {
    for (let g = 0; g < size; g++) {
      for (let r = 0; r < size; r++) {
        table[o++] = r / (size - 1);
        table[o++] = g / (size - 1);
        table[o++] = b / (size - 1);
      }
    }
  }
  return { size, table };
}

export function validateLutData(lut: LutData): void {
  if (!lut || typeof lut !== "object" || Array.isArray(lut)) {
    throw new EditorValidationError("INVALID_EFFECT", "LUT must be an object");
  }
  if (!Number.isInteger(lut.size) || lut.size < MIN_LUT_SIZE || lut.size > MAX_LUT_SIZE) {
    throw new EditorValidationError(
      "INVALID_EFFECT",
      `LUT size must be an integer ${MIN_LUT_SIZE}..${MAX_LUT_SIZE}`,
    );
  }
  if (!Array.isArray(lut.table) || lut.table.length !== lut.size ** 3 * 3) {
    throw new EditorValidationError(
      "INVALID_EFFECT",
      `LUT table must hold size^3×3 numbers, got ${Array.isArray(lut.table) ? lut.table.length : typeof lut.table}`,
    );
  }
  for (let i = 0; i < lut.table.length; i++) {
    const v = lut.table[i];
    if (typeof v !== "number" || !Number.isFinite(v)) {
      throw new EditorValidationError("INVALID_EFFECT", `LUT table[${i}] must be finite`);
    }
  }
  if (lut.title !== undefined && typeof lut.title !== "string") {
    throw new EditorValidationError("INVALID_EFFECT", "LUT title must be a string");
  }
}

/**
 * Parse Adobe `.cube` text (TITLE, LUT_3D_SIZE, DOMAIN_MIN/MAX, data lines).
 * Comments (`#`) and blank lines are skipped. 1D LUTs are rejected (3D only).
 */
export function parseCube(text: string): LutData {
  if (typeof text !== "string") {
    throw new EditorValidationError("INVALID_EFFECT", "LUT text must be a string");
  }
  let title: string | undefined;
  let size: number | undefined;
  let domainMin: [number, number, number] = [0, 0, 0];
  let domainMax: [number, number, number] = [1, 1, 1];
  const rows: Array<[number, number, number]> = [];
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    const keyword = line.split(/\s+/)[0].toUpperCase();
    if (keyword === "TITLE") {
      const m = /^TITLE\s+"?(.*?)"?\s*$/.exec(line);
      title = (m?.[1] ?? "").trim() || undefined;
      continue;
    }
    if (keyword === "LUT_1D_SIZE") {
      throw new EditorValidationError("INVALID_EFFECT", "1D .cube LUTs are not supported (3D only)");
    }
    if (keyword === "LUT_3D_SIZE") {
      const n = Number(line.split(/\s+/)[1]);
      if (!Number.isInteger(n)) {
        throw new EditorValidationError("INVALID_EFFECT", "LUT_3D_SIZE must be an integer");
      }
      if (size !== undefined) {
        throw new EditorValidationError("INVALID_EFFECT", "duplicate LUT_3D_SIZE");
      }
      size = n;
      continue;
    }
    if (keyword === "DOMAIN_MIN" || keyword === "DOMAIN_MAX") {
      const parts = line.split(/\s+/).slice(1).map(Number);
      if (parts.length !== 3 || parts.some((v) => !Number.isFinite(v))) {
        throw new EditorValidationError("INVALID_EFFECT", `${keyword} needs 3 finite numbers`);
      }
      if (keyword === "DOMAIN_MIN") domainMin = [parts[0], parts[1], parts[2]];
      else domainMax = [parts[0], parts[1], parts[2]];
      continue;
    }
    const parts = line.split(/\s+/).map(Number);
    if (parts.length < 3 || parts.some((v) => !Number.isFinite(v))) {
      throw new EditorValidationError("INVALID_EFFECT", `bad LUT data line: ${line.slice(0, 40)}`);
    }
    rows.push([parts[0], parts[1], parts[2]]);
  }
  if (size === undefined) {
    throw new EditorValidationError("INVALID_EFFECT", ".cube is missing LUT_3D_SIZE");
  }
  if (size < MIN_LUT_SIZE || size > MAX_LUT_SIZE) {
    throw new EditorValidationError(
      "INVALID_EFFECT",
      `LUT size must be ${MIN_LUT_SIZE}..${MAX_LUT_SIZE}, got ${size}`,
    );
  }
  if (rows.length !== size ** 3) {
    throw new EditorValidationError(
      "INVALID_EFFECT",
      `LUT needs size^3 data rows, got ${rows.length} for size ${size}`,
    );
  }
  for (let c = 0; c < 3; c++) {
    if (!(domainMax[c] > domainMin[c])) {
      throw new EditorValidationError("INVALID_EFFECT", "LUT DOMAIN_MAX must exceed DOMAIN_MIN");
    }
  }
  // Normalize into 0..1 (identity when domain is already 0..1).
  const table = new Array<number>(rows.length * 3);
  for (let i = 0; i < rows.length; i++) {
    for (let c = 0; c < 3; c++) {
      const v = (rows[i][c] - domainMin[c]) / (domainMax[c] - domainMin[c]);
      if (!Number.isFinite(v)) {
        throw new EditorValidationError("INVALID_EFFECT", "LUT domain maps to a non-finite value");
      }
      table[i * 3 + c] = v;
    }
  }
  const lut: LutData = { size, table, ...(title !== undefined ? { title } : {}) };
  validateLutData(lut);
  return lut;
}

/**
 * Trilinear sample of a normalized RGB triple. Inputs outside 0..1 clamp to
 * the lattice edge (same clamp the pipeline applies to bytes).
 */
export function sampleLut(lut: LutData, r: number, g: number, b: number): [number, number, number] {
  const n = lut.size;
  const table = lut.table;
  const fx = Math.min(1, Math.max(0, r)) * (n - 1);
  const fy = Math.min(1, Math.max(0, g)) * (n - 1);
  const fz = Math.min(1, Math.max(0, b)) * (n - 1);
  const x0 = Math.min(n - 2, Math.floor(fx));
  const y0 = Math.min(n - 2, Math.floor(fy));
  const z0 = Math.min(n - 2, Math.floor(fz));
  const tx = fx - x0;
  const ty = fy - y0;
  const tz = fz - z0;
  const at = (x: number, y: number, z: number, c: number): number =>
    table[(x + n * (y + n * z)) * 3 + c];
  const lerp = (a: number, b2: number, t: number): number => a + (b2 - a) * t;
  const out: [number, number, number] = [0, 0, 0];
  for (let c = 0; c < 3; c++) {
    const c00 = lerp(at(x0, y0, z0, c), at(x0 + 1, y0, z0, c), tx);
    const c10 = lerp(at(x0, y0 + 1, z0, c), at(x0 + 1, y0 + 1, z0, c), tx);
    const c01 = lerp(at(x0, y0, z0 + 1, c), at(x0 + 1, y0, z0 + 1, c), tx);
    const c11 = lerp(at(x0, y0 + 1, z0 + 1, c), at(x0 + 1, y0 + 1, z0 + 1, c), tx);
    out[c] = lerp(lerp(c00, c10, ty), lerp(c01, c11, ty), tz);
  }
  return out;
}

export interface LutPreset {
  id: string;
  name: string;
  description: string;
}

/**
 * Built-in looks, generated on demand (project JSON stores the id, never
 * the table). Generation is deterministic: same id always yields the same
 * bytes in preview and export.
 */
export const LUT_PRESETS: readonly LutPreset[] = [
  { id: "identity", name: "Identity", description: "No change (reference)" },
  { id: "warm", name: "Warm", description: "Golden-hour push (+red, −blue)" },
  { id: "cool", name: "Cool", description: "Moonlight push (−red, +blue)" },
  { id: "noir", name: "Noir", description: "Desaturated with lifted blacks" },
  { id: "sepia", name: "Sepia", description: "Classic warm monochrome" },
  { id: "teal-orange", name: "Teal & Orange", description: "Blockbuster contrast look" },
];

const PRESET_SIZE = 16;

function pushTable(size: number, fn: (r: number, g: number, b: number) => [number, number, number]): LutData {
  const table = new Array<number>(size * size * size * 3);
  let o = 0;
  for (let b = 0; b < size; b++) {
    for (let g = 0; g < size; g++) {
      for (let r = 0; r < size; r++) {
        const [or_, og, ob] = fn(r / (size - 1), g / (size - 1), b / (size - 1));
        table[o++] = or_;
        table[o++] = og;
        table[o++] = ob;
      }
    }
  }
  return { size, table };
}

/** Resolve a preset id to its generated table (identity fallback for unknown). */
export function presetLut(id: string): LutData {
  switch (id) {
    case "warm":
      return pushTable(PRESET_SIZE, (r, g, b) => [
        Math.min(1, r * 1.08 + 0.03),
        g,
        Math.max(0, b * 0.9 - 0.02),
      ]);
    case "cool":
      return pushTable(PRESET_SIZE, (r, g, b) => [
        Math.max(0, r * 0.9 - 0.02),
        g,
        Math.min(1, b * 1.08 + 0.03),
      ]);
    case "noir": {
      // Desaturate toward luma, lift blacks, crush whites slightly.
      return pushTable(PRESET_SIZE, (r, g, b) => {
        const luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        const lift = (v: number): number => Math.min(1, Math.max(0, 0.08 + v * 0.84));
        return [lift(luma), lift(luma), lift(luma)];
      });
    }
    case "sepia":
      return pushTable(PRESET_SIZE, (r, g, b) => {
        const luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        return [
          Math.min(1, luma * 1.07),
          Math.min(1, luma * 0.895),
          Math.min(1, luma * 0.71),
        ];
      });
    case "teal-orange":
      return pushTable(PRESET_SIZE, (r, g, b) => [
        Math.min(1, Math.max(0, r * 1.1 - 0.02 * (1 - r))),
        Math.min(1, Math.max(0, g * 0.96)),
        Math.min(1, Math.max(0, b * 0.92 + 0.03 * (1 - b))),
      ]);
    case "identity":
    default:
      return identityLut(PRESET_SIZE);
  }
}

export function isKnownLutPreset(id: unknown): boolean {
  return typeof id === "string" && LUT_PRESETS.some((p) => p.id === id);
}
