//! Media-bin panel: import files, place them on the timeline, remove them.
//!
//! The bin persists with the project file (see `desktopAssets` in
//! `project_file`): clips keep referring to asset ids, so removing an asset
//! — or a file going missing on disk — leaves a loud Missing link (relink
//! flow) instead of silently retiming anything.

use gpui::{Context, Entity, ObjectFit, Subscription, Window, div, img, prelude::*, px};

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

/// Probe-aware metadata line: mime · size · WxH · fps · duration (fields
/// appear only once the background probe has measured them).
fn asset_meta(asset: &crate::media::DesktopAsset) -> String {
    let mut parts = vec![asset.mime_type.clone(), format_bytes(asset.size_bytes)];
    if let (Some(width), Some(height)) = (asset.width, asset.height) {
        parts.push(format!("{width}×{height}"));
        if let (Some(num), Some(den)) = (asset.fps_num, asset.fps_den)
            && den > 0
        {
            parts.push(format!("{:.2} fps", f64::from(num) / f64::from(den)));
        }
    }
    if asset.duration_ticks > 0 {
        parts.push(format!("{:.1}s", asset.duration_ticks as f64 / 120_000.0));
    }
    parts.join(" · ")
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
        let left_tab = state.left_tab;
        let assets = match left_tab {
            1 | 2 | 3 => Vec::new(),
            4 => state
                .assets
                .iter()
                .filter(|a| a.kind == MediaKind::Audio)
                .cloned()
                .collect(),
            _ => state.assets.clone(),
        };

        let mut list = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_1()
            .id("browser-scroll")
            .overflow_y_scroll();
        if assets.is_empty() {
            let empty_text = match left_tab {
                1 => {
                    "Text overlays arrive in Milestone 5 — captions already render in the preview."
                }
                2 => "The transitions editor arrives in Milestone 5.",
                3 => "The effects editor arrives in Milestone 5.",
                _ => {
                    "No media yet — Import files to begin. Clips placed from the bin appear on the timeline."
                }
            };
            list = list.child(
                div()
                    .p_3()
                    .text_sm()
                    .text_color(colors.muted_foreground)
                    .child(empty_text),
            );
        }
        for (index, asset) in assets.iter().enumerate() {
            let asset_id = asset.id.clone();
            let place_id = asset.id.clone();
            let editor = self.editor.clone();
            let remove_editor = self.editor.clone();
            let mut row = div()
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
                .child(
                    div()
                        .flex_none()
                        .w(px(48.0))
                        .h(px(28.0))
                        .rounded(window.theme().radius)
                        .overflow_hidden()
                        .bg(colors.muted)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(match &asset.thumbnail {
                            Some(image) => img(image.clone())
                                .object_fit(ObjectFit::Cover)
                                .w_full()
                                .h_full()
                                .into_any_element(),
                            // Fallback badge while the thumbnail decodes
                            // (and permanently for audio-only assets).
                            None => kind_badge(asset.kind).into_any_element(),
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(Label::new(asset.name.clone()))
                        .child(Label::new(asset_meta(asset)).muted()),
                );
            if asset.missing {
                let relink_editor = self.editor.clone();
                let relink_id = asset.id.clone();
                row = row
                    .child(Badge::new("Missing").variant(BadgeVariant::Destructive))
                    .child(
                        Button::new(("browser-relink", index), "Relink…")
                            .size(ButtonSize::Small)
                            .on_click(move |_, _, cx| {
                                dialogs::relink_asset_dialog(
                                    relink_editor.clone(),
                                    relink_id.clone(),
                                    cx,
                                );
                            }),
                    );
            }
            // A/V assets whose probe has not landed yet (duration 0, not
            // missing): placing now would bake the 5s placeholder into
            // the clip. Gate Place until the real duration arrives.
            let probing =
                asset.kind != MediaKind::Image && asset.duration_ticks == 0 && !asset.missing;
            if probing {
                row = row.child(Badge::new("Probing…").variant(BadgeVariant::Secondary));
            }
            row = row
                .child(
                    Button::new(("browser-place", index), "Place")
                        .size(ButtonSize::Small)
                        .disabled(probing)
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
                );
            list = list.child(row);
        }

        let import_editor = self.editor.clone();
        let drop_editor = self.editor.clone();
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
            .on_drop::<gpui::ExternalPaths>(move |paths, _window, cx| {
                dialogs::import_dropped_media(drop_editor.clone(), paths.paths().to_vec(), cx);
            })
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
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .flex_wrap()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(colors.sidebar_border)
                    .children(
                        ["Media", "Text", "Transitions", "Effects", "Audio"]
                            .into_iter()
                            .enumerate()
                            .map(|(tab, label)| {
                                let editor = self.editor.clone();
                                let active = state.left_tab == tab;
                                Button::new(("browser-tab", tab), label)
                                    .size(ButtonSize::XSmall)
                                    .variant(if active {
                                        ButtonVariant::Default
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .on_click(move |_, _, cx| {
                                        editor.update(cx, |editor, cx| {
                                            editor.left_tab = tab;
                                            cx.notify();
                                        });
                                    })
                                    .into_any_element()
                            }),
                    ),
            )
            .child(list)
    }
}
