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

impl Render for Shell {
    fn render(&mut self, window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let colors = window.theme().colors;
        let editor = self.editor.read(_cx);
        let status = editor.status_line();
        let settings = &editor.settings;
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
            _ => {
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
        }

        let undo_editor = self.editor.clone();
        let redo_editor = self.editor.clone();
        let settings_editor = self.editor.clone();
        let export_editor = self.editor.clone();
        let close_editor = self.editor.clone();
        let cancel_editor = self.editor.clone();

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
                    .child(
                        Label::new(format!(
                            "{}{}",
                            editor.project.name,
                            if editor.dirty { " ●" } else { "" }
                        ))
                        .muted(),
                    )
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
                        Button::new("shell-settings", "Settings")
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
                    .child(self.browser.clone())
                    .child(self.preview.clone())
                    .child(self.inspector.clone()),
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
                                        ["General", "Performance", "Engine", "Appearance"]
                                            .into_iter()
                                            .enumerate()
                                            .map(|(tab, label)| {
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
                                            }),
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
