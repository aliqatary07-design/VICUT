//! Preview panel: transport + what plays at the playhead.
//!
//! Layers, timecode, captions, and grades come from the real composition
//! ([`crate::preview_model::compose_preview`]); every ready layer is
//! decoded in the background by `vicut-media` and composited (opacity +
//! fade envelopes, z-order) into the monitor's GPUI `RenderImage`.

use gpui::{Context, Entity, ObjectFit, Subscription, Window, div, img, prelude::*, px, relative};

use crate::components::{Badge, BadgeVariant, Button, ButtonSize, Label};
use crate::editor::EditorState;
use crate::preview_model::LayerStatus;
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
            .w_1_2()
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
            .child(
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
                    ),
            )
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
