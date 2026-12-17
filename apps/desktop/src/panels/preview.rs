//! Preview panel: monitor stage, transport, and what plays at the playhead.
//!
//! Layers, timecode, captions, and grades come from the real composition
//! ([`crate::preview_model::compose_preview`]); every ready layer is
//! decoded in the background by `vicut-media` and composited (opacity +
//! fade envelopes, z-order) into the monitor's GPUI `RenderImage`.
//!
//! The stage is a framed black monitor with overlay controls and a
//! centered transport cluster. Zoom is local view state: it scales the
//! painted stage only (never the decode path), and the playhead/decode
//! generation keys are untouched.

use gpui::{
    Context, CursorStyle, Entity, MouseButton, ObjectFit, Subscription, Window, canvas, div, img,
    prelude::*, px, relative,
};
use vicut_text::{Locale, StrKey, translate};

use crate::components::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, EmptyState, Icon, IconButton, IconName,
    Label, Segmented, tooltip,
};
use crate::editor::{EditorState, GizmoMode};
use crate::preview_model::{LayerStatus, PreviewLayer};
use crate::theme::{ActiveTheme, SemanticColors};

/// Monitor zoom presets. Percentages are relative to the decoded frame's
/// native size (100% = one decoded pixel per logical pixel); `Fit` fills
/// the stage and letterboxes the frame with `ObjectFit::Contain`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum MonitorZoom {
    #[default]
    Fit,
    Half,
    Actual,
    Double,
}

impl MonitorZoom {
    const ALL: [Self; 4] = [Self::Fit, Self::Half, Self::Actual, Self::Double];

    fn label(self, locale: Locale) -> &'static str {
        match self {
            Self::Fit => translate(StrKey::Fit, locale),
            Self::Half => "50%",
            Self::Actual => "100%",
            Self::Double => "200%",
        }
    }

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|preset| *preset == self)
            .unwrap_or(0)
    }

    fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    /// Frame scale for non-fit presets (`None` = fill the stage).
    fn factor(self) -> Option<f32> {
        match self {
            Self::Fit => None,
            Self::Half => Some(0.5),
            Self::Actual => Some(1.0),
            Self::Double => Some(2.0),
        }
    }
}

pub(crate) struct Preview {
    editor: Entity<EditorState>,
    /// Local monitor zoom preset (view-only; never affects decoding).
    zoom: MonitorZoom,
    _subscription: Subscription,
}

