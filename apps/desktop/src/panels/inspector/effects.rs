//! Effects tab: grade rows, keyframe lane, transition summary, and the
//! mask/chroma/LUT section wiring.

use gpui::{AnyElement, Entity, div, prelude::*, px};

use crate::components::{Label, scrub_number};
use crate::editor::{EditorState, ScrubTarget};

use super::helpers::{SelectedClip, easing_short, insp_button, set_grade_field};
use super::overlays;
use vicut_core::Project;

pub(crate) fn tab(
    state: &EditorState,
    project: &Project,
    editor: Entity<EditorState>,
    selected: Option<&SelectedClip>,
) -> AnyElement {
    match selected {
        Some(sel) => {
            let editor = editor.clone();
            let track_id = sel.track_id.clone();
            let clip_id = sel.clip_id.clone();
            let mut rows = div().flex().flex_col().gap_2();
            for (grade_index, (key, label, current, step, min, max, identity)) in [
                (
                    "exposure",
                    "Exposure",
                    sel.grade.exposure,
                    0.1,
                    -3.0,
                    3.0,
                    0.0,
                ),
                (
                    "brightness",
                    "Brightness",
                    sel.grade.brightness,
                    0.05,
                    0.0,
                    2.0,
                    1.0,
                ),
                (
                    "contrast",
                    "Contrast",
                    sel.grade.contrast,
                    0.05,
                    0.0,
                    2.0,
                    1.0,
                ),
                (
                    "saturation",
                    "Saturation",
                    sel.grade.saturation,
                    0.05,
                    0.0,
                    2.0,
                    1.0,
                ),
                (
                    "temperature",
                    "Temperature",
                    sel.grade.temperature,
                    0.1,
                    -1.0,
                    1.0,
                    0.0,
                ),
                (
                    "highlights",
                    "Highlights",
                    sel.grade.highlights,
                    0.05,
                    -1.0,
                    1.0,
                    0.0,
                ),
                (
                    "shadows",
                    "Shadows",
                    sel.grade.shadows,
                    0.05,
                    -1.0,
                    1.0,
                    0.0,
                ),
                ("whites", "Whites", sel.grade.whites, 0.05, -1.0, 1.0, 0.0),
                ("blacks", "Blacks", sel.grade.blacks, 0.05, -1.0, 1.0, 0.0),
                (
                    "vibrance",
                    "Vibrance",
                    sel.grade.vibrance,
                    0.05,
                    -1.0,
                    1.0,
                    0.0,
                ),
                ("tint", "Tint", sel.grade.tint, 0.05, -1.0, 1.0, 0.0),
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
                rows = rows.child(
                    div()
                        .flex()
                        .flex_none()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(Label::new(format!("{label} {current:.2}")).muted())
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
                            move |e, t, c| e.set_clip_grade(t, c, minus_grade),
                        ))
                        .child(insp_button(
                            format!("insp-grade-{key}p-{clip_id}"),
                            "+",
                            editor.clone(),
                            track_id.clone(),
                            clip_id.clone(),
                            move |e, t, c| e.set_clip_grade(t, c, plus_grade),
                        ))
                        .child(insp_button(
                            format!("insp-grade-{key}r-{clip_id}"),
                            "Reset",
                            editor.clone(),
                            track_id.clone(),
                            clip_id.clone(),
                            move |e, t, c| e.set_clip_grade(t, c, reset_grade),
                        )),
                );
            }
            rows = rows.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(insp_button(
                        format!("insp-grade-all-{clip_id}"),
                        "Reset all",
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, t, c| e.set_clip_grade(t, c, vicut_core::ColorGrade::default()),
                    )),
            );
            // Keyframe lane (Phase 3): diamond toggle at
            // the playhead per property; chips cycle the
            // easing (Linear..Bezier) or delete (×).
            if matches!(
                state.text_target(),
                crate::editor::TextSubmitTarget::Scrub(_)
            ) && state.text_input_focused
            {
                rows = rows.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .child(Label::new("Value").muted())
                        .child(div().w(px(140.0)).child(state.scrub_input())),
                );
            }
            rows = rows.child(Label::new("Keyframes").muted());
            {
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
                    let mut row = div()
                        .flex()
                        .flex_none()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(Label::new(format!("{prop:?}")).muted())
                        .child(insp_button(
                            format!("insp-kf-toggle-{prop_index}-{clip_id}"),
                            if has_at_playhead { "◆" } else { "◇" },
                            editor.clone(),
                            track_id.clone(),
                            clip_id.clone(),
                            move |e, t, c| e.toggle_keyframe_at_playhead(t, c, prop),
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
                            .child(insp_button(
                                format!("insp-kf-del-{}-{clip_id}", kf.id),
                                "×",
                                editor.clone(),
                                track_id.clone(),
                                clip_id.clone(),
                                move |e, t, c| e.delete_keyframe_by_id(t, c, &kf_id),
                            ));
                    }
                    rows = rows.child(row);
                }
            }
            if let Some(tr) = project.transitions.iter().find(|t| {
                t.track_id == sel.track_id
                    && t.at.as_ticks() >= sel.start
                    && t.at.as_ticks() <= sel.start + sel.duration.max(0)
            }) {
                rows = rows.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .child(Label::new("Transition").muted())
                        .child(scrub_number(
                            ("insp-transition", 0),
                            editor.clone(),
                            ScrubTarget::TransitionDuration {
                                track: sel.track_id.clone(),
                                at_ticks: tr.at.as_ticks(),
                            },
                            format!("{:.2}s", tr.duration.as_ticks() as f64 / 120_000.0),
                        )),
                );
            }
            if !sel.effects.is_empty() {
                rows =
                    rows.child(Label::new(format!("Effects: {}", sel.effects.join(", "))).muted());
            }
            rows = overlays::rows(rows, sel, editor.clone(), track_id.clone(), clip_id.clone());
            rows.into_any_element()
        }
        None => Label::new("Nothing selected — click a clip in the timeline.")
            .muted()
            .into_any_element(),
    }
}
