//! Native file dialogs — thin wrappers over GPUI platform prompts.
//!
//! Open/save/import/export all go through the OS picker
//! ([`gpui::App::prompt_for_paths`] / `prompt_for_new_path`), so the
//! desktop honors native favorites, network shares, and sandboxes. The pure
//! helpers below (extensions, suggested names, sync read/write) stay
//! UI-free and unit-tested.

use std::path::{Path, PathBuf};

use gpui::{App, AsyncApp, Entity, PathPromptOptions};

use crate::editor::EditorState;
use crate::media::{DesktopAsset, MediaKind};

/// Project file extension (also the save-dialog default).
pub const PROJECT_EXTENSION: &str = "vicut";

/// Suggested file name for "Save as" derived from the project title.
#[must_use]
pub fn suggested_project_name(project_name: &str) -> String {
    let mut stem: String = project_name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    stem = stem.trim().to_string();
    if stem.is_empty() {
        stem = "untitled".to_string();
    }
    format!("{stem}.{PROJECT_EXTENSION}")
}

/// Suggested export file name (`<project>.edl`, `<project>.render-plan.json`).
#[must_use]
pub fn suggested_export_name(project_name: &str, kind: &str) -> String {
    let base = suggested_project_name(project_name);
    let stem = base.strip_suffix(".vicut").unwrap_or(&base);
    match kind {
        "edl" => format!("{stem}.edl"),
        "mp4" => format!("{stem}.mp4"),
        _ => format!("{stem}.render-plan.json"),
    }
}

#[must_use]
pub fn has_project_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(PROJECT_EXTENSION))
}

/// Append `.vicut` when the user typed a bare name in the save dialog.
#[must_use]
pub fn ensure_project_extension(path: PathBuf) -> PathBuf {
    if has_project_extension(&path) {
        path
    } else {
        path.with_extension(PROJECT_EXTENSION)
    }
}

/// Starting directory for pickers: the current file's folder, else the
/// process working directory.
#[must_use]
pub fn default_dir(current_file: Option<&Path>) -> PathBuf {
    if let Some(file) = current_file {
        if let Some(parent) = file.parent() {
            if !parent.as_os_str().is_empty() {
                return parent.to_path_buf();
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Read a text file (project open). Errors are human-readable for the UI.
pub fn read_text_file(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

/// Write a text file (project save, EDL/plan export).
pub fn write_text_file(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
    }
    std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Shown (and closing is vetoed) when there are unsaved changes.
pub const UNSAVED_CHANGES_MSG: &str =
    "Unsaved changes — save before opening another project or closing VICUT.";

/// Pure guard predicate: opening/closing with unsaved changes is blocked.
#[must_use]
pub fn dirty_blocks_open(dirty: bool) -> bool {
    dirty
}

/// Open-project flow: native picker → [`EditorState::load_file`].
/// Cancellation is silent; failures land on the status line (never silent).
/// Unsaved changes block the open (before the picker and again after it,
/// in case edits happened while the picker was up) so work is never
/// silently discarded.
pub fn open_project_dialog(editor: Entity<EditorState>, cx: &mut App) {
    if dirty_blocks_open(editor.read(cx).dirty) {
        editor.update(cx, |editor, cx| {
            editor.status = UNSAVED_CHANGES_MSG.to_string();
            cx.notify();
        });
        return;
    }
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Open VICUT project".into()),
    });
    cx.spawn(async move |mut cx| {
        let Ok(Ok(Some(paths))) = receiver.await else {
            return;
        };
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        let outcome = editor
            .update(cx, |editor, cx| {
                if dirty_blocks_open(editor.dirty) {
                    editor.status = UNSAVED_CHANGES_MSG.to_string();
                    cx.notify();
                    return (Err(UNSAVED_CHANGES_MSG.to_string()), Vec::new(), 0);
                }
                let result = editor.load_file(&path);
                let (assets, missing) = match &result {
                    Ok(()) => (
                        editor.assets.clone(),
                        editor.assets.iter().filter(|a| a.missing).count(),
                    ),
                    Err(_) => (Vec::new(), 0),
                };
                cx.notify();
                (result, assets, missing)
            })
            .ok();
        let Some((result, restored, missing_count)) = outcome else {
            return;
        };
        if let Err(message) = result {
            editor
                .update(cx, |editor, cx| {
                    editor.status = message;
                    cx.notify();
                })
                .ok();
            return;
        }
        // Reconnect the persisted bin: re-probe + thumbnail + waveform for
        // every asset whose file is present, so preview/export work right
        // after reopening. Missing files stay flagged for the relink flow.
        let present: Vec<DesktopAsset> = restored
            .into_iter()
            .filter(|a| !a.missing)
            .collect();
        if !present.is_empty() {
            hydrate_assets(editor.clone(), &mut cx, present);
        }
        if missing_count > 0 {
            editor
                .update(cx, |editor, cx| {
                    editor.status = format!(
                        "Opened project — {missing_count} media asset(s) missing; relink from the Browser panel."
                    );
                    cx.notify();
                })
                .ok();
        }
    })
    .detach();
}

/// Save flow: known file + not Save-As writes directly, else native dialog.
/// The `.vicut` extension is appended when the user types a bare name.
pub fn save_project_dialog(editor: Entity<EditorState>, save_as: bool, cx: &mut App) {
    if !save_as {
        if let Some(path) = editor.read(cx).file_path.clone() {
            let failure: Option<String> = editor
                .update(cx, |editor, cx| {
                    let result = editor.save_file(&path);
                    cx.notify();
                    result
                })
                .err();
            if let Some(message) = failure {
                editor.update(cx, |editor, cx| {
                    editor.status = message;
                    cx.notify();
                });
            }
            return;
        }
    }
    let (dir, suggested) = {
        let state = editor.read(cx);
        (
            default_dir(state.file_path.as_deref()),
            suggested_project_name(&state.project.name),
        )
    };
    let receiver = cx.prompt_for_new_path(&dir, Some(suggested.as_str()));
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(path))) = receiver.await else {
            return;
        };
        let path = ensure_project_extension(path);
        let failure = editor
            .update(cx, |editor, cx| {
                let result = editor.save_file(&path);
                cx.notify();
                result
            })
            .ok()
            .and_then(|result| result.err());
        if let Some(message) = failure {
            editor
                .update(cx, |editor, cx| {
                    editor.status = message;
                    cx.notify();
                })
                .ok();
        }
    })
    .detach();
}

