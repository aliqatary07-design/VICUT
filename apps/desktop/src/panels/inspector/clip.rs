//! Selected-clip inspector tabs: clip actions, transform, speed, text and
//! transition (video), plus volume and fades (audio).

use gpui::{AnyElement, Div, Entity, SharedString, div, prelude::*};

use crate::components::{EmptyState, Icon, IconName, Label, scrub_number};
use crate::editor::{EditorState, ScrubTarget, TransformField};

use super::helpers::{
    FADE_STEP_TICKS, SectionHost, SelectedClip, field_label, fmt_db, fmt_factor, insp_button,
    insp_icon, insp_row, scrub_input_row, scrub_slider,
};
use super::tracks;

/// Text-content color presets written into the project model. These are
/// clip content (the rendered caption color), not UI chrome, so they stay
/// fixed instead of following the theme.
const TEXT_COLORS: [(&'static str, &'static str, &'static str); 4] = [
    ("indigo", "Indigo", "#4F46E5"),
    ("ice", "Ice", "#F8FAFC"),
    ("amber", "Amber", "#F59E0B"),
    ("black", "Black", "#000000"),
];

/// Default caption box fill (clip content, see [`TEXT_COLORS`]).
const TEXT_BOX_COLOR: &str = "#000000";

pub(crate) fn snapshot(state: &EditorState) -> Option<SelectedClip> {
    let project = &state.project;
    state.timeline.selection.first().and_then(|id| {
        [&project.tracks.main]
            .into_iter()
            .chain(project.tracks.overlay.iter())
            .chain(project.tracks.audio.iter())
            .find(|t| t.clips.iter().any(|c| c.id == *id))
            .and_then(|t| {
                t.clips.iter().find(|c| c.id == *id).map(|c| SelectedClip {
                    track_id: t.id.clone(),
                    track_kind: t.kind,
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
    })
}

pub(crate) fn video_tab(
    state: &EditorState,
    project: &vicut_core::Project,
    host: &SectionHost,
    selected: Option<&SelectedClip>,
) -> AnyElement {
    let Some(sel) = selected else {
        return EmptyState::new("No clip selected")
            .icon(Icon::new(IconName::Media).size(24.0))
            .description("Select a clip in the timeline to edit its properties.")
            .into_any_element();
    };
    let theme = host.theme;
    let editor = host.editor.clone();
    let track_id = sel.track_id.clone();
    let clip_id = sel.clip_id.clone();
    let playhead = state.timeline.playhead_ticks;

    let mut column = div().flex().flex_col().gap_2();
    if let Some(row) = scrub_input_row(state) {
        column = column.child(row);
    }

    column = column.child(
        host.section(
            "clip",
            "Clip",
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(insp_icon(
                    format!("insp-split-{clip_id}"),
                    IconName::Split,
                    "Split at playhead",
                    false,
                    editor.clone(),
                    {
                        let track_id = track_id.clone();
                        let clip_id = clip_id.clone();
                        move |e| e.split_clip_at(&track_id, &clip_id, playhead).map(|_| ())
                    },
                ))
                .child(insp_icon(
                    format!("insp-delete-{clip_id}"),
                    IconName::Delete,
                    "Delete clip",
                    false,
                    editor.clone(),
                    {
                        let track_id = track_id.clone();
                        let clip_id = clip_id.clone();
                        move |e| e.remove_clip(&track_id, &clip_id)
                    },
                ))
                .child(insp_icon(
                    format!("insp-link-{clip_id}"),
                    IconName::Link,
                    "Link selected clips",
                    false,
                    editor.clone(),
                    move |e| e.link_selected_clips(),
                ))
                .child(insp_button(
                    format!("insp-unlink-{clip_id}"),
                    "Unlink",
                    editor.clone(),
                    track_id.clone(),
                    clip_id.clone(),
                    move |e, _t, _c| e.unlink_selected_clips(),
                )),
        ),
    );

    column = column.child(host.section(
        "transform",
        "Transform",
        transform_section(&theme, sel, editor.clone()),
    ));
    column =
        column.child(host.section("speed", "Speed", speed_section(&theme, sel, editor.clone())));

    if let Some(style) = sel.text.clone() {
        column = column.child(host.section(
            "text",
            "Text",
            text_section(state, &theme, &style, editor.clone(), &track_id, &clip_id),
        ));
    }

    if let Some(transition) =
        transition_section(state, project, &theme, editor, &track_id, &clip_id)
    {
        column = column.child(host.section("transition", "Transition", transition));
    }

    column.into_any_element()
}

fn transform_section(
    theme: &crate::theme::Theme,
    sel: &SelectedClip,
    editor: Entity<EditorState>,
) -> Div {
    let mut body = div().flex().flex_col().gap_1();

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
    ]
    .into_iter()
    .enumerate()
    {
        body = body.child(
            insp_row(theme)
                .child(field_label(label))
                .child(scrub_number(
                    ("insp-transform", index),
                    editor.clone(),
                    ScrubTarget::Transform {
                        track: sel.track_id.clone(),
                        clip: sel.clip_id.clone(),
                        field,
                    },
                    text,
                )),
        );
    }

    let scale_target = ScrubTarget::Transform {
        track: sel.track_id.clone(),
        clip: sel.clip_id.clone(),
        field: TransformField::Scale,
    };
    body = body.child(
        insp_row(theme)
            .child(field_label("Scale"))
            .child(div().flex_1().min_w_0().child(scrub_slider(
                "insp-scale-slider",
                editor.clone(),
                scale_target.clone(),
                0.05,
                8.0,
                0.01,
                f64::from(sel.transform_scale),
                |value| SharedString::from(fmt_factor(value as f32, "×")),
            )))
            .child(scrub_number(
                ("insp-transform", 2),
                editor.clone(),
                scale_target,
                fmt_factor(sel.transform_scale, "×"),
            )),
    );

    let rotation_target = ScrubTarget::Transform {
        track: sel.track_id.clone(),
        clip: sel.clip_id.clone(),
        field: TransformField::Rotation,
    };
    body = body.child(
        insp_row(theme)
            .child(field_label("Rotation"))
            .child(div().flex_1().min_w_0().child(scrub_slider(
                "insp-rotation-slider",
                editor.clone(),
                rotation_target.clone(),
                -180.0,
                180.0,
                1.0,
                f64::from(sel.transform_rotation),
                |value| SharedString::from(format!("{value:.0}°")),
            )))
            .child(scrub_number(
                ("insp-transform", 3),
                editor.clone(),
                rotation_target,
                format!("{:.0}°", sel.transform_rotation),
            )),
    );

    let opacity_target = ScrubTarget::Transform {
        track: sel.track_id.clone(),
        clip: sel.clip_id.clone(),
        field: TransformField::Opacity,
    };
    body = body.child(
        insp_row(theme)
            .child(field_label("Opacity"))
            .child(div().flex_1().min_w_0().child(scrub_slider(
                "insp-opacity-slider",
                editor.clone(),
                opacity_target.clone(),
                0.0,
                1.0,
                0.01,
                f64::from(sel.transform_opacity),
                |value| SharedString::from(format!("{:.0}%", value * 100.0)),
            )))
            .child(scrub_number(
                ("insp-transform", 4),
                editor,
                opacity_target,
                format!("{:.0}%", sel.transform_opacity * 100.0),
            )),
    );

    body
}

fn speed_section(
    theme: &crate::theme::Theme,
    sel: &SelectedClip,
    editor: Entity<EditorState>,
) -> Div {
    let mut body = div().flex().flex_col().gap_1();
    body = body.child(
        insp_row(theme)
            .child(field_label("Speed"))
            .child(scrub_number(
                ("insp-speed", 0),
                editor.clone(),
                ScrubTarget::Speed {
                    track: sel.track_id.clone(),
                    clip: sel.clip_id.clone(),
                },
                fmt_factor(sel.speed, "×"),
            )),
    );

    let mut presets = div().flex().flex_wrap().items_center().gap_1();
    for (suffix, label, value) in [
        ("m025", "-0.25x", sel.speed - 0.25),
        ("p05", "0.5x", 0.5f32),
        ("p10", "1x", 1.0),
        ("p15", "1.5x", 1.5),
        ("p20", "2x", 2.0),
        ("p025", "+0.25x", sel.speed + 0.25),
    ] {
        presets = presets.child(insp_button(
            format!("insp-speed-{suffix}-{}", sel.clip_id),
            label,
            editor.clone(),
            sel.track_id.clone(),
            sel.clip_id.clone(),
            move |e, t, c| e.set_clip_speed(t, c, value),
        ));
    }
    body.child(presets)
}

fn text_section(
    state: &EditorState,
    theme: &crate::theme::Theme,
    style: &vicut_core::TextStyle,
    editor: Entity<EditorState>,
    track_id: &str,
    clip_id: &str,
) -> Div {
    let mut body = div().flex().flex_col().gap_1();
    let shown: String = style.text.chars().take(28).collect();
    body = body.child(
        insp_row(theme)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(Label::new(format!("Text: {shown}"))),
            )
            .child(insp_button(
                format!("insp-text-cycle-{clip_id}"),
                "Cycle",
                editor.clone(),
                track_id.to_string(),
                clip_id.to_string(),
                move |e, t, c| e.cycle_clip_text(t, c),
            )),
    );
    {
        // Full text editing via the shared TextInput (Enter commits as one
        // undo step, Esc cancels).
        let focus_editor = editor.clone();
        let focus_target = crate::editor::TextSubmitTarget::TextClip {
            track: track_id.to_string(),
            clip: clip_id.to_string(),
        };
        body = body.child(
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
    body = body.child(
        insp_row(theme)
            .child(field_label("Size"))
            .child(Label::new(format!("{}px", style.font_size_px.round() as i64)).muted())
            .child(insp_button(
                format!("insp-text-size-m-{clip_id}"),
                "-4px",
                editor.clone(),
                track_id.to_string(),
                clip_id.to_string(),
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
                track_id.to_string(),
                clip_id.to_string(),
                move |e, t, c| {
                    let mut next = size_plus.clone();
                    next.font_size_px = (next.font_size_px + 4.0).clamp(8.0, 500.0);
                    e.set_clip_text_style(t, c, next)
                },
            )),
    );

    let mut color_row = div().flex().flex_wrap().items_center().gap_1();
    color_row = color_row.child(field_label("Color"));
    for (key, label, hex) in TEXT_COLORS {
        let base = style.clone();
        color_row = color_row.child(insp_button(
            format!("insp-text-color-{key}-{clip_id}"),
            label,
            editor.clone(),
            track_id.to_string(),
            clip_id.to_string(),
            move |e, t, c| {
                let mut next = base.clone();
                next.color = hex.to_string();
                e.set_clip_text_style(t, c, next)
            },
        ));
    }
    body = body.child(color_row);

    let mut grid = div().flex().flex_col().gap_1();
    for (yi, y) in [0.12f32, 0.5, 0.88].into_iter().enumerate() {
        let mut grid_row = div().flex().items_center().gap_1();
        for (xi, x) in [0.08f32, 0.5, 0.92].into_iter().enumerate() {
            let label = ["↖", "↑", "↗", "←", "●", "→", "↙", "↓", "↘"][yi * 3 + xi];
            let base = style.clone();
            grid_row = grid_row.child(insp_button(
                format!("insp-text-pos-{xi}-{yi}-{clip_id}"),
                label,
                editor.clone(),
                track_id.to_string(),
                clip_id.to_string(),
                move |e, t, c| {
                    let mut next = base.clone();
                    next.position = vicut_core::TextPosition { x, y };
                    next.anchor = Some(vicut_core::TextPosition { x: 0.5, y: 0.5 });
                    e.set_clip_text_style(t, c, next)
                },
            ));
        }
        grid = grid.child(grid_row);
    }
    body = body.child(grid);

    let box_base = style.clone();
    let box_on = style.background.is_some();
    body = body.child(div().flex().items_center().gap_1().child(insp_button(
        format!("insp-text-box-{clip_id}"),
        if box_on { "Box: On" } else { "Box: Off" },
        editor,
        track_id.to_string(),
        clip_id.to_string(),
        move |e, t, c| {
            let mut next = box_base.clone();
            next.background = if next.background.is_some() {
                None
            } else {
                Some(vicut_core::TextBackground {
                    color: TEXT_BOX_COLOR.to_string(),
                    padding_px: Some(10.0),
                    radius_px: Some(6.0),
                })
            };
            e.set_clip_text_style(t, c, next)
        },
    )));

    body
}

fn transition_section(
    state: &EditorState,
    project: &vicut_core::Project,
    theme: &crate::theme::Theme,
    editor: Entity<EditorState>,
    track_id: &str,
    clip_id: &str,
) -> Option<Div> {
    let (transition_id, duration_ticks) = state.transition_at_playhead()?;
    let at_ticks = project
        .transitions
        .iter()
        .find(|t| t.id == transition_id)
        .map(|t| t.at.as_ticks());
    let minus_id = transition_id.clone();
    let plus_id = transition_id.clone();
    let remove_id = transition_id.clone();

    let mut row = insp_row(theme)
        .child(field_label("Duration"))
        .child(Label::new(format!("{:.2}s", duration_ticks as f64 / 120_000.0)).muted())
        .child(insp_button(
            format!("insp-transition-m-{transition_id}"),
            "-0.1s",
            editor.clone(),
            track_id.to_string(),
            clip_id.to_string(),
            move |e, _t, _c| e.set_transition_duration(&minus_id, -12_000),
        ))
        .child(insp_button(
            format!("insp-transition-p-{transition_id}"),
            "+0.1s",
            editor.clone(),
            track_id.to_string(),
            clip_id.to_string(),
            move |e, _t, _c| e.set_transition_duration(&plus_id, 12_000),
        ))
        .child(insp_icon(
            format!("insp-transition-x-{transition_id}"),
            IconName::Close,
            "Remove transition",
            false,
            editor.clone(),
            move |e| e.remove_transition_by_id(&remove_id),
        ));

    if let Some(at_ticks) = at_ticks {
        row = row.child(scrub_number(
            ("insp-transition", 0),
            editor,
            ScrubTarget::TransitionDuration {
                track: track_id.to_string(),
                at_ticks,
            },
            format!("{:.2}s", duration_ticks as f64 / 120_000.0),
        ));
    }

    Some(div().flex().flex_col().gap_1().child(row))
}

pub(crate) fn audio_tab(
    host: &SectionHost,
    project: &vicut_core::Project,
    selected: Option<&SelectedClip>,
) -> AnyElement {
    let theme = host.theme;
    let editor = host.editor.clone();
    let mut column = div().flex().flex_col().gap_2();
    column = column.child(host.section("audio-tracks", "Tracks", tracks::lane_rows(host, project)));

    let Some(sel) = selected else {
        return column
            .child(Label::new("Select a clip to edit volume and fades.").muted())
            .into_any_element();
    };

    let volume_target = ScrubTarget::Volume {
        track: sel.track_id.clone(),
        clip: sel.clip_id.clone(),
    };
    let mut volume = div().flex().flex_col().gap_1();
    volume = volume.child(
        insp_row(&theme)
            .child(field_label("Volume"))
            .child(div().flex_1().min_w_0().child(scrub_slider(
                "insp-volume-slider",
                editor.clone(),
                volume_target.clone(),
                0.0,
                2.0,
                0.01,
                f64::from(sel.volume),
                |value| SharedString::from(format!("{value:.0}%")),
            )))
            .child(scrub_number(
                ("insp-volume", 0),
                editor.clone(),
                volume_target,
                fmt_factor(sel.volume * 100.0, "%"),
            )),
    );
    volume = volume.child(
        insp_row(&theme).child(
            div()
                .flex_1()
                .min_w_0()
                .child(Label::new(fmt_db(sel.volume)).muted()),
        ),
    );
    let mut presets = div().flex().flex_wrap().items_center().gap_1();
    for (suffix, label, value) in [
        ("m10", "-10%", sel.volume - 0.10),
        ("p0", "0%", 0.0f32),
        ("p50", "50%", 0.5),
        ("p100", "100%", 1.0),
        ("p150", "150%", 1.5),
        ("p10", "+10%", sel.volume + 0.10),
    ] {
        presets = presets.child(insp_button(
            format!("insp-volume-{suffix}-{}", sel.clip_id),
            label,
            editor.clone(),
            sel.track_id.clone(),
            sel.clip_id.clone(),
            move |e, t, c| e.set_clip_volume(t, c, value),
        ));
    }
    volume = volume.child(presets);
    column = column.child(host.section("audio-volume", "Volume", volume));

    let mut fades = div().flex().flex_col().gap_1();
    if sel.compound {
        // Core gives compound parents no fades of their own.
        fades = fades.child(Label::new("Compound clip - fades live on its children.").muted());
    } else {
        for (key, label, current, other) in [
            ("in", "Fade In", sel.fade_in, sel.fade_out),
            ("out", "Fade Out", sel.fade_out, sel.fade_in),
        ] {
            let mut row = insp_row(&theme)
                .child(field_label(label))
                .child(Label::new(format!("{:.2}s", current as f64 / 120_000.0)).muted());
            for (suffix, delta) in [("m", -FADE_STEP_TICKS), ("p", FADE_STEP_TICKS)] {
                let (fade_in, fade_out) = if key == "in" {
                    ((current + delta).clamp(0, sel.duration), other)
                } else {
                    (other, (current + delta).clamp(0, sel.duration))
                };
                row = row.child(insp_button(
                    format!("insp-fade-{key}{suffix}-{}", sel.clip_id),
                    if delta < 0 { "-0.25s" } else { "+0.25s" },
                    editor.clone(),
                    sel.track_id.clone(),
                    sel.clip_id.clone(),
                    move |e, t, c| e.set_clip_fades(t, c, fade_in, fade_out),
                ));
            }
            fades = fades.child(row);
        }
    }
    column = column.child(host.section("audio-fades", "Fades", fades));

    column.into_any_element()
}
