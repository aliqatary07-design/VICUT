//! Track header column and clip lanes (cards, thumbnails, waveforms).

use gpui::{
    Context, CursorStyle, Div, MouseButton, ObjectFit, SharedString, div, img, prelude::*, px,
};

use crate::components::{Icon, IconButton, IconName, tooltip};
use crate::editor::EditorState;
use crate::theme::{Radii, SemanticColors};
use crate::timeline_state::{self, AssetDropPreview, TimelineTool};

use super::drag::{DragKind, DragState};
use super::headers::{
    clip_color, toggle_track_lock, toggle_track_mute, toggle_track_visible, track_flag_button,
    track_kind_color, track_kind_icon, track_solo_button,
};
use super::{HEADER_W, RULER_H, TRIM_HANDLE_W, TimelinePanel, track_height};

/// Fixed header column plus the scrollable lane column, one row per track
/// in deterministic paint order (main, overlays, audio).
#[allow(clippy::too_many_arguments)]
pub(crate) fn track_columns(
    panel: &TimelinePanel,
    state: &EditorState,
    colors: SemanticColors,
    radii: Radii,
    px_per_second: f64,
    selected: &[String],
    drop_preview: Option<AssetDropPreview>,
    cx: &Context<TimelinePanel>,
) -> (Div, Div) {
    let row_h = track_height(&state.settings);
    let locale = state.settings.locale();
    let mut headers = div().flex().flex_col().flex_none().w(px(HEADER_W)).child(
        div()
            .flex_none()
            .h(px(RULER_H))
            .border_b_1()
            .border_color(colors.border)
            .bg(colors.ruler),
    );
    let mut lanes = div().flex().flex_col().flex_none();
    let main_id = state.project.tracks.main.id.clone();
    let mut overlay_number = 2usize;
    let mut audio_number = 1usize;
    for (track_index, track) in timeline_state::all_tracks(&state.project)
        .into_iter()
        .enumerate()
    {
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
        headers = headers.child(track_header(
            panel,
            track,
            track_index,
            &track_tag,
            row_h,
            &colors,
            &main_id,
            locale,
            cx,
        ));
        lanes = lanes.child(track_lane(
            panel,
            state,
            track,
            track_index,
            row_h,
            px_per_second,
            selected,
            drop_preview,
            &colors,
            radii,
            cx,
        ));
    }
    (headers, lanes)
}

/// One track header: kind icon, tag, name, remove, and flag toggles.
/// Rows shorter than 46 px show only the title line (flags stay reachable
/// through the right-click track menu).
fn track_header(
    panel: &TimelinePanel,
    track: &vicut_core::Track,
    track_index: usize,
    track_tag: &str,
    row_h: f32,
    colors: &SemanticColors,
    main_id: &str,
    locale: vicut_text::Locale,
    cx: &Context<TimelinePanel>,
) -> Div {
    let dim = if track.muted { 0.55 } else { 1.0 };
    let mut title = div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .min_w_0()
        .child(
            Icon::new(track_kind_icon(track.kind))
                .size(11.0)
                .color(track_kind_color(colors, track.kind)),
        )
        .child(
            div()
                .flex_none()
                .text_color(colors.muted_foreground)
                .child(track_tag.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(track.name.clone()),
        );
    if track.id != main_id {
        let remove_editor = panel.editor.clone();
        let remove_id = track.id.clone();
        let remove_label = vicut_text::translate(vicut_text::StrKey::RemoveTrack, locale);
        title = title.child(
            div()
                .id(("track-remove-wrap", track_index))
                .flex_none()
                .tooltip(tooltip(remove_label))
                .child(
                    IconButton::new(("track-remove", track_index), IconName::Close, remove_label)
                        .size(10.0)
                        .on_click(move |_, _, cx| {
                            let id = remove_id.clone();
                            remove_editor.update(cx, |e, cx| {
                                if let Err(message) = e.remove_track(&id) {
                                    e.status = message;
                                }
                                cx.notify();
                            });
                        }),
                ),
        );
    }

    let mut controls = div().flex().items_center().child(track_flag_button(
        ("track-lock", track_index),
        IconName::Lock,
        vicut_text::translate(vicut_text::StrKey::Lock, locale),
        track.locked,
        panel.editor.clone(),
        track.id.clone(),
        toggle_track_lock,
    ));
    controls = controls
        .child(track_flag_button(
            ("track-mute", track_index),
            IconName::Volume,
            vicut_text::translate(vicut_text::StrKey::Mute, locale),
            track.muted,
            panel.editor.clone(),
            track.id.clone(),
            toggle_track_mute,
        ))
        .child(track_solo_button(
            ("track-solo", track_index),
            track.solo,
            panel.editor.clone(),
            track.id.clone(),
        ));
    if track.kind != vicut_core::TrackKind::Audio {
        controls = controls.child(track_flag_button(
            ("track-vis", track_index),
            if track.visible {
                IconName::Eye
            } else {
                IconName::EyeOff
            },
            if track.visible {
                vicut_text::translate(vicut_text::StrKey::HideTrack, locale)
            } else {
                vicut_text::translate(vicut_text::StrKey::ShowTrack, locale)
            },
            !track.visible,
            panel.editor.clone(),
            track.id.clone(),
            toggle_track_visible,
        ));
    }

    let header_track_id = track.id.clone();
    let hover_bg = colors.panel_elevated;
    div()
        .flex_none()
        .h(px(row_h))
        .px_2()
        .py(px(1.0))
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(2.0))
        .overflow_hidden()
        .border_b_1()
        .border_color(colors.border)
        .bg(colors.track_header)
        .text_color(colors.foreground)
        .text_xs()
        .opacity(dim)
        .hover(move |style| style.bg(hover_bg))
        .child(title)
        .child(controls)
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
        )
}

