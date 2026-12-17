//! Timeline toolbar and marker strip: grouped icon actions with tooltips,
//! tool segmented control, snapping toggle, zoom slider, and marker chips.

use gpui::{Context, Div, ElementId, Entity, IntoElement, div, prelude::*, px};

use crate::components::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, IconButton, IconName, Label, Segmented,
    Slider, tooltip,
};
use crate::editor::EditorState;
use crate::theme::SemanticColors;
use crate::timeline_state::{
    DEFAULT_PX_PER_SECOND, MAX_PX_PER_SECOND, MIN_PX_PER_SECOND, TimelineTool,
};
use vicut_text::{StrKey, translate};

use super::{TICKS, TimelinePanel};

/// One icon action button with a tooltip; `run` receives the editor
/// context so actions needing `cx` (playhead hooks) stay one-liners.
fn icon_action(
    id: impl Into<ElementId>,
    icon: IconName,
    label: &'static str,
    editor: Entity<EditorState>,
    run: impl Fn(&mut EditorState, &mut Context<EditorState>) + 'static,
) -> impl IntoElement {
    let id: ElementId = id.into();
    div()
        .id(id.clone())
        .flex_none()
        .tooltip(tooltip(label))
        .child(
            IconButton::new(id, icon, label)
                .size(14.0)
                .on_click(move |_, _, cx| {
                    editor.update(cx, |e, ecx| {
                        run(e, ecx);
                        ecx.notify();
                    });
                }),
        )
}

/// Hairline between toolbar action groups.
fn separator(colors: SemanticColors) -> Div {
    div()
        .flex_none()
        .w(px(1.0))
        .h(px(16.0))
        .mx(px(4.0))
        .bg(colors.border)
}

