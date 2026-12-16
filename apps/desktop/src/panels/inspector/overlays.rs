//! Mask, chroma-key, and 3D LUT sections for the effects tab.

use gpui::{Div, SharedString, div, prelude::*};
use vicut_text::{StrKey, translate};

use crate::components::{Badge, BadgeVariant, Button, ButtonSize, IconName, Label};

use super::helpers::{SectionHost, SelectedClip, field_label, insp_button, insp_icon, insp_row};

pub(crate) fn rows(column: Div, host: &SectionHost, sel: &SelectedClip) -> Div {
    let theme = host.theme;
    let locale = host.locale;
    let editor = host.editor.clone();
    let track_id = sel.track_id.clone();
    let clip_id = sel.clip_id.clone();
    let mut column = column;

    // Mask.
    let mut mask_body = div().flex().flex_col().gap_1();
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
            mask_body = mask_body.child(
                insp_row(&theme)
                    .child(field_label(translate(StrKey::Feather, locale)))
                    .child(Label::new(format!("{:.2}", mask.feather)).muted())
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
            mask_body = mask_body.child(
                insp_row(&theme)
                    .child(field_label(translate(StrKey::Rotation, locale)))
                    .child(Label::new(format!("{:.0}°", mask.rotation)).muted())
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
            mask_body = mask_body.child(
                insp_row(&theme)
                    .child(
                        Label::new(if mask.invert {
                            translate(StrKey::InvertMask, locale)
                        } else {
                            translate(StrKey::NormalMask, locale)
                        })
                        .muted(),
                    )
                    .child(insp_icon(
                        format!("insp-mask-invert-{clip_id}"),
                        if mask.invert {
                            IconName::EyeOff
                        } else {
                            IconName::Eye
                        },
                        translate(StrKey::InvertMaskToggle, locale),
                        mask.invert,
                        editor.clone(),
                        {
                            let track_id = track_id.clone();
                            let clip_id = clip_id.clone();
                            let mask = mask.clone();
                            move |e| {
                                let mut m = mask.clone();
                                m.invert = !m.invert;
                                e.set_clip_mask(&track_id, &clip_id, Some(m))
                            }
                        },
                    ))
                    .child(insp_icon(
                        format!("insp-mask-remove-{clip_id}"),
                        IconName::Close,
                        translate(StrKey::RemoveMask, locale),
                        false,
                        editor.clone(),
                        {
                            let track_id = track_id.clone();
                            let clip_id = clip_id.clone();
                            move |e| e.set_clip_mask(&track_id, &clip_id, None)
                        },
                    )),
            );
        }
        None => {
            mask_body = mask_body.child(insp_icon(
                format!("insp-mask-add-{clip_id}"),
                IconName::Plus,
                translate(StrKey::AddMask, locale),
                false,
                editor.clone(),
                {
                    let track_id = track_id.clone();
                    let clip_id = clip_id.clone();
                    move |e| {
                        e.set_clip_mask(
                            &track_id,
                            &clip_id,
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
                    }
                },
            ));
        }
    }
    column = column.child(host.section("effects-mask", translate(StrKey::Mask, locale), mask_body));

    // Chroma key.
    let mut chroma_body = div().flex().flex_col().gap_1();
    if sel.has_chroma {
        let key_hex = sel.chroma_key.clone();
        let similarity = sel.chroma_similarity;
        let smoothness = sel.chroma_smoothness;
        let sim_down = (similarity - 0.05).clamp(0.0, 1.0);
        let sim_up = (similarity + 0.05).clamp(0.0, 1.0);
        let smooth_down = (smoothness - 0.05).clamp(0.0, 1.0);
        let smooth_up = (smoothness + 0.05).clamp(0.0, 1.0);
        chroma_body = chroma_body.child(
            insp_row(&theme)
                .child(field_label(translate(StrKey::Similarity, locale)))
                .child(Label::new(format!("{similarity:.2}")).muted())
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
        chroma_body = chroma_body.child(
            insp_row(&theme)
                .child(field_label(translate(StrKey::Smoothness, locale)))
                .child(Label::new(format!("{smoothness:.2}")).muted())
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
        chroma_body = chroma_body.child(
            insp_row(&theme)
                .child(field_label(translate(StrKey::KeyColor, locale)))
                .child(
                    Badge::new(
                        key_hex
                            .clone()
                            .unwrap_or_else(|| translate(StrKey::None, locale).to_string()),
                    )
                    .variant(BadgeVariant::Secondary),
                )
                .child(insp_icon(
                    format!("insp-chroma-remove-{clip_id}"),
                    IconName::Close,
                    translate(StrKey::RemoveChroma, locale),
                    false,
                    editor.clone(),
                    {
                        let track_id = track_id.clone();
                        let clip_id = clip_id.clone();
                        move |e| e.set_clip_chroma(&track_id, &clip_id, None)
                    },
                )),
        );
    } else {
        chroma_body = chroma_body.child(insp_icon(
            format!("insp-chroma-add-{clip_id}"),
            IconName::Plus,
            translate(StrKey::AddChroma, locale),
            false,
            editor.clone(),
            {
                let track_id = track_id.clone();
                let clip_id = clip_id.clone();
                move |e| e.set_clip_chroma(&track_id, &clip_id, Some((0.35, 0.15, None)))
            },
        ));
    }
    column = column.child(host.section(
        "effects-chroma",
        translate(StrKey::ChromaKey, locale),
        chroma_body,
    ));

    // 3D LUT.
    let mut lut_body = div().flex().flex_col().gap_1();
    lut_body = lut_body.child(
        insp_row(&theme).child(
            Badge::new(match &sel.lut {
                Some(data) => format!("{}³ {}", data.size, translate(StrKey::Loaded, locale)),
                None => translate(StrKey::None, locale).to_string(),
            })
            .variant(BadgeVariant::Secondary),
        ),
    );
    lut_body = lut_body.child(
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                Button::new(
                    SharedString::from(format!("insp-lut-load-{clip_id}")),
                    translate(StrKey::LutLoad, locale),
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
            .child(insp_icon(
                format!("insp-lut-clear-{clip_id}"),
                IconName::Close,
                translate(StrKey::LutClear, locale),
                false,
                editor.clone(),
                {
                    let track_id = track_id.clone();
                    let clip_id = clip_id.clone();
                    move |e| e.set_clip_lut(&track_id, &clip_id, None)
                },
            )),
    );
    column.child(host.section(
        "effects-lut",
        translate(StrKey::ThreeDLut, locale),
        lut_body,
    ))
}
