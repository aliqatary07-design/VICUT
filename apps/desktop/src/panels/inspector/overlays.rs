//! Mask, chroma-key, and 3D LUT rows for the effects tab.

use gpui::{Div, Entity, SharedString, div, prelude::*};

use crate::components::{Button, ButtonSize, Label};
use crate::editor::EditorState;

use super::helpers::{SelectedClip, insp_button};

pub(crate) fn rows(
    rows: Div,
    sel: &SelectedClip,
    editor: Entity<EditorState>,
    track_id: String,
    clip_id: String,
) -> Div {
    let mut rows = rows;
    // Mask + chroma key + 3D LUT (Phase 2 GPU
    // preview path; export graph lands Phase 6).
    match &sel.mask {
        Some(mask) => {
            let feather_down = {
                let mut m = mask.clone();
                m.feather = (m.feather - 0.05).clamp(0.0, 1.0);
                m
            };
            let feather_up = {
                let mut m = mask.clone();
                m.feather = (m.feather + 0.05).clamp(0.0, 1.0);
                m
            };
            let rotation_down = {
                let mut m = mask.clone();
                m.rotation = (m.rotation - 15.0).clamp(-1080.0, 1080.0);
                m
            };
            let rotation_up = {
                let mut m = mask.clone();
                m.rotation = (m.rotation + 15.0).clamp(-1080.0, 1080.0);
                m
            };
            let inverted = mask.clone();
            rows = rows.child(Label::new("Mask").muted());
            rows = rows.child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(Label::new(format!("Feather {:.2}", mask.feather)).muted())
                    .child(insp_button(
                        format!("insp-mask-feather-m-{clip_id}"),
                        "-",
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, t, c| e.set_clip_mask(t, c, Some(feather_down.clone())),
                    ))
                    .child(insp_button(
                        format!("insp-mask-feather-p-{clip_id}"),
                        "+",
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, t, c| e.set_clip_mask(t, c, Some(feather_up.clone())),
                    )),
            );
            rows = rows.child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(Label::new(format!("Rotation {:.0}°", mask.rotation)).muted())
                    .child(insp_button(
                        format!("insp-mask-rotation-m-{clip_id}"),
                        "-",
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, t, c| e.set_clip_mask(t, c, Some(rotation_down.clone())),
                    ))
                    .child(insp_button(
                        format!("insp-mask-rotation-p-{clip_id}"),
                        "+",
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, t, c| e.set_clip_mask(t, c, Some(rotation_up.clone())),
                    )),
            );
            rows = rows.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(insp_button(
                        format!("insp-mask-invert-{clip_id}"),
                        if mask.invert {
                            "Mask: inverted"
                        } else {
                            "Mask: normal"
                        },
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, t, c| {
                            let mut m = inverted.clone();
                            m.invert = !m.invert;
                            e.set_clip_mask(t, c, Some(m))
                        },
                    ))
                    .child(insp_button(
                        format!("insp-mask-remove-{clip_id}"),
                        "Remove mask",
                        editor.clone(),
                        track_id.clone(),
                        clip_id.clone(),
                        move |e, t, c| e.set_clip_mask(t, c, None),
                    )),
            );
        }
        None => {
            rows = rows.child(insp_button(
                format!("insp-mask-add-{clip_id}"),
                "Add mask",
                editor.clone(),
                track_id.clone(),
                clip_id.clone(),
                move |e, t, c| {
                    e.set_clip_mask(
                        t,
                        c,
                        Some(vicut_core::EffectMask {
                            kind: vicut_core::MaskKind::Ellipse,
                            x: 0.25,
                            y: 0.25,
                            w: 0.5,
                            h: 0.5,
                            feather: 0.1,
                            invert: false,
                            rotation: 0.0,
                        }),
                    )
                },
            ));
        }
    }
    if sel.has_chroma {
        let key_hex = sel.chroma_key.clone();
        let similarity = sel.chroma_similarity;
        let smoothness = sel.chroma_smoothness;
        let sim_down = (similarity - 0.05).clamp(0.0, 1.0);
        let sim_up = (similarity + 0.05).clamp(0.0, 1.0);
        let smooth_down = (smoothness - 0.05).clamp(0.0, 1.0);
        let smooth_up = (smoothness + 0.05).clamp(0.0, 1.0);
        rows = rows.child(Label::new("Chroma key").muted());
        rows = rows.child(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(Label::new(format!("Similarity {:.2}", similarity)).muted())
                .child(insp_button(
                    format!("insp-chroma-sim-m-{clip_id}"),
                    "-",
                    editor.clone(),
                    track_id.clone(),
                    clip_id.clone(),
                    {
                        let key_hex = key_hex.clone();
                        move |e, t, c| {
                            e.set_clip_chroma(t, c, Some((sim_down, smoothness, key_hex.clone())))
                        }
                    },
                ))
                .child(insp_button(
                    format!("insp-chroma-sim-p-{clip_id}"),
                    "+",
                    editor.clone(),
                    track_id.clone(),
                    clip_id.clone(),
                    {
                        let key_hex = key_hex.clone();
                        move |e, t, c| {
                            e.set_clip_chroma(t, c, Some((sim_up, smoothness, key_hex.clone())))
                        }
                    },
                )),
        );
        rows = rows.child(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(Label::new(format!("Smoothness {:.2}", smoothness)).muted())
                .child(insp_button(
                    format!("insp-chroma-smooth-m-{clip_id}"),
                    "-",
                    editor.clone(),
                    track_id.clone(),
                    clip_id.clone(),
                    {
                        let key_hex = key_hex.clone();
                        move |e, t, c| {
                            e.set_clip_chroma(
                                t,
                                c,
                                Some((similarity, smooth_down, key_hex.clone())),
                            )
                        }
                    },
                ))
                .child(insp_button(
                    format!("insp-chroma-smooth-p-{clip_id}"),
                    "+",
                    editor.clone(),
                    track_id.clone(),
                    clip_id.clone(),
                    {
                        let key_hex = key_hex.clone();
                        move |e, t, c| {
                            e.set_clip_chroma(t, c, Some((similarity, smooth_up, key_hex.clone())))
                        }
                    },
                )),
        );
        rows = rows.child(insp_button(
            format!("insp-chroma-remove-{clip_id}"),
            "Remove chroma key",
            editor.clone(),
            track_id.clone(),
            clip_id.clone(),
            move |e, t, c| e.set_clip_chroma(t, c, None),
        ));
    } else {
        rows = rows.child(insp_button(
            format!("insp-chroma-add-{clip_id}"),
            "Add chroma key",
            editor.clone(),
            track_id.clone(),
            clip_id.clone(),
            move |e, t, c| e.set_clip_chroma(t, c, Some((0.35, 0.15, None))),
        ));
    }
    rows = rows.child(
        Label::new(match &sel.lut {
            Some(data) => {
                format!("3D LUT (.cube): {}³ loaded", data.size)
            }
            None => "3D LUT (.cube): none".to_string(),
        })
        .muted(),
    );
    rows = rows.child(
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .child(
                Button::new(
                    SharedString::from(format!("insp-lut-load-{clip_id}")),
                    "Load .cube…",
                )
                .size(ButtonSize::XSmall)
                .on_click({
                    let editor = editor.clone();
                    let track_id = track_id.clone();
                    let clip_id = clip_id.clone();
                    move |_, _, cx| {
                        crate::dialogs::pick_lut_file(
                            editor.clone(),
                            track_id.clone(),
                            clip_id.clone(),
                            cx,
                        )
                    }
                }),
            )
            .child(insp_button(
                format!("insp-lut-clear-{clip_id}"),
                "Clear LUT",
                editor.clone(),
                track_id.clone(),
                clip_id.clone(),
                move |e, t, c| e.set_clip_lut(t, c, None),
            )),
    );
    rows
}
