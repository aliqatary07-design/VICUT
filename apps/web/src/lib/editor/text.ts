/**
 * Mission 21 — first-class text layers + caption styling. Pure + zero-dep.
 *
 * A text layer is a `Clip` with a `text` field (`TextStyle`). It lives on a
 * video lane (main/overlay) like any other clip, participates in overlap
 * checks, moves/trims/splits, and animates through the shared motion system
 * (`resolveClipMotion`): keyframed opacity/x/y/scale/rotation ride on top of
 * the text box placement, so styled lower thirds animate with zero new math.
 *
 * Caption styling is project-level (`CaptionStyle`, `project.captionStyle`):
 * absent reads as the default (backward compatible with pre-21 projects).
 * The same resolved style feeds the DOM preview and the canvas burn-in, so
 * preview/export parity is structural.
 *
 * Font fallback: any non-empty family is accepted (validation), but rendering
 * always appends a deterministic system fallback stack, so unknown fonts
 * degrade gracefully instead of going invisible.
 */
import { EditorValidationError, type CaptionCue } from "./types.ts";

export type TextAlign = "left" | "center" | "right";
export type CaptionPlacement = "bottom" | "top";

export interface TextStroke {
  color: string;
  /** Outline width in canvas px (at project canvas size). */
  widthPx: number;
}

export interface TextShadow {
  color: string;
  blurPx: number;
  offsetX: number;
  offsetY: number;
}

export interface TextBackground {
  color: string;
  /** Padding around the text box in canvas px. */
  paddingPx?: number;
  /** Corner radius in canvas px. */
  radiusPx?: number;
}

export interface TextPosition {
  /** Canvas fractions 0..1 (0,0 = top-left). */
  x: number;
  y: number;
}

export interface TextStyle {
  text: string;
  fontFamily: string;
  /** Canvas px at the project canvas size (scaled to output). */
  fontSizePx: number;
  /** 100..900 (CSS weight). */
  fontWeight: number;
  align: TextAlign;
  /** #rrggbb */
  color: string;
  stroke?: TextStroke;
  shadow?: TextShadow;
  background?: TextBackground;
  position: TextPosition;
  /**
   * Which point of the text box sits at `position` (0..1 per axis).
   * Default { x: 0.5, y: 0.5 } (centered). Lower thirds use { x: 0, y: 1 }
   * with position ≈ { x: 0.08, y: 0.85 }.
   */
  anchor?: TextPosition;
  /** Wrapping width as a fraction of canvas width (0..1, default 0.9). */
  maxWidthFrac?: number;
  /** Line-height multiplier (default 1.2). */
  lineHeight?: number;
}

export interface CaptionStyle {
  fontFamily: string;
  fontSizePx: number;
  fontWeight: number;
  align: TextAlign;
  /** #rrggbb */
  color: string;
  /** #rrggbb pill behind the text. */
  backgroundColor: string;
  /** 0..1 pill opacity. */
  backgroundOpacity: number;
  stroke?: TextStroke;
  shadow?: TextShadow;
  placement: CaptionPlacement;
}

// ---------------------------------------------------------------------------
// Constants + defaults
// ---------------------------------------------------------------------------

export const TEXT_ALIGNMENTS: readonly TextAlign[] = ["left", "center", "right"];

/** Curated families for the UI dropdown — validation accepts any family. */
export const TEXT_FONTS: readonly string[] = [
  "Inter",
  "Arial",
  "Helvetica",
  "Verdana",
  "Georgia",
  "Times New Roman",
  "Courier New",
  "System",
];

export const MIN_FONT_SIZE_PX = 8;
export const MAX_FONT_SIZE_PX = 500;
export const MAX_TEXT_LENGTH = 1000;

export const DEFAULT_TEXT_STYLE: Omit<TextStyle, "text"> = {
  fontFamily: "Inter",
  fontSizePx: 64,
  fontWeight: 600,
  align: "center",
  color: "#ffffff",
  position: { x: 0.5, y: 0.5 },
  anchor: { x: 0.5, y: 0.5 },
  maxWidthFrac: 0.9,
  lineHeight: 1.2,
};

