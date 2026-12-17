//! `.vicutpack` self-contained portable project bundler (Phase 7).

use std::fs;
use std::path::{Path, PathBuf};

use vicut_engine_api::{EngineError, EngineResult};

/// Summary of one bundled `.vicutpack` directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackManifest {
    pub pack_dir: PathBuf,
    pub project_file: PathBuf,
    pub copied_assets: usize,
    pub total_bytes: u64,
}

/// Bundle a project JSON string and its referenced media files into `pack_dir`
/// (`project.vicut`, `manifest.txt`, and `media/<filename>`).
pub fn bundle_vicutpack(
    pack_dir: &Path,
    project_json: &str,
    media_paths: &[&Path],
) -> EngineResult<PackManifest> {
    if project_json.trim().is_empty() {
        return Err(EngineError::InvalidArgument(
            "project JSON must not be empty",
        ));
    }
    let media_dir = pack_dir.join("media");
    fs::create_dir_all(&media_dir)
        .map_err(|e| EngineError::BackendFailure(format!("create .vicutpack dir: {e}")))?;

    let project_file = pack_dir.join("project.vicut");
    fs::write(&project_file, project_json)
        .map_err(|e| EngineError::BackendFailure(format!("write project.vicut: {e}")))?;

    let mut copied_assets = 0usize;
    let mut total_bytes = project_json.len() as u64;
    let mut manifest_lines = vec![format!("project.vicut\t{}", project_json.len())];

    for src in media_paths {
        if !src.is_file() {
            return Err(EngineError::BackendFailure(format!(
                "missing media file for .vicutpack: {}",
                src.display()
            )));
        }
        let Some(file_name) = src.file_name() else {
            continue;
        };
        let dst = media_dir.join(file_name);
        let bytes = fs::copy(src, &dst).map_err(|e| {
            EngineError::BackendFailure(format!("copy {} to .vicutpack: {e}", src.display()))
        })?;
        copied_assets += 1;
        total_bytes = total_bytes.saturating_add(bytes);
        manifest_lines.push(format!("media/{}\t{bytes}", file_name.to_string_lossy()));
    }

    fs::write(pack_dir.join("manifest.txt"), manifest_lines.join("\n"))
        .map_err(|e| EngineError::BackendFailure(format!("write manifest.txt: {e}")))?;

    Ok(PackManifest {
        pack_dir: pack_dir.to_path_buf(),
        project_file,
        copied_assets,
        total_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundles_project_and_media_into_vicutpack() {
        let dir = std::env::temp_dir().join("vicut_pack_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let src_media = dir.join("clip.bin");
        fs::write(&src_media, b"12345678").unwrap();

        let pack_dir = dir.join("demo.vicutpack");
        let manifest =
            bundle_vicutpack(&pack_dir, r#"{"name":"Demo"}"#, &[src_media.as_path()]).unwrap();
        assert_eq!(manifest.copied_assets, 1);
        assert!(manifest.project_file.is_file());
        assert!(pack_dir.join("media/clip.bin").is_file());
        assert!(pack_dir.join("manifest.txt").is_file());
        let _ = fs::remove_dir_all(&dir);
    }
}