/// Media-import flow: native multi-picker → [`EditorState::import_paths`].
pub fn import_media_dialog(editor: Entity<EditorState>, cx: &mut App) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: Some("Import media".into()),
    });
    cx.spawn(async move |mut cx| {
        let Ok(Ok(Some(paths))) = receiver.await else {
            return;
        };
        let outcome = editor
            .update(cx, |editor, cx| {
                let outcome = editor.import_paths(&paths);
                cx.notify();
                outcome
            })
            .ok();
        let Some((assets, _failures)) = outcome else {
            return;
        };
        hydrate_assets(editor.clone(), &mut cx, assets);
    })
    .detach();
}

/// Explorer drop / paste path list: same import + hydration pipeline as the
/// native picker, so dropped files probe and thumbnail exactly like picked
/// ones. Empty drops are ignored.
pub fn import_dropped_media(editor: Entity<EditorState>, paths: Vec<PathBuf>, cx: &mut App) {
    if paths.is_empty() {
        return;
    }
    let (assets, _failures) = editor.update(cx, |editor, cx| {
        let outcome = editor.import_paths(&paths);
        cx.notify();
        outcome
    });
    if assets.is_empty() {
        return;
    }
    cx.spawn(async move |mut cx| {
        hydrate_assets(editor.clone(), &mut cx, assets);
    })
    .detach();
}

