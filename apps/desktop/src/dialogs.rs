//! Native file dialogs and the in-app Export sheet.
//!
//! Open/save/import/export all go through the OS picker
//! ([`gpui::App::prompt_for_paths`] / `prompt_for_new_path`), so the
//! desktop honors native favorites, network shares, and sandboxes. The pure
//! helpers below (extensions, suggested names, sync read/write) stay
//! UI-free and unit-tested. [`ExportModal`] is the CapCut-style MP4 export
//! sheet rendered by the shell; it exposes only real export options and
//! writes through existing editor methods.

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, AsyncApp, Entity, FontWeight, IntoElement, PathPromptOptions, RenderOnce,
    SharedString, Window, div, prelude::*, px, relative,
};

use crate::components::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName, Label,
    Section, Segmented,
};
use crate::editor::EditorState;
use crate::media::{DesktopAsset, MediaKind};
use crate::theme::{ActiveTheme, SemanticColors};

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
#[must_use]
pub fn unsaved_changes_msg(locale: vicut_text::Locale) -> &'static str {
    vicut_text::translate(vicut_text::StrKey::UnsavedChanges, locale)
}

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
    open_project_dialog_with(editor, cx, |_| {});
}

/// Open-project flow with a completion hook called only when a project
/// file actually loads (keeps the launcher open if the user cancels).
pub fn open_project_dialog_with(
    editor: Entity<EditorState>,
    cx: &mut App,
    on_opened: impl FnOnce(&mut AsyncApp) + 'static,
) {
    let locale = editor.read(cx).settings.locale();
    if dirty_blocks_open(editor.read(cx).dirty) {
        editor.update(cx, |editor, cx| {
            editor.status = unsaved_changes_msg(locale).to_string();
            cx.notify();
        });
        return;
    }
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(vicut_text::translate(vicut_text::StrKey::OpenProjectPrompt, locale).into()),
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
                    editor.status = unsaved_changes_msg(editor.settings.locale()).to_string();
                    cx.notify();
                    return (
                        Err(unsaved_changes_msg(editor.settings.locale()).to_string()),
                        Vec::new(),
                        0,
                    );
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
        on_opened(&mut cx);
        hydrate_after_open(editor, restored, missing_count, &mut cx);
    })
    .detach();
}

