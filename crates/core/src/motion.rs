//! Mission 16 — professional motion, mirroring
//! `apps/web/src/lib/editor/{keyframes,timemap,motion}.ts`.
//!
//! Keyframe `time` is relative to its clip start (ticks). Effective motion
//! resolves per prop as keyframed value, else the static transform base,
//! else the identity default — so plain offsets need no keyframes.
//! Time mapping precedence: freeze wins, else remap keys, else reverse
//! mirrors the speed-ramp integral.

use crate::effects::BlendMode;
use crate::time::MediaTime;

/// Clip properties that can be animated (`scale` is the legacy uniform
/// multiplier; effective per-axis scale is `scale * scaleX/Y`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AnimProp {
    Opacity,
    #[default]
    Scale,
    ScaleX,
    ScaleY,
    X,
    Y,
    Rotation,
    AnchorX,
    AnchorY,
}

impl AnimProp {
    #[must_use]
    pub fn default_value(self) -> f32 {
        match self {
            Self::Opacity | Self::Scale | Self::ScaleX | Self::ScaleY => 1.0,
            Self::X | Self::Y | Self::Rotation => 0.0,
            Self::AnchorX | Self::AnchorY => 0.5,
        }
    }

    #[must_use]
    pub fn range(self) -> (f32, f32) {
        match self {
            Self::Opacity => (0.0, 1.0),
            Self::Scale | Self::ScaleX | Self::ScaleY => (0.05, 8.0),
            Self::X | Self::Y => (-4096.0, 4096.0),
            Self::Rotation => (-1080.0, 1080.0),
            Self::AnchorX | Self::AnchorY => (0.0, 1.0),
        }
    }
}

/// Interpolation between two keys.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Easing {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Step,
    EaseInCubic,
    EaseOutCubic,
    EaseInOutCubic,
    Smooth,
    Bezier {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Keyframe {
    pub id: String,
    pub prop: AnimProp,
    pub time: MediaTime,
    pub value: f32,
    pub easing: Easing,
}

/// Deterministic cubic-bezier easing (CSS semantics): Newton-Raphson with
/// a bisection fallback — same iteration budget as the TS twin.
#[must_use]
pub fn cubic_bezier_easing(t: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    if (x1 - y1).abs() < f32::EPSILON && (x2 - y2).abs() < f32::EPSILON {
        return x;
    }
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    fn sample_x(s: f32, x1: f32, x2: f32) -> f32 {
        3.0 * (1.0 - s) * (1.0 - s) * s * x1 + 3.0 * (1.0 - s) * s * s * x2 + s * s * s
    }
    fn sample_y(s: f32, y1: f32, y2: f32) -> f32 {
        3.0 * (1.0 - s) * (1.0 - s) * s * y1 + 3.0 * (1.0 - s) * s * s * y2 + s * s * s
    }
    fn sample_dx(s: f32, x1: f32, x2: f32) -> f32 {
        3.0 * (1.0 - s) * (1.0 - s) * x1
            + 6.0 * (1.0 - s) * s * (x2 - x1)
            + 3.0 * s * s * (1.0 - x2)
    }
    let mut s = x;
    for _ in 0..8 {
        let err = sample_x(s, x1, x2) - x;
        if err.abs() < 1e-7 {
            return sample_y(s, y1, y2);
        }
        let d = sample_dx(s, x1, x2);
        if d.abs() < 1e-7 {
            break;
        }
        s = (s - err / d).clamp(0.0, 1.0);
    }
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    for _ in 0..24 {
        s = (lo + hi) / 2.0;
        let err = sample_x(s, x1, x2) - x;
        if err.abs() < 1e-7 {
            break;
        }
        if err < 0.0 {
            lo = s;
        } else {
            hi = s;
        }
    }
    sample_y(s, y1, y2)
}

#[must_use]
pub fn apply_easing(t: f32, easing: Easing) -> f32 {
    let x = t.clamp(0.0, 1.0);
    match easing {
        Easing::Linear => x,
        Easing::EaseIn => x * x,
        Easing::EaseOut => 1.0 - (1.0 - x) * (1.0 - x),
        Easing::EaseInOut => {
            if x < 0.5 {
                2.0 * x * x
            } else {
                1.0 - ((-2.0 * x + 2.0).powi(2)) / 2.0
            }
        }
        Easing::Step => 0.0,
        Easing::EaseInCubic => x * x * x,
        Easing::EaseOutCubic => 1.0 - (1.0 - x).powi(3),
        Easing::EaseInOutCubic => {
            if x < 0.5 {
                4.0 * x * x * x
            } else {
                1.0 - ((-2.0 * x + 2.0).powi(3)) / 2.0
            }
        }
        Easing::Smooth => x * x * (3.0 - 2.0 * x),
        Easing::Bezier { x1, y1, x2, y2 } => cubic_bezier_easing(x, x1, y1, x2, y2),
    }
}

/// Value at clip-relative `at`, or `None` when there are no keys.
#[must_use]
pub fn evaluate(keys: &[Keyframe], at: MediaTime) -> Option<f32> {
    if keys.is_empty() {
        return None;
    }
    let mut sorted: Vec<&Keyframe> = keys.iter().collect();
    sorted.sort_by_key(|k| k.time.as_ticks());
    if at.as_ticks() <= sorted[0].time.as_ticks() {
        return Some(sorted[0].value);
    }
    let last = sorted[sorted.len() - 1];
    if at.as_ticks() >= last.time.as_ticks() {
        return Some(last.value);
    }
    for pair in sorted.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if at.as_ticks() >= a.time.as_ticks() && at.as_ticks() <= b.time.as_ticks() {
            let span = (b.time.as_ticks() - a.time.as_ticks()) as f64;
            let t = if span <= 0.0 {
                0.0
            } else {
                (at.as_ticks() - a.time.as_ticks()) as f64 / span
            } as f32;
            return Some(a.value + (b.value - a.value) * apply_easing(t, a.easing));
        }
    }
    Some(last.value)
}

