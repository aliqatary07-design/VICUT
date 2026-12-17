//! Hover tooltip primitive for icon buttons and compact controls.
//!
//! GPUI 0.2.2 exposes `.tooltip(builder)` on interactive elements
//! (`elements/div.rs:538` and `:1161`), where the builder is
//! `Fn(&mut Window, &mut App) -> AnyView + 'static`. The tooltip content is
//! an entity-backed view that GPUI builds on demand and places in its own
//! floating layer, so [`tooltip`] returns exactly that callback:
//!
//! ```ignore
//! div().id("undo").tooltip(tooltip("Undo"))
//! ```

use gpui::{
    AnyView, App, FontWeight, IntoElement, Render, SharedString, Window, div, prelude::*, px,
};

use crate::theme::ActiveTheme;

/// Tooltip bubble content. GPUI owns placement and visibility timing;
/// this view only styles the chip.
pub(crate) struct Tooltip {
    label: SharedString,
}

impl Tooltip {
    pub(crate) fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
        }
    }
}

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = window.theme();
        let colors = theme.colors;

        div()
            .py(px(5.0))
            .px(px(10.0))
            .rounded(theme.radii.sm)
            .border_1()
            .border_color(colors.border)
            .bg(colors.popover)
            .text_color(colors.popover_foreground)
            .shadow_md()
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .child(self.label.clone())
    }
}

/// Build the `.tooltip(...)` callback that shows `label` on hover.
pub(crate) fn tooltip(
    label: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let label = label.into();
    move |_window, cx| AnyView::from(cx.new(|_| Tooltip::new(label.clone())))
}
