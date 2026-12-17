//! Horizontal text tab strip with an accent underline for the active tab.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, FontWeight, IntoElement, RenderOnce, SharedString, Window, div,
    prelude::*, px, transparent_black,
};

use crate::theme::ActiveTheme;

type SelectHandler = Rc<dyn Fn(usize, &mut Window, &mut App) + 'static>;

/// Compact underline tabs (32 px tall) for panel headers.
#[derive(IntoElement)]
pub(crate) struct TabStrip {
    id: ElementId,
    items: Vec<SharedString>,
    active: usize,
    on_select: Option<SelectHandler>,
}

impl TabStrip {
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

impl RenderOnce for TabStrip {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let colors = window.theme().colors;
        let active = self.active;

        let mut strip = div().flex().flex_none().items_center().h(px(32.0));

        for (index, item) in self.items.into_iter().enumerate() {
            let is_active = index == active;
            let mut tab = div()
                .id(ElementId::NamedChild(
                    Box::new(self.id.clone()),
                    SharedString::from(format!("tab-{index}")),
                ))
                .flex()
                .items_center()
                .h_full()
                .px(px(12.0))
                .border_b_2()
                .border_color(if is_active {
                    colors.primary
                } else {
                    transparent_black()
                })
                .when(is_active, |this| this.bg(colors.panel_elevated))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_active {
                    colors.foreground
                } else {
                    colors.muted_foreground
                })
                .cursor_pointer()
                .hover(move |style| style.text_color(colors.foreground))
                .child(item);

            if let Some(handler) = self.on_select.clone() {
                tab = tab.on_click(move |_: &ClickEvent, window, cx| handler(index, window, cx));
            }

            strip = strip.child(tab);
        }

        strip
    }
}