/// Background enrichment shared by import, project-open hydration, and
/// asset relink: probe A/V metadata, then decode a bin thumbnail (video
/// frame / still) and waveform peaks (audio-bearing media) per asset,
/// sequentially so statuses stay ordered. Stills skip the probe — they
/// keep the 5s hold by policy. Thumbnail/waveform decode failures are
/// silent (the fallback badge surfaces them); probe failures report on
/// the status line.
pub fn hydrate_assets(editor: Entity<EditorState>, cx: &mut AsyncApp, assets: Vec<DesktopAsset>) {
    // Resolve binaries once (Settings > Engine override honored) instead
    // of re-discovering per asset/stage.
    // `read_with` on an `AsyncApp` returns `Result<R, anyhow::Error>`; a
    // failure here means the editor entity is gone, so surface it through
    // the same bins error the per-asset statuses already report.
    let (bins, hw_accel): (Result<vicut_media::MediaBinaries, String>, bool) = match editor
        .read_with(cx, |state, _cx| {
            (
                state.settings.ffmpeg_path.clone(),
                state.settings.hw_accel != "off",
            )
        }) {
        Ok((ffmpeg_path, hw_accel)) => {
            let override_path = if ffmpeg_path.trim().is_empty() {
                None
            } else {
                Some(std::path::PathBuf::from(&ffmpeg_path))
            };
            (
                vicut_media::MediaBinaries::discover_with_override(override_path.as_deref())
                    .map_err(|error| error.to_string()),
                hw_accel,
            )
        }
        Err(error) => (Err(format!("editor state unavailable: {error}")), false),
    };
    cx.spawn(async move |cx| {
        for asset in assets {
            let is_image = matches!(asset.kind, MediaKind::Image);
            let asset_id = asset.id.clone();
            let name = asset.name.clone();
            let path = asset.path.clone();

            let mut probed: Option<vicut_media::MediaInfo> = None;
            if !is_image {
                let probe_path = path.clone();
                let probe_bins = bins.clone();
                let probe = cx.background_executor().spawn(async move {
                    probe_bins.and_then(|bins| {
                        vicut_media::probe_media(&bins, &probe_path)
                            .map_err(|error| error.to_string())
                    })
                });
                match probe.await {
                    Ok(info) => {
                        editor
                            .update(cx, |editor, cx| {
                                editor.apply_probe_result(&asset_id, &info);
                                editor.status = format!(
                                    "Probed {name}: {:.1}s, {}x{}.",
                                    info.duration_ticks as f64 / 120_000.0,
                                    info.width,
                                    info.height
                                );
                                cx.notify();
                            })
                            .ok();
                        probed = Some(info);
                    }
                    Err(message) => {
                        editor
                            .update(cx, |editor, cx| {
                                editor.status = format!(
                                    "Imported {name} (probe failed: {message}; using 5s placeholder — set an FFmpeg path in Settings > Engine, then re-place the clip)."
                                );
                                cx.notify();
                            })
                            .ok();
                    }
                }
            }

            // Thumbnail: stills always; video when the probe saw a stream.
            // Video thumbnails still decode through the FFmpeg frame
            // source directly (no PNG round-trip); the native
            // Media Foundation preview path does not cover import
            // thumbnails yet.
            let want_thumbnail = is_image || probed.as_ref().is_some_and(|info| info.has_video);
            if want_thumbnail {
                let thumb_path = path.clone();
                let tick = probed.as_ref().map_or(0, |info| (info.duration_ticks / 4).max(0));
                let thumb_bins = bins.clone();
                let thumb_hw = hw_accel;
                let thumbnail = cx.background_executor().spawn(async move {
                    let bins = thumb_bins?;
                    let mut source = vicut_media::FfmpegFrameSource::new_with_hw_accel(bins, thumb_hw);
                    vicut_media::FrameSource::frame_at(
                        &mut source,
                        &thumb_path,
                        tick,
                        Some(crate::media::THUMBNAIL_MAX_WIDTH),
                    )
                    .map_err(|error| error.to_string())
                });
                if let Ok(frame) = thumbnail.await {
                    let thumb_id = asset_id.clone();
                    editor
                        .update(cx, |editor, cx| {
                            editor.apply_thumbnail_result(&thumb_id, frame);
                            cx.notify();
                        })
                        .ok();
                }
            }

            // Waveform peaks for timeline strips (audio-bearing media only).
            if probed.as_ref().is_some_and(|info| info.has_audio) {
                let wave_path = path.clone();
                let duration =
                    probed
                        .as_ref()
                        .and_then(|info| (info.duration_ticks > 0).then_some(info.duration_ticks));
                let wave_bins = bins.clone();
                let waveform = cx.background_executor().spawn(async move {
                    let bins = wave_bins?;
                    vicut_media::waveform_peaks(
                        &bins,
                        &wave_path,
                        crate::media::WAVEFORM_BUCKETS,
                        duration,
                    )
                    .map_err(|error| error.to_string())
                });
                if let Ok(peaks) = waveform.await {
                    let wave_id = asset_id.clone();
                    editor
                        .update(cx, |editor, cx| {
                            editor.apply_waveform_result(&wave_id, peaks);
                            cx.notify();
                        })
                        .ok();
                }
            }
        }
    })
    .detach();
}

