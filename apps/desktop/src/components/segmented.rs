//! Segmented control for compact tool groups (for example a timeline tool
//! switch). The active segment is raised on the elevated surface; the
//! group sits on the muted track surface.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, FontWeight, IntoElement, RenderOnce, SharedString, Window, div,
    prelude::*, px, transparent_black,
};

use crate::theme::ActiveTheme;

type SelectHandler = Rc<dyn Fn(usize, &mut Window, &mut App) + 'static>;

/// Compact segmented control (28 px tall) with text labels.
#[derive(IntoElement)]
pub(crate) struct Segmented {
    id: ElementId,
    items: Vec<SharedString>,
    active: usize,
    on_select: Option<SelectHandler>,
}

impl Segmented {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        items: impl IntoIterator<Item = impl Into<SharedString>>,
        active: usize,
    ) -> Self {
        Self {
            id: id.into(),
            items: items.into_iter().map(Into::into).collect(),
            active,
            on_select: None,
        }
    }

    pub(crate) fn on_select(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = window.theme();
        let colors = theme.colors;
        let active = self.active;

        let mut group = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(28.0))
            .p(px(2.0))
            .gap(px(2.0))
            .rounded(theme.radii.sm)
            .border_1()
            .border_color(colors.border)
            .bg(colors.muted);

        for (index, item) in self.items.into_iter().enumerate() {
            let is_active = index == active;
            let mut segment = div()
                .id(ElementId::NamedChild(
                    Box::new(self.id.clone()),
                    SharedString::from(format!("segment-{index}")),
                ))
                .flex()
                .items_center()
                .h_full()
                .px(px(10.0))
                .rounded(theme.radii.sm)
                .border_1()
                .border_color(if is_active {
                    colors.border
                } else {
                    transparent_black()
                })
                .when(is_active, |this| this.shadow_sm())
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_active {
                    colors.foreground
                } else {
                    colors.muted_foreground
                })
                .cursor_pointer()
                .when(is_active, |this| this.bg(colors.panel_elevated))
                .when(!is_active, move |this| {
                    this.hover(move |style| style.text_color(colors.foreground))
                })
                .child(item);

            if let Some(handler) = self.on_select.clone() {
                segment =
                    segment.on_click(move |_: &ClickEvent, window, cx| handler(index, window, cx));
            }

            group = group.child(segment);
        }

        group
    }
}
