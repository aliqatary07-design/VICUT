//! App shell: owns the editor entity and hosts the panels. Panels observe
//! the editor and re-render on change; actions (menus/buttons/keys) update
//! the same entity, so every surface edits one shared document.
//!
//! Layout (CapCut-parity shell): 48px top bar (brand, project + dirty dot,
//! undo/redo icon buttons, inspector toggle, Settings, Export CTA — FFmpeg
//! status lives in Settings → Engine, with a dismissible banner only when
//! the engine is actually missing), 4-zone body (left tabs in Browser,
//! center Preview, right tabs in Inspector, bottom Timeline dock with a
//! collapsible header), 24px status bar, toast overlay, and the Settings
//! modal overlay.

use gpui::{AnyElement, Entity, Subscription, Window, div, prelude::*, px};
use vicut_core::MediaTime;

use crate::components::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, IconButton, IconName, Label, MenuItem,
    MenuList, TabStrip, Toast, ToastKind, ToastStack, tooltip,
};
use crate::dialogs;
use crate::editor::EditorState;
use crate::home::{HomeAction, HomeScreen};
use crate::panels::{Browser, Inspector, Preview, TimelinePanel};
use crate::theme::{ActiveTheme, SemanticColors};

/// Which full-window surface the shell shows. The editor entity and every
/// panel entity stay alive while Home is visible, so toggling preserves the
/// document, undo history, playhead, selection, and decode state; the
/// workspace is simply not rendered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Home,
    Editor,
}

pub(crate) struct Shell {
    browser: Entity<Browser>,
    preview: Entity<Preview>,
    inspector: Entity<Inspector>,
    timeline: Entity<TimelinePanel>,
    editor: Entity<EditorState>,
    /// Transient toast queue fed by status changes (capped at four).
    toasts: Vec<Toast>,
    /// Last observed `editor.status`, so only real changes enqueue a toast.
    last_status: String,
    /// Monotonic id source for toasts (stable across dismissals).
    next_toast_id: u64,
    /// Timeline dock collapsed to its header (Shell-local view state; the
    /// timeline height itself stays persisted in `settings.timeline_h`).
    timeline_collapsed: bool,
    /// Active full-window surface (Home launcher vs editor workspace).
    screen: Screen,
    _editor_observer: Subscription,
}

impl Shell {
    pub(crate) fn new(editor: Entity<EditorState>, cx: &mut gpui::Context<Self>) -> Self {
        let last_status = editor.read(cx).status.clone();
        // A session with a project file already open lands in the editor;
        // the boot demo project has no file, so the launcher shows first.
        let screen = if editor.read(cx).file_path.is_some() {
            Screen::Editor
        } else {
            Screen::Home
        };
        let editor_observer = cx.observe(&editor, |this, _, cx| {
            this.editor_status_changed(cx);
        });
        Self {
            browser: cx.new(|cx| Browser::new(editor.clone(), cx)),
            preview: cx.new(|cx| Preview::new(editor.clone(), cx)),
            inspector: cx.new(|cx| Inspector::new(editor.clone(), cx)),
            timeline: cx.new(|cx| TimelinePanel::new(editor.clone(), cx)),
            editor,
            toasts: Vec::new(),
            last_status,
            next_toast_id: 0,
            timeline_collapsed: false,
            screen,
            _editor_observer: editor_observer,
        }
    }

    /// Mirror `editor.status` into the toast queue (when enabled) and
    /// redraw. Runs on every editor notification; only a changed status
    /// enqueues, so playback ticks stay cheap.
    fn editor_status_changed(&mut self, cx: &mut gpui::Context<Self>) {
        let toasts_enabled;
        {
            let editor = self.editor.read(cx);
            toasts_enabled = editor.settings.show_toasts;
            if editor.status != self.last_status {
                self.last_status = editor.status.clone();
                if toasts_enabled {
                    self.next_toast_id = self.next_toast_id.wrapping_add(1);
                    let toast = Toast::new(
                        self.next_toast_id,
                        toast_kind(&editor.status),
                        editor.status.clone(),
                    );
                    self.toasts.push(toast);
                    while self.toasts.len() > 4 {
                        self.toasts.remove(0);
                    }
                }
            }
        }
        if !toasts_enabled {
            self.toasts.clear();
        }
        cx.notify();
    }

    /// Return to the Home surface. The transport stops and transient
    /// workspace overlays close, but the document, history, panels, and
    /// decode state are untouched.
    fn go_home(&mut self, cx: &mut gpui::Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            editor.stop();
            editor.show_palette = false;
            editor.palette_input_focused = false;
            editor.context_menu = None;
            cx.notify();
        });
        self.screen = Screen::Home;
        cx.notify();
    }

    /// Home surface plus its action router. Navigation is Shell-local, so
    /// the processor updates `screen` in place; project, media, and Settings
    /// work goes through the same editor entity the workspace uses.
    fn render_home(&mut self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let (project_name, has_project, dirty, status, locale, recent_projects) = {
            let editor = self.editor.read(cx);
            (
                editor.project.name.clone(),
                editor.file_path.is_some(),
                editor.dirty,
                editor.status.clone(),
                editor.settings.locale(),
                editor.settings.recent_projects.clone(),
            )
        };
        let on_action = cx.processor(|this: &mut Shell, action: HomeAction, _window, cx| {
            match action {
                HomeAction::NewProject => {
                    if this.editor.read(cx).dirty {
                        // Same guard as Open: never discard unsaved work.
                        this.editor.update(cx, |editor, cx| {
                            editor.status =
                                dialogs::unsaved_changes_msg(editor.settings.locale()).to_string();
                            cx.notify();
                        });
                    } else {
                        this.editor.update(cx, |editor, cx| {
                            editor.new_project();
                            cx.notify();
                        });
                        this.screen = Screen::Editor;
                    }
                }
                HomeAction::OpenProject => {
                    if this.editor.read(cx).dirty {
                        // Same guard as New: never discard unsaved work.
                        this.editor.update(cx, |editor, cx| {
                            editor.status =
                                dialogs::unsaved_changes_msg(editor.settings.locale()).to_string();
                            cx.notify();
                        });
                    } else {
                        let shell = cx.entity();
                        dialogs::open_project_dialog_with(this.editor.clone(), cx, move |cx| {
                            let _ = shell.update(cx, |this, cx| {
                                this.screen = Screen::Editor;
                                cx.notify();
                            });
                        });
                    }
                }
                HomeAction::OpenRecent(path) => {
                    if dialogs::open_project_at(this.editor.clone(), path, cx) {
                        this.screen = Screen::Editor;
                    }
                }
                HomeAction::RemoveRecent(path) => {
                    this.editor.update(cx, |editor, cx| {
                        editor.remove_recent_project(&path);
                        cx.notify();
                    });
                }
                HomeAction::ContinueEditing => this.screen = Screen::Editor,
                HomeAction::ImportMedia => {
                    this.screen = Screen::Editor;
                    dialogs::import_media_dialog(this.editor.clone(), cx);
                }
                HomeAction::OpenSettings => {
                    this.editor.update(cx, |editor, cx| {
                        editor.show_settings = true;
                        cx.notify();
                    });
                }
            }
            cx.notify();
        });
        HomeScreen::new(
            project_name,
            has_project,
            dirty,
            status,
            locale,
            recent_projects,
            on_action,
        )
        .into_any_element()
    }
}

