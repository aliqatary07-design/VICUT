//! Desktop media import — file picker results become bin assets.
//!
//! Mirrors the web ingest model (`apps/web/src/lib/editor/media.ts`):
//! - the same supported containers (one registry drives kind inference),
//! - stills hold 5s by editorial policy ([`STILL_HOLD_TICKS]`,
//!   same value as the web's `STILL_HOLD_TICKS`),
//! - video goes to picture lanes, audio to audio lanes.
//!
//! What the desktop does NOT do yet: decode/probe bytes (duration, width,
//! height, fps stay unknown until the media crate grows a decoder). Clips
//! placed from A/V assets therefore default to the still hold and can be
//! trimmed to the real duration once probing lands. The limitation is
//! surfaced in the UI, never silent.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Ticks per second — must match `vicut_core::time::TICKS_PER_SECOND`.
pub const TICKS_PER_SECOND: i64 = 120_000;

/// Default hold for stills placed on the timeline (5s editorial policy).
/// Same value as the web's `STILL_HOLD_TICKS`.
pub const STILL_HOLD_TICKS: i64 = 600_000;

/// Kind of an imported file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Video,
    Image,
    Audio,
}

impl MediaKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Image => "image",
            Self::Audio => "audio",
        }
    }

    /// Picture lanes (`main`/`overlay`) take video + stills; audio takes audio.
    #[must_use]
    pub fn preferred_lane(self) -> &'static str {
        match self {
            Self::Video | Self::Image => "main",
            Self::Audio => "audio",
        }
    }
}

/// One imported file in the session bin.
///
/// Assets are session-local (like the web bin): the project file stores
/// clips with `assetId` references, never bytes. `path` is the absolute
/// source path for relinking.
#[derive(Clone, Debug, PartialEq)]
pub struct DesktopAsset {
    pub id: String,
    pub name: String,
    pub kind: MediaKind,
    pub mime_type: String,
    pub size_bytes: u64,
    pub path: PathBuf,
    /// Probed media duration in ticks; 0 = unknown (decoder not wired yet).
    pub duration_ticks: i64,
}

impl DesktopAsset {
    /// Timeline duration for a new clip from this asset: stills hold 5s by
    /// policy; A/V uses the probed duration when known, else the hold.
    #[must_use]
    pub fn placement_duration(&self) -> i64 {
        match self.kind {
            MediaKind::Image => STILL_HOLD_TICKS,
            MediaKind::Video | MediaKind::Audio if self.duration_ticks > 0 => self.duration_ticks,
            MediaKind::Video | MediaKind::Audio => STILL_HOLD_TICKS,
        }
    }
}

/// A file the importer refused, with the reason.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportFailure {
    pub path: PathBuf,
    pub reason: String,
}

/// Supported containers: extension -> (kind, canonical mime).
/// Mirrors the web `FORMAT_REGISTRY` container set.
const SUPPORTED: &[(&str, MediaKind, &str)] = &[
    ("mp4", MediaKind::Video, "video/mp4"),
    ("mov", MediaKind::Video, "video/quicktime"),
    ("m4v", MediaKind::Video, "video/mp4"),
    ("webm", MediaKind::Video, "video/webm"),
    ("mkv", MediaKind::Video, "video/x-matroska"),
    ("png", MediaKind::Image, "image/png"),
    ("jpg", MediaKind::Image, "image/jpeg"),
    ("jpeg", MediaKind::Image, "image/jpeg"),
    ("webp", MediaKind::Image, "image/webp"),
    ("gif", MediaKind::Image, "image/gif"),
    ("bmp", MediaKind::Image, "image/bmp"),
    ("mp3", MediaKind::Audio, "audio/mpeg"),
    ("wav", MediaKind::Audio, "audio/wav"),
    ("ogg", MediaKind::Audio, "audio/ogg"),
    ("oga", MediaKind::Audio, "audio/ogg"),
    ("flac", MediaKind::Audio, "audio/flac"),
    ("m4a", MediaKind::Audio, "audio/mp4"),
    ("aac", MediaKind::Audio, "audio/aac"),
];

