//! Timeline panel rendering: ruler, scroll surface, playhead, and shell.

use gpui::{Context, CursorStyle, MouseButton, Window, div, prelude::*, px};
use vicut_core::MediaTime;

use crate::components::{EmptyState, Icon, IconName};
use crate::dialogs;
use crate::theme::ActiveTheme;
use crate::timeline_state::{self, AssetDrag};

use super::{
    HEADER_W, RULER_H, TICKS, TimelinePanel, asset_drop, interactions, lanes, toolbar, track_height,
};

pub(crate) fn render_panel(
    panel: &mut TimelinePanel,
    window: &mut Window,
    cx: &mut Context<TimelinePanel>,
) -> impl IntoElement {
    let theme = window.theme();
    let colors = theme.colors;
    let radii = theme.radii;
    let state = panel.editor.read(cx);
    let locale = state.settings.locale();
    let duration = state.duration_ticks().max(1);
    let px_per_second = state.timeline.px_per_second;
    let track_width = (duration as f64 / TICKS * px_per_second).max(600.0);
    let playhead_px =
        timeline_state::ticks_to_px(state.timeline.playhead_ticks, px_per_second).max(0.0) as f32;
    let selected: Vec<String> = state.timeline.selection.clone();

    // Library-drag hover feedback: the lane column's `can_drop` predicate
    // refreshes the cell during prepaint, so this frame paints the previous
    // refresh; once the drag ends the stale value is dropped here.
    let drop_preview = if cx.has_active_drag() {
        panel.asset_drop_preview.get()
    } else {
        panel.asset_drop_preview.set(None);
        None
    };

    // Follow the playhead during playback (Settings > follow_playhead):
    // scroll only when it leaves the viewport, and let a manual scroll
    // during playback suspend following until the transport stops.
    if state.playing && state.settings.follow_playhead && !panel.follow_suspended {
        if let Some(target) = interactions::follow_offset(&panel.scroll_handle, playhead_px) {
            panel.scroll_handle.set_offset(target);
        }
    } else if !state.playing {
        panel.follow_suspended = false;
    }
    let razor_hover_tick = if state.timeline.tool == crate::timeline_state::TimelineTool::Razor {
        panel.hover_tick
    } else {
        None
    };

    let (headers, lanes) = lanes::track_columns(
        panel,
        state,
        colors,
        radii,
        px_per_second,
        &selected,
        drop_preview,
        cx,
    );
    // Lanes scroll vertically under the fixed header column; shift the
    // headers by the same offset (clipped) so rows stay aligned.
    let scroll_y: f32 = panel.scroll_handle.offset().y.into();
    let headers = div()
        .flex_none()
        .overflow_hidden()
        .child(headers.relative().top(px(scroll_y)));

    let has_clips = timeline_state::all_tracks(&state.project)
        .iter()
        .any(|track| !track.clips.is_empty());
    let scrubbing = panel.scrubbing;
    let snap_line = panel.drag.as_ref().and_then(|drag| drag.snap_line);
    let playhead_timecode = state
        .project
        .fps
        .timecode(MediaTime::from_ticks(state.timeline.playhead_ticks));
    let rubber = match (panel.rubber_start, panel.rubber_end) {
        (Some(start), Some(end)) => Some((start, end)),
        _ => None,
    };

    let marks =
        timeline_state::ruler_marks(duration, timeline_state::auto_ruler_step(px_per_second));
    let ruler = div()
        .relative()
        .flex_none()
        .h(px(RULER_H))
        .w_full()
        .border_b_1()
        .border_color(colors.border)
        .bg(colors.ruler)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|panel, event: &gpui::MouseDownEvent, _window, cx| {
                let x: f32 = event.position.x.into();
                panel.scrubbing = true;
                panel.seek_to_window_x(x, cx);
            }),
        )
        .children(marks.into_iter().map(move |t| {
            div()
                .absolute()
                .top(px(0.0))
                .left(px(timeline_state::ticks_to_px(t, px_per_second) as f32))
                .flex()
                .flex_col()
                .items_start()
                .child(div().w(px(1.0)).h(px(7.0)).bg(colors.muted_foreground))
                .child(
                    div()
                        .pl(px(3.0))
                        .text_xs()
                        .text_color(colors.muted_foreground)
                        .child(timeline_state::format_ruler_label(t)),
                )
        }));

    let drop_editor = panel.editor.clone();

    div()
        .flex()
        .flex_col()
        .flex_none()
        .h(px(state.settings.timeline_h))
        .min_h_0()
        .bg(colors.panel)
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
        .child(toolbar::toolbar_row(panel, state, px_per_second, colors))
        .child(toolbar::markers_row(panel, state))
        .child(
            div().flex().flex_1().min_h_0().child(headers).child(
                div()
                    .id("timeline-scroll")
                    .flex_1()
                    .min_w_0()
                    .bg(colors.timeline)
                    .overflow_scroll()
                    .track_scroll(&panel.scroll_handle)
                    .on_scroll_wheel(cx.listener(
                        |panel, event: &gpui::ScrollWheelEvent, _window, cx| {
                            panel.on_timeline_wheel(event, cx);
                        },
                    ))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(|panel, event: &gpui::MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            if panel.editor.read(cx).playing {
                                panel.follow_suspended = true;
                            }
                            let offset = panel.scroll_handle.offset();
                            panel.pan_anchor = Some((
                                event.position.x.into(),
                                event.position.y.into(),
                                offset.x.into(),
                                offset.y.into(),
                            ));
                            cx.notify();
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(|panel, _event, _window, cx| {
                            panel.pan_anchor = None;
                            cx.notify();
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Middle,
                        cx.listener(|panel, _event, _window, cx| {
                            panel.pan_anchor = None;
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(
                        |panel, event: &gpui::MouseMoveEvent, _window, cx| {
                            let x: f32 = event.position.x.into();
                            let y: f32 = event.position.y.into();
                            if let Some((sx, sy, ox, oy)) = panel.pan_anchor {
                                let max_x: f32 = panel.scroll_handle.max_offset().width.into();
                                let max_y: f32 = panel.scroll_handle.max_offset().height.into();
                                let nx = (ox + x - sx).clamp(-max_x.max(0.0), 0.0);
                                let ny = (oy + y - sy).clamp(-max_y.max(0.0), 0.0);
                                panel.scroll_handle.set_offset(gpui::point(px(nx), px(ny)));
                                cx.notify();
                                return;
                            }
                            if panel.editor.read(cx).timeline.tool
                                == crate::timeline_state::TimelineTool::Razor
                            {
                                panel.hover_tick = Some(panel.ticks_at_window_x(x, cx));
                                cx.notify();
                            } else if panel.hover_tick.is_some() {
                                panel.hover_tick = None;
                            }
                            if panel.rubber_start.is_some() {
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
                    // Library card drops (Browser -> timeline). The predicate
                    // accepts every drag so the drop handler can report a
                    // kind mismatch; it also refreshes the hover cell.
                    .can_drop(asset_drop::preview_predicate(
                        &panel.scroll_handle,
                        &panel.editor,
                        &panel.asset_drop_preview,
                    ))
                    .on_drop::<AssetDrag>(asset_drop::drop_listener(
                        &panel.scroll_handle,
                        &panel.editor,
                    ))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .w(px(track_width as f32))
                            .child(ruler)
                            .child(lanes)
                            .when(!has_clips, |this| {
                                this.child(
                                    EmptyState::new(vicut_text::translate(
                                        vicut_text::StrKey::TimelineIsEmpty,
                                        locale,
                                    ))
                                    .icon(Icon::new(IconName::Media).size(24.0))
                                    .description(
                                        vicut_text::translate(
                                            vicut_text::StrKey::TimelineEmptyHint,
                                            locale,
                                        ),
                                    ),
                                )
                            })
                            // Library-drop insertion line: the snapped tick
                            // (accent when the payload fits the hovered
                            // lane, warning when the lane kind rejects it).
                            .when_some(drop_preview, |this, preview| {
                                let row_h = track_height(&state.settings);
                                let left =
                                    timeline_state::ticks_to_px(preview.tick, px_per_second) as f32;
                                let top = RULER_H + preview.lane as f32 * row_h;
                                let color = if preview.compatible {
                                    colors.accent
                                } else {
                                    colors.warning
                                };
                                this.child(
                                    div()
                                        .absolute()
                                        .top(px(top))
                                        .left(px(left))
                                        .h(px(row_h))
                                        .w(px(2.0))
                                        .bg(color),
                                )
                            })
                            .when_some(razor_hover_tick, |this, tick| {
                                this.child(
                                    div()
                                        .absolute()
                                        .top(px(RULER_H))
                                        .bottom(px(0.0))
                                        .left(px(
                                            timeline_state::ticks_to_px(tick, px_per_second) as f32
                                        ))
                                        .w(px(1.0))
                                        .bg(colors.destructive.opacity(0.75)),
                                )
                            })
                            .when_some(snap_line, |this, tick| {
                                this.child(
                                    div()
                                        .absolute()
                                        .top(px(0.0))
                                        .bottom(px(0.0))
                                        .left(px(
                                            timeline_state::ticks_to_px(tick, px_per_second) as f32
                                        ))
                                        .w(px(1.0))
                                        .bg(colors.snap_indicator),
                                )
                            })
                            .when_some(rubber, |this, ((x0, y0), (x1, y1))| {
                                let bounds = panel.scroll_handle.bounds();
                                let origin_x: f32 = if bounds.size.width == px(0.0) {
                                    HEADER_W
                                } else {
                                    bounds.origin.x.into()
                                };
                                let origin_y: f32 = if bounds.size.height == px(0.0) {
                                    0.0
                                } else {
                                    bounds.origin.y.into()
                                };
                                let offset = panel.scroll_handle.offset();
                                let offset_x: f32 = offset.x.into();
                                let offset_y: f32 = offset.y.into();
                                let left = x0.min(x1) - origin_x - offset_x;
                                let right = x0.max(x1) - origin_x - offset_x;
                                let top = y0.min(y1) - origin_y - offset_y;
                                let bottom = y0.max(y1) - origin_y - offset_y;
                                this.child(
                                    div()
                                        .absolute()
                                        .left(px(left))
                                        .top(px(top))
                                        .w(px((right - left).max(1.0)))
                                        .h(px((bottom - top).max(1.0)))
                                        .border_1()
                                        .border_color(colors.focus_ring)
                                        .bg(colors.accent_tint),
                                )
                            })
                            .child(
                                div()
                                    .absolute()
                                    .top(px(0.0))
                                    .bottom(px(0.0))
                                    .left(px(playhead_px))
                                    .w(px(2.0))
                                    .bg(colors.playhead),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top(px(0.0))
                                    .left(px(playhead_px - 5.0))
                                    .w(px(12.0))
                                    .h(px(9.0))
                                    .rounded_b(radii.xs)
                                    .bg(colors.playhead),
                            )
                            .when(scrubbing, |this| {
                                this.child(
                                    div()
                                        .absolute()
                                        .top(px(0.0))
                                        .left(px(playhead_px + 8.0))
                                        .h(px(18.0))
                                        .px(px(5.0))
                                        .flex()
                                        .items_center()
                                        .rounded(radii.xs)
                                        .bg(colors.playhead)
                                        .text_color(colors.primary_foreground)
                                        .text_xs()
                                        .child(playhead_timecode),
                                )
                            }),
                    ),
            ),
        )
}
