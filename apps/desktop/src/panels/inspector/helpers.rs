//! Shared inspector helpers: selected-clip snapshot, controlled section
//! host, compact rows, stepper/icon actions, slider wiring, and small
//! formatters.

use std::collections::HashSet;

use gpui::{
    App, ClickEvent, Div, Entity, IntoElement, SharedString, WeakEntity, Window, div, prelude::*,
    px,
};

use crate::components::{Button, ButtonSize, IconButton, IconName, Label, Section, Slider};
use crate::editor::{EditorState, ScrubTarget, TextSubmitTarget};
use crate::theme::Theme;

use super::Inspector;

/// Snapshot of the selected clip driving the inspector controls.
pub(crate) struct SelectedClip {
    pub(crate) track_id: String,
    /// Kind of the track hosting the clip (drives the selection header).
    pub(crate) track_kind: vicut_core::TrackKind,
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

/// Per-render context shared by the inspector tab builders: the editor
/// handle, a copy of the active theme, and the owning Inspector entity for
/// controlled section expansion.
pub(crate) struct SectionHost {
    pub(crate) editor: Entity<EditorState>,
    pub(crate) theme: Theme,
    pub(crate) locale: vicut_text::Locale,
    weak: WeakEntity<Inspector>,
    expanded: HashSet<&'static str>,
}

impl SectionHost {
    pub(crate) fn new(
        editor: Entity<EditorState>,
        theme: Theme,
        weak: WeakEntity<Inspector>,
        expanded: HashSet<&'static str>,
        locale: vicut_text::Locale,
    ) -> Self {
        Self {
            editor,
            theme,
            locale,
            weak,
            expanded,
        }
    }

    /// Controlled collapsible section: the expanded state lives on the
    /// Inspector entity and is updated through a weak handle, so the toggle
    /// closure never keeps the panel alive by itself.
    pub(crate) fn section(
        &self,
        id: &'static str,
        title: &'static str,
        child: impl IntoElement,
    ) -> Section {
        let weak = self.weak.clone();
        Section::new(id, title)
            .expanded(self.expanded.contains(id))
            .on_toggle(move |_: &mut Window, cx: &mut App| {
                let _ = weak.update(cx, |inspector, cx| {
                    inspector.toggle_section(id);
                    cx.notify();
                });
            })
            .child(child)
    }
}

/// Compact inspector row: a hoverable card on the small radius scale.
pub(crate) fn insp_row(theme: &Theme) -> Div {
    let colors = theme.colors;
    div()
        .flex()
        .items_center()
        .gap_2()
        .min_h(px(28.0))
        .px_2()
        .py_1()
        .rounded(theme.radii.sm)
        .hover(move |style| style.bg(colors.panel_elevated))
}

/// Fixed-width row label so control columns line up across rows.
pub(crate) fn field_label(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .w(px(72.0))
        .child(Label::new(text).muted())
}

/// Inline exact-value editor shown while a scrub field is being typed into.
pub(crate) fn scrub_input_row(state: &EditorState) -> Option<Div> {
    if matches!(state.text_target(), TextSubmitTarget::Scrub(_)) && state.text_input_focused {
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(Label::new(state.t(vicut_text::StrKey::Value)).muted())
                .child(div().w(px(140.0)).child(state.scrub_input())),
        )
    } else {
        None
    }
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

/// Icon for a track kind (selection header and lane rows).
pub(crate) fn kind_icon(kind: vicut_core::TrackKind) -> IconName {
    match kind {
        vicut_core::TrackKind::Audio => IconName::Audio,
        vicut_core::TrackKind::Overlay => IconName::Grid,
        vicut_core::TrackKind::Main => IconName::Media,
    }
}

/// Short human label for a track kind.
pub(crate) fn kind_label(kind: vicut_core::TrackKind, locale: vicut_text::Locale) -> &'static str {
    use vicut_text::StrKey;
    match kind {
        vicut_core::TrackKind::Audio => vicut_text::translate(StrKey::AudioTab, locale),
        vicut_core::TrackKind::Overlay => vicut_text::translate(StrKey::Overlay, locale),
        vicut_core::TrackKind::Main => vicut_text::translate(StrKey::VideoTab, locale),
    }
}

/// One inspector stepper button: runs `apply` on the editor and surfaces any
/// refusal (locked track, core validation) in the status line.
pub(crate) fn insp_button(
    id: String,
    label: impl Into<SharedString>,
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

/// Icon counterpart of [`insp_button`]: a compact action that surfaces
/// editor refusals in the status line.
pub(crate) fn insp_icon(
    id: String,
    icon: IconName,
    label: impl Into<SharedString>,
    active: bool,
    editor: Entity<EditorState>,
    apply: impl Fn(&mut EditorState) -> Result<(), String> + 'static,
) -> IconButton {
    IconButton::new(SharedString::from(id), icon, label)
        .active(active)
        .on_click(move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            editor.update(cx, |editor, cx| {
                if let Err(message) = apply(editor) {
                    editor.status = message;
                }
                cx.notify();
            });
        })
}

/// Slider change handler routed through the same journaled scrub apply as
/// the numeric fields (`apply_scrub_final`), so a slider never invents state.
pub(crate) fn scrub_on_change(
    editor: Entity<EditorState>,
    target: ScrubTarget,
) -> impl Fn(f64, &mut Window, &mut App) + 'static {
    move |value: f64, _: &mut Window, cx: &mut App| {
        editor.update(cx, |editor, cx| {
            if let Err(message) = editor.apply_scrub_final(&target, value) {
                editor.status = message;
            }
            cx.notify();
        });
    }
}

/// Configured value slider bound to one [`ScrubTarget`].
pub(crate) fn scrub_slider(
    id: &'static str,
    editor: Entity<EditorState>,
    target: ScrubTarget,
    min: f64,
    max: f64,
    step: f64,
    value: f64,
    format: impl Fn(f64) -> SharedString + 'static,
) -> Slider {
    Slider::new(id)
        .min(min)
        .max(max)
        .step(step)
        .value(value)
        .format_value(format)
        .on_change(scrub_on_change(editor, target))
}