/// Missing-media-engine banner (dismissible): sits under the top bar in the
/// editor and above the launcher on Home, so engine setup stays reachable
/// from both screens.
fn ffmpeg_banner(
    editor: Entity<EditorState>,
    colors: SemanticColors,
    locale: vicut_text::Locale,
) -> impl IntoElement {
    let t = |key: vicut_text::StrKey| vicut_text::translate(key, locale);
    let banner_download = editor.clone();
    let banner_settings = editor.clone();
    let banner_dismiss = editor;
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .px_3()
        .py_1()
        .border_b_1()
        .border_color(colors.destructive)
        .bg(colors.card)
        .child(Label::new(t(vicut_text::StrKey::FfmpegNotFound)).muted())
        .child(div().flex_1())
        .child(
            Button::new("banner-download", t(vicut_text::StrKey::DownloadEngine))
                .size(ButtonSize::XSmall)
                .variant(ButtonVariant::Secondary)
                .on_click(move |_, _, cx| {
                    banner_download.update(cx, |e, cx| {
                        e.download_ffmpeg(cx);
                        cx.notify();
                    });
                }),
        )
        .child(
            Button::new("banner-settings", t(vicut_text::StrKey::Settings))
                .size(ButtonSize::XSmall)
                .variant(ButtonVariant::Ghost)
                .on_click(move |_, _, cx| {
                    banner_settings.update(cx, |e, cx| {
                        e.show_settings = true;
                        cx.notify();
                    });
                }),
        )
        .child(
            IconButton::new(
                "banner-dismiss",
                IconName::Close,
                t(vicut_text::StrKey::Dismiss),
            )
            .on_click(move |_, _, cx| {
                banner_dismiss.update(cx, |e, cx| {
                    e.ffmpeg_banner_dismissed = true;
                    cx.notify();
                });
            }),
        )
}

fn cycle_string(current: &str, options: &[&str]) -> String {
    let idx = options.iter().position(|o| *o == current).unwrap_or(0);
    options[(idx + 1) % options.len()].to_string()
}

fn cycle_u32(current: u32, options: &[u32]) -> u32 {
    let idx = options.iter().position(|o| *o == current).unwrap_or(0);
    options[(idx + 1) % options.len()]
}

fn cycle_f32(current: f32, options: &[f32]) -> f32 {
    let idx = options
        .iter()
        .position(|o| (*o - current).abs() < 0.5)
        .unwrap_or(0);
    options[(idx + 1) % options.len()]
}

/// Toast severity for a status message, matched case-insensitively:
/// error-ish words win over warnings, which win over success words.
/// "could not" joins error/failed so save failures never read as success
/// just because they contain "saved".
fn toast_kind(message: &str) -> ToastKind {
    let message = message.to_ascii_lowercase();
    if message.contains("error") || message.contains("failed") || message.contains("could not") {
        ToastKind::Error
    } else if message.contains("warn") {
        ToastKind::Warning
    } else if message.contains("done")
        || message.contains("saved")
        || message.contains("exported")
        || message.contains("complete")
    {
        ToastKind::Success
    } else {
        ToastKind::Info
    }
}

/// One Settings row: label + current value + a "Change" button that steps
/// the value and applies immediately (persist + theme + cache rebuilds).
fn step_row(
    locale: vicut_text::Locale,
    label: impl Into<gpui::SharedString>,
    value: String,
    button_id: (&'static str, usize),
    editor: Entity<EditorState>,
    apply: impl Fn(&mut EditorState) + 'static,
) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_none()
                .w(px(170.0))
                .child(Label::new(label).muted()),
        )
        .child(Label::new(value))
        .child(
            Button::new(
                button_id,
                vicut_text::translate(vicut_text::StrKey::Change, locale),
            )
            .size(ButtonSize::XSmall)
            .variant(ButtonVariant::Secondary)
            .on_click(move |_, _, cx| {
                editor.update(cx, |editor, cx| {
                    apply(editor);
                    editor.apply_settings(cx);
                    cx.notify();
                });
            }),
        )
}

/// Vertical split-pane divider: drag resizes the adjacent pane
/// (`browser_w` / `inspector_w`, persisted on mouse-up).
fn pane_divider(
    editor: Entity<EditorState>,
    kind: crate::editor::PaneKind,
    id: (&'static str, usize),
) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
        .w(px(6.0))
        .h_full()
        .cursor(gpui::CursorStyle::ResizeLeftRight)
        .on_mouse_down(
            gpui::MouseButton::Left,
            move |event: &gpui::MouseDownEvent, _window, cx| {
                if event.click_count >= 2 {
                    editor.update(cx, |e, cx| {
                        match kind {
                            crate::editor::PaneKind::Browser => e.settings.browser_w = 280.0,
                            crate::editor::PaneKind::Inspector => e.settings.inspector_w = 320.0,
                            crate::editor::PaneKind::Timeline => e.settings.timeline_h = 230.0,
                        }
                        let _ = e.settings.save();
                        cx.notify();
                    });
                    return;
                }
                let (x, y): (f32, f32) = (event.position.x.into(), event.position.y.into());
                editor.update(cx, |e, cx| {
                    e.begin_pane_resize(kind, x, y);
                    cx.notify();
                });
            },
        )
}

/// One command-palette row action (dialogs are handled by the shell
/// click closure, which owns the `App`); everything else is an editor
/// method. Closes the palette either way.
fn execute_palette_action(e: &mut EditorState, action: &str) {
    use crate::timeline_state::TimelineTool;
    e.show_palette = false;
    e.palette_input_focused = false;
    match action {
        "play_pause" => e.toggle_play(),
        "undo" => {
            e.undo();
        }
        "redo" => {
            e.redo();
        }
        "split_at_playhead" => {
            if let Err(message) = e.split_at_playhead() {
                e.status = message;
            }
        }
        "delete_selected" => {
            if let Err(message) = e.remove_selected() {
                e.status = message;
            }
        }
        "ripple_delete" => {
            if let Err(message) = e.remove_selected_ripple() {
                e.status = message;
            }
        }
        "duplicate_clip" => {
            if let Err(message) = e.duplicate_selected() {
                e.status = message;
            }
        }
        "zoom_in" => e.timeline.set_zoom(e.timeline.px_per_second * 1.25),
        "zoom_out" => e.timeline.set_zoom(e.timeline.px_per_second / 1.25),
        "add_marker" => e.add_marker_at_playhead(None),
        "next_marker" => e.go_to_next_marker(),
        "prev_marker" => e.go_to_prev_marker(),
        "toggle_snap" => e.timeline.snap = !e.timeline.snap,
        "tool_select" => e.timeline.tool = TimelineTool::Select,
        "tool_razor" => e.timeline.tool = TimelineTool::Razor,
        "tool_ripple" => e.timeline.tool = TimelineTool::Ripple,
        "tool_roll" => e.timeline.tool = TimelineTool::Roll,
        "tool_slip" => e.timeline.tool = TimelineTool::Slip,
        "tool_slide" => e.timeline.tool = TimelineTool::Slide,
        "link_selection" => {
            if let Err(message) = e.link_selected_clips() {
                e.status = message;
            }
        }
        "unlink_selection" => {
            if let Err(message) = e.unlink_selected_clips() {
                e.status = message;
            }
        }
        "toggle_scopes" => {
            e.settings.scopes_enabled = !e.settings.scopes_enabled;
            if !e.settings.save() {
                let message = e.t(vicut_text::StrKey::SettingsSaveFailed).to_string();
                e.status = message;
            }
        }
        "toggle_safe_area" => {
            e.settings.safe_area = !e.settings.safe_area;
            if !e.settings.save() {
                let message = e.t(vicut_text::StrKey::SettingsSaveFailed).to_string();
                e.status = message;
            }
        }
        "open_settings" => e.show_settings = true,
        "trim_left_to_playhead" => {
            if let Err(message) = e.trim_left_to_playhead() {
                e.status = message;
            }
        }
        "trim_right_to_playhead" => {
            if let Err(message) = e.trim_right_to_playhead() {
                e.status = message;
            }
        }
        "select_at_playhead" => {
            if let Err(message) = e.select_clip_at_playhead() {
                e.status = message;
            }
        }
        "toggle_mute_clip" => {
            if let Err(message) = e.toggle_selected_mute() {
                e.status = message;
            }
        }
        "toggle_follow_playhead" => {
            e.settings.follow_playhead = !e.settings.follow_playhead;
            let _ = e.settings.save();
        }
        "zoom_reset" => e
            .timeline
            .set_zoom(crate::timeline_state::DEFAULT_PX_PER_SECOND),
        "zoom_fit" => {
            let seconds = (e.duration_ticks() as f64 / 120_000.0).max(1.0);
            e.timeline.set_zoom(800.0 / seconds);
        }
        "slow_down_clip" => {
            if let Err(message) = e.step_selected_speed(false) {
                e.status = message;
            }
        }
        "speed_up_clip" => {
            if let Err(message) = e.step_selected_speed(true) {
                e.status = message;
            }
        }
        "select_all" => e.select_all_clips(),
        "clear_selection" => e.clear_selection(),
        "nudge_left" => {
            let step = -e.project.fps.ticks_per_frame().max(1);
            if let Err(message) = e.nudge_selected(step) {
                e.status = message;
            }
        }
        "nudge_right" => {
            let step = e.project.fps.ticks_per_frame().max(1);
            if let Err(message) = e.nudge_selected(step) {
                e.status = message;
            }
        }
        "nudge_left_second" => {
            if let Err(message) = e.nudge_selected(-120_000) {
                e.status = message;
            }
        }
        "nudge_right_second" => {
            if let Err(message) = e.nudge_selected(120_000) {
                e.status = message;
            }
        }
        "seek_back_5s" => e.seek_by_seconds(-5),
        "seek_forward_5s" => e.seek_by_seconds(5),
        "toggle_loop" => e.loop_playback = !e.loop_playback,
        "insert_text_title" => {
            if let Err(message) = e.insert_text_preset(crate::editor::TextPresetKind::Title) {
                e.status = message;
            }
        }
        "apply_cross_dissolve" => {
            if let Err(message) =
                e.apply_transition_to_nearest_cut(vicut_core::TransitionType::CrossDissolve)
            {
                e.status = message;
            }
        }
        "reset_transform" => {
            if let Err(message) = e.reset_selected_transform() {
                e.status = message;
            }
        }
        "add_video_track" => {
            if let Err(message) = e.add_overlay_track() {
                e.status = message;
            }
        }
        "add_audio_track" => {
            if let Err(message) = e.add_audio_track() {
                e.status = message;
            }
        }
        "toggle_track_lock" => {
            if let Err(message) = e.toggle_active_track_flag("lock") {
                e.status = message;
            }
        }
        "toggle_track_solo" => {
            if let Err(message) = e.toggle_active_track_flag("solo") {
                e.status = message;
            }
        }
        "toggle_track_visible" => {
            if let Err(message) = e.toggle_active_track_flag("visible") {
                e.status = message;
            }
        }
        "toggle_track_mute" => {
            if let Err(message) = e.toggle_active_track_flag("mute") {
                e.status = message;
            }
        }
        "browser_media" => {
            e.settings.left_rail_open = true;
            e.left_tab = 0;
        }
        "browser_text" => {
            e.settings.left_rail_open = true;
            e.left_tab = 1;
        }
        "browser_transitions" => {
            e.settings.left_rail_open = true;
            e.left_tab = 2;
        }
        "browser_effects" => {
            e.settings.left_rail_open = true;
            e.left_tab = 3;
        }
        "browser_audio" => {
            e.settings.left_rail_open = true;
            e.left_tab = 4;
        }
        "inspector_video" => {
            e.settings.inspector_open = true;
            e.inspector_tab = 0;
        }
        "inspector_audio" => {
            e.settings.inspector_open = true;
            e.inspector_tab = 1;
        }
        "inspector_effects" => {
            e.settings.inspector_open = true;
            e.inspector_tab = 2;
        }
        "inspector_project" => {
            e.settings.inspector_open = true;
            e.inspector_tab = 3;
        }
        "detach_audio" => {
            if let Err(message) = e.detach_audio_from_selected() {
                e.status = message;
            }
        }
        _ => {}
    }
}

