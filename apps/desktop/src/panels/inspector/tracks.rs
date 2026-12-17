//! Track lanes and the project tab.

use gpui::{AnyElement, Div, SharedString, div, prelude::*, px};
use vicut_text::{StrKey, translate};

use crate::components::{Badge, BadgeVariant, Icon, IconName, Label, Segmented};

use super::helpers::{SectionHost, field_label, insp_icon, insp_row, kind_icon};

pub(crate) fn lane_rows(host: &SectionHost, project: &vicut_core::Project) -> Div {
    let theme = host.theme;
    let locale = host.locale;
    let colors = theme.colors;
    let mut lanes = div().flex().flex_col().gap_1();

    for track in [&project.tracks.main]
        .into_iter()
        .chain(project.tracks.overlay.iter())
        .chain(project.tracks.audio.iter())
    {
        let track_id = track.id.clone();
        let kind = track.kind;
        let name = track.name.clone();
        let muted = track.muted;
        let locked = track.locked;
        let visible = track.visible;
        let editor = host.editor.clone();

        let mut row = insp_row(&theme)
            .child(
                Icon::new(kind_icon(kind))
                    .size(14.0)
                    .color(colors.muted_foreground),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.0))
                    .child(name),
            )
            .child(insp_icon(
                format!("track-mute-{track_id}"),
                IconName::Volume,
                translate(StrKey::Mute, locale),
                muted,
                editor.clone(),
                {
                    let track_id = track_id.clone();
                    move |e| e.set_track_flags(&track_id, Some(!muted), None, None, None)
                },
            ))
            .child(insp_icon(
                format!("track-lock-{track_id}"),
                IconName::Lock,
                translate(StrKey::Lock, locale),
                locked,
                editor.clone(),
                {
                    let track_id = track_id.clone();
                    move |e| e.set_track_flags(&track_id, None, Some(!locked), None, None)
                },
            ));

        if kind != vicut_core::TrackKind::Audio {
            row = row.child(insp_icon(
                format!("track-vis-{track_id}"),
                if visible {
                    IconName::Eye
                } else {
                    IconName::EyeOff
                },
                translate(StrKey::ToggleTrackVisibility, locale),
                !visible,
                editor,
                move |e| e.set_track_flags(&track_id, None, None, Some(!visible), None),
            ));
        }

        lanes = lanes.child(row);
    }

    lanes
}

fn info_row(
    theme: &crate::theme::Theme,
    label: &'static str,
    value: impl Into<SharedString>,
) -> Div {
    insp_row(theme)
        .child(div().flex_1().min_w_0().child(Label::new(label).muted()))
        .child(Badge::new(value).variant(BadgeVariant::Secondary))
}

fn fmt_seconds(ticks: i64) -> String {
    format!("{:.2}s", ticks as f64 / 120_000.0)
}

