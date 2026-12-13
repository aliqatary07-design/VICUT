//! Timeline panel rendering: ruler, scroll surface, playhead, and shell.

use gpui::{Context, CursorStyle, MouseButton, Window, div, prelude::*, px};

use crate::dialogs;
use crate::theme::ActiveTheme;
use crate::timeline_state;

use super::{HEADER_W, RULER_H, TICKS, TimelinePanel, lanes, toolbar};

pub(crate) fn render_panel(
    panel: &mut TimelinePanel,
    window: &mut Window,
    cx: &mut Context<TimelinePanel>,
) -> impl IntoElement {
    let colors = window.theme().colors;
    let radius = window.theme().radius;
    let state = panel.editor.read(cx);
    let duration = state.duration_ticks().max(1);
    let px_per_second = state.timeline.px_per_second;
    let track_width = (duration as f64 / TICKS * px_per_second).max(600.0);
    let playhead_px =
        timeline_state::ticks_to_px(state.timeline.playhead_ticks, px_per_second).max(0.0) as f32;
    let selected: Vec<String> = state.timeline.selection.clone();
    let handle_bg = gpui::Hsla {
        h: 0.0,
        s: 0.0,
        l: 1.0,
        a: 0.28,
    };

    let (headers, lanes) = lanes::track_columns(
        panel,
        state,
        colors,
        radius,
        px_per_second,
        &selected,
        handle_bg,
        cx,
    );

    let marks =
        timeline_state::ruler_marks(duration, timeline_state::auto_ruler_step(px_per_second));
    let ruler = div()
        .relative()
        .flex_none()
        .h(px(RULER_H))
        .w_full()
        .border_b_1()
        .border_color(colors.border)
        .bg(colors.muted)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|panel, event: &gpui::MouseDownEvent, _window, cx| {
                let x: f32 = event.position.x.into();
                panel.scrubbing = true;
                panel.seek_to_window_x(x, cx);
            }),
        )
        .children(marks.into_iter().map(|t| {
            div()
                .absolute()
                .left(px(timeline_state::ticks_to_px(t, px_per_second) as f32))
                .px_1()
                .text_xs()
                .text_color(colors.muted_foreground)
                .child(timeline_state::format_ruler_label(t))
        }));

    let drop_editor = panel.editor.clone();

    div()
        .flex()
        .flex_col()
        .flex_none()
        .h(px(state.settings.timeline_h))
        .min_h_0()
        .bg(colors.card)
        .text_color(colors.card_foreground)
        .border_t_1()
        .border_color(colors.border)
        .on_drop::<gpui::ExternalPaths>(move |paths, _window, cx| {
            dialogs::import_dropped_media(drop_editor.clone(), paths.paths().to_vec(), cx);
        })
        .child(
            div()
                .flex_none()
                .h(px(6.0))
                .w_full()
                .cursor(CursorStyle::ResizeUpDown)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|panel, event: &gpui::MouseDownEvent, _window, cx| {
                        let x: f32 = event.position.x.into();
                        let y: f32 = event.position.y.into();
                        panel.editor.update(cx, |editor, cx| {
                            editor.begin_pane_resize(crate::editor::PaneKind::Timeline, x, y);
                            cx.notify();
                        });
                    }),
                ),
        )
        .child(toolbar::toolbar_row(panel, state, px_per_second))
        .child(toolbar::markers_row(panel, state))
        .child(
            div().flex().flex_1().min_h_0().child(headers).child(
                div()
                    .id("timeline-scroll")
                    .flex_1()
                    .min_w_0()
                    .overflow_scroll()
                    .track_scroll(&panel.scroll_handle)
                    .on_scroll_wheel(cx.listener(
                        |panel, event: &gpui::ScrollWheelEvent, _window, cx| {
                            panel.on_timeline_wheel(event, cx);
                        },
                    ))
                    .on_mouse_move(cx.listener(
                        |panel, event: &gpui::MouseMoveEvent, _window, cx| {
                            if panel.rubber_start.is_some() {
                                let x: f32 = event.position.x.into();
                                let y: f32 = event.position.y.into();
                                panel.rubber_end = Some((x, y));
                                cx.notify();
                                return;
                            }
                            panel.update_drag(event, cx);
                        },
                    ))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|panel, _event, _window, cx| {
                            if panel.rubber_start.is_some() {
                                panel.rubber_select(cx);
                            } else {
                                panel.commit_drag(cx);
                            }
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|panel, _event, _window, cx| {
                            if panel.rubber_start.is_some() {
                                panel.rubber_select(cx);
                            } else {
                                panel.commit_drag(cx);
                            }
                        }),
                    )
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .w(px(track_width as f32))
                            .child(ruler)
                            .child(lanes)
                            .child(div().when(
                                panel.rubber_start.is_some() && panel.rubber_end.is_some(),
                                |this| {
                                    let (x0, y0) = panel.rubber_start.unwrap();
                                    let (x1, y1) = panel.rubber_end.unwrap();
                                    let bounds = panel.scroll_handle.bounds();
                                    let ox: f32 = if bounds.size.width == px(0.0) {
                                        HEADER_W
                                    } else {
                                        bounds.origin.x.into()
                                    };
                                    let oy: f32 = if bounds.size.height == px(0.0) {
                                        0.0
                                    } else {
                                        bounds.origin.y.into()
                                    };
                                    let offset = panel.scroll_handle.offset();
                                    let off_x: f32 = offset.x.into();
                                    let off_y: f32 = offset.y.into();
                                    let cx0 = x0.min(x1) - ox - off_x;
                                    let cx1 = x0.max(x1) - ox - off_x;
                                    let cy0 = y0.min(y1) - oy - off_y;
                                    let cy1 = y0.max(y1) - oy - off_y;
                                    let mut fill = colors.primary;
                                    fill.a = 0.22;
                                    this.child(
                                        div()
                                            .absolute()
                                            .left(px(cx0))
                                            .top(px(cy0))
                                            .w(px((cx1 - cx0).max(1.0)))
                                            .h(px((cy1 - cy0).max(1.0)))
                                            .border_1()
                                            .border_color(colors.primary)
                                            .bg(fill),
                                    )
                                },
                            ))
                            .child(
                                div()
                                    .absolute()
                                    .top(px(0.0))
                                    .bottom(px(0.0))
                                    .left(px(playhead_px))
                                    .w(px(2.0))
                                    .bg(colors.destructive),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top(px(0.0))
                                    .left(px(playhead_px - 5.0))
                                    .w(px(10.0))
                                    .h(px(7.0))
                                    .rounded(px(2.0))
                                    .bg(colors.destructive),
                            ),
                    ),
            ),
        )
}
