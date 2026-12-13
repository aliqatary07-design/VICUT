//! VICUT core — Phase 0.
//!
//! Shared, UI-independent editor model:
//! - [`time`] — integer timeline clock (`MediaTime` + `FrameRate`).
//! - [`project`] — `Project` / `SceneTracks` / `Track` / `Clip` + validation.
//! - [`motion`] — Phase 3 keyframe animation.
//! - [`effects`] — Phase 3 filter stack.
//! - [`captions`] — Phase 3 subtitles + Mission 21 SRT/VTT.
//! - [`text`] — Mission 21 text layers + caption styling.
//! - [`project_io`] — the shared `.vicut` project JSON parser/serializer.
//! - [`render_plan`] — the canonical render plan + timeline snapshot shared
//!   by the desktop app, the CLI and the plugin bridge.
//!
//! The only external dependency is `serde_json` (project file I/O): this
//! crate must still compile for desktop (native), web (wasm) and
//! headless/CLI from the same source.

pub mod advanced;
pub mod aspect;
pub mod captions;
pub mod effects;
pub mod motion;
pub mod project;
pub mod project_io;
pub mod render_plan;
pub mod shortcuts;
pub mod text;
pub mod time;
pub mod transitions;

pub use advanced::{
    AdjustmentContent, CompoundChild, CompoundContent, ExpandedChild, MotionTrack, MulticamAngle,
    MulticamContent, TrackSample, TrackSource, adjustment_effective_effects, evaluate_track_at,
    expand_compound, resolve_multicam_source, scale_effect_by_strength, validate_adjustment,
    validate_compound, validate_multicam, validate_tracking,
};
pub use aspect::AspectPreset;
pub use captions::{
    CaptionCue, CaptionError, cues_at, parse_srt, parse_vtt, serialize_srt, serialize_vtt,
};
pub use effects::{
    BlendMode, ColorGrade, CurveData, CurvePoint, Effect, EffectMask, EffectParams, EffectType,
    LutData, MaskKind, WheelsData, effect_type_slug, is_known_lut_preset, to_css_filter,
    validate_effect,
};
pub use motion::{
    AnimProp, ClipTimeMap, ClipTransform, Easing, Keyframe, MotionState, RemapKey, SpeedKey,
    apply_easing, cubic_bezier_easing, evaluate, evaluate_remap, evaluate_speed, integrate_speed,
    resolve_motion, source_offset_for,
};
pub use project::{
    Background, COLOR_LABELS, Clip, Marker, Project, SceneTracks, Track, TrackKind,
    ValidationError, are_kinds_compatible,
};
pub use render_plan::{
    RENDER_PLAN_VERSION, RenderAdjustment, RenderJson, RenderMulticam, RenderPlan, RenderSegment,
    RenderTrackState, build_render_plan, hash_render_plan, render_plan_to_edl, render_plan_to_json,
    render_track_order, ticks_to_seconds,
};
pub use shortcuts::{
    ShortcutBinding, ShortcutPreset, fuzzy_filter, fuzzy_score, preset_bindings, preset_conflicts,
};
pub use text::{
    CaptionPlacement, CaptionStyle, TextAlign, TextBackground, TextPosition, TextShadow,
    TextStroke, TextStyle, font_family_css, lower_third_preset, strip_caption_tags,
    subtitle_preset, title_preset, validate_caption_style, validate_text_style,
};
pub use time::{FrameRate, MediaTime, TICKS_PER_SECOND};
pub use transitions::{
    ClipTransition, ResolvedTransition, TransitionDirection, TransitionPlacement,
    TransitionPlacementKind, TransitionRole, TransitionType, centered_window,
    is_transition_active_at, move_transition_at, place_transition, resolve_transition_at,
    shift_transitions_after, transition_blur_px, transition_direction_of, transition_opacity,
    transition_slide_offset, transition_wipe_rect, transition_zoom_scale,
    validate_transition_fields,
};
