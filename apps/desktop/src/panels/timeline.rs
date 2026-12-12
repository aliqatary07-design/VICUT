//! Timeline panel: ruler, lanes, clip cards, playhead, zoom/snap controls.
//!
//! Interaction model:
//! - Dragging a clip body moves it; dragging the 8px edge handles trims.
//!   Drags live in a transient [`DragState`] on this panel (never in the
//!   editor undo history): mouse-move only updates the preview geometry,
//!   and mouse-up commits exactly one editor edit (= one undo checkpoint).
//! - The ruler + lanes share one horizontally (and vertically) scrollable
//!   content column keyed to [`ScrollHandle`]; track headers stay fixed.
//!   Drag math uses window-coordinate deltas, so it is scroll-independent;
//!   click-to-seek converts through the scroll handle's bounds + offset.

use gpui::{
    Context, Entity, MouseButton, MouseMoveEvent, ScrollHandle, SharedString, Subscription, Window,
    div, prelude::*, px,
};

use crate::components::{Badge, Button, ButtonSize, ButtonVariant, Label};
use crate::dialogs;
use crate::editor::EditorState;
use crate::theme::ActiveTheme;
use crate::timeline_state::{self, TimelineTool};

const HEADER_W: f32 = 96.0;
const RULER_H: f32 = 20.0;
const LANE_H: f32 = 48.0;
const TRIM_HANDLE_W: f32 = 8.0;
const TICKS: f64 = 120_000.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragKind {
    Move,
    TrimStart,
    TrimEnd,
}

/// Transient drag preview state (panel-local; committed on mouse-up).
struct DragState {
    kind: DragKind,
    clip_id: String,
    track_id: String,
    /// Window x at drag start; deltas are scroll-independent.
    anchor_x: f32,
    orig_start: i64,
    orig_end: i64,
    preview_start: i64,
    preview_end: i64,
}

impl DragState {
    fn moved(&self) -> bool {
        self.preview_start != self.orig_start || self.preview_end != self.orig_end
    }
}

pub(crate) struct TimelinePanel {
    editor: Entity<EditorState>,
    _subscription: Subscription,
    drag: Option<DragState>,
    /// Ruler drag in progress: mouse-moves scrub the playhead.
    scrubbing: bool,
    scroll_handle: ScrollHandle,
}

