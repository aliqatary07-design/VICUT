/**
 * VICUT Editor API — shared document model (Phase 0).
 *
 * Mirrors `crates/core` in TypeScript. All time is integer ticks
 * at {@link TICKS_PER_SECOND} — never float seconds for math.
 */

/** Ticks per second — must stay in sync with `crates/core/src/time.rs`. */
export const TICKS_PER_SECOND = 120_000;

/** Rational frame rate. */
export interface FrameRate {
  numerator: number;
  denominator: number;
}

export const COMMON_RATES = {
  fps24: { numerator: 24, denominator: 1 },
  fps25: { numerator: 25, denominator: 1 },
  fps30: { numerator: 30, denominator: 1 },
  fps60: { numerator: 60, denominator: 1 },
  fps23_976: { numerator: 24_000, denominator: 1_001 },
  fps29_97: { numerator: 30_000, denominator: 1_001 },
} as const satisfies Record<string, FrameRate>;

/** Integer timestamp in ticks. */
export type MediaTicks = number;

/**
 * Stable id factory (moved here in Mission 16 so motion modules can share
 * it without import cycles: types ← keyframes/timemap/motion ← project).
 */
export function generateId(prefix = "id"): string {
  try {
    const g = globalThis as unknown as {
      crypto?: { randomUUID?: () => string };
    };
    if (g.crypto?.randomUUID) return `${prefix}_${g.crypto.randomUUID()}`;
  } catch {
    // fall through to Math.random fallback (Node < 19, old browsers)
  }
  return `${prefix}_${Date.now().toString(36)}_${Math.floor(Math.random() * 1e9).toString(36)}`;
}

export type TrackKind = "overlay" | "main" | "audio";

/**
 * Mission 21 — first-class text layer style. Lives on `Clip.text`
 * (absent = non-text clip). Re-exported from `text.ts` so the document
 * model stays in one place; the canonical definitions live there.
 */
export type {
  CaptionPlacement,
  CaptionStyle,
  TextAlign,
  TextBackground,
  TextPosition,
  TextShadow,
  TextStroke,
  TextStyle,
} from "./text.ts";

export interface Clip {
  id: string;
  trackId: string;
  name: string;
  /** Start on timeline, in ticks. */
  start: MediaTicks;
  /** Duration, in ticks. Must be > 0. */
  duration: MediaTicks;
  /** Offset into source media, in ticks. */
  sourceIn: MediaTicks;
  /** Playback speed, 1 = normal. */
  speed: number;
  /** 0 = muted, 1 = normal, up to 2 = boost. */
  volume: number;
  /**
   * Mission 21 — text layer payload (absent = non-text clip). Text clips
   * live on video lanes, animate through the shared motion system, and
   * render with font/size/weight/align/color/stroke/shadow/background.
   */
  text?: import("./text.ts").TextStyle;
  /**
   * Mission 12 — fade in/out lengths in ticks (optional, absent = no fade).
   * Clamped to the clip duration at render time; unknown lengths stay absent.
   */
  fadeInTicks?: number;
  fadeOutTicks?: number;
  /** Phase 2 — source asset in the media bin (absent for hand-made clips). */
  assetId?: string;
  /** Phase 3 — per-property animation (times relative to clip start). */
  keyframes?: Partial<Record<AnimatableProp, Keyframe[]>>;
  /** Phase 3 — filter stack applied in order. */
  effects?: Effect[];
  /**
   * Mission 16 — static (non-animated) transform. Works with zero keyframes:
   * keyframed values override these per prop, unset fields read as identity.
   */
  transform?: ClipTransform;
  /**
   * Mission 16 — time mapping (freeze / reverse / speed ramps / remapping).
   * Absent = linear playback at `speed`. Honored by preview, export, and
   * audio (freeze renders silence; reverse/ramps/remap schedule mapped audio).
   */
  timeMap?: ClipTimeMap;
  /**
   * Mission 20 — clip audio processing (absent = dry: volume × fades only).
   * Carried through preview scheduling and the export mixdown identically.
   */
  audioFx?: AudioFx;
  /**
   * Mission 25 — compound container (absent = leaf clip). Children render as
   * a nested stack; the parent carries no render fields of its own
   * (validated). Video lanes only, single level (see `compound.ts`).
   */
  compound?: import("./compound.ts").CompoundPayload;
  /**
   * Mission 25 — adjustment layer (absent = normal clip). Applies its effect
   * stack to every video layer below it (see `adjustment.ts`). Exclusive
   * with compound/multicam/tracking.
   */
  adjustment?: import("./adjustment.ts").AdjustmentPayload;
  /**
   * Mission 25 — motion track attached to a leaf clip (absent = none).
   * Samples are clip-relative; bake converts them to keyframes
   * (see `tracking.ts`).
   */
  tracking?: import("./tracking.ts").MotionTrack;
  /**
   * Mission 25 — multicam angle set (absent = normal clip). Exactly one
   * angle is active; render resolves the active angle's media
   * (see `multicam.ts`). Exclusive with compound/adjustment.
   */
  multicam?: import("./multicam.ts").MulticamPayload;
}

