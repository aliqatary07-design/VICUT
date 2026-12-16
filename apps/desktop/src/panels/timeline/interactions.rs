//! Timeline pointer math, wheel zoom/pan, rubber-band selection, and seek.

use gpui::{Context, Pixels, Point, ScrollHandle, ScrollWheelEvent, px};

use crate::timeline_state;

use super::{HEADER_W, RULER_H, TimelinePanel, track_height};

/// Timeline tick under a window-space x, accounting for the scroll
/// container's on-screen bounds and current scroll offset.
pub(crate) fn tick_at_window_x(scroll: &ScrollHandle, px_per_second: f64, window_x: f32) -> i64 {
    let bounds = scroll.bounds();
    // Before the first paint the handle has no bounds yet; fall back to
    // the fixed header width (the pre-scroll layout).
    let origin_x: f32 = if bounds.size.width == px(0.0) {
        HEADER_W
    } else {
        bounds.origin.x.into()
    };
    let offset_x: f32 = scroll.offset().x.into();
    let content_px = (window_x - origin_x - offset_x) as f64;
    timeline_state::px_to_ticks(content_px, px_per_second)
}

/// Lane index under a window-space pointer in paint order (main, overlays,
/// audio), clamped to the first lane for points in the ruler strip. `None`
/// when the pointer is outside the scroll viewport or there are no lanes.
pub(crate) fn lane_at_window_point(
    scroll: &ScrollHandle,
    row_h: f32,
    lanes: usize,
    position: Point<Pixels>,
) -> Option<usize> {
    if lanes == 0 || !row_h.is_finite() || row_h <= 0.0 {
        return None;
    }
    let bounds = scroll.bounds();
    let viewport_w: f32 = bounds.size.width.into();
    let viewport_h: f32 = bounds.size.height.into();
    let x: f32 = position.x.into();
    let y: f32 = position.y.into();
    let origin_x: f32 = bounds.origin.x.into();
    let origin_y: f32 = bounds.origin.y.into();
    if viewport_w > 0.0 && (x < origin_x || x > origin_x + viewport_w) {
        return None;
    }
    if viewport_h > 0.0 && (y < origin_y || y > origin_y + viewport_h) {
        return None;
    }
    let offset_y: f32 = scroll.offset().y.into();
    let content_y = y - origin_y - offset_y;
    let lane = ((content_y - RULER_H) / row_h).floor().max(0.0) as usize;
    Some(lane.min(lanes - 1))
}

/// New scroll offset that keeps `playhead_px` inside the visible window,
/// or `None` when it is already comfortably visible.
///
/// Used while playback runs and Settings → follow_playhead is on. The
/// playhead parks a quarter into the viewport instead of snapping to an
/// edge, so following is calm rather than jittery. Offsets are negative
/// (content moves left), matching GPUI's scroll convention.
pub(crate) fn follow_offset(scroll: &ScrollHandle, playhead_px: f32) -> Option<Point<Pixels>> {
    let bounds = scroll.bounds();
    let viewport_w: f32 = bounds.size.width.into();
    if viewport_w <= 1.0 {
        return None;
    }
    let offset = scroll.offset();
    let offset_x: f32 = offset.x.into();
    let max_x: f32 = scroll.max_offset().width.into();
    let left = -offset_x;
    let right = left + viewport_w;
    let margin = (viewport_w * 0.1).clamp(16.0, 64.0);
    if playhead_px >= left + margin && playhead_px <= right - margin {
        return None;
    }
    let target = (playhead_px - viewport_w * 0.25).clamp(0.0, max_x.max(0.0));
    Some(gpui::point(px(-target), offset.y))
}

impl TimelinePanel {
    /// Timeline tick under a window-space x, accounting for the scroll
    /// container's on-screen bounds and current scroll offset.
    pub(crate) fn ticks_at_window_x(&self, window_x: f32, cx: &Context<Self>) -> i64 {
        tick_at_window_x(
            &self.scroll_handle,
            self.editor.read(cx).timeline.px_per_second,
            window_x,
        )
    }

    /// Ctrl+wheel zooms around the cursor tick; Shift+wheel pans
    /// horizontally. Plain wheel keeps GPUI's native offset scrolling.
    /// Any manual scroll during playback suspends follow-playhead until the
    /// transport stops, so auto-follow never fights the user.
    pub(crate) fn on_timeline_wheel(&mut self, event: &ScrollWheelEvent, cx: &mut Context<Self>) {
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
            if self.editor.read(cx).playing {
                self.follow_suspended = true;
            }
            let offset = self.scroll_handle.offset();
            let offset_x: f32 = offset.x.into();
            // Offsets go negative as content scrolls left, so a wheel-down
            // delta (positive) pans rightwards by subtracting.
            self.scroll_handle
                .set_offset(gpui::point(px(offset_x - delta_px), offset.y));
            cx.notify();
        } else if self.editor.read(cx).playing {
            // Plain wheel is GPUI's native scroll; just stop following.
            self.follow_suspended = true;
        }
    }

    /// Finish a rubber-band drag: select every clip overlapping the
    /// rectangle (lanes by y-band, clips by tick range).
    pub(crate) fn rubber_select(&mut self, cx: &mut Context<Self>) {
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
        let row_h = f64::from(track_height(&self.editor.read(cx).settings));
        let lane0 = ((content_y0 - f64::from(RULER_H)) / row_h).floor().max(0.0) as usize;
        let lane1 = ((content_y1 - f64::from(RULER_H)) / row_h)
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
    pub(crate) fn seek_to_window_x(&self, window_x: f32, cx: &mut Context<Self>) {
        let ticks = self.ticks_at_window_x(window_x, cx);
        self.editor.update(cx, |editor, cx| {
            editor.seek(ticks);
            editor.after_playhead_move(cx);
            cx.notify();
        });
    }
}
