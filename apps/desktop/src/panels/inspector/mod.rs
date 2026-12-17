//! Inspector: tabbed, contextual property editor with collapsible sections.
//!
//! The panel owns only view state (expanded section ids); every control is
//! wired to a real `EditorState` method so nothing here is a placeholder.

mod clip;
mod effects;
mod helpers;
mod overlays;
mod tracks;

use std::collections::HashSet;

use gpui::{App, Context, Entity, FontWeight, Subscription, Window, div, prelude::*, px};

use crate::components::{Badge, BadgeVariant, Icon, IconName, TabStrip};
use crate::editor::EditorState;
use crate::theme::ActiveTheme;

use helpers::{SectionHost, kind_icon, kind_label};

/// Section ids expanded on first run. Sections not listed start collapsed;
/// the user's toggles are remembered for the lifetime of the panel.
const DEFAULT_EXPANDED: &[&'static str] = &[
    "clip",
    "transform",
    "speed",
    "text",
    "transition",
    "audio-tracks",
    "audio-volume",
    "audio-fades",
    "effects-adjust",
    "effects-mask",
    "effects-chroma",
    "project-canvas",
    "project-info",
];

pub(crate) struct Inspector {
    editor: Entity<EditorState>,
    /// Expanded section ids, driven by each `Section`'s toggle callback.
    expanded: HashSet<&'static str>,
    _subscription: Subscription,
}

impl Inspector {
    pub(crate) fn new(editor: Entity<EditorState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&editor, |_, _, cx| cx.notify());
        Self {
            editor,
            expanded: DEFAULT_EXPANDED.iter().copied().collect(),
            _subscription: subscription,
        }
    }

    /// Flip one section between expanded and collapsed.
    pub(crate) fn toggle_section(&mut self, id: &'static str) {
        if !self.expanded.remove(id) {
            self.expanded.insert(id);
        }
    }
}

impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *window.theme();
        let colors = theme.colors;
        let state = self.editor.read(cx);
        let locale = state.settings.locale();
        let t = |key| vicut_text::translate(key, locale);
        let host = SectionHost::new(
            self.editor.clone(),
            theme,
            cx.weak_entity(),
            self.expanded.clone(),
            locale,
        );
        let project = &state.project;
        let tab = state.inspector_tab;
        let selected = clip::snapshot(state);

        let (header_icon, header_title, header_badge) = if tab == 3 {
            (
                IconName::Grid,
                project.name.clone(),
                Some(t(vicut_text::StrKey::ProjectTab).to_string()),
            )
        } else if let Some(sel) = selected.as_ref() {
            (
                kind_icon(sel.track_kind),
                sel.name.clone(),
                Some(kind_label(sel.track_kind, locale).to_string()),
            )
        } else {
            (
                IconName::Media,
                t(vicut_text::StrKey::Inspector).to_string(),
                None,
            )
        };

        let content = match tab {
            1 => clip::audio_tab(state, &host, project, selected.as_ref()),
            2 => effects::tab(state, project, &host, selected.as_ref()),
            3 => tracks::project_tab(project, &host),
            _ => clip::video_tab(state, project, &host, selected.as_ref()),
        };

        div()
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .min_w_0()
            .border_l_1()
            .border_color(colors.border)
            .bg(colors.panel)
            .text_color(colors.card_foreground)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(colors.border)
                    .child(Icon::new(header_icon).size(14.0).color(colors.primary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(header_title),
                    )
                    .when_some(header_badge, |this, badge| {
                        this.child(Badge::new(badge).variant(BadgeVariant::Secondary))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .px_3()
                    .border_b_1()
                    .border_color(colors.border)
                    .child(
                        TabStrip::new(
                            ("inspector-tabs", 0usize),
                            [
                                t(vicut_text::StrKey::VideoTab),
                                t(vicut_text::StrKey::AudioTab),
                                t(vicut_text::StrKey::EffectsTab),
                                t(vicut_text::StrKey::ProjectTab),
                            ],
                            tab,
                        )
                        .on_select({
                            let editor = self.editor.clone();
                            move |index: usize, _: &mut Window, cx: &mut App| {
                                editor.update(cx, |editor, cx| {
                                    editor.inspector_tab = index;
                                    cx.notify();
                                });
                            }
                        }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .flex_1()
                    .min_h_0()
                    .p_2()
                    .id("inspector-scroll")
                    .overflow_y_scroll()
                    .child(content),
            )
    }
}
