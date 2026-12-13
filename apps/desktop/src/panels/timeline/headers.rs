//! Track header buttons and their lock/mute/solo/visibility/move actions,
//! plus semantic clip colors.

use gpui::{Entity, SharedString};

use crate::components::{Button, ButtonSize, ButtonVariant};
use crate::editor::EditorState;

/// One small track-header toggle button (lock/mute/solo/eye/move);
/// `apply` errors surface in the status line like other panel edits.
pub(crate) fn track_head_button(
    id: String,
    label: &'static str,
    active: bool,
    editor: Entity<EditorState>,
    track_id: String,
    apply: fn(&mut EditorState, &str) -> Result<(), String>,
) -> Button {
    Button::new(SharedString::from(id), label)
        .size(ButtonSize::XSmall)
        .variant(if active {
            ButtonVariant::Default
        } else {
            ButtonVariant::Ghost
        })
        .on_click(move |_, _, cx| {
            editor.update(cx, |e, cx| {
                if let Err(message) = apply(e, &track_id) {
                    e.status = message;
                }
                cx.notify();
            });
        })
}

pub(crate) fn toggle_track_lock(e: &mut EditorState, track_id: &str) -> Result<(), String> {
    let locked = e
        .project
        .tracks
        .find_track(track_id)
        .is_some_and(|t| t.locked);
    e.set_track_flags(track_id, None, Some(!locked), None, None)
}

pub(crate) fn toggle_track_mute(e: &mut EditorState, track_id: &str) -> Result<(), String> {
    let muted = e
        .project
        .tracks
        .find_track(track_id)
        .is_some_and(|t| t.muted);
    e.set_track_flags(track_id, Some(!muted), None, None, None)
}

pub(crate) fn toggle_track_solo(e: &mut EditorState, track_id: &str) -> Result<(), String> {
    let solo = e
        .project
        .tracks
        .find_track(track_id)
        .is_some_and(|t| t.solo);
    e.set_track_flags(track_id, None, None, None, Some(!solo))
}

pub(crate) fn toggle_track_visible(e: &mut EditorState, track_id: &str) -> Result<(), String> {
    let visible = e
        .project
        .tracks
        .find_track(track_id)
        .is_some_and(|t| t.visible);
    e.set_track_flags(track_id, None, None, Some(!visible), None)
}

pub(crate) fn move_track_up(e: &mut EditorState, track_id: &str) -> Result<(), String> {
    e.move_track_by(track_id, -1)
}

pub(crate) fn move_track_down(e: &mut EditorState, track_id: &str) -> Result<(), String> {
    e.move_track_by(track_id, 1)
}

/// Semantic clip colors (Indigo & Ice-White tokens): video indigo,
/// overlays/effects cyan, audio emerald, text amber.
pub(crate) fn clip_color(
    colors: &crate::theme::SemanticColors,
    clip: &vicut_core::Clip,
    kind: &vicut_core::TrackKind,
) -> gpui::Hsla {
    if let Some(label) = &clip.color_label {
        return match label.as_str() {
            "red" => gpui::Hsla {
                h: 0.0,
                s: 0.72,
                l: 0.55,
                a: 1.0,
            },
            "orange" => gpui::Hsla {
                h: 0.08,
                s: 0.85,
                l: 0.55,
                a: 1.0,
            },
            "yellow" => gpui::Hsla {
                h: 0.13,
                s: 0.85,
                l: 0.52,
                a: 1.0,
            },
            "green" => gpui::Hsla {
                h: 0.36,
                s: 0.6,
                l: 0.45,
                a: 1.0,
            },
            "blue" => gpui::Hsla {
                h: 0.58,
                s: 0.75,
                l: 0.58,
                a: 1.0,
            },
            "purple" => gpui::Hsla {
                h: 0.75,
                s: 0.65,
                l: 0.62,
                a: 1.0,
            },
            "pink" => gpui::Hsla {
                h: 0.9,
                s: 0.7,
                l: 0.65,
                a: 1.0,
            },
            _ => gpui::Hsla {
                h: 0.6,
                s: 0.1,
                l: 0.6,
                a: 1.0,
            },
        };
    }
    if clip.text.is_some() {
        return colors.chart_3;
    }
    if clip.adjustment.is_some() {
        return colors.chart_4;
    }
    match kind {
        vicut_core::TrackKind::Audio => colors.chart_2,
        vicut_core::TrackKind::Overlay => colors.chart_4,
        vicut_core::TrackKind::Main => colors.primary,
    }
}