/// Palette registry: (localized label, shortcut badge, action id).
/// Badges follow the active shortcut preset where one exists.
fn palette_commands(e: &EditorState) -> Vec<(String, String, &'static str)> {
    let preset = e.settings.shortcut_preset();
    let badge = |action: &str| -> String {
        vicut_core::preset_bindings(preset)
            .into_iter()
            .find(|b| b.action == action)
            .map(|b| b.keys.to_string())
            .unwrap_or_default()
    };
    let t = |key| e.t(key).to_string();
    let raw: Vec<(String, &'static str)> = vec![
        (t(vicut_text::StrKey::Play), "play_pause"),
        (t(vicut_text::StrKey::Undo), "undo"),
        (t(vicut_text::StrKey::Redo), "redo"),
        (t(vicut_text::StrKey::SplitAtPlayhead), "split_at_playhead"),
        (t(vicut_text::StrKey::DeleteSelected), "delete_selected"),
        (t(vicut_text::StrKey::RippleDelete), "ripple_delete"),
        (t(vicut_text::StrKey::DuplicateClip), "duplicate_clip"),
        (t(vicut_text::StrKey::ZoomIn), "zoom_in"),
        (t(vicut_text::StrKey::ZoomOut), "zoom_out"),
        (t(vicut_text::StrKey::AddMarker), "add_marker"),
        (t(vicut_text::StrKey::NextMarker), "next_marker"),
        (t(vicut_text::StrKey::PrevMarker), "prev_marker"),
        (t(vicut_text::StrKey::ToggleSnap), "toggle_snap"),
        (t(vicut_text::StrKey::Save), "save_project"),
        (t(vicut_text::StrKey::Export), "export_mp4"),
        (t(vicut_text::StrKey::ToolSelect), "tool_select"),
        (t(vicut_text::StrKey::ToolRazor), "tool_razor"),
        (t(vicut_text::StrKey::ToolRipple), "tool_ripple"),
        (t(vicut_text::StrKey::ToolRoll), "tool_roll"),
        (t(vicut_text::StrKey::ToolSlip), "tool_slip"),
        (t(vicut_text::StrKey::ToolSlide), "tool_slide"),
        (t(vicut_text::StrKey::LinkClips), "link_selection"),
        (t(vicut_text::StrKey::UnlinkClips), "unlink_selection"),
        (t(vicut_text::StrKey::Scopes), "toggle_scopes"),
        (t(vicut_text::StrKey::SafeArea), "toggle_safe_area"),
        (t(vicut_text::StrKey::Settings), "open_settings"),
        (
            "Trim Start to Playhead".to_string(),
            "trim_left_to_playhead",
        ),
        ("Trim End to Playhead".to_string(), "trim_right_to_playhead"),
        ("Select Clip at Playhead".to_string(), "select_at_playhead"),
        ("Mute / Unmute Clip".to_string(), "toggle_mute_clip"),
        (
            t(vicut_text::StrKey::FollowPlayhead),
            "toggle_follow_playhead",
        ),
        ("Zoom 100%".to_string(), "zoom_reset"),
        (t(vicut_text::StrKey::FitTimeline), "zoom_fit"),
        ("Slow Down Clip".to_string(), "slow_down_clip"),
        ("Speed Up Clip".to_string(), "speed_up_clip"),
        ("Select All Clips".to_string(), "select_all"),
        ("Clear Selection".to_string(), "clear_selection"),
        ("Nudge Clip Left (1 Frame)".to_string(), "nudge_left"),
        ("Nudge Clip Right (1 Frame)".to_string(), "nudge_right"),
        ("Nudge Clip Left (1s)".to_string(), "nudge_left_second"),
        ("Nudge Clip Right (1s)".to_string(), "nudge_right_second"),
        ("Jump Back 5s".to_string(), "seek_back_5s"),
        ("Jump Forward 5s".to_string(), "seek_forward_5s"),
        (t(vicut_text::StrKey::LoopPlayback), "toggle_loop"),
        ("Insert Title Text".to_string(), "insert_text_title"),
        ("Apply Cross Dissolve".to_string(), "apply_cross_dissolve"),
        ("Reset Clip Transform".to_string(), "reset_transform"),
        ("Add Video Track".to_string(), "add_video_track"),
        ("Add Audio Track".to_string(), "add_audio_track"),
        ("Lock / Unlock Track".to_string(), "toggle_track_lock"),
        ("Solo Track".to_string(), "toggle_track_solo"),
        ("Hide / Show Track".to_string(), "toggle_track_visible"),
        ("Mute / Unmute Track".to_string(), "toggle_track_mute"),
        ("Browser: Media".to_string(), "browser_media"),
        ("Browser: Text".to_string(), "browser_text"),
        ("Browser: Transitions".to_string(), "browser_transitions"),
        ("Browser: Effects".to_string(), "browser_effects"),
        ("Browser: Audio".to_string(), "browser_audio"),
        ("Inspector: Video".to_string(), "inspector_video"),
        ("Inspector: Audio".to_string(), "inspector_audio"),
        ("Inspector: Effects".to_string(), "inspector_effects"),
        ("Inspector: Project".to_string(), "inspector_project"),
        ("Detach Audio".to_string(), "detach_audio"),
    ];
    raw.into_iter()
        .map(|(label, action)| (label, badge(action), action))
        .collect()
}

