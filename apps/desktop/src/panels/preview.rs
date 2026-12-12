//! Preview panel: transport + what plays at the playhead.
//!
//! Layers, timecode, captions, and grades come from the real composition
//! ([`crate::preview_model::compose_preview`]); every ready layer is
//! decoded in the background by `vicut-media` and composited (opacity +
//! fade envelopes, z-order) into the monitor's GPUI `RenderImage`.

use gpui::{
    Context, CursorStyle, Entity, MouseButton, ObjectFit, Subscription, Window, canvas, div, img,
    prelude::*, px, relative,
};

use crate::components::{Badge, BadgeVariant, Button, ButtonSize, Label};
use crate::editor::{EditorState, GizmoMode};
use crate::preview_model::{LayerStatus, PreviewLayer};
use crate::theme::ActiveTheme;

pub(crate) struct Preview {
    editor: Entity<EditorState>,
    _subscription: Subscription,
}

impl Preview {
    pub(crate) fn new(editor: Entity<EditorState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&editor, |_, _, cx| cx.notify());
        Self {
            editor,
            _subscription: subscription,
        }
    }
}

/// Parse a style color (`#RRGGBB`) into a GPUI rgb value. Styles are
/// validated at edit time, so the fallback only guards hand-edited files.
fn parse_hex_rgb(color: &str) -> u32 {
    u32::from_str_radix(color.trim().trim_start_matches('#'), 16).unwrap_or(0xFFFFFF)
}

fn font_weight_for(weight: u16) -> gpui::FontWeight {
    if weight >= 700 {
        gpui::FontWeight::BOLD
    } else if weight >= 500 {
        gpui::FontWeight::MEDIUM
    } else {
        gpui::FontWeight::NORMAL
    }
}

fn status_badge(status: LayerStatus) -> Badge {
    match status {
        LayerStatus::Ready => Badge::new("ready"),
        LayerStatus::Missing => Badge::new("missing").variant(BadgeVariant::Destructive),
        LayerStatus::Unattached => Badge::new("card").variant(BadgeVariant::Secondary),
    }
}

fn track_of_clip(state: &EditorState, clip_id: &str) -> Option<String> {
    [&state.project.tracks.main]
        .into_iter()
        .chain(state.project.tracks.overlay.iter())
        .chain(state.project.tracks.audio.iter())
        .find(|t| t.clips.iter().any(|c| c.id == clip_id))
        .map(|t| t.id.clone())
}

/// Axis-aligned monitor fraction rect `(left, top, width, height)` for
/// one preview layer (rotation ignored — the box tracks the layer's
/// unrotated footprint; letterboxing is accounted for via contain fit).
fn layer_screen_rect(state: &EditorState, layer: &PreviewLayer) -> Option<(f32, f32, f32, f32)> {
    let rect = state.monitor_rect;
    if rect.2 <= 0.0 || rect.3 <= 0.0 {
        return None;
    }
    let canvas_w = state.project.width.max(1) as f32;
    let canvas_h = state.project.height.max(1) as f32;
    let clip = [&state.project.tracks.main]
        .into_iter()
        .chain(state.project.tracks.overlay.iter())
        .chain(state.project.tracks.audio.iter())
        .flat_map(|t| t.clips.iter())
        .find(|c| c.id == layer.clip_id)?;
    let (asset_w, asset_h) = match clip
        .asset_id
        .as_ref()
        .and_then(|aid| state.assets.iter().find(|a| &a.id == aid))
    {
        Some(asset) => (
            asset.width.unwrap_or(state.project.width).max(1) as f32,
            asset.height.unwrap_or(state.project.height).max(1) as f32,
        ),
        None => (canvas_w, canvas_h),
    };
    let cap = state.settings.preview_max_width(state.project.width) as f32;
    let decoded_w = asset_w.min(cap).max(2.0);
    let decoded_h = decoded_w * asset_h / asset_w.max(1.0);
    let tr = &layer.transform;
    let layer_w = decoded_w * tr.scale_x.abs().max(0.01);
    let layer_h = decoded_h * tr.scale_y.abs().max(0.01);
    let left = tr.pos_x - tr.anchor_x * layer_w;
    let top = tr.pos_y - tr.anchor_y * layer_h;
    let s = (rect.2 / canvas_w).min(rect.3 / canvas_h);
    let off_x = (rect.2 - canvas_w * s) / 2.0;
    let off_y = (rect.3 - canvas_h * s) / 2.0;
    Some((
        (off_x + left * s) / rect.2,
        (off_y + top * s) / rect.3,
        layer_w * s / rect.2,
        layer_h * s / rect.3,
    ))
}

