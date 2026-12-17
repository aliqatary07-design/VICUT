//! Home (launcher) surface - the first screen of the app shell.
//!
//! The shell renders this instead of the editor workspace when the session
//! starts without an open project, or after the user returns Home. Every
//! control maps to a real [`HomeAction`] handled by the shell; the Recent
//! area stays an honest empty state until a recent-projects mechanism
//! exists in `project_file`/`settings`.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, ClickEvent, FontWeight, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px,
};

use crate::components::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, EmptyState, Icon, IconButton, IconName,
    Label, tooltip,
};
use crate::settings::RecentProject;
use crate::theme::ActiveTheme;

/// Requests the home surface sends back to the shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HomeAction {
    /// Enter the editor, starting a fresh untitled project.
    NewProject,
    /// Open the native project picker.
    OpenProject,
    /// Open a recent `.vicut` project directly by path.
    OpenRecent(PathBuf),
    /// Remove a path from the recent projects list.
    RemoveRecent(PathBuf),
    /// Return to the preserved editing session.
    ContinueEditing,
    /// Import media into the session bin.
    ImportMedia,
    /// Show the Settings modal.
    OpenSettings,
}

type ActionHandler = Rc<dyn Fn(HomeAction, &mut Window, &mut App)>;

/// Full-window launcher surface, centered on a 960 px column.
#[derive(IntoElement)]
pub(crate) struct HomeScreen {
    project_name: SharedString,
    has_project: bool,
    dirty: bool,
    status: SharedString,
    locale: vicut_text::Locale,
    recent_projects: Vec<RecentProject>,
    on_action: ActionHandler,
}

impl HomeScreen {
    pub(crate) fn new(
        project_name: impl Into<SharedString>,
        has_project: bool,
        dirty: bool,
        status: impl Into<SharedString>,
        locale: vicut_text::Locale,
        recent_projects: Vec<RecentProject>,
        on_action: impl Fn(HomeAction, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            project_name: project_name.into(),
            has_project,
            dirty,
            status: status.into(),
            locale,
            recent_projects,
            on_action: Rc::new(on_action),
        }
    }
}

/// A card that is itself the control: keyboard focusable, hoverable, and
/// wired to a real action (never a decorative hint).
#[derive(IntoElement)]
struct QuickCard {
    id: &'static str,
    icon: IconName,
    title: &'static str,
    description: &'static str,
    on_click: Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
}

impl RenderOnce for QuickCard {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let QuickCard {
            id,
            icon,
            title,
            description,
            on_click,
        } = self;
        let theme = window.theme();
        let colors = theme.colors;
        let radii = theme.radii;

        div()
            .id(id)
            .flex()
            .flex_1()
            .min_w(px(240.0))
            .items_center()
            .gap_3()
            .p_4()
            .rounded(radii.lg)
            .border_1()
            .border_color(colors.border)
            .bg(colors.panel)
            .cursor_pointer()
            .tab_index(0)
            .focus(move |style| style.border_color(colors.focus_ring))
            .hover(move |style| style.bg(colors.panel_elevated).border_color(colors.primary))
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .child(
                div()
                    .flex_none()
                    .size(px(40.0))
                    .rounded(radii.md)
                    .bg(colors.accent_tint)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new(icon).size(18.0).color(colors.primary)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(colors.muted_foreground)
                            .child(description),
                    ),
            )
    }
}

impl RenderOnce for HomeScreen {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = window.theme();
        let colors = theme.colors;
        let radii = theme.radii;
        let locale = self.locale;
        let t = |key: vicut_text::StrKey| vicut_text::translate(key, locale);
        let show_continue = self.has_project || self.dirty;
        // One shared handler; each control clones the Rc and names its action.
        let action_handler = self.on_action;
        let action = {
            let on_action = action_handler.clone();
            move |action: HomeAction| {
                let on_action = on_action.clone();
                move |_event: &ClickEvent, window: &mut Window, cx: &mut App| {
                    on_action(action.clone(), window, cx);
                }
            }
        };

