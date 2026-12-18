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

/// One recently opened or saved `.vicut` project entry for the Home launcher.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentProject {
    pub path: String,
    pub name: String,
}

const MAX_RECENT_PROJECTS: usize = 8;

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
    /// Hardware-acceleration preference: "auto" or "off". Drives the
    /// Media Foundation D3D11 path (and FFmpeg `-hwaccel auto` on the
    /// fallback path); "off" forces software decode.
    #[serde(default = "default_hw")]
    pub hw_accel: String,
    /// Decode engine preference: "native" (in-process Media Foundation
    /// video + symphonia audio) or "ffmpeg" (legacy child-process
    /// engine). FFmpeg is also used automatically, and visibly, as the
    /// fallback for codecs the native path cannot open.
    #[serde(default = "default_decode_engine")]
    pub decode_engine: String,
    /// On-disk budget for background proxy files in MiB.
    #[serde(default = "default_proxy_cap_mb")]
    pub proxy_disk_cap_mb: u32,
    /// GPU compositing preference: "auto" (wgpu hardware/software
    /// adapter) or "off" (CPU reference compositor). Adapter-init
    /// failure falls back to the reference compositor, visibly in
    /// Settings → Engine ("Active GPU").
    #[serde(default = "default_gpu_accel")]
    pub gpu_accel: String,
    /// Export video encoder: "auto" (probed hardware, else libx264),
    /// "libx264", "nvenc", "qsv", or "amf". Hardware requests that the
    /// local ffmpeg build lacks fall back to libx264 with a visible note.
    #[serde(default = "default_hw")]
    pub export_encoder: String,
    /// Live video scopes panel (histogram / waveform / vectorscope)
    /// under the preview monitor.
    #[serde(default)]
    pub scopes_enabled: bool,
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
    /// Interface language code: "en" or "ar" (Phase 3 bilingual
    /// workspace; Arabic mirrors the shell chrome RTL).
    #[serde(default = "default_locale")]
    pub locale: String,
    /// Shortcut preset code: "vicut" / "premiere" / "davinci" /
    /// "capcut" (see `vicut_core::ShortcutPreset`).
    #[serde(default = "default_shortcut_preset")]
    pub shortcut_preset: String,
    /// Preview safe-area (9:16) guide overlay.
    #[serde(default)]
    pub safe_area: bool,
    /// Resizable split-pane sizes in px (persisted drag dividers).
    #[serde(default = "default_browser_w")]
    pub browser_w: f32,
    #[serde(default = "default_inspector_w")]
    pub inspector_w: f32,
    #[serde(default = "default_timeline_h")]
    pub timeline_h: f32,
    /// Left asset rail expanded (CapCut-style icon rail + panel).
    #[serde(default = "default_true")]
    pub left_rail_open: bool,
    /// Contextual right inspector visible.
    #[serde(default = "default_true")]
    pub inspector_open: bool,
    /// Browser media view: "grid" or "list".
    #[serde(default = "default_browser_view")]
    pub browser_view: String,
    /// Timeline track height in px; consumers clamp to 32..=96.
    #[serde(default = "default_track_height")]
    pub timeline_track_height: f32,
    /// Keep the timeline scrolled to the playhead during playback.
    #[serde(default = "default_true")]
    pub follow_playhead: bool,
    /// Show transient toast notifications.
    #[serde(default = "default_true")]
    pub show_toasts: bool,
    /// Recently opened or saved `.vicut` projects (most recent first).
    #[serde(default)]
    pub recent_projects: Vec<RecentProject>,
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
fn default_decode_engine() -> String {
    "native".to_string()
}
fn default_proxy_cap_mb() -> u32 {
    2048
}
fn default_gpu_accel() -> String {
    "auto".to_string()
}
fn default_theme() -> String {
    "indigo-dark".to_string()
}
fn default_ui_scale() -> f32 {
    1.0
}
fn default_locale() -> String {
    "en".to_string()
}
fn default_shortcut_preset() -> String {
    "vicut".to_string()
}
fn default_browser_w() -> f32 {
    280.0
}
fn default_inspector_w() -> f32 {
    320.0
}
fn default_timeline_h() -> f32 {
    230.0
}
fn default_browser_view() -> String {
    "grid".to_string()
}
fn default_track_height() -> f32 {
    48.0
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
            decode_engine: default_decode_engine(),
            proxy_disk_cap_mb: default_proxy_cap_mb(),
            gpu_accel: default_gpu_accel(),
            export_encoder: default_hw(),
            scopes_enabled: false,
            ffmpeg_path: String::new(),
            text_font_path: String::new(),
            default_export_dir: String::new(),
            theme: default_theme(),
            ui_scale: default_ui_scale(),
            locale: default_locale(),
            shortcut_preset: default_shortcut_preset(),
            safe_area: false,
            browser_w: default_browser_w(),
            inspector_w: default_inspector_w(),
            timeline_h: default_timeline_h(),
            left_rail_open: default_true(),
            inspector_open: default_true(),
            browser_view: default_browser_view(),
            timeline_track_height: default_track_height(),
            follow_playhead: default_true(),
            show_toasts: default_true(),
            recent_projects: Vec::new(),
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

    /// Frame-cache budget in bytes (the full `cache_mb` allowance,
    /// consumed by `vicut_media::BoundedFrameCache`).
    pub fn frame_cache_bytes(&self) -> usize {
        (self.cache_mb as usize) * 1024 * 1024
    }

    /// Audio-cache budget in bytes for the configured MiB budget (half).
    pub fn audio_cache_bytes(&self) -> usize {
        (self.cache_mb as usize / 2) * 1024 * 1024
    }

    /// True unless the user explicitly chose the FFmpeg engine
    /// (Settings → Decode engine). Native remains the fallback engine
    /// of last resort visibility-wise: see `AutoFrameSource`.
    pub fn native_decode_enabled(&self) -> bool {
        self.decode_engine != "ffmpeg"
    }

    /// Proxy disk budget in bytes (Settings → Proxy disk cap).
    pub fn proxy_cap_bytes(&self) -> u64 {
        u64::from(self.proxy_disk_cap_mb) * 1024 * 1024
    }

    /// True unless the user explicitly disabled GPU compositing
    /// (Settings → GPU acceleration). Adapter failure still falls
    /// back to the CPU reference compositor, visibly.
    pub fn gpu_enabled(&self) -> bool {
        self.gpu_accel != "off"
    }

    /// Interface locale ("en" default, "ar" for the Arabic RTL chrome).
    pub fn locale(&self) -> vicut_text::Locale {
        vicut_text::Locale::from_code(&self.locale)
    }

    /// Active shortcut preset (unknown codes fall back to Vicut).
    pub fn shortcut_preset(&self) -> vicut_core::ShortcutPreset {
        vicut_core::ShortcutPreset::from_code(&self.shortcut_preset)
    }

    /// Clamp a split-pane size into its drag bounds.
    pub fn clamp_browser_w(value: f32) -> f32 {
        value.clamp(180.0, 520.0)
    }

    pub fn clamp_inspector_w(value: f32) -> f32 {
        value.clamp(220.0, 560.0)
    }

    pub fn clamp_timeline_h(value: f32) -> f32 {
        value.clamp(120.0, 480.0)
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

    /// Record a `.vicut` project at the front of the recent list (deduped,
    /// capped at `MAX_RECENT_PROJECTS`).
    pub fn record_recent_project(&mut self, path: &std::path::Path, name: &str) {
        let path_str = path.to_string_lossy().to_string();
        if path_str.trim().is_empty() {
            return;
        }
        let display_name = if name.trim().is_empty() {
            path.file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "Untitled project".to_string())
        } else {
            name.trim().to_string()
        };
        self.recent_projects.retain(|entry| entry.path != path_str);
        self.recent_projects.insert(
            0,
            RecentProject {
                path: path_str,
                name: display_name,
            },
        );
        self.recent_projects.truncate(MAX_RECENT_PROJECTS);
    }

    /// Remove a project path from the recent list. Returns `true` if removed.
    pub fn remove_recent_project(&mut self, path: &std::path::Path) -> bool {
        let path_str = path.to_string_lossy();
        let before = self.recent_projects.len();
        self.recent_projects
            .retain(|entry| entry.path != path_str.as_ref());
        self.recent_projects.len() != before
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
        assert_eq!(settings.decode_engine, "native");
        assert!(settings.native_decode_enabled());
        assert_eq!(settings.proxy_disk_cap_mb, 2048);
        assert_eq!(settings.frame_cache_bytes(), 256 * 1024 * 1024);
        assert_eq!(settings.proxy_cap_bytes(), 2048 * 1024 * 1024);
        let mut ffmpeg = settings.clone();
        ffmpeg.decode_engine = "ffmpeg".to_string();
        assert!(!ffmpeg.native_decode_enabled());
        assert_eq!(settings.gpu_accel, "auto");
        assert!(settings.gpu_enabled());
        assert!(!settings.scopes_enabled);
        let mut cpu = settings.clone();
        cpu.gpu_accel = "off".to_string();
        assert!(!cpu.gpu_enabled());
        assert_eq!(settings.locale, "en");
        assert_eq!(settings.locale(), vicut_text::Locale::En);
        let mut arabic = settings.clone();
        arabic.locale = "ar".to_string();
        assert_eq!(arabic.locale(), vicut_text::Locale::Ar);
        assert_eq!(arabic.locale().direction(), vicut_text::TextDirection::Rtl);
        assert_eq!(settings.shortcut_preset, "vicut");
        assert_eq!(
            settings.shortcut_preset(),
            vicut_core::ShortcutPreset::Vicut
        );
        assert!(!settings.safe_area);
        assert_eq!(settings.browser_w, 280.0);
        assert_eq!(settings.inspector_w, 320.0);
        assert_eq!(settings.timeline_h, 230.0);
        assert!(settings.left_rail_open);
        assert!(settings.inspector_open);
        assert_eq!(settings.browser_view, "grid");
        assert_eq!(settings.timeline_track_height, 48.0);
        assert!(settings.follow_playhead);
        assert!(settings.show_toasts);
        assert_eq!(AppSettings::clamp_browser_w(10.0), 180.0);
        assert_eq!(AppSettings::clamp_timeline_h(9999.0), 480.0);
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
        settings.left_rail_open = false;
        settings.browser_view = "list".to_string();
        settings.timeline_track_height = 72.0;
        settings.show_toasts = false;
        let text = serde_json::to_string(&settings).expect("serialize");
        let parsed: AppSettings = serde_json::from_str(&text).expect("parse");
        assert_eq!(parsed, settings);
    }

    #[test]
    fn old_settings_json_loads_with_new_field_defaults() {
        let json = r#"{"default_fps":24,"theme":"ice-light","timeline_h":310.0}"#;
        let parsed: AppSettings = serde_json::from_str(json).expect("parse old settings");
        assert_eq!(parsed.default_fps, 24);
        assert_eq!(parsed.theme, "ice-light");
        assert_eq!(parsed.timeline_h, 310.0);
        assert!(parsed.left_rail_open);
        assert!(parsed.inspector_open);
        assert_eq!(parsed.browser_view, "grid");
        assert_eq!(parsed.timeline_track_height, 48.0);
        assert!(parsed.follow_playhead);
        assert!(parsed.show_toasts);
        assert!(parsed.recent_projects.is_empty());
    }

    #[test]
    fn recent_projects_dedupes_and_caps() {
        let mut settings = AppSettings::default();
        for i in 0..10 {
            let p = PathBuf::from(format!("C:/projects/p{i}.vicut"));
            settings.record_recent_project(&p, &format!("Project {i}"));
        }
        assert_eq!(settings.recent_projects.len(), MAX_RECENT_PROJECTS);
        assert_eq!(settings.recent_projects[0].name, "Project 9");
        // Re-recording an existing entry moves it to the front without duplicating.
        let p5 = PathBuf::from("C:/projects/p5.vicut");
        settings.record_recent_project(&p5, "Project 5 Renamed");
        assert_eq!(settings.recent_projects.len(), MAX_RECENT_PROJECTS);
        assert_eq!(settings.recent_projects[0].name, "Project 5 Renamed");
        assert!(settings.remove_recent_project(&p5));
        assert!(!settings.remove_recent_project(&p5));
    }
}
