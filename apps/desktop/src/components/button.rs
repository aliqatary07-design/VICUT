use gpui::{
    App, ClickEvent, ElementId, FontWeight, IntoElement, MouseButton, RenderOnce, SharedString,
    Window, div, prelude::*, px, transparent_black,
};

use crate::theme::ActiveTheme;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ButtonVariant {
    #[default]
    Default,
    Secondary,
    Ghost,
    Destructive,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ButtonSize {
    #[default]
    Default,
    XSmall,
    Small,
}

impl ButtonSize {
    fn height(self) -> f32 {
        match self {
            Self::XSmall => 24.0,
            Self::Small => 28.0,
            Self::Default => 32.0,
        }
    }

    fn horizontal_padding(self) -> f32 {
        match self {
            Self::XSmall => 8.0,
            Self::Small => 10.0,
            Self::Default => 12.0,
        }
    }
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
pub(crate) struct Button {
    id: ElementId,
    label: SharedString,
    variant: ButtonVariant,
    size: ButtonSize,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub(crate) fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            variant: ButtonVariant::default(),
            size: ButtonSize::default(),
            disabled: false,
            on_click: None,
        }
    }

    pub(crate) fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub(crate) fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = window.theme();
        let colors = theme.colors;
        let transparent = transparent_black();

        // Flat CapCut-style recipe: a single fill per state, a hairline
        // border only where it defines the control, and no elevation.
        let (background, foreground, border, hover, pressed) = match self.variant {
            ButtonVariant::Default => (
                colors.primary,
                colors.primary_foreground,
                transparent,
                colors.accent_hover,
                colors.accent_pressed,
            ),
            ButtonVariant::Secondary => (
                colors.panel_elevated,
                colors.foreground,
                colors.border,
                colors.secondary,
                colors.muted,
            ),
            ButtonVariant::Ghost => (
                transparent,
                colors.foreground,
                transparent,
                colors.panel_elevated,
                colors.secondary,
            ),
            ButtonVariant::Destructive => (
                colors.destructive.opacity(0.12),
                colors.destructive,
                colors.destructive.opacity(0.35),
                colors.destructive.opacity(0.2),
                colors.destructive.opacity(0.3),
            ),
        };

        let mut button = div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(self.size.height()))
            .px(px(self.size.horizontal_padding()))
            .rounded(theme.radii.sm)
            .border_1()
            .border_color(border)
            .bg(background)
            .text_color(foreground)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .tab_index(0)
            .focus(|style| style.border_color(colors.focus_ring))
            .child(self.label);

        if self.disabled {
            button = button.opacity(0.5).cursor_not_allowed();
        } else {
            button = button
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .active(move |style| style.bg(pressed))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .when_some(self.on_click, |this, handler| {
                    this.on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        handler(event, window, cx);
                    })
                });
        }

        button
    }
}