/// Infer `(kind, mime)` from a file extension. Unlisted inputs are rejected,
/// never guessed (same rule as the web registry).
pub fn infer_kind(path: &Path) -> Result<(MediaKind, &'static str), String> {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    SUPPORTED
        .iter()
        .find(|(ext, _, _)| *ext == extension)
        .map(|(_, kind, mime)| (*kind, *mime))
        .ok_or_else(|| {
            if extension.is_empty() {
                "file has no extension".to_string()
            } else {
                format!("unsupported container: .{extension}")
            }
        })
}

fn sanitize_stem(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("media");
    let mut out: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.trim().is_empty() {
        out = "media".to_string();
    }
    out.chars().take(48).collect()
}

fn unique_id(stem: &str, taken: &HashSet<String>) -> String {
    let base = format!("asset_{stem}");
    if !taken.contains(&base) {
        return base;
    }
    let mut n = 2;
    loop {
        let candidate = format!("{base}_{n}");
        if !taken.contains(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Import files into bin assets.
///
/// Never throws away information: every input yields either an asset or an
/// [`ImportFailure`] (unsupported container, missing file). Ids are unique
/// against `taken_ids` (existing bin + project clip asset refs).
pub fn import_files(
    paths: &[PathBuf],
    taken_ids: &HashSet<String>,
) -> (Vec<DesktopAsset>, Vec<ImportFailure>) {
    let mut taken = taken_ids.clone();
    let mut assets = Vec::new();
    let mut failures = Vec::new();
    for path in paths {
        match import_one(path, &taken) {
            Ok(asset) => {
                taken.insert(asset.id.clone());
                assets.push(asset);
            }
            Err(reason) => failures.push(ImportFailure {
                path: path.clone(),
                reason,
            }),
        }
    }
    (assets, failures)
}

fn import_one(path: &Path, taken: &HashSet<String>) -> Result<DesktopAsset, String> {
    let (kind, mime) = infer_kind(path)?;
    let metadata = std::fs::metadata(path).map_err(|e| format!("cannot read file: {e}"))?;
    if !metadata.is_file() {
        return Err("not a file".to_string());
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("media")
        .to_string();
    Ok(DesktopAsset {
        id: unique_id(&sanitize_stem(path), taken),
        name,
        kind,
        mime_type: mime.to_string(),
        size_bytes: metadata.len(),
        path: path.to_path_buf(),
        // No decoder yet: durations probe later (see module docs).
        duration_ticks: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_supported_containers() {
        assert_eq!(
            infer_kind(Path::new("clip.MP4")),
            Ok((MediaKind::Video, "video/mp4"))
        );
        assert_eq!(
            infer_kind(Path::new("still.jpg")),
            Ok((MediaKind::Image, "image/jpeg"))
        );
        assert_eq!(
            infer_kind(Path::new("voice.wav")),
            Ok((MediaKind::Audio, "audio/wav"))
        );
    }

    #[test]
    fn rejects_unknown_containers() {
        assert!(infer_kind(Path::new("doc.pdf")).is_err());
        assert!(infer_kind(Path::new("noext")).is_err());
    }

    #[test]
    fn still_hold_matches_web_policy() {
        assert_eq!(STILL_HOLD_TICKS, 600_000);
        let asset = DesktopAsset {
            id: "asset_a".to_string(),
            name: "a.png".to_string(),
            kind: MediaKind::Image,
            mime_type: "image/png".to_string(),
            size_bytes: 10,
            path: PathBuf::from("a.png"),
            duration_ticks: 0,
        };
        assert_eq!(asset.placement_duration(), STILL_HOLD_TICKS);
    }

    #[test]
    fn import_reports_failures_without_throwing() {
        let (assets, failures) = import_files(&[PathBuf::from("missing.mp4")], &HashSet::new());
        assert!(assets.is_empty());
        assert_eq!(failures.len(), 1);
    }

    #[test]
    fn import_assigns_unique_ids() {
        let dir = std::env::temp_dir();
        let a = dir.join("vicut_import_test_a.mp4");
        let b = dir.join("vicut_import_test_a.mov");
        std::fs::write(&a, [0u8; 8]).unwrap();
        std::fs::write(&b, [0u8; 8]).unwrap();
        // Same stem, different containers: ids must still differ.
        let (assets, failures) = import_files(&[a.clone(), b.clone()], &HashSet::new());
        assert!(failures.is_empty());
        assert_eq!(assets.len(), 2);
        assert_ne!(assets[0].id, assets[1].id);
        std::fs::remove_file(&a).ok();
        std::fs::remove_file(&b).ok();
    }
}
