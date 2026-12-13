//! Timeline toolbar and marker strip.

use gpui::{Div, MouseButton, div, prelude::*, px};

use crate::components::{Badge, Button, ButtonSize, ButtonVariant, Label};
use crate::editor::EditorState;
use crate::timeline_state::TimelineTool;

use super::TimelinePanel;

pub(crate) fn toolbar_row(panel: &TimelinePanel, state: &EditorState, px_per_second: f64) -> Div {
    let snap = state.timeline.snap;
    let tool = state.timeline.tool;
    let snap_editor = panel.editor.clone();
    let select_tool_editor = panel.editor.clone();
    let razor_tool_editor = panel.editor.clone();
    let ripple_tool_editor = panel.editor.clone();
    let roll_tool_editor = panel.editor.clone();
    let slip_tool_editor = panel.editor.clone();
    let slide_tool_editor = panel.editor.clone();
    let zoom_in_editor = panel.editor.clone();
    let zoom_out_editor = panel.editor.clone();
    let split_editor = panel.editor.clone();
    let delete_editor = panel.editor.clone();
    let ripple_delete_editor = panel.editor.clone();
    let duplicate_editor = panel.editor.clone();
    let add_video_editor = panel.editor.clone();
    let add_audio_editor = panel.editor.clone();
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
                                "Ripple: drag an edge to trim and shift downstream.".to_string();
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
                            e.status = "Roll: drag a shared edge to move the boundary.".to_string();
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
                                "Slip: drag a clip body to shift its source window.".to_string();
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
                                "Slide: drag a clip body; neighbours absorb the gap.".to_string();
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
        .child(div().when(true, |this| match &panel.drag {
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
        }))
}

pub(crate) fn markers_row(panel: &TimelinePanel, state: &EditorState) -> Div {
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
                    let editor = panel.editor.clone();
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
                    let editor = panel.editor.clone();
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
                    let editor = panel.editor.clone();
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
                    let seek_editor = panel.editor.clone();
                    let rename_editor = panel.editor.clone();
                    let marker_id = marker.id.clone();
                    let ticks = marker.time.as_ticks();
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .child(
                            Button::new(("timeline-marker", index), marker.name.clone())
                                .size(ButtonSize::XSmall)
                                .variant(ButtonVariant::Secondary)
                                .on_click(move |_, _, cx| {
                                    seek_editor.update(cx, |e, cx| {
                                        e.seek(ticks);
                                        e.after_playhead_move(cx);
                                        cx.notify();
                                    })
                                }),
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
            let focus_editor = panel.editor.clone();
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
        })
}