/// One track lane: alternating surface, clips positioned by time, and the
/// library-drop hover tint.
#[allow(clippy::too_many_arguments)]
fn track_lane(
    panel: &TimelinePanel,
    state: &EditorState,
    track: &vicut_core::Track,
    track_index: usize,
    row_h: f32,
    px_per_second: f64,
    selected: &[String],
    drop_preview: Option<AssetDropPreview>,
    colors: &SemanticColors,
    radii: Radii,
    cx: &Context<TimelinePanel>,
) -> impl IntoElement {
    let dim = if track.muted { 0.55 } else { 1.0 };
    let lane_bg = match drop_preview.filter(|preview| preview.lane == track_index) {
        Some(preview) if preview.compatible => colors.accent_tint,
        Some(_) => colors.warning.opacity(0.14),
        None if track_index % 2 == 0 => colors.timeline,
        None => colors.lane_alt,
    };
    let mut lane = div()
        .id(SharedString::from(format!("lane-{}", track.id)))
        .relative()
        .flex_none()
        .h(px(row_h))
        .w_full()
        .bg(lane_bg)
        .border_b_1()
        .border_color(colors.border)
        .opacity(dim)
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
    let view_w: f32 = panel.scroll_handle.bounds().size.width.into();
    let scroll_x: f32 = panel.scroll_handle.offset().x.into();
    let cull = view_w > 1.0;
    let vis_left = (-scroll_x - 200.0).max(0.0);
    let vis_right = -scroll_x + view_w + 200.0;

    for clip in &track.clips {
        let is_dragging = panel.drag.as_ref().is_some_and(|d| d.clip_id == clip.id);
        if cull && !is_dragging {
            let c_left = timeline_state::ticks_to_px(clip.start.as_ticks(), px_per_second) as f32;
            let c_right = timeline_state::ticks_to_px(clip.end().as_ticks(), px_per_second) as f32;
            if c_right < vis_left || c_left > vis_right {
                continue;
            }
        }
        lane = lane.child(clip_card(
            panel,
            state,
            track,
            clip,
            row_h,
            px_per_second,
            selected,
            colors,
            radii,
            cx,
        ));
    }
    lane
}

/// Icon for a clip's media kind.
fn clip_kind_icon(clip: &vicut_core::Clip, kind: vicut_core::TrackKind) -> IconName {
    if clip.text.is_some() {
        IconName::Text
    } else if clip.adjustment.is_some() {
        IconName::Effects
    } else if kind == vicut_core::TrackKind::Audio {
        IconName::Audio
    } else {
        IconName::Media
    }
}

/// Waveform bar strip from the clip asset's decoded peaks, sampled over
/// the clip's source window. Pure divs, count capped by pixel width so
/// rendering stays trivial. Amplitude follows clip volume (a visual
/// mirror of the mix/export gain).
fn waveform_strip(
    state: &EditorState,
    clip: &vicut_core::Clip,
    width: f32,
    row_h: f32,
    colors: &SemanticColors,
) -> Div {
    let wave_h = (row_h * 0.3).clamp(5.0, 14.0);
    let mut strip = div()
        .absolute()
        .left(px(3.0))
        .right(px(3.0))
        .bottom(px(2.0))
        .h(px(wave_h))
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
        let src_span = clip.duration.as_ticks() as f64 * clip.speed as f64;
        let asset_duration = asset.duration_ticks as f64;
        let bar_bg = colors.primary_foreground.opacity(0.7);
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
                    .h(px(
                        (peak.clamp(0.0, 1.0) * volume_scale * (wave_h - 2.0)).max(1.0)
                    ))
                    .bg(bar_bg)
            })
            .collect();
        strip = strip.children(bars);
    }
    strip
}

