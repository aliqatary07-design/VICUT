//! Effects tab: color adjust rows, keyframe lane, applied-effect summary,
//! and the mask/chroma/LUT sections.

use gpui::{AnyElement, SharedString, div, prelude::*};
use vicut_text::{Locale, StrKey, translate};

use crate::components::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, EmptyState, Icon, IconName,
    scrub_number,
};
use crate::editor::{EditorState, ScrubTarget};

use super::helpers::{
    SectionHost, SelectedClip, easing_short, field_label, insp_button, insp_icon, insp_row,
    scrub_input_row, set_grade_field,
};
use super::overlays;

pub(crate) fn tab(
    state: &EditorState,
    project: &vicut_core::Project,
    host: &SectionHost,
    selected: Option<&SelectedClip>,
) -> AnyElement {
    let Some(sel) = selected else {
        return EmptyState::new(translate(StrKey::NoClipSelected, host.locale))
            .icon(Icon::new(IconName::Effects).size(24.0))
            .description(translate(StrKey::SelectClipEffectsHint, host.locale))
            .into_any_element();
    };
    let locale = host.locale;
    let theme = host.theme;
    let editor = host.editor.clone();
    let track_id = sel.track_id.clone();
    let clip_id = sel.clip_id.clone();

    let mut column = div().flex().flex_col().gap_2();

    // Color and adjust.
    let mut adjust = div().flex().flex_col().gap_1();
    if let Some(row) = scrub_input_row(state) {
        adjust = adjust.child(row);
    }
    for (grade_index, (key, label, current, step, min, max, identity)) in [
        (
            "exposure",
            StrKey::Exposure,
            sel.grade.exposure,
            0.1,
            -3.0,
            3.0,
            0.0,
        ),
        (
            "brightness",
            StrKey::Brightness,
            sel.grade.brightness,
            0.05,
            0.0,
            2.0,
            1.0,
        ),
        (
            "contrast",
            StrKey::Contrast,
            sel.grade.contrast,
            0.05,
            0.0,
            2.0,
            1.0,
        ),
        (
            "saturation",
            StrKey::Saturation,
            sel.grade.saturation,
            0.05,
            0.0,
            2.0,
            1.0,
        ),
        (
            "temperature",
            StrKey::Temperature,
            sel.grade.temperature,
            0.1,
            -1.0,
            1.0,
            0.0,
        ),
        (
            "highlights",
            StrKey::Highlights,
            sel.grade.highlights,
            0.05,
            -1.0,
            1.0,
            0.0,
        ),
        (
            "shadows",
            StrKey::Shadows,
            sel.grade.shadows,
            0.05,
            -1.0,
            1.0,
            0.0,
        ),
        (
            "whites",
            StrKey::Whites,
            sel.grade.whites,
            0.05,
            -1.0,
            1.0,
            0.0,
        ),
        (
            "blacks",
            StrKey::Blacks,
            sel.grade.blacks,
            0.05,
            -1.0,
            1.0,
            0.0,
        ),
        (
            "vibrance",
            StrKey::Vibrance,
            sel.grade.vibrance,
            0.05,
            -1.0,
            1.0,
            0.0,
        ),
        ("tint", StrKey::Tint, sel.grade.tint, 0.05, -1.0, 1.0, 0.0),
    ]
    .into_iter()
    .enumerate()
    {
        let mut minus_grade = sel.grade.clone();
        set_grade_field(&mut minus_grade, key, (current - step).clamp(min, max));
        let mut plus_grade = sel.grade.clone();
        set_grade_field(&mut plus_grade, key, (current + step).clamp(min, max));
        let mut reset_grade = sel.grade.clone();
        set_grade_field(&mut reset_grade, key, identity);
        adjust = adjust.child(
            insp_row(&theme)
                .child(field_label(translate(label, locale)))
                .child(scrub_number(
                    ("insp-grade-scrub", grade_index),
                    editor.clone(),
                    ScrubTarget::Grade {
                        track: track_id.clone(),
                        clip: clip_id.clone(),
                        field: key,
                    },
                    format!("{current:.2}"),
                ))
                .child(insp_button(
                    format!("insp-grade-{key}m-{clip_id}"),
                    "-",
                    editor.clone(),
                    track_id.clone(),
                    clip_id.clone(),
                    move |e, t, c| e.set_clip_grade(t, c, minus_grade.clone()),
                ))
                .child(insp_button(
                    format!("insp-grade-{key}p-{clip_id}"),
                    "+",
                    editor.clone(),
                    track_id.clone(),
                    clip_id.clone(),
                    move |e, t, c| e.set_clip_grade(t, c, plus_grade.clone()),
                ))
                .child(insp_icon(
                    format!("insp-grade-{key}r-{clip_id}"),
                    IconName::Undo,
                    translate(StrKey::ResetField, locale),
                    false,
                    editor.clone(),
                    {
                        let track_id = track_id.clone();
                        let clip_id = clip_id.clone();
                        move |e| e.set_clip_grade(&track_id, &clip_id, reset_grade.clone())
                    },
                )),
        );
    }
    adjust = adjust.child(
        Button::new(
            SharedString::from(format!("insp-grade-all-{clip_id}")),
            translate(StrKey::ResetAll, locale),
        )
        .size(ButtonSize::XSmall)
        .variant(ButtonVariant::Secondary)
        .on_click({
            let editor = editor.clone();
            let track_id = track_id.clone();
            let clip_id = clip_id.clone();
            move |_, _, cx| {
                editor.update(cx, |e, cx| {
                    if let Err(message) =
                        e.set_clip_grade(&track_id, &clip_id, vicut_core::ColorGrade::default())
                    {
                        e.status = message;
                    }
                    cx.notify();
                });
            }
        }),
    );
    column =
        column.child(host.section("effects-adjust", translate(StrKey::Adjust, locale), adjust));

    // Keyframe lane: diamond toggle at the playhead per property; chips
    // cycle the easing or delete the keyframe.
    let mut keyframes = div().flex().flex_col().gap_1();
    let rel = (state.timeline.playhead_ticks - sel.start).clamp(0, sel.duration.max(0));
    for (prop_index, prop) in [
        vicut_core::AnimProp::Opacity,
        vicut_core::AnimProp::Scale,
        vicut_core::AnimProp::ScaleX,
        vicut_core::AnimProp::ScaleY,
        vicut_core::AnimProp::X,
        vicut_core::AnimProp::Y,
        vicut_core::AnimProp::Rotation,
    ]
    .into_iter()
    .enumerate()
    {
        let has_at_playhead = sel
            .keyframes
            .iter()
            .any(|k| k.prop == prop && k.time.as_ticks() == rel);
        let mut row = insp_row(&theme)
            .child(field_label(anim_prop_label(prop, locale)))
            .child(insp_icon(
                format!("insp-kf-toggle-{prop_index}-{clip_id}"),
                if has_at_playhead {
                    IconName::Close
                } else {
                    IconName::Plus
                },
                translate(StrKey::ToggleKeyframe, locale),
                has_at_playhead,
                editor.clone(),
                {
                    let track_id = track_id.clone();
                    let clip_id = clip_id.clone();
                    move |e| e.toggle_keyframe_at_playhead(&track_id, &clip_id, prop)
                },
            ));
        for kf in sel.keyframes.iter().filter(|k| k.prop == prop) {
            let kf_id = kf.id.clone();
            let ease_id = kf.id.clone();
            row = row
                .child(insp_button(
                    format!("insp-kf-ease-{}-{clip_id}", kf.id),
                    easing_short(kf.easing),
                    editor.clone(),
                    track_id.clone(),
                    clip_id.clone(),
                    move |e, t, c| e.cycle_keyframe_easing(t, c, &ease_id),
                ))
                .child(insp_icon(
                    format!("insp-kf-del-{}-{clip_id}", kf.id),
                    IconName::Delete,
                    translate(StrKey::DeleteKeyframe, locale),
                    false,
                    editor.clone(),
                    {
                        let track_id = track_id.clone();
                        let clip_id = clip_id.clone();
                        move |e| e.delete_keyframe_by_id(&track_id, &clip_id, &kf_id)
                    },
                ));
        }
        keyframes = keyframes.child(row);
    }
    column = column.child(host.section(
        "effects-keyframes",
        translate(StrKey::Keyframes, locale),
        keyframes,
    ));

    // Transition overlapping this clip: exact duration scrub (kept from the
    // old effects tab; the video tab also edits the transition at the
    // playhead).
    if let Some(tr) = project.transitions.iter().find(|t| {
        t.track_id == sel.track_id
            && t.at.as_ticks() >= sel.start
            && t.at.as_ticks() <= sel.start + sel.duration.max(0)
    }) {
        let row = insp_row(&theme)
            .child(field_label(translate(StrKey::Duration, locale)))
            .child(scrub_number(
                ("insp-transition", 0),
                editor,
                ScrubTarget::TransitionDuration {
                    track: sel.track_id.clone(),
                    at_ticks: tr.at.as_ticks(),
                },
                format!("{:.2}s", tr.duration.as_ticks() as f64 / 120_000.0),
            ));
        column =
            column.child(host.section("transition", translate(StrKey::Transition, locale), row));
    }

    // Applied effect types.
    if !sel.effects.is_empty() {
        column = column.child(
            host.section(
                "effects-applied",
                translate(StrKey::EffectsLabel, locale),
                div().flex().flex_wrap().gap_1().children(
                    sel.effects
                        .iter()
                        .map(|name| Badge::new(name.clone()).variant(BadgeVariant::Secondary)),
                ),
            ),
        );
    }

    column = overlays::rows(column, host, sel);
    column.into_any_element()
}

/// Localized label for a keyframe property row (`AnchorX/AnchorY` rows are
/// not shown in the lane today, so they keep their debug name).
fn anim_prop_label(prop: vicut_core::AnimProp, locale: Locale) -> String {
    let key = match prop {
        vicut_core::AnimProp::Opacity => StrKey::Opacity,
        vicut_core::AnimProp::Scale => StrKey::Scale,
        vicut_core::AnimProp::ScaleX => StrKey::ScaleX,
        vicut_core::AnimProp::ScaleY => StrKey::ScaleY,
        vicut_core::AnimProp::X => StrKey::PositionX,
        vicut_core::AnimProp::Y => StrKey::PositionY,
        vicut_core::AnimProp::Rotation => StrKey::Rotation,
        vicut_core::AnimProp::AnchorX | vicut_core::AnimProp::AnchorY => {
            return format!("{prop:?}");
        }
    };
    translate(key, locale).to_string()
}
