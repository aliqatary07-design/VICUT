//! Media-bin panel: import files, place them on the timeline, remove them.
//!
//! The bin is session state (like the web `bin` slice): clips keep referring
//! to asset ids, so removing an asset leaves a loud Missing link instead of
//! silently retiming anything.

use gpui::{Context, Entity, Subscription, Window, div, prelude::*};

use crate::components::{Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Label};
use crate::dialogs;
use crate::editor::EditorState;
use crate::media::MediaKind;
use crate::theme::ActiveTheme;

pub(crate) struct Browser {
    editor: Entity<EditorState>,
    _subscription: Subscription,
}

impl Browser {
    pub(crate) fn new(editor: Entity<EditorState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&editor, |_, _, cx| cx.notify());
        Self {
            editor,
            _subscription: subscription,
        }
    }
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn kind_badge(kind: MediaKind) -> Badge {
    match kind {
        MediaKind::Video => Badge::new("video"),
        MediaKind::Image => Badge::new("image").variant(BadgeVariant::Secondary),
        MediaKind::Audio => Badge::new("audio").variant(BadgeVariant::Outline),
    }
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = window.theme().colors;
        let state = self.editor.read(cx);
        let assets = state.assets.clone();

        let mut list = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_1()
            .overflow_y_scroll();
        if assets.is_empty() {
            list = list.child(
                div()
                    .p_3()
                    .text_sm()
                    .text_color(colors.muted_foreground)
                    .child("No media yet — Import files to begin. Clips placed from the bin appear on the timeline."),
            );
        }
        for (index, asset) in assets.iter().enumerate() {
            let asset_id = asset.id.clone();
            let place_id = asset.id.clone();
            let editor = self.editor.clone();
            let remove_editor = self.editor.clone();
            list = list.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(window.theme().radius)
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.card)
                    .child(kind_badge(asset.kind))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(Label::new(asset.name.clone()))
                            .child(
                                Label::new(format!(
                                    "{} · {}",
                                    asset.mime_type,
                                    format_bytes(asset.size_bytes)
                                ))
                                .muted(),
                            ),
                    )
                    .child(
                        Button::new(("browser-place", index), "Place")
                            .size(ButtonSize::Small)
                            .on_click(move |_, _, cx| {
                                let id = place_id.clone();
                                editor.update(cx, |editor, cx| {
                                    if let Err(message) = editor.add_clip_for_asset(&id) {
                                        editor.status = message;
                                    }
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        Button::new(("browser-remove", index), "✕")
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .on_click(move |_, _, cx| {
                                let id = asset_id.clone();
                                remove_editor.update(cx, |editor, cx| {
                                    editor.remove_asset(&id);
                                    cx.notify();
                                });
                            }),
                    ),
            );
        }

        let import_editor = self.editor.clone();
        div()
            .flex()
            .flex_col()
            .w_1_4()
            .h_full()
            .min_w_0()
            .border_r_1()
            .border_color(colors.sidebar_border)
            .bg(colors.sidebar)
            .text_color(colors.sidebar_foreground)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .child(Label::new(format!("Browser · {} asset(s)", assets.len())))
                    .child(
                        Button::new("browser-import", "Import")
                            .size(ButtonSize::Small)
                            .on_click(move |_, _, cx| {
                                dialogs::import_media_dialog(import_editor.clone(), cx);
                            }),
                    ),
            )
            .child(list)
    }
}
