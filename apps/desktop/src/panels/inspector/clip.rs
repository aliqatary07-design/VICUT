//! Selected-clip inspector: snapshot of the selection plus the
//! clip/transform/text editing controls.

use gpui::{Div, Entity, div, prelude::*, px};

use crate::components::{Label, scrub_number};
use crate::editor::{EditorState, ScrubTarget, TransformField};

use super::helpers::{FADE_STEP_TICKS, SelectedClip, fmt_db, fmt_factor, insp_button};

pub(crate) fn snapshot(state: &EditorState) -> Option<SelectedClip> {
    let project = &state.project;
    let selected: Option<SelectedClip> = state.timeline.selection.first().and_then(|id| {
        [&project.tracks.main]
            .into_iter()
            .chain(project.tracks.overlay.iter())
            .chain(project.tracks.audio.iter())
            .find(|t| t.clips.iter().any(|c| c.id == *id))
            .and_then(|t| {
                t.clips.iter().find(|c| c.id == *id).map(|c| SelectedClip {
                    track_id: t.id.clone(),
                    clip_id: c.id.clone(),
                    name: c.name.clone(),
                    speed: c.speed,
                    volume: c.volume,
                    fade_in: c.fade_in.as_ticks(),
                    fade_out: c.fade_out.as_ticks(),
                    start: c.start.as_ticks(),
                    duration: c.duration.as_ticks(),
                    transform_x: c.transform.x.unwrap_or(0.0),
                    transform_y: c.transform.y.unwrap_or(0.0),
                    transform_scale: c.transform.scale.unwrap_or(1.0)
                        * c.transform.scale_x.unwrap_or(1.0),
                    transform_rotation: c.transform.rotation.unwrap_or(0.0),
                    transform_opacity: c.transform.opacity.unwrap_or(1.0),
                    keyframes: c.keyframes.clone(),
                    compound: c.compound.is_some(),
                    text: c.text.clone(),
                    grade: vicut_core::ColorGrade::from_effects(&c.effects),
                    mask: c.effects.iter().find_map(|e| e.mask.clone()),
                    has_chroma: c
                        .effects
                        .iter()
                        .any(|e| e.effect_type == vicut_core::EffectType::Chroma),
                    chroma_similarity: c
                        .effects
                        .iter()
                        .find(|e| e.effect_type == vicut_core::EffectType::Chroma)
                        .map(|e| e.amount)
                        .unwrap_or(0.35),
                    chroma_smoothness: c
                        .effects
                        .iter()
                        .find(|e| e.effect_type == vicut_core::EffectType::Chroma)
                        .and_then(|e| e.params.as_ref())
                        .and_then(|p| p.smooth)
                        .unwrap_or(0.15),
                    chroma_key: c
                        .effects
                        .iter()
                        .find(|e| e.effect_type == vicut_core::EffectType::Chroma)
                        .and_then(|e| e.params.as_ref())
                        .and_then(|p| p.color.clone()),
                    lut: c
                        .effects
                        .iter()
                        .find_map(|e| e.params.as_ref().and_then(|p| p.lut.clone())),
                    effects: c
                        .effects
                        .iter()
                        .map(|e| format!("{:?}", e.effect_type))
                        .collect(),
                })
            })
    });
    selected
}