/// Relink flow: native single-file picker → [`EditorState::relink_asset`],
/// then background hydration (probe/thumbnail/waveform) for the reconnected
/// asset. Failures land on the status line (never silent).
pub fn relink_asset_dialog(editor: Entity<EditorState>, asset_id: String, cx: &mut App) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Relink media file".into()),
    });
    cx.spawn(async move |mut cx| {
        let Ok(Ok(Some(paths))) = receiver.await else {
            return;
        };
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        let outcome = editor
            .update(cx, |editor, cx| {
                let result = editor.relink_asset(&asset_id, path);
                let asset = match &result {
                    Ok(()) => editor.assets.iter().find(|a| a.id == asset_id).cloned(),
                    Err(_) => None,
                };
                cx.notify();
                (result, asset)
            })
            .ok();
        let Some((result, asset)) = outcome else {
            return;
        };
        match result {
            Ok(()) => {
                if let Some(asset) = asset {
                    hydrate_assets(editor.clone(), &mut cx, vec![asset]);
                }
            }
            Err(message) => {
                editor
                    .update(cx, |editor, cx| {
                        editor.status = message;
                        cx.notify();
                    })
                    .ok();
            }
        }
    })
    .detach();
}

/// Export flow (`kind`: `"edl"` or `"plan"`): snapshot the artifacts first
/// (pure), then ask where to write them.
pub fn export_dialog(editor: Entity<EditorState>, kind: &str, cx: &mut App) {
    let (text, suggested, dir) = {
        let state = editor.read(cx);
        let text = match kind {
            "edl" => state.export_edl(),
            _ => state.export_plan_json(),
        };
        (
            text,
            suggested_export_name(&state.project.name, kind),
            default_dir(state.file_path.as_deref()),
        )
    };
    let receiver = cx.prompt_for_new_path(&dir, Some(suggested.as_str()));
    let kind_label = if kind == "edl" { "EDL" } else { "render plan" }.to_string();
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(path))) = receiver.await else {
            return;
        };
        let outcome = write_text_file(&path, &text);
        editor
            .update(cx, |editor, cx| {
                editor.status = match outcome {
                    Ok(()) => format!("Exported {kind_label} to {}.", path.display()),
                    Err(message) => message,
                };
                cx.notify();
            })
            .ok();
    })
    .detach();
}

/// Ensure a chosen export path ends in `.mp4`.
pub fn ensure_mp4_extension(path: PathBuf) -> PathBuf {
    let has_mp4 = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"));
    if has_mp4 {
        path
    } else {
        path.with_extension("mp4")
    }
}

/// Open the Export modal, seeding the output path from Settings'
/// default export directory (or the project file's folder) + project
/// name when no path was chosen yet this session.
pub fn open_export_modal(editor: Entity<EditorState>, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        if editor.export_output_path.is_none() {
            editor.export_output_path = Some(editor.default_export_output_path());
        }
        editor.show_settings = false;
        editor.show_export_modal = true;
        cx.notify();
    });
}

/// "Change Path…" from the Export modal: native save picker; the choice
/// lands back in the modal (which stays open).
pub fn pick_export_path(editor: Entity<EditorState>, cx: &mut App) {
    let (suggested, dir) = {
        let state = editor.read(cx);
        let current = state.default_export_output_path();
        let dir = current
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| default_dir(state.file_path.as_deref()));
        let name = current
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| suggested_export_name(&state.project.name, "mp4"));
        (name, dir)
    };
    let receiver = cx.prompt_for_new_path(&dir, Some(suggested.as_str()));
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(path))) = receiver.await else {
            return;
        };
        let path = ensure_mp4_extension(path);
        editor
            .update(cx, |editor, cx| {
                editor.export_output_path = Some(path);
                cx.notify();
            })
            .ok();
    })
    .detach();
}

