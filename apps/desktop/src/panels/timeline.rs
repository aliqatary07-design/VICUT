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
    Context, CursorStyle, Entity, MouseButton, MouseMoveEvent, ObjectFit, ScrollHandle,
    ScrollWheelEvent, SharedString, Subscription, Window, div, img, prelude::*, px,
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
    /// Rubber-band selection corners in window coords (Shift+drag).
    rubber_start: Option<(f32, f32)>,
    rubber_end: Option<(f32, f32)>,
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
            rubber_start: None,
            rubber_end: None,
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
        // Roll on TrimStart rolls against the left neighbour at drag start.
        let left_neighbor: Option<String> = {
            let state = self.editor.read(cx);
            state
                .project
                .tracks
                .find_track(&drag.track_id)
                .and_then(|track| {
                    track
                        .clips
                        .iter()
                        .find(|c| c.id != drag.clip_id && c.end().as_ticks() == drag.orig_start)
                        .map(|c| c.id.clone())
                })
        };
        self.editor.update(cx, |editor, cx| {
            let result = match (editor.timeline.tool, drag.kind) {
                (TimelineTool::Slip, DragKind::Move) => editor.slip_clip_by(
                    &drag.track_id,
                    &drag.clip_id,
                    drag.preview_start - drag.orig_start,
                ),
                (TimelineTool::Slide, DragKind::Move) => editor.slide_clip_by(
                    &drag.track_id,
                    &drag.clip_id,
                    drag.preview_start - drag.orig_start,
                ),
                (TimelineTool::Ripple, DragKind::TrimStart) => {
                    editor.ripple_trim_clip_start(&drag.track_id, &drag.clip_id, drag.preview_start)
                }
                (TimelineTool::Ripple, DragKind::TrimEnd) => {
                    editor.ripple_trim_clip_end(&drag.track_id, &drag.clip_id, drag.preview_end)
                }
                (TimelineTool::Roll, DragKind::TrimEnd) => {
                    editor.roll_edit_at(&drag.track_id, &drag.clip_id, drag.preview_end)
                }
                (TimelineTool::Roll, DragKind::TrimStart) => match &left_neighbor {
                    Some(left) => editor.roll_edit_at(&drag.track_id, left, drag.preview_start),
                    None => {
                        editor.trim_clip_start(&drag.track_id, &drag.clip_id, drag.preview_start)
                    }
                },
                _ => match drag.kind {
                    DragKind::Move => {
                        editor.move_clip(&drag.track_id, &drag.clip_id, drag.preview_start)
                    }
                    DragKind::TrimStart => {
                        editor.trim_clip_start(&drag.track_id, &drag.clip_id, drag.preview_start)
                    }
                    DragKind::TrimEnd => {
                        editor.trim_clip_end(&drag.track_id, &drag.clip_id, drag.preview_end)
                    }
                },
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

    /// Ctrl+wheel zooms around the cursor tick; Shift+wheel pans
    /// horizontally. Plain wheel keeps GPUI's native offset scrolling.
    fn on_timeline_wheel(&mut self, event: &ScrollWheelEvent, cx: &mut Context<Self>) {
        let delta_px: f32 = match event.delta {
            gpui::ScrollDelta::Pixels(point) => point.y.into(),
            gpui::ScrollDelta::Lines(point) => point.y * 48.0,
        };
        let window_x: f32 = event.position.x.into();
        if event.modifiers.control {
            let anchor_ticks = self.ticks_at_window_x(window_x, cx);
            let factor = if delta_px < 0.0 { 1.25 } else { 1.0 / 1.25 };
            let state = self.editor.read(cx);
            let (new_pps, anchor_px) =
                timeline_state::zoom_at_cursor(state.timeline.px_per_second, anchor_ticks, factor);
            let bounds = self.scroll_handle.bounds();
            let origin_x: f32 = if bounds.size.width == px(0.0) {
                HEADER_W
            } else {
                bounds.origin.x.into()
            };
            let offset = self.scroll_handle.offset();
            let new_offset_x = window_x - origin_x - anchor_px as f32;
            self.scroll_handle
                .set_offset(gpui::point(px(new_offset_x), offset.y));
            self.editor.update(cx, |editor, cx| {
                editor.timeline.set_zoom(new_pps);
                cx.notify();
            });
            cx.notify();
        } else if event.modifiers.shift {
            let offset = self.scroll_handle.offset();
            let offset_x: f32 = offset.x.into();
            // Offsets go negative as content scrolls left, so a wheel-down
            // delta (positive) pans rightwards by subtracting.
            self.scroll_handle
                .set_offset(gpui::point(px(offset_x - delta_px), offset.y));
            cx.notify();
        }
    }

    /// Finish a rubber-band drag: select every clip overlapping the
    /// rectangle (lanes by y-band, clips by tick range).
    fn rubber_select(&mut self, cx: &mut Context<Self>) {
        let (Some((x0, y0)), Some((x1, y1))) = (self.rubber_start, self.rubber_end) else {
            self.rubber_start = None;
            self.rubber_end = None;
            return;
        };
        self.rubber_start = None;
        self.rubber_end = None;
        let t0 = self.ticks_at_window_x(x0.min(x1), cx);
        let t1 = self.ticks_at_window_x(x0.max(x1), cx);
        let bounds = self.scroll_handle.bounds();
        let origin_y: f32 = if bounds.size.height == px(0.0) {
            0.0
        } else {
            bounds.origin.y.into()
        };
        let offset_y: f32 = self.scroll_handle.offset().y.into();
        let content_y0 = f64::from(y0.min(y1) - origin_y - offset_y);
        let content_y1 = f64::from(y0.max(y1) - origin_y - offset_y);
        let lane0 = ((content_y0 - f64::from(RULER_H)) / f64::from(LANE_H))
            .floor()
            .max(0.0) as usize;
        let lane1 = ((content_y1 - f64::from(RULER_H)) / f64::from(LANE_H))
            .floor()
            .max(lane0 as f64) as usize;
        self.editor.update(cx, |editor, cx| {
            let mut ids = Vec::new();
            let tracks: Vec<&vicut_core::Track> = std::iter::once(&editor.project.tracks.main)
                .chain(editor.project.tracks.overlay.iter())
                .chain(editor.project.tracks.audio.iter())
                .collect();
            for (index, track) in tracks.iter().enumerate() {
                if index < lane0 || index > lane1 {
                    continue;
                }
                for clip in &track.clips {
                    if clip.start.as_ticks() < t1 && clip.end().as_ticks() > t0 {
                        ids.push(clip.id.clone());
                    }
                }
            }
            editor.timeline.selection = ids;
            cx.notify();
        });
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

/// One small track-header toggle button (lock/mute/solo/eye/move);
/// `apply` errors surface in the status line like other panel edits.
fn track_head_button(
    id: String,
    label: &'static str,
    active: bool,
    editor: Entity<EditorState>,
    track_id: String,
    apply: fn(&mut EditorState, &str) -> Result<(), String>,
) -> Button {
    Button::new(SharedString::from(id), label)
        .size(ButtonSize::XSmall)
        .variant(if active {
            ButtonVariant::Default
        } else {
            ButtonVariant::Ghost
        })
        .on_click(move |_, _, cx| {
            editor.update(cx, |e, cx| {
                if let Err(message) = apply(e, &track_id) {
                    e.status = message;
                }
                cx.notify();
            });
        })
}

fn toggle_track_lock(e: &mut EditorState, track_id: &str) -> Result<(), String> {
    let locked = e
        .project
        .tracks
        .find_track(track_id)
        .is_some_and(|t| t.locked);
    e.set_track_flags(track_id, None, Some(!locked), None, None)
}

fn toggle_track_mute(e: &mut EditorState, track_id: &str) -> Result<(), String> {
    let muted = e
        .project
        .tracks
        .find_track(track_id)
        .is_some_and(|t| t.muted);
    e.set_track_flags(track_id, Some(!muted), None, None, None)
}

fn toggle_track_solo(e: &mut EditorState, track_id: &str) -> Result<(), String> {
    let solo = e
        .project
        .tracks
        .find_track(track_id)
        .is_some_and(|t| t.solo);
    e.set_track_flags(track_id, None, None, None, Some(!solo))
}

fn toggle_track_visible(e: &mut EditorState, track_id: &str) -> Result<(), String> {
    let visible = e
        .project
        .tracks
        .find_track(track_id)
        .is_some_and(|t| t.visible);
    e.set_track_flags(track_id, None, None, Some(!visible), None)
}

fn move_track_up(e: &mut EditorState, track_id: &str) -> Result<(), String> {
    e.move_track_by(track_id, -1)
}

fn move_track_down(e: &mut EditorState, track_id: &str) -> Result<(), String> {
    e.move_track_by(track_id, 1)
}

/// Semantic clip colors (Indigo & Ice-White tokens): video indigo,
/// overlays/effects cyan, audio emerald, text amber.
fn clip_color(
    colors: &crate::theme::SemanticColors,
    clip: &vicut_core::Clip,
    kind: &vicut_core::TrackKind,
) -> gpui::Hsla {
    if let Some(label) = &clip.color_label {
        return match label.as_str() {
            "red" => gpui::Hsla {
                h: 0.0,
                s: 0.72,
                l: 0.55,
                a: 1.0,
            },
            "orange" => gpui::Hsla {
                h: 0.08,
                s: 0.85,
                l: 0.55,
                a: 1.0,
            },
            "yellow" => gpui::Hsla {
                h: 0.13,
                s: 0.85,
                l: 0.52,
                a: 1.0,
            },
            "green" => gpui::Hsla {
                h: 0.36,
                s: 0.6,
                l: 0.45,
                a: 1.0,
            },
            "blue" => gpui::Hsla {
                h: 0.58,
                s: 0.75,
                l: 0.58,
                a: 1.0,
            },
            "purple" => gpui::Hsla {
                h: 0.75,
                s: 0.65,
                l: 0.62,
                a: 1.0,
            },
            "pink" => gpui::Hsla {
                h: 0.9,
                s: 0.7,
                l: 0.65,
                a: 1.0,
            },
            _ => gpui::Hsla {
                h: 0.6,
                s: 0.1,
                l: 0.6,
                a: 1.0,
            },
        };
    }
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
            let mut header_row = div().flex().flex_none().items_center().gap_1().child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(format!("{track_tag} · {}", track.name)),
            );
            if track.id != main_id {
                let remove_editor = self.editor.clone();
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
                            self.editor.clone(),
                            track.id.clone(),
                            toggle_track_lock,
                        ))
                        .child(track_head_button(
                            format!("track-mute-{}", track.id),
                            "M",
                            track.muted,
                            self.editor.clone(),
                            track.id.clone(),
                            toggle_track_mute,
                        ))
                        .child(track_head_button(
                            format!("track-solo-{}", track.id),
                            "S",
                            track.solo,
                            self.editor.clone(),
                            track.id.clone(),
                            toggle_track_solo,
                        ))
                        .when(track.kind != vicut_core::TrackKind::Audio, |this| {
                            this.child(track_head_button(
                                format!("track-vis-{}", track.id),
                                "E",
                                track.visible,
                                self.editor.clone(),
                                track.id.clone(),
                                toggle_track_visible,
                            ))
                        })
                        .child(track_head_button(
                            format!("track-up-{}", track.id),
                            "↑",
                            false,
                            self.editor.clone(),
                            track.id.clone(),
                            move_track_up,
                        ))
                        .child(track_head_button(
                            format!("track-down-{}", track.id),
                            "↓",
                            false,
                            self.editor.clone(),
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
                        .rounded(window.theme().radius)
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
                                .and_then(|asset_id| {
                                    state.assets.iter().find(|a| &a.id == asset_id)
                                })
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
                            cx.listener(
                                move |panel, _event: &gpui::MouseDownEvent, _window, cx| {
                                    cx.stop_propagation();
                                    panel.editor.update(cx, |editor, cx| {
                                        editor.timeline.select(&ctx_id);
                                        editor.context_menu =
                                            Some(crate::editor::ContextMenu::Clip {
                                                track: ctx_track.clone(),
                                                clip: ctx_id.clone(),
                                            });
                                        cx.notify();
                                    });
                                },
                            ),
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
        let ripple_tool_editor = self.editor.clone();
        let roll_tool_editor = self.editor.clone();
        let slip_tool_editor = self.editor.clone();
        let slide_tool_editor = self.editor.clone();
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
                        Button::new("timeline-tool-ripple", "Ripple")
                            .size(ButtonSize::Small)
                            .variant(if tool == TimelineTool::Ripple {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click({
                                let editor = ripple_tool_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        e.timeline.tool = TimelineTool::Ripple;
                                        e.status =
                                            "Ripple: drag an edge to trim and shift downstream."
                                                .to_string();
                                        cx.notify();
                                    })
                                }
                            }),
                    )
                    .child(
                        Button::new("timeline-tool-roll", "Roll")
                            .size(ButtonSize::Small)
                            .variant(if tool == TimelineTool::Roll {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click({
                                let editor = roll_tool_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        e.timeline.tool = TimelineTool::Roll;
                                        e.status = "Roll: drag a shared edge to move the boundary."
                                            .to_string();
                                        cx.notify();
                                    })
                                }
                            }),
                    )
                    .child(
                        Button::new("timeline-tool-slip", "Slip")
                            .size(ButtonSize::Small)
                            .variant(if tool == TimelineTool::Slip {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click({
                                let editor = slip_tool_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        e.timeline.tool = TimelineTool::Slip;
                                        e.status =
                                            "Slip: drag a clip body to shift its source window."
                                                .to_string();
                                        cx.notify();
                                    })
                                }
                            }),
                    )
                    .child(
                        Button::new("timeline-tool-slide", "Slide")
                            .size(ButtonSize::Small)
                            .variant(if tool == TimelineTool::Slide {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click({
                                let editor = slide_tool_editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        e.timeline.tool = TimelineTool::Slide;
                                        e.status =
                                            "Slide: drag a clip body; neighbours absorb the gap."
                                                .to_string();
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
                    )
                    .child(div().when(true, |this| match &self.drag {
                        Some(drag) if drag.moved() => {
                            let delta_s = (drag.preview_start - drag.orig_start + drag.preview_end
                                - drag.orig_end) as f64
                                / 120_000.0;
                            this.child(
                                Badge::new(format!("Δ {delta_s:+.2}s"))
                                    .variant(crate::components::BadgeVariant::Secondary),
                            )
                        }
                        _ => this,
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .pb_2()
                    .child(Label::new("Markers").muted())
                    .child(
                        Button::new("timeline-prev-marker", "Prev")
                            .size(ButtonSize::Small)
                            .on_click({
                                let editor = self.editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        e.go_to_prev_marker();
                                        e.after_playhead_move(cx);
                                        cx.notify();
                                    })
                                }
                            }),
                    )
                    .child(
                        Button::new("timeline-next-marker", "Next")
                            .size(ButtonSize::Small)
                            .on_click({
                                let editor = self.editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        e.go_to_next_marker();
                                        e.after_playhead_move(cx);
                                        cx.notify();
                                    })
                                }
                            }),
                    )
                    .child(
                        Button::new("timeline-add-marker", "+ Marker")
                            .size(ButtonSize::Small)
                            .on_click({
                                let editor = self.editor.clone();
                                move |_, _, cx| {
                                    editor.update(cx, |e, cx| {
                                        e.add_marker_at_playhead(None);
                                        cx.notify();
                                    })
                                }
                            }),
                    )
                    .children(
                        state
                            .project
                            .markers
                            .iter()
                            .enumerate()
                            .map(|(index, marker)| {
                                let seek_editor = self.editor.clone();
                                let rename_editor = self.editor.clone();
                                let marker_id = marker.id.clone();
                                let ticks = marker.time.as_ticks();
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new(
                                            ("timeline-marker", index),
                                            marker.name.clone(),
                                        )
                                        .size(ButtonSize::XSmall)
                                        .variant(ButtonVariant::Secondary)
                                        .on_click(
                                            move |_, _, cx| {
                                                seek_editor.update(cx, |e, cx| {
                                                    e.seek(ticks);
                                                    e.after_playhead_move(cx);
                                                    cx.notify();
                                                })
                                            },
                                        ),
                                    )
                                    .child(
                                        Button::new(("timeline-marker-rename", index), "✎")
                                            .size(ButtonSize::XSmall)
                                            .variant(ButtonVariant::Ghost)
                                            .on_click(move |_, window, cx| {
                                                let id = marker_id.clone();
                                                rename_editor.update(cx, |e, cx| {
                                                    e.editing_marker = Some(id.clone());
                                                    e.focus_text_input(
                                                &crate::editor::TextSubmitTarget::MarkerLabel(id),
                                                window,
                                                cx,
                                            );
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                    .into_any_element()
                            }),
                    )
                    .when(state.editing_marker.is_some(), |this| {
                        let focus_editor = self.editor.clone();
                        this.child(
                            div()
                                .w(px(180.0))
                                .on_mouse_down(MouseButton::Left, move |_event, window, cx| {
                                    if let Some(id) = focus_editor.read(cx).editing_marker.clone() {
                                        focus_editor.update(cx, |e, cx| {
                                            e.focus_text_input(
                                                &crate::editor::TextSubmitTarget::MarkerLabel(id),
                                                window,
                                                cx,
                                            );
                                        });
                                    }
                                })
                                .child(state.marker_label_input()),
                        )
                    }),
            )
            .child(
                div().flex().flex_1().min_h_0().child(headers).child(
                    div()
                        .id("timeline-scroll")
                        .flex_1()
                        .min_w_0()
                        .overflow_scroll()
                        .track_scroll(&self.scroll_handle)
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
                                    self.rubber_start.is_some() && self.rubber_end.is_some(),
                                    |this| {
                                        let (x0, y0) = self.rubber_start.unwrap();
                                        let (x1, y1) = self.rubber_end.unwrap();
                                        let bounds = self.scroll_handle.bounds();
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
                                        let offset = self.scroll_handle.offset();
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
}