pub(crate) fn toolbar_row(
    panel: &TimelinePanel,
    state: &EditorState,
    px_per_second: f64,
    colors: SemanticColors,
) -> Div {
    let snap = state.timeline.snap;
    let locale = state.settings.locale();

    let tools_editor = panel.editor.clone();
    let tools = Segmented::new(
        "timeline-tools",
        TimelineTool::ALL.iter().map(|tool| tool.label(locale)),
        state.timeline.tool.index(),
    )
    .on_select(move |index, _, cx| {
        let Some(tool) = TimelineTool::from_index(index) else {
            return;
        };
        tools_editor.update(cx, |e, cx| {
            e.timeline.tool = tool;
            if let Some(hint) = tool.hint(locale) {
                e.status = hint.to_string();
            }
            cx.notify();
        });
    });

    let snap_editor = panel.editor.clone();
    let snap_button = div()
        .id("timeline-snap-wrap")
        .flex_none()
        .tooltip(tooltip(format!(
            "{} (N): {}",
            translate(StrKey::Snapping, locale),
            translate(if snap { StrKey::On } else { StrKey::Off }, locale)
        )))
        .child(
            IconButton::new(
                "timeline-snap",
                IconName::Snap,
                translate(StrKey::ToggleSnap, locale),
            )
            .size(14.0)
            .active(snap)
            .on_click(move |_, _, cx| {
                snap_editor.update(cx, |e, cx| {
                    e.timeline.snap = !e.timeline.snap;
                    cx.notify();
                });
            }),
        );

    let follow = state.settings.follow_playhead;
    let follow_editor = panel.editor.clone();
    let follow_button = div()
        .id("timeline-follow-wrap")
        .flex_none()
        .tooltip(tooltip(format!(
            "{}: {}",
            translate(StrKey::FollowPlayhead, locale),
            translate(if follow { StrKey::On } else { StrKey::Off }, locale)
        )))
        .child(
            IconButton::new(
                "timeline-follow",
                IconName::Play,
                translate(StrKey::FollowPlayhead, locale),
            )
            .size(14.0)
            .active(follow)
            .on_click(move |_, _, cx| {
                follow_editor.update(cx, |e, cx| {
                    e.settings.follow_playhead = !e.settings.follow_playhead;
                    let _ = e.settings.save();
                    cx.notify();
                });
            }),
        );

    let zoom_editor = panel.editor.clone();
    let zoom_slider = div().flex_none().w(px(140.0)).child(
        Slider::new("timeline-zoom")
            .min(MIN_PX_PER_SECOND)
            .max(MAX_PX_PER_SECOND)
            .value(px_per_second)
            .on_change(move |value, _, cx| {
                zoom_editor.update(cx, |e, cx| {
                    e.timeline.set_zoom(value);
                    cx.notify();
                });
            }),
    );

    let fit_editor = panel.editor.clone();
    let fit_scroll = panel.scroll_handle.clone();
    let fit_button = div()
        .id("timeline-fit-wrap")
        .flex_none()
        .tooltip(tooltip(translate(StrKey::FitTimeline, locale)))
        .child(
            IconButton::new(
                "timeline-fit",
                IconName::Fit,
                translate(StrKey::FitTimeline, locale),
            )
            .size(14.0)
            .on_click(move |_, _, cx| {
                fit_editor.update(cx, |e, cx| {
                    let seconds = (e.duration_ticks() as f64 / TICKS).max(1.0);
                    let viewport: f32 = fit_scroll.bounds().size.width.into();
                    let width = if viewport > 1.0 {
                        f64::from(viewport)
                    } else {
                        800.0
                    };
                    e.timeline.set_zoom(width / seconds);
                    cx.notify();
                });
                fit_scroll.set_offset(gpui::point(px(0.0), fit_scroll.offset().y));
            }),
        );

    let add_video_editor = panel.editor.clone();
    let add_video = Button::new(
        "timeline-add-video",
        format!("+ {}", translate(StrKey::VideoTab, locale)),
    )
    .size(ButtonSize::XSmall)
    .variant(ButtonVariant::Secondary)
    .on_click(move |_, _, cx| {
        add_video_editor.update(cx, |e, cx| {
            if let Err(message) = e.add_overlay_track() {
                e.status = message;
            }
            cx.notify();
        });
    });
    let add_audio_editor = panel.editor.clone();
    let add_audio = Button::new(
        "timeline-add-audio",
        format!("+ {}", translate(StrKey::AudioTab, locale)),
    )
    .size(ButtonSize::XSmall)
    .variant(ButtonVariant::Secondary)
    .on_click(move |_, _, cx| {
        add_audio_editor.update(cx, |e, cx| {
            if let Err(message) = e.add_audio_track() {
                e.status = message;
            }
            cx.notify();
        });
    });

    let ripple_delete_editor = panel.editor.clone();
    let ripple_delete = Button::new(
        "timeline-ripple-delete",
        translate(StrKey::RippleDelete, locale),
    )
    .size(ButtonSize::XSmall)
    .variant(ButtonVariant::Secondary)
    .on_click(move |_, _, cx| {
        ripple_delete_editor.update(cx, |e, cx| {
            if let Err(message) = e.remove_selected_ripple() {
                e.status = message;
            }
            cx.notify();
        });
    });

    let drag_delta = match &panel.drag {
        Some(drag) if drag.moved() => {
            let delta_s = (drag.preview_start - drag.orig_start + drag.preview_end - drag.orig_end)
                as f64
                / TICKS;
            Some(format!("Δ {delta_s:+.2}s"))
        }
        _ => None,
    };

    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .px_3()
        .py_2()
        .child(tools)
        .child(separator(colors))
        .child(icon_action(
            "timeline-split",
            IconName::Split,
            translate(StrKey::SplitAtPlayhead, locale),
            panel.editor.clone(),
            |e, _| {
                if let Err(message) = e.split_at_playhead() {
                    e.status = message;
                }
            },
        ))
        .child(icon_action(
            "timeline-delete",
            IconName::Delete,
            translate(StrKey::DeleteSelected, locale),
            panel.editor.clone(),
            |e, _| {
                if let Err(message) = e.remove_selected() {
                    e.status = message;
                }
            },
        ))
        .child(ripple_delete)
        .child(icon_action(
            "timeline-duplicate",
            IconName::Duplicate,
            translate(StrKey::Duplicate, locale),
            panel.editor.clone(),
            |e, _| {
                if let Err(message) = e.duplicate_selected() {
                    e.status = message;
                }
            },
        ))
        .child(separator(colors))
        .child(snap_button)
        .child(follow_button)
        .child(separator(colors))
        .child(icon_action(
            "timeline-zoom-out",
            IconName::ZoomOut,
            translate(StrKey::ZoomOut, locale),
            panel.editor.clone(),
            |e, _| e.timeline.set_zoom(e.timeline.px_per_second / 1.25),
        ))
        .child(zoom_slider)
        .child(icon_action(
            "timeline-zoom-in",
            IconName::ZoomIn,
            translate(StrKey::ZoomIn, locale),
            panel.editor.clone(),
            |e, _| e.timeline.set_zoom(e.timeline.px_per_second * 1.25),
        ))
        .child(fit_button)
        .child({
            let reset_zoom_editor = panel.editor.clone();
            div()
                .id("timeline-zoom-reset")
                .cursor_pointer()
                .tooltip(tooltip("100%"))
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                    reset_zoom_editor.update(cx, |e, cx| {
                        e.timeline.set_zoom(DEFAULT_PX_PER_SECOND);
                        cx.notify();
                    });
                })
                .child(
                    Badge::new(format!(
                        "{:.0}%",
                        px_per_second / DEFAULT_PX_PER_SECOND * 100.0
                    ))
                    .variant(BadgeVariant::Secondary),
                )
        })
        .child(separator(colors))
        .child(add_video)
        .child(add_audio)
        .when_some(drag_delta, |this, delta| {
            this.child(Badge::new(delta).variant(BadgeVariant::Secondary))
        })
}

