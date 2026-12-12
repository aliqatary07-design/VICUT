//! App shell: owns the editor entity and hosts the panels. Panels observe
//! the editor and re-render on change; actions (menus/buttons/keys) update
//! the same entity, so every surface edits one shared document.
//!
//! Layout (Milestone 2 — Indigo & Ice-White): 44px top header (brand,
//! project + dirty dot, undo/redo, Settings, Export CTA — FFmpeg status
//! lives in Settings → Engine, with a dismissible banner only when the
//! engine is actually missing), 4-zone body (left tabs in Browser, center
//! Preview, right tabs in Inspector, bottom Timeline), status bar, and
//! the Settings modal overlay.

use gpui::{Entity, Subscription, Window, div, prelude::*, px, relative};

use crate::components::{Button, ButtonSize, ButtonVariant, Label};
use crate::dialogs;
use crate::editor::EditorState;
use crate::panels::{Browser, Inspector, Preview, TimelinePanel};
use crate::theme::ActiveTheme;

pub(crate) struct Shell {
    browser: Entity<Browser>,
    preview: Entity<Preview>,
    inspector: Entity<Inspector>,
    timeline: Entity<TimelinePanel>,
    editor: Entity<EditorState>,
    _editor_observer: Subscription,
}

impl Shell {
    pub(crate) fn new(editor: Entity<EditorState>, cx: &mut gpui::Context<Self>) -> Self {
        let editor_observer = cx.observe(&editor, |this, _, cx| {
            this.editor_status_changed(cx);
        });
        Self {
            browser: cx.new(|cx| Browser::new(editor.clone(), cx)),
            preview: cx.new(|cx| Preview::new(editor.clone(), cx)),
            inspector: cx.new(|cx| Inspector::new(editor.clone(), cx)),
            timeline: cx.new(|cx| TimelinePanel::new(editor.clone(), cx)),
            editor,
            _editor_observer: editor_observer,
        }
    }

    fn editor_status_changed(&mut self, cx: &mut gpui::Context<Self>) {
        cx.notify();
    }
}

fn cycle_string(current: &str, options: &[&str]) -> String {
    let idx = options.iter().position(|o| *o == current).unwrap_or(0);
    options[(idx + 1) % options.len()].to_string()
}

fn cycle_u32(current: u32, options: &[u32]) -> u32 {
    let idx = options.iter().position(|o| *o == current).unwrap_or(0);
    options[(idx + 1) % options.len()]
}

/// One Settings row: label + current value + a "Change" button that steps
/// the value and applies immediately (persist + theme + cache rebuilds).
fn step_row(
    label: &'static str,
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
            Button::new(button_id, "Change")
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
                e.status = "Settings could not be saved to disk.".to_string();
            }
        }
        "toggle_safe_area" => {
            e.settings.safe_area = !e.settings.safe_area;
            if !e.settings.save() {
                e.status = "Settings could not be saved to disk.".to_string();
            }
        }
        "open_settings" => e.show_settings = true,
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
    ];
    raw.into_iter()
        .map(|(label, action)| (label, badge(action), action))
        .collect()
}

