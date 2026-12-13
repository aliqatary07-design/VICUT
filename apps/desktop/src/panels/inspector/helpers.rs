//! Shared inspector helpers: selected-clip snapshot type, stepper button,
//! grade field setter, and small formatters.

use gpui::{Entity, SharedString};

use crate::components::{Button, ButtonSize};
use crate::editor::EditorState;

/// Snapshot of the selected clip driving the inspector controls.
pub(crate) struct SelectedClip {
    pub(crate) track_id: String,
    pub(crate) clip_id: String,
    pub(crate) name: String,
    pub(crate) speed: f32,
    pub(crate) volume: f32,
    pub(crate) fade_in: i64,
    pub(crate) fade_out: i64,
    pub(crate) start: i64,
    pub(crate) duration: i64,
    pub(crate) transform_x: f32,
    pub(crate) transform_y: f32,
    pub(crate) transform_scale: f32,
    pub(crate) transform_rotation: f32,
    pub(crate) transform_opacity: f32,
    pub(crate) keyframes: Vec<vicut_core::Keyframe>,
    pub(crate) compound: bool,
    pub(crate) effects: Vec<String>,
    pub(crate) text: Option<vicut_core::TextStyle>,
    pub(crate) grade: vicut_core::ColorGrade,
    /// First effect mask on the clip (Phase 2 GPU preview path).
    pub(crate) mask: Option<vicut_core::EffectMask>,
    /// Chroma-key snapshot: present + similarity/smoothness/key color.
    pub(crate) has_chroma: bool,
    pub(crate) chroma_similarity: f32,
    pub(crate) chroma_smoothness: f32,
    pub(crate) chroma_key: Option<String>,
    /// Inline 3D LUT from the clip's Lut effect, when present.
    pub(crate) lut: Option<vicut_core::LutData>,
}

/// Fade stepper increment: 0.25s in ticks.
pub(crate) const FADE_STEP_TICKS: i64 = 30_000;

pub(crate) fn fmt_factor(value: f32, suffix: &str) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text}{suffix}")
}

/// Linear gain (0..2) as a decibel readout for the volume row.
pub(crate) fn fmt_db(volume: f32) -> String {
    if volume <= 0.0 {
        "-∞ dB".to_string()
    } else {
        format!("{:+.1} dB", 20.0 * f64::from(volume).log10())
    }
}

/// Set one grade field by inspector row key (keeps the stepper loop
/// table-driven instead of five near-identical blocks).
pub(crate) fn set_grade_field(grade: &mut vicut_core::ColorGrade, key: &str, value: f32) {
    match key {
        "exposure" => grade.exposure = value,
        "brightness" => grade.brightness = value,
        "contrast" => grade.contrast = value,
        "saturation" => grade.saturation = value,
        "highlights" => grade.highlights = value,
        "shadows" => grade.shadows = value,
        "whites" => grade.whites = value,
        "blacks" => grade.blacks = value,
        "vibrance" => grade.vibrance = value,
        "tint" => grade.tint = value,
        _ => grade.temperature = value,
    }
}

/// Short label for a keyframe easing (cycles on click in the lane).
pub(crate) fn easing_short(easing: vicut_core::Easing) -> &'static str {
    use vicut_core::Easing;
    match easing {
        Easing::Linear => "Lin",
        Easing::EaseIn => "In",
        Easing::EaseOut => "Out",
        Easing::EaseInOut => "InOut",
        Easing::Step => "Step",
        Easing::EaseInCubic => "InCubic",
        Easing::EaseOutCubic => "OutCubic",
        Easing::EaseInOutCubic => "InOutCubic",
        Easing::Smooth => "Smooth",
        Easing::Bezier { .. } => "Bez",
    }
}

/// One inspector stepper button: runs `apply` on the editor and surfaces any
/// refusal (locked track, core validation) in the status line.
pub(crate) fn insp_button(
    id: String,
    label: &'static str,
    editor: Entity<EditorState>,
    track_id: String,
    clip_id: String,
    apply: impl Fn(&mut EditorState, &str, &str) -> Result<(), String> + 'static,
) -> Button {
    Button::new(SharedString::from(id), label)
        .size(ButtonSize::XSmall)
        .on_click(move |_, _, cx| {
            editor.update(cx, |editor, cx| {
                if let Err(message) = apply(editor, &track_id, &clip_id) {
                    editor.status = message;
                }
                cx.notify();
            });
        })
}