/// One edge trim handle: invisible until the card or handle is hovered,
/// always visible on the selected clip.
fn trim_handle(
    clip_id: String,
    track_id: String,
    kind: DragKind,
    orig_start: i64,
    orig_end: i64,
    is_selected: bool,
    group: SharedString,
    colors: &SemanticColors,
    left: bool,
    cx: &Context<TimelinePanel>,
) -> Div {
    let handle_clip = clip_id.clone();
    let handle_track = track_id;
    let select_id = clip_id;
    let handle_bg = if is_selected {
        colors.primary
    } else {
        colors.primary_foreground.opacity(0.35)
    };
    div()
        .absolute()
        .top(px(0.0))
        .bottom(px(0.0))
        .w(px(TRIM_HANDLE_W))
        .when(left, |this| this.left(px(0.0)))
        .when(!left, |this| this.right(px(0.0)))
        .cursor(CursorStyle::ResizeLeftRight)
        .bg(handle_bg)
        .opacity(if is_selected { 1.0 } else { 0.0 })
        .group_hover(group, |style| style.opacity(1.0))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |panel, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                let x: f32 = event.position.x.into();
                panel.drag = Some(DragState {
                    kind,
                    clip_id: handle_clip.clone(),
                    track_id: handle_track.clone(),
                    anchor_x: x,
                    orig_start,
                    orig_end,
                    preview_start: orig_start,
                    preview_end: orig_end,
                    snap_line: None,
                    copy_on_drop: false,
                    target_track_id: None,
                });
                panel.editor.update(cx, |editor, cx| {
                    editor.timeline.select(&select_id);
                    cx.notify();
                });
            }),
        )
}

