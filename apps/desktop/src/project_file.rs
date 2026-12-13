//! VICUT project files for the desktop app.
//!
//! The canonical `.vicut` document parse/serialize/migrate/validate logic
//! lives in the shared [`vicut_core::project_io`] module (the same code the
//! headless CLI uses). This module is the desktop facade:
//!
//! - re-exports the document types and JSON serializers callers use,
//! - reads/writes the desktop media bin (`desktopAssets` records) that the
//!   pure core model has no concept of,
//! - wraps [`vicut_core::project_io::load_value`] so a loaded file is the
//!   editable project plus its [`DocExtras`] sidecar and rebuilt bin assets.
//!
//! Web-only payloads the Rust core has no fields for (`ducking`, `audioFx`,
//! compound-child render extras, unknown future keys) are preserved by the
//! core sidecar, so a web → desktop → web round-trip stays lossless.

use serde_json::Value;
use vicut_core::Project;

use crate::media::{AssetRecord, DesktopAsset, MediaKind};

pub use vicut_core::project_io::{
    DocExtras, ProjectFileError, caption_style_to_json, effect_to_json, keyframes_to_json,
    text_style_to_json, time_map_to_json, transform_to_json,
};

/// A parsed project file: the editable core document, its sidecar, and the
/// persisted desktop media bin.
#[derive(Clone, Debug)]
pub struct LoadedProject {
    pub project: Project,
    pub extras: DocExtras,
    /// Persisted desktop media bin (empty for web-written files). Assets are
    /// rebuilt with probe fields blank and `missing` set from disk state;
    /// background hydration re-measures them after open.
    pub assets: Vec<DesktopAsset>,
}

/// Parse a project file, restoring the desktop media bin beside it.
///
/// Document parsing/migration/validation is the shared
/// [`vicut_core::project_io`] implementation; only `desktopAssets` is
/// handled here.
pub fn load_json(text: &str) -> Result<LoadedProject, ProjectFileError> {
    let root: Value =
        serde_json::from_str(text).map_err(|e| ProjectFileError::Parse(e.to_string()))?;
    let loaded = vicut_core::project_io::load_value(&root)?;
    let doc = vicut_core::project_io::project_document(&root)?;
    // Desktop media bin: envelope sibling first, project-doc key as fallback.
    // Absent in web-written files — those open with an empty bin.
    let records = root
        .as_object()
        .and_then(|envelope| parse_asset_records(envelope.get("desktopAssets")))
        .or_else(|| parse_asset_records(doc.get("desktopAssets")))
        .unwrap_or_default();
    Ok(LoadedProject {
        project: loaded.project,
        extras: loaded.extras,
        assets: records.into_iter().map(DesktopAsset::from_record).collect(),
    })
}

/// Serialize a project plus the desktop media bin.
///
/// The document envelope comes from [`vicut_core::project_io::save_json_value`];
/// the bin is added as `desktopAssets` records (omitted when empty, so files
/// saved without a bin stay byte-identical to the web shape).
pub fn save_json_with_assets(
    project: &Project,
    extras: &DocExtras,
    assets: &[AssetRecord],
) -> String {
    let mut envelope = vicut_core::project_io::save_json_value(project, extras);
    if !assets.is_empty()
        && let Some(obj) = envelope.as_object_mut()
    {
        let records: Vec<Value> = assets.iter().map(asset_record_to_json).collect();
        obj.insert("desktopAssets".to_string(), Value::Array(records));
    }
    serde_json::to_string_pretty(&envelope)
        .unwrap_or_else(|_| "{\"version\":4,\"project\":{}}".to_string())
}

#[cfg(test)]
pub fn save_json(project: &Project, extras: &DocExtras) -> String {
    vicut_core::project_io::save_json(project, extras)
}

/// Parse the envelope's `desktopAssets` array into records. Entries without
/// a usable `id`/`kind`/`path` are skipped (forward compatibility with
/// record shapes this build does not understand); everything else migrates
/// additively like the rest of the document.
fn parse_asset_records(value: Option<&Value>) -> Option<Vec<AssetRecord>> {
    let items = value.and_then(Value::as_array)?;
    let mut records = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let id = obj.get("id").and_then(Value::as_str).unwrap_or("");
        let Some(kind) = obj
            .get("kind")
            .and_then(Value::as_str)
            .and_then(MediaKind::from_name)
        else {
            continue;
        };
        let path = obj.get("path").and_then(Value::as_str).unwrap_or("");
        if id.trim().is_empty() || path.is_empty() {
            continue;
        }
        let path_buf = std::path::PathBuf::from(path);
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .or_else(|| {
                path_buf
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "media".to_string());
        records.push(AssetRecord {
            id: id.to_string(),
            name,
            kind,
            mime_type: obj
                .get("mime")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            size_bytes: obj.get("size").and_then(Value::as_u64).unwrap_or(0),
            path: path_buf,
            duration_ticks: obj
                .get("durationTicks")
                .and_then(Value::as_i64)
                .unwrap_or(0),
        });
    }
    Some(records)
}

/// Serialize one persisted asset record for the envelope's `desktopAssets`.
fn asset_record_to_json(record: &AssetRecord) -> Value {
    serde_json::json!({
        "id": record.id,
        "name": record.name,
        "kind": record.kind.as_str(),
        "mime": record.mime_type,
        "size": record.size_bytes,
        "durationTicks": record.duration_ticks,
        "path": record.path.to_string_lossy(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vicut_core::FrameRate;

    #[test]
    fn desktop_assets_round_trip_and_missing_is_disk_checked() {
        let project =
            Project::new("p", "T", 320, 240, FrameRate::fps30(), "main").expect("project");
        let extras = DocExtras::default();

        // No records: no `desktopAssets` key, reloads with an empty bin
        // (web-written files take this path).
        let plain = save_json(&project, &extras);
        assert!(!plain.contains("desktopAssets"));
        let loaded = load_json(&plain).expect("plain file");
        assert!(loaded.assets.is_empty());

        // Records persist; `missing` reflects disk state at load time.
        let present = std::env::temp_dir().join("vicut_asset_roundtrip_present.mp4");
        std::fs::write(&present, [0u8; 8]).unwrap();
        let records = vec![
            AssetRecord {
                id: "asset_a".to_string(),
                name: "a.mp4".to_string(),
                kind: MediaKind::Video,
                mime_type: "video/mp4".to_string(),
                size_bytes: 8,
                path: present.clone(),
                duration_ticks: 240_000,
            },
            AssetRecord {
                id: "asset_b".to_string(),
                name: "b.mp4".to_string(),
                kind: MediaKind::Video,
                mime_type: "video/mp4".to_string(),
                size_bytes: 0,
                path: std::path::PathBuf::from("vicut_definitely_missing_asset_b.mp4"),
                duration_ticks: 0,
            },
        ];
        let saved = save_json_with_assets(&project, &extras, &records);
        assert!(saved.contains("desktopAssets"), "bin persisted: {saved}");
        let loaded = load_json(&saved).expect("file with assets");
        assert_eq!(loaded.assets.len(), 2);
        assert_eq!(loaded.assets[0].id, "asset_a");
        assert!(!loaded.assets[0].missing, "present file is not missing");
        assert_eq!(loaded.assets[0].duration_ticks, 240_000);
        assert!(loaded.assets[1].missing, "absent file is missing");
        std::fs::remove_file(&present).ok();
    }
}
