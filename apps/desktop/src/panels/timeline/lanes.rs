//! Track header column and clip lanes (cards, thumbnails, waveforms).

use gpui::{
    Context, CursorStyle, Div, MouseButton, ObjectFit, SharedString, div, img, prelude::*, px,
};

use crate::components::{Button, ButtonSize, ButtonVariant};
use crate::editor::EditorState;
use crate::theme::SemanticColors;
use crate::timeline_state::{self, TimelineTool};

use super::headers::{
    clip_color, move_track_down, move_track_up, toggle_track_lock, toggle_track_mute,
    toggle_track_solo, toggle_track_visible, track_head_button,
};
use super::{HEADER_W, LANE_H, RULER_H, TRIM_HANDLE_W, TimelinePanel};

pub(crate) fn track_columns(
    panel: &TimelinePanel,
    state: &EditorState,
    colors: SemanticColors,
    radius: gpui::Rems,
    px_per_second: f64,
    selected: &[String],
    handle_bg: gpui::Hsla,
    cx: &Context<TimelinePanel>,
) -> (Div, Div) {
    // Fixed track headers (left, never scrolls horizontally).
    let mut headers = div().flex().flex_col().flex_none().w(px(HEADER_W)).child(
        div()
            .flex_none()
            .h(px(RULER_H))
            .border_b_1()
            .border_color(colors.border)
            .bg(colors.muted),
    );
    // Scrollable content column: ruler + lanes (shared x-scroll).
    let mut lanes = div().flex().flex_col().flex_none();
    let main_id = state.project.tracks.main.id.clone();
    let tracks = [&state.project.tracks.main]
        .into_iter()
        .chain(state.project.tracks.overlay.iter())
        .chain(state.project.tracks.audio.iter());
    let mut overlay_number = 2usize;
    let mut audio_number = 1usize;
    for (track_index, track) in tracks.enumerate() {
        let track_tag = match track.kind {
            vicut_core::TrackKind::Main => "V1".to_string(),
            vicut_core::TrackKind::Overlay => {
                let tag = format!("V{overlay_number}");
                overlay_number += 1;
                tag
            }
            vicut_core::TrackKind::Audio => {
                let tag = format!("A{audio_number}");
                audio_number += 1;
                tag
            }
        };
        let muted_style = if track.muted { 0.5 } else { 1.0 };
        let mut header_row = div().flex().flex_none().items_center().gap_1().child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(format!("{track_tag} · {}", track.name)),
        );
        if track.id != main_id {
            let remove_editor = panel.editor.clone();
            let remove_id = track.id.clone();
            header_row = header_row.child(
                Button::new(("track-remove", track_index), "×")
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .on_click(move |_, _, cx| {
                        let id = remove_id.clone();
                        remove_editor.update(cx, |e, cx| {
                            if let Err(message) = e.remove_track(&id) {
                                e.status = message;
                            }
                            cx.notify();
                        });
                    }),
            );
        }
        let header_track_id = track.id.clone();
        let header = div()
            .flex_none()
            .h(px(LANE_H))
            .px_2()
            .py_1()
            .flex()
            .flex_col()
            .justify_center()
            .gap_1()
            .border_b_1()
            .border_color(colors.border)
            .bg(colors.muted)
            .opacity(muted_style)
            .text_xs()
            .child(header_row)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(track_head_button(
                        format!("track-lock-{}", track.id),
                        "L",
                        track.locked,
                        panel.editor.clone(),
                        track.id.clone(),
                        toggle_track_lock,
                    ))
                    .child(track_head_button(
                        format!("track-mute-{}", track.id),
                        "M",
                        track.muted,
                        panel.editor.clone(),
                        track.id.clone(),
                        toggle_track_mute,
                    ))
                    .child(track_head_button(
                        format!("track-solo-{}", track.id),
                        "S",
                        track.solo,
                        panel.editor.clone(),
                        track.id.clone(),
                        toggle_track_solo,
                    ))
                    .when(track.kind != vicut_core::TrackKind::Audio, |this| {
                        this.child(track_head_button(
                            format!("track-vis-{}", track.id),
                            "E",
                            track.visible,
                            panel.editor.clone(),
                            track.id.clone(),
                            toggle_track_visible,
                        ))
                    })
                    .child(track_head_button(
                        format!("track-up-{}", track.id),
                        "↑",
                        false,
                        panel.editor.clone(),
                        track.id.clone(),
                        move_track_up,
                    ))
                    .child(track_head_button(
                        format!("track-down-{}", track.id),
                        "↓",
                        false,
                        panel.editor.clone(),
                        track.id.clone(),
                        move_track_down,
                    )),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |panel, _event: &gpui::MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    panel.editor.update(cx, |e, cx| {
                        e.context_menu = Some(crate::editor::ContextMenu::Track {
                            track: header_track_id.clone(),
                        });
                        cx.notify();
                    });
                }),
            );
        headers = headers.child(header);

        let mut lane = div()
            .id(SharedString::from(format!("lane-{}", track.id)))
            .relative()
            .flex_none()
            .h(px(LANE_H))
            .w_full()
            .bg(colors.background)
            .border_b_1()
            .border_color(colors.border)
            .opacity(muted_style)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|panel, event: &gpui::MouseDownEvent, _window, cx| {
                    // Shift+drag on empty lane space: rubber-band
                    // multi-select instead of seeking.
                    if panel.editor.read(cx).timeline.tool == TimelineTool::Select
                        && event.modifiers.shift
                    {
                        let x: f32 = event.position.x.into();
                        let y: f32 = event.position.y.into();
                        panel.rubber_start = Some((x, y));
                        panel.rubber_end = Some((x, y));
                        cx.notify();
                        return;
                    }
                    // Click empty lane space: seek the playhead.
                    let x: f32 = event.position.x.into();
                    panel.seek_to_window_x(x, cx);
                }),
            );
        for clip in &track.clips {
            let (disp_start, disp_end) = match &panel.drag {
                Some(drag) if drag.clip_id == clip.id => (drag.preview_start, drag.preview_end),
                _ => (clip.start.as_ticks(), clip.end().as_ticks()),
            };
            let left = timeline_state::ticks_to_px(disp_start, px_per_second).max(0.0) as f32;
            let width =
                timeline_state::ticks_to_px(disp_end - disp_start, px_per_second).max(4.0) as f32;
            let clip_id = clip.id.clone();
            let track_id = track.id.clone();
            let start_ticks = clip.start.as_ticks();
            let end_ticks = clip.end().as_ticks();
            let is_selected = selected.contains(&clip_id);

            let body_id = clip_id.clone();
            let body_track = track_id.clone();
            let body_start = start_ticks;
            let body_end = end_ticks;
            let start_id = clip_id.clone();
            let start_track = track_id.clone();
            let start_orig = start_ticks;
            let start_end = end_ticks;
            let end_id = clip_id.clone();
            let end_track = track_id.clone();
            let end_orig_start = start_ticks;
            let end_orig = end_ticks;
            let ctx_id = clip_id.clone();
            let ctx_track = track_id.clone();

            // Waveform bar strip from the clip asset's decoded peaks,
            // sampled over the clip's source window. Pure divs, count
            // capped by pixel width so rendering stays trivial.
            let mut wave_strip = div()
                .absolute()
                .left(px(3.0))
                .right(px(3.0))
                .bottom(px(3.0))
                .h(px(14.0))
                .flex()
                .items_end()
                .gap(px(1.0))
                .overflow_hidden();
            if width >= 24.0
                && let Some(asset_id) = &clip.asset_id
                && let Some(asset) = state.assets.iter().find(|a| &a.id == asset_id)
                && let Some(peaks) = &asset.waveform
                && !peaks.is_empty()
            {
                let count = (((width - 8.0) / 3.0).floor() as usize).clamp(4, 48);
                let src_start = clip.source_in.as_ticks() as f64;
                let src_span = (disp_end - disp_start) as f64 * clip.speed as f64;
                let asset_duration = asset.duration_ticks as f64;
                let bar_bg = gpui::Hsla {
                    h: 0.0,
                    s: 0.0,
                    l: 1.0,
                    a: 0.7,
                };
                // Amplitude follows clip volume (visual mirror of the
                // mix/export gain); the source window crop above comes
                // from `source_in` + `duration × speed`, so trims and
                // retimes reshape the strip without re-decoding peaks.
                let volume_scale = clip.volume.clamp(0.0, 2.0);
                let bars: Vec<_> = (0..count)
                    .map(|i| {
                        let frac = (i as f64 + 0.5) / count as f64;
                        let peak = if asset_duration > 0.0 {
                            let idx = (((src_start + src_span * frac) / asset_duration)
                                * peaks.len() as f64)
                                .floor() as usize;
                            peaks[idx.min(peaks.len() - 1)]
                        } else {
                            peaks[((frac * peaks.len() as f64) as usize).min(peaks.len() - 1)]
                        };
                        div()
                            .flex_none()
                            .w(px(2.0))
                            .h(px((peak.clamp(0.0, 1.0) * volume_scale * 12.0).max(1.0)))
                            .bg(bar_bg)
                    })
                    .collect();
                wave_strip = wave_strip.children(bars);
            }

            lane = lane.child(
                div()
                    .id(SharedString::from(format!("clip-{clip_id}")))
                    .absolute()
                    .left(px(left))
                    .top(px(4.0))
                    .h(px(LANE_H - 8.0))
                    .w(px(width))
                    .rounded(radius)
                    .cursor(if state.timeline.tool == TimelineTool::Slip {
                        CursorStyle::Crosshair
                    } else if state.timeline.tool == TimelineTool::Slide {
                        CursorStyle::ResizeLeftRight
                    } else {
                        CursorStyle::Arrow
                    })
                    .bg(clip_color(&colors, clip, &track.kind))
                    .border_1()
                    .border_color(if is_selected {
                        colors.ring
                    } else {
                        colors.border
                    })
                    .shadow(vec![gpui::BoxShadow {
                        color: {
                            let mut c = colors.muted_foreground;
                            c.a = 0.35;
                            c
                        },
                        offset: gpui::point(px(0.0), px(1.0)),
                        blur_radius: px(3.0),
                        spread_radius: px(0.0),
                    }])
                    .overflow_hidden()
                    .text_color(gpui::rgb(0xffffff))
                    .text_xs()
                    .p_1()
                    .child(div().absolute().inset_0().when(width >= 72.0, |this| {
                        match clip
                            .asset_id
                            .as_ref()
                            .and_then(|asset_id| state.assets.iter().find(|a| &a.id == asset_id))
                            .and_then(|asset| asset.thumbnail.as_ref())
                        {
                            Some(thumb) => this.child(
                                img(thumb.clone())
                                    .object_fit(ObjectFit::Cover)
                                    .w_full()
                                    .h_full()
                                    .opacity(0.85),
                            ),
                            None => this,
                        }
                    }))
                    .child(clip.name.clone())
                    .child(wave_strip)
                    .child(
                        div()
                            .absolute()
                            .left(px(0.0))
                            .top(px(0.0))
                            .bottom(px(0.0))
                            .w(px(TRIM_HANDLE_W))
                            .cursor(CursorStyle::ResizeLeftRight)
                            .bg(handle_bg)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(
                                    move |panel, event: &gpui::MouseDownEvent, _window, cx| {
                                        cx.stop_propagation();
                                        let x: f32 = event.position.x.into();
                                        panel.drag = Some(DragState {
                                            kind: DragKind::TrimStart,
                                            clip_id: start_id.clone(),
                                            track_id: start_track.clone(),
                                            anchor_x: x,
                                            orig_start: start_orig,
                                            orig_end: start_end,
                                            preview_start: start_orig,
                                            preview_end: start_end,
                                        });
                                        panel.editor.update(cx, |editor, cx| {
                                            editor.timeline.select(&start_id);
                                            cx.notify();
                                        });
                                    },
                                ),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .right(px(0.0))
                            .top(px(0.0))
                            .bottom(px(0.0))
                            .w(px(TRIM_HANDLE_W))
                            .cursor(CursorStyle::ResizeLeftRight)
                            .bg(handle_bg)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(
                                    move |panel, event: &gpui::MouseDownEvent, _window, cx| {
                                        cx.stop_propagation();
                                        let x: f32 = event.position.x.into();
                                        panel.drag = Some(DragState {
                                            kind: DragKind::TrimEnd,
                                            clip_id: end_id.clone(),
                                            track_id: end_track.clone(),
                                            anchor_x: x,
                                            orig_start: end_orig_start,
                                            orig_end: end_orig,
                                            preview_start: end_orig_start,
                                            preview_end: end_orig,
                                        });
                                        panel.editor.update(cx, |editor, cx| {
                                            editor.timeline.select(&end_id);
                                            cx.notify();
                                        });
                                    },
                                ),
                            ),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |panel, event: &gpui::MouseDownEvent, _window, cx| {
                            // Selecting/dragging a clip must not also
                            // seek via the lane handler underneath.
                            cx.stop_propagation();
                            let x: f32 = event.position.x.into();
                            // Razor tool: clicking a clip cuts it at
                            // the exact tick under the cursor (no drag).
                            if panel.editor.read(cx).timeline.tool == TimelineTool::Razor {
                                let ticks = panel.ticks_at_window_x(x, cx);
                                if ticks > body_start && ticks < body_end {
                                    panel.editor.update(cx, |editor, cx| {
                                        if let Err(message) =
                                            editor.split_clip_at(&body_track, &body_id, ticks)
                                        {
                                            editor.status = message;
                                        }
                                        cx.notify();
                                    });
                                }
                                return;
                            }
                            panel.drag = Some(DragState {
                                kind: DragKind::Move,
                                clip_id: body_id.clone(),
                                track_id: body_track.clone(),
                                anchor_x: x,
                                orig_start: body_start,
                                orig_end: body_end,
                                preview_start: body_start,
                                preview_end: body_end,
                            });
                            panel.editor.update(cx, |editor, cx| {
                                editor.timeline.select(&body_id);
                                cx.notify();
                            });
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |panel, _event: &gpui::MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            panel.editor.update(cx, |editor, cx| {
                                editor.timeline.select(&ctx_id);
                                editor.context_menu = Some(crate::editor::ContextMenu::Clip {
                                    track: ctx_track.clone(),
                                    clip: ctx_id.clone(),
                                });
                                cx.notify();
                            });
                        }),
                    ),
            );
        }
        lanes = lanes.child(lane);
    }
    (headers, lanes)
}
