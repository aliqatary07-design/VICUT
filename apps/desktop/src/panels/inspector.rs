//! Inspector: document summary, lane flags, markers, and interactive
//! editing controls for the selected clip (split/delete/speed/volume/fades).

use gpui::{Context, Entity, SharedString, Subscription, Window, div, prelude::*, px};

use crate::components::{Badge, Button, ButtonSize, ButtonVariant, Label, scrub_number};
use crate::editor::{EditorState, ScrubTarget, TransformField};
use crate::theme::ActiveTheme;

pub(crate) struct Inspector {
    editor: Entity<EditorState>,
    _subscription: Subscription,
}

impl Inspector {
    pub(crate) fn new(editor: Entity<EditorState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&editor, |_, _, cx| cx.notify());
        Self {
            editor,
            _subscription: subscription,
        }
    }
}

/// Snapshot of the selected clip driving the inspector controls.
struct SelectedClip {
    track_id: String,
    clip_id: String,
    name: String,
    speed: f32,
    volume: f32,
    fade_in: i64,
    fade_out: i64,
    start: i64,
    duration: i64,
    transform_x: f32,
    transform_y: f32,
    transform_scale: f32,
    transform_rotation: f32,
    transform_opacity: f32,
    keyframes: Vec<vicut_core::Keyframe>,
    compound: bool,
    effects: Vec<String>,
    text: Option<vicut_core::TextStyle>,
    grade: vicut_core::ColorGrade,
    /// First effect mask on the clip (Phase 2 GPU preview path).
    mask: Option<vicut_core::EffectMask>,
    /// Chroma-key snapshot: present + similarity/smoothness/key color.
    has_chroma: bool,
    chroma_similarity: f32,
    chroma_smoothness: f32,
    chroma_key: Option<String>,
    /// Inline 3D LUT from the clip's Lut effect, when present.
    lut: Option<vicut_core::LutData>,
}

/// Fade stepper increment: 0.25s in ticks.
const FADE_STEP_TICKS: i64 = 30_000;

fn fmt_factor(value: f32, suffix: &str) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text}{suffix}")
}

/// Linear gain (0..2) as a decibel readout for the volume row.
fn fmt_db(volume: f32) -> String {
    if volume <= 0.0 {
        "-∞ dB".to_string()
    } else {
        format!("{:+.1} dB", 20.0 * f64::from(volume).log10())
    }
}

