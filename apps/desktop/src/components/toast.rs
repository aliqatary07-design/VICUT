//! Transient toast notifications: a presentational stack anchored to the
//! bottom-right of the nearest positioned ancestor. The caller owns the
//! queue (ids, timers, dismissal); this module only renders it.

use std::rc::Rc;

use gpui::{App, Hsla, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px};

use crate::theme::{ActiveTheme, SemanticColors};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

impl ToastKind {
    fn color(self, colors: SemanticColors) -> Hsla {
        match self {
            Self::Info => colors.info,
            Self::Success => colors.success,
            Self::Warning => colors.warning,
            Self::Error => colors.destructive,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Toast {
    pub(crate) id: u64,
    pub(crate) kind: ToastKind,
    pub(crate) message: SharedString,
}

impl Toast {
    pub(crate) fn new(id: u64, kind: ToastKind, message: impl Into<SharedString>) -> Self {
        Self {
            id,
            kind,
            message: message.into(),
        }
    }
}

type DismissHandler = Rc<dyn Fn(u64, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
pub(crate) struct ToastStack {
    toasts: Vec<Toast>,
    on_dismiss: Option<DismissHandler>,
}

impl ToastStack {
    pub(crate) fn new() -> Self {
        Self {
            toasts: Vec::new(),
            on_dismiss: None,
        }
    }

    pub(crate) fn toasts(mut self, toasts: impl IntoIterator<Item = Toast>) -> Self {
        self.toasts.extend(toasts);
        self
    }

    pub(crate) fn on_dismiss(
        mut self,
        handler: impl Fn(u64, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ToastStack {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = window.theme();
        let colors = theme.colors;
        let radii = theme.radii;
        let Self { toasts, on_dismiss } = self;

        div()
            .absolute()
            .bottom_3()
            .right_3()
            .flex()
            .flex_col()
            .items_end()
            .gap_2()
            .children(toasts.into_iter().map(move |toast| {
                let Toast { id, kind, message } = toast;
                let dismiss = on_dismiss.clone();
                let card_dismiss = dismiss.clone();

                div()
                    .id(SharedString::from(format!("toast-{id}")))
                    .flex()
                    .max_w(px(360.0))
                    .rounded(radii.md)
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.panel_elevated)
                    .text_color(colors.foreground)
                    .overflow_hidden()
                    .shadow_md()
                    .cursor_pointer()
                    .hover(move |style| style.border_color(colors.primary))
                    .on_click(move |_, window, cx| {
                        if let Some(dismiss) = &card_dismiss {
                            dismiss(id, window, cx);
                        }
                    })
                    .child(div().flex_none().w(px(3.0)).bg(kind.color(colors)))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .child(div().flex_1().min_w_0().text_size(px(12.0)).child(message))
                            .child(
                                div()
                                    .id(SharedString::from(format!("toast-{id}-dismiss")))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(16.0))
                                    .rounded(radii.xs)
                                    .text_size(px(10.0))
                                    .text_color(colors.muted_foreground)
                                    .cursor_pointer()
                                    .hover(move |style| {
                                        style.bg(colors.accent_tint).text_color(colors.foreground)
                                    })
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        if let Some(dismiss) = &dismiss {
                                            dismiss(id, window, cx);
                                        }
                                    })
                                    .child("✕"),
                            ),
                    )
            }))
    }
}
