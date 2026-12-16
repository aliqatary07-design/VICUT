use gpui::{
    App, ClickEvent, ElementId, Hsla, IntoElement, MouseButton, RenderOnce, SharedString, Window,
    div, prelude::*, px, svg, transparent_black,
};

use crate::theme::ActiveTheme;

/// Every icon shipped under `apps/desktop/assets/icons`. `path` is the
/// asset key resolved by `assets::VicutAssets`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum IconName {
    Undo,
    Redo,
    Play,
    Pause,
    SkipStart,
    SkipEnd,
    StepBack,
    StepForward,
    Split,
    Delete,
    Duplicate,
    Snap,
    Link,
    ZoomIn,
    ZoomOut,
    Fit,
    Settings,
    Export,
    Media,
    Audio,
    Text,
    Effects,
    Transitions,
    Captions,
    Search,
    More,
    ChevronDown,
    ChevronRight,
    Close,
    Plus,
    Lock,
    Eye,
    EyeOff,
    Volume,
    Loop,
    Fullscreen,
    Grid,
    List,
    FolderOpen,
    Home,
    Import,
}

impl IconName {
    pub(crate) fn path(self) -> &'static str {
        match self {
            Self::Undo => "icons/undo.svg",
            Self::Redo => "icons/redo.svg",
            Self::Play => "icons/play.svg",
            Self::Pause => "icons/pause.svg",
            Self::SkipStart => "icons/skip-start.svg",
            Self::SkipEnd => "icons/skip-end.svg",
            Self::StepBack => "icons/step-back.svg",
            Self::StepForward => "icons/step-forward.svg",
            Self::Split => "icons/split.svg",
            Self::Delete => "icons/delete.svg",
            Self::Duplicate => "icons/duplicate.svg",
            Self::Snap => "icons/snap.svg",
            Self::Link => "icons/link.svg",
            Self::ZoomIn => "icons/zoom-in.svg",
            Self::ZoomOut => "icons/zoom-out.svg",
            Self::Fit => "icons/fit.svg",
            Self::Settings => "icons/settings.svg",
            Self::Export => "icons/export.svg",
            Self::Media => "icons/media.svg",
            Self::Audio => "icons/audio.svg",
            Self::Text => "icons/text.svg",
            Self::Effects => "icons/effects.svg",
            Self::Transitions => "icons/transitions.svg",
            Self::Captions => "icons/captions.svg",
            Self::Search => "icons/search.svg",
            Self::More => "icons/more.svg",
            Self::ChevronDown => "icons/chevron-down.svg",
            Self::ChevronRight => "icons/chevron-right.svg",
            Self::Close => "icons/close.svg",
            Self::Plus => "icons/plus.svg",
            Self::Lock => "icons/lock.svg",
            Self::Eye => "icons/eye.svg",
            Self::EyeOff => "icons/eye-off.svg",
            Self::Volume => "icons/volume.svg",
            Self::Loop => "icons/loop.svg",
            Self::Fullscreen => "icons/fullscreen.svg",
            Self::Grid => "icons/grid.svg",
            Self::List => "icons/list.svg",
            Self::FolderOpen => "icons/folder-open.svg",
            Self::Home => "icons/home.svg",
            Self::Import => "icons/import.svg",
        }
    }
}

/// A monochrome SVG icon. The SVG is rendered as an alpha mask and tinted
/// with `text_color`, so the source files stay single-color.
#[derive(IntoElement)]
pub(crate) struct Icon {
    name: IconName,
    size: f32,
    color: Option<Hsla>,
}

impl Icon {
    pub(crate) fn new(name: IconName) -> Self {
        Self {
            name,
            size: 16.0,
            color: None,
        }
    }

    pub(crate) fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub(crate) fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }
}

impl RenderOnce for Icon {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let color = self.color.unwrap_or(window.theme().colors.foreground);
        svg()
            .path(self.name.path())
            .size(px(self.size))
            .flex_none()
            .text_color(color)
    }
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Square icon-only button with hover, active and disabled states.
///
/// GPUI 0.2.2 exposes no accessibility metadata, so `label` is accepted
/// for callers but not rendered; the tooltip primitive can consume it
/// when one lands.
#[derive(IntoElement)]
pub(crate) struct IconButton {
    id: ElementId,
    icon: IconName,
    size: f32,
    active: bool,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl IconButton {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        icon: IconName,
        _label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            size: 16.0,
            active: false,
            disabled: false,
            on_click: None,
        }
    }

    pub(crate) fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub(crate) fn active(mut self, active: bool) -> Self {
        self.active = active;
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

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = window.theme();
        let colors = theme.colors;

        // Keep a comfortable hit target even for small glyphs.
        let hit_size = (self.size + 12.0).max(28.0);
        let icon_color = if self.disabled {
            colors.muted_foreground.opacity(0.5)
        } else if self.active {
            colors.primary
        } else {
            colors.foreground
        };
        let background = if self.active {
            colors.accent_tint
        } else {
            transparent_black()
        };
        let hover_background = if self.active {
            colors.primary.opacity(0.24)
        } else {
            colors.panel_elevated
        };
        let press_background = if self.active {
            colors.primary.opacity(0.32)
        } else {
            colors.accent_tint
        };

        let mut button = div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(hit_size))
            .rounded(theme.radii.sm)
            .border_1()
            .border_color(transparent_black())
            .bg(background)
            .tab_index(0)
            .focus(move |style| style.border_color(colors.focus_ring))
            .child(Icon::new(self.icon).size(self.size).color(icon_color));

        if self.disabled {
            button = button.opacity(0.45).cursor_not_allowed();
        } else {
            button = button
                .cursor_pointer()
                .hover(move |style| style.bg(hover_background))
                .active(move |style| style.bg(press_background))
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
