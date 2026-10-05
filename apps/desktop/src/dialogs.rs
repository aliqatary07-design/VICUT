//! Native file dialogs — thin wrappers over GPUI platform prompts.
//!
//! Open/save/import/export all go through the OS picker
//! ([`gpui::App::prompt_for_paths`] / `prompt_for_new_path`), so the
//! desktop honors native favorites, network shares, and sandboxes. The pure
//! helpers below (extensions, suggested names, sync read/write) stay
//! UI-free and unit-tested.

use std::path::{Path, PathBuf};

use gpui::{App, Entity, PathPromptOptions};

use crate::editor::EditorState;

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

/// Open-project flow: native picker → [`EditorState::load_file`].
/// Cancellation is silent; failures land on the status line (never silent).
pub fn open_project_dialog(editor: Entity<EditorState>, cx: &mut App) {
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
        let failure = editor
            .update(&mut cx, |editor, cx| {
                let result = editor.load_file(&path);
                cx.notify();
                result
            })
            .ok()
            .and_then(|result| result.err());
        if let Some(message) = failure {
            editor
                .update(&mut cx, |editor, cx| {
                    editor.status = message;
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
    cx.spawn(async move |mut cx| {
        let Ok(Ok(Some(path))) = receiver.await else {
            return;
        };
        let path = ensure_project_extension(path);
        let failure = editor
            .update(&mut cx, |editor, cx| {
                let result = editor.save_file(&path);
                cx.notify();
                result
            })
            .ok()
            .and_then(|result| result.err());
        if let Some(message) = failure {
            editor
                .update(&mut cx, |editor, cx| {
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
        editor
            .update(&mut cx, |editor, cx| {
                editor.import_paths(&paths);
                cx.notify();
            })
            .ok();
    })
    .detach();
}

/// Export flow (`kind`: `"edl"` or `"plan"`): snapshot the artifacts first
/// (pure), then ask where to write them.
pub fn export_dialog(editor: Entity<EditorState>, kind: &str, cx: &mut App) {
    let state = editor.read(cx);
    let text = match kind {
        "edl" => state.export_edl(),
        _ => state.export_plan_json(),
    };
    let suggested = suggested_export_name(&state.project.name, kind);
    let dir = default_dir(state.file_path.as_deref());
    drop(state);
    let receiver = cx.prompt_for_new_path(&dir, Some(suggested.as_str()));
    let kind_label = if kind == "edl" { "EDL" } else { "render plan" }.to_string();
    cx.spawn(async move |mut cx| {
        let Ok(Ok(Some(path))) = receiver.await else {
            return;
        };
        let outcome = write_text_file(&path, &text);
        editor
            .update(&mut cx, |editor, cx| {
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
    fn round_trips_text_files() {
        let path = std::env::temp_dir().join("vicut_dialog_test.vicut");
        write_text_file(&path, "hello").expect("write");
        assert_eq!(read_text_file(&path).expect("read"), "hello");
        std::fs::remove_file(&path).ok();
    }
}