impl TimelinePanel {
    pub(crate) fn new(editor: Entity<EditorState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&editor, |_, _, cx| cx.notify());
        Self {
            editor,
            _subscription: subscription,
            drag: None,
            scrubbing: false,
            scroll_handle: ScrollHandle::new(),
        }
    }

    /// Update the drag preview from a mouse-move (delta-based, snapped).
    /// While the ruler is held, the same move scrubs the playhead instead.
    fn update_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !event.dragging() {
            return;
        }
        if self.scrubbing {
            let window_x: f32 = event.position.x.into();
            self.seek_to_window_x(window_x, cx);
            return;
        }
        let Some(drag) = &mut self.drag else {
            return;
        };
        let window_x: f32 = event.position.x.into();
        let delta_px = (window_x - drag.anchor_x) as f64;
        let state = self.editor.read(cx);
        let px_per_second = state.timeline.px_per_second;
        let delta_ticks = ((delta_px / px_per_second) * TICKS).round() as i64;

        let candidates: Vec<i64> = if state.timeline.snap {
            let mut points = vec![state.timeline.playhead_ticks];
            if let Some(track) = state.project.tracks.find_track(&drag.track_id) {
                for clip in &track.clips {
                    if clip.id != drag.clip_id {
                        points.push(clip.start.as_ticks());
                        points.push(clip.end().as_ticks());
                    }
                }
            }
            points
        } else {
            Vec::new()
        };
        let snap = |value: i64| {
            if candidates.is_empty() {
                value
            } else {
                timeline_state::snap_ticks(value, &candidates, px_per_second)
            }
        };

        match drag.kind {
            DragKind::Move => {
                let new_start = snap((drag.orig_start + delta_ticks).max(0));
                let shift = new_start - drag.orig_start;
                drag.preview_start = new_start;
                drag.preview_end = drag.orig_end + shift;
            }
            DragKind::TrimStart => {
                let target = (drag.orig_start + delta_ticks).clamp(0, drag.orig_end - 1);
                drag.preview_start = snap(target).clamp(0, drag.orig_end - 1);
            }
            DragKind::TrimEnd => {
                let target = (drag.orig_end + delta_ticks).max(drag.orig_start + 1);
                drag.preview_end = snap(target).max(drag.orig_start + 1);
            }
        }
        cx.notify();
    }

    /// Commit the drag as exactly one editor edit (one undo checkpoint).
    /// A drag that never moved commits nothing.
    fn commit_drag(&mut self, cx: &mut Context<Self>) {
        self.scrubbing = false;
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !drag.moved() {
            return;
        }
        self.editor.update(cx, |editor, cx| {
            let result = match drag.kind {
                DragKind::Move => {
                    editor.move_clip(&drag.track_id, &drag.clip_id, drag.preview_start)
                }
                DragKind::TrimStart => {
                    editor.trim_clip_start(&drag.track_id, &drag.clip_id, drag.preview_start)
                }
                DragKind::TrimEnd => {
                    editor.trim_clip_end(&drag.track_id, &drag.clip_id, drag.preview_end)
                }
            };
            if let Err(message) = result {
                editor.status = message;
            }
            cx.notify();
        });
    }

    /// Timeline tick under a window-space x, accounting for the scroll
    /// container's on-screen bounds and current scroll offset.
    fn ticks_at_window_x(&self, window_x: f32, cx: &Context<Self>) -> i64 {
        let bounds = self.scroll_handle.bounds();
        let origin_x: f32 = bounds.origin.x.into();
        // Before the first paint the handle has no bounds yet; fall back
        // to the fixed header width (the pre-scroll layout).
        let origin_x = if bounds.size.width == px(0.0) {
            HEADER_W
        } else {
            origin_x
        };
        let offset_x: f32 = self.scroll_handle.offset().x.into();
        let content_px = (window_x - origin_x - offset_x) as f64;
        timeline_state::px_to_ticks(content_px, self.editor.read(cx).timeline.px_per_second)
    }

    /// Seek from a window-space click x (ruler click/drag, empty lane click).
    fn seek_to_window_x(&self, window_x: f32, cx: &mut Context<Self>) {
        let ticks = self.ticks_at_window_x(window_x, cx);
        self.editor.update(cx, |editor, cx| {
            editor.seek(ticks);
            editor.after_playhead_move(cx);
            cx.notify();
        });
    }
}

/// Semantic clip colors (Indigo & Ice-White tokens): video indigo,
/// overlays/effects cyan, audio emerald, text amber.
fn clip_color(
    colors: &crate::theme::SemanticColors,
    clip: &vicut_core::Clip,
    kind: &vicut_core::TrackKind,
) -> gpui::Hsla {
    if clip.text.is_some() {
        return colors.chart_3;
    }
    if clip.adjustment.is_some() {
        return colors.chart_4;
    }
    match kind {
        vicut_core::TrackKind::Audio => colors.chart_2,
        vicut_core::TrackKind::Overlay => colors.chart_4,
        vicut_core::TrackKind::Main => colors.primary,
    }
}