/**
 * Mission 20 — one gain-envelope knot. `time` is clip-relative ticks
 * (0..clip duration); `gain` multiplies the clip volume (0..2).
 */
export interface GainPoint {
  time: MediaTicks;
  gain: number;
}

/**
 * Mission 20 — per-clip audio processing chain (applied in field order:
 * envelope → EQ → compressor → gate → pitch → normalization offset).
 * Every field is optional; absent reads as identity/bypass.
 */
export interface AudioFx {
  /** Gain automation over clip-relative time (linear segments, ends hold). */
  envelope?: GainPoint[];
  /** 3-band EQ offsets in dB (−15..+15 per band). */
  eq?: { lowDb: number; midDb: number; highDb: number };
  /** Dynamics compression (threshold −60..0 dB, ratio 1..20, ms timings). */
  comp?: {
    thresholdDb: number;
    ratio: number;
    attackMs: number;
    releaseMs: number;
    kneeDb?: number;
    makeupDb?: number;
  };
  /** Pitch shift in semitones (−12..+12, varispeed: tempo follows pitch). */
  pitchSt?: number;
  /** Noise gate v1 (threshold −80..0 dB; attack 0..500ms, release 1..5000ms). */
  gate?: { thresholdDb: number; attackMs?: number; releaseMs?: number };
  /** Measured normalization offset in dB (−24..+24, written by analyze). */
  normGainDb?: number;
}

/**
 * Mission 20 — sidechain ducking declared on the *music* lane: while any
 * clip on `sourceTrackId` (dialogue) plays, this lane attenuates by
 * `depthDb` with `attackTicks`/`releaseTicks` ramps. Dangling references
 * (unknown source) simply never duck — preserved for undo/reactivation.
 */
export interface TrackDucking {
  sourceTrackId: string;
  /** Attenuation 0..24 dB. */
  depthDb: number;
  /** Ramp lengths in ticks (≥ 0). */
  attackTicks: number;
  releaseTicks: number;
}

export interface Track {
  id: string;
  kind: TrackKind;
  name: string;
  clips: Clip[];
  muted: boolean;
  locked: boolean;
  /**
   * Mission 8 — hidden video tracks are skipped by timeline evaluation.
   * Defaults true; legacy docs without the field read as visible.
   */
  visible: boolean;
  /**
   * Mission 8 — when any track of a kind-group is soloed, evaluation keeps
   * only soloed tracks of that group. Defaults false.
   */
  solo: boolean;
  /**
   * Mission 20 — sidechain ducking (audio lanes only; absent = no ducking).
   * The *music* lane declares which dialogue lane ducks it.
   */
  ducking?: TrackDucking;
}