pub(crate) fn project_tab(project: &vicut_core::Project, host: &SectionHost) -> AnyElement {
    let theme = host.theme;
    let locale = host.locale;
    let editor = host.editor.clone();

    // Segmented canvas presets: the active index is the detected preset,
    // or none (usize::MAX) for a custom canvas.
    let active = vicut_core::AspectPreset::detect(project.width, project.height)
        .and_then(|preset| {
            vicut_core::AspectPreset::all()
                .iter()
                .position(|candidate| *candidate == preset)
        })
        .unwrap_or(usize::MAX);
    let canvas = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            Segmented::new("inspector-aspect", ["16:9", "9:16", "1:1"], active).on_select({
                let editor = editor.clone();
                move |index: usize, _: &mut gpui::Window, cx: &mut gpui::App| {
                    let Some(preset) = vicut_core::AspectPreset::all().get(index).copied() else {
                        return;
                    };
                    editor.update(cx, |editor, cx| {
                        if let Err(message) = editor.set_aspect_preset(preset) {
                            editor.status = message;
                        }
                        cx.notify();
                    });
                }
            }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(Label::new(format!("{} × {}", project.width, project.height)).muted())
                .child(
                    Badge::new(format!(
                        "{}/{} fps",
                        project.fps.numerator, project.fps.denominator
                    ))
                    .variant(BadgeVariant::Secondary),
                ),
        )
        .child(
            Label::new(match &project.background {
                Some(vicut_core::Background::Color(color)) => {
                    format!("{}: {color}", translate(StrKey::Background, locale))
                }
                Some(vicut_core::Background::Gradient { from, to, angle }) => {
                    format!(
                        "{} {from} → {to} ({angle:.0}°)",
                        translate(StrKey::Gradient, locale)
                    )
                }
                None => format!(
                    "{}: {}",
                    translate(StrKey::Background, locale),
                    translate(StrKey::DefaultValue, locale)
                ),
            })
            .muted(),
        );

    let info = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(info_row(
            &theme,
            translate(StrKey::Name, locale),
            project.name.clone(),
        ))
        .child(info_row(
            &theme,
            translate(StrKey::Tracks, locale),
            format!(
                "{} {} · {} {} · {} {}",
                project.tracks.main.clips.len(),
                translate(StrKey::VideoTab, locale),
                project.tracks.overlay.len(),
                translate(StrKey::Overlay, locale),
                project.tracks.audio.len(),
                translate(StrKey::AudioTab, locale)
            ),
        ))
        .child(info_row(
            &theme,
            translate(StrKey::Captions, locale),
            project.captions.len().to_string(),
        ))
        .child(info_row(
            &theme,
            translate(StrKey::Transitions, locale),
            project.transitions.len().to_string(),
        ));

    let mut markers = div().flex().flex_col().gap_1();
    markers = markers.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                Label::new(format!(
                    "{}: {}",
                    translate(StrKey::Markers, locale),
                    project.markers.len()
                ))
                .muted(),
            )
            .child(insp_icon(
                "inspector-marker-add".to_string(),
                IconName::Plus,
                translate(StrKey::AddMarkerAtPlayhead, locale),
                false,
                editor,
                |e| {
                    e.add_marker_at_playhead(None);
                    Ok(())
                },
            )),
    );
    for marker in &project.markers {
        markers = markers.child(
            insp_row(&theme)
                .child(
                    Badge::new(fmt_seconds(marker.time.as_ticks()))
                        .variant(BadgeVariant::Secondary),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.0))
                        .child(marker.name.clone()),
                ),
        );
    }
    if project.markers.is_empty() {
        markers = markers.child(Label::new(translate(StrKey::NoMarkersYet, locale)).muted());
    }

    let diag_encoders = {
        static ENCODERS: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        ENCODERS
            .get_or_init(|| match vicut_export::probe_h264_encoders() {
                Ok(list) if !list.is_empty() => {
                    let hw_count = list.iter().filter(|e| e.hardware).count();
                    format!("{} ({} HW)", list[0].name, hw_count)
                }
                Ok(_) => "None".to_string(),
                Err(e) => format!("Err: {e}"),
            })
            .clone()
    };
    let ed_fcpxml = host.editor.clone();
    let ed_otio = host.editor.clone();
    let ed_pack = host.editor.clone();
    let diagnostics = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            insp_row(&theme)
                .child(field_label("H.264 MFT"))
                .child(Label::new(diag_encoders).muted()),
        )
        .child(
            insp_row(&theme)
                .child(field_label("Engine"))
                .child(Label::new("MF + Symphonia + wgpu").muted()),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .pt_1()
                .child(
                    crate::components::Button::new("export-fcpxml-btn", "FCPXML")
                        .size(crate::components::ButtonSize::XSmall)
                        .variant(crate::components::ButtonVariant::Secondary)
                        .on_click(move |_, _, cx| {
                            crate::dialogs::export_dialog(ed_fcpxml.clone(), "fcpxml", cx);
                        }),
                )
                .child(
                    crate::components::Button::new("export-otio-btn", "OTIO")
                        .size(crate::components::ButtonSize::XSmall)
                        .variant(crate::components::ButtonVariant::Secondary)
                        .on_click(move |_, _, cx| {
                            crate::dialogs::export_dialog(ed_otio.clone(), "otio", cx);
                        }),
                )
                .child(
                    crate::components::Button::new("export-pack-btn", ".vicutpack")
                        .size(crate::components::ButtonSize::XSmall)
                        .variant(crate::components::ButtonVariant::Secondary)
                        .on_click(move |_, _, cx| {
                            crate::dialogs::bundle_vicutpack_dialog(ed_pack.clone(), cx);
                        }),
                ),
        );

    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(host.section("project-canvas", translate(StrKey::Canvas, locale), canvas))
        .child(host.section("project-info", translate(StrKey::ProjectTab, locale), info))
        .child(host.section(
            "project-markers",
            translate(StrKey::Markers, locale),
            markers,
        ))
        .child(host.section("project-diagnostics", "Diagnostics", diagnostics))
        .into_any_element()
}