/// One context-menu row: runs `then`, surfaces errors, closes the menu.
fn ctx_button(
    id: (&'static str, usize),
    label: String,
    editor: Entity<EditorState>,
    then: impl Fn(&mut EditorState) -> Result<(), String> + 'static,
) -> Button {
    Button::new(id, label)
        .size(ButtonSize::Small)
        .variant(ButtonVariant::Secondary)
        .on_click(move |_, _, cx| {
            editor.update(cx, |e, cx| {
                if let Err(message) = then(e) {
                    e.status = message;
                }
                e.context_menu = None;
                cx.notify();
            });
        })
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let colors = window.theme().colors;
        let editor = self.editor.read(_cx);
        let status = editor.status_line();
        let settings = &editor.settings;
        // Phase 3 global drag forwarding: scrub/gizmo/pane drags started
        // in panels report every move/up here (registered each render —
        // GPUI clears window listeners after the next frame). Capture
        // phase also dismisses the context menu on outside clicks.
        {
            let drag_editor = self.editor.clone();
            window.on_mouse_event(move |event: &gpui::MouseMoveEvent, _phase, _window, cx| {
                let (x, y): (f32, f32) = (event.position.x.into(), event.position.y.into());
                drag_editor.update(cx, |e, _cx| e.drag_mouse_move(x, y, event.modifiers.shift));
            });
            let up_editor = self.editor.clone();
            window.on_mouse_event(move |_event: &gpui::MouseUpEvent, _phase, _window, cx| {
                up_editor.update(cx, |e, cx| e.drag_mouse_up(cx));
            });
            let click_editor = self.editor.clone();
            window.on_mouse_event(move |_event: &gpui::MouseDownEvent, phase, _window, cx| {
                if phase == gpui::DispatchPhase::Capture
                    && click_editor.read(cx).context_menu.is_some()
                {
                    click_editor.update(cx, |e, cx| {
                        e.context_menu = None;
                        cx.notify();
                    });
                }
            });
            if editor.show_palette && !editor.palette_input_focused {
                let focus_editor = self.editor.clone();
                window.on_next_frame(move |window, cx| {
                    focus_editor.update(cx, |e, cx| {
                        e.focus_palette_input(window, cx);
                    });
                });
            }
        }
        let mut dim = colors.muted_foreground;
        dim.a = 0.45;

        // --- Settings modal body (per tab) ---
        let mut settings_body = div().flex().flex_col().gap_2();
        match editor.settings_tab {
            0 => {
                settings_body = settings_body
                    .child(step_row(
                        "Default FPS",
                        format!("{} fps", settings.default_fps),
                        ("settings-step", 0),
                        self.editor.clone(),
                        |e| {
                            e.settings.default_fps =
                                cycle_u32(e.settings.default_fps, &[24, 30, 60]);
                        },
                    ))
                    .child(step_row(
                        "Default resolution",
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
                        "Autosave interval",
                        if settings.autosave_interval_secs == 0 {
                            "Off".to_string()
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
                        "Snap to edits/edges",
                        if settings.snap_default {
                            "On".to_string()
                        } else {
                            "Off".to_string()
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
                        "Preview resolution",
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
                        "Media cache",
                        format!("{} MB", settings.cache_mb),
                        ("settings-step", 5),
                        self.editor.clone(),
                        |e| {
                            e.settings.cache_mb = cycle_u32(e.settings.cache_mb, &[128, 256, 512]);
                        },
                    ))
                    .child(step_row(
                        "Hardware acceleration",
                        settings.hw_accel.clone(),
                        ("settings-step", 6),
                        self.editor.clone(),
                        |e| {
                            let next = cycle_string(&e.settings.hw_accel, &["auto", "off"]);
                            e.settings.hw_accel = next;
                        },
                    ))
                    .child(step_row(
                        "Decode engine",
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
                        "Proxy disk cap",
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
                        "GPU acceleration",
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
                        "Scopes",
                        if settings.scopes_enabled {
                            "on".to_string()
                        } else {
                            "off".to_string()
                        },
                        ("settings-step", 12),
                        self.editor.clone(),
                        |e| {
                            e.settings.scopes_enabled = !e.settings.scopes_enabled;
                        },
                    ))
                    .child(
                        Label::new(format!(
                            "Active decoder: {}{}",
                            editor.decode_engine_active,
                            editor
                                .proxy_usage_bytes()
                                .map_or_else(String::new, |bytes| {
                                    format!(" · Proxy cache {} MB", bytes / 1024 / 1024)
                                })
                        ))
                        .muted(),
                    )
                    .child(Label::new(format!("Active GPU: {}", editor.gpu_engine_active)).muted());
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
                            "FFmpeg override: {}",
                            if settings.ffmpeg_path.trim().is_empty() {
                                "(auto-detect)".to_string()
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
                                Button::new("settings-ffmpeg-test", "Test FFmpeg")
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
                                Button::new("settings-ffmpeg-clear", "Clear override")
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
                            "Text font: {}",
                            if settings.text_font_path.trim().is_empty() {
                                vicut_media::default_font_path()
                                    .map(|path| path.display().to_string())
                                    .unwrap_or_else(|| "(none found)".to_string())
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
                                Button::new("settings-font-clear", "Clear font override")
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
                            .child(
                                Label::new(
                                    "Used by drawtext export for text clips; set text_font_path in settings.json to override.",
                                )
                                .muted(),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("settings-ffmpeg-download", "Download Media Engine")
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
                                    "Downloading…"
                                } else {
                                    "One-time download to %LOCALAPPDATA%\\VICUT\\bin (slim builds)."
                                })
                                .muted(),
                            ),
                    )
                    .child(
                        Label::new(
                            "Place ffmpeg.exe beside VICUT.exe, set VICUT_FFMPEG, or use tools/ffmpeg/ in dev.",
                        )
                        .muted(),
                    );
            }
            3 => {
                settings_body = settings_body
                    .child(step_row(
                        "Theme",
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
                        "UI scale",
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
                // Interface tab (Phase 3): language, shortcut preset,
                // safe area, split-pane layout reset.
                settings_body = settings_body
                    .child(step_row(
                        "Language",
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
                        "Shortcut preset",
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
                        "Safe area (9:16)",
                        if settings.safe_area { "On" } else { "Off" }.to_string(),
                        ("settings-step", 15),
                        self.editor.clone(),
                        |e| {
                            e.settings.safe_area = !e.settings.safe_area;
                        },
                    ))
                    .child(step_row(
                        "Pane layout",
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
                    ));
            }
        }

        let undo_editor = self.editor.clone();
        let redo_editor = self.editor.clone();
        let settings_editor = self.editor.clone();
        let export_editor = self.editor.clone();
        let close_editor = self.editor.clone();
        let cancel_editor = self.editor.clone();

        let renaming_project = editor.text_input_focused
            && matches!(
                editor.text_target(),
                crate::editor::TextSubmitTarget::ProjectName
            );

        div()
            .flex()
            .flex_col()
            .size_full()
            .relative()
            .bg(colors.background)
            .text_color(colors.foreground)
            .child(
                div()
                    .flex_none()
                    .h(px(44.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .border_b_1()
                    .border_color(colors.border)
                    .bg(colors.card)
                    .child(Label::new("VICUT"))
                    .child({
                        let rename_editor = self.editor.clone();
                        div()
                            .on_mouse_down(gpui::MouseButton::Left, move |_event, window, cx| {
                                rename_editor.update(cx, |e, cx| {
                                    e.focus_text_input(
                                        &crate::editor::TextSubmitTarget::ProjectName,
                                        window,
                                        cx,
                                    );
                                    cx.notify();
                                });
                            })
                            .child(
                                div()
                                    .when(renaming_project, |this| {
                                        this.child(
                                            div().w(px(220.0)).child(editor.project_name_input()),
                                        )
                                    })
                                    .when(!renaming_project, |this| {
                                        this.child(
                                            Label::new(format!(
                                                "{}{}",
                                                editor.project.name,
                                                if editor.dirty { " ●" } else { "" }
                                            ))
                                            .muted(),
                                        )
                                    }),
                            )
                    })
                    .child(div().flex_1())
                    .child(
                        Button::new("shell-undo", "Undo")
                            .size(ButtonSize::XSmall)
                            .variant(ButtonVariant::Secondary)
                            .disabled(!editor.can_undo())
                            .on_click(move |_, _, cx| {
                                undo_editor.update(cx, |e, cx| {
                                    e.undo();
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        Button::new("shell-redo", "Redo")
                            .size(ButtonSize::XSmall)
                            .variant(ButtonVariant::Secondary)
                            .disabled(!editor.can_redo())
                            .on_click(move |_, _, cx| {
                                redo_editor.update(cx, |e, cx| {
                                    e.redo();
                                    cx.notify();
                                });
                            }),
                    )
                    .when(editor.export_state.is_some(), |this| {
                        let pct = editor.export_progress_fraction().map_or(0.0, |f| f * 100.0);
                        this.child(Label::new(format!("Exporting {pct:.0}%")).muted())
                            .child(
                                Button::new("shell-export-cancel", "Cancel")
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
                        Button::new("shell-settings", editor.t(vicut_text::StrKey::Settings))
                            .size(ButtonSize::XSmall)
                            .variant(ButtonVariant::Secondary)
                            .on_click(move |_, _, cx| {
                                settings_editor.update(cx, |e, cx| {
                                    e.show_settings = !e.show_settings;
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        Button::new("shell-export", "Export…")
                            .size(ButtonSize::XSmall)
                            .on_click(move |_, _, cx| {
                                dialogs::open_export_modal(export_editor.clone(), cx);
                            }),
                    ),
            )
            .when(
                editor.ffmpeg_status.contains("not found") && !editor.ffmpeg_banner_dismissed,
                |this| {
                    let banner_download = self.editor.clone();
                    let banner_settings = self.editor.clone();
                    let banner_dismiss = self.editor.clone();
                    this.child(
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
                            .child(
                                Label::new(
                                    "FFmpeg media engine not found — import and export need it.",
                                )
                                .muted(),
                            )
                            .child(div().flex_1())
                            .child(
                                Button::new("banner-download", "Download Engine")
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
                                Button::new("banner-settings", "Settings")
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
                                Button::new("banner-dismiss", "✕")
                                    .size(ButtonSize::XSmall)
                                    .variant(ButtonVariant::Ghost)
                                    .on_click(move |_, _, cx| {
                                        banner_dismiss.update(cx, |e, cx| {
                                            e.ffmpeg_banner_dismissed = true;
                                            cx.notify();
                                        });
                                    }),
                            ),
                    )
                },
            )
            .child(
                div()
                    .flex()
                    .h_2_3()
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
                    .child(pane_divider(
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
                    ),
            )
            .child(self.timeline.clone())
            .child(
                div()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(colors.border)
                    .bg(colors.muted)
                    .text_color(colors.muted_foreground)
                    .text_xs()
                    .child(status),
            )
            .when(true, |this| match &editor.context_menu {
                Some(menu) => {
                    let mut panel = div()
                        .absolute()
                        .bottom(px(44.0))
                        .right(px(12.0))
                        .w(px(220.0))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.card)
                        .text_color(colors.card_foreground);
                    let ced = self.editor.clone();
                    match menu {
                        crate::editor::ContextMenu::Clip { track, clip } => {
                            let track = track.clone();
                            let clip = clip.clone();
                            panel = panel
                                .child(ctx_button(
                                    ("ctx-menu", 0),
                                    "Delete".to_string(),
                                    ced.clone(),
                                    {
                                        let track = track.clone();
                                        let clip = clip.clone();
                                        move |e| e.remove_clip(&track, &clip)
                                    },
                                ))
                                .child(ctx_button(
                                    ("ctx-menu", 1),
                                    "Ripple Delete".to_string(),
                                    ced.clone(),
                                    {
                                        let track = track.clone();
                                        let clip = clip.clone();
                                        move |e| e.ripple_delete_clip(&track, &clip)
                                    },
                                ))
                                .child(ctx_button(
                                    ("ctx-menu", 2),
                                    "Duplicate".to_string(),
                                    ced.clone(),
                                    {
                                        let track = track.clone();
                                        let clip = clip.clone();
                                        move |e| {
                                            e.timeline.select(&clip);
                                            let _ = track;
                                            e.duplicate_selected().map(|_| ())
                                        }
                                    },
                                ))
                                .child(ctx_button(
                                    ("ctx-menu", 3),
                                    "Link Selection".to_string(),
                                    ced.clone(),
                                    move |e| e.link_selected_clips(),
                                ))
                                .child(ctx_button(
                                    ("ctx-menu", 4),
                                    "Unlink Selection".to_string(),
                                    ced.clone(),
                                    move |e| e.unlink_selected_clips(),
                                ));
                        }
                        crate::editor::ContextMenu::Track { track } => {
                            let track = track.clone();
                            let t1 = track.clone();
                            let t2 = track.clone();
                            let t3 = track.clone();
                            let t4 = track.clone();
                            let t5 = track.clone();
                            let t6 = track.clone();
                            let t7 = track.clone();
                            panel = panel
                                .child(ctx_button(
                                    ("ctx-menu", 0),
                                    "Lock / Unlock".to_string(),
                                    ced.clone(),
                                    move |e| {
                                        let locked = e
                                            .project
                                            .tracks
                                            .find_track(&t1)
                                            .is_some_and(|t| t.locked);
                                        e.set_track_flags(&t1, None, Some(!locked), None, None)
                                    },
                                ))
                                .child(ctx_button(
                                    ("ctx-menu", 1),
                                    "Mute / Unmute".to_string(),
                                    ced.clone(),
                                    move |e| {
                                        let muted = e
                                            .project
                                            .tracks
                                            .find_track(&t2)
                                            .is_some_and(|t| t.muted);
                                        e.set_track_flags(&t2, Some(!muted), None, None, None)
                                    },
                                ))
                                .child(ctx_button(
                                    ("ctx-menu", 2),
                                    "Solo".to_string(),
                                    ced.clone(),
                                    move |e| {
                                        let solo = e
                                            .project
                                            .tracks
                                            .find_track(&t3)
                                            .is_some_and(|t| t.solo);
                                        e.set_track_flags(&t3, None, None, None, Some(!solo))
                                    },
                                ))
                                .child(ctx_button(
                                    ("ctx-menu", 3),
                                    "Hide / Show".to_string(),
                                    ced.clone(),
                                    move |e| {
                                        let visible = e
                                            .project
                                            .tracks
                                            .find_track(&t4)
                                            .is_some_and(|t| t.visible);
                                        e.set_track_flags(&t4, None, None, Some(!visible), None)
                                    },
                                ))
                                .child(ctx_button(
                                    ("ctx-menu", 4),
                                    "Move Up".to_string(),
                                    ced.clone(),
                                    move |e| e.move_track_by(&t5, -1),
                                ))
                                .child(ctx_button(
                                    ("ctx-menu", 5),
                                    "Move Down".to_string(),
                                    ced.clone(),
                                    move |e| e.move_track_by(&t6, 1),
                                ))
                                .child(ctx_button(
                                    ("ctx-menu", 6),
                                    "Remove Track".to_string(),
                                    ced.clone(),
                                    move |e| e.remove_track(&t7),
                                ));
                        }
                        crate::editor::ContextMenu::Preview => {
                            panel = panel
                                .child(ctx_button(
                                    ("ctx-menu", 0),
                                    "Toggle Safe Area".to_string(),
                                    ced.clone(),
                                    move |e| {
                                        e.settings.safe_area = !e.settings.safe_area;
                                        Ok(())
                                    },
                                ))
                                .child(ctx_button(
                                    ("ctx-menu", 1),
                                    "Toggle Scopes".to_string(),
                                    ced.clone(),
                                    move |e| {
                                        e.settings.scopes_enabled = !e.settings.scopes_enabled;
                                        Ok(())
                                    },
                                ));
                        }
                    }
                    panel = panel.child(ctx_button(
                        ("ctx-menu", 9),
                        "Close".to_string(),
                        ced.clone(),
                        move |e| {
                            e.context_menu = None;
                            Ok(())
                        },
                    ));
                    this.child(panel)
                }
                None => this,
            })
            .when(editor.show_palette, |this| {
                let commands = palette_commands(editor);
                let query = editor.palette_query(_cx);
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
                        .bg(dim)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .w(px(560.0))
                                .p_4()
                                .rounded(px(8.0))
                                .border_1()
                                .border_color(colors.border)
                                .bg(colors.card)
                                .text_color(colors.card_foreground)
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
                        .bg(dim)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .w(px(560.0))
                                .p_4()
                                .rounded(px(8.0))
                                .border_1()
                                .border_color(colors.border)
                                .bg(colors.card)
                                .text_color(colors.card_foreground)
                                .child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .gap_2()
                                        .child(Label::new("Settings"))
                                        .child(div().flex_1())
                                        .child(
                                            Button::new("settings-close", "✕")
                                                .size(ButtonSize::XSmall)
                                                .variant(ButtonVariant::Ghost)
                                                .on_click(move |_, _, cx| {
                                                    close_editor.update(cx, |e, cx| {
                                                        e.show_settings = false;
                                                        cx.notify();
                                                    });
                                                }),
                                        ),
                                )
                                .child(
                                    div().flex().flex_none().items_center().gap_1().children(
                                        [
                                            "General",
                                            "Performance",
                                            "Engine",
                                            "Appearance",
                                            "Interface",
                                        ]
                                        .into_iter()
                                        .enumerate()
                                        .map(
                                            |(tab, label)| {
                                                let tab_editor = self.editor.clone();
                                                let active = editor.settings_tab == tab;
                                                Button::new(("settings-tab", tab), label)
                                                    .size(ButtonSize::XSmall)
                                                    .variant(if active {
                                                        ButtonVariant::Default
                                                    } else {
                                                        ButtonVariant::Secondary
                                                    })
                                                    .on_click(move |_, _, cx| {
                                                        tab_editor.update(cx, |e, cx| {
                                                            e.settings_tab = tab;
                                                            cx.notify();
                                                        });
                                                    })
                                                    .into_any_element()
                                            },
                                        ),
                                    ),
                                )
                                .child(settings_body),
                        ),
                )
            })
            .when(editor.show_export_modal, |this| {
                let header_close_editor = self.editor.clone();
                let done_close_editor = self.editor.clone();
                let failed_close_editor = self.editor.clone();
                let idle_close_editor = self.editor.clone();
                let cancel_run_editor = self.editor.clone();
                let change_path_editor = self.editor.clone();
                let start_editor = self.editor.clone();
                let open_folder_editor = self.editor.clone();
                let exporting = editor.export_state.is_some();
                let pct = editor.export_progress_fraction().map_or(0.0, |f| f * 100.0);
                let base_settings = vicut_media::ExportSettings {
                    width: editor.project.width,
                    height: editor.project.height,
                    fps_num: editor.project.fps.numerator,
                    fps_den: editor.project.fps.denominator.max(1),
                    ..vicut_media::ExportSettings::default()
                };
                let effective = editor.export_preset.apply(base_settings);
                let body = if exporting {
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(Label::new(format!("Exporting… {pct:.0}%")))
                        .child(
                            div()
                                .flex_none()
                                .h(px(6.0))
                                .rounded_full()
                                .bg(colors.muted)
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .bg(colors.primary)
                                        .w(relative((pct / 100.0) as f32)),
                                ),
                        )
                        .child(
                            Label::new(format!(
                                "to {}",
                                editor.default_export_output_path().display()
                            ))
                            .muted(),
                        )
                        .child(
                            div().flex().flex_none().items_center().gap_1().child(
                                Button::new("export-cancel-run", "Cancel Export")
                                    .size(ButtonSize::Small)
                                    .variant(ButtonVariant::Destructive)
                                    .on_click(move |_, _, cx| {
                                        cancel_run_editor.update(cx, |e, cx| {
                                            e.cancel_export();
                                            cx.notify();
                                        });
                                    }),
                            ),
                        )
                        .into_any_element()
                } else {
                    match &editor.export_outcome {
                        Some(Ok(path)) => div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(Label::new("Export complete."))
                            .child(Label::new(path.display().to_string()).muted())
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new("export-open-folder", "Open Output Folder")
                                            .size(ButtonSize::Small)
                                            .on_click({
                                                let path = path.clone();
                                                move |_, _, cx| {
                                                    dialogs::open_output_folder(
                                                        open_folder_editor.clone(),
                                                        path.clone(),
                                                        cx,
                                                    );
                                                }
                                            }),
                                    )
                                    .child(
                                        Button::new("export-done-close", "Close")
                                            .size(ButtonSize::Small)
                                            .variant(ButtonVariant::Ghost)
                                            .on_click(move |_, _, cx| {
                                                done_close_editor.update(cx, |e, cx| {
                                                    e.show_export_modal = false;
                                                    cx.notify();
                                                });
                                            }),
                                    ),
                            )
                            .into_any_element(),
                        Some(Err(message)) => div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_color(colors.destructive).child(
                                if message == "cancelled" {
                                    "Export cancelled.".to_string()
                                } else {
                                    format!("Export failed: {message}")
                                },
                            ))
                            .child(
                                div().flex().flex_none().items_center().gap_1().child(
                                    Button::new("export-failed-close", "Close")
                                        .size(ButtonSize::Small)
                                        .variant(ButtonVariant::Ghost)
                                        .on_click(move |_, _, cx| {
                                            failed_close_editor.update(cx, |e, cx| {
                                                e.show_export_modal = false;
                                                cx.notify();
                                            });
                                        }),
                                ),
                            )
                            .into_any_element(),
                        None => div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1()
                                    .children(
                                        vicut_media::ExportPreset::all()
                                            .into_iter()
                                            .enumerate()
                                            .map(|(index, preset)| {
                                                let preset_editor = self.editor.clone();
                                                let active = editor.export_preset == preset;
                                                Button::new(
                                                    ("export-preset", index),
                                                    preset.label(),
                                                )
                                                .size(ButtonSize::Small)
                                                .variant(if active {
                                                    ButtonVariant::Default
                                                } else {
                                                    ButtonVariant::Secondary
                                                })
                                                .on_click(move |_, _, cx| {
                                                    preset_editor.update(cx, |e, cx| {
                                                        e.export_preset = preset;
                                                        cx.notify();
                                                    });
                                                })
                                                .into_any_element()
                                            }),
                                    ),
                            )
                            .child(
                                Label::new(format!(
                                    "{}×{} · {}/{} fps · {} · AAC {}k · CRF {}",
                                    effective.width,
                                    effective.height,
                                    effective.fps_num,
                                    effective.fps_den,
                                    effective.video_codec,
                                    effective.audio_bitrate_kbps,
                                    effective.crf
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
                                        Label::new(
                                            editor
                                                .default_export_output_path()
                                                .display()
                                                .to_string(),
                                        )
                                        .muted(),
                                    )
                                    .child(
                                        Button::new("export-change-path", "Change Path…")
                                            .size(ButtonSize::Small)
                                            .variant(ButtonVariant::Secondary)
                                            .on_click(move |_, _, cx| {
                                                dialogs::pick_export_path(
                                                    change_path_editor.clone(),
                                                    cx,
                                                );
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new("export-start", "Start Export")
                                            .size(ButtonSize::Small)
                                            .on_click(move |_, _, cx| {
                                                start_editor.update(cx, |e, cx| {
                                                    let path = e.default_export_output_path();
                                                    if let Err(message) =
                                                        e.start_mp4_export(&path, cx)
                                                    {
                                                        e.status = message;
                                                    }
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                    .child(
                                        Button::new("export-close", "Cancel")
                                            .size(ButtonSize::Small)
                                            .variant(ButtonVariant::Ghost)
                                            .on_click(move |_, _, cx| {
                                                idle_close_editor.update(cx, |e, cx| {
                                                    e.show_export_modal = false;
                                                    cx.notify();
                                                });
                                            }),
                                    ),
                            )
                            .into_any_element(),
                    }
                };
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
                        .bg(dim)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .w(px(520.0))
                                .p_4()
                                .rounded(px(8.0))
                                .border_1()
                                .border_color(colors.border)
                                .bg(colors.card)
                                .text_color(colors.card_foreground)
                                .child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .gap_2()
                                        .child(Label::new("Export MP4"))
                                        .child(div().flex_1())
                                        .child(
                                            Button::new("export-modal-close", "✕")
                                                .size(ButtonSize::XSmall)
                                                .variant(ButtonVariant::Ghost)
                                                .on_click(move |_, _, cx| {
                                                    header_close_editor.update(cx, |e, cx| {
                                                        e.show_export_modal = false;
                                                        cx.notify();
                                                    });
                                                }),
                                        ),
                                )
                                .child(body),
                        ),
                )
            })
    }
}
