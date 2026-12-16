//! Dropdown menu primitive: a popover card of selectable rows with
//! optional shortcut hints. Positioning and open/close state belong to
//! the caller.

use std::rc::Rc;

use gpui::{App, ElementId, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px};

use crate::theme::ActiveTheme;

#[derive(Clone, Debug)]
pub(crate) struct MenuItem {
    id: SharedString,
    label: SharedString,
    shortcut: Option<SharedString>,
    disabled: bool,
    danger: bool,
}

impl MenuItem {
    pub(crate) fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            shortcut: None,
            disabled: false,
            danger: false,
        }
    }

    pub(crate) fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }
}

type SelectHandler = Rc<dyn Fn(SharedString, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
pub(crate) struct MenuList {
    id: ElementId,
    items: Vec<MenuItem>,
    on_select: Option<SelectHandler>,
}

impl MenuList {
    pub(crate) fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            items: Vec::new(),
            on_select: None,
        }
    }

    pub(crate) fn items(mut self, items: impl IntoIterator<Item = MenuItem>) -> Self {
        self.items.extend(items);
        self
    }

    pub(crate) fn on_select(
        mut self,
        handler: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for MenuList {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = window.theme();
        let colors = theme.colors;
        let radii = theme.radii;
        let Self {
            id,
            items,
            on_select,
        } = self;

        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .min_w(px(160.0))
            .p(px(4.0))
            .rounded(radii.md)
            .border_1()
            .border_color(colors.border)
            .bg(colors.popover)
            .text_color(colors.popover_foreground)
            .shadow_md()
            .children(items.into_iter().map(move |item| {
                let MenuItem {
                    id: item_id,
                    label,
                    shortcut,
                    disabled,
                    danger,
                } = item;
                let select = on_select.clone();
                let click_id = item_id.clone();

                let mut row = div()
                    .id((id.clone(), item_id))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .h(px(28.0))
                    .px_2()
                    .rounded(radii.sm)
                    .text_size(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(if danger {
                                colors.destructive
                            } else {
                                colors.foreground
                            })
                            .child(label),
                    )
                    .when_some(shortcut, |this, shortcut| {
                        this.child(
                            div()
                                .flex_none()
                                .text_size(px(11.0))
                                .text_color(colors.muted_foreground)
                                .child(shortcut),
                        )
                    });

                if disabled {
                    row = row.opacity(0.5).cursor_not_allowed();
                } else {
                    row = row
                        .cursor_pointer()
                        .hover(move |style| style.bg(colors.accent_tint))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            if let Some(select) = &select {
                                select(click_id.clone(), window, cx);
                            }
                        });
                }

                row
            }))
    }
}