/// Static (non-animated) transform base. `None` fields read as identity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipTransform {
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub scale: Option<f32>,
    pub scale_x: Option<f32>,
    pub scale_y: Option<f32>,
    pub rotation: Option<f32>,
    pub anchor_x: Option<f32>,
    pub anchor_y: Option<f32>,
    pub opacity: Option<f32>,
    pub crop_left: Option<f32>,
    pub crop_top: Option<f32>,
    pub crop_right: Option<f32>,
    pub crop_bottom: Option<f32>,
    pub flip_h: bool,
    pub flip_v: bool,
    /// Phase 2: corner rounding radius in canvas pixels (`None` = square).
    pub corner_radius_px: Option<f32>,
    /// Phase 2 drop shadow offset in canvas pixels (`None` = shadow absent;
    /// absent dx/dy read as 0 when a shadow is otherwise configured).
    pub shadow_dx: Option<f32>,
    /// See [`Self::shadow_dx`].
    pub shadow_dy: Option<f32>,
    /// Shadow blur radius in canvas pixels (`None` = hard edge).
    pub shadow_blur: Option<f32>,
    /// Shadow opacity `0.0 ..= 1.0` (`None` = shadow absent).
    pub shadow_opacity: Option<f32>,
    /// Shadow color as `#RRGGBB` (`None` = black).
    pub shadow_color: Option<String>,
    /// Layer composite blend mode.
    pub blend: BlendMode,
}

/// A speed-ramp key: rate at a clip-relative time (linear ramps).
#[derive(Clone, Debug, PartialEq)]
pub struct SpeedKey {
    pub id: String,
    pub time: MediaTime,
    pub speed: f32,
}

/// An explicit timeline→source mapping key (source relative to `source_in`).
#[derive(Clone, Debug, PartialEq)]
pub struct RemapKey {
    pub id: String,
    pub time: MediaTime,
    pub source: MediaTime,
}

