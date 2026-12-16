//! Track header controls and their flag actions, plus semantic clip colors.

use gpui::{ElementId, Entity, Hsla, IntoElement, div, prelude::*};

use crate::components::{Button, ButtonSize, ButtonVariant, IconButton, IconName, tooltip};
use crate::editor::EditorState;
use crate::theme::SemanticColors;
use vicut_core::TrackKind;

/// Icon for a track kind in the header column.
pub(crate) fn track_kind_icon(kind: TrackKind) -> IconName {
    match kind {
        TrackKind::Audio => IconName::Audio,
        TrackKind::Main | TrackKind::Overlay => IconName::Media,
    }
}

/// Media-type tint for the track-kind icon.
pub(crate) fn track_kind_color(colors: &SemanticColors, kind: TrackKind) -> Hsla {
    match kind {
        TrackKind::Audio => colors.clip_audio,
        TrackKind::Main | TrackKind::Overlay => colors.clip_video,
    }
}

/// One track flag toggle (lock/mute/visibility) as a tooltipped icon
/// button; `apply` errors surface in the status line like other edits.
pub(crate) fn track_flag_button(
    id: impl Into<ElementId>,
    icon: IconName,
    label: &'static str,
    active: bool,
    editor: Entity<EditorState>,
    track_id: String,
    apply: fn(&mut EditorState, &str) -> Result<(), String>,
) -> impl IntoElement {
    let id: ElementId = id.into();
    div()
        .id(id.clone())
        .flex_none()
        .tooltip(tooltip(label))
        .child(
            IconButton::new(id, icon, label)
                .size(13.0)
                .active(active)
                .on_click(move |_, _, cx| {
                    editor.update(cx, |e, cx| {
                        if let Err(message) = apply(e, &track_id) {
                            e.status = message;
                        }
                        cx.notify();
                    });
                }),
        )
}

/// Solo is a compact text chip (the icon set has no solo glyph yet).
pub(crate) fn track_solo_button(
    id: impl Into<ElementId>,
    active: bool,
    editor: Entity<EditorState>,
    track_id: String,
) -> Button {
    Button::new(id, "S")
        .size(ButtonSize::XSmall)
        .variant(if active {
            ButtonVariant::Default
        } else {
            ButtonVariant::Ghost
        })
        .on_click(move |_, _, cx| {
            editor.update(cx, |e, cx| {
                if let Err(message) = toggle_track_solo(e, &track_id) {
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

/// Semantic clip fill by media kind, from the theme's media-type tokens
/// (video indigo, audio emerald, text amber, effects cyan, transitions
/// violet, captions orange). Explicit clip color labels map onto the same
/// semantic set instead of hardcoded hues.
pub(crate) fn clip_color(
    colors: &SemanticColors,
    clip: &vicut_core::Clip,
    kind: &TrackKind,
) -> Hsla {
    if let Some(label) = &clip.color_label {
        return match label.as_str() {
            "red" => colors.destructive,
            "orange" => colors.warning,
            "yellow" => colors.clip_text,
            "green" => colors.success,
            "blue" => colors.info,
            "purple" => colors.clip_transition,
            "pink" => colors.playhead,
            _ => colors.muted_foreground,
        };
    }
    if clip.text.is_some() {
        return colors.clip_text;
    }
    if clip.adjustment.is_some() {
        return colors.clip_effect;
    }
    if clip.compound.is_some() {
        return colors.clip_transition;
    }
    match kind {
        TrackKind::Audio => colors.clip_audio,
        TrackKind::Main | TrackKind::Overlay => colors.clip_video,
    }
}
