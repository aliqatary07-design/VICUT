// VICUT API — Shared TypeScript types mirroring vicut-core

// Time
export type MediaTime = number; // ticks at 120_000/sec
export const TICKS_PER_SECOND = 120_000;

export interface FrameRate {
  numerator: number;
  denominator: number;
  ticksPerFrame?: number;
}

export interface NormalizedFrameRate {
  numerator: number;
  denominator: number;
  ticksPerFrame: number;
}

export const FrameRatePresets = {
  fps24: { numerator: 24, denominator: 1, ticksPerFrame: 5000 },
  fps25: { numerator: 25, denominator: 1, ticksPerFrame: 4800 },
  fps30: { numerator: 30, denominator: 1, ticksPerFrame: 4000 },
  fps60: { numerator: 60, denominator: 1, ticksPerFrame: 2000 },
  fps23_976: { numerator: 24000, denominator: 1001, ticksPerFrame: 5005 },
  fps29_97: { numerator: 30000, denominator: 1001, ticksPerFrame: 4004 },
} as const satisfies Record<string, FrameRate>;

export function getTicksPerFrame(fps: FrameRate): number {
  if (fps.ticksPerFrame) return fps.ticksPerFrame;
  return Math.round((TICKS_PER_SECOND * fps.denominator) / fps.numerator);
}

export function normalizeFrameRate(fps: FrameRate): NormalizedFrameRate {
  return { ...fps, ticksPerFrame: getTicksPerFrame(fps) };
}

export function ticksToSeconds(ticks: MediaTime): number {
  return ticks / TICKS_PER_SECOND;
}

export function secondsToTicks(seconds: number): MediaTime {
  return Math.round(seconds * TICKS_PER_SECOND);
}

export function framesToTicks(frames: number, fps: NormalizedFrameRate): MediaTime {
  return frames * fps.ticksPerFrame;
}

export function frameRateToFps(fps: FrameRate): number {
  return fps.numerator / fps.denominator;
}

// Project
export type TrackKind = "overlay" | "main" | "audio";

export interface Project {
  id: string;
  name: string;
  width: number;
  height: number;
  fps: FrameRate;
  tracks: SceneTracks;
  captions: CaptionCue[];
  captionStyle?: CaptionStyle;
  markers: Marker[];
  background?: Background;
  transitions: ClipTransition[];
}

export interface SceneTracks {
  main: Track;
  overlay: Track[];
  audio: Track[];
}

export interface Track {
  id: string;
  kind: TrackKind;
  name: string;
  clips: Clip[];
  muted: boolean;
  locked: boolean;
  visible: boolean;
  solo: boolean;
}

// Clip
export interface Clip {
  id: string;
  trackId: string;
  name: string;
  start: MediaTime;
  duration: MediaTime;
  sourceIn: MediaTime;
  speed: number;
  volume: number;
  fadeIn: MediaTime;
  fadeOut: MediaTime;
  assetId?: string;
  keyframes: KeyframeMap;
  effects: Effect[];
  transform?: ClipTransform;
  timeMap?: ClipTimeMap;
  text?: TextStyle;
  compound?: CompoundContent;
  adjustment?: AdjustmentContent;
  tracking?: MotionTrack;
  multicam?: MulticamContent;
}

export type KeyframeMap = Partial<Record<AnimatableProp, Keyframe[]>>;

export type AnimatableProp =
  | "opacity"
  | "scale"
  | "scaleX"
  | "scaleY"
  | "x"
  | "y"
  | "rotation"
  | "anchorX"
  | "anchorY";

export interface Keyframe {
  id: string;
  time: MediaTime;
  value: number;
  easing: Easing;
}

export type Easing =
  | { type: "linear" }
  | { type: "easeIn" }
  | { type: "easeOut" }
  | { type: "easeInOut" }
  | { type: "step" }
  | { type: "easeInCubic" }
  | { type: "easeOutCubic" }
  | { type: "easeInOutCubic" }
  | { type: "smooth" }
  | { type: "bezier"; x1: number; y1: number; x2: number; y2: number };

export interface Effect {
  id: string;
  type: EffectType;
  amount: number;
  opacity?: number;
  mask?: EffectMask;
  params?: EffectParams;
}

export type EffectType =
  | "blur"
  | "brightness"
  | "contrast"
  | "grayscale"
  | "saturate"
  | "sharpen"
  | "exposure"
  | "temperature"
  | "tint"
  | "vignette"
  | "grain"
  | "chroma"
  | "hsl"
  | "curves"
  | "wheels"
  | "lut";

export interface EffectMask {
  kind: "rect" | "ellipse";
  x: number;
  y: number;
  w: number;
  h: number;
  feather: number;
  invert: boolean;
}

export interface EffectParams {
  color?: string;
  smooth?: number;
  saturation?: number;
  lightness?: number;
  lutPreset?: string;
  lut?: LutData;
  curve?: CurveData;
  wheels?: WheelsData;
}

export interface LutData {
  size: number;
  table: number[];
  title?: string;
}

export interface CurveData {
  master?: CurvePoint[];
  r?: CurvePoint[];
  g?: CurvePoint[];
  b?: CurvePoint[];
}