/// Time mapping: freeze wins, else remap keys, else reverse mirrors ramps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipTimeMap {
    pub reverse: bool,
    pub freeze: bool,
    pub freeze_offset: Option<MediaTime>,
    pub speed_keys: Vec<SpeedKey>,
    pub remap_keys: Vec<RemapKey>,
}

/// Effective motion at an absolute timeline position for the given clip
/// window (start/duration), static base, and keyframes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionState {
    pub x: f32,
    pub y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub scale: f32,
    pub rotation: f32,
    pub anchor_x: f32,
    pub anchor_y: f32,
    pub opacity: f32,
}

/// Resolve effective motion: keys win, else the static base, else defaults.
#[must_use]
pub fn resolve_motion(
    start: MediaTime,
    keys: &[Keyframe],
    base: &ClipTransform,
    at: MediaTime,
) -> MotionState {
    let rel = at.as_ticks() - start.as_ticks();
    let pick = |prop: AnimProp, base_value: Option<f32>| -> f32 {
        let prop_keys: Vec<Keyframe> = keys.iter().filter(|k| k.prop == prop).cloned().collect();
        if let Some(v) = evaluate(&prop_keys, MediaTime::from_ticks(rel)) {
            return v;
        }
        base_value.unwrap_or(prop.default_value())
    };
    let uniform = pick(AnimProp::Scale, base.scale);
    MotionState {
        x: pick(AnimProp::X, base.x),
        y: pick(AnimProp::Y, base.y),
        scale_x: uniform * pick(AnimProp::ScaleX, base.scale_x),
        scale_y: uniform * pick(AnimProp::ScaleY, base.scale_y),
        scale: uniform,
        rotation: pick(AnimProp::Rotation, base.rotation),
        anchor_x: pick(AnimProp::AnchorX, base.anchor_x),
        anchor_y: pick(AnimProp::AnchorY, base.anchor_y),
        opacity: pick(AnimProp::Opacity, base.opacity),
    }
}

/// Playback rate at clip-relative `rel` (linear speed ramps; `base_speed`
/// when no keys).
#[must_use]
pub fn evaluate_speed(base_speed: f32, duration: MediaTime, keys: &[SpeedKey], rel: i64) -> f32 {
    if keys.is_empty() {
        return base_speed;
    }
    let mut sorted: Vec<&SpeedKey> = keys.iter().collect();
    sorted.sort_by_key(|k| k.time.as_ticks());
    let clamped = rel.clamp(0, duration.as_ticks().max(0));
    if clamped <= sorted[0].time.as_ticks() {
        return sorted[0].speed;
    }
    let last = sorted[sorted.len() - 1];
    if clamped >= last.time.as_ticks() {
        return last.speed;
    }
    for pair in sorted.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if clamped >= a.time.as_ticks() && clamped <= b.time.as_ticks() {
            let span = (b.time.as_ticks() - a.time.as_ticks()) as f64;
            let t = if span <= 0.0 {
                0.0_f64
            } else {
                (clamped - a.time.as_ticks()) as f64 / span
            };
            return (a.speed as f64 + (b.speed as f64 - a.speed as f64) * t) as f32;
        }
    }
    last.speed
}

/// Exact source span consumed over clip-relative `[from_rel, to_rel]`.
#[must_use]
pub fn integrate_speed(
    base_speed: f32,
    duration: MediaTime,
    keys: &[SpeedKey],
    from_rel: i64,
    to_rel: i64,
) -> f32 {
    let (lo, hi) = (from_rel.min(to_rel), from_rel.max(to_rel));
    let max = duration.as_ticks().max(0);
    let (start, end) = (lo.clamp(0, max), hi.clamp(0, max));
    if end <= start {
        return 0.0;
    }
    if keys.is_empty() {
        return ((end - start) as f64 * base_speed as f64) as f32;
    }
    let mut points = vec![start];
    let mut sorted: Vec<&SpeedKey> = keys.iter().collect();
    sorted.sort_by_key(|k| k.time.as_ticks());
    for key in &sorted {
        if key.time.as_ticks() > start && key.time.as_ticks() < end {
            points.push(key.time.as_ticks());
        }
    }
    points.push(end);
    let mut total = 0.0_f64;
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        total += (evaluate_speed(base_speed, duration, keys, a) as f64
            + evaluate_speed(base_speed, duration, keys, b) as f64)
            / 2.0
            * (b - a) as f64;
    }
    total as f32
}