/// Set one grade field by inspector row key (keeps the stepper loop
/// table-driven instead of five near-identical blocks).
fn set_grade_field(grade: &mut vicut_core::ColorGrade, key: &str, value: f32) {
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
fn easing_short(easing: vicut_core::Easing) -> &'static str {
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
fn insp_button(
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

impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = window.theme().colors;
        let state = self.editor.read(cx);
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

        let mut lanes = div().flex().flex_col().gap_1();
        for track in [&project.tracks.main]
            .into_iter()
            .chain(project.tracks.overlay.iter())
            .chain(project.tracks.audio.iter())
        {
            let track_id = track.id.clone();
            let editor = self.editor.clone();
            let muted = track.muted;
            let locked = track.locked;
            let visible = track.visible;
            lanes = lanes.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(Label::new(format!("{} ({:?})", track.name, track.kind)))
                    .child(
                        Button::new(
                            SharedString::from(format!("track-mute-{}", track_id)),
                            if muted { "Unmute" } else { "Mute" },
                        )
                        .size(ButtonSize::XSmall)
                        .on_click({
                            let editor = editor.clone();
                            let track_id = track_id.clone();
                            move |_, _, cx| {
                                editor.update(cx, |editor, cx| {
                                    if let Err(message) = editor.set_track_flags(
                                        &track_id,
                                        Some(!muted),
                                        None,
                                        None,
                                        None,
                                    ) {
                                        editor.status = message;
                                    }
                                    cx.notify();
                                });
                            }
                        }),
                    )
                    .child(
                        Button::new(
                            SharedString::from(format!("track-lock-{}", track_id)),
                            if locked { "Unlock" } else { "Lock" },
                        )
                        .size(ButtonSize::XSmall)
                        .on_click({
                            let editor = editor.clone();
                            let track_id = track_id.clone();
                            move |_, _, cx| {
                                editor.update(cx, |editor, cx| {
                                    if let Err(message) = editor.set_track_flags(
                                        &track_id,
                                        None,
                                        Some(!locked),
                                        None,
                                        None,
                                    ) {
                                        editor.status = message;
                                    }
                                    cx.notify();
                                });
                            }
                        }),
                    )
                    .when(track.kind != vicut_core::TrackKind::Audio, |this| {
                        this.child(
                            Button::new(
                                SharedString::from(format!("track-vis-{}", track_id)),
                                if visible { "Hide" } else { "Show" },
                            )
                            .size(ButtonSize::XSmall)
                            .on_click({
                                let editor = editor.clone();
                                let track_id = track_id.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |editor, cx| {
                                        if let Err(message) = editor.set_track_flags(
                                            &track_id,
                                            None,
                                            None,
                                            Some(!visible),
                                            None,
                                        ) {
                                            editor.status = message;
                                        }
                                        cx.notify();
                                    });
                                }
                            }),
                        )
                    }),
            );
        }

        let selection_hint = match &selected {
            Some(sel) => format!("Selected: {}", sel.name),
            None => "Nothing selected — click a clip in the timeline.".to_string(),
        };

        // Interactive controls for the selected clip (empty when none).
        let mut clip_controls = div().flex().flex_col().gap_2();
        let mut audio_controls = div().flex().flex_col().gap_2();
        if let Some(sel) = &selected {
            let editor = self.editor.clone();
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
                            Label::new(format!("Size {}px", style.font_size_px.round() as i64))
                                .muted(),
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

        let markers: Vec<String> = project
            .markers
            .iter()
            .map(|m| format!("{} @ {:.3}s", m.name, m.time.as_ticks() as f64 / 120_000.0))
            .collect();

        div()
            .flex()
            .flex_col()
            .w_1_4()
            .h_full()
            .min_w_0()
            .border_l_1()
            .border_color(colors.border)
            .bg(colors.card)
            .text_color(colors.card_foreground)
            .child(
                div()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(colors.border)
                    .child(Label::new("Inspector")),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(colors.border)
                    .children(
                        ["Video", "Audio", "Effects", "Project"]
                            .into_iter()
                            .enumerate()
                            .map(|(tab, label)| {
                                let editor = self.editor.clone();
                                let active = state.inspector_tab == tab;
                                Button::new(("inspector-tab", tab), label)
                                    .size(ButtonSize::XSmall)
                                    .variant(if active {
                                        ButtonVariant::Default
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .on_click(move |_, _, cx| {
                                        editor.update(cx, |editor, cx| {
                                            editor.inspector_tab = tab;
                                            cx.notify();
                                        });
                                    })
                                    .into_any_element()
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .flex_1()
                    .min_h_0()
                    .p_3()
                    .id("inspector-scroll")
                    .overflow_y_scroll()
                    .when(state.inspector_tab == 3, |this| {
                        this.child(
                            div()
                                .flex()
                                .flex_none()
                                .flex_wrap()
                                .items_center()
                                .gap_1()
                                .child(Label::new("Canvas").muted())
                                .children(vicut_core::AspectPreset::all().into_iter().map(
                                    |preset| {
                                        let editor = self.editor.clone();
                                        let active = vicut_core::AspectPreset::detect(
                                            project.width,
                                            project.height,
                                        ) == Some(preset);
                                        Button::new(
                                            SharedString::from(format!(
                                                "aspect-{}",
                                                preset.label()
                                            )),
                                            preset.label(),
                                        )
                                        .size(ButtonSize::XSmall)
                                        .variant(if active {
                                            ButtonVariant::Default
                                        } else {
                                            ButtonVariant::Secondary
                                        })
                                        .on_click(move |_, _, cx| {
                                            editor.update(cx, |e, cx| {
                                                if let Err(message) = e.set_aspect_preset(preset) {
                                                    e.status = message;
                                                }
                                                cx.notify();
                                            });
                                        })
                                        .into_any_element()
                                    },
                                )),
                        )
                        .child(Label::new(format!(
                            "{} — {}x{} @ {}/{}",
                            project.name,
                            project.width,
                            project.height,
                            project.fps.numerator,
                            project.fps.denominator
                        )))
                        .child(Badge::new(format!("{} marker(s)", project.markers.len())))
                        .when(!markers.is_empty(), |this| {
                            this.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .children(markers.into_iter().map(Label::new)),
                            )
                        })
                        .child(
                            Label::new(format!(
                                "{} caption(s) · {} transition(s)",
                                project.captions.len(),
                                project.transitions.len()
                            ))
                            .muted(),
                        )
                    })
                    .when(state.inspector_tab == 0, |this| {
                        this.child(Label::new(selection_hint).muted())
                            .child(clip_controls)
                    })
                    .when(state.inspector_tab == 2, |this| {
                        this.child(match &selected {
                            Some(sel) => {
                                let editor = self.editor.clone();
                                let track_id = sel.track_id.clone();
                                let clip_id = sel.clip_id.clone();
                                let mut rows = div().flex().flex_col().gap_2();
                                for (
                                    grade_index,
                                    (key, label, current, step, min, max, identity),
                                ) in [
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
                                    set_grade_field(
                                        &mut minus_grade,
                                        key,
                                        (current - step).clamp(min, max),
                                    );
                                    let mut plus_grade = sel.grade.clone();
                                    set_grade_field(
                                        &mut plus_grade,
                                        key,
                                        (current + step).clamp(min, max),
                                    );
                                    let mut reset_grade = sel.grade.clone();
                                    set_grade_field(&mut reset_grade, key, identity);
                                    rows = rows.child(
                                        div()
                                            .flex()
                                            .flex_none()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                Label::new(format!("{label} {current:.2}")).muted(),
                                            )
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
                                    div().flex().flex_none().items_center().gap_1().child(
                                        insp_button(
                                            format!("insp-grade-all-{clip_id}"),
                                            "Reset all",
                                            editor.clone(),
                                            track_id.clone(),
                                            clip_id.clone(),
                                            move |e, t, c| {
                                                e.set_clip_grade(
                                                    t,
                                                    c,
                                                    vicut_core::ColorGrade::default(),
                                                )
                                            },
                                        ),
                                    ),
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
                                    let rel = (state.timeline.playhead_ticks - sel.start)
                                        .clamp(0, sel.duration.max(0));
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
                                                move |e, t, c| {
                                                    e.toggle_keyframe_at_playhead(t, c, prop)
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
                                                    move |e, t, c| {
                                                        e.cycle_keyframe_easing(t, c, &ease_id)
                                                    },
                                                ))
                                                .child(insp_button(
                                                    format!("insp-kf-del-{}-{clip_id}", kf.id),
                                                    "×",
                                                    editor.clone(),
                                                    track_id.clone(),
                                                    clip_id.clone(),
                                                    move |e, t, c| {
                                                        e.delete_keyframe_by_id(t, c, &kf_id)
                                                    },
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
                                                format!(
                                                    "{:.2}s",
                                                    tr.duration.as_ticks() as f64 / 120_000.0
                                                ),
                                            )),
                                    );
                                }
                                if !sel.effects.is_empty() {
                                    rows = rows.child(
                                        Label::new(format!("Effects: {}", sel.effects.join(", ")))
                                            .muted(),
                                    );
                                }
                                // Mask + chroma key + 3D LUT (Phase 2 GPU
                                // preview path; export graph lands Phase 6).
                                match &sel.mask {
                                    Some(mask) => {
                                        let feather_down = {
                                            let mut m = mask.clone();
                                            m.feather = (m.feather - 0.05).clamp(0.0, 1.0);
                                            m
                                        };
                                        let feather_up = {
                                            let mut m = mask.clone();
                                            m.feather = (m.feather + 0.05).clamp(0.0, 1.0);
                                            m
                                        };
                                        let rotation_down = {
                                            let mut m = mask.clone();
                                            m.rotation = (m.rotation - 15.0).clamp(-1080.0, 1080.0);
                                            m
                                        };
                                        let rotation_up = {
                                            let mut m = mask.clone();
                                            m.rotation = (m.rotation + 15.0).clamp(-1080.0, 1080.0);
                                            m
                                        };
                                        let inverted = mask.clone();
                                        rows = rows.child(Label::new("Mask").muted());
                                        rows = rows.child(
                                            div()
                                                .flex()
                                                .flex_none()
                                                .flex_wrap()
                                                .items_center()
                                                .gap_1()
                                                .child(
                                                    Label::new(format!(
                                                        "Feather {:.2}",
                                                        mask.feather
                                                    ))
                                                    .muted(),
                                                )
                                                .child(insp_button(
                                                    format!("insp-mask-feather-m-{clip_id}"),
                                                    "-",
                                                    editor.clone(),
                                                    track_id.clone(),
                                                    clip_id.clone(),
                                                    move |e, t, c| {
                                                        e.set_clip_mask(
                                                            t,
                                                            c,
                                                            Some(feather_down.clone()),
                                                        )
                                                    },
                                                ))
                                                .child(insp_button(
                                                    format!("insp-mask-feather-p-{clip_id}"),
                                                    "+",
                                                    editor.clone(),
                                                    track_id.clone(),
                                                    clip_id.clone(),
                                                    move |e, t, c| {
                                                        e.set_clip_mask(
                                                            t,
                                                            c,
                                                            Some(feather_up.clone()),
                                                        )
                                                    },
                                                )),
                                        );
                                        rows = rows.child(
                                            div()
                                                .flex()
                                                .flex_none()
                                                .flex_wrap()
                                                .items_center()
                                                .gap_1()
                                                .child(
                                                    Label::new(format!(
                                                        "Rotation {:.0}°",
                                                        mask.rotation
                                                    ))
                                                    .muted(),
                                                )
                                                .child(insp_button(
                                                    format!("insp-mask-rotation-m-{clip_id}"),
                                                    "-",
                                                    editor.clone(),
                                                    track_id.clone(),
                                                    clip_id.clone(),
                                                    move |e, t, c| {
                                                        e.set_clip_mask(
                                                            t,
                                                            c,
                                                            Some(rotation_down.clone()),
                                                        )
                                                    },
                                                ))
                                                .child(insp_button(
                                                    format!("insp-mask-rotation-p-{clip_id}"),
                                                    "+",
                                                    editor.clone(),
                                                    track_id.clone(),
                                                    clip_id.clone(),
                                                    move |e, t, c| {
                                                        e.set_clip_mask(
                                                            t,
                                                            c,
                                                            Some(rotation_up.clone()),
                                                        )
                                                    },
                                                )),
                                        );
                                        rows = rows.child(
                                            div()
                                                .flex()
                                                .flex_none()
                                                .items_center()
                                                .gap_1()
                                                .child(insp_button(
                                                    format!("insp-mask-invert-{clip_id}"),
                                                    if mask.invert {
                                                        "Mask: inverted"
                                                    } else {
                                                        "Mask: normal"
                                                    },
                                                    editor.clone(),
                                                    track_id.clone(),
                                                    clip_id.clone(),
                                                    move |e, t, c| {
                                                        let mut m = inverted.clone();
                                                        m.invert = !m.invert;
                                                        e.set_clip_mask(t, c, Some(m))
                                                    },
                                                ))
                                                .child(insp_button(
                                                    format!("insp-mask-remove-{clip_id}"),
                                                    "Remove mask",
                                                    editor.clone(),
                                                    track_id.clone(),
                                                    clip_id.clone(),
                                                    move |e, t, c| e.set_clip_mask(t, c, None),
                                                )),
                                        );
                                    }
                                    None => {
                                        rows = rows.child(insp_button(
                                            format!("insp-mask-add-{clip_id}"),
                                            "Add mask",
                                            editor.clone(),
                                            track_id.clone(),
                                            clip_id.clone(),
                                            move |e, t, c| {
                                                e.set_clip_mask(
                                                    t,
                                                    c,
                                                    Some(vicut_core::EffectMask {
                                                        kind: vicut_core::MaskKind::Ellipse,
                                                        x: 0.25,
                                                        y: 0.25,
                                                        w: 0.5,
                                                        h: 0.5,
                                                        feather: 0.1,
                                                        invert: false,
                                                        rotation: 0.0,
                                                    }),
                                                )
                                            },
                                        ));
                                    }
                                }
                                if sel.has_chroma {
                                    let key_hex = sel.chroma_key.clone();
                                    let similarity = sel.chroma_similarity;
                                    let smoothness = sel.chroma_smoothness;
                                    let sim_down = (similarity - 0.05).clamp(0.0, 1.0);
                                    let sim_up = (similarity + 0.05).clamp(0.0, 1.0);
                                    let smooth_down = (smoothness - 0.05).clamp(0.0, 1.0);
                                    let smooth_up = (smoothness + 0.05).clamp(0.0, 1.0);
                                    rows = rows.child(Label::new("Chroma key").muted());
                                    rows = rows.child(
                                        div()
                                            .flex()
                                            .flex_none()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                Label::new(format!("Similarity {:.2}", similarity))
                                                    .muted(),
                                            )
                                            .child(insp_button(
                                                format!("insp-chroma-sim-m-{clip_id}"),
                                                "-",
                                                editor.clone(),
                                                track_id.clone(),
                                                clip_id.clone(),
                                                {
                                                    let key_hex = key_hex.clone();
                                                    move |e, t, c| {
                                                        e.set_clip_chroma(
                                                            t,
                                                            c,
                                                            Some((
                                                                sim_down,
                                                                smoothness,
                                                                key_hex.clone(),
                                                            )),
                                                        )
                                                    }
                                                },
                                            ))
                                            .child(insp_button(
                                                format!("insp-chroma-sim-p-{clip_id}"),
                                                "+",
                                                editor.clone(),
                                                track_id.clone(),
                                                clip_id.clone(),
                                                {
                                                    let key_hex = key_hex.clone();
                                                    move |e, t, c| {
                                                        e.set_clip_chroma(
                                                            t,
                                                            c,
                                                            Some((
                                                                sim_up,
                                                                smoothness,
                                                                key_hex.clone(),
                                                            )),
                                                        )
                                                    }
                                                },
                                            )),
                                    );
                                    rows = rows.child(
                                        div()
                                            .flex()
                                            .flex_none()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                Label::new(format!("Smoothness {:.2}", smoothness))
                                                    .muted(),
                                            )
                                            .child(insp_button(
                                                format!("insp-chroma-smooth-m-{clip_id}"),
                                                "-",
                                                editor.clone(),
                                                track_id.clone(),
                                                clip_id.clone(),
                                                {
                                                    let key_hex = key_hex.clone();
                                                    move |e, t, c| {
                                                        e.set_clip_chroma(
                                                            t,
                                                            c,
                                                            Some((
                                                                similarity,
                                                                smooth_down,
                                                                key_hex.clone(),
                                                            )),
                                                        )
                                                    }
                                                },
                                            ))
                                            .child(insp_button(
                                                format!("insp-chroma-smooth-p-{clip_id}"),
                                                "+",
                                                editor.clone(),
                                                track_id.clone(),
                                                clip_id.clone(),
                                                {
                                                    let key_hex = key_hex.clone();
                                                    move |e, t, c| {
                                                        e.set_clip_chroma(
                                                            t,
                                                            c,
                                                            Some((
                                                                similarity,
                                                                smooth_up,
                                                                key_hex.clone(),
                                                            )),
                                                        )
                                                    }
                                                },
                                            )),
                                    );
                                    rows = rows.child(insp_button(
                                        format!("insp-chroma-remove-{clip_id}"),
                                        "Remove chroma key",
                                        editor.clone(),
                                        track_id.clone(),
                                        clip_id.clone(),
                                        move |e, t, c| e.set_clip_chroma(t, c, None),
                                    ));
                                } else {
                                    rows = rows.child(insp_button(
                                        format!("insp-chroma-add-{clip_id}"),
                                        "Add chroma key",
                                        editor.clone(),
                                        track_id.clone(),
                                        clip_id.clone(),
                                        move |e, t, c| {
                                            e.set_clip_chroma(t, c, Some((0.35, 0.15, None)))
                                        },
                                    ));
                                }
                                rows = rows.child(
                                    Label::new(match &sel.lut {
                                        Some(data) => {
                                            format!("3D LUT (.cube): {}³ loaded", data.size)
                                        }
                                        None => "3D LUT (.cube): none".to_string(),
                                    })
                                    .muted(),
                                );
                                rows =
                                    rows.child(
                                        div()
                                            .flex()
                                            .flex_none()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                Button::new(
                                                    SharedString::from(format!(
                                                        "insp-lut-load-{clip_id}"
                                                    )),
                                                    "Load .cube…",
                                                )
                                                .size(ButtonSize::XSmall)
                                                .on_click({
                                                    let editor = editor.clone();
                                                    let track_id = track_id.clone();
                                                    let clip_id = clip_id.clone();
                                                    move |_, _, cx| {
                                                        crate::dialogs::pick_lut_file(
                                                            editor.clone(),
                                                            track_id.clone(),
                                                            clip_id.clone(),
                                                            cx,
                                                        )
                                                    }
                                                }),
                                            )
                                            .child(insp_button(
                                                format!("insp-lut-clear-{clip_id}"),
                                                "Clear LUT",
                                                editor.clone(),
                                                track_id.clone(),
                                                clip_id.clone(),
                                                move |e, t, c| e.set_clip_lut(t, c, None),
                                            )),
                                    );
                                rows.into_any_element()
                            }
                            None => Label::new("Nothing selected — click a clip in the timeline.")
                                .muted()
                                .into_any_element(),
                        })
                    })
                    .when(state.inspector_tab == 1, |this| {
                        this.child(Label::new("Lanes").muted())
                            .child(lanes)
                            .child(audio_controls)
                    }),
            )
    }
}