/// One gizmo handle (corner scale / top rotation). Mouse-down starts the
/// editor drag transaction; the shell forwards move/up globally.
fn gizmo_handle(
    editor: Entity<EditorState>,
    track: String,
    clip: String,
    mode: GizmoMode,
    cursor: CursorStyle,
) -> impl IntoElement {
    div()
        .w(px(10.0))
        .h(px(10.0))
        .rounded_full()
        .bg(gpui::rgb(0x4F46E5))
        .cursor(cursor)
        .on_mouse_down(
            MouseButton::Left,
            move |event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                let (x, y) = (event.position.x.into(), event.position.y.into());
                let track = track.clone();
                let clip = clip.clone();
                editor.update(cx, |e, cx| {
                    e.begin_gizmo(mode, track, clip, x, y);
                    cx.notify();
                });
            },
        )
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = window.theme().colors;
        let radius = window.theme().radius;
        let state = self.editor.read(cx);
        let frame = state.preview_frame();
        let duration = state.duration_ticks().max(1);
        let progress = (frame.at_ticks as f64 / duration as f64).clamp(0.0, 1.0);
        let playing = state.playing;
        // Text overlays paint over the monitor at their styled canvas
        // position (export renders the same style via drawtext). The
        // anchor shift is estimated from font size + copy length because
        // GPUI has no %-translate; left-anchored styles (lower thirds)
        // land exactly, centered ones approximately.
        let mut text_overlays: Vec<gpui::AnyElement> = Vec::new();
        let monitor_scale = 260.0 / state.project.height.max(1) as f32;
        for text in &frame.texts {
            let style = &text.style;
            let font_px = (style.font_size_px * monitor_scale).clamp(9.0, 64.0);
            let anchor = style
                .anchor
                .clone()
                .unwrap_or(vicut_core::TextPosition { x: 0.5, y: 0.5 });
            let est_w = (font_px * 0.62) * style.text.chars().count().max(1) as f32;
            let mut element = div()
                .absolute()
                .left(relative(style.position.x.clamp(0.0, 1.0)))
                .top(relative(style.position.y.clamp(0.0, 1.0)))
                .ml(px(-est_w * anchor.x))
                .mt(px(-font_px * 1.2 * anchor.y))
                .text_size(px(font_px))
                .font_weight(font_weight_for(style.font_weight))
                .text_color(gpui::rgb(parse_hex_rgb(&style.color)))
                .opacity(text.opacity.clamp(0.0, 1.0));
            if let Some(background) = &style.background {
                let pad = background.padding_px.unwrap_or(10.0) * monitor_scale;
                element = element
                    .bg(gpui::rgba((parse_hex_rgb(&background.color) << 8) | 0xBF))
                    .p(px(pad.clamp(2.0, 24.0)))
                    .rounded(px(4.0));
            }
            element = element.child(style.text.clone());
            text_overlays.push(element.into_any_element());
        }
        let editor = self.editor.clone();
        if state.preview_decode_key().is_some() {
            let decode_editor = editor.clone();
            window.on_next_frame(move |_window, cx| {
                decode_editor.update(cx, |editor, cx| editor.request_preview_decode(cx));
            });
        }
        if playing {
            // Sustained animation loop: advance by the real elapsed time
            // and install the stream's next frame on every vsync — the
            // documented GPUI pattern for continuously animated content
            // such as a video player. `playback_stalled` in the ticker
            // rescues playback if the window stops drawing.
            let tick_editor = editor.clone();
            window.on_next_frame(move |_window, cx| {
                tick_editor.update(cx, |editor, cx| editor.playback_advance(cx));
            });
        }
        if !state.prev_frames_to_drop.is_empty() {
            let drop_editor = editor.clone();
            let queued = state.prev_frames_to_drop.clone();
            let queued_count = queued.len();
            window.on_next_frame(move |_window, cx| {
                for image in &queued {
                    cx.drop_image(image.clone(), None);
                }
                drop_editor.update(cx, |editor, _cx| {
                    // Drain only the snapshot we just dropped; frames
                    // queued since this render stay for the next one.
                    let n = queued_count.min(editor.prev_frames_to_drop.len());
                    editor.prev_frames_to_drop.drain(..n);
                });
            });
        }

        let mut layers = div()
            .id("preview-layers-scroll")
            .flex()
            .flex_col()
            .gap_1()
            .overflow_y_scroll();
        if frame.layers.is_empty() {
            layers = layers.child(
                div()
                    .p_3()
                    .text_sm()
                    .text_color(colors.muted_foreground)
                    .child("Nothing under the playhead — place media from the Browser, then press Space."),
            );
        }
        for (index, layer) in frame.layers.iter().enumerate() {
            layers = layers.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(radius)
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.card)
                    .child(Badge::new(format!("#{}", layer.order)).variant(BadgeVariant::Outline))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(Label::new(layer.clip_name.clone()))
                            .child(
                                Label::new(format!(
                                    "opacity {:.0}% · src +{:.3}s",
                                    layer.opacity * 100.0,
                                    layer.source_ticks as f64 / 120_000.0
                                ))
                                .muted(),
                            ),
                    )
                    .child(status_badge(layer.status))
                    .into_any_element(),
            );
            let _ = index;
        }

        let transport = |id: &'static str, label: &'static str, action: fn(&mut EditorState)| {
            let editor = editor.clone();
            Button::new(id, label)
                .size(ButtonSize::Small)
                .on_click(move |_, _, cx| {
                    editor.update(cx, |editor, cx| {
                        action(editor);
                        editor.request_preview_decode(cx);
                        editor.after_playhead_move(cx);
                        cx.notify();
                    });
                })
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .min_w_0()
            .bg(colors.background)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(colors.border)
                    .child(Label::new(format!("Preview · {}", frame.timecode)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(if playing {
                                Badge::new("playing")
                            } else {
                                Badge::new("paused").variant(BadgeVariant::Secondary)
                            })
                            .child({
                                let editor = editor.clone();
                                let on = state.settings.scopes_enabled;
                                Button::new(
                                    "preview-scopes",
                                    if on { "Scopes: On" } else { "Scopes: Off" },
                                )
                                .size(ButtonSize::Small)
                                .variant(if on {
                                    crate::components::ButtonVariant::Default
                                } else {
                                    crate::components::ButtonVariant::Secondary
                                })
                                .on_click(move |_, _, cx| {
                                    editor.update(cx, |editor, cx| {
                                        editor.settings.scopes_enabled =
                                            !editor.settings.scopes_enabled;
                                        editor.status = format!(
                                            "Scopes panel {}.",
                                            if editor.settings.scopes_enabled {
                                                "on"
                                            } else {
                                                "off"
                                            }
                                        );
                                        cx.notify();
                                    });
                                })
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .child(transport("preview-start", "|◀", EditorState::seek_to_start))
                    .child(transport("preview-back", "−1f", |ed| ed.step_frames(-1)))
                    .child({
                        let editor = editor.clone();
                        Button::new("preview-play", if playing { "Pause" } else { "Play" })
                            .size(ButtonSize::Small)
                            .on_click(move |_, _, cx| {
                                editor.update(cx, |editor, cx| {
                                    editor.toggle_play();
                                    editor.request_preview_decode(cx);
                                    editor.after_playhead_move(cx);
                                    cx.notify();
                                });
                            })
                    })
                    .child({
                        let editor = editor.clone();
                        let looping = state.loop_playback;
                        Button::new(
                            "preview-loop",
                            if looping { "Loop: On" } else { "Loop: Off" },
                        )
                        .size(ButtonSize::Small)
                        .variant(if looping {
                            crate::components::ButtonVariant::Default
                        } else {
                            crate::components::ButtonVariant::Secondary
                        })
                        .on_click(move |_, _, cx| {
                            editor.update(cx, |editor, cx| {
                                editor.loop_playback = !editor.loop_playback;
                                editor.status = format!(
                                    "Loop playback {}.",
                                    if editor.loop_playback { "on" } else { "off" }
                                );
                                cx.notify();
                            });
                        })
                    })
                    .child({
                        let editor = editor.clone();
                        let on = state.settings.safe_area;
                        Button::new(
                            "preview-safe-area",
                            if on { "Safe: On" } else { "Safe: Off" },
                        )
                        .size(ButtonSize::Small)
                        .variant(if on {
                            crate::components::ButtonVariant::Default
                        } else {
                            crate::components::ButtonVariant::Secondary
                        })
                        .on_click(move |_, _, cx| {
                            editor.update(cx, |editor, cx| {
                                editor.settings.safe_area = !editor.settings.safe_area;
                                editor.status = format!(
                                    "Safe-area guide {}.",
                                    if editor.settings.safe_area {
                                        "on"
                                    } else {
                                        "off"
                                    }
                                );
                                cx.notify();
                            });
                        })
                    })
                    .child(transport("preview-stop", "■", EditorState::stop))
                    .child(transport("preview-fwd", "+1f", |ed| ed.step_frames(1)))
                    .child(transport("preview-end", "▶|", EditorState::seek_to_end)),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(4.0))
                    .mx_3()
                    .rounded_full()
                    .bg(colors.muted)
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(colors.primary)
                            .w(relative(progress as f32)),
                    ),
            )
            .child({
                // Gizmo hit-test data (recomputed per render from the
                // composed frame; monitor rect comes from last paint).
                let hit_layers: Vec<(String, String, (f32, f32, f32, f32))> = frame
                    .layers
                    .iter()
                    .filter(|layer| layer.status == LayerStatus::Ready)
                    .filter_map(|layer| {
                        let track = track_of_clip(state, &layer.clip_id)?;
                        let rect = layer_screen_rect(state, layer)?;
                        Some((track, layer.clip_id.clone(), rect))
                    })
                    .collect();
                let hit_layers_right = hit_layers.clone();
                let selected_rect = state.timeline.selection.last().and_then(|clip_id| {
                    frame
                        .layers
                        .iter()
                        .find(|layer| &layer.clip_id == clip_id)
                        .and_then(|layer| layer_screen_rect(state, layer))
                });
                let selected_track_clip: Option<(String, String)> =
                    state.timeline.selection.last().and_then(|clip_id| {
                        track_of_clip(state, clip_id).map(|track| (track, clip_id.clone()))
                    });
                div()
                    .flex_none()
                    .relative()
                    .h(px(260.0))
                    .mx_3()
                    .mt_2()
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.muted)
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .child(match &state.preview_image {
                        Some((_, _, image)) => img(image.clone())
                            .object_fit(ObjectFit::Contain)
                            .w_full()
                            .h_full()
                            .into_any_element(),
                        None => Label::new(match &state.preview_error {
                            Some((err_tick, err_rev, message))
                                if *err_tick == state.timeline.playhead_ticks
                                    && *err_rev == state.rev =>
                            {
                                format!("Preview decode failed: {message}")
                            }
                            _ if state.preview_decode_pending
                                || frame
                                    .layers
                                    .iter()
                                    .any(|layer| layer.status == LayerStatus::Ready) =>
                            {
                                "Decoding preview frame…".to_string()
                            }
                            _ => "No decoded frame at the playhead — place media, then press Play."
                                .to_string(),
                        })
                        .muted()
                        .into_any_element(),
                    })
                    .children(text_overlays)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |panel, event: &gpui::MouseDownEvent, _window, cx| {
                            let (x, y): (f32, f32) =
                                (event.position.x.into(), event.position.y.into());
                            let rect = panel.editor.read(cx).monitor_rect;
                            if rect.2 <= 0.0 || rect.3 <= 0.0 {
                                return;
                            }
                            let (fx, fy) = ((x - rect.0) / rect.2, (y - rect.1) / rect.3);
                            let hit = hit_layers
                                .iter()
                                .rev()
                                .find(|(_, _, (l, t, w, h))| {
                                    fx >= *l && fx <= *l + *w && fy >= *t && fy <= *t + *h
                                })
                                .cloned();
                            panel.editor.update(cx, |editor, cx| {
                                editor.text_input_focused = false;
                                match hit {
                                    Some((track, clip, _)) => {
                                        editor.timeline.select(&clip);
                                        editor.begin_gizmo(GizmoMode::Move, track, clip, x, y);
                                    }
                                    None => editor.timeline.clear_selection(),
                                }
                                cx.notify();
                            });
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |panel, event: &gpui::MouseDownEvent, _window, cx| {
                            let (x, y): (f32, f32) =
                                (event.position.x.into(), event.position.y.into());
                            let rect = panel.editor.read(cx).monitor_rect;
                            let hit = if rect.2 > 0.0 && rect.3 > 0.0 {
                                let (fx, fy) = ((x - rect.0) / rect.2, (y - rect.1) / rect.3);
                                hit_layers_right
                                    .iter()
                                    .rev()
                                    .find(|(_, _, (l, t, w, h))| {
                                        fx >= *l && fx <= *l + *w && fy >= *t && fy <= *t + *h
                                    })
                                    .cloned()
                            } else {
                                None
                            };
                            panel.editor.update(cx, |editor, cx| {
                                editor.context_menu = Some(match hit {
                                    Some((track, clip, _)) => {
                                        crate::editor::ContextMenu::Clip { track, clip }
                                    }
                                    None => crate::editor::ContextMenu::Preview,
                                });
                                cx.notify();
                            });
                        }),
                    )
                    .child(
                        // Bounds capture for gizmo math (paint-phase update,
                        // same precedent as TextElement's last_bounds).
                        div().absolute().inset_0().child(canvas(
                            {
                                let bounds_editor = editor.clone();
                                move |bounds, _window, cx| {
                                    let captured: (f32, f32, f32, f32) = (
                                        bounds.origin.x.into(),
                                        bounds.origin.y.into(),
                                        bounds.size.width.into(),
                                        bounds.size.height.into(),
                                    );
                                    bounds_editor.update(cx, |e, _cx| {
                                        e.monitor_rect = captured;
                                    });
                                    bounds
                                }
                            },
                            |_bounds, _state, _window, _cx| {},
                        )),
                    )
                    .child(
                        div().when(true, |this| match (selected_rect, &selected_track_clip) {
                            (Some((l, t, w, h)), Some((track, clip))) => {
                                let track = track.clone();
                                let clip = clip.clone();
                                this.child(
                                    div()
                                        .absolute()
                                        .left(relative(l))
                                        .top(relative(t))
                                        .w(relative(w))
                                        .h(relative(h))
                                        .border_1()
                                        .border_color(colors.primary)
                                        .child(
                                            div()
                                                .absolute()
                                                .left(relative(0.0))
                                                .top(relative(0.0))
                                                .ml(px(-5.0))
                                                .mt(px(-5.0))
                                                .child(gizmo_handle(
                                                    editor.clone(),
                                                    track.clone(),
                                                    clip.clone(),
                                                    GizmoMode::Scale,
                                                    CursorStyle::ResizeLeftRight,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .left(relative(1.0))
                                                .top(relative(0.0))
                                                .ml(px(-5.0))
                                                .mt(px(-5.0))
                                                .child(gizmo_handle(
                                                    editor.clone(),
                                                    track.clone(),
                                                    clip.clone(),
                                                    GizmoMode::Scale,
                                                    CursorStyle::ResizeLeftRight,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .left(relative(0.0))
                                                .top(relative(1.0))
                                                .ml(px(-5.0))
                                                .mt(px(-5.0))
                                                .child(gizmo_handle(
                                                    editor.clone(),
                                                    track.clone(),
                                                    clip.clone(),
                                                    GizmoMode::Scale,
                                                    CursorStyle::ResizeLeftRight,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .left(relative(1.0))
                                                .top(relative(1.0))
                                                .ml(px(-5.0))
                                                .mt(px(-5.0))
                                                .child(gizmo_handle(
                                                    editor.clone(),
                                                    track.clone(),
                                                    clip.clone(),
                                                    GizmoMode::Scale,
                                                    CursorStyle::ResizeLeftRight,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .left(relative(0.5))
                                                .top(px(-12.0))
                                                .w(px(1.0))
                                                .h(px(12.0))
                                                .bg(colors.primary),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .left(relative(0.5))
                                                .top(px(-24.0))
                                                .ml(px(-7.0))
                                                .child(gizmo_handle(
                                                    editor.clone(),
                                                    track.clone(),
                                                    clip.clone(),
                                                    GizmoMode::Rotate,
                                                    CursorStyle::Crosshair,
                                                )),
                                        ),
                                )
                            }
                            _ => this,
                        }),
                    )
                    .child(div().when(state.is_gizmo_move_dragging(), |this| {
                        this.child(
                            div()
                                .absolute()
                                .left(relative(1.0 / 3.0))
                                .top_0()
                                .bottom_0()
                                .w(px(1.0))
                                .bg(colors.primary)
                                .opacity(0.6),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(relative(1.0 / 2.0))
                                .top_0()
                                .bottom_0()
                                .w(px(1.0))
                                .bg(colors.primary)
                                .opacity(0.6),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(relative(2.0 / 3.0))
                                .top_0()
                                .bottom_0()
                                .w(px(1.0))
                                .bg(colors.primary)
                                .opacity(0.6),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(relative(1.0 / 3.0))
                                .left_0()
                                .right_0()
                                .h(px(1.0))
                                .bg(colors.primary)
                                .opacity(0.6),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(relative(1.0 / 2.0))
                                .left_0()
                                .right_0()
                                .h(px(1.0))
                                .bg(colors.primary)
                                .opacity(0.6),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(relative(2.0 / 3.0))
                                .left_0()
                                .right_0()
                                .h(px(1.0))
                                .bg(colors.primary)
                                .opacity(0.6),
                        )
                    }))
                    .child(div().when(state.settings.safe_area, |this| {
                        let rect = state.monitor_rect;
                        if rect.2 > 0.0 && rect.3 > 0.0 {
                            let aspect = rect.2 / rect.3;
                            let inset = (0.5 - 0.5 * (9.0 / 16.0) / aspect).clamp(0.0, 0.45);
                            this.child(
                                div()
                                    .absolute()
                                    .left(relative(inset))
                                    .top_0()
                                    .bottom_0()
                                    .w(px(1.0))
                                    .bg(colors.primary)
                                    .opacity(0.8),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left(relative(1.0 - inset))
                                    .top_0()
                                    .bottom_0()
                                    .w(px(1.0))
                                    .bg(colors.primary)
                                    .opacity(0.8),
                            )
                        } else {
                            this
                        }
                    }))
                    .child(
                        div()
                            .absolute()
                            .bottom(px(6.0))
                            .right(px(6.0))
                            .px_2()
                            .py_0()
                            .rounded_full()
                            .border_1()
                            .border_color(colors.border)
                            .bg(colors.card)
                            .text_sm()
                            .text_color(colors.muted_foreground)
                            .child(format!(
                                "{}x{} · {} layer(s) · {} · {}",
                                if state.preview_canvas_size.0 == 0 {
                                    state.project.width
                                } else {
                                    state.preview_canvas_size.0
                                },
                                if state.preview_canvas_size.1 == 0 {
                                    state.project.height
                                } else {
                                    state.preview_canvas_size.1
                                },
                                frame
                                    .layers
                                    .iter()
                                    .filter(|layer| layer.status == LayerStatus::Ready)
                                    .count(),
                                frame.timecode,
                                state.settings.preview_resolution,
                            )),
                    )
            })
            .when(state.settings.scopes_enabled, |this| {
                match &state.scopes_image_cache {
                    Some((_, image)) => this.child(
                        img(image.clone())
                            .object_fit(ObjectFit::Contain)
                            .h(px(96.0))
                            .w_full()
                            .mx_3()
                            .mt_2(),
                    ),
                    None => this,
                }
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .id("preview-body-scroll")
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex_none()
                            .rounded(radius)
                            .border_1()
                            .border_color(colors.border)
                            .bg(colors.card)
                            .p_3()
                            .text_sm()
                            .child(if frame.captions.is_empty() {
                                "No captions at the playhead.".to_string()
                            } else {
                                frame.captions.join("\n")
                            }),
                    )
                    .child(Label::new(format!(
                        "{} layer(s) · {} grade(s)",
                        frame.layers.len(),
                        frame.grade_count
                    )))
                    .child(layers)
                    .when(!frame.missing_assets.is_empty(), |this| {
                        this.child(
                            div()
                                .text_sm()
                                .text_color(colors.destructive)
                                .child(format!(
                                    "Missing media: {} — reimport to relink.",
                                    frame.missing_assets.join(", ")
                                )),
                        )
                    }),
            )
    }
}