/// Source offset (relative) for explicit remap keys (linear, clamped ends).
#[must_use]
pub fn evaluate_remap(duration: MediaTime, keys: &[RemapKey], rel: i64) -> f32 {
    if keys.is_empty() {
        return rel as f32;
    }
    let mut sorted: Vec<&RemapKey> = keys.iter().collect();
    sorted.sort_by_key(|k| k.time.as_ticks());
    let max = duration.as_ticks().max(0);
    let clamped = rel.clamp(0, max);
    if clamped <= sorted[0].time.as_ticks() {
        return sorted[0].source.as_ticks() as f32;
    }
    let last = sorted[sorted.len() - 1];
    if clamped >= last.time.as_ticks() {
        return last.source.as_ticks() as f32;
    }
    for pair in sorted.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if clamped >= a.time.as_ticks() && clamped <= b.time.as_ticks() {
            let span = (b.time.as_ticks() - a.time.as_ticks()) as f64;
            let t = if span <= 0.0 {
                0.0_f64
            } else {
                (clamped - a.time.as_ticks()) as f64 / span
            };
            return (a.source.as_ticks() as f64
                + (b.source.as_ticks() - a.source.as_ticks()) as f64 * t)
                as f32;
        }
    }
    last.source.as_ticks() as f32
}

