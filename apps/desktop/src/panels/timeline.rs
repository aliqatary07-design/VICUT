//! Timeline panel: ruler, lanes, clip cards, playhead, zoom/snap controls.

use gpui::{Context, Entity, MouseButton, Subscription, Window, div, prelude::*, px, relative};

use crate::components::{Badge, Button, ButtonSize, Label};
use crate::editor::EditorState;
use crate::theme::ActiveTheme;
use crate::timeline_state;

pub(crate) struct TimelinePanel {
    editor: Entity<EditorState>,
    _subscription: Subscription,
}

impl TimelinePanel {
    pub(crate) fn new(editor: Entity<EditorState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&editor, |_, _, cx| cx.notify());
        Self {
            editor,
            _subscription: subscription,
        }
    }
}

fn clip_color(id: &str) -> gpui::Hsla {
    let h = (id.bytes().fold(0u32, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(u32::from(b))
    }) % 360) as f32;
    gpui::Hsla {
        h,
        s: 0.45,
        l: 0.35,
        a: 1.0,
    }
}

impl Render for TimelinePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = window.theme().colors;
        let state = self.editor.read(cx);
        let duration = state.duration_ticks().max(1);
        let px_per_second = state.timeline.px_per_second;
        let track_width = (duration as f64 / 120_000.0 * px_per_second).max(600.0);
        let playhead_px =
            (state.timeline.playhead_ticks as f64 / 120_000.0 * px_per_second).max(0.0);
        let playhead_frac = (playhead_px / track_width).clamp(0.0, 1.0);
        let selected: Vec<String> = state.timeline.selection.clone();

        let mut lanes = div().flex().flex_col().flex_1().min_h_0();
        for track in [&state.project.tracks.main]
            .into_iter()
            .chain(state.project.tracks.overlay.iter())
            .chain(state.project.tracks.audio.iter())
        {
            let mut lane_clips = div()
                .relative()
                .flex_1()
                .min_h_0()
                .h(px(48.0))
                .bg(colors.background);
            for clip in &track.clips {
                let left =
                    (clip.start.as_ticks() as f64 / 120_000.0 * px_per_second).max(0.0) as f32;
                let width =
                    ((clip.duration.as_ticks() as f64 / 120_000.0 * px_per_second).max(4.0)) as f32;
                let clip_id = clip.id.clone();
                let editor = self.editor.clone();
                let is_selected = selected.contains(&clip_id);
                lane_clips = lane_clips.child(
                    div()
                        .id(format!("clip-{clip_id}"))
                        .absolute()
                        .left(px(left))
                        .top(px(4.0))
                        .h(px(40.0))
                        .w(px(width))
                        .rounded(window.theme().radius)
                        .bg(clip_color(&clip_id))
                        .border_1()
                        .border_color(if is_selected {
                            colors.ring
                        } else {
                            colors.border
                        })
                        .overflow_hidden()
                        .text_color(gpui::rgb(0xffffff).into())
                        .text_xs()
                        .p_1()
                        .child(clip.name.clone())
                        .on_mouse_down(MouseButton::Left, {
                            let editor = editor.clone();
                            let clip_id = clip_id.clone();
                            move |_, _, cx| {
                                editor.update(cx, |editor, cx| {
                                    editor.timeline.select(&clip_id);
                                    cx.notify();
                                });
                            }
                        }),
                );
            }
            let muted_style = if track.muted { 0.5 } else { 1.0 };
            lanes = lanes.child(
                div()
                    .flex()
                    .flex_none()
                    .border_b_1()
                    .border_color(colors.border)
                    .opacity(muted_style)
                    .child(
                        div()
                            .flex_none()
                            .w(px(96.0))
                            .p_2()
                            .bg(colors.muted)
                            .text_xs()
                            .child(track.name.clone()),
                    )
                    .child(
                        div()
                            .id(format!("lane-{}", track.id))
                            .relative()
                            .flex_1()
                            .overflow_hidden()
                            .on_mouse_down(MouseButton::Left, {
                                let editor = self.editor.clone();
                                move |event, _, cx| {
                                    // Click empty lane space: seek the playhead.
                                    let x: f32 = event.position.x.into();
                                    editor.update(cx, |editor, cx| {
                                        let pps = editor.timeline.px_per_second as f32;
                                        let ticks = ((x / pps) * 120_000.0).round() as i64
                                            - 96 * 120_000 / 900;
                                        editor.seek(ticks.max(0));
                                        cx.notify();
                                    });
                                }
                            })
                            .child(lane_clips),
                    ),
            );
        }

        let _ = playhead_frac;
        let marks =
            timeline_state::ruler_marks(duration, timeline_state::auto_ruler_step(px_per_second));
        let marks_row = div()
            .flex()
            .flex_none()
            .h(px(20.0))
            .children(marks.into_iter().map(|t| {
                div()
                    .flex_none()
                    .w(px(
                        (timeline_state::auto_ruler_step(px_per_second) * px_per_second) as f32,
                    ))
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(format!("{:.0}s", t as f64 / 120_000.0))
            }));

        let snap = state.timeline.snap;
        let snap_editor = self.editor.clone();
        let zoom_in_editor = self.editor.clone();
        let zoom_out_editor = self.editor.clone();
        let split_editor = self.editor.clone();
        let delete_editor = self.editor.clone();

        div()
            .flex()
            .flex_col()
            .h_1_3()
            .min_h_0()
            .bg(colors.card)
            .text_color(colors.card_foreground)
            .border_t_1()
            .border_color(colors.border)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(Label::new("Timeline"))
                    .child(
                        Button::new("timeline-snap", if snap { "Snap: on" } else { "Snap: off" })
                            .size(ButtonSize::Small)
                            .on_click({
                                let editor = snap_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        e.timeline.snap = !e.timeline.snap;
                                        cx.notify();
                                    })
                                }
                            }),
                    )
                    .child(
                        Button::new("timeline-zoom-in", "Zoom +")
                            .size(ButtonSize::Small)
                            .on_click({
                                let editor = zoom_in_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        e.timeline.set_zoom(e.timeline.px_per_second * 1.25);
                                        cx.notify();
                                    })
                                }
                            }),
                    )
                    .child(
                        Button::new("timeline-zoom-out", "Zoom −")
                            .size(ButtonSize::Small)
                            .on_click({
                                let editor = zoom_out_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        e.timeline.set_zoom(e.timeline.px_per_second / 1.25);
                                        cx.notify();
                                    })
                                }
                            }),
                    )
                    .child(
                        Button::new("timeline-split", "Split at playhead")
                            .size(ButtonSize::Small)
                            .on_click({
                                let editor = split_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        if let Err(message) = e.split_at_playhead() {
                                            e.status = message;
                                        }
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::new("timeline-delete", "Delete")
                            .size(ButtonSize::Small)
                            .on_click({
                                let editor = delete_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        if let Err(message) = e.remove_selected() {
                                            e.status = message;
                                        }
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Badge::new(format!("{:.0}% zoom", px_per_second / 80.0 * 100.0))
                            .variant(gpui::Into::into(crate::components::BadgeVariant::Secondary)),
                    ),
            )
            .child(div().flex().flex_none().pl(px(96.0)).child(marks_row))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(lanes)
                    .child(
                        div()
                            .absolute()
                            .top(px(0.0))
                            .bottom(px(0.0))
                            .left(px(96.0 + playhead_px as f32))
                            .w(px(2.0))
                            .bg(colors.destructive),
                    ),
            )
    }
}