/// Open a known `.vicut` path directly (e.g. from the Home recent list) and
/// hydrate its present media assets. Returns `true` when the project opened.
pub fn open_project_at(editor: Entity<EditorState>, path: PathBuf, cx: &mut App) -> bool {
    let (result, restored, missing_count) = editor.update(cx, |editor, cx| {
        if dirty_blocks_open(editor.dirty) {
            let msg = unsaved_changes_msg(editor.settings.locale()).to_string();
            editor.status = msg.clone();
            cx.notify();
            return (Err(msg), Vec::new(), 0);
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
    });
    if let Err(message) = result {
        editor.update(cx, |editor, cx| {
            editor.status = message;
            cx.notify();
        });
        return false;
    }
    cx.spawn(async move |mut cx| {
        hydrate_after_open(editor, restored, missing_count, &mut cx);
    })
    .detach();
    true
}

fn hydrate_after_open(
    editor: Entity<EditorState>,
    restored: Vec<DesktopAsset>,
    missing_count: usize,
    cx: &mut AsyncApp,
) {
    // Reconnect the persisted bin: re-probe + thumbnail + waveform for
    // every asset whose file is present, so preview/export work right
    // after reopening. Missing files stay flagged for the relink flow.
    let present: Vec<DesktopAsset> = restored.into_iter().filter(|a| !a.missing).collect();
    if !present.is_empty() {
        hydrate_assets(editor.clone(), cx, present);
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
    let locale = editor.read(cx).settings.locale();
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: Some(vicut_text::translate(vicut_text::StrKey::ImportMedia, locale).into()),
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
    let locale = editor.read(cx).settings.locale();
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(vicut_text::translate(vicut_text::StrKey::RelinkMediaFile, locale).into()),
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

/// Export flow (`kind`: `"edl"`, `"plan"`, `"fcpxml"`, or `"otio"`): snapshot
/// the artifacts first (pure), then ask where to write them.
pub fn export_dialog(editor: Entity<EditorState>, kind: &str, cx: &mut App) {
    let (text, suggested, dir) = {
        let state = editor.read(cx);
        let text = match kind {
            "edl" => state.export_edl(),
            "fcpxml" => vicut_export::to_fcpxml(&state.project),
            "otio" => vicut_export::to_otio_json(&state.project),
            _ => state.export_plan_json(),
        };
        (
            text,
            suggested_export_name(&state.project.name, kind),
            default_dir(state.file_path.as_deref()),
        )
    };
    let receiver = cx.prompt_for_new_path(&dir, Some(suggested.as_str()));
    let kind_label = match kind {
        "edl" => "EDL",
        "fcpxml" => "FCPXML",
        "otio" => "OTIO",
        _ => "render plan",
    }
    .to_string();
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

/// Bundle the active project and all present media assets into a portable
/// `.vicutpack` directory.
pub fn bundle_vicutpack_dialog(editor: Entity<EditorState>, cx: &mut App) {
    let (project_json, media_paths, suggested, dir) = {
        let state = editor.read(cx);
        let json = state.to_json();
        let paths: Vec<PathBuf> = state
            .assets
            .iter()
            .filter(|a| !a.missing && a.path.is_file())
            .map(|a| a.path.clone())
            .collect();
        let name = format!("{}.vicutpack", suggested_project_name(&state.project.name));
        (json, paths, name, default_dir(state.file_path.as_deref()))
    };
    let receiver = cx.prompt_for_new_path(&dir, Some(suggested.as_str()));
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(pack_dir))) = receiver.await else {
            return;
        };
        let result = cx
            .background_executor()
            .spawn(async move {
                let refs: Vec<&Path> = media_paths.iter().map(PathBuf::as_path).collect();
                vicut_export::bundle_vicutpack(&pack_dir, &project_json, &refs)
            })
            .await;
        editor
            .update(cx, |editor, cx| {
                editor.status = match result {
                    Ok(manifest) => format!(
                        "Bundled {} asset(s) into {}.",
                        manifest.copied_assets,
                        manifest.pack_dir.display()
                    ),
                    Err(err) => format!(".vicutpack failed: {err}"),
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

// ---------------------------------------------------------------------------
// Export sheet (CapCut-style)
// ---------------------------------------------------------------------------

/// Short segment label for an export preset; the full preset name is shown
/// under the control. Every preset maps 1:1 to the real
/// [`vicut_media::ExportPreset`].
fn preset_short_label(preset: vicut_media::ExportPreset) -> &'static str {
    use vicut_media::ExportPreset;
    match preset {
        ExportPreset::YouTube1080p => "1080p",
        ExportPreset::Reels916 => "9:16",
        ExportPreset::Lightweight720p => "720p",
        ExportPreset::MatchProject => "Project",
    }
}

/// `mm:ss` (or `h:mm:ss`) for a tick duration, rounded to the nearest second.
fn format_duration_ticks(ticks: i64) -> String {
    let total = vicut_media::ticks_to_seconds(ticks.max(0)).round() as i64;
    let (hours, minutes, seconds) = (total / 3600, total % 3600 / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// Close the Export sheet; a running export (if any) keeps going and its
/// progress stays on the status line.
fn close_export_modal(editor: Entity<EditorState>, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        editor.show_export_modal = false;
        cx.notify();
    });
}

/// Start the MP4 export at the path the sheet shows. A refusal (export
/// already running, missing FFmpeg, empty timeline) lands on the status
/// line, never silently.
fn request_export_start(editor: Entity<EditorState>, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        let path = editor.default_export_output_path();
        if let Err(message) = editor.start_mp4_export(&path, cx) {
            editor.status = message;
        }
        cx.notify();
    });
}

/// Ask the running export to stop; the poller reports the outcome and
/// clears the running state.
fn request_export_cancel(editor: Entity<EditorState>, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        editor.cancel_export();
        cx.notify();
    });
}

fn export_value(colors: SemanticColors, text: impl Into<SharedString>) -> AnyElement {
    div()
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(colors.foreground)
        .child(text.into())
        .into_any_element()
}

fn export_meta_row(colors: SemanticColors, label: &'static str, value: AnyElement) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_size(px(11.0))
                .text_color(colors.muted_foreground)
                .child(label),
        )
        .child(value)
        .into_any_element()
}

/// Everything the Export sheet reads from the editor for one frame,
/// copied out of the entity so click handlers can capture owned values.
struct ExportSnapshot {
    exporting: bool,
    fraction: f32,
    outcome: Option<Result<PathBuf, String>>,
    preset: vicut_media::ExportPreset,
    output_path: PathBuf,
    effective: vicut_media::ExportSettings,
    duration_ticks: i64,
}