        div()
            .flex()
            .flex_col()
            .items_center()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(colors.window)
            .text_color(colors.foreground)
            .child(
                div()
                    .id("home-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .max_w(px(960.0))
                    .gap_6()
                    .px_8()
                    .py_10()
                    .overflow_y_scroll()
                    // Brand: wordmark, version badge, settings entry, and a
                    // short accent tick as the only decorative accent.
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        gpui::img("marks/vicut-main-icon.png")
                                            .w(px(40.0))
                                            .h(px(40.0))
                                            .rounded(px(10.0)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .text_3xl()
                                            .font_weight(FontWeight::BOLD)
                                            .child(
                                                div()
                                                    .text_color(colors.foreground)
                                                    .child("VI"),
                                            )
                                            .child(
                                                div()
                                                    .text_color(colors.warning)
                                                    .child("CUT"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .border_1()
                                            .border_color(colors.warning)
                                            .text_size(px(10.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(colors.warning)
                                            .child("PRO"),
                                    )
                                    .child(
                                        Badge::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                            .variant(BadgeVariant::Secondary),
                                    )
                                    .child(div().flex_1())
                                    .child(
                                        div()
                                            .id("home-settings-tooltip")
                                            .tooltip(tooltip(t(vicut_text::StrKey::Settings)))
                                            .child(
                                                IconButton::new(
                                                    "home-settings",
                                                    IconName::Settings,
                                                    t(vicut_text::StrKey::Settings),
                                                )
                                                .on_click(action(HomeAction::OpenSettings)),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .h(px(3.0))
                                    .w(px(48.0))
                                    .rounded_full()
                                    .bg(colors.primary),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(colors.muted_foreground)
                                    .child(t(vicut_text::StrKey::NativeVideoEditor)),
                            ),
                    )
                    // Main row: project actions beside the Recent area.
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_start()
                            .gap_4()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w(px(320.0))
                                    .gap_4()
                                    .p_6()
                                    .rounded(radii.xl)
                                    .border_1()
                                    .border_color(colors.border)
                                    .bg(colors.panel)
                                    .child(
                                        div()
                                            .flex_none()
                                            .size(px(40.0))
                                            .rounded(radii.md)
                                            .bg(colors.accent_tint)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                Icon::new(IconName::Plus)
                                                    .size(18.0)
                                                    .color(colors.primary),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(t(vicut_text::StrKey::StartAProject)),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(colors.muted_foreground)
                                            .child(t(vicut_text::StrKey::StartProjectHint)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .items_start()
                                            .gap_2()
                                            .child(
                                                Button::new(
                                                    "home-new-project",
                                                    t(vicut_text::StrKey::NewProject),
                                                )
                                                .size(ButtonSize::Default)
                                                .on_click(action(HomeAction::NewProject)),
                                            )
                                            .child(
                                                Button::new(
                                                    "home-open-project",
                                                    t(vicut_text::StrKey::OpenProject),
                                                )
                                                .size(ButtonSize::Default)
                                                .variant(ButtonVariant::Secondary)
                                                .on_click(action(HomeAction::OpenProject)),
                                            )
                                            .when(show_continue, |this| {
                                                this.child(
                                                    Button::new(
                                                        "home-continue",
                                                        t(vicut_text::StrKey::ContinueEditing),
                                                    )
                                                    .size(ButtonSize::Default)
                                                    .variant(ButtonVariant::Ghost)
                                                    .on_click(action(HomeAction::ContinueEditing)),
                                                )
                                                .child(
                                                    Label::new(format!(
                                                        "{}: {}",
                                                        t(vicut_text::StrKey::InProgress),
                                                        self.project_name
                                                    ))
                                                    .muted(),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .w(px(320.0))
                                    .min_w(px(280.0))
                                    .gap_3()
                                    .p_6()
                                    .rounded(radii.xl)
                                    .border_1()
                                    .border_color(colors.border)
                                    .bg(colors.panel)
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(t(vicut_text::StrKey::Recent)),
                                    )
                                    .when(self.recent_projects.is_empty(), |this| {
                                        this.child(
                                            EmptyState::new(t(vicut_text::StrKey::NoRecentProjects))
                                                .icon(Icon::new(IconName::FolderOpen).size(24.0))
                                                .description(t(vicut_text::StrKey::NoRecentHint)),
                                        )
                                    })
                                    .when(!self.recent_projects.is_empty(), |this| {
                                        this.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .children(self.recent_projects.into_iter().enumerate().map(
                                                    |(idx, entry)| {
                                                        let open_path = PathBuf::from(&entry.path);
                                                        let exists = open_path.exists();
                                                        let remove_path = open_path.clone();
                                                        let open_cb = action_handler.clone();
                                                        let remove_cb = action_handler.clone();
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap_2()
                                                            .px_2()
                                                            .py_1p5()
                                                            .rounded(radii.md)
                                                            .border_1()
                                                            .border_color(colors.border)
                                                            .bg(colors.card)
                                                            .hover(move |style| style.bg(colors.panel_elevated))
                                                            .child(
                                                                div()
                                                                    .id(("recent-open", idx))
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .flex()
                                                                    .flex_col()
                                                                    .cursor_pointer()
                                                                    .on_click(move |_event: &ClickEvent, window: &mut Window, cx: &mut App| {
                                                                        open_cb(HomeAction::OpenRecent(open_path.clone()), window, cx);
                                                                    })
                                                                    .child(
                                                                        div()
                                                                            .flex()
                                                                            .items_center()
                                                                            .gap_1p5()
                                                                            .child(
                                                                                div()
                                                                                    .flex_1()
                                                                                    .min_w_0()
                                                                                    .text_xs()
                                                                                    .font_weight(FontWeight::MEDIUM)
                                                                                    .truncate()
                                                                                    .child(entry.name),
                                                                            )
                                                                            .when(!exists, |this| {
                                                                                this.child(
                                                                                    Badge::new(t(vicut_text::StrKey::Missing))
                                                                                        .variant(BadgeVariant::Destructive),
                                                                                )
                                                                            }),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(10.0))
                                                                            .text_color(colors.muted_foreground)
                                                                            .truncate()
                                                                            .child(entry.path),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id(("recent-remove-tip", idx))
                                                                    .tooltip(tooltip(t(vicut_text::StrKey::RemoveRecent)))
                                                                    .child(
                                                                        IconButton::new(
                                                                            ("recent-remove", idx),
                                                                            IconName::Close,
                                                                            t(vicut_text::StrKey::RemoveRecent),
                                                                        )
                                                                        .on_click(move |_event: &ClickEvent, window: &mut Window, cx: &mut App| {
                                                                            remove_cb(HomeAction::RemoveRecent(remove_path.clone()), window, cx);
                                                                        }),
                                                                    ),
                                                            )
                                                    },
                                                )),
                                        )
                                    }),
                            ),
                    )
                    // Quick actions: each card is a real action.
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t(vicut_text::StrKey::QuickActions)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_3()
                                    .child(QuickCard {
                                        id: "home-import",
                                        icon: IconName::Import,
                                        title: t(vicut_text::StrKey::ImportMedia),
                                        description: t(vicut_text::StrKey::ImportMediaHint),
                                        on_click: Box::new(action(HomeAction::ImportMedia)),
                                    })
                                    .child(QuickCard {
                                        id: "home-settings-card",
                                        icon: IconName::Settings,
                                        title: t(vicut_text::StrKey::Settings),
                                        description: t(vicut_text::StrKey::SettingsCardHint),
                                        on_click: Box::new(action(HomeAction::OpenSettings)),
                                    }),
                            ),
                    )
                    .child(div().flex_1())
                    // Footer: the session's last notice (import/probe/open
                    // results stay visible on Home instead of vanishing).
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_size(px(11.0))
                            .text_color(colors.muted_foreground)
                            .child(div().flex_1().min_w_0().truncate().child(self.status)),
                    ),
            )
    }
}