export const DEFAULT_CAPTION_STYLE: CaptionStyle = {
  fontFamily: "Inter",
  fontSizePx: 48,
  fontWeight: 500,
  align: "center",
  color: "#ffffff",
  backgroundColor: "#000000",
  backgroundOpacity: 0.75,
  placement: "bottom",
};

const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;

function assertHex(color: unknown, what: string): void {
  if (typeof color !== "string" || !HEX_COLOR.test(color)) {
    throw new EditorValidationError("INVALID_TEXT", `${what} must be #rrggbb, got ${String(color)}`);
  }
}

function assertFiniteIn(value: unknown, lo: number, hi: number, what: string): asserts value is number {
  if (typeof value !== "number" || !Number.isFinite(value) || value < lo || value > hi) {
    throw new EditorValidationError("INVALID_TEXT", `${what} must be ${lo}..${hi}, got ${String(value)}`);
  }
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

export function assertValidTextStyle(style: unknown): asserts style is TextStyle {
  if (!style || typeof style !== "object" || Array.isArray(style)) {
    throw new EditorValidationError("INVALID_TEXT", "clip text must be an object");
  }
  const s = style as Record<string, unknown>;
  if (typeof s.text !== "string" || !s.text.replace(/\r/g, "").trim()) {
    throw new EditorValidationError("INVALID_TEXT", "text must be a non-empty string");
  }
  if (s.text.length > MAX_TEXT_LENGTH) {
    throw new EditorValidationError("INVALID_TEXT", `text too long (${MAX_TEXT_LENGTH} max)`);
  }
  if (typeof s.fontFamily !== "string" || !s.fontFamily.trim() || s.fontFamily.trim().length > 80) {
    throw new EditorValidationError("INVALID_TEXT", "fontFamily must be 1..80 chars");
  }
  assertFiniteIn(s.fontSizePx, MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX, "fontSizePx");
  if (!Number.isInteger(s.fontWeight) || (s.fontWeight as number) < 100 || (s.fontWeight as number) > 900) {
    throw new EditorValidationError("INVALID_TEXT", `fontWeight must be 100..900, got ${String(s.fontWeight)}`);
  }
  if (s.align !== "left" && s.align !== "center" && s.align !== "right") {
    throw new EditorValidationError("INVALID_TEXT", `align must be left|center|right, got ${String(s.align)}`);
  }
  assertHex(s.color, "color");
  if (s.stroke !== undefined) {
    const st = s.stroke as Record<string, unknown>;
    if (!st || typeof st !== "object" || Array.isArray(st)) {
      throw new EditorValidationError("INVALID_TEXT", "stroke must be an object");
    }
    assertHex(st.color, "stroke.color");
    assertFiniteIn(st.widthPx, 0, 32, "stroke.widthPx");
  }
  if (s.shadow !== undefined) {
    const sh = s.shadow as Record<string, unknown>;
    if (!sh || typeof sh !== "object" || Array.isArray(sh)) {
      throw new EditorValidationError("INVALID_TEXT", "shadow must be an object");
    }
    assertHex(sh.color, "shadow.color");
    assertFiniteIn(sh.blurPx, 0, 64, "shadow.blurPx");
    assertFiniteIn(sh.offsetX, -128, 128, "shadow.offsetX");
    assertFiniteIn(sh.offsetY, -128, 128, "shadow.offsetY");
  }
  if (s.background !== undefined) {
    const bg = s.background as Record<string, unknown>;
    if (!bg || typeof bg !== "object" || Array.isArray(bg)) {
      throw new EditorValidationError("INVALID_TEXT", "background must be an object");
    }
    assertHex(bg.color, "background.color");
    if (bg.paddingPx !== undefined) assertFiniteIn(bg.paddingPx, 0, 128, "background.paddingPx");
    if (bg.radiusPx !== undefined) assertFiniteIn(bg.radiusPx, 0, 128, "background.radiusPx");
  }
  const pos = s.position as Record<string, unknown> | undefined;
  if (!pos || typeof pos !== "object" || Array.isArray(pos)) {
    throw new EditorValidationError("INVALID_TEXT", "position must be { x, y } fractions");
  }
  assertFiniteIn(pos.x, 0, 1, "position.x");
  assertFiniteIn(pos.y, 0, 1, "position.y");
  if (s.anchor !== undefined) {
    const a = s.anchor as Record<string, unknown>;
    if (!a || typeof a !== "object" || Array.isArray(a)) {
      throw new EditorValidationError("INVALID_TEXT", "anchor must be { x, y } fractions");
    }
    assertFiniteIn(a.x, 0, 1, "anchor.x");
    assertFiniteIn(a.y, 0, 1, "anchor.y");
  }
  if (s.maxWidthFrac !== undefined) assertFiniteIn(s.maxWidthFrac, 0.05, 1, "maxWidthFrac");
  if (s.lineHeight !== undefined) assertFiniteIn(s.lineHeight, 0.8, 3, "lineHeight");
}

export function assertValidCaptionStyle(style: unknown): asserts style is CaptionStyle {
  if (!style || typeof style !== "object" || Array.isArray(style)) {
    throw new EditorValidationError("INVALID_CAPTION", "captionStyle must be an object");
  }
  const s = style as Record<string, unknown>;
  if (typeof s.fontFamily !== "string" || !s.fontFamily.trim() || s.fontFamily.trim().length > 80) {
    throw new EditorValidationError("INVALID_CAPTION", "caption fontFamily must be 1..80 chars");
  }
  assertFiniteInCaption(s.fontSizePx, MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX, "caption fontSizePx");
  if (!Number.isInteger(s.fontWeight) || (s.fontWeight as number) < 100 || (s.fontWeight as number) > 900) {
    throw new EditorValidationError("INVALID_CAPTION", `caption fontWeight must be 100..900`);
  }
  if (s.align !== "left" && s.align !== "center" && s.align !== "right") {
    throw new EditorValidationError("INVALID_CAPTION", "caption align must be left|center|right");
  }
  assertHexCaption(s.color, "caption color");
  assertHexCaption(s.backgroundColor, "caption backgroundColor");
  assertFiniteInCaption(s.backgroundOpacity, 0, 1, "caption backgroundOpacity");
  if (s.placement !== "bottom" && s.placement !== "top") {
    throw new EditorValidationError("INVALID_CAPTION", "caption placement must be bottom|top");
  }
  if (s.stroke !== undefined) {
    const st = s.stroke as Record<string, unknown>;
    if (!st || typeof st !== "object") throw new EditorValidationError("INVALID_CAPTION", "caption stroke must be an object");
    assertHexCaption(st.color, "caption stroke.color");
    assertFiniteInCaption(st.widthPx, 0, 32, "caption stroke.widthPx");
  }
  if (s.shadow !== undefined) {
    const sh = s.shadow as Record<string, unknown>;
    if (!sh || typeof sh !== "object") throw new EditorValidationError("INVALID_CAPTION", "caption shadow must be an object");
    assertHexCaption(sh.color, "caption shadow.color");
    assertFiniteInCaption(sh.blurPx, 0, 64, "caption shadow.blurPx");
    assertFiniteInCaption(sh.offsetX, -128, 128, "caption shadow.offsetX");
    assertFiniteInCaption(sh.offsetY, -128, 128, "caption shadow.offsetY");
  }
}

function assertFiniteInCaption(value: unknown, lo: number, hi: number, what: string): asserts value is number {
  if (typeof value !== "number" || !Number.isFinite(value) || value < lo || value > hi) {
    throw new EditorValidationError("INVALID_CAPTION", `${what} must be ${lo}..${hi}, got ${String(value)}`);
  }
}

function assertHexCaption(color: unknown, what: string): void {
  if (typeof color !== "string" || !HEX_COLOR.test(color)) {
    throw new EditorValidationError("INVALID_CAPTION", `${what} must be #rrggbb, got ${String(color)}`);
  }
}

// ---------------------------------------------------------------------------
// Resolution (defaults + fallback)
// ---------------------------------------------------------------------------

/** Fill optional text fields so renderers never branch on `undefined`. */
export function resolveTextStyle(style: TextStyle): Required<Pick<TextStyle, "anchor" | "maxWidthFrac" | "lineHeight">> & TextStyle {
  return {
    maxWidthFrac: 0.9,
    lineHeight: 1.2,
    ...style,
    position: { ...style.position },
    anchor: { ...(style.anchor ?? { x: 0.5, y: 0.5 }) },
  };
}

/** Project caption style with backward-compatible defaults. */
export function resolveCaptionStyle(style: CaptionStyle | undefined): CaptionStyle {
  if (!style) return { ...DEFAULT_CAPTION_STYLE };
  return {
    ...DEFAULT_CAPTION_STYLE,
    ...style,
    ...(style.stroke ? { stroke: { ...style.stroke } } : {}),
    ...(style.shadow ? { shadow: { ...style.shadow } } : {}),
  };
}

/**
 * Deterministic CSS font stack with graceful fallback. The requested family
 * is always first (quoted when it contains spaces); system fallbacks follow
 * so unknown/missing fonts render instead of vanishing.
 */
export function fontFamilyCss(family: string): string {
  const clean = (family ?? "").trim() || "Inter";
  const quoted = /\s/.test(clean) || /["',]/.test(clean) ? `"${clean.replace(/"/g, "")}"` : clean;
  return `${quoted}, system-ui, -apple-system, "Segoe UI", Arial, sans-serif`;
}

/** True for families in the curated dropdown (informational only). */
export function isKnownFontFamily(family: string): boolean {
  return (TEXT_FONTS as readonly string[]).includes(family.trim());
}

// ---------------------------------------------------------------------------
// CSS builders (DOM preview — one place so export painter mirrors it)
// ---------------------------------------------------------------------------

export interface TextCss {
  fontFamily: string;
  fontSizePx: number;
  fontWeight: number;
  textAlign: TextAlign;
  color: string;
  webkitTextStroke?: string;
  textShadow?: string;
  background?: string;
  padding?: string;
  borderRadius?: string;
  lineHeight: number;
}

export function textToCss(style: TextStyle): TextCss {
  const s = resolveTextStyle(style);
  const out: TextCss = {
    fontFamily: fontFamilyCss(s.fontFamily),
    fontSizePx: s.fontSizePx,
    fontWeight: s.fontWeight,
    textAlign: s.align,
    color: s.color,
    lineHeight: s.lineHeight ?? 1.2,
  };
  if (s.stroke && s.stroke.widthPx > 0) {
    out.webkitTextStroke = `${s.stroke.widthPx}px ${s.stroke.color}`;
  }
  if (s.shadow && (s.shadow.blurPx > 0 || s.shadow.offsetX !== 0 || s.shadow.offsetY !== 0)) {
    out.textShadow = `${s.shadow.offsetX}px ${s.shadow.offsetY}px ${s.shadow.blurPx}px ${s.shadow.color}`;
  }
  if (s.background) {
    out.background = s.background.color;
    const pad = s.background.paddingPx ?? 12;
    if (pad > 0) out.padding = `${pad}px`;
    const radius = s.background.radiusPx ?? 0;
    if (radius > 0) out.borderRadius = `${radius}px`;
  }
  return out;
}

export function captionToCss(style: CaptionStyle | undefined): TextCss & { placement: CaptionPlacement } {
  const s = resolveCaptionStyle(style);
  const hexToRgba = (hex: string, alpha: number): string => {
    const r = parseInt(hex.slice(1, 3), 16);
    const g = parseInt(hex.slice(3, 5), 16);
    const b = parseInt(hex.slice(5, 7), 16);
    return `rgba(${r},${g},${b},${alpha})`;
  };
  const out: TextCss & { placement: CaptionPlacement } = {
    fontFamily: fontFamilyCss(s.fontFamily),
    fontSizePx: s.fontSizePx,
    fontWeight: s.fontWeight,
    textAlign: s.align,
    color: s.color,
    lineHeight: 1.3,
    placement: s.placement,
    background: hexToRgba(s.backgroundColor, s.backgroundOpacity),
    padding: "4px 12px",
    borderRadius: "4px",
  };
  if (s.stroke && s.stroke.widthPx > 0) {
    out.webkitTextStroke = `${s.stroke.widthPx}px ${s.stroke.color}`;
  }
  if (s.shadow && (s.shadow.blurPx > 0 || s.shadow.offsetX !== 0 || s.shadow.offsetY !== 0)) {
    out.textShadow = `${s.shadow.offsetX}px ${s.shadow.offsetY}px ${s.shadow.blurPx}px ${s.shadow.color}`;
  } else if (!s.shadow) {
    // Default legibility shadow (matches the burn-in painter).
    out.textShadow = `0px 1px 4px rgba(0,0,0,0.9)`;
  }
  return out;
}

// ---------------------------------------------------------------------------
// Canvas builders (export burn-in — same inputs as the CSS builders)
// ---------------------------------------------------------------------------

/** Canvas font string for a text/caption style at output scale `k`. */
export function canvasFontString(
  fontFamily: string,
  fontWeight: number,
  fontSizePx: number,
  scale = 1,
): string {
  const px = Math.max(1, fontSizePx * scale);
  return `${fontWeight} ${px}px ${fontFamilyCss(fontFamily)}`;
}

/** Greedy word-wrap by `measureText` — shared by text + caption painters. */
export function wrapLines(
  ctx: { measureText: (text: string) => { width: number } },
  text: string,
  maxWidth: number,
): string[] {
  const paragraphs = text.replace(/\r/g, "").split("\n");
  const out: string[] = [];
  for (const para of paragraphs) {
    const words = para.split(/(\s+)/);
    let line = "";
    for (const word of words) {
      if (word === "") continue;
      const trial = line + word;
      if (maxWidth > 0 && ctx.measureText(trial).width > maxWidth && line.trim() !== "") {
        out.push(line.trimEnd());
        line = word.trimStart();
        // Single over-long word: hard-split by characters.
        while (maxWidth > 0 && ctx.measureText(line).width > maxWidth && line.length > 1) {
          let cut = line.length - 1;
          while (cut > 1 && ctx.measureText(line.slice(0, cut)).width > maxWidth) cut--;
          out.push(line.slice(0, Math.max(1, cut)));
          line = line.slice(Math.max(1, cut));
        }
      } else {
        line = trial;
      }
    }
    out.push(line.trimEnd() === "" && para === "" ? "" : line.trimEnd());
  }
  // Drop the trailing empty from a trailing newline split artifact, keep
  // intentional blank lines in the middle.
  return out.length > 0 ? out : [""];
}

/** Lower-third preset (left-anchored, broadcast-safe placement). */
export function lowerThirdPreset(text: string): TextStyle {
  return {
    text,
    fontFamily: "Inter",
    fontSizePx: 56,
    fontWeight: 700,
    align: "left",
    color: "#ffffff",
    background: { color: "#111111", paddingPx: 16, radiusPx: 8 },
    shadow: { color: "#000000", blurPx: 8, offsetX: 0, offsetY: 2 },
    position: { x: 0.08, y: 0.78 },
    anchor: { x: 0, y: 0.5 },
    maxWidthFrac: 0.6,
    lineHeight: 1.25,
  };
}

/** Caption pill geometry shared by DOM + canvas (fractions of canvas). */
export function captionBoxFractions(
  placement: CaptionPlacement,
): { left: number; right: number; yFrac: number } {
  return placement === "top"
    ? { left: 0.05, right: 0.05, yFrac: 0.08 }
    : { left: 0.05, right: 0.05, yFrac: 0.88 };
}

export type { CaptionCue };