impl Render for TimelinePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = window.theme().colors;
        let state = self.editor.read(cx);
        let duration = state.duration_ticks().max(1);
        let px_per_second = state.timeline.px_per_second;
        let track_width = (duration as f64 / TICKS * px_per_second).max(600.0);
        let playhead_px = timeline_state::ticks_to_px(state.timeline.playhead_ticks, px_per_second)
            .max(0.0) as f32;
        let selected: Vec<String> = state.timeline.selection.clone();
        let handle_bg = gpui::Hsla {
            h: 0.0,
            s: 0.0,
            l: 1.0,
            a: 0.28,
        };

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
            let mut header = div()
                .flex_none()
                .h(px(LANE_H))
                .px_2()
                .flex()
                .items_center()
                .gap_1()
                .border_b_1()
                .border_color(colors.border)
                .bg(colors.muted)
                .opacity(muted_style)
                .text_xs()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(format!("{track_tag} · {}", track.name)),
                );
            if track.id != main_id {
                let remove_editor = self.editor.clone();
                let remove_id = track.id.clone();
                header = header.child(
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
                        // Click empty lane space: seek the playhead.
                        let x: f32 = event.position.x.into();
                        panel.seek_to_window_x(x, cx);
                    }),
                );
            for clip in &track.clips {
                let (disp_start, disp_end) = match &self.drag {
                    Some(drag) if drag.clip_id == clip.id => (drag.preview_start, drag.preview_end),
                    _ => (clip.start.as_ticks(), clip.end().as_ticks()),
                };
                let left = timeline_state::ticks_to_px(disp_start, px_per_second).max(0.0) as f32;
                let width = timeline_state::ticks_to_px(disp_end - disp_start, px_per_second)
                    .max(4.0) as f32;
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
                        .rounded(window.theme().radius)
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
                        .child(clip.name.clone())
                        .child(wave_strip)
                        .child(
                            div()
                                .absolute()
                                .left(px(0.0))
                                .top(px(0.0))
                                .bottom(px(0.0))
                                .w(px(TRIM_HANDLE_W))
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
                        ),
                );
            }
            lanes = lanes.child(lane);
        }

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

        let snap = state.timeline.snap;
        let tool = state.timeline.tool;
        let snap_editor = self.editor.clone();
        let select_tool_editor = self.editor.clone();
        let razor_tool_editor = self.editor.clone();
        let zoom_in_editor = self.editor.clone();
        let zoom_out_editor = self.editor.clone();
        let split_editor = self.editor.clone();
        let delete_editor = self.editor.clone();
        let ripple_delete_editor = self.editor.clone();
        let duplicate_editor = self.editor.clone();
        let add_video_editor = self.editor.clone();
        let add_audio_editor = self.editor.clone();
        let drop_editor = self.editor.clone();

        div()
            .flex()
            .flex_col()
            .h_1_3()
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
                        Button::new("timeline-tool-select", "Select")
                            .size(ButtonSize::Small)
                            .variant(if tool == TimelineTool::Select {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click({
                                let editor = select_tool_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        e.timeline.tool = TimelineTool::Select;
                                        cx.notify();
                                    })
                                }
                            }),
                    )
                    .child(
                        Button::new("timeline-tool-razor", "Razor")
                            .size(ButtonSize::Small)
                            .variant(if tool == TimelineTool::Razor {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click({
                                let editor = razor_tool_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        e.timeline.tool = TimelineTool::Razor;
                                        e.status = "Razor: click a clip to split it.".to_string();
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
                        Button::new("timeline-ripple-delete", "Ripple Delete")
                            .size(ButtonSize::Small)
                            .on_click({
                                let editor = ripple_delete_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        if let Err(message) = e.remove_selected_ripple() {
                                            e.status = message;
                                        }
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::new("timeline-duplicate", "Duplicate")
                            .size(ButtonSize::Small)
                            .on_click({
                                let editor = duplicate_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        if let Err(message) = e.duplicate_selected() {
                                            e.status = message;
                                        }
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::new("timeline-add-video", "+ Video")
                            .size(ButtonSize::Small)
                            .on_click({
                                let editor = add_video_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        if let Err(message) = e.add_overlay_track() {
                                            e.status = message;
                                        }
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::new("timeline-add-audio", "+ Audio")
                            .size(ButtonSize::Small)
                            .on_click({
                                let editor = add_audio_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        if let Err(message) = e.add_audio_track() {
                                            e.status = message;
                                        }
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Badge::new(format!("{:.0}% zoom", px_per_second / 80.0 * 100.0))
                            .variant(crate::components::BadgeVariant::Secondary),
                    ),
            )
            .child(
                div().flex().flex_1().min_h_0().child(headers).child(
                    div()
                        .id("timeline-scroll")
                        .flex_1()
                        .min_w_0()
                        .overflow_scroll()
                        .track_scroll(&self.scroll_handle)
                        .on_mouse_move(cx.listener(
                            |panel, event: &gpui::MouseMoveEvent, _window, cx| {
                                panel.update_drag(event, cx);
                            },
                        ))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|panel, _event, _window, cx| {
                                panel.commit_drag(cx);
                            }),
                        )
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(|panel, _event, _window, cx| {
                                panel.commit_drag(cx);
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
}