/// Context-menu overlay: a [`MenuList`] whose rows map to editor
/// operations for the right-clicked target. The editor owns the open
/// state and closes the menu on outside clicks; every row closes it
/// after running (matching the previous button-card behavior).
fn context_menu_panel(
    editor: Entity<EditorState>,
    menu: &crate::editor::ContextMenu,
    locale: vicut_text::Locale,
) -> impl IntoElement {
    use crate::editor::ContextMenu;
    let t = |key: vicut_text::StrKey| vicut_text::translate(key, locale);

    /// What the menu was opened on; the row id selects the operation.
    enum Target {
        Clip { track: String, clip: String },
        Track { track: String },
        Preview,
    }

    let (target, items): (Target, Vec<MenuItem>) = match menu {
        ContextMenu::Clip { track, clip } => (
            Target::Clip {
                track: track.clone(),
                clip: clip.clone(),
            },
            vec![
                MenuItem::new("delete", t(vicut_text::StrKey::Delete)).danger(true),
                MenuItem::new("ripple-delete", t(vicut_text::StrKey::RippleDelete)).danger(true),
                MenuItem::new("duplicate", t(vicut_text::StrKey::Duplicate)),
                MenuItem::new("detach-audio", "Detach Audio"),
                MenuItem::new("link", t(vicut_text::StrKey::LinkClips)),
                MenuItem::new("unlink", t(vicut_text::StrKey::UnlinkClips)),
                MenuItem::new("close", t(vicut_text::StrKey::Close)),
            ],
        ),
        ContextMenu::Track { track } => (
            Target::Track {
                track: track.clone(),
            },
            vec![
                MenuItem::new("lock", t(vicut_text::StrKey::LockUnlock)),
                MenuItem::new("mute", t(vicut_text::StrKey::MuteUnmute)),
                MenuItem::new("solo", t(vicut_text::StrKey::Solo)),
                MenuItem::new("hide", t(vicut_text::StrKey::HideShow)),
                MenuItem::new("move-up", t(vicut_text::StrKey::MoveUp)),
                MenuItem::new("move-down", t(vicut_text::StrKey::MoveDown)),
                MenuItem::new("remove", t(vicut_text::StrKey::RemoveTrack)).danger(true),
                MenuItem::new("close", t(vicut_text::StrKey::Close)),
            ],
        ),
        ContextMenu::Preview => (
            Target::Preview,
            vec![
                MenuItem::new("safe-area", t(vicut_text::StrKey::ToggleSafeArea)),
                MenuItem::new("scopes", t(vicut_text::StrKey::ToggleScopes)),
                MenuItem::new("close", t(vicut_text::StrKey::Close)),
            ],
        ),
    };

    div()
        .absolute()
        .bottom(px(36.0))
        .right(px(12.0))
        .w(px(220.0))
        .child(
            MenuList::new("context-menu")
                .items(items)
                .on_select(move |id, _window, cx| {
                    editor.update(cx, |e, cx| {
                        let result = match (&target, id.as_str()) {
                            (Target::Clip { track, clip }, "delete") => e.remove_clip(track, clip),
                            (Target::Clip { track, clip }, "ripple-delete") => {
                                e.ripple_delete_clip(track, clip)
                            }
                            (Target::Clip { clip, .. }, "duplicate") => {
                                e.timeline.select(clip);
                                e.duplicate_selected().map(|_| ())
                            }
                            (Target::Clip { clip, .. }, "detach-audio") => {
                                e.timeline.select(clip);
                                e.detach_audio_from_selected().map(|_| ())
                            }
                            (Target::Clip { .. }, "link") => e.link_selected_clips(),
                            (Target::Clip { .. }, "unlink") => e.unlink_selected_clips(),
                            (Target::Track { track }, "lock") => {
                                let locked =
                                    e.project.tracks.find_track(track).is_some_and(|t| t.locked);
                                e.set_track_flags(track, None, Some(!locked), None, None)
                            }
                            (Target::Track { track }, "mute") => {
                                let muted =
                                    e.project.tracks.find_track(track).is_some_and(|t| t.muted);
                                e.set_track_flags(track, Some(!muted), None, None, None)
                            }
                            (Target::Track { track }, "solo") => {
                                let solo =
                                    e.project.tracks.find_track(track).is_some_and(|t| t.solo);
                                e.set_track_flags(track, None, None, None, Some(!solo))
                            }
                            (Target::Track { track }, "hide") => {
                                let visible = e
                                    .project
                                    .tracks
                                    .find_track(track)
                                    .is_some_and(|t| t.visible);
                                e.set_track_flags(track, None, None, Some(!visible), None)
                            }
                            (Target::Track { track }, "move-up") => e.move_track_by(track, -1),
                            (Target::Track { track }, "move-down") => e.move_track_by(track, 1),
                            (Target::Track { track }, "remove") => e.remove_track(track),
                            (Target::Preview, "safe-area") => {
                                e.settings.safe_area = !e.settings.safe_area;
                                Ok(())
                            }
                            (Target::Preview, "scopes") => {
                                e.settings.scopes_enabled = !e.settings.scopes_enabled;
                                Ok(())
                            }
                            _ => Ok(()),
                        };
                        if let Err(message) = result {
                            e.status = message;
                        }
                        e.context_menu = None;
                        cx.notify();
                    });
                }),
        )
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let on_editor_screen = self.screen == Screen::Editor;
        // The launcher replaces the workspace; the editor entity and every
        // panel entity stay alive untouched, so switching back preserves
        // document, history, and view state.
        let home = (self.screen == Screen::Home).then(|| self.render_home(cx));
        let colors = window.theme().colors;
        let radii = window.theme().radii;
        let editor = self.editor.read(cx);
        let status = editor.status_line();
        let settings = &editor.settings;
        let inspector_open = settings.inspector_open;
        let timeline_collapsed = self.timeline_collapsed;
        let ffmpeg_banner_visible =
            editor.ffmpeg_status.contains("not found") && !editor.ffmpeg_banner_dismissed;
        // Status-bar summary (all reads, no extra editor state).
        let duration = editor
            .project
            .fps
            .timecode(MediaTime::from_ticks(editor.duration_ticks()));
        let fps = if editor.project.fps.denominator > 1 {
            format!(
                "{}/{} fps",
                editor.project.fps.numerator, editor.project.fps.denominator
            )
        } else {
            format!("{} fps", editor.project.fps.numerator)
        };
        let autosave = if settings.autosave_interval_secs == 0 {
            editor.t(vicut_text::StrKey::AutosaveOff).to_string()
        } else {
            format!(
                "{} {}s",
                editor.t(vicut_text::StrKey::Autosave),
                settings.autosave_interval_secs
            )
        };
        // Phase 3 global drag forwarding: scrub/gizmo/pane drags started
        // in panels report every move/up on the root div below (bubble
        // handlers on the full-window element). Window-level listeners
        // cannot be registered here: `window.on_mouse_event` is
        // paint-phase-only in GPUI 0.2.2 and panics from `render`.
        if on_editor_screen && editor.show_palette && !editor.palette_input_focused {
            let focus_editor = self.editor.clone();
            window.on_next_frame(move |window, cx| {
                focus_editor.update(cx, |e, cx| {
                    e.focus_palette_input(window, cx);
                });
            });
        }
        // --- Settings modal body (per tab) ---
        let mut settings_body = div().flex().flex_col().gap_2();
        match editor.settings_tab {
            0 => {
                settings_body = settings_body
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::DefaultFps),
                        format!("{} fps", settings.default_fps),
                        ("settings-step", 0),
                        self.editor.clone(),
                        |e| {
                            e.settings.default_fps =
                                cycle_u32(e.settings.default_fps, &[24, 30, 60]);
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::DefaultResolution),
                        settings.default_resolution.clone(),
                        ("settings-step", 1),
                        self.editor.clone(),
                        |e| {
                            let next = cycle_string(
                                &e.settings.default_resolution,
                                &["1080p", "720p", "1080x1920", "1080x1080"],
                            );
                            e.settings.default_resolution = next;
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::AutosaveInterval),
                        if settings.autosave_interval_secs == 0 {
                            editor.t(vicut_text::StrKey::Off).to_string()
                        } else {
                            format!("{}s", settings.autosave_interval_secs)
                        },
                        ("settings-step", 2),
                        self.editor.clone(),
                        |e| {
                            e.settings.autosave_interval_secs =
                                cycle_u32(e.settings.autosave_interval_secs, &[0, 60, 300]);
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::SnapToEdges),
                        if settings.snap_default {
                            editor.t(vicut_text::StrKey::On).to_string()
                        } else {
                            editor.t(vicut_text::StrKey::Off).to_string()
                        },
                        ("settings-step", 3),
                        self.editor.clone(),
                        |e| {
                            e.settings.snap_default = !e.settings.snap_default;
                            e.timeline.snap = e.settings.snap_default;
                        },
                    ));
            }
            1 => {
                settings_body = settings_body
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::PreviewResolution),
                        settings.preview_resolution.clone(),
                        ("settings-step", 4),
                        self.editor.clone(),
                        |e| {
                            let next = cycle_string(
                                &e.settings.preview_resolution,
                                &["360p", "480p", "720p", "Full"],
                            );
                            e.settings.preview_resolution = next;
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::MediaCache),
                        format!("{} MB", settings.cache_mb),
                        ("settings-step", 5),
                        self.editor.clone(),
                        |e| {
                            e.settings.cache_mb = cycle_u32(e.settings.cache_mb, &[128, 256, 512]);
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::HardwareAcceleration),
                        settings.hw_accel.clone(),
                        ("settings-step", 6),
                        self.editor.clone(),
                        |e| {
                            let next = cycle_string(&e.settings.hw_accel, &["auto", "off"]);
                            e.settings.hw_accel = next;
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::DecodeEngine),
                        settings.decode_engine.clone(),
                        ("settings-step", 9),
                        self.editor.clone(),
                        |e| {
                            let next =
                                cycle_string(&e.settings.decode_engine, &["native", "ffmpeg"]);
                            e.settings.decode_engine = next;
                            e.reset_decode_engine();
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::ProxyDiskCap),
                        format!("{} MB", settings.proxy_disk_cap_mb),
                        ("settings-step", 10),
                        self.editor.clone(),
                        |e| {
                            e.settings.proxy_disk_cap_mb =
                                cycle_u32(e.settings.proxy_disk_cap_mb, &[512, 1024, 2048, 4096]);
                            e.set_proxy_cap_bytes();
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::GpuAcceleration),
                        settings.gpu_accel.clone(),
                        ("settings-step", 11),
                        self.editor.clone(),
                        |e| {
                            e.settings.gpu_accel =
                                cycle_string(&e.settings.gpu_accel, &["auto", "off"]);
                            e.reset_gpu_engine();
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::ExportEncoder),
                        settings.export_encoder.clone(),
                        ("settings-step", 13),
                        self.editor.clone(),
                        |e| {
                            e.settings.export_encoder = cycle_string(
                                &e.settings.export_encoder,
                                &["auto", "libx264", "nvenc", "qsv", "amf"],
                            );
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::Scopes),
                        if settings.scopes_enabled {
                            editor.t(vicut_text::StrKey::On).to_string()
                        } else {
                            editor.t(vicut_text::StrKey::Off).to_string()
                        },
                        ("settings-step", 12),
                        self.editor.clone(),
                        |e| {
                            e.settings.scopes_enabled = !e.settings.scopes_enabled;
                        },
                    ))
                    .child(
                        Label::new(format!(
                            "{}: {}{}",
                            editor.t(vicut_text::StrKey::ActiveDecoder),
                            editor.decode_engine_active,
                            editor
                                .proxy_usage_bytes()
                                .map_or_else(String::new, |bytes| {
                                    format!(
                                        " · {} {} MB",
                                        editor.t(vicut_text::StrKey::ProxyCache),
                                        bytes / 1024 / 1024
                                    )
                                })
                        ))
                        .muted(),
                    )
                    .child(
                        Label::new(format!(
                            "{}: {}",
                            editor.t(vicut_text::StrKey::ActiveGpu),
                            editor.gpu_engine_active
                        ))
                        .muted(),
                    )
                    .child({
                        let (frame_mb, frame_count, audio_chunks) = editor.cache_diagnostics();
                        Label::new(format!(
                            "Preview Cache: {frame_mb} MB ({frame_count} frames) · Audio Cache: {audio_chunks} clips"
                        ))
                        .muted()
                    })
                    .child({
                        let (frames_in, skipped, holds, restarts) =
                            editor.playback_diagnostics();
                        Label::new(format!(
                            "Playback Stream: {frames_in} frames in · {skipped} skipped · {holds} holds · {restarts} restarts"
                        ))
                        .muted()
                    });
            }
            2 => {
                let test_editor = self.editor.clone();
                let clear_editor = self.editor.clone();
                let font_editor = self.editor.clone();
                let download_editor = self.editor.clone();
                settings_body = settings_body
                    .child(Label::new(editor.ffmpeg_status.clone()).muted())
                    .child(
                        Label::new(format!(
                            "{}: {}",
                            editor.t(vicut_text::StrKey::FfmpegOverride),
                            if settings.ffmpeg_path.trim().is_empty() {
                                editor.t(vicut_text::StrKey::AutoDetect).to_string()
                            } else {
                                settings.ffmpeg_path.clone()
                            }
                        ))
                        .muted(),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new(
                                    "settings-ffmpeg-test",
                                    editor.t(vicut_text::StrKey::TestFfmpeg),
                                )
                                .size(ButtonSize::XSmall)
                                .variant(ButtonVariant::Secondary)
                                .on_click(move |_, _, cx| {
                                    test_editor.update(cx, |e, cx| {
                                        e.check_ffmpeg(cx);
                                        cx.notify();
                                    });
                                }),
                            )
                            .child(
                                Button::new(
                                    "settings-ffmpeg-clear",
                                    editor.t(vicut_text::StrKey::ClearOverride),
                                )
                                .size(ButtonSize::XSmall)
                                .variant(ButtonVariant::Ghost)
                                .on_click(move |_, _, cx| {
                                    clear_editor.update(cx, |e, cx| {
                                        e.settings.ffmpeg_path.clear();
                                        e.apply_settings(cx);
                                        cx.notify();
                                    });
                                }),
                            ),
                    )
                    .child(
                        Label::new(format!(
                            "{}: {}",
                            editor.t(vicut_text::StrKey::TextFont),
                            if settings.text_font_path.trim().is_empty() {
                                vicut_media::default_font_path()
                                    .map(|path| path.display().to_string())
                                    .unwrap_or_else(|| {
                                        editor.t(vicut_text::StrKey::NoneFound).to_string()
                                    })
                            } else {
                                settings.text_font_path.clone()
                            }
                        ))
                        .muted(),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new(
                                    "settings-font-clear",
                                    editor.t(vicut_text::StrKey::ClearFontOverride),
                                )
                                .size(ButtonSize::XSmall)
                                .variant(ButtonVariant::Ghost)
                                .on_click(move |_, _, cx| {
                                    font_editor.update(cx, |e, cx| {
                                        e.settings.text_font_path.clear();
                                        e.apply_settings(cx);
                                        cx.notify();
                                    });
                                }),
                            )
                            .child(Label::new(editor.t(vicut_text::StrKey::FontHint)).muted()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new(
                                    "settings-ffmpeg-download",
                                    editor.t(vicut_text::StrKey::DownloadMediaEngine),
                                )
                                .size(ButtonSize::XSmall)
                                .variant(ButtonVariant::Secondary)
                                .on_click(move |_, _, cx| {
                                    download_editor.update(cx, |e, cx| {
                                        e.download_ffmpeg(cx);
                                        cx.notify();
                                    });
                                }),
                            )
                            .child(
                                Label::new(if editor.engine_download_pending {
                                    editor.t(vicut_text::StrKey::Downloading)
                                } else {
                                    editor.t(vicut_text::StrKey::DownloadHint)
                                })
                                .muted(),
                            ),
                    )
                    .child(Label::new(editor.t(vicut_text::StrKey::FfmpegHint)).muted());
            }
            3 => {
                settings_body = settings_body
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::Theme),
                        settings.theme.clone(),
                        ("settings-step", 7),
                        self.editor.clone(),
                        |e| {
                            let next = cycle_string(
                                &e.settings.theme,
                                &["indigo-dark", "ice-light", "auto"],
                            );
                            e.settings.theme = next;
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::UiScale),
                        format!("{:.2}×", settings.ui_scale),
                        ("settings-step", 8),
                        self.editor.clone(),
                        |e| {
                            let cur = (e.settings.ui_scale * 100.0).round() as i32;
                            e.settings.ui_scale = match cur {
                                100 => 1.25,
                                125 => 1.5,
                                _ => 1.0,
                            };
                        },
                    ));
            }
            _ => {
                // Interface tab: language, shortcut preset, safe area,
                // split-pane layout reset, and the CapCut shell view
                // preferences (rail/inspector/browser/timeline/toasts).
                settings_body = settings_body
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::Language),
                        if settings.locale() == vicut_text::Locale::Ar {
                            "العربية (RTL)".to_string()
                        } else {
                            "English".to_string()
                        },
                        ("settings-step", 13),
                        self.editor.clone(),
                        |e| {
                            let next = cycle_string(&e.settings.locale, &["en", "ar"]);
                            e.settings.locale = next;
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::ShortcutPreset),
                        settings.shortcut_preset.clone(),
                        ("settings-step", 14),
                        self.editor.clone(),
                        |e| {
                            let next = cycle_string(
                                &e.settings.shortcut_preset,
                                &["vicut", "premiere", "davinci", "capcut"],
                            );
                            e.settings.shortcut_preset = next;
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        format!("{} (9:16)", editor.t(vicut_text::StrKey::SafeArea)),
                        if settings.safe_area {
                            editor.t(vicut_text::StrKey::On)
                        } else {
                            editor.t(vicut_text::StrKey::Off)
                        }
                        .to_string(),
                        ("settings-step", 15),
                        self.editor.clone(),
                        |e| {
                            e.settings.safe_area = !e.settings.safe_area;
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::PaneLayout),
                        format!(
                            "{}×{}×{}",
                            settings.browser_w.round() as i64,
                            settings.inspector_w.round() as i64,
                            settings.timeline_h.round() as i64
                        ),
                        ("settings-step", 16),
                        self.editor.clone(),
                        |e| {
                            e.settings.browser_w = 280.0;
                            e.settings.inspector_w = 320.0;
                            e.settings.timeline_h = 230.0;
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::InspectorPanel),
                        if settings.inspector_open {
                            editor.t(vicut_text::StrKey::Visible)
                        } else {
                            editor.t(vicut_text::StrKey::Hidden)
                        }
                        .to_string(),
                        ("settings-step", 17),
                        self.editor.clone(),
                        |e| {
                            e.settings.inspector_open = !e.settings.inspector_open;
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::LeftAssetRail),
                        if settings.left_rail_open {
                            editor.t(vicut_text::StrKey::Expanded)
                        } else {
                            editor.t(vicut_text::StrKey::Collapsed)
                        }
                        .to_string(),
                        ("settings-step", 18),
                        self.editor.clone(),
                        |e| {
                            e.settings.left_rail_open = !e.settings.left_rail_open;
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::BrowserView),
                        settings.browser_view.clone(),
                        ("settings-step", 19),
                        self.editor.clone(),
                        |e| {
                            e.settings.browser_view =
                                cycle_string(&e.settings.browser_view, &["grid", "list"]);
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::TrackHeight),
                        format!("{:.0} px", settings.timeline_track_height),
                        ("settings-step", 20),
                        self.editor.clone(),
                        |e| {
                            e.settings.timeline_track_height = cycle_f32(
                                e.settings.timeline_track_height,
                                &[32.0, 40.0, 48.0, 56.0, 64.0, 72.0, 80.0, 96.0],
                            );
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::FollowPlayhead),
                        if settings.follow_playhead {
                            editor.t(vicut_text::StrKey::On)
                        } else {
                            editor.t(vicut_text::StrKey::Off)
                        }
                        .to_string(),
                        ("settings-step", 21),
                        self.editor.clone(),
                        |e| {
                            e.settings.follow_playhead = !e.settings.follow_playhead;
                        },
                    ))
                    .child(step_row(
                        editor.settings.locale(),
                        editor.t(vicut_text::StrKey::Toasts),
                        if settings.show_toasts {
                            editor.t(vicut_text::StrKey::On)
                        } else {
                            editor.t(vicut_text::StrKey::Off)
                        }
                        .to_string(),
                        ("settings-step", 22),
                        self.editor.clone(),
                        |e| {
                            e.settings.show_toasts = !e.settings.show_toasts;
                        },
                    ));
            }
        }

        let undo_editor = self.editor.clone();
        let redo_editor = self.editor.clone();
        let settings_editor = self.editor.clone();
        let inspector_editor = self.editor.clone();
        let export_editor = self.editor.clone();
        let close_editor = self.editor.clone();
        let cancel_editor = self.editor.clone();

        let renaming_project = editor.text_input_focused
            && matches!(
                editor.text_target(),
                crate::editor::TextSubmitTarget::ProjectName
            );

        // Toast dismissal: owned by the Shell (the stack is presentational).
        let dismiss_toast = cx.processor(|this: &mut Shell, id: u64, _window, cx| {
            this.toasts.retain(|toast| toast.id != id);
            cx.notify();
        });

        // Root-level drag forwarding handlers (see `.when` below).
        let root_drag_editor = self.editor.clone();

        div()
            .flex()
            .flex_col()
            .size_full()
            .relative()
            .bg(colors.background)
            .text_color(colors.foreground)
            .on_action(
                cx.listener(|this, _: &crate::ToggleTimelineDock, _window, cx| {
                    this.timeline_collapsed = !this.timeline_collapsed;
                    cx.notify();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::ToggleInspectorPanel, _window, cx| {
                    if this.editor.read(cx).text_input_focused {
                        return;
                    }
                    this.editor.update(cx, |e, cx| {
                        e.settings.inspector_open = !e.settings.inspector_open;
                        if !e.settings.save() {
                            let message = e.t(vicut_text::StrKey::SettingsSaveFailed).to_string();
                            e.status = message;
                        }
                        cx.notify();
                    });
                }),
            )
            .on_action(cx.listener(|this, _: &crate::OpenSettings, _window, cx| {
                if this.editor.read(cx).text_input_focused {
                    return;
                }
                this.editor.update(cx, |e, cx| {
                    e.show_settings = !e.show_settings;
                    cx.notify();
                });
            }))
            .on_action(cx.listener(|this, _: &crate::GoHome, _window, cx| {
                this.go_home(cx);
            }))
            // Global drag forwarding + context-menu dismissal, on the
            // full-window root so every descendant event bubbles/captures
            // through here. (Window-level `on_mouse_event` registration is
            // paint-phase-only and panics when called from `render`.)
            .when(on_editor_screen, |this| {
                let move_editor = root_drag_editor.clone();
                let up_editor = move_editor.clone();
                let up_out_editor = move_editor.clone();
                let down_editor = move_editor.clone();
                this.on_mouse_move(move |event: &gpui::MouseMoveEvent, _window, cx| {
                    let (x, y): (f32, f32) = (event.position.x.into(), event.position.y.into());
                    move_editor.update(cx, |e, _cx| {
                        e.drag_mouse_move(x, y, event.modifiers.shift);
                        _cx.notify();
                    });
                })
                .on_mouse_up(gpui::MouseButton::Left, move |_event, _window, cx| {
                    up_editor.update(cx, |e, cx| e.drag_mouse_up(cx));
                })
                .on_mouse_up_out(gpui::MouseButton::Left, move |_event, _window, cx| {
                    up_out_editor.update(cx, |e, cx| e.drag_mouse_up(cx));
                })
                .capture_any_mouse_down(move |_event, _window, cx| {
                    if down_editor.read(cx).context_menu.is_some() {
                        down_editor.update(cx, |e, cx| {
                            e.context_menu = None;
                            cx.notify();
                        });
                    }
                })
            })
            .when(on_editor_screen, |this| {
                this.child(
                    div()
                        .flex_none()
                        .h(px(48.0))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .border_b_1()
                        .border_color(colors.border)
                        .bg(colors.panel)
                        // Back to the launcher; the workspace state is preserved.
                        .child(
                            div()
                                .id("home-tooltip")
                                .tooltip(tooltip(editor.t(vicut_text::StrKey::Home)))
                                .child(
                                    IconButton::new(
                                        "shell-home",
                                        IconName::Home,
                                        editor.t(vicut_text::StrKey::Home),
                                    )
                                    .on_click(
                                        move |_, window, cx| {
                                            window.dispatch_action(Box::new(crate::GoHome), cx);
                                        },
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    gpui::img("marks/vicut-main-icon.png")
                                        .w(px(24.0))
                                        .h(px(24.0))
                                        .rounded(px(6.0)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .child(div().text_color(colors.foreground).child("VI"))
                                        .child(div().text_color(colors.warning).child("CUT")),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .border_1()
                                        .border_color(colors.warning)
                                        .text_size(px(9.0))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(colors.warning)
                                        .child("PRO"),
                                )
                                .child(
                                    div()
                                        .w(px(6.0))
                                        .h(px(6.0))
                                        .rounded(px(3.0))
                                        .bg(colors.destructive),
                                ),
                        )
                        .child({
                            let rename_editor = self.editor.clone();
                            div()
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    move |_event, window, cx| {
                                        rename_editor.update(cx, |e, cx| {
                                            e.focus_text_input(
                                                &crate::editor::TextSubmitTarget::ProjectName,
                                                window,
                                                cx,
                                            );
                                            cx.notify();
                                        });
                                    },
                                )
                                .child(
                                    div()
                                        .when(renaming_project, |this| {
                                            this.child(
                                                div()
                                                    .w(px(220.0))
                                                    .child(editor.project_name_input()),
                                            )
                                        })
                                        .when(!renaming_project, |this| {
                                            this.child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .px(px(6.0))
                                                    .py(px(2.0))
                                                    .rounded(radii.sm)
                                                    .cursor_pointer()
                                                    .hover(move |style| {
                                                        style.bg(colors.panel_elevated)
                                                    })
                                                    .child(
                                                        Label::new(editor.project.name.clone())
                                                            .muted(),
                                                    )
                                                    .when(editor.dirty, |this| {
                                                        this.child(
                                                            div()
                                                                .flex_none()
                                                                .size(px(6.0))
                                                                .rounded_full()
                                                                .bg(colors.warning),
                                                        )
                                                    }),
                                            )
                                        }),
                                )
                        })
                        .child({
                            let spec_editor = self.editor.clone();
                            div()
                                .id("shell-canvas-spec")
                                .cursor_pointer()
                                .tooltip(tooltip(editor.t(vicut_text::StrKey::ProjectTab)))
                                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                                    spec_editor.update(cx, |e, cx| {
                                        e.settings.inspector_open = true;
                                        e.inspector_tab = 3;
                                        cx.notify();
                                    });
                                })
                                .child(
                                    Badge::new(format!(
                                        "{}×{}",
                                        editor.project.width, editor.project.height
                                    ))
                                    .variant(BadgeVariant::Secondary),
                                )
                        })
                        .child(div().flex_1())
                        .child(
                            div()
                                .id("undo-tooltip")
                                .tooltip(tooltip(format!(
                                    "{} (Ctrl+Z)",
                                    editor.t(vicut_text::StrKey::Undo)
                                )))
                                .child(
                                    IconButton::new(
                                        "shell-undo",
                                        IconName::Undo,
                                        editor.t(vicut_text::StrKey::Undo),
                                    )
                                    .disabled(!editor.can_undo())
                                    .on_click(
                                        move |_, _, cx| {
                                            undo_editor.update(cx, |e, cx| {
                                                e.undo();
                                                cx.notify();
                                            });
                                        },
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .id("redo-tooltip")
                                .tooltip(tooltip(format!(
                                    "{} (Ctrl+Y)",
                                    editor.t(vicut_text::StrKey::Redo)
                                )))
                                .child(
                                    IconButton::new(
                                        "shell-redo",
                                        IconName::Redo,
                                        editor.t(vicut_text::StrKey::Redo),
                                    )
                                    .disabled(!editor.can_redo())
                                    .on_click(
                                        move |_, _, cx| {
                                            redo_editor.update(cx, |e, cx| {
                                                e.redo();
                                                cx.notify();
                                            });
                                        },
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .id("inspector-tooltip")
                                .tooltip(tooltip(if inspector_open {
                                    editor.t(vicut_text::StrKey::HideInspector)
                                } else {
                                    editor.t(vicut_text::StrKey::ShowInspector)
                                }))
                                .child(
                                    IconButton::new(
                                        "shell-inspector",
                                        IconName::List,
                                        editor.t(vicut_text::StrKey::ToggleInspector),
                                    )
                                    .active(inspector_open)
                                    .on_click(
                                        move |_, _, cx| {
                                            inspector_editor.update(cx, |e, cx| {
                                                e.settings.inspector_open =
                                                    !e.settings.inspector_open;
                                                if !e.settings.save() {
                                                    let message = e
                                                        .t(vicut_text::StrKey::SettingsSaveFailed)
                                                        .to_string();
                                                    e.status = message;
                                                }
                                                cx.notify();
                                            });
                                        },
                                    ),
                                ),
                        )
                        .when(editor.export_state.is_some(), |this| {
                            let pct = editor.export_progress_fraction().map_or(0.0, |f| f * 100.0);
                            let frac = (pct / 100.0).clamp(0.0, 1.0) as f32;
                            this.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .w(px(96.0))
                                    .child(
                                        Label::new(format!(
                                            "{} {pct:.0}%",
                                            editor.t(vicut_text::StrKey::Exporting)
                                        ))
                                        .muted(),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(3.0))
                                            .rounded_full()
                                            .bg(colors.muted)
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .h_full()
                                                    .bg(colors.primary)
                                                    .w(gpui::relative(frac)),
                                            ),
                                    ),
                            )
                            .child(
                                Button::new(
                                    "shell-export-cancel",
                                    editor.t(vicut_text::StrKey::Cancel),
                                )
                                .size(ButtonSize::XSmall)
                                .variant(ButtonVariant::Destructive)
                                .on_click(move |_, _, cx| {
                                    cancel_editor.update(cx, |e, cx| {
                                        e.cancel_export();
                                        cx.notify();
                                    });
                                }),
                            )
                        })
                        .child(
                            div()
                                .id("settings-tooltip")
                                .tooltip(tooltip(editor.t(vicut_text::StrKey::Settings)))
                                .child(
                                    IconButton::new(
                                        "shell-settings",
                                        IconName::Settings,
                                        editor.t(vicut_text::StrKey::Settings),
                                    )
                                    .on_click(
                                        move |_, _, cx| {
                                            settings_editor.update(cx, |e, cx| {
                                                e.show_settings = !e.show_settings;
                                                cx.notify();
                                            });
                                        },
                                    ),
                                ),
                        )
                        .child(
                            Button::new("shell-export", editor.t(vicut_text::StrKey::Export))
                                .size(ButtonSize::Small)
                                .on_click(move |_, _, cx| {
                                    dialogs::open_export_modal(export_editor.clone(), cx);
                                }),
                        ),
                )
                .when(ffmpeg_banner_visible, |this| {
                    this.child(ffmpeg_banner(
                        self.editor.clone(),
                        colors,
                        editor.settings.locale(),
                    ))
                })
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .border_b_1()
                        .border_color(colors.border)
                        .child(
                            div()
                                .flex_none()
                                .w(px(editor.settings.browser_w))
                                .flex()
                                .child(self.browser.clone()),
                        )
                        .child(pane_divider(
                            self.editor.clone(),
                            crate::editor::PaneKind::Browser,
                            ("pane-divider", 0),
                        ))
                        .child(self.preview.clone())
                        .when(inspector_open, |this| {
                            this.child(pane_divider(
                                self.editor.clone(),
                                crate::editor::PaneKind::Inspector,
                                ("pane-divider", 1),
                            ))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(editor.settings.inspector_w))
                                    .flex()
                                    .child(self.inspector.clone()),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .h(px(32.0))
                                .px_2()
                                .bg(colors.panel)
                                .child(
                                    div()
                                        .id("timeline-toggle-tooltip")
                                        .tooltip(tooltip(if timeline_collapsed {
                                            editor.t(vicut_text::StrKey::ExpandTimeline)
                                        } else {
                                            editor.t(vicut_text::StrKey::CollapseTimeline)
                                        }))
                                        .child(
                                            IconButton::new(
                                                "timeline-toggle",
                                                if timeline_collapsed {
                                                    IconName::ChevronRight
                                                } else {
                                                    IconName::ChevronDown
                                                },
                                                editor.t(vicut_text::StrKey::ToggleTimeline),
                                            )
                                            .size(12.0)
                                            .on_click(
                                                move |_, window, cx| {
                                                    window.dispatch_action(
                                                        Box::new(crate::ToggleTimelineDock),
                                                        cx,
                                                    );
                                                },
                                            ),
                                        ),
                                )
                                .child(Label::new(editor.t(vicut_text::StrKey::Timeline)).muted())
                                .child(div().flex_1())
                                .child(
                                    Label::new(if timeline_collapsed {
                                        editor.t(vicut_text::StrKey::Hidden).to_string()
                                    } else {
                                        format!("{:.0} px", editor.settings.timeline_h)
                                    })
                                    .muted(),
                                ),
                        )
                        .when(!timeline_collapsed, |this| {
                            this.child(self.timeline.clone())
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .border_t_1()
                        .border_color(colors.border)
                        .bg(colors.panel)
                        .text_color(colors.muted_foreground)
                        .text_size(px(11.0))
                        .child(div().flex_1().min_w_0().truncate().child(status))
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap_2()
                                .when(!editor.timeline.selection.is_empty(), |this| {
                                    this.child(
                                        Badge::new(format!(
                                            "{} sel",
                                            editor.timeline.selection.len()
                                        ))
                                        .variant(BadgeVariant::Outline),
                                    )
                                    .child("·")
                                })
                                .child(duration)
                                .child("·")
                                .child(format!(
                                    "{}×{} · {}",
                                    editor.project.width, editor.project.height, fps
                                ))
                                .child("·")
                                .child(autosave)
                                .child("·")
                                .child("Space · S · Ctrl+K"),
                        ),
                )
            })
            .when(!on_editor_screen && ffmpeg_banner_visible, |this| {
                this.child(ffmpeg_banner(
                    self.editor.clone(),
                    colors,
                    editor.settings.locale(),
                ))
            })
            .when_some(home, |this, home| this.child(home))
            .when(true, |this| match &editor.context_menu {
                Some(menu) => this.child(context_menu_panel(
                    self.editor.clone(),
                    menu,
                    editor.settings.locale(),
                )),
                None => this,
            })
            .when(editor.show_palette, |this| {
                let commands = palette_commands(editor);
                let query = editor.palette_query(cx);
                let labels: Vec<&str> = commands
                    .iter()
                    .map(|(label, _, _)| label.as_str())
                    .collect();
                let ranked = vicut_core::fuzzy_filter(&query, &labels);
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(colors.overlay_scrim)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .w(px(560.0))
                                .p_4()
                                .rounded(radii.md)
                                .border_1()
                                .border_color(colors.border)
                                .bg(colors.popover)
                                .text_color(colors.popover_foreground)
                                .child(
                                    Label::new(editor.t(vicut_text::StrKey::SearchCommands))
                                        .muted(),
                                )
                                .child(
                                    div()
                                        .on_mouse_down(gpui::MouseButton::Left, {
                                            let focus_editor = self.editor.clone();
                                            move |_event, window, cx| {
                                                focus_editor.update(cx, |e, cx| {
                                                    e.focus_palette_input(window, cx);
                                                });
                                            }
                                        })
                                        .child(editor.palette_input()),
                                )
                                .child(div().flex().flex_col().gap_1().children(
                                    ranked.iter().take(12).map(|(label, _score)| {
                                        let action = commands
                                            .iter()
                                            .find(|(l, _, _)| l == label)
                                            .map(|(_, _, a)| *a)
                                            .unwrap_or("");
                                        let badge = commands
                                            .iter()
                                            .find(|(l, _, _)| l == label)
                                            .map(|(_, b, _)| b.clone())
                                            .unwrap_or_default();
                                        let row_editor = self.editor.clone();
                                        div()
                                            .flex()
                                            .flex_none()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                Button::new(
                                                    gpui::SharedString::from(format!(
                                                        "palette-{action}"
                                                    )),
                                                    label.to_string(),
                                                )
                                                .size(ButtonSize::Small)
                                                .variant(ButtonVariant::Secondary)
                                                .on_click(move |_, _, cx| match action {
                                                    "save_project" => {
                                                        dialogs::save_project_dialog(
                                                            row_editor.clone(),
                                                            false,
                                                            cx,
                                                        );
                                                    }
                                                    "export_mp4" => {
                                                        dialogs::open_export_modal(
                                                            row_editor.clone(),
                                                            cx,
                                                        );
                                                    }
                                                    _ => {
                                                        row_editor.update(cx, |e, cx| {
                                                            execute_palette_action(e, action);
                                                            cx.notify();
                                                        });
                                                    }
                                                }),
                                            )
                                            .child(crate::components::Badge::new(badge).variant(
                                                crate::components::BadgeVariant::Secondary,
                                            ))
                                            .into_any_element()
                                    }),
                                ))
                                .child(
                                    Label::new(if ranked.is_empty() {
                                        editor.t(vicut_text::StrKey::NoResults)
                                    } else {
                                        ""
                                    })
                                    .muted(),
                                ),
                        ),
                )
            })
            .when(editor.show_settings, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(colors.overlay_scrim)
                        // A modal scrim must own the pointer: clicks outside
                        // the card never reach the surface behind it.
                        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                            window.prevent_default()
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .w(px(560.0))
                                .p_4()
                                .rounded(radii.md)
                                .border_1()
                                .border_color(colors.border)
                                .bg(colors.popover)
                                .text_color(colors.popover_foreground)
                                .child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .gap_2()
                                        .child(Label::new(editor.t(vicut_text::StrKey::Settings)))
                                        .child(div().flex_1())
                                        .child(
                                            IconButton::new(
                                                "settings-close",
                                                IconName::Close,
                                                editor.t(vicut_text::StrKey::CloseSettings),
                                            )
                                            .on_click(
                                                move |_, _, cx| {
                                                    close_editor.update(cx, |e, cx| {
                                                        e.show_settings = false;
                                                        cx.notify();
                                                    });
                                                },
                                            ),
                                        ),
                                )
                                .child(
                                    TabStrip::new(
                                        "settings-tabs",
                                        [
                                            editor.t(vicut_text::StrKey::General),
                                            editor.t(vicut_text::StrKey::Performance),
                                            editor.t(vicut_text::StrKey::Engine),
                                            editor.t(vicut_text::StrKey::Appearance),
                                            editor.t(vicut_text::StrKey::Interface),
                                        ],
                                        editor.settings_tab,
                                    )
                                    .on_select({
                                        let tab_editor = self.editor.clone();
                                        move |tab, _, cx| {
                                            tab_editor.update(cx, |e, cx| {
                                                e.settings_tab = tab;
                                                cx.notify();
                                            });
                                        }
                                    }),
                                )
                                .child(
                                    div()
                                        .id("settings-body-scroll")
                                        .max_h(px(360.0))
                                        .overflow_y_scroll()
                                        .child(settings_body),
                                ),
                        ),
                )
            })
            .when(editor.show_export_modal, |this| {
                this.child(dialogs::ExportModal::new(self.editor.clone()))
            })
            .when(!self.toasts.is_empty() && settings.show_toasts, |this| {
                this.child(
                    // Anchor the stack above the 24px status bar.
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .bottom(px(24.0))
                        .child(
                            ToastStack::new()
                                .toasts(self.toasts.clone())
                                .on_dismiss(dismiss_toast),
                        ),
                )
            })
    }
}
