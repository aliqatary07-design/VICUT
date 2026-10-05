/**
 * Mission 19 — read-only scopes. Pure + zero-dep + DOM-free.
 *
 * Analyzers take raw RGBA bytes (e.g. an offscreen render of the graded
 * frame, or the synthetic color bars below) and return plain data the UI
 * paints onto small canvases. Nothing here mutates pixels or project state:
 * scopes observe only.
 *
 * - histogram: per-channel 256-bin counts;
 * - waveform: per-column luma min/max (broadcast-style luminance parade);
 * - vectorscope: chroma (B−Y horizontal, R−Y vertical) cell counts.
 */

export interface Histogram {
  r: number[];
  g: number[];
  b: number[];
}

export interface Waveform {
  columns: number;
  min: number[];
  max: number[];
}

export interface Vectorscope {
  size: number;
  cells: number[];
}

/** Rec.709 luma of an 8-bit triple (mirrors `luma709` in the pipeline). */
export function luma8(r: number, g: number, b: number): number {
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function assertRgba(data: Uint8ClampedArray, width: number, height: number): void {
  if (!(data instanceof Uint8ClampedArray)) throw new Error("scopes need Uint8ClampedArray bytes");
  if (!Number.isInteger(width) || width <= 0 || !Number.isInteger(height) || height <= 0) {
    throw new Error("scopes need positive integer dimensions");
  }
  if (data.length !== width * height * 4) {
    throw new Error(`scopes byte mismatch: got ${data.length}, need ${width * height * 4}`);
  }
}

/** Per-channel 256-bin histograms (alpha ignored). */
export function computeHistogram(
  data: Uint8ClampedArray,
  width: number,
  height: number,
): Histogram {
  assertRgba(data, width, height);
  const r = new Array<number>(256).fill(0);
  const g = new Array<number>(256).fill(0);
  const b = new Array<number>(256).fill(0);
  for (let i = 0; i < data.length; i += 4) {
    r[data[i]] += 1;
    g[data[i + 1]] += 1;
    b[data[i + 2]] += 1;
  }
  return { r, g, b };
}

/**
 * Luma waveform: the frame is downsampled to `columns` vertical strips;
 * each strip reports its min/max luma (0..255). Empty-safe and exact.
 */
export function computeWaveform(
  data: Uint8ClampedArray,
  width: number,
  height: number,
  columns = 120,
): Waveform {
  assertRgba(data, width, height);
  const cols = Math.max(1, Math.floor(columns));
  const min = new Array<number>(cols).fill(255);
  const max = new Array<number>(cols).fill(0);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const o = (y * width + x) * 4;
      const luma = Math.round(luma8(data[o], data[o + 1], data[o + 2]));
      const c = Math.min(cols - 1, Math.floor((x / width) * cols));
      if (luma < min[c]) min[c] = luma;
      if (luma > max[c]) max[c] = luma;
    }
  }
  return { columns: cols, min, max };
}

/**
 * Vectorscope: chroma plane with U = B−Y horizontal and V = R−Y vertical,
 * each mapped from [−255, 255] into a `size × size` grid of hit counts.
 * Gray (zero chroma) lands in the center cell; primaries land on the rim.
 */
export function computeVectorscope(
  data: Uint8ClampedArray,
  width: number,
  height: number,
  size = 120,
): Vectorscope {
  assertRgba(data, width, height);
  const s = Math.max(1, Math.floor(size));
  const cells = new Array<number>(s * s).fill(0);
  for (let i = 0; i < data.length; i += 4) {
    const y = luma8(data[i], data[i + 1], data[i + 2]);
    const u = data[i + 2] - y;
    const v = data[i] - y;
    const cx = Math.min(s - 1, Math.max(0, Math.floor(((u + 255) / 510) * s)));
    const cy = Math.min(s - 1, Math.max(0, Math.floor(((v + 255) / 510) * s)));
    cells[cy * s + cx] += 1;
  }
  return { size: s, cells };
}

export interface ColorBars {
  data: Uint8ClampedArray;
  width: number;
  height: number;
  /** Bar colors left → right (for assertions). */
  bars: Array<[number, number, number]>;
}

/**
 * Synthetic 7-bar color reference (gray, yellow, cyan, green, magenta, red,
 * blue) plus a black/white endcap row. Deterministic test image for
 * kernel verification (hue rotations, curves identity, LUT identity) and
 * the scopes demo source. Fully opaque.
 */
export function renderColorBars(width = 140, height = 100): ColorBars {
  const w = Math.max(7, Math.floor(width));
  const h = Math.max(2, Math.floor(height));
  const bars: Array<[number, number, number]> = [
    [192, 192, 192],
    [192, 192, 0],
    [0, 192, 192],
    [0, 192, 0],
    [192, 0, 192],
    [192, 0, 0],
    [0, 0, 192],
  ];
  const data = new Uint8ClampedArray(w * h * 4);
  const bodyH = h - 1;
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const o = (y * w + x) * 4;
      let c: [number, number, number];
      if (y === h - 1) {
        // Endcap row: black ramp on the left half, white on the right.
        c = x < w / 2 ? [0, 0, 0] : [255, 255, 255];
      } else {
        void bodyH;
        c = bars[Math.min(bars.length - 1, Math.floor((x / w) * bars.length))];
      }
      data[o] = c[0];
      data[o + 1] = c[1];
      data[o + 2] = c[2];
      data[o + 3] = 255;
    }
  }
  return { data, width: w, height: h, bars };
}