impl ExportSnapshot {
    fn read(state: &EditorState) -> Self {
        // Same base the export engine receives: the project canvas and
        // frame rate, then the selected preset's overrides on top.
        let base = vicut_media::ExportSettings {
            width: state.project.width,
            height: state.project.height,
            fps_num: state.project.fps.numerator,
            fps_den: state.project.fps.denominator.max(1),
            ..vicut_media::ExportSettings::default()
        };
        let preset = state.export_preset;
        Self {
            exporting: state.export_state.is_some(),
            fraction: state.export_progress_fraction().unwrap_or(0.0),
            outcome: state.export_outcome.clone(),
            preset,
            output_path: state.default_export_output_path(),
            effective: preset.apply(base),
            duration_ticks: crate::timeline_state::project_duration_ticks(&state.project),
        }
    }
}

/// CapCut-style MP4 export sheet: a header with the export icon and close
/// button, settings sections next to a live summary (two columns on wide
/// viewports, one when narrow), running/success/error states, and a footer
/// with the real export actions.
#[derive(IntoElement)]
pub(crate) struct ExportModal {
    editor: Entity<EditorState>,
}

impl ExportModal {
    pub(crate) fn new(editor: Entity<EditorState>) -> Self {
        Self { editor }
    }
}

impl RenderOnce for ExportModal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = window.theme();
        let colors = theme.colors;
        let radii = theme.radii;
        let viewport = window.viewport_size();
        let viewport_width: f32 = viewport.width.into();
        let viewport_height: f32 = viewport.height.into();
        let modal_width = (viewport_width - 48.0).clamp(320.0, 760.0);
        let modal_height = (viewport_height - 48.0).clamp(240.0, 720.0);
        let wide = modal_width >= 600.0;

        let editor = self.editor;
        let snapshot = {
            let state = editor.read(cx);
            ExportSnapshot::read(&state)
        };
        let locale = editor.read(cx).settings.locale();
        let t = |key: vicut_text::StrKey| vicut_text::translate(key, locale);
        let active_preset = vicut_media::ExportPreset::all()
            .iter()
            .position(|preset| *preset == snapshot.preset)
            .unwrap_or(0);
        let success_path = match &snapshot.outcome {
            Some(Ok(path)) => Some(path.clone()),
            _ => None,
        };

        // ---- header ----
        let header_close = editor.clone();
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(48.0))
            .px_4()
            .border_b_1()
            .border_color(colors.border)
            .child(Icon::new(IconName::Export).size(16.0).color(colors.primary))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t(vicut_text::StrKey::Export)),
            )
            .child(Badge::new("MP4").variant(BadgeVariant::Outline))
            .child(div().flex_1())
            .child(
                IconButton::new(
                    "export-modal-close",
                    IconName::Close,
                    t(vicut_text::StrKey::CloseExport),
                )
                .on_click(move |_, _, cx| close_export_modal(header_close.clone(), cx)),
            );

        // ---- settings sections (left column) ----
        let preset_editor = editor.clone();
        let preset_control = Segmented::new(
            "export-preset",
            vicut_media::ExportPreset::all().map(preset_short_label),
            active_preset,
        )
        .on_select(move |index, _, cx| {
            if let Some(preset) = vicut_media::ExportPreset::all().get(index).copied() {
                preset_editor.update(cx, |editor, cx| {
                    editor.export_preset = preset;
                    cx.notify();
                });
            }
        });

        let format_section = Section::new("export-section-format", t(vicut_text::StrKey::Format))
            .child(export_meta_row(
                colors,
                t(vicut_text::StrKey::Container),
                Badge::new("MP4")
                    .variant(BadgeVariant::Outline)
                    .into_any_element(),
            ))
            .child(export_meta_row(
                colors,
                t(vicut_text::StrKey::VideoTab),
                export_value(colors, snapshot.effective.video_codec.clone()),
            ))
            .child(export_meta_row(
                colors,
                t(vicut_text::StrKey::AudioTab),
                export_value(colors, snapshot.effective.audio_codec.to_uppercase()),
            ));

        let resolution_section = Section::new(
            "export-section-resolution",
            t(vicut_text::StrKey::Resolution),
        )
        .child(preset_control)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Badge::new(format!(
                        "{}×{}",
                        snapshot.effective.width, snapshot.effective.height
                    ))
                    .variant(BadgeVariant::Secondary),
                )
                .child(Label::new(snapshot.preset.label()).muted()),
        );

        let quality_section =
            Section::new("export-section-quality", t(vicut_text::StrKey::Quality))
                .child(export_meta_row(
                    colors,
                    t(vicut_text::StrKey::RateControl),
                    export_value(colors, format!("CRF {}", snapshot.effective.crf)),
                ))
                .child(export_meta_row(
                    colors,
                    t(vicut_text::StrKey::EncoderPreset),
                    export_value(colors, snapshot.effective.preset.clone()),
                ))
                .child(export_meta_row(
                    colors,
                    t(vicut_text::StrKey::AudioBitrate),
                    export_value(
                        colors,
                        format!("{} kbps", snapshot.effective.audio_bitrate_kbps),
                    ),
                ))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(colors.muted_foreground)
                        .child(t(vicut_text::StrKey::ConstantQualityHint)),
                );

        let change_path_editor = editor.clone();
        let output_section = Section::new("export-section-output", t(vicut_text::StrKey::Output))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(28.0))
                            .px_2()
                            .rounded(radii.sm)
                            .border_1()
                            .border_color(colors.border)
                            .bg(colors.muted)
                            .child(
                                Icon::new(IconName::FolderOpen)
                                    .size(14.0)
                                    .color(colors.muted_foreground),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.0))
                                    .text_color(colors.foreground)
                                    .child(snapshot.output_path.display().to_string()),
                            ),
                    )
                    .child(
                        Button::new("export-change-path", t(vicut_text::StrKey::ChangePath))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Secondary)
                            .on_click(move |_, _, cx| {
                                pick_export_path(change_path_editor.clone(), cx);
                            }),
                    ),
            );

        // ---- summary (right column) ----
        let status = if snapshot.exporting {
            (
                format!(
                    "{} {:.0}%",
                    t(vicut_text::StrKey::Exporting),
                    snapshot.fraction * 100.0
                ),
                colors.info,
            )
        } else {
            match &snapshot.outcome {
                Some(Ok(_)) => (t(vicut_text::StrKey::Completed).to_string(), colors.success),
                Some(Err(message)) if message == "cancelled" => (
                    t(vicut_text::StrKey::Cancelled).to_string(),
                    colors.muted_foreground,
                ),
                Some(Err(_)) => (
                    t(vicut_text::StrKey::Failed).to_string(),
                    colors.destructive,
                ),
                None => (
                    t(vicut_text::StrKey::Ready).to_string(),
                    colors.muted_foreground,
                ),
            }
        };
        let summary = div()
            .flex()
            .flex_col()
            .gap_2()
            .when(wide, |this| this.w(px(224.0)).flex_none())
            .when(!wide, |this| this.w_full())
            .rounded(radii.md)
            .border_1()
            .border_color(colors.border)
            .bg(colors.panel)
            .p_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t(vicut_text::StrKey::Summary)),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(status.1)
                            .child(status.0),
                    ),
            )
            .child(export_meta_row(
                colors,
                t(vicut_text::StrKey::Resolution),
                export_value(
                    colors,
                    format!("{}×{}", snapshot.effective.width, snapshot.effective.height),
                ),
            ))
            .child(export_meta_row(
                colors,
                t(vicut_text::StrKey::FrameRate),
                export_value(
                    colors,
                    format!(
                        "{}/{} fps",
                        snapshot.effective.fps_num, snapshot.effective.fps_den
                    ),
                ),
            ))
            .child(export_meta_row(
                colors,
                t(vicut_text::StrKey::Duration),
                export_value(colors, format_duration_ticks(snapshot.duration_ticks)),
            ))
            .child(export_meta_row(
                colors,
                t(vicut_text::StrKey::Output),
                export_value(
                    colors,
                    snapshot
                        .output_path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| snapshot.output_path.display().to_string()),
                ),
            ));

        // ---- running state ----
        let progress_body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t(vicut_text::StrKey::ExportingMp4)),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors.primary)
                            .child(format!("{:.0}%", snapshot.fraction * 100.0)),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(6.0))
                    .w_full()
                    .rounded_full()
                    .bg(colors.muted)
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(colors.primary)
                            .w(relative(snapshot.fraction)),
                    ),
            )
            .child(
                Label::new(format!(
                    "{} {}",
                    t(vicut_text::StrKey::Writing),
                    snapshot.output_path.display()
                ))
                .muted(),
            )
            .child(
                Label::new(format!(
                    "{} {}",
                    t(vicut_text::StrKey::TimelineDuration),
                    format_duration_ticks(snapshot.duration_ticks)
                ))
                .muted(),
            )
            .into_any_element();

        // ---- finished states ----
        let outcome_body = match &snapshot.outcome {
            Some(Ok(path)) => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors.success)
                            .child(t(vicut_text::StrKey::ExportComplete)),
                    )
                    .child(Label::new(path.display().to_string()).muted())
                    .into_any_element(),
            ),
            Some(Err(message)) if message == "cancelled" => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(t(vicut_text::StrKey::ExportCancelled)),
                    )
                    .into_any_element(),
            ),
            Some(Err(message)) => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .rounded(radii.md)
                    .border_1()
                    .border_color(colors.destructive.opacity(0.35))
                    .bg(colors.destructive.opacity(0.08))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors.destructive)
                            .child(t(vicut_text::StrKey::ExportFailed)),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(colors.destructive)
                            .child(message.clone()),
                    )
                    .into_any_element(),
            ),
            None => None,
        };

        // ---- body ----
        let settings_column = div()
            .flex()
            .flex_col()
            .gap_2()
            .min_w_0()
            .when(wide, |this| this.flex_1())
            .child(format_section)
            .child(resolution_section)
            .child(quality_section)
            .child(output_section);
        let body = if snapshot.exporting {
            progress_body
        } else if let Some(outcome) = outcome_body {
            outcome
        } else {
            div()
                .flex()
                .when(wide, |this| this.flex_row().items_start().gap_4())
                .when(!wide, |this| this.flex_col().gap_4())
                .child(settings_column)
                .child(summary)
                .into_any_element()
        };

        // ---- footer ----
        let close_footer = editor.clone();
        let cancel_footer = editor.clone();
        let start_footer = editor.clone();
        let folder_footer = editor.clone();
        let secondary_label = if snapshot.outcome.is_some() {
            t(vicut_text::StrKey::Close)
        } else {
            t(vicut_text::StrKey::Cancel)
        };
        let footer = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(colors.border)
            .child(div().flex_1())
            .child(if snapshot.exporting {
                Button::new("export-cancel-run", t(vicut_text::StrKey::CancelExport))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Destructive)
                    .on_click(move |_, _, cx| request_export_cancel(cancel_footer.clone(), cx))
            } else {
                Button::new("export-cancel", secondary_label)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .on_click(move |_, _, cx| close_export_modal(close_footer.clone(), cx))
            })
            .when_some(success_path, |this, path| {
                this.child(
                    Button::new(
                        "export-open-folder",
                        t(vicut_text::StrKey::OpenOutputFolder),
                    )
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Secondary)
                    .on_click(move |_, _, cx| {
                        open_output_folder(folder_footer.clone(), path.clone(), cx);
                    }),
                )
            })
            .child(
                Button::new("export-start", t(vicut_text::StrKey::Export))
                    .size(ButtonSize::Small)
                    .disabled(snapshot.exporting)
                    .on_click(move |_, _, cx| request_export_start(start_footer.clone(), cx)),
            );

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
            // A modal scrim must own the pointer: clicks outside the card
            // never reach the surface behind it.
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.prevent_default()
            })
            .child(
                div()
                    .id("export-modal-card")
                    .flex()
                    .flex_col()
                    .w(px(modal_width))
                    .max_h(px(modal_height))
                    .rounded(radii.lg)
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.popover)
                    .text_color(colors.popover_foreground)
                    .overflow_hidden()
                    .child(header)
                    .child(
                        div()
                            .id("export-modal-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_4()
                            .child(body),
                    )
                    .child(footer),
            )
    }
}