impl Preview {
    pub(crate) fn new(editor: Entity<EditorState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&editor, |_, _, cx| cx.notify());
        Self {
            editor,
            zoom: MonitorZoom::default(),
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

fn status_badge(status: LayerStatus, locale: Locale) -> Badge {
    match status {
        LayerStatus::Ready => Badge::new(translate(StrKey::Ready, locale)),
        LayerStatus::Missing => {
            Badge::new(translate(StrKey::Missing, locale)).variant(BadgeVariant::Destructive)
        }
        LayerStatus::Unattached => {
            Badge::new(translate(StrKey::Card, locale)).variant(BadgeVariant::Secondary)
        }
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
    color: gpui::Hsla,
) -> impl IntoElement {
    div()
        .w(px(10.0))
        .h(px(10.0))
        .rounded_full()
        .border_1()
        .border_color(gpui::rgb(0x000000))
        .bg(color)
        .shadow_sm()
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

/// Icon transport control: runs `action`, then refreshes the preview decode
/// and the audio sync for the moved playhead (the same post-move sequence
/// the timeline transport uses).
fn transport_button(
    id: &'static str,
    icon: IconName,
    label: impl Into<gpui::SharedString>,
    active: bool,
    editor: Entity<EditorState>,
    action: impl Fn(&mut EditorState) + 'static,
) -> impl IntoElement {
    let label: gpui::SharedString = label.into();
    div()
        .id((id, 0_usize))
        .tooltip(tooltip(label.clone()))
        .child(
            IconButton::new((id, 1_usize), icon, label)
                .active(active)
                .on_click(move |_, _, cx| {
                    editor.update(cx, |editor, cx| {
                        action(editor);
                        editor.request_preview_decode(cx);
                        editor.after_playhead_move(cx);
                        cx.notify();
                    });
                }),
        )
}

/// Large circular play/pause control — the transport's primary action.
fn play_button(
    editor: Entity<EditorState>,
    playing: bool,
    colors: SemanticColors,
    locale: Locale,
) -> impl IntoElement {
    div()
        .id("preview-play")
        .tooltip(tooltip(format!(
            "{} (Space)",
            if playing {
                translate(StrKey::Pause, locale)
            } else {
                translate(StrKey::Play, locale)
            }
        )))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(40.0))
        .h(px(40.0))
        .rounded_full()
        .shadow_sm()
        .bg(colors.primary)
        .cursor_pointer()
        .hover(move |style| style.bg(colors.accent_hover))
        .active(move |style| style.bg(colors.accent_pressed))
        .on_click(move |_, _, cx| {
            editor.update(cx, |editor, cx| {
                editor.toggle_play();
                editor.request_preview_decode(cx);
                editor.after_playhead_move(cx);
                cx.notify();
            });
        })
        .child(
            Icon::new(if playing {
                IconName::Pause
            } else {
                IconName::Play
            })
            .size(18.0)
            .color(colors.primary_foreground),
        )
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = window.theme().colors;
        let radii = window.theme().radii;
        let state = self.editor.read(cx);
        let locale = state.settings.locale();
        let frame = state.preview_frame();
        let duration = state.duration_ticks();
        let progress = (frame.at_ticks as f64 / duration.max(1) as f64).clamp(0.0, 1.0);
        let playing = state.playing;
        let total_timecode = state
            .project
            .fps
            .timecode(vicut_core::MediaTime::from_ticks(duration.max(0)));
        let fps = state.project.fps.as_f64();
        let fps_text = if (fps - fps.round()).abs() < 0.005 {
            format!("{fps:.0} fps")
        } else {
            format!("{fps:.2} fps")
        };
        let (canvas_w, canvas_h) =
            if state.preview_canvas_size.0 == 0 || state.preview_canvas_size.1 == 0 {
                (state.project.width.max(1), state.project.height.max(1))
            } else {
                state.preview_canvas_size
            };
        let decode_error: Option<&str> = match &state.preview_error {
            Some((err_tick, err_rev, message))
                if *err_tick == state.timeline.playhead_ticks && *err_rev == state.rev =>
            {
                Some(message.as_str())
            }
            _ => None,
        };
        // Text overlays paint over the monitor at their styled canvas
        // position (export renders the same style via drawtext). The
        // anchor shift is estimated from font size + copy length because
        // GPUI has no %-translate; left-anchored styles (lower thirds)
        // land exactly, centered ones approximately.
        let mut text_overlays: Vec<gpui::AnyElement> = Vec::new();
        let monitor_scale = if state.monitor_rect.3 > 0.0 {
            state.monitor_rect.3 / state.project.height.max(1) as f32
        } else {
            260.0 / state.project.height.max(1) as f32
        };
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

        // Gizmo hit-test data (recomputed per render from the composed
        // frame; monitor rect comes from last paint).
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

        let mut layers = div()
            .id("preview-layers-scroll")
            .flex()
            .flex_col()
            .gap_1()
            .overflow_y_scroll();
        if frame.layers.is_empty() {
            layers = layers.child(
                div()
                    .p_2()
                    .text_sm()
                    .text_color(colors.muted_foreground)
                    .child(translate(StrKey::NothingUnderPlayhead, locale)),
            );
        }
        for layer in &frame.layers {
            layers = layers.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(radii.md)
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
                                    "{} {:.0}% · src +{:.3}s",
                                    translate(StrKey::Opacity, locale),
                                    layer.opacity * 100.0,
                                    layer.source_ticks as f64 / 120_000.0
                                ))
                                .muted(),
                            ),
                    )
                    .child(status_badge(layer.status, locale))
                    .into_any_element(),
            );
        }

        // Monitor placeholder card (panel surface so it stays readable on
        // the black stage in both themes).
        let empty_card = |title: &'static str, description: &'static str, icon: IconName| {
            div()
                .w_full()
                .max_w(px(320.0))
                .rounded(radii.md)
                .border_1()
                .border_color(colors.border)
                .bg(colors.panel)
                .shadow_sm()
                .child(
                    EmptyState::new(title)
                        .icon(Icon::new(icon).size(20.0))
                        .description(description),
                )
        };
        let media: gpui::AnyElement = match &state.preview_image {
            Some((_, _, image)) => img(image.clone())
                .object_fit(ObjectFit::Contain)
                .w_full()
                .h_full()
                .into_any_element(),
            None => {
                let waiting = state.preview_decode_pending
                    || frame
                        .layers
                        .iter()
                        .any(|layer| layer.status == LayerStatus::Ready);
                if waiting {
                    empty_card(
                        translate(StrKey::RenderingPreview, locale),
                        translate(StrKey::RenderingPreviewHint, locale),
                        IconName::Effects,
                    )
                    .into_any_element()
                } else {
                    empty_card(
                        translate(StrKey::NothingAtPlayhead, locale),
                        translate(StrKey::NothingAtPlayheadHint, locale),
                        IconName::Media,
                    )
                    .into_any_element()
                }
            }
        };

        // Zoom scales the painted viewport only: percentages are relative
        // to the decoded frame's native size, `Fit` fills the stage.
        let viewport_size: Option<(f32, f32)> = match (self.zoom.factor(), &state.preview_image) {
            (Some(factor), Some(_)) => Some((canvas_w as f32 * factor, canvas_h as f32 * factor)),
            _ => None,
        };
        let mut viewport = div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden();
        viewport = match viewport_size {
            Some((width, height)) => viewport.w(px(width)).h(px(height)),
            None => viewport.w_full().h_full(),
        };
        viewport = viewport.child(media).children(text_overlays);

        let stage = div()
            .flex_none()
            .relative()
            .h(px(260.0))
            .mx_3()
            .mt_2()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .border_1()
            .border_color(colors.border)
            .bg(colors.monitor)
            .child(
                viewport.child(
                    // Stage overlay: bounds capture, gizmo handles, snapping
                    // guides, safe-area guides. Absolute inset-0 over the
                    // viewport so monitor fractions and interaction hitboxes
                    // share one coordinate space at every zoom.
                    div()
                        .absolute()
                        .inset_0()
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
                        .child(div().when(true, |this| {
                            match (selected_rect, &selected_track_clip) {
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
                                                        colors.primary,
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
                                                        colors.primary,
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
                                                        colors.primary,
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
                                                        colors.primary,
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
                                                        colors.primary,
                                                    )),
                                            ),
                                    )
                                }
                                _ => this,
                            }
                        }))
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
                        })),
                ),
            )
            .child(
                // Resolution / fps caption over the top-left of the stage.
                div()
                    .absolute()
                    .top(px(8.0))
                    .left(px(8.0))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded(radii.sm)
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.panel)
                    .text_size(px(10.0))
                    .text_color(colors.muted_foreground)
                    .child(format!(
                        "{canvas_w}x{canvas_h} · {fps_text} · {}",
                        state.settings.preview_resolution
                    )),
            )
            .when_some(decode_error, |this, message| {
                this.child(
                    div()
                        .absolute()
                        .top(px(8.0))
                        .right(px(8.0))
                        .max_w(px(260.0))
                        .px_2()
                        .py_1()
                        .rounded(radii.sm)
                        .border_1()
                        .border_color(colors.destructive)
                        .bg(colors.panel)
                        .text_size(px(10.0))
                        .text_color(colors.destructive)
                        .child(format!(
                            "{}: {message}",
                            translate(StrKey::DecodeFailed, locale)
                        )),
                )
            })
            .child(
                // Overlay controls: safe-area toggle, zoom presets,
                // fullscreen. The strip swallows mouse-down so it never
                // reaches the stage's selection/gizmo handler.
                div()
                    .absolute()
                    .bottom(px(8.0))
                    .left(px(8.0))
                    .right(px(8.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(radii.md)
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.panel)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("preview-safe-tip")
                            .tooltip(tooltip(translate(StrKey::SafeAreaGuides, locale)))
                            .child(
                                IconButton::new(
                                    "preview-safe",
                                    IconName::Grid,
                                    translate(StrKey::SafeArea, locale),
                                )
                                .active(state.settings.safe_area)
                                .on_click({
                                    let editor = editor.clone();
                                    move |_, _, cx| {
                                        editor.update(cx, |editor, cx| {
                                            editor.settings.safe_area = !editor.settings.safe_area;
                                            let on_off = if editor.settings.safe_area {
                                                StrKey::On
                                            } else {
                                                StrKey::Off
                                            };
                                            editor.status = format!(
                                                "{}: {}.",
                                                translate(StrKey::SafeAreaGuide, locale),
                                                translate(on_off, locale)
                                            );
                                            cx.notify();
                                        });
                                    }
                                }),
                            ),
                    )
                    .child(
                        Segmented::new(
                            "preview-zoom",
                            MonitorZoom::ALL.iter().map(|preset| preset.label(locale)),
                            self.zoom.index(),
                        )
                        .on_select({
                            let preview = cx.entity();
                            move |index, _, cx| {
                                preview.update(cx, |preview, cx| {
                                    preview.zoom = MonitorZoom::from_index(index);
                                    cx.notify();
                                });
                            }
                        }),
                    )
                    .on_scroll_wheel({
                        let preview = cx.entity();
                        move |event: &gpui::ScrollWheelEvent, _, cx| {
                            if !event.modifiers.control {
                                return;
                            }
                            let dy: f32 = match event.delta {
                                gpui::ScrollDelta::Pixels(p) => p.y.into(),
                                gpui::ScrollDelta::Lines(p) => p.y * 24.0,
                            };
                            if dy.abs() < 0.01 {
                                return;
                            }
                            cx.stop_propagation();
                            preview.update(cx, |preview, cx| {
                                let cur = preview.zoom.index();
                                let next = if dy < 0.0 {
                                    (cur + 1).min(MonitorZoom::ALL.len() - 1)
                                } else {
                                    cur.saturating_sub(1)
                                };
                                preview.zoom = MonitorZoom::from_index(next);
                                cx.notify();
                            });
                        }
                    })
                    .child(
                        div()
                            .id("preview-fullscreen-tip")
                            .tooltip(tooltip(translate(StrKey::ToggleFullscreen, locale)))
                            .child(
                                IconButton::new(
                                    "preview-fullscreen",
                                    IconName::Fullscreen,
                                    translate(StrKey::Fullscreen, locale),
                                )
                                .on_click(|_, window, _| window.toggle_fullscreen()),
                            ),
                    ),
            );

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
                    .child(Label::new(translate(StrKey::PreviewLabel, locale)))
                    .child(
                        Button::new(
                            "preview-scopes",
                            format!(
                                "{}: {}",
                                translate(StrKey::Scopes, locale),
                                translate(
                                    if state.settings.scopes_enabled {
                                        StrKey::On
                                    } else {
                                        StrKey::Off
                                    },
                                    locale
                                )
                            ),
                        )
                        .size(ButtonSize::Small)
                        .variant(if state.settings.scopes_enabled {
                            ButtonVariant::Default
                        } else {
                            ButtonVariant::Secondary
                        })
                        .on_click({
                            let editor = editor.clone();
                            move |_, _, cx| {
                                editor.update(cx, |editor, cx| {
                                    editor.settings.scopes_enabled =
                                        !editor.settings.scopes_enabled;
                                    let on_off = if editor.settings.scopes_enabled {
                                        StrKey::On
                                    } else {
                                        StrKey::Off
                                    };
                                    editor.status = format!(
                                        "{}: {}.",
                                        translate(StrKey::ScopesPanel, locale),
                                        translate(on_off, locale)
                                    );
                                    cx.notify();
                                });
                            }
                        }),
                    ),
            )
            .child(stage)
            .child(
                // Transport cluster: skip / step / play / step / skip / loop.
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .pt_2()
                    .child(transport_button(
                        "preview-start",
                        IconName::SkipStart,
                        format!("{} (Home)", translate(StrKey::GoToStart, locale)),
                        false,
                        editor.clone(),
                        EditorState::seek_to_start,
                    ))
                    .child(transport_button(
                        "preview-back",
                        IconName::StepBack,
                        format!("{} (←)", translate(StrKey::PreviousFrame, locale)),
                        false,
                        editor.clone(),
                        |ed| ed.step_frames(-1),
                    ))
                    .child(play_button(editor.clone(), playing, colors, locale))
                    .child(transport_button(
                        "preview-fwd",
                        IconName::StepForward,
                        format!("{} (→)", translate(StrKey::NextFrame, locale)),
                        false,
                        editor.clone(),
                        |ed| ed.step_frames(1),
                    ))
                    .child(transport_button(
                        "preview-end",
                        IconName::SkipEnd,
                        format!("{} (End)", translate(StrKey::GoToEnd, locale)),
                        false,
                        editor.clone(),
                        EditorState::seek_to_end,
                    ))
                    .child(transport_button(
                        "preview-safe-area",
                        IconName::Grid,
                        format!(
                            "{}: {}",
                            translate(StrKey::SafeArea, locale),
                            translate(
                                if state.settings.safe_area {
                                    StrKey::On
                                } else {
                                    StrKey::Off
                                },
                                locale
                            )
                        ),
                        state.settings.safe_area,
                        editor.clone(),
                        move |ed| {
                            ed.settings.safe_area = !ed.settings.safe_area;
                            let _ = ed.settings.save();
                        },
                    ))
                    .child(transport_button(
                        "preview-loop",
                        IconName::Loop,
                        format!(
                            "{}: {}",
                            translate(StrKey::Loop, locale),
                            translate(
                                if state.loop_playback {
                                    StrKey::On
                                } else {
                                    StrKey::Off
                                },
                                locale
                            )
                        ),
                        state.loop_playback,
                        editor.clone(),
                        move |ed| {
                            ed.loop_playback = !ed.loop_playback;
                            let on_off = if ed.loop_playback {
                                StrKey::On
                            } else {
                                StrKey::Off
                            };
                            ed.status = format!(
                                "{}: {}.",
                                translate(StrKey::LoopPlayback, locale),
                                translate(on_off, locale)
                            );
                        },
                    )),
            )
            .child(
                // Current / total timecode in a monospace face.
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .pt_1()
                    .font_family("Consolas")
                    .text_size(px(11.0))
                    .child(
                        div()
                            .text_color(colors.foreground)
                            .child(frame.timecode.clone()),
                    )
                    .child(div().text_color(colors.muted_foreground).child("/"))
                    .child(
                        div()
                            .text_color(colors.muted_foreground)
                            .child(total_timecode),
                    ),
            )
            .child({
                let scrub_bounds: std::rc::Rc<
                    std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>,
                > = std::rc::Rc::new(std::cell::RefCell::new(None));
                let click_bounds = scrub_bounds.clone();
                let scrub_editor = editor.clone();
                div()
                    .on_children_prepainted(move |bounds, _, _| {
                        if let Some(first) = bounds.first() {
                            *scrub_bounds.borrow_mut() = Some(first.clone());
                        }
                    })
                    .px_3()
                    .py_1()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        move |event: &gpui::MouseDownEvent, _window, cx| {
                            if duration <= 0 {
                                return;
                            }
                            let Some(bounds) = click_bounds.borrow().as_ref().cloned() else {
                                return;
                            };
                            let left: f32 = bounds.origin.x.into();
                            let width: f32 = bounds.size.width.into();
                            if width <= 1.0 {
                                return;
                            }
                            let x: f32 = event.position.x.into();
                            let frac = ((x - left) / width).clamp(0.0, 1.0) as f64;
                            let target = (frac * duration as f64).round() as i64;
                            scrub_editor.update(cx, |ed, ecx| {
                                ed.seek(target);
                                ed.request_preview_decode(ecx);
                                ed.after_playhead_move(ecx);
                                ecx.notify();
                            });
                        },
                    )
                    .child(
                        div()
                            .flex_none()
                            .h(px(4.0))
                            .rounded_full()
                            .bg(colors.muted)
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(colors.primary)
                                    .w(relative(progress as f32)),
                            ),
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
                    .p_2()
                    .id("preview-body-scroll")
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex_none()
                            .rounded(radii.md)
                            .border_1()
                            .border_color(colors.border)
                            .bg(colors.card)
                            .p_2()
                            .text_sm()
                            .child(if frame.captions.is_empty() {
                                translate(StrKey::NoCaptionsAtPlayhead, locale).to_string()
                            } else {
                                frame.captions.join("\n")
                            }),
                    )
                    .child(Label::new(format!(
                        "{} {} · {} {}",
                        frame.layers.len(),
                        translate(StrKey::Layers, locale),
                        frame.grade_count,
                        translate(StrKey::Grades, locale)
                    )))
                    .child(layers)
                    .when(!frame.missing_assets.is_empty(), |this| {
                        this.child(
                            div()
                                .text_sm()
                                .text_color(colors.destructive)
                                .child(format!(
                                    "{}: {} — {}.",
                                    translate(StrKey::MissingMedia, locale),
                                    frame.missing_assets.join(", "),
                                    translate(StrKey::ReimportToRelink, locale)
                                )),
                        )
                    }),
            )
    }
}
