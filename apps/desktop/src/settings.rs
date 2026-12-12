//! Persistent application settings (`settings.json`).
//!
//! Settings-first philosophy: every major preference lives here with a sane
//! default and a Settings UI control — preview resolution, cache caps,
//! FFmpeg path, theme, project defaults, auto-save. Stored under
//! `%APPDATA%/VICUT/settings.json` on Windows (fallback: `./.vicut/settings.json`
//! next to the working directory, then in-memory defaults). Loading never
//! panics: a malformed file falls back to defaults.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::theme::{self, ThemeMode};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    /// Default project frame rate for new projects (24 / 30 / 60).
    #[serde(default = "default_fps")]
    pub default_fps: u32,
    /// Default new-project resolution preset: "1080p", "720p", "1080x1920".
    #[serde(default = "default_resolution")]
    pub default_resolution: String,
    /// Auto-save interval in seconds; 0 disables auto-save.
    #[serde(default = "default_autosave")]
    pub autosave_interval_secs: u32,
    /// Whether snapping starts enabled in new sessions.
    #[serde(default = "default_true")]
    pub snap_default: bool,
    /// Preview decode width preset: "360p", "480p", "720p", "Full".
    #[serde(default = "default_preview")]
    pub preview_resolution: String,
    /// Frame-cache budget in MiB (128 / 256 / 512).
    #[serde(default = "default_cache_mb")]
    pub cache_mb: u32,
    /// Hardware-acceleration preference: "auto" or "off". Recorded for the
    /// future hardware decode backend; today FFmpeg decodes in software.
    #[serde(default = "default_hw")]
    pub hw_accel: String,
    /// Custom `ffmpeg.exe` path override; empty means auto-discovery.
    #[serde(default)]
    pub ffmpeg_path: String,
    /// Font file (`drawtext`) for text-clip export; empty means the
    /// system-font search in `vicut_media::default_font_path`.
    #[serde(default)]
    pub text_font_path: String,
    /// Default directory for the export dialog; empty means the project dir.
    #[serde(default)]
    pub default_export_dir: String,
    /// Theme: "indigo-dark" (default), "ice-light", or "auto" (OS).
    #[serde(default = "default_theme")]
    pub theme: String,
    /// UI scale factor (1.0 = 100%). Recorded preference.
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
}

fn default_fps() -> u32 {
    30
}
fn default_resolution() -> String {
    "1080p".to_string()
}
fn default_autosave() -> u32 {
    0
}
fn default_true() -> bool {
    true
}
fn default_preview() -> String {
    "480p".to_string()
}
fn default_cache_mb() -> u32 {
    256
}
fn default_hw() -> String {
    "auto".to_string()
}
fn default_theme() -> String {
    "indigo-dark".to_string()
}
fn default_ui_scale() -> f32 {
    1.0
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            default_fps: default_fps(),
            default_resolution: default_resolution(),
            autosave_interval_secs: default_autosave(),
            snap_default: default_true(),
            preview_resolution: default_preview(),
            cache_mb: default_cache_mb(),
            hw_accel: default_hw(),
            ffmpeg_path: String::new(),
            text_font_path: String::new(),
            default_export_dir: String::new(),
            theme: default_theme(),
            ui_scale: default_ui_scale(),
        }
    }
}

impl AppSettings {
    /// `%APPDATA%/VICUT/settings.json`, falling back to `./.vicut/settings.json`.
    pub fn settings_path() -> PathBuf {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            PathBuf::from(appdata).join("VICUT").join("settings.json")
        } else {
            PathBuf::from(".vicut").join("settings.json")
        }
    }

    /// Load from disk; any failure (missing, malformed) yields defaults.
    pub fn load() -> Self {
        let path = Self::settings_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    /// Persist to disk. Returns false on any I/O failure (best-effort).
    pub fn save(&self) -> bool {
        let path = Self::settings_path();
        if let Some(parent) = path.parent() {
            if std::fs::create_dir_all(parent).is_err() {
                return false;
            }
        }
        let Ok(text) = serde_json::to_string_pretty(self) else {
            return false;
        };
        std::fs::write(&path, text).is_ok()
    }

    /// Push the theme preference into the theme module.
    pub fn apply_theme(&self) {
        theme::set_theme_mode(match self.theme.as_str() {
            "ice-light" => ThemeMode::IceLight,
            "auto" => ThemeMode::Auto,
            _ => ThemeMode::IndigoDark,
        });
    }

    /// Preview decode width cap for a project of width `project_width`.
    /// "Full" decodes at project width (still capped at 1920 for sanity on
    /// 4K timelines unless the project itself is wider).
    pub fn preview_max_width(&self, project_width: u32) -> u32 {
        let cap = match self.preview_resolution.as_str() {
            "360p" => 640,
            "720p" => 1280,
            "Full" => u32::MAX,
            _ => 854, // "480p"
        };
        project_width.max(2).min(cap).max(2)
    }

    /// Approximate frame-cache entry count for the configured MiB budget
    /// (one 960px-side frame ≈ 2 MiB RGBA).
    pub fn frame_cache_entries(&self) -> usize {
        ((self.cache_mb as usize) / 2).clamp(8, 512)
    }

    /// Audio-cache budget in bytes for the configured MiB budget (half).
    pub fn audio_cache_bytes(&self) -> usize {
        (self.cache_mb as usize / 2) * 1024 * 1024
    }

    /// (width, height) for the default-resolution preset.
    pub fn default_dimensions(&self) -> (u32, u32) {
        match self.default_resolution.as_str() {
            "720p" => (1280, 720),
            "1080x1920" => (1080, 1920),
            "1080x1080" => (1080, 1080),
            _ => (1920, 1080),
        }
    }

    /// FrameRate numerator/denominator for the default FPS preset.
    pub fn default_frame_rate(&self) -> (u32, u32) {
        match self.default_fps {
            24 => (24, 1),
            60 => (60, 1),
            _ => (30, 1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sane() {
        let settings = AppSettings::default();
        assert_eq!(settings.default_fps, 30);
        assert_eq!(settings.preview_resolution, "480p");
        assert_eq!(settings.preview_max_width(1920), 854);
        assert_eq!(settings.preview_max_width(320), 320);
        assert_eq!(settings.default_dimensions(), (1920, 1080));
        assert_eq!(settings.default_frame_rate(), (30, 1));
    }

    #[test]
    fn preview_presets_cap_width() {
        let mut settings = AppSettings::default();
        settings.preview_resolution = "720p".to_string();
        assert_eq!(settings.preview_max_width(3840), 1280);
        settings.preview_resolution = "Full".to_string();
        assert_eq!(settings.preview_max_width(3840), 3840);
    }

    #[test]
    fn round_trips_through_json() {
        let mut settings = AppSettings::default();
        settings.theme = "ice-light".to_string();
        settings.cache_mb = 512;
        let text = serde_json::to_string(&settings).expect("serialize");
        let parsed: AppSettings = serde_json::from_str(&text).expect("parse");
        assert_eq!(parsed, settings);
    }
}