pub(crate) fn controls(
    state: &EditorState,
    editor: Entity<EditorState>,
    selected: Option<&SelectedClip>,
) -> (Div, Div) {
    // Interactive controls for the selected clip (empty when none).
    let mut clip_controls = div().flex().flex_col().gap_2();
    let mut audio_controls = div().flex().flex_col().gap_2();
    if let Some(sel) = selected {
        let editor = editor.clone();
        let track_id = sel.track_id.clone();
        let clip_id = sel.clip_id.clone();
        let playhead = state.timeline.playhead_ticks;

        if matches!(
            state.text_target(),
            crate::editor::TextSubmitTarget::Scrub(_)
        ) && state.text_input_focused
        {
            clip_controls = clip_controls.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(Label::new("Value").muted())
                    .child(div().w(px(140.0)).child(state.scrub_input())),
            );
        }
        clip_controls = clip_controls.child(Label::new("Clip").muted()).child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .child(insp_button(
                    format!("insp-split-{clip_id}"),
                    "Split at Playhead",
                    editor.clone(),
                    track_id.clone(),
                    clip_id.clone(),
                    move |e, t, c| e.split_clip_at(t, c, playhead).map(|_| ()),
                ))
                .child(insp_button(
                    format!("insp-delete-{clip_id}"),
                    "Delete Clip",
                    editor.clone(),
                    track_id.clone(),
                    clip_id.clone(),
                    move |e, t, c| e.remove_clip(t, c),
                ))
                .child(insp_button(
                    format!("insp-link-{clip_id}"),
                    "Link",
                    editor.clone(),
                    track_id.clone(),
                    clip_id.clone(),
                    move |e, _t, _c| e.link_selected_clips(),
                ))
                .child(insp_button(
                    format!("insp-unlink-{clip_id}"),
                    "Unlink",
                    editor.clone(),
                    track_id.clone(),
                    clip_id.clone(),
                    move |e, _t, _c| e.unlink_selected_clips(),
                )),
        );

        // Transform scrub rows (Phase 3 direct manipulation):
        // drag scrubs live + one undo on mouse-up, right-click
        // resets, double-click types the exact value.
        clip_controls = clip_controls.child(Label::new("Transform").muted());
        for (index, (field, label, text)) in [
            (
                TransformField::X,
                "Position X",
                format!("{:.0}", sel.transform_x),
            ),
            (
                TransformField::Y,
                "Position Y",
                format!("{:.0}", sel.transform_y),
            ),
            (
                TransformField::Scale,
                "Scale",
                fmt_factor(sel.transform_scale, "×"),
            ),
            (
                TransformField::Rotation,
                "Rotation",
                format!("{:.0}°", sel.transform_rotation),
            ),
            (
                TransformField::Opacity,
                "Opacity",
                format!("{:.0}%", sel.transform_opacity * 100.0),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            clip_controls = clip_controls.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(Label::new(label).muted())
                    .child(scrub_number(
                        ("insp-transform", index),
                        editor.clone(),
                        ScrubTarget::Transform {
                            track: track_id.clone(),
                            clip: clip_id.clone(),
                            field,
                        },
                        text,
                    )),
            );
        }

        let mut speed_row = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(Label::new(format!("Speed {}", fmt_factor(sel.speed, "×"))).muted());
        speed_row = speed_row.child(scrub_number(
            ("insp-speed", 0),
            editor.clone(),
            ScrubTarget::Speed {
                track: track_id.clone(),
                clip: clip_id.clone(),
            },
            fmt_factor(sel.speed, "×"),
        ));
        for (suffix, label, value) in [
            ("m025", "-0.25x", sel.speed - 0.25),
            ("p05", "0.5x", 0.5f32),
            ("p10", "1x", 1.0),
            ("p15", "1.5x", 1.5),
            ("p20", "2x", 2.0),
            ("p025", "+0.25x", sel.speed + 0.25),
        ] {
            speed_row = speed_row.child(insp_button(
                format!("insp-speed-{suffix}-{clip_id}"),
                label,
                editor.clone(),
                track_id.clone(),
                clip_id.clone(),
                move |e, t, c| e.set_clip_speed(t, c, value),
            ));
        }
        clip_controls = clip_controls.child(speed_row);

        let mut volume_row = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                Label::new(format!(
                    "Volume {} ({})",
                    fmt_factor(sel.volume * 100.0, "%"),
                    fmt_db(sel.volume)
                ))
                .muted(),
            );
        for (suffix, label, value) in [
            ("m10", "-10%", sel.volume - 0.10),
            ("p0", "0%", 0.0f32),
            ("p50", "50%", 0.5),
            ("p100", "100%", 1.0),
            ("p150", "150%", 1.5),
            ("p10", "+10%", sel.volume + 0.10),
        ] {
            volume_row = volume_row.child(insp_button(
                format!("insp-volume-{suffix}-{clip_id}"),
                label,
                editor.clone(),
                track_id.clone(),
                clip_id.clone(),
                move |e, t, c| e.set_clip_volume(t, c, value),
            ));
        }
        volume_row = volume_row.child(scrub_number(
            ("insp-volume", 0),
            editor.clone(),
            ScrubTarget::Volume {
                track: track_id.clone(),
                clip: clip_id.clone(),
            },
            fmt_factor(sel.volume * 100.0, "%"),
        ));
        audio_controls = audio_controls.child(volume_row);

        if sel.compound {
            // Core gives compound parents no fades of their own.
            audio_controls = audio_controls
                .child(Label::new("Compound clip — fades live on its children.").muted());
        } else {
            for (key, label, current, other) in [
                ("in", "Fade In", sel.fade_in, sel.fade_out),
                ("out", "Fade Out", sel.fade_out, sel.fade_in),
            ] {
                let mut row = div().flex().flex_none().items_center().gap_1().child(
                    Label::new(format!("{label} {:.2}s", current as f64 / 120_000.0)).muted(),
                );
                for (suffix, delta) in [("m", -FADE_STEP_TICKS), ("p", FADE_STEP_TICKS)] {
                    let (fade_in, fade_out) = if key == "in" {
                        ((current + delta).clamp(0, sel.duration), other)
                    } else {
                        (other, (current + delta).clamp(0, sel.duration))
                    };
                    row = row.child(insp_button(
                        format!("insp-fade-{key}{suffix}-{clip_id}"),
                        if delta < 0 { "-0.25s" } else { "+0.25s" },
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, t, c| e.set_clip_fades(t, c, fade_in, fade_out),
                    ));
                }
                audio_controls = audio_controls.child(row);
            }
        }

        if let Some(style) = &sel.text {
            clip_controls = clip_controls.child(Label::new("Text").muted());
            let shown: String = style.text.chars().take(28).collect();
            clip_controls = clip_controls.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(Label::new(format!("Text: {shown}")))
                    .child(insp_button(
                        format!("insp-text-cycle-{clip_id}"),
                        "Cycle",
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, t, c| e.cycle_clip_text(t, c),
                    )),
            );
            {
                // Full text editing via the shared TextInput (Enter
                // commits as one undo step, Esc cancels).
                let focus_editor = editor.clone();
                let focus_target = crate::editor::TextSubmitTarget::TextClip {
                    track: track_id.clone(),
                    clip: clip_id.clone(),
                };
                clip_controls = clip_controls.child(
                    div()
                        .on_mouse_down(gpui::MouseButton::Left, move |_event, window, cx| {
                            let target = focus_target.clone();
                            focus_editor.update(cx, |e, cx| {
                                e.focus_text_input(&target, window, cx);
                                cx.notify();
                            });
                        })
                        .child(state.text_clip_input()),
                );
            }
            let size_minus = style.clone();
            let size_plus = style.clone();
            clip_controls = clip_controls.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(
                        Label::new(format!("Size {}px", style.font_size_px.round() as i64)).muted(),
                    )
                    .child(insp_button(
                        format!("insp-text-size-m-{clip_id}"),
                        "-4px",
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, t, c| {
                            let mut next = size_minus.clone();
                            next.font_size_px = (next.font_size_px - 4.0).clamp(8.0, 500.0);
                            e.set_clip_text_style(t, c, next)
                        },
                    ))
                    .child(insp_button(
                        format!("insp-text-size-p-{clip_id}"),
                        "+4px",
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, t, c| {
                            let mut next = size_plus.clone();
                            next.font_size_px = (next.font_size_px + 4.0).clamp(8.0, 500.0);
                            e.set_clip_text_style(t, c, next)
                        },
                    )),
            );
            let mut color_row = div().flex().flex_none().items_center().gap_1();
            for (key, label, hex) in [
                ("indigo", "Indigo", "#4F46E5"),
                ("ice", "Ice", "#F8FAFC"),
                ("amber", "Amber", "#F59E0B"),
                ("black", "Black", "#000000"),
            ] {
                let base = style.clone();
                color_row = color_row.child(insp_button(
                    format!("insp-text-color-{key}-{clip_id}"),
                    label,
                    editor.clone(),
                    track_id.clone(),
                    clip_id.clone(),
                    move |e, t, c| {
                        let mut next = base.clone();
                        next.color = hex.to_string();
                        e.set_clip_text_style(t, c, next)
                    },
                ));
            }
            clip_controls = clip_controls.child(color_row);
            for (yi, y) in [0.12f32, 0.5, 0.88].into_iter().enumerate() {
                let mut grid_row = div().flex().flex_none().items_center().gap_1();
                for (xi, x) in [0.08f32, 0.5, 0.92].into_iter().enumerate() {
                    let label = ["↖", "↑", "↗", "←", "●", "→", "↙", "↓", "↘"][yi * 3 + xi];
                    let base = style.clone();
                    grid_row = grid_row.child(insp_button(
                        format!("insp-text-pos-{xi}-{yi}-{clip_id}"),
                        label,
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, t, c| {
                            let mut next = base.clone();
                            next.position = vicut_core::TextPosition { x, y };
                            next.anchor = Some(vicut_core::TextPosition { x: 0.5, y: 0.5 });
                            e.set_clip_text_style(t, c, next)
                        },
                    ));
                }
                clip_controls = clip_controls.child(grid_row);
            }
            let box_base = style.clone();
            let box_on = style.background.is_some();
            clip_controls =
                clip_controls.child(div().flex().flex_none().items_center().gap_1().child(
                    insp_button(
                        format!("insp-text-box-{clip_id}"),
                        if box_on { "Box: On" } else { "Box: Off" },
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, t, c| {
                            let mut next = box_base.clone();
                            next.background = if next.background.is_some() {
                                None
                            } else {
                                Some(vicut_core::TextBackground {
                                    color: "#000000".to_string(),
                                    padding_px: Some(10.0),
                                    radius_px: Some(6.0),
                                })
                            };
                            e.set_clip_text_style(t, c, next)
                        },
                    ),
                ));
        }

        if let Some((transition_id, duration_ticks)) = state.transition_at_playhead() {
            let minus_id = transition_id.clone();
            let plus_id = transition_id.clone();
            let remove_id = transition_id.clone();
            clip_controls = clip_controls.child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(
                        Label::new(format!(
                            "Transition {:.2}s",
                            duration_ticks as f64 / 120_000.0
                        ))
                        .muted(),
                    )
                    .child(insp_button(
                        format!("insp-transition-m-{transition_id}"),
                        "-0.1s",
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, _t, _c| e.set_transition_duration(&minus_id, -12_000),
                    ))
                    .child(insp_button(
                        format!("insp-transition-p-{transition_id}"),
                        "+0.1s",
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, _t, _c| e.set_transition_duration(&plus_id, 12_000),
                    ))
                    .child(insp_button(
                        format!("insp-transition-x-{transition_id}"),
                        "Remove",
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, _t, _c| e.remove_transition_by_id(&remove_id),
                    )),
            );
        }
    }
    (clip_controls, audio_controls)
}