export interface SceneTracks {
  overlay: Track[];
  /** Singleton — always exists. */
  main: Track;
  audio: Track[];
}

export interface Project {
  id: string;
  name: string;
  width: number;
  height: number;
  fps: FrameRate;
  tracks: SceneTracks;
  /** ISO timestamp, set on create/update. */
  updatedAt: string;
  /** Phase 3 — project-level subtitles (empty/absent = none). */
  captions?: CaptionCue[];
  /**
   * Mission 21 — caption burn-in style (absent = default style).
   * Backward compatible: pre-21 docs without this field render exactly
   * as before through `resolveCaptionStyle`.
   */
  captionStyle?: import("./text.ts").CaptionStyle;
  /** Mission 9 — timeline markers (absent = none). */
  markers?: Marker[];
  /** Phase 3 — canvas backdrop (absent = dark default). */
  background?: CanvasBackground;
  /**
   * Mission 18 — track-local transitions (absent = none). Stored separately
   * from clips so clip identity changes (split/rename/replace) never destroy
   * them; keyed by `trackId + at`.
   */
  transitions?: ClipTransition[];
}

/**
 * Mission 16 — clip properties that can be keyframed.
 * `scale` is the legacy uniform multiplier; the effective per-axis scale is
 * `scale * scaleX` (resp. Y), so old projects render identically.
 */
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

/**
 * Mission 16 — interpolation between two keys. The cubic set + `smooth`
 * (smoothstep) extend the Phase 3 quad set; `bezier` evaluates a CSS-style
 * cubic-bezier through the key's `handles` (required when easing is bezier).
 */
export type Easing =
  | "linear"
  | "easeIn"
  | "easeOut"
  | "easeInOut"
  | "step"
  | "easeInCubic"
  | "easeOutCubic"
  | "easeInOutCubic"
  | "smooth"
  | "bezier";

/** Cubic-bezier handles for `bezier` easing (CSS semantics: x in 0..1). */
export interface BezierHandles {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

/** A keyframe; `time` is relative to its clip start, in ticks. */
export interface Keyframe {
  id: string;
  time: MediaTicks;
  value: number;
  easing: Easing;
  /** Required when `easing` is `bezier`, must be absent otherwise. */
  handles?: BezierHandles;
}

/**
 * Mission 16 — static transform. Every field is optional; absent reads as
 * identity (position 0, scale 1, rotation 0, centered anchor, full opacity,
 * no crop, no flip). Crop is fractions of the fitted media box (0..1 per
 * edge, sum of opposites < 1); anchor is fractions of the layer box.
 */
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
  /** Mission 17 — layer composite blend mode (absent = normal). */
  blend?: BlendMode;
}

/** A speed-ramp key: playback rate at clip-relative `time` (linear ramps). */
export interface SpeedKey {
  id: string;
  /** Clip-relative ticks, 0..duration. */
  time: MediaTicks;
  /** Playback rate multiplier (> 0). */
  speed: number;
}

/**
 * An explicit timeline→source mapping key. Values are source offsets in
 * ticks *relative to the clip's `sourceIn`* (so splitting/trimming, which
 * shift `sourceIn`, keeps the mapping glued to the media); segments
 * interpolate linearly, so audio can schedule each piece at a constant
 * rate. Equal values hold a frame; decreasing values play backward.
 * Overrides `speed`/`reverse` when present.
 */
export interface RemapKey {
  id: string;
  /** Clip-relative ticks, 0..duration. */
  time: MediaTicks;
  /** Source-media offset in ticks (≥ 0). */
  source: MediaTicks;
}

/**
 * Mission 16 — time mapping. Precedence: `freeze` wins, else `remapKeys`
 * win, else `reverse` mirrors the speed-ramp integral. Absent = linear
 * playback at `speed`.
 */
