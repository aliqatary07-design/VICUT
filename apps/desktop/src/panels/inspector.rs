//! Inspector: document summary, lane flags, markers, selection details.

use gpui::{Context, Entity, Subscription, Window, div, prelude::*};

use crate::components::{Badge, Button, ButtonSize, Label};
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

impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = window.theme().colors;
        let state = self.editor.read(cx);
        let project = &state.project;

        let selected: Option<(String, String)> = state.timeline.selection.first().and_then(|id| {
            [&project.tracks.main]
                .into_iter()
                .chain(project.tracks.overlay.iter())
                .chain(project.tracks.audio.iter())
                .find(|t| t.clips.iter().any(|c| c.id == *id))
                .and_then(|t| {
                    t.clips
                        .iter()
                        .find(|c| c.id == *id)
                        .map(|c| (t.id.clone(), c.name.clone()))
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
                            format!("track-mute-{}", track_id),
                            if muted { "Unmute" } else { "Mute" },
                        )
                        .size(ButtonSize::XSmall)
                        .on_click({
                            let editor = editor.clone();
                            let track_id = track_id.clone();
                            move |_, _, cx| {
                                editor.update(cx, |editor, cx| {
                                    editor
                                        .set_track_flags(&track_id, Some(!muted), None, None, None)
                                        .ok();
                                    cx.notify();
                                });
                            }
                        }),
                    )
                    .child(
                        Button::new(
                            format!("track-lock-{}", track_id),
                            if locked { "Unlock" } else { "Lock" },
                        )
                        .size(ButtonSize::XSmall)
                        .on_click({
                            let editor = editor.clone();
                            let track_id = track_id.clone();
                            move |_, _, cx| {
                                editor.update(cx, |editor, cx| {
                                    editor
                                        .set_track_flags(&track_id, None, Some(!locked), None, None)
                                        .ok();
                                    cx.notify();
                                });
                            }
                        }),
                    )
                    .when(track.kind != vicut_core::TrackKind::Audio, |this| {
                        this.child(
                            Button::new(
                                format!("track-vis-{}", track_id),
                                if visible { "Hide" } else { "Show" },
                            )
                            .size(ButtonSize::XSmall)
                            .on_click({
                                let editor = editor.clone();
                                let track_id = track_id.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |editor, cx| {
                                        editor
                                            .set_track_flags(
                                                &track_id,
                                                None,
                                                None,
                                                Some(!visible),
                                                None,
                                            )
                                            .ok();
                                        cx.notify();
                                    });
                                }
                            }),
                        )
                    }),
            );
        }

        let selection_hint = match &selected {
            Some((_, name)) => format!("Selected: {name}"),
            None => "Nothing selected — click a clip in the timeline.".to_string(),
        };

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
                    .flex_col()
                    .gap_3()
                    .flex_1()
                    .min_h_0()
                    .p_3()
                    .overflow_y_scroll()
                    .child(Label::new(format!(
                        "{} — {}x{} @ {}/{}",
                        project.name,
                        project.width,
                        project.height,
                        project.fps.numerator,
                        project.fps.denominator
                    )))
                    .child(Label::new(selection_hint).muted())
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
                    .child(Label::new("Lanes").muted())
                    .child(lanes)
                    .child(
                        Label::new(format!(
                            "{} caption(s) · {} transition(s)",
                            project.captions.len(),
                            project.transitions.len()
                        ))
                        .muted(),
                    ),
            )
    }
}
