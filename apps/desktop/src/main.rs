// GUI subsystem on Windows: launching the app (double-click or shortcut)
// must never open a console window. Panics are captured to crash.log next
// to settings.json (see `install_panic_log`) instead of printing anywhere.
#![cfg_attr(windows, windows_subsystem = "windows")]

use gpui::{
    App, AppContext, Application, Bounds, KeyBinding, Menu, MenuItem, SharedString,
    TitlebarOptions, WindowBounds, WindowOptions, px, size,
};

mod actions;
mod assets;
mod audio;
mod components;
mod dialogs;
mod editor;
mod home;
mod media;
mod panels;
mod preview_model;
mod project_file;
mod render_plan;
mod settings;
mod shell;
mod theme;
mod timeline_state;

use actions::*;
use editor::EditorState;
use shell::Shell;

// Shell-chrome actions. The `Shell` root dispatches these (it owns the
// timeline-collapse state and has the editor entity), so they are
// declared here rather than in `actions.rs`.
gpui::actions!(
    vicut_shell,
    [
        ToggleInspectorPanel,
        ToggleTimelineDock,
        OpenSettings,
        GoHome
    ]
);

/// Shared handle so global action handlers (menus + keymap) reach the same
/// editor entity the panels render from.
struct ActiveEditor(gpui::Entity<EditorState>);

impl gpui::Global for ActiveEditor {}

fn with_editor(cx: &mut App, mut f: impl FnMut(&mut EditorState)) {
    let editor = cx.global::<ActiveEditor>().0.clone();
    editor.update(cx, |editor, cx| {
        f(editor);
        // Transport actions that moved the playhead while playing restart
        // the live mix from the new position (no-op when paused).
        editor.after_playhead_move(cx);
        cx.notify();
    });
}

/// Editing/transport shortcuts stand down while a modal (Settings or
/// Export) owns the window (native menus still dispatch, matching the
/// web palette rule).
fn with_editor_enabled(cx: &mut App, f: impl FnMut(&mut EditorState)) {
    let editor = cx.global::<ActiveEditor>().0.clone();
    let modal_open = {
        let state = editor.read(cx);
        state.show_settings || state.show_export_modal || state.text_input_focused
    };
    if modal_open {
        return;
    }
    with_editor(cx, f);
}

/// Record every panic (message, location, backtrace, thread) to
/// `crash.log` beside `settings.json`, so crash reports survive the
/// windowless GUI subsystem and can be attached to bug reports.
fn install_panic_log() {
    use std::fmt::Write as _;
    use std::io::Write as _;

    let dir = settings::AppSettings::settings_path()
        .parent()
        .map(|parent| parent.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from(".vicut"));
    let _ = std::fs::create_dir_all(&dir);
    let log_path = dir.join("crash.log");
    std::panic::set_hook(Box::new(move |info| {
        let payload: String = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "unknown panic payload".to_string()
        };
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("<unnamed>");
        let elapsed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut report = String::new();
        let _ = writeln!(
            report,
            "--- VICUT panic (unix {elapsed}, thread {thread_name}) ---"
        );
        let _ = writeln!(report, "{payload}");
        if let Some(location) = info.location() {
            let _ = writeln!(
                report,
                "at {}:{}:{}",
                location.file(),
                location.line(),
                location.column()
            );
        }
        let _ = writeln!(report, "{}", std::backtrace::Backtrace::force_capture());
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            let _ = file.write_all(report.as_bytes());
        }
        eprintln!("{report}");
    }));
}