/// "Load .cube…" from Inspector → Effects: native open picker; the file
/// is read + parsed off the UI thread and lands as an undoable LUT
/// effect on the clip. Every failure surfaces in the editor status line
/// (never silently ignored); cancelling the picker is a no-op.
pub fn pick_lut_file(editor: Entity<EditorState>, track_id: String, clip_id: String, cx: &mut App) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Load .cube LUT".into()),
    });
    cx.spawn(async move |cx| {
        let outcome = match receiver.await {
            Ok(Ok(Some(mut paths))) if !paths.is_empty() => {
                let path = paths.remove(0);
                cx.background_executor()
                    .spawn(async move {
                        let text = std::fs::read_to_string(&path)
                            .map_err(|err| format!("couldn't read LUT file: {err}"))?;
                        let lut = vicut_engine_api::parse_cube(&text)
                            .map_err(|err| format!("invalid .cube file: {err}"))?;
                        Ok::<vicut_core::LutData, String>(vicut_core::LutData {
                            size: lut.size,
                            table: lut.data,
                            title: path.file_stem().map(|s| s.to_string_lossy().into_owned()),
                        })
                    })
                    .await
            }
            Ok(Ok(_)) => return, // user cancelled
            Ok(Err(err)) => Err(format!("file picker failed: {err}")),
            Err(err) => Err(format!("file picker closed unexpectedly: {err}")),
        };
        editor
            .update(cx, |editor, cx| {
                match outcome {
                    Ok(data) => {
                        if let Err(message) = editor.set_clip_lut(&track_id, &clip_id, Some(data)) {
                            editor.status = message;
                        }
                    }
                    Err(message) => editor.status = message,
                }
                cx.notify();
            })
            .ok();
    })
    .detach();
}

/// Open the system file manager with `path` selected, off the UI thread.
/// Failures surface in the editor status line (never silently ignored).
pub fn open_output_folder(editor: Entity<EditorState>, path: PathBuf, cx: &mut App) {
    cx.spawn(async move |cx| {
        let outcome = cx
            .background_executor()
            .spawn(async move { reveal_in_file_manager(&path) })
            .await;
        editor
            .update(cx, |editor, cx| {
                if let Err(message) = outcome {
                    editor.status = format!("Couldn't open output folder: {message}");
                }
                cx.notify();
            })
            .ok();
    })
    .detach();
}

/// Reveal `path` in the OS file manager (Explorer `/select` on Windows,
/// Finder `-R` on macOS, `xdg-open` of the parent elsewhere).
fn reveal_in_file_manager(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!(
            "{} does not exist (the export may have been moved or deleted)",
            path.display()
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer exits 1 even on success, so spawn-and-forget: only a
        // genuine spawn failure (no explorer on PATH) is an error.
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .creation_flags(0x0800_0000)
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("could not launch Explorer: {err}"))
    }
    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .status()
            .map_err(|err| format!("could not launch Finder: {err}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("Finder exited with {status}"))
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = path.parent().unwrap_or(path);
        let status = std::process::Command::new("xdg-open")
            .arg(dir)
            .status()
            .map_err(|err| format!("could not launch xdg-open: {err}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("xdg-open exited with {status}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_sane_names() {
        assert_eq!(suggested_project_name("My Cut!"), "My Cut_.vicut");
        assert_eq!(suggested_project_name("  "), "untitled.vicut");
        assert_eq!(suggested_export_name("My Cut", "edl"), "My Cut.edl");
        assert_eq!(
            suggested_export_name("My Cut", "plan"),
            "My Cut.render-plan.json"
        );
    }

    #[test]
    fn extension_helpers() {
        assert!(has_project_extension(Path::new("a.VICUT")));
        assert!(!has_project_extension(Path::new("a.json")));
        assert_eq!(
            ensure_project_extension(PathBuf::from("cut")),
            PathBuf::from("cut.vicut")
        );
        assert_eq!(
            ensure_project_extension(PathBuf::from("cut.vicut")),
            PathBuf::from("cut.vicut")
        );
    }

    #[test]
    fn dirty_guard_blocks_open_and_close() {
        assert!(dirty_blocks_open(true));
        assert!(!dirty_blocks_open(false));
    }

    #[test]
    fn round_trips_text_files() {
        let path = std::env::temp_dir().join("vicut_dialog_test.vicut");
        write_text_file(&path, "hello").expect("write");
        assert_eq!(read_text_file(&path).expect("read"), "hello");
        std::fs::remove_file(&path).ok();
    }
}
