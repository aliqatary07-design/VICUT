//! Collapsible inspector section: a header row (chevron, title, optional
//! count badge, optional action) plus its children when expanded. Fully
//! controlled: the caller owns the expanded state and receives toggles.

use gpui::{
    AnyElement, App, ElementId, FontWeight, IntoElement, RenderOnce, SharedString, Window, div,
    prelude::*, px,
};

use crate::theme::ActiveTheme;

type SectionHandler = Box<dyn Fn(&mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
pub(crate) struct Section {
    id: ElementId,
    title: SharedString,
    count: Option<usize>,
    expanded: bool,
    on_toggle: Option<SectionHandler>,
    action: Option<(SharedString, SectionHandler)>,
    children: Vec<AnyElement>,
}

impl Section {
    pub(crate) fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            count: None,
            expanded: true,
            on_toggle: None,
            action: None,
            children: Vec::new(),
        }
    }

    /// Controlled expanded state; the caller flips it in `on_toggle`.
    pub(crate) fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// Optional count badge shown next to the title (for example the
    /// number of selected items a section applies to).
    pub(crate) fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    pub(crate) fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Box::new(handler));
        self
    }

    /// Optional header action (typically a reset); it does not toggle
    /// the section.
    pub(crate) fn action(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), Box::new(handler)));
        self
    }

    pub(crate) fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl RenderOnce for Section {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = window.theme();
        let colors = theme.colors;
        let radii = theme.radii;
        let Self {
            id,
            title,
            count,
            expanded,
            on_toggle,
            action,
            children,
        } = self;

        let mut header = div()
            .id(id.clone())
            .flex()
            .items_center()
            .gap_2()
            .h(px(28.0))
            .px_2()
            .rounded(radii.sm)
            .text_color(colors.muted_foreground)
            .child(
                div()
                    .flex_none()
                    .w(px(8.0))
                    .text_size(px(9.0))
                    .child(if expanded { "▾" } else { "▸" }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.foreground)
                    .child(title),
            );

        if let Some(count) = count {
            header = header.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(16.0))
                    .min_w(px(16.0))
                    .px(px(4.0))
                    .rounded_full()
                    .bg(colors.accent_tint)
                    .text_size(px(9.0))
                    .child(count.to_string()),
            );
        }

        if let Some((label, on_action)) = action {
            header = header.child(
                div()
                    .id((id.clone(), "action"))
                    .flex_none()
                    .cursor_pointer()
                    .text_size(px(10.0))
                    .hover(move |style| style.text_color(colors.foreground))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        on_action(window, cx);
                    })
                    .child(label),
            );
        }

        if let Some(on_toggle) = on_toggle {
            header = header
                .cursor_pointer()
                .hover(move |style| style.bg(colors.accent_tint))
                .on_click(move |_, window, cx| on_toggle(window, cx));
        }

        div()
            .flex()
            .flex_col()
            .w_full()
            .border_b_1()
            .border_color(colors.border)
            .pb_1()
            .child(header)
            .when(expanded, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .px_2()
                        .pt_1()
                        .children(children),
                )
            })
    }
}