export interface ClipTimeMap {
  /** Play the clip backward (mirrors the ramp integral). */
  reverse?: boolean;
  /** Hold a single source frame for the whole clip (audio: silence). */
  freeze?: boolean;
  /** Source offset held while frozen (default 0 = `sourceIn`). */
  freezeOffset?: MediaTicks;
  /** Variable speed over clip-relative time (linear ramps). */
  speedKeys?: SpeedKey[];
  /** Explicit timeline→source mapping (linear pieces). */
  remapKeys?: RemapKey[];
}

/** Mission 17 — per-clip filter/grade stack (ordered, deterministic). */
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

/**
 * Mission 17 — layer composite blend modes. Applied when the layer paints
 * over the stack below it (canvas `globalCompositeOperation` in export,
 * CSS `mix-blend-mode` in preview — both follow the same spec).
 */
export type BlendMode =
  | "normal"
  | "multiply"
  | "screen"
  | "overlay"
  | "darken"
  | "lighten"
  | "difference";

const BLEND_MODES: readonly string[] = [
  "normal",
  "multiply",
  "screen",
  "overlay",
  "darken",
  "lighten",
  "difference",
];

export function isValidBlendMode(mode: unknown): mode is BlendMode {
  return typeof mode === "string" && BLEND_MODES.includes(mode);
}

/**
 * Mission 17 — effect-scoped mask primitive. Fractions of the layer
 * (fitted media) box; `feather` is edge softness as a fraction of the
 * smaller box edge. `invert` swaps inside/outside.
 */
export interface EffectMask {
  kind: "rect" | "ellipse";
  x: number;
  y: number;
  w: number;
  h: number;
  feather: number;
  invert?: boolean;
}

export interface Effect {
  id: string;
  type: EffectType;
  /** Semantics per type: blur px 0..50, brightness/contrast/saturate ×0..2, grayscale 0..1. */
  amount: number;
  /**
   * Mission 17 — effect strength 0..1 (mix of effected vs source pixels,
   * after masking). Absent = 1.
   */
  opacity?: number;
  /** Mission 17 — where the effect applies (absent = everywhere). */
  mask?: EffectMask;
  /**
   * Mission 17 — effect extras: tint `color` wash, chroma `color` key +
   * `smooth` edge softness. Colors are #rrggbb.
   *
   * Mission 19 — color extras: hsl `saturation`/`lightness` shifts (−1..1),
   * curves `curve` point maps, wheels `wheels` lift/gamma/gain triples,
   * lut `lutPreset` id and/or inline `lut` table.
   */
  params?: {
    color?: string;
    smooth?: number;
    saturation?: number;
    lightness?: number;
    curve?: {
      master?: CurvePoint[];
      r?: CurvePoint[];
      g?: CurvePoint[];
      b?: CurvePoint[];
    };
    wheels?: {
      lift?: [number, number, number];
      gamma?: [number, number, number];
      gain?: [number, number, number];
    };
    lutPreset?: string;
    lut?: {
      size: number;
      table: number[];
      title?: string;
    };
  };
}

/**
 * Mission 19 — one curves control point. `x`/`y` are normalized 0..1
 * (input → output); per channel `x` must strictly increase.
 */
export interface CurvePoint {
  x: number;
  y: number;
}

/** Phase 3 — a subtitle cue on the project timeline (absolute ticks). */
export interface CaptionCue {
  id: string;
  start: MediaTicks;
  end: MediaTicks;
  text: string;
}

/** Mission 9 — a timeline marker (absolute ticks, navigation + editing aid). */
export interface Marker {
  id: string;
  time: MediaTicks;
  name: string;
}

/** Phase 3 — canvas backdrop. Colors are #rrggbb. */
export type CanvasBackground =
  | { kind: "color"; color: string }
  | { kind: "gradient"; from: string; to: string; angle: number };

