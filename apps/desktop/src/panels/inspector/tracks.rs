//! Track lanes, document markers, and project tab content.

use gpui::{Div, Entity, SharedString, div, prelude::*};

use crate::components::{Badge, Button, ButtonSize, ButtonVariant, Label};
use crate::editor::EditorState;
use vicut_core::Project;

pub(crate) fn lane_rows(editor: Entity<EditorState>, project: &Project) -> Div {
    let mut lanes = div().flex().flex_col().gap_1();
    for track in [&project.tracks.main]
        .into_iter()
        .chain(project.tracks.overlay.iter())
        .chain(project.tracks.audio.iter())
    {
        let track_id = track.id.clone();
        let editor = editor.clone();
        let muted = track.muted;
        let locked = track.locked;
        let visible = track.visible;
        lanes = lanes.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .child(Label::new(format!("{} ({:?})", track.name, track.kind)))
                .child(
                    Button::new(
                        SharedString::from(format!("track-mute-{}", track_id)),
                        if muted { "Unmute" } else { "Mute" },
                    )
                    .size(ButtonSize::XSmall)
                    .on_click({
                        let editor = editor.clone();
                        let track_id = track_id.clone();
                        move |_, _, cx| {
                            editor.update(cx, |editor, cx| {
                                if let Err(message) = editor.set_track_flags(
                                    &track_id,
                                    Some(!muted),
                                    None,
                                    None,
                                    None,
                                ) {
                                    editor.status = message;
                                }
                                cx.notify();
                            });
                        }
                    }),
                )
                .child(
                    Button::new(
                        SharedString::from(format!("track-lock-{}", track_id)),
                        if locked { "Unlock" } else { "Lock" },
                    )
                    .size(ButtonSize::XSmall)
                    .on_click({
                        let editor = editor.clone();
                        let track_id = track_id.clone();
                        move |_, _, cx| {
                            editor.update(cx, |editor, cx| {
                                if let Err(message) = editor.set_track_flags(
                                    &track_id,
                                    None,
                                    Some(!locked),
                                    None,
                                    None,
                                ) {
                                    editor.status = message;
                                }
                                cx.notify();
                            });
                        }
                    }),
                )
                .when(track.kind != vicut_core::TrackKind::Audio, |this| {
                    this.child(
                        Button::new(
                            SharedString::from(format!("track-vis-{}", track_id)),
                            if visible { "Hide" } else { "Show" },
                        )
                        .size(ButtonSize::XSmall)
                        .on_click({
                            let editor = editor.clone();
                            let track_id = track_id.clone();
                            move |_, _, cx| {
                                editor.update(cx, |editor, cx| {
                                    if let Err(message) = editor.set_track_flags(
                                        &track_id,
                                        None,
                                        None,
                                        Some(!visible),
                                        None,
                                    ) {
                                        editor.status = message;
                                    }
                                    cx.notify();
                                });
                            }
                        }),
                    )
                }),
        );
    }
    lanes
}

pub(crate) fn project_tab(this: Div, project: &Project, editor: Entity<EditorState>) -> Div {
    let markers: Vec<String> = project
        .markers
        .iter()
        .map(|m| format!("{} @ {:.3}s", m.name, m.time.as_ticks() as f64 / 120_000.0))
        .collect();
    this.child(
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(Label::new("Canvas").muted())
            .children(vicut_core::AspectPreset::all().into_iter().map(|preset| {
                let editor = editor.clone();
                let active =
                    vicut_core::AspectPreset::detect(project.width, project.height) == Some(preset);
                Button::new(
                    SharedString::from(format!("aspect-{}", preset.label())),
                    preset.label(),
                )
                .size(ButtonSize::XSmall)
                .variant(if active {
                    ButtonVariant::Default
                } else {
                    ButtonVariant::Secondary
                })
                .on_click(move |_, _, cx| {
                    editor.update(cx, |e, cx| {
                        if let Err(message) = e.set_aspect_preset(preset) {
                            e.status = message;
                        }
                        cx.notify();
                    });
                })
                .into_any_element()
            })),
    )
    .child(Label::new(format!(
        "{} — {}x{} @ {}/{}",
        project.name, project.width, project.height, project.fps.numerator, project.fps.denominator
    )))
    .child(Badge::new(format!("{} marker(s)", project.markers.len())))
    .when(!markers.is_empty(), |this| {
        this.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .children(markers.into_iter().map(Label::new)),
        )
    })
    .child(
        Label::new(format!(
            "{} caption(s) · {} transition(s)",
            project.captions.len(),
            project.transitions.len()
        ))
        .muted(),
    )
}