/// One clip card: media-tinted rounded card, optional thumbnail,
/// icon + name + duration, waveform, trim handles, and pointer handlers
/// (body move / razor split / right-click menu).
fn clip_card(
    panel: &TimelinePanel,
    state: &EditorState,
    track: &vicut_core::Track,
    clip: &vicut_core::Clip,
    row_h: f32,
    px_per_second: f64,
    selected: &[String],
    colors: &SemanticColors,
    radii: Radii,
    cx: &Context<TimelinePanel>,
) -> impl IntoElement {
    let (disp_start, disp_end) = match &panel.drag {
        Some(drag) if drag.clip_id == clip.id => (drag.preview_start, drag.preview_end),
        _ => (clip.start.as_ticks(), clip.end().as_ticks()),
    };
    let left = timeline_state::ticks_to_px(disp_start, px_per_second).max(0.0) as f32;
    let width = timeline_state::ticks_to_px(disp_end - disp_start, px_per_second).max(4.0) as f32;
    let clip_id = clip.id.clone();
    let track_id = track.id.clone();
    let start_ticks = clip.start.as_ticks();
    let end_ticks = clip.end().as_ticks();
    let is_selected = selected.contains(&clip_id);
    let group = SharedString::from(format!("clip-group-{clip_id}"));
    let text_color = colors.primary_foreground;

    let thumbnail = clip
        .asset_id
        .as_ref()
        .and_then(|asset_id| state.assets.iter().find(|a| &a.id == asset_id))
        .and_then(|asset| asset.thumbnail.clone());
    let thumbnail_layer = div()
        .absolute()
        .inset_0()
        .when(width >= 72.0, |this| match thumbnail {
            Some(thumb) => this.child(
                img(thumb)
                    .object_fit(ObjectFit::Cover)
                    .w_full()
                    .h_full()
                    .opacity(0.85),
            ),
            None => this,
        });

    let scroll_x: f32 = panel.scroll_handle.offset().x.into();
    let sticky_pad = (-scroll_x - left).max(0.0).min((width - 56.0).max(0.0));
    let content = div()
        .relative()
        .flex()
        .items_center()
        .gap(px(3.0))
        .pl(px(5.0 + sticky_pad))
        .pr(px(5.0))
        .pt(px(2.0))
        .min_w_0()
        .when(width >= 36.0, |this| {
            this.child(
                Icon::new(clip_kind_icon(clip, track.kind))
                    .size(10.0)
                    .color(text_color),
            )
        })
        .when(width >= 52.0, |this| {
            this.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(clip.name.clone()),
            )
        })
        .when(width >= 76.0 && (clip.speed - 1.0).abs() > 0.01, |this| {
            this.child(
                div()
                    .flex_none()
                    .px(px(3.0))
                    .rounded(radii.xs)
                    .bg(colors.overlay_scrim)
                    .text_size(px(9.0))
                    .child(format!("{:.1}x", clip.speed)),
            )
        })
        .when(width >= 88.0 && clip.volume <= 0.001, |this| {
            this.child(
                div()
                    .flex_none()
                    .px(px(3.0))
                    .rounded(radii.xs)
                    .bg(colors.overlay_scrim)
                    .text_size(px(9.0))
                    .child("0%"),
            )
        })
        .when(width >= 120.0, |this| {
            this.child(
                div()
                    .flex_none()
                    .opacity(0.75)
                    .child(timeline_state::format_duration_label(disp_end - disp_start)),
            )
        });

    let body_id = clip_id.clone();
    let body_track = track_id.clone();
    let body_start = start_ticks;
    let body_end = end_ticks;
    let ctx_id = clip_id.clone();
    let ctx_track = track_id.clone();

    let cursor = match state.timeline.tool {
        TimelineTool::Slip => CursorStyle::Crosshair,
        TimelineTool::Slide => CursorStyle::ResizeLeftRight,
        _ => CursorStyle::Arrow,
    };
    let hover_border = if is_selected {
        colors.accent_hover
    } else {
        colors.muted_foreground
    };
    let base_border = if is_selected {
        colors.primary
    } else {
        colors.border
    };

    let fade_in_px = (timeline_state::ticks_to_px(clip.fade_in.as_ticks(), px_per_second) as f32)
        .min(width * 0.45);
    let fade_out_px = (timeline_state::ticks_to_px(clip.fade_out.as_ticks(), px_per_second) as f32)
        .min(width * 0.45);

    div()
        .group(group.clone())
        .id(SharedString::from(format!("clip-{clip_id}")))
        .absolute()
        .left(px(left))
        .top(px(4.0))
        .h(px((row_h - 8.0).max(12.0)))
        .w(px(width))
        .rounded(radii.sm)
        .cursor(cursor)
        .bg(clip_color(colors, clip, &track.kind))
        .when(is_selected, |this| this.border_2())
        .when(!is_selected, |this| this.border_1())
        .border_color(base_border)
        .shadow_sm()
        .overflow_hidden()
        .text_color(text_color)
        .text_xs()
        .hover(move |style| style.border_color(hover_border))
        .child(thumbnail_layer)
        .when(fade_in_px >= 2.0, |this| {
            this.child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .w(px(fade_in_px))
                    .h(px(3.0))
                    .bg(colors.primary_foreground.opacity(0.65)),
            )
        })
        .when(fade_out_px >= 2.0, |this| {
            this.child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .right(px(0.0))
                    .w(px(fade_out_px))
                    .h(px(3.0))
                    .bg(colors.primary_foreground.opacity(0.65)),
            )
        })
        .child(content)
        .child(waveform_strip(state, clip, width, row_h, colors))
        .child(trim_handle(
            clip_id.clone(),
            track_id.clone(),
            DragKind::TrimStart,
            start_ticks,
            end_ticks,
            is_selected,
            group.clone(),
            colors,
            true,
            cx,
        ))
        .child(trim_handle(
            clip_id,
            track_id,
            DragKind::TrimEnd,
            start_ticks,
            end_ticks,
            is_selected,
            group,
            colors,
            false,
            cx,
        ))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |panel, event: &gpui::MouseDownEvent, _window, cx| {
                // Selecting/dragging a clip must not also seek via the
                // lane handler underneath.
                cx.stop_propagation();
                let x: f32 = event.position.x.into();
                // Razor tool: clicking a clip cuts it at the exact tick
                // under the cursor (no drag).
                if panel.editor.read(cx).timeline.tool == TimelineTool::Razor {
                    let ticks = panel.ticks_at_window_x(x, cx);
                    if ticks > body_start && ticks < body_end {
                        panel.editor.update(cx, |editor, cx| {
                            if let Err(message) = editor.split_clip_at(&body_track, &body_id, ticks)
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
                    snap_line: None,
                    copy_on_drop: event.modifiers.alt,
                    target_track_id: None,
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
        )
}
