use gpui::{
    App, AppContext, Application, Bounds, KeyBinding, Menu, MenuItem, SharedString,
    TitlebarOptions, WindowBounds, WindowOptions, px, size,
};

mod actions;
mod audio;
mod components;
mod dialogs;
mod editor;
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
        state.show_settings || state.show_export_modal
    };
    if modal_open {
        return;
    }
    with_editor(cx, f);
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

    Application::new().run(|cx: &mut App| {
        let editor = cx.new(|_| EditorState::with_demo());
        cx.set_global(ActiveEditor(editor.clone()));

        // Native menus: same actions as the keymap and toolbar buttons.
        cx.set_menus(vec![
            Menu {
                name: "File".into(),
                items: vec![
                    MenuItem::action("Open…", OpenProject),
                    MenuItem::action("Save", SaveProject),
                    MenuItem::action("Save As…", SaveProjectAs),
                    MenuItem::separator(),
                    MenuItem::action("Import Media…", ImportMedia),
                    MenuItem::separator(),
                    MenuItem::action("Export EDL…", ExportEdl),
                    MenuItem::action("Export Render Plan…", ExportPlanJson),
                    MenuItem::action("Export MP4…", ExportMp4),
                    MenuItem::action("Cancel MP4 Export", CancelExport),
                ],
            },
            Menu {
                name: "Edit".into(),
                items: vec![
                    MenuItem::action("Undo", Undo),
                    MenuItem::action("Redo", Redo),
                    MenuItem::separator(),
                    MenuItem::action("Split at Playhead", SplitAtPlayhead),
                    MenuItem::action("Delete Selection", DeleteSelected),
                    MenuItem::action("Ripple Delete", RippleDelete),
                    MenuItem::action("Duplicate Clip", DuplicateClip),
                ],
            },
            Menu {
                name: "Transport".into(),
                items: vec![
                    MenuItem::action("Play/Pause", PlayPause),
                    MenuItem::action("Stop", Stop),
                    MenuItem::separator(),
                    MenuItem::action("Previous Edit", PrevEdit),
                    MenuItem::action("Next Edit", NextEdit),
                    MenuItem::action("Go to Start", SeekStart),
                    MenuItem::action("Go to End", SeekEnd),
                    MenuItem::action("Add Marker", AddMarker),
                ],
            },
            Menu {
                name: "View".into(),
                items: vec![
                    MenuItem::action("Zoom In", ZoomIn),
                    MenuItem::action("Zoom Out", ZoomOut),
                    MenuItem::action("Toggle Snap", ToggleSnap),
                ],
            },
        ]);

        // `secondary-` is cmd on macOS and ctrl on Windows/Linux
        // (GPUI keystroke parsing), so shortcuts work on every platform.
        cx.bind_keys([
            KeyBinding::new("secondary-o", OpenProject, None),
            KeyBinding::new("secondary-s", SaveProject, None),
            KeyBinding::new("secondary-shift-s", SaveProjectAs, None),
            KeyBinding::new("secondary-i", ImportMedia, None),
            KeyBinding::new("secondary-e", ExportEdl, None),
            KeyBinding::new("secondary-shift-e", ExportPlanJson, None),
            KeyBinding::new("space", PlayPause, None),
            KeyBinding::new("secondary-z", Undo, None),
            KeyBinding::new("secondary-y", Redo, None),
            KeyBinding::new("secondary-shift-z", Redo, None),
            KeyBinding::new("s", SplitAtPlayhead, None),
            KeyBinding::new("b", SplitAtPlayhead, None),
            KeyBinding::new("secondary-b", SplitAtPlayhead, None),
            KeyBinding::new("j", SeekBackSecond, None),
            KeyBinding::new("k", PausePlayback, None),
            KeyBinding::new("l", PlayOnly, None),
            KeyBinding::new("delete", DeleteSelected, None),
            KeyBinding::new("backspace", DeleteSelected, None),
            KeyBinding::new("shift-delete", RippleDelete, None),
            KeyBinding::new("shift-backspace", RippleDelete, None),
            KeyBinding::new("secondary-d", DuplicateClip, None),
            KeyBinding::new("up", PrevEdit, None),
            KeyBinding::new("down", NextEdit, None),
            KeyBinding::new("left", StepBack, None),
            KeyBinding::new("right", StepForward, None),
            KeyBinding::new("shift-left", SeekBackSecond, None),
            KeyBinding::new("shift-right", SeekForwardSecond, None),
            KeyBinding::new("secondary-=", ZoomIn, None),
            KeyBinding::new("secondary--", ZoomOut, None),
            KeyBinding::new("=", ZoomIn, None),
            KeyBinding::new("shift-=", ZoomIn, None),
            KeyBinding::new("+", ZoomIn, None),
            KeyBinding::new("-", ZoomOut, None),
            KeyBinding::new("home", SeekStart, None),
            KeyBinding::new("end", SeekEnd, None),
            KeyBinding::new("m", AddMarker, None),
            KeyBinding::new("n", ToggleSnap, None),
        ]);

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
                                editor.status = dialogs::UNSAVED_CHANGES_MSG.to_string();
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
}