pub(crate) fn markers_row(panel: &TimelinePanel, state: &EditorState) -> Div {
    let locale = state.settings.locale();
    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(4.0))
        .px_3()
        .pb_2()
        .child(Label::new(translate(StrKey::Markers, locale)).muted())
        .child(icon_action(
            "timeline-prev-marker",
            IconName::StepBack,
            translate(StrKey::PrevMarker, locale),
            panel.editor.clone(),
            |e, cx| {
                e.go_to_prev_marker();
                e.after_playhead_move(cx);
            },
        ))
        .child(icon_action(
            "timeline-next-marker",
            IconName::StepForward,
            translate(StrKey::NextMarker, locale),
            panel.editor.clone(),
            |e, cx| {
                e.go_to_next_marker();
                e.after_playhead_move(cx);
            },
        ))
        .child(icon_action(
            "timeline-add-marker",
            IconName::Plus,
            translate(StrKey::AddMarkerAtPlayhead, locale),
            panel.editor.clone(),
            |e, _| e.add_marker_at_playhead(None),
        ))
        .children(
            state
                .project
                .markers
                .iter()
                .enumerate()
                .map(|(index, marker)| {
                    let seek_editor = panel.editor.clone();
                    let rename_editor = panel.editor.clone();
                    let marker_id = marker.id.clone();
                    let ticks = marker.time.as_ticks();
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(2.0))
                        .child(
                            Button::new(("timeline-marker", index), marker.name.clone())
                                .size(ButtonSize::XSmall)
                                .variant(ButtonVariant::Secondary)
                                .on_click(move |_, _, cx| {
                                    seek_editor.update(cx, |e, cx| {
                                        e.seek(ticks);
                                        e.after_playhead_move(cx);
                                        cx.notify();
                                    });
                                }),
                        )
                        .child(
                            Button::new(
                                ("timeline-marker-rename", index),
                                translate(StrKey::Rename, locale),
                            )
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
            let focus_editor = panel.editor.clone();
            this.child(
                div()
                    .w(px(180.0))
                    .on_mouse_down(gpui::MouseButton::Left, move |_event, window, cx| {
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
        })
}