/**
 * Mission 18 — transition between adjacent clips on one video track.
 *
 * Overlap semantics (exact, shared by preview + export):
 * - Lanes never hold overlaps: clips stay edge-to-edge (`left.end === at`
 *   and `right.start === at` when active). The transition window is derived,
 *   never stored as clips.
 * - Double-sided (two clips): window `[at - duration/2, at + duration/2)`,
 *   centered on the cut. `progress = (t - windowStart) / duration` in 0..1.
 *   Both clips evaluate during the window (the peer outside its
 *   `[start, end)` freezes its edge frame — clamped source/motion, same as
 *   handle-exhausted NLE behavior).
 * - Single-sided fade (one clip, `type: "fade"` only): fade-in window
 *   `[at, at + duration)` at a clip start, fade-out `[at - duration, at)`
 *   at a clip end. Other types need both sides.
 * - Active only when `duration <= min(left.duration, right.duration)` for
 *   cross (each side contributes `duration/2`), or `duration <= clip.duration`
 *   for edge fades. Larger durations stay stored but render as a hard cut
 *   (dangling) until handles allow — the object is never auto-deleted.
 * - Identity: keyed by `trackId + at` (timeline position), never by clip
 *   ids. Splits/renames/replaces leave transitions behind; moves leave them
 *   absolute (like markers); ripple/trim/roll/slide shift the `at` with the
 *   edited edge (see `transitions.ts`).
 */
export type TransitionType =
  | "cross-dissolve"
  | "fade"
  | "wipe"
  | "slide"
  | "zoom"
  | "blur";

/** Wipe/slide reveal direction (absent = "left"). Other types must omit it. */
export type TransitionDirection = "left" | "right" | "up" | "down";

export interface ClipTransition {
  id: string;
  trackId: string;
  /** Cut position: must equal `left.end === right.start` when active. */
  at: MediaTicks;
  /** Total window length in ticks (> 0). */
  durationTicks: MediaTicks;
  type: TransitionType;
  /** Only for wipe/slide (absent = "left"). */
  direction?: TransitionDirection;
}

export type ValidationCode =
  | "EMPTY_NAME"
  | "INVALID_CANVAS"
  | "INVALID_DIMENSIONS"
  | "EMPTY_TRACK_NAME"
  | "TRACK_NOT_FOUND"
  | "CLIP_NOT_FOUND"
  | "NON_POSITIVE_DURATION"
  | "NEGATIVE_START"
  | "OVERLAPS_EXISTING_CLIP"
  | "INVALID_SPEED"
  | "INVALID_VOLUME"
  | "INCOMPATIBLE_TRACK"
  | "INVALID_KEYFRAME"
  | "INVALID_EFFECT"
  | "INVALID_TEXT"
  | "INVALID_CAPTION"
  | "INVALID_JSON"
  | "UNSUPPORTED_VERSION"
  | "INVALID_PROJECT_ID"
  | "INVALID_FPS"
  | "INVALID_TRACK"
  | "DUPLICATE_ID"
  | "INVALID_SOURCE_IN"
  | "INVALID_CLIP_NAME"
  | "INVALID_ASSET_REF"
  | "INVALID_BACKGROUND"
  | "INVALID_DURATION"
  | "TRACK_LOCKED"
  | "INVALID_MARKER"
  | "INVALID_FADE"
  | "INVALID_TRANSFORM"
  | "INVALID_TIMEMAP"
  | "INVALID_TRANSITION"
  | "INVALID_TEMPLATE"
  | "INVALID_PROXY"
  | "INVALID_COMPOUND"
  | "INVALID_ADJUSTMENT"
  | "INVALID_MULTICAM"
  | "INVALID_TRACKING"
  | "UNKNOWN_PARAM"
  | "INVALID_PARAM";

export class EditorValidationError extends Error {
  code: ValidationCode;
  details?: Record<string, string>;

  constructor(code: ValidationCode, message: string, details?: Record<string, string>) {
    super(message);
    this.name = "EditorValidationError";
    this.code = code;
    this.details = details;
  }
}
