//! Project I/O for the headless CLI.
//!
//! The `.vicut` document parser is the shared [`vicut_core::project_io`]
//! implementation (the same one the desktop app uses); this module only adds
//! file reading and the CLI's validate-or-not policy.

use anyhow::{Context, Result};
use std::path::Path;

pub use vicut_core::project_io::LoadedProject;

/// Load a project and fail if it does not validate. Used by commands that
/// need a usable document (inspect/edl/render-plan/export).
pub fn load_project(path: &Path) -> Result<LoadedProject> {
    let loaded = load_project_raw(path)?;
    let errors = loaded.project.validate_all();
    if !errors.is_empty() {
        anyhow::bail!(
            "project validation failed: {}",
            errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
    Ok(loaded)
}

/// Load a project without validating it, so `validate` can report the
/// problems instead of bailing before it ever sees the document.
pub fn load_project_raw(path: &Path) -> Result<LoadedProject> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read project file: {}", path.display()))?;
    vicut_core::project_io::parse_json(&text)
        .with_context(|| format!("invalid project file: {}", path.display()))
}