export interface CurvePoint {
  x: number;
  y: number;
}

export interface WheelsData {
  lift: [number, number, number];
  gamma: [number, number, number];
  gain: [number, number, number];
}

export interface ClipTransform {
  x?: number;
  y?: number;
  scale?: number;
  scaleX?: number;
  scaleY?: number;
  rotation?: number;
  anchorX?: number;
  anchorY?: number;
  opacity?: number;
  cropLeft?: number;
  cropTop?: number;
  cropRight?: number;
  cropBottom?: number;
  flipH?: boolean;
  flipV?: boolean;
  blend?: BlendMode;
}

export type BlendMode =
  | "normal"
  | "multiply"
  | "screen"
  | "overlay"
  | "darken"
  | "lighten"
  | "difference";

export interface ClipTimeMap {
  reverse?: boolean;
  freeze?: boolean;
  freezeOffset?: MediaTime;
  speedKeys?: SpeedKey[];
  remapKeys?: RemapKey[];
}

export interface SpeedKey {
  id: string;
  time: MediaTime;
  speed: number;
}

export interface RemapKey {
  id: string;
  time: MediaTime;
  source: MediaTime;
}

// Advanced clip kinds
export interface CompoundContent {
  clips: CompoundChild[];
}

export interface CompoundChild {
  id: string;
  name: string;
  start: MediaTime;
  duration: MediaTime;
  sourceIn: MediaTime;
  speed: number;
  volume: number;
  assetId?: string;
}

export interface AdjustmentContent {
  effects: Effect[];
  strength?: number;
}

export interface MotionTrack {
  id: string;
  name: string;
  samples: TrackSample[];
  source: "manual" | "auto";
}

export interface TrackSample {
  time: MediaTime;
  x: number;
  y: number;
}

export interface MulticamContent {
  angles: MulticamAngle[];
  activeAngleId: string;
}

export interface MulticamAngle {
  id: string;
  name: string;
  assetId?: string;
  sourceIn: MediaTime;
}

// Text
export interface TextStyle {
  text: string;
  fontFamily: string;
  fontSizePx: number;
  fontWeight: number;
  align: "left" | "center" | "right";
  color: string;
  stroke?: TextStroke;
  shadow?: TextShadow;
  background?: TextBackground;
  position: TextPosition;
  anchor?: TextPosition;
  maxWidthFrac?: number;
  lineHeight?: number;
}

export interface TextPosition {
  x: number;
  y: number;
}

export interface TextStroke {
  color: string;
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
  paddingPx?: number;
  radiusPx?: number;
}

export interface CaptionStyle {
  fontFamily: string;
  fontSizePx: number;
  fontWeight: number;
  align: "left" | "center" | "right";
  color: string;
  backgroundColor: string;
  backgroundOpacity: number;
  stroke?: TextStroke;
  shadow?: TextShadow;
  placement: "bottom" | "top";
}

export interface CaptionCue {
  id: string;
  start: MediaTime;
  end: MediaTime;
  text: string;
}

// Markers
export interface Marker {
  id: string;
  time: MediaTime;
  name: string;
}

// Background
export type Background =
  | { kind: "color"; color: string }
  | { kind: "gradient"; from: string; to: string; angle: number };

// Transitions
export interface ClipTransition {
  id: string;
  trackId: string;
  at: MediaTime;
  duration: MediaTime;
  kind: TransitionType;
  direction?: "forward" | "reverse";
}

export type TransitionType =
  | "crossDissolve"
  | "wipe"
  | "slide"
  | "zoom"
  | "blur";

// Validation Errors
export type ValidationErrorCode =
  | "EMPTY_NAME"
  | "INVALID_CANVAS_SIZE"
  | "EMPTY_TRACK_NAME"
  | "CLIP_NOT_FOUND"
  | "TRACK_NOT_FOUND"
  | "NON_POSITIVE_DURATION"
  | "NEGATIVE_START"
  | "OVERLAPS_EXISTING_CLIP"
  | "INVALID_SPEED"
  | "INVALID_VOLUME"
  | "INCOMPATIBLE_TRACK"
  | "INVALID_PROJECT_ID"
  | "INVALID_FPS"
  | "INVALID_TRACK"
  | "DUPLICATE_ID"
  | "INVALID_SOURCE_IN"
  | "INVALID_CLIP_NAME"
  | "INVALID_ASSET_REF"
  | "INVALID_KEYFRAME"
  | "INVALID_EFFECT"
  | "INVALID_TEXT"
  | "INVALID_CAPTION"
  | "INVALID_BACKGROUND"
  | "TRACK_LOCKED"
  | "INVALID_MARKER"
  | "INVALID_FADE"
  | "INVALID_TRANSFORM"
  | "INVALID_TIME_MAP"
  | "INVALID_TRANSITION"
  | "INVALID_COMPOUND"
  | "INVALID_ADJUSTMENT"
  | "INVALID_TRACKING"
  | "INVALID_MULTICAM";

export interface ValidationError {
  code: ValidationErrorCode;
  message: string;
  details?: Record<string, unknown>;
}

export interface ValidationResult {
  valid: boolean;
  errors: ValidationError[];
}