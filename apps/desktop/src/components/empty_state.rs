//! Centered empty state: optional icon, title, description, optional
//! action. The icon and action are arbitrary elements so this stays
//! independent of the icon set.

use gpui::{
    AnyElement, App, FontWeight, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px,
};

use crate::theme::ActiveTheme;

#[derive(IntoElement)]
pub(crate) struct EmptyState {
    icon: Option<AnyElement>,
    title: SharedString,
    description: Option<SharedString>,
    action: Option<AnyElement>,
}

impl EmptyState {
    pub(crate) fn new(title: impl Into<SharedString>) -> Self {
        Self {
            icon: None,
            title: title.into(),
            description: None,
            action: None,
        }
    }

    pub(crate) fn icon(mut self, icon: impl IntoElement) -> Self {
        self.icon = Some(icon.into_any_element());
        self
    }

    pub(crate) fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub(crate) fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = window.theme();
        let colors = theme.colors;

        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .w_full()
            .p_6()
            .text_center()
            .when_some(self.icon, |this, icon| {
                this.child(
                    div()
                        .flex_none()
                        .size(px(44.0))
                        .rounded(theme.radii.lg)
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.accent_tint)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(colors.primary)
                        .child(icon),
                )
            })
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.foreground)
                    .child(self.title),
            )
            .when_some(self.description, |this, description| {
                this.child(
                    div()
                        .max_w(px(280.0))
                        .text_size(px(12.0))
                        .text_color(colors.muted_foreground)
                        .child(description),
                )
            })
            .when_some(self.action, |this, action| {
                this.child(div().flex_none().pt_1().child(action))
            })
    }
}
