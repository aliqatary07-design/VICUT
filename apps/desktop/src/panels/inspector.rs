//! Inspector: document summary, lane flags, markers, and interactive
//! editing controls for the selected clip (split/delete/speed/volume/fades).

use gpui::{Context, Entity, SharedString, Subscription, Window, div, prelude::*};

use crate::components::{Badge, Button, ButtonSize, ButtonVariant, Label};
use crate::editor::EditorState;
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
    duration: i64,
    compound: bool,
    effects: Vec<String>,
}

/// Fade stepper increment: 0.25s in ticks.
const FADE_STEP_TICKS: i64 = 30_000;

fn fmt_factor(value: f32, suffix: &str) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text}{suffix}")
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
                        duration: c.duration.as_ticks(),
                        compound: c.compound.is_some(),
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
        if let Some(sel) = &selected {
            let editor = self.editor.clone();
            let track_id = sel.track_id.clone();
            let clip_id = sel.clip_id.clone();
            let playhead = state.timeline.playhead_ticks;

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
                    )),
            );

            let mut speed_row = div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(Label::new(format!("Speed {}", fmt_factor(sel.speed, "×"))).muted());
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
                    Label::new(format!("Volume {}", fmt_factor(sel.volume * 100.0, "%"))).muted(),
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
            clip_controls = clip_controls.child(volume_row);

            if sel.compound {
                // Core gives compound parents no fades of their own.
                clip_controls = clip_controls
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
                    clip_controls = clip_controls.child(row);
                }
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
                        this.child(Label::new(format!(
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
                            Some(sel) if !sel.effects.is_empty() => {
                                Label::new(format!("Effects: {}", sel.effects.join(", ")))
                                    .into_any_element()
                            }
                            Some(_) => Label::new("No effects on the selected clip.")
                                .muted()
                                .into_any_element(),
                            None => Label::new("Nothing selected — click a clip in the timeline.")
                                .muted()
                                .into_any_element(),
                        })
                    })
                    .when(state.inspector_tab == 1, |this| {
                        this.child(Label::new("Lanes").muted()).child(lanes)
                    }),
            )
    }
}