/// Source offset (relative to `source_in`) at clip-relative `rel`.
#[must_use]
pub fn source_offset_for(
    base_speed: f32,
    duration: MediaTime,
    time_map: Option<&ClipTimeMap>,
    rel: i64,
) -> f32 {
    match time_map {
        Some(tm) if tm.freeze => tm
            .freeze_offset
            .map(|t| t.as_ticks() as f32)
            .unwrap_or(0.0)
            .max(0.0),
        Some(tm) if !tm.remap_keys.is_empty() => {
            evaluate_remap(duration, &tm.remap_keys, rel).max(-1_000_000_000.0)
        }
        Some(tm) if tm.reverse => {
            integrate_speed(base_speed, duration, &tm.speed_keys, 0, duration.as_ticks())
                - integrate_speed(base_speed, duration, &tm.speed_keys, 0, rel)
        }
        Some(tm) => integrate_speed(base_speed, duration, &tm.speed_keys, 0, rel),
        None => (rel.clamp(0, duration.as_ticks().max(0)) as f64 * base_speed as f64) as f32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: &str, time: i64, value: f32) -> Keyframe {
        Keyframe {
            id: id.to_string(),
            prop: AnimProp::Opacity,
            time: MediaTime::from_ticks(time),
            value,
            easing: Easing::Linear,
        }
    }

    #[test]
    fn interpolates_and_holds() {
        assert_eq!(evaluate(&[], MediaTime::from_ticks(5)), None);
        let keys = [key("a", 0, 0.0), key("b", 100, 1.0)];
        assert_eq!(evaluate(&keys, MediaTime::from_ticks(-10)), Some(0.0));
        assert!((evaluate(&keys, MediaTime::from_ticks(50)).unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(evaluate(&keys, MediaTime::from_ticks(999)), Some(1.0));
    }

    #[test]
    fn easings_shape_curves() {
        assert!((apply_easing(0.5, Easing::EaseIn) - 0.25).abs() < 1e-6);
        assert!((apply_easing(0.5, Easing::EaseOut) - 0.75).abs() < 1e-6);
        assert_eq!(apply_easing(0.5, Easing::Step), 0.0);
        assert!((apply_easing(0.5, Easing::EaseInCubic) - 0.125).abs() < 1e-6);
        assert!((apply_easing(0.5, Easing::EaseOutCubic) - 0.875).abs() < 1e-6);
        assert!((apply_easing(0.5, Easing::Smooth) - 0.5).abs() < 1e-6);
        // CSS ease (0.25, 0.1, 0.25, 1.0) at 0.5 ≈ 0.802.
        let eased = apply_easing(
            0.5,
            Easing::Bezier {
                x1: 0.25,
                y1: 0.1,
                x2: 0.25,
                y2: 1.0,
            },
        );
        assert!((eased - 0.802).abs() < 0.005, "bezier(0.5) = {eased}");
        // Identity handles are linear.
        let linear = apply_easing(
            0.37,
            Easing::Bezier {
                x1: 0.0,
                y1: 0.0,
                x2: 1.0,
                y2: 1.0,
            },
        );
        assert!((linear - 0.37).abs() < 1e-4);
    }

    #[test]
    fn static_base_resolves_without_keys() {
        let base = ClipTransform {
            x: Some(10.0),
            rotation: Some(45.0),
            ..Default::default()
        };
        let m = resolve_motion(
            MediaTime::from_ticks(0),
            &[],
            &base,
            MediaTime::from_ticks(500),
        );
        assert_eq!(m.x, 10.0);
        assert_eq!(m.rotation, 45.0);
        assert_eq!(m.opacity, 1.0);
        assert_eq!(m.anchor_x, 0.5);
    }

    #[test]
    fn keys_override_static_base() {
        let base = ClipTransform {
            x: Some(10.0),
            ..Default::default()
        };
        let keys = [Keyframe {
            id: "k".to_string(),
            prop: AnimProp::X,
            time: MediaTime::from_ticks(0),
            value: 99.0,
            easing: Easing::Linear,
        }];
        let m = resolve_motion(
            MediaTime::from_ticks(100),
            &keys,
            &base,
            MediaTime::from_ticks(100),
        );
        assert_eq!(m.x, 99.0);
    }

    #[test]
    fn speed_ramps_integrate_exactly() {
        let dur = MediaTime::from_ticks(1000);
        let keys = vec![
            SpeedKey {
                id: "a".to_string(),
                time: MediaTime::from_ticks(0),
                speed: 1.0,
            },
            SpeedKey {
                id: "b".to_string(),
                time: MediaTime::from_ticks(1000),
                speed: 3.0,
            },
        ];
        // Trapezoid: (1+3)/2 * 1000 = 2000.
        assert!((integrate_speed(1.0, dur, &keys, 0, 1000) - 2000.0).abs() < 1e-3);
        assert!((evaluate_speed(1.0, dur, &keys, 500) - 2.0).abs() < 1e-6);
        // Reverse mirrors the integral.
        let tm = ClipTimeMap {
            reverse: true,
            speed_keys: keys,
            ..Default::default()
        };
        assert!((source_offset_for(1.0, dur, Some(&tm), 0) - 2000.0).abs() < 1e-3);
        assert!((source_offset_for(1.0, dur, Some(&tm), 1000)).abs() < 1e-3);
    }

    #[test]
    fn remap_and_freeze_precedence() {
        let dur = MediaTime::from_ticks(1000);
        let tm = ClipTimeMap {
            freeze: true,
            reverse: true,
            freeze_offset: Some(MediaTime::from_ticks(42)),
            ..Default::default()
        };
        assert_eq!(source_offset_for(1.0, dur, Some(&tm), 777), 42.0);
        let tm2 = ClipTimeMap {
            remap_keys: vec![
                RemapKey {
                    id: "a".to_string(),
                    time: MediaTime::from_ticks(0),
                    source: MediaTime::from_ticks(100),
                },
                RemapKey {
                    id: "b".to_string(),
                    time: MediaTime::from_ticks(1000),
                    source: MediaTime::from_ticks(100),
                },
            ],
            ..Default::default()
        };
        assert_eq!(source_offset_for(1.0, dur, Some(&tm2), 500), 100.0);
    }
}