/// "Load .cube…" from Inspector → Effects: native open picker; the file
/// is read + parsed off the UI thread and lands as an undoable LUT
/// effect on the clip. Every failure surfaces in the editor status line
/// (never silently ignored); cancelling the picker is a no-op.
pub fn pick_lut_file(editor: Entity<EditorState>, track_id: String, clip_id: String, cx: &mut App) {
    let locale = editor.read(cx).settings.locale();
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(vicut_text::translate(vicut_text::StrKey::LutLoad, locale).into()),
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
    fn formats_export_durations() {
        assert_eq!(format_duration_ticks(0), "00:00");
        assert_eq!(format_duration_ticks(-5), "00:00");
        assert_eq!(format_duration_ticks(240_000), "00:02");
        assert_eq!(
            format_duration_ticks(3 * 3600 * 120_000 + 61 * 120_000),
            "3:01:01"
        );
    }

    #[test]
    fn preset_segment_labels_follow_preset_order() {
        let labels: Vec<&str> = vicut_media::ExportPreset::all()
            .into_iter()
            .map(preset_short_label)
            .collect();
        assert_eq!(labels, ["1080p", "9:16", "720p", "Project"]);
    }

    #[test]
    fn round_trips_text_files() {
        let path = std::env::temp_dir().join("vicut_dialog_test.vicut");
        write_text_file(&path, "hello").expect("write");
        assert_eq!(read_text_file(&path).expect("read"), "hello");
        std::fs::remove_file(&path).ok();
    }
}