fn main() {
    #[cfg(target_os = "linux")]
    {
        let is_wsl = std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .is_ok_and(|release| release.to_ascii_lowercase().contains("microsoft"));
        let x11_configured = std::env::var_os("DISPLAY").is_some_and(|display| !display.is_empty());
        let wayland_configured =
            std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty());

        if is_wsl && x11_configured && wayland_configured {
            // GPUI 0.2.2 requires xdg_wm_base v2+, while current WSLg advertises v1 and panics.
            // Safety: this is the first statement in `main`, before GPUI or anything
            // else has spawned a thread. No other thread exists yet, so keep this
            // block first if anything is added above it.
            unsafe {
                std::env::remove_var("WAYLAND_DISPLAY");
            }
        }
    }

    install_panic_log();

    let application = Application::new().with_assets(assets::VicutAssets);
    application.run(|cx: &mut App| {
        let editor = cx.new(|cx| EditorState::with_demo(cx));
        cx.set_global(ActiveEditor(editor.clone()));

        // Native menus: same actions as the keymap and toolbar buttons.
        // Rebuilt on locale change from `apply_settings`.
        let initial_locale = settings::AppSettings::load().locale;
        cx.set_menus(build_menus(&initial_locale));

        // `secondary-` is cmd on macOS and ctrl on Windows/Linux
        // (GPUI keystroke parsing), so shortcuts work on every platform.
        // Base bindings only: every key that any shortcut preset binds
        // (play/split/tools/delete/zoom/markers/link/palette…) is added
        // exclusively by `apply_shortcut_preset`, because GPUI fires ALL
        // matched bindings — dual-binding a key would double-fire.
        cx.bind_keys([
            KeyBinding::new("secondary-o", OpenProject, None),
            KeyBinding::new("secondary-s", SaveProject, None),
            KeyBinding::new("secondary-shift-s", SaveProjectAs, None),
            KeyBinding::new("secondary-i", ImportMedia, None),
            KeyBinding::new("secondary-e", ExportEdl, None),
            KeyBinding::new("secondary-shift-e", ExportPlanJson, None),
            KeyBinding::new("secondary-y", Redo, None),
            KeyBinding::new("j", SeekBackSecond, None),
            KeyBinding::new("k", PausePlayback, None),
            KeyBinding::new("l", PlayOnly, None),
            KeyBinding::new("up", PrevEdit, None),
            KeyBinding::new("down", NextEdit, None),
            KeyBinding::new("left", StepBack, None),
            KeyBinding::new("right", StepForward, None),
            KeyBinding::new("shift-left", SeekBackSecond, None),
            KeyBinding::new("shift-right", SeekForwardSecond, None),
            KeyBinding::new("=", ZoomIn, None),
            KeyBinding::new("shift-=", ZoomIn, None),
            KeyBinding::new("+", ZoomIn, None),
            KeyBinding::new("-", ZoomOut, None),
            KeyBinding::new("home", SeekStart, None),
            KeyBinding::new("end", SeekEnd, None),
            KeyBinding::new("secondary-shift-i", ToggleInspectorPanel, None),
            KeyBinding::new("secondary-t", ToggleTimelineDock, None),
            KeyBinding::new("secondary-,", OpenSettings, None),
            KeyBinding::new("secondary-shift-h", GoHome, None),
            KeyBinding::new("delete", DeleteSelected, None),
            KeyBinding::new("secondary-/", ToggleCommandPalette, None),
            KeyBinding::new("g", LinkSelected, None),
            KeyBinding::new("shift-g", UnlinkSelected, None),
        ]);
        // TextInput editing keys, scoped to the TextInput key context.
        cx.bind_keys([
            KeyBinding::new("backspace", TextBackspace, Some("TextInput")),
            KeyBinding::new("delete", TextDelete, Some("TextInput")),
            KeyBinding::new("left", TextLeft, Some("TextInput")),
            KeyBinding::new("right", TextRight, Some("TextInput")),
            KeyBinding::new("shift-left", TextSelectLeft, Some("TextInput")),
            KeyBinding::new("shift-right", TextSelectRight, Some("TextInput")),
            KeyBinding::new("secondary-a", TextSelectAll, Some("TextInput")),
            KeyBinding::new("secondary-v", TextPaste, Some("TextInput")),
            KeyBinding::new("secondary-c", TextCopy, Some("TextInput")),
            KeyBinding::new("secondary-x", TextCut, Some("TextInput")),
            KeyBinding::new("home", TextHome, Some("TextInput")),
            KeyBinding::new("end", TextEnd, Some("TextInput")),
            KeyBinding::new("enter", TextCommit, Some("TextInput")),
            KeyBinding::new("escape", TextCancel, Some("TextInput")),
        ]);
        let initial_preset = settings::AppSettings::load().shortcut_preset;
        apply_shortcut_preset(cx, &initial_preset);

        register_action_handlers(cx);

        let bounds = Bounds::centered(None, size(px(960.), px(600.)), cx);
        let window_handle = cx
            .open_window(
                WindowOptions {
                    titlebar: Some(TitlebarOptions {
                        title: Some(SharedString::from("VICUT")),
                        ..Default::default()
                    }),
                    window_bounds: Some(WindowBounds::Maximized(bounds)),
                    ..Default::default()
                },
                |window, cx| {
                    window
                        .observe_window_appearance(|window, _cx| window.refresh())
                        .detach();
                    // Veto closing while unsaved changes would be lost.
                    let close_editor = editor.clone();
                    window.on_window_should_close(cx, move |_window, cx| {
                        let dirty = close_editor.read(cx).dirty;
                        if dirty {
                            close_editor.update(cx, |editor, cx| {
                                editor.status =
                                    dialogs::unsaved_changes_msg(editor.settings.locale())
                                        .to_string();
                                cx.notify();
                            });
                        }
                        !dirty
                    });
                    cx.new(|cx| Shell::new(editor.clone(), cx))
                },
            )
            .expect("failed to open main window");

        // Housekeeping ticker: autosave plus a playback watchdog. Frame
        // pacing itself runs on the preview panel's vsync animation loop
        // (`Window::on_next_frame`), the documented pattern for video
        // playback. This 100ms wakeup only saves periodically and rescues
        // playback when the window stops drawing (occluded/minimized);
        // it exits if the editor entity is dropped.
        cx.spawn(async move |cx| {
            let _ = editor.update(cx, |e, cx| e.check_ffmpeg(cx));
            loop {
                gpui::Timer::after(std::time::Duration::from_millis(100)).await;
                let updated = editor.update(cx, |editor, cx| {
                    editor.maybe_autosave();
                    if editor.playback_stalled() {
                        editor.playback_advance(cx);
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        let _ = window_handle;
    });
}

/// Native menus for a locale code ("en"/"ar"; unknown falls back to
/// English). Rebuilt live from `apply_settings` on language switch.
pub(crate) fn build_menus(locale: &str) -> Vec<Menu> {
    use vicut_text::StrKey;
    let loc = vicut_text::Locale::from_code(locale);
    let t = |key: StrKey| vicut_text::translate(key, loc);
    vec![
        Menu {
            name: t(StrKey::File).into(),
            items: vec![
                MenuItem::action(t(StrKey::Home), GoHome),
                MenuItem::separator(),
                MenuItem::action(t(StrKey::OpenProject), OpenProject),
                MenuItem::action(t(StrKey::Save), SaveProject),
                MenuItem::action(t(StrKey::SaveAs), SaveProjectAs),
                MenuItem::separator(),
                MenuItem::action(t(StrKey::ImportMedia), ImportMedia),
                MenuItem::separator(),
                MenuItem::action(t(StrKey::ExportEdl), ExportEdl),
                MenuItem::action(t(StrKey::ExportRenderPlan), ExportPlanJson),
                MenuItem::action(t(StrKey::ExportMp4), ExportMp4),
                MenuItem::action(t(StrKey::CancelMp4Export), CancelExport),
            ],
        },
        Menu {
            name: t(StrKey::Edit).into(),
            items: vec![
                MenuItem::action(t(StrKey::Undo), Undo),
                MenuItem::action(t(StrKey::Redo), Redo),
                MenuItem::separator(),
                MenuItem::action(t(StrKey::SplitAtPlayhead), SplitAtPlayhead),
                MenuItem::action(t(StrKey::DeleteSelected), DeleteSelected),
                MenuItem::action(t(StrKey::RippleDelete), RippleDelete),
                MenuItem::action(t(StrKey::DuplicateClip), DuplicateClip),
            ],
        },
        Menu {
            name: t(StrKey::Transport).into(),
            items: vec![
                MenuItem::action(t(StrKey::Play), PlayPause),
                MenuItem::action(t(StrKey::Pause), PausePlayback),
                MenuItem::action(t(StrKey::Stop), Stop),
                MenuItem::separator(),
                MenuItem::action(t(StrKey::PrevEdit), PrevEdit),
                MenuItem::action(t(StrKey::NextEdit), NextEdit),
                MenuItem::action(t(StrKey::GoToStart), SeekStart),
                MenuItem::action(t(StrKey::GoToEnd), SeekEnd),
                MenuItem::action(t(StrKey::AddMarker), AddMarker),
                MenuItem::action(t(StrKey::NextMarker), NextMarker),
                MenuItem::action(t(StrKey::PrevMarker), PrevMarker),
            ],
        },
        Menu {
            name: t(StrKey::View).into(),
            items: vec![
                MenuItem::action(t(StrKey::ZoomIn), ZoomIn),
                MenuItem::action(t(StrKey::ZoomOut), ZoomOut),
                MenuItem::action(t(StrKey::ToggleSnap), ToggleSnap),
                MenuItem::separator(),
                MenuItem::action(t(StrKey::ToggleCommandPalette), ToggleCommandPalette),
                MenuItem::separator(),
                MenuItem::action(t(StrKey::ToggleInspector), ToggleInspectorPanel),
                MenuItem::action(t(StrKey::ToggleTimeline), ToggleTimelineDock),
                MenuItem::action(t(StrKey::Settings), OpenSettings),
            ],
        },
    ]
}

/// (Re)bind every key from the active shortcut preset. GPUI fires ALL
/// matched bindings, so preset-variable keys live only here; switching
/// presets shadows the old preset's now-unused keys with `NoAction`
/// (later bindings win; NoAction breaks the match chain).
pub(crate) fn apply_shortcut_preset(cx: &mut App, code: &str) {
    use std::collections::HashSet;
    let preset = vicut_core::ShortcutPreset::from_code(code);
    let rows = vicut_core::preset_bindings(preset);
    let new_keys: HashSet<&'static str> = rows.iter().map(|b| b.keys).collect();
    let mut shadow: Vec<KeyBinding> = Vec::new();
    for other in vicut_core::ShortcutPreset::ALL {
        if other == preset {
            continue;
        }
        for binding in vicut_core::preset_bindings(other) {
            if !new_keys.contains(binding.keys) {
                shadow.push(KeyBinding::new(binding.keys, gpui::NoAction, None));
            }
        }
    }
    if !shadow.is_empty() {
        cx.bind_keys(shadow);
    }
    let bindings: Vec<KeyBinding> = rows
        .into_iter()
        .filter_map(|binding| {
            let keys = binding.keys;
            Some(match binding.action {
                "play_pause" => KeyBinding::new(keys, PlayPause, None),
                "split_at_playhead" => KeyBinding::new(keys, SplitAtPlayhead, None),
                "tool_select" => KeyBinding::new(keys, ToolSelect, None),
                "tool_razor" => KeyBinding::new(keys, ToolRazor, None),
                "delete_selected" => KeyBinding::new(keys, DeleteSelected, None),
                "ripple_delete" => KeyBinding::new(keys, RippleDelete, None),
                "duplicate_clip" => KeyBinding::new(keys, DuplicateClip, None),
                "undo" => KeyBinding::new(keys, Undo, None),
                "redo" => KeyBinding::new(keys, Redo, None),
                "command_palette" => KeyBinding::new(keys, ToggleCommandPalette, None),
                "add_marker" => KeyBinding::new(keys, AddMarker, None),
                "next_marker" => KeyBinding::new(keys, NextMarker, None),
                "prev_marker" => KeyBinding::new(keys, PrevMarker, None),
                "zoom_in" => KeyBinding::new(keys, ZoomIn, None),
                "zoom_out" => KeyBinding::new(keys, ZoomOut, None),
                "toggle_snap" => KeyBinding::new(keys, ToggleSnap, None),
                "link_selection" => KeyBinding::new(keys, LinkSelected, None),
                "unlink_selection" => KeyBinding::new(keys, UnlinkSelected, None),
                "trim_left_to_playhead" => KeyBinding::new(keys, TrimLeftToPlayhead, None),
                "trim_right_to_playhead" => KeyBinding::new(keys, TrimRightToPlayhead, None),
                "select_at_playhead" => KeyBinding::new(keys, SelectAtPlayhead, None),
                "toggle_mute_clip" => KeyBinding::new(keys, ToggleMuteClip, None),
                "toggle_follow_playhead" => KeyBinding::new(keys, ToggleFollowPlayhead, None),
                "tool_ripple" => KeyBinding::new(keys, ToolRipple, None),
                "zoom_reset" => KeyBinding::new(keys, ZoomReset, None),
                "zoom_fit" => KeyBinding::new(keys, ZoomFit, None),
                "slow_down_clip" => KeyBinding::new(keys, SlowDownClip, None),
                "speed_up_clip" => KeyBinding::new(keys, SpeedUpClip, None),
                "select_all" => KeyBinding::new(keys, SelectAllClips, None),
                "clear_selection" => KeyBinding::new(keys, ClearSelection, None),
                "nudge_left" => KeyBinding::new(keys, NudgeLeft, None),
                "nudge_right" => KeyBinding::new(keys, NudgeRight, None),
                "nudge_left_second" => KeyBinding::new(keys, NudgeLeftSecond, None),
                "nudge_right_second" => KeyBinding::new(keys, NudgeRightSecond, None),
                "seek_back_5s" => KeyBinding::new(keys, SeekBack5s, None),
                "seek_forward_5s" => KeyBinding::new(keys, SeekForward5s, None),
                "toggle_loop" => KeyBinding::new(keys, ToggleLoop, None),
                "insert_text_title" => KeyBinding::new(keys, InsertTextTitle, None),
                "apply_cross_dissolve" => KeyBinding::new(keys, ApplyCrossDissolve, None),
                "reset_transform" => KeyBinding::new(keys, ResetTransform, None),
                "add_video_track" => KeyBinding::new(keys, AddVideoTrack, None),
                "add_audio_track" => KeyBinding::new(keys, AddAudioTrack, None),
                "toggle_track_lock" => KeyBinding::new(keys, ToggleTrackLock, None),
                "toggle_track_solo" => KeyBinding::new(keys, ToggleTrackSolo, None),
                "toggle_track_visible" => KeyBinding::new(keys, ToggleTrackVisible, None),
                "toggle_track_mute" => KeyBinding::new(keys, ToggleTrackMute, None),
                "browser_media" => KeyBinding::new(keys, BrowserMedia, None),
                "browser_text" => KeyBinding::new(keys, BrowserText, None),
                "browser_transitions" => KeyBinding::new(keys, BrowserTransitions, None),
                "browser_effects" => KeyBinding::new(keys, BrowserEffects, None),
                "browser_audio" => KeyBinding::new(keys, BrowserAudio, None),
                "inspector_video" => KeyBinding::new(keys, InspectorVideo, None),
                "inspector_audio" => KeyBinding::new(keys, InspectorAudio, None),
                "inspector_effects" => KeyBinding::new(keys, InspectorEffects, None),
                "inspector_project" => KeyBinding::new(keys, InspectorProject, None),
                "detach_audio" => KeyBinding::new(keys, DetachAudio, None),
                _ => return None,
            })
        })
        .collect();
    cx.bind_keys(bindings);
}

fn register_action_handlers(cx: &mut App) {
    cx.on_action::<OpenProject>(|_, cx| {
        let editor = cx.global::<ActiveEditor>().0.clone();
        // Open dialog has no Window parameter; pass a dummy through App.
        dialogs::open_project_dialog(editor, cx);
    });
    cx.on_action::<SaveProject>(|_, cx| {
        let editor = cx.global::<ActiveEditor>().0.clone();
        dialogs::save_project_dialog(editor, false, cx);
    });
    cx.on_action::<SaveProjectAs>(|_, cx| {
        let editor = cx.global::<ActiveEditor>().0.clone();
        dialogs::save_project_dialog(editor, true, cx);
    });
    cx.on_action::<ImportMedia>(|_, cx| {
        let editor = cx.global::<ActiveEditor>().0.clone();
        dialogs::import_media_dialog(editor, cx);
    });
    cx.on_action::<ExportEdl>(|_, cx| {
        let editor = cx.global::<ActiveEditor>().0.clone();
        dialogs::export_dialog(editor, "edl", cx);
    });
    cx.on_action::<ExportPlanJson>(|_, cx| {
        let editor = cx.global::<ActiveEditor>().0.clone();
        dialogs::export_dialog(editor, "plan", cx);
    });
    cx.on_action::<ExportMp4>(|_, cx| {
        let editor = cx.global::<ActiveEditor>().0.clone();
        dialogs::open_export_modal(editor, cx);
    });
    cx.on_action::<CancelExport>(|_, cx| with_editor_enabled(cx, |e| e.cancel_export()));
    cx.on_action::<PlayPause>(|_, cx| with_editor_enabled(cx, |e| e.toggle_play()));
    cx.on_action::<PlayOnly>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if !e.playing {
                e.toggle_play();
            }
        })
    });
    cx.on_action::<PausePlayback>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if e.playing {
                // Pause in place — position and buffered audio survive.
                e.toggle_play();
            }
        })
    });
    cx.on_action::<Stop>(|_, cx| with_editor_enabled(cx, |e| e.stop()));
    cx.on_action::<SplitAtPlayhead>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.split_at_playhead() {
                e.status = message;
            }
        })
    });
    cx.on_action::<DeleteSelected>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.remove_selected() {
                e.status = message;
            }
        })
    });
    cx.on_action::<RippleDelete>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.remove_selected_ripple() {
                e.status = message;
            }
        })
    });
    cx.on_action::<DuplicateClip>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.duplicate_selected() {
                e.status = message;
            }
        })
    });
    cx.on_action::<Undo>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.undo();
        });
    });
    cx.on_action::<Redo>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.redo();
        });
    });
    cx.on_action::<SeekStart>(|_, cx| with_editor_enabled(cx, |e| e.seek_to_start()));
    cx.on_action::<SeekEnd>(|_, cx| with_editor_enabled(cx, |e| e.seek_to_end()));
    cx.on_action::<StepBack>(|_, cx| with_editor_enabled(cx, |e| e.step_frames(-1)));
    cx.on_action::<StepForward>(|_, cx| with_editor_enabled(cx, |e| e.step_frames(1)));
    cx.on_action::<SeekBackSecond>(|_, cx| with_editor_enabled(cx, |e| e.seek_by_seconds(-1)));
    cx.on_action::<SeekForwardSecond>(|_, cx| with_editor_enabled(cx, |e| e.seek_by_seconds(1)));
    cx.on_action::<PrevEdit>(|_, cx| with_editor_enabled(cx, |e| e.go_to_prev_edit()));
    cx.on_action::<NextEdit>(|_, cx| with_editor_enabled(cx, |e| e.go_to_next_edit()));
    cx.on_action::<AddMarker>(|_, cx| {
        with_editor_enabled(cx, |e| e.add_marker_at_playhead(None));
    });
    cx.on_action::<ToggleSnap>(|_, cx| {
        with_editor_enabled(cx, |e| e.timeline.snap = !e.timeline.snap);
    });
    cx.on_action::<ZoomIn>(|_, cx| {
        with_editor_enabled(cx, |e| e.timeline.set_zoom(e.timeline.px_per_second * 1.25));
    });
    cx.on_action::<ZoomOut>(|_, cx| {
        with_editor_enabled(cx, |e| e.timeline.set_zoom(e.timeline.px_per_second / 1.25));
    });
    cx.on_action::<ToggleCommandPalette>(|_, cx| {
        let editor = cx.global::<ActiveEditor>().0.clone();
        if editor.read(cx).text_input_focused {
            return;
        }
        editor.update(cx, |e, cx| {
            e.show_palette = !e.show_palette;
            if !e.show_palette {
                e.palette_input_focused = false;
            }
            cx.notify();
        });
    });
    cx.on_action::<NextMarker>(|_, cx| {
        with_editor_enabled(cx, |e| e.go_to_next_marker());
    });
    cx.on_action::<PrevMarker>(|_, cx| {
        with_editor_enabled(cx, |e| e.go_to_prev_marker());
    });
    cx.on_action::<ToolSelect>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.timeline.tool = crate::timeline_state::TimelineTool::Select
        });
    });
    cx.on_action::<ToolRazor>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.timeline.tool = crate::timeline_state::TimelineTool::Razor
        });
    });
    cx.on_action::<ToolRipple>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.timeline.tool = crate::timeline_state::TimelineTool::Ripple
        });
    });
    cx.on_action::<ToolRoll>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.timeline.tool = crate::timeline_state::TimelineTool::Roll
        });
    });
    cx.on_action::<ToolSlip>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.timeline.tool = crate::timeline_state::TimelineTool::Slip
        });
    });
    cx.on_action::<ToolSlide>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.timeline.tool = crate::timeline_state::TimelineTool::Slide
        });
    });
    cx.on_action::<LinkSelected>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.link_selected_clips() {
                e.status = message;
            }
        });
    });
    cx.on_action::<UnlinkSelected>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.unlink_selected_clips() {
                e.status = message;
            }
        });
    });
    cx.on_action::<TrimLeftToPlayhead>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.trim_left_to_playhead() {
                e.status = message;
            }
        });
    });
    cx.on_action::<TrimRightToPlayhead>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.trim_right_to_playhead() {
                e.status = message;
            }
        });
    });
    cx.on_action::<SelectAtPlayhead>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.select_clip_at_playhead() {
                e.status = message;
            }
        });
    });
    cx.on_action::<ToggleMuteClip>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.toggle_selected_mute() {
                e.status = message;
            }
        });
    });
    cx.on_action::<ToggleFollowPlayhead>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.settings.follow_playhead = !e.settings.follow_playhead;
            let _ = e.settings.save();
            e.status = if e.settings.follow_playhead {
                "Follow playhead: On.".to_string()
            } else {
                "Follow playhead: Off.".to_string()
            };
        });
    });
    cx.on_action::<ZoomReset>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.timeline
                .set_zoom(crate::timeline_state::DEFAULT_PX_PER_SECOND);
        });
    });
    cx.on_action::<ZoomFit>(|_, cx| {
        with_editor_enabled(cx, |e| {
            let seconds = (e.duration_ticks() as f64 / 120_000.0).max(1.0);
            e.timeline.set_zoom(800.0 / seconds);
        });
    });
    cx.on_action::<SlowDownClip>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.step_selected_speed(false) {
                e.status = message;
            }
        });
    });
    cx.on_action::<SpeedUpClip>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.step_selected_speed(true) {
                e.status = message;
            }
        });
    });
    cx.on_action::<SelectAllClips>(|_, cx| {
        with_editor_enabled(cx, |e| e.select_all_clips());
    });
    cx.on_action::<ClearSelection>(|_, cx| {
        let editor = cx.global::<ActiveEditor>().0.clone();
        if editor.read(cx).text_input_focused {
            return;
        }
        with_editor(cx, |e| {
            if e.show_palette {
                e.show_palette = false;
                e.palette_input_focused = false;
            } else if e.context_menu.is_some() {
                e.context_menu = None;
            } else if e.show_settings {
                e.show_settings = false;
            } else if e.show_export_modal {
                e.show_export_modal = false;
            } else {
                e.clear_selection();
            }
        });
    });
    cx.on_action::<NudgeLeft>(|_, cx| {
        with_editor_enabled(cx, |e| {
            let step = -e.project.fps.ticks_per_frame().max(1);
            if let Err(message) = e.nudge_selected(step) {
                e.status = message;
            }
        });
    });
    cx.on_action::<NudgeRight>(|_, cx| {
        with_editor_enabled(cx, |e| {
            let step = e.project.fps.ticks_per_frame().max(1);
            if let Err(message) = e.nudge_selected(step) {
                e.status = message;
            }
        });
    });
    cx.on_action::<NudgeLeftSecond>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.nudge_selected(-120_000) {
                e.status = message;
            }
        });
    });
    cx.on_action::<NudgeRightSecond>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.nudge_selected(120_000) {
                e.status = message;
            }
        });
    });
    cx.on_action::<SeekBack5s>(|_, cx| with_editor_enabled(cx, |e| e.seek_by_seconds(-5)));
    cx.on_action::<SeekForward5s>(|_, cx| with_editor_enabled(cx, |e| e.seek_by_seconds(5)));
    cx.on_action::<ToggleLoop>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.loop_playback = !e.loop_playback;
            e.status = if e.loop_playback {
                "Loop playback: On.".to_string()
            } else {
                "Loop playback: Off.".to_string()
            };
        });
    });
    cx.on_action::<InsertTextTitle>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.insert_text_preset(crate::editor::TextPresetKind::Title) {
                e.status = message;
            }
        });
    });
    cx.on_action::<ApplyCrossDissolve>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) =
                e.apply_transition_to_nearest_cut(vicut_core::TransitionType::CrossDissolve)
            {
                e.status = message;
            }
        });
    });
    cx.on_action::<ResetTransform>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.reset_selected_transform() {
                e.status = message;
            }
        });
    });
    cx.on_action::<AddVideoTrack>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.add_overlay_track() {
                e.status = message;
            }
        });
    });
    cx.on_action::<AddAudioTrack>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.add_audio_track() {
                e.status = message;
            }
        });
    });
    cx.on_action::<ToggleTrackLock>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.toggle_active_track_flag("lock") {
                e.status = message;
            }
        });
    });
    cx.on_action::<ToggleTrackSolo>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.toggle_active_track_flag("solo") {
                e.status = message;
            }
        });
    });
    cx.on_action::<ToggleTrackVisible>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.toggle_active_track_flag("visible") {
                e.status = message;
            }
        });
    });
    cx.on_action::<ToggleTrackMute>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.toggle_active_track_flag("mute") {
                e.status = message;
            }
        });
    });
    cx.on_action::<BrowserMedia>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.settings.left_rail_open = true;
            e.left_tab = 0;
        });
    });
    cx.on_action::<BrowserText>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.settings.left_rail_open = true;
            e.left_tab = 1;
        });
    });
    cx.on_action::<BrowserTransitions>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.settings.left_rail_open = true;
            e.left_tab = 2;
        });
    });
    cx.on_action::<BrowserEffects>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.settings.left_rail_open = true;
            e.left_tab = 3;
        });
    });
    cx.on_action::<BrowserAudio>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.settings.left_rail_open = true;
            e.left_tab = 4;
        });
    });
    cx.on_action::<InspectorVideo>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.settings.inspector_open = true;
            e.inspector_tab = 0;
        });
    });
    cx.on_action::<InspectorAudio>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.settings.inspector_open = true;
            e.inspector_tab = 1;
        });
    });
    cx.on_action::<InspectorEffects>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.settings.inspector_open = true;
            e.inspector_tab = 2;
        });
    });
    cx.on_action::<InspectorProject>(|_, cx| {
        with_editor_enabled(cx, |e| {
            e.settings.inspector_open = true;
            e.inspector_tab = 3;
        });
    });
    cx.on_action::<DetachAudio>(|_, cx| {
        with_editor_enabled(cx, |e| {
            if let Err(message) = e.detach_audio_from_selected() {
                e.status = message;
            }
        });
    });
}
