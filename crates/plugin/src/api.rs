//! Frozen public API surface for plugins.
//!
//! This module defines the stable, versioned API that plugins interact with.
//! All APIs are capability-gated and sandboxed. Breaking changes require
//! a new API version.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use vicut_core::advanced::{AdjustmentContent, CompoundContent, MotionTrack, MulticamContent};
use vicut_core::effects::Effect;
use vicut_core::motion::Keyframe;
use vicut_core::text::TextStyle;
use vicut_core::{
    Background, CaptionCue, CaptionStyle, Clip, ClipTimeMap, ClipTransform, ClipTransition,
    FrameRate, Marker, MediaTime, Project, Track, TrackKind,
};

/// API version this surface targets
pub const API_VERSION: &str = "1.0";

/// Result type for all plugin API calls
pub type PluginResult<T> = Result<T, PluginApiError>;

#[derive(Debug, Clone, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "camelCase")]
pub enum PluginApiError {
    #[error("Capability denied: {capability}")]
    CapabilityDenied { capability: String },
    #[error("Invalid argument: {message}")]
    InvalidArgument { message: String },
    #[error("Not found: {resource}")]
    NotFound { resource: String },
    #[error("Validation failed: {message}")]
    ValidationFailed { message: String },
    #[error("Internal error: {message}")]
    Internal { message: String },
    #[error("Timeout")]
    Timeout,
    #[error("Cancelled")]
    Cancelled,
    #[error("Plugin not enabled")]
    PluginNotEnabled,
    #[error("Resource exhausted: {resource}")]
    ResourceExhausted { resource: String },
}

/// Opaque handle to a project document
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProjectHandle(pub u64);

/// Opaque handle to a media asset
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AssetHandle(pub u64);

/// Opaque handle to a render job
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RenderJobHandle(pub u64);

/// Opaque handle to a background task
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TaskHandle(pub u64);

/// Opaque handle to a UI panel
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PanelHandle(pub u64);

// ============================================================================
// PROJECT API
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: FrameRate,
    pub duration_ticks: i64,
    pub track_count: usize,
    pub clip_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCreateOptions {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: FrameRate,
    pub main_track_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectOpenOptions {
    pub read_only: bool,
}

pub trait ProjectApi {
    /// Create a new project
    fn create_project(&self, options: ProjectCreateOptions) -> PluginResult<ProjectHandle>;

    /// Open an existing project
    fn open_project(&self, path: &str, options: ProjectOpenOptions) -> PluginResult<ProjectHandle>;

    /// Close a project handle
    fn close_project(&self, handle: ProjectHandle) -> PluginResult<()>;

    /// Get project summary
    fn get_summary(&self, handle: ProjectHandle) -> PluginResult<ProjectSummary>;

    /// Get full project document (read-only view)
    fn get_project(&self, handle: ProjectHandle) -> PluginResult<ProjectView>;

    /// Save project to disk
    fn save_project(&self, handle: ProjectHandle, path: Option<&str>) -> PluginResult<()>;

    /// Validate project
    fn validate_project(&self, handle: ProjectHandle) -> PluginResult<ValidationReport>;

    /// Get project as JSON (for export)
    fn to_json(&self, handle: ProjectHandle) -> PluginResult<serde_json::Value>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectView {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: FrameRate,
    pub tracks: TrackViewList,
    pub captions: Vec<CaptionCue>,
    pub caption_style: Option<CaptionStyle>,
    pub markers: Vec<Marker>,
    pub background: Option<Background>,
    pub transitions: Vec<ClipTransition>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackViewList {
    pub main: TrackView,
    pub overlay: Vec<TrackView>,
    pub audio: Vec<TrackView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackView {
    pub id: String,
    pub kind: TrackKind,
    pub name: String,
    pub muted: bool,
    pub locked: bool,
    pub visible: bool,
    pub solo: bool,
    pub clips: Vec<ClipView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipView {
    pub id: String,
    pub name: String,
    pub start_ticks: i64,
    pub end_ticks: i64,
    pub duration_ticks: i64,
    pub source_in_ticks: i64,
    pub source_out_ticks: i64,
    pub speed: f32,
    pub volume: f32,
    pub asset_id: Option<String>,
    pub track_id: String,
    pub has_keyframes: bool,
    pub has_effects: bool,
    pub has_text: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationReport {
    pub valid: bool,
    pub errors: Vec<ValidationError>,
    pub warnings: Vec<ValidationWarning>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationError {
    pub code: String,
    pub message: String,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationWarning {
    pub code: String,
    pub message: String,
    pub path: Option<String>,
}

// ============================================================================
// TIMELINE API
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipCreateOptions {
    pub track_id: String,
    pub name: String,
    pub start_ticks: i64,
    pub duration_ticks: i64,
    pub source_in_ticks: i64,
    pub asset_id: Option<String>,
    pub speed: Option<f32>,
    pub volume: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipUpdateOptions {
    pub start_ticks: Option<i64>,
    pub duration_ticks: Option<i64>,
    pub source_in_ticks: Option<i64>,
    pub speed: Option<f32>,
    pub volume: Option<f32>,
    pub name: Option<String>,
}

pub trait TimelineApi {
    // Clip operations
    fn add_clip(&self, project: ProjectHandle, options: ClipCreateOptions) -> PluginResult<String>; // returns clip ID
    fn remove_clip(
        &self,
        project: ProjectHandle,
        track_id: &str,
        clip_id: &str,
    ) -> PluginResult<()>;
    fn update_clip(
        &self,
        project: ProjectHandle,
        track_id: &str,
        clip_id: &str,
        options: ClipUpdateOptions,
    ) -> PluginResult<()>;
    fn move_clip(
        &self,
        project: ProjectHandle,
        clip_id: &str,
        new_track_id: &str,
        new_start_ticks: i64,
    ) -> PluginResult<()>;
    fn split_clip(
        &self,
        project: ProjectHandle,
        track_id: &str,
        clip_id: &str,
        at_ticks: i64,
    ) -> PluginResult<String>; // returns new clip ID
    fn duplicate_clip(
        &self,
        project: ProjectHandle,
        track_id: &str,
        clip_id: &str,
        new_start_ticks: i64,
    ) -> PluginResult<String>;

    // Track operations
    fn add_track(
        &self,
        project: ProjectHandle,
        kind: TrackKind,
        name: &str,
    ) -> PluginResult<String>;
    fn remove_track(&self, project: ProjectHandle, track_id: &str) -> PluginResult<()>;
    fn rename_track(&self, project: ProjectHandle, track_id: &str, name: &str) -> PluginResult<()>;
    fn set_track_flags(
        &self,
        project: ProjectHandle,
        track_id: &str,
        flags: TrackFlags,
    ) -> PluginResult<()>;

    // Undo/redo
    fn undo(&self, project: ProjectHandle) -> PluginResult<()>;
    fn redo(&self, project: ProjectHandle) -> PluginResult<()>;
    fn can_undo(&self, project: ProjectHandle) -> PluginResult<bool>;
    fn can_redo(&self, project: ProjectHandle) -> PluginResult<bool>;
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackFlags {
    pub muted: Option<bool>,
    pub locked: Option<bool>,
    pub visible: Option<bool>,
    pub solo: Option<bool>,
}

// ============================================================================
// MEDIA API
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetInfo {
    pub id: String,
    pub name: String,
    pub kind: AssetKind,
    pub mime_type: String,
    pub size_bytes: u64,
    pub duration_sec: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub metadata: HashMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetKind {
    Video,
    Audio,
    Image,
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportOptions {
    pub name: Option<String>,
    pub generate_proxy: bool,
    pub proxy_profile: Option<String>,
}

pub trait MediaApi {
    fn list_assets(
        &self,
        project: ProjectHandle,
        kind: Option<AssetKind>,
    ) -> PluginResult<Vec<AssetInfo>>;
    fn get_asset(&self, project: ProjectHandle, asset_id: &str) -> PluginResult<AssetInfo>;
    fn import_asset(
        &self,
        project: ProjectHandle,
        path: &str,
        options: ImportOptions,
    ) -> PluginResult<AssetHandle>;
    fn remove_asset(&self, project: ProjectHandle, asset_id: &str) -> PluginResult<()>;
    fn get_asset_path(&self, project: ProjectHandle, asset_id: &str) -> PluginResult<String>;
    fn generate_proxy(
        &self,
        project: ProjectHandle,
        asset_id: &str,
        profile: &str,
    ) -> PluginResult<TaskHandle>;
}

// ============================================================================
// RENDER API
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderOptions {
    pub codec: VideoCodec,
    pub resolution: Resolution,
    pub fps: Option<u32>,
    pub bitrate_mbps: Option<u32>,
    pub audio_codec: AudioCodec,
    pub audio_bitrate_kbps: Option<u32>,
    pub output_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoCodec {
    H264,
    Hevc,
    Vp9,
    Av1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioCodec {
    Aac,
    Opus,
    Mp3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Resolution {
    Source,
    #[serde(rename = "720p")]
    P720,
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "4k")]
    P4k,
    Custom {
        width: u32,
        height: u32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderJobStatus {
    pub id: RenderJobHandle,
    pub status: RenderJobState,
    pub progress: f32, // 0.0 - 1.0
    pub current_frame: u64,
    pub total_frames: u64,
    pub elapsed_sec: f64,
    pub eta_sec: Option<f64>,
    pub error: Option<String>,
    pub output_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RenderJobState {
    Pending,
    Running,
    Completed,
    Failed,
    Cancelled,
}

pub trait RenderApi {
    fn get_render_plan(&self, project: ProjectHandle) -> PluginResult<RenderPlanView>;
    fn start_render(
        &self,
        project: ProjectHandle,
        options: RenderOptions,
    ) -> PluginResult<RenderJobHandle>;
    fn get_render_status(&self, job: RenderJobHandle) -> PluginResult<RenderJobStatus>;
    fn cancel_render(&self, job: RenderJobHandle) -> PluginResult<()>;
    fn export_edl(&self, project: ProjectHandle, path: &str) -> PluginResult<()>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderPlanView {
    pub version: u32,
    pub project_id: String,
    pub project_name: String,
    pub width: u32,
    pub height: u32,
    pub fps: FrameRate,
    pub duration_ticks: i64,
    pub tracks: Vec<RenderTrackView>,
    pub segments: Vec<RenderSegmentView>,
    pub captions: Vec<CaptionCue>,
    pub transitions: Vec<ClipTransition>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderTrackView {
    pub id: String,
    pub kind: TrackKind,
    pub name: String,
    pub order: usize,
    pub muted: bool,
    pub locked: bool,
    pub visible: bool,
    pub solo: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderSegmentView {
    pub clip_id: String,
    pub clip_name: String,
    pub track_id: String,
    pub track_kind: TrackKind,
    pub track_order: usize,
    pub start_ticks: i64,
    pub end_ticks: i64,
    pub source_in_ticks: i64,
    pub source_out_ticks: i64,
    pub speed: f32,
    pub volume: f32,
    pub asset_id: Option<String>,
    pub effects: Vec<EffectView>,
    pub keyframes: HashMap<String, Vec<KeyframeView>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectView {
    pub id: String,
    pub kind: String,
    pub amount: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyframeView {
    pub time_ticks: i64,
    pub value: f32,
    pub easing: String,
}

// ============================================================================
// UI API (Desktop only)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelOptions {
    pub id: String,
    pub title: String,
    pub kind: PanelKind,
    pub initial_size: Option<PanelSize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PanelKind {
    Docked,
    Floating,
    Modal,
    Sidebar,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelSize {
    pub width: u32,
    pub height: u32,
}

pub trait UiApi {
    fn create_panel(&self, options: PanelOptions) -> PluginResult<PanelHandle>;
    fn remove_panel(&self, handle: PanelHandle) -> PluginResult<()>;
    fn show_panel(&self, handle: PanelHandle) -> PluginResult<()>;
    fn hide_panel(&self, handle: PanelHandle) -> PluginResult<()>;
    fn set_panel_content(&self, handle: PanelHandle, html: &str) -> PluginResult<()>;
    fn register_shortcut(&self, shortcut: &str, action_id: &str) -> PluginResult<()>;
    fn unregister_shortcut(&self, action_id: &str) -> PluginResult<()>;
    fn show_notification(
        &self,
        title: &str,
        body: &str,
        level: NotificationLevel,
    ) -> PluginResult<()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationLevel {
    Info,
    Warning,
    Error,
    Success,
}

// ============================================================================
// FILE SYSTEM API (Scoped)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInfo {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub modified: chrono::DateTime<chrono::Utc>,
    pub is_dir: bool,
}

pub trait FsApi {
    fn read_file(&self, project: ProjectHandle, path: &str) -> PluginResult<Vec<u8>>;
    fn write_file(&self, project: ProjectHandle, path: &str, data: &[u8]) -> PluginResult<()>;
    fn list_dir(&self, project: ProjectHandle, path: &str) -> PluginResult<Vec<FileInfo>>;
    fn create_dir(&self, project: ProjectHandle, path: &str) -> PluginResult<()>;
    fn remove_file(&self, project: ProjectHandle, path: &str) -> PluginResult<()>;
    fn get_temp_dir(&self) -> PluginResult<String>;
}

// ============================================================================
// NETWORK API (Scoped)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchOptions {
    pub method: HttpMethod,
    pub headers: HashMap<String, String>,
    pub body: Option<Vec<u8>>,
    pub timeout_sec: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "uppercase")]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

pub trait NetApi {
    fn fetch(&self, url: &str, options: FetchOptions) -> PluginResult<FetchResponse>;
}

// ============================================================================
// BACKGROUND TASKS API
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskOptions {
    pub name: String,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskStatus {
    pub id: TaskHandle,
    pub state: TaskState,
    pub progress: Option<f32>,
    pub result: Option<serde_json::Value>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskState {
    Pending,
    Running,
    Completed,
    Failed,
    Cancelled,
}

pub trait TaskApi {
    fn spawn_task(&self, options: TaskOptions) -> PluginResult<TaskHandle>;
    fn get_task_status(&self, handle: TaskHandle) -> PluginResult<TaskStatus>;
    fn cancel_task(&self, handle: TaskHandle) -> PluginResult<()>;
    fn await_task(
        &self,
        handle: TaskHandle,
        timeout_sec: Option<u32>,
    ) -> PluginResult<serde_json::Value>;
}

// ============================================================================
// CLIPBOARD API
// ============================================================================

pub trait ClipboardApi {
    fn read_text(&self) -> PluginResult<String>;
    fn write_text(&self, text: &str) -> PluginResult<()>;
    fn read_image(&self) -> PluginResult<Vec<u8>>; // PNG
    fn write_image(&self, png_data: &[u8]) -> PluginResult<()>;
}

// ============================================================================
// SETTINGS API
// ============================================================================

pub trait SettingsApi {
    fn get(&self, key: &str) -> PluginResult<Option<serde_json::Value>>;
    fn set(&self, key: &str, value: serde_json::Value) -> PluginResult<()>;
    fn delete(&self, key: &str) -> PluginResult<()>;
    fn list(&self, prefix: &str) -> PluginResult<HashMap<String, serde_json::Value>>;
}

// ============================================================================
// LOGGING / TELEMETRY API
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

pub trait LogApi {
    fn log(
        &self,
        level: LogLevel,
        message: &str,
        fields: Option<HashMap<String, serde_json::Value>>,
    );
}

pub trait TelemetryApi {
    fn event(&self, name: &str, properties: HashMap<String, serde_json::Value>)
    -> PluginResult<()>;
}

// ============================================================================
// AGGREGATE API TRAIT
// ============================================================================

/// Complete plugin API surface — implemented by the host
pub trait PluginApi:
    ProjectApi
    + TimelineApi
    + MediaApi
    + RenderApi
    + FsApi
    + NetApi
    + TaskApi
    + ClipboardApi
    + SettingsApi
    + LogApi
    + TelemetryApi
{
    /// Check if the current plugin has a capability
    fn has_capability(&self, capability: &str) -> bool;

    /// Get current plugin ID
    fn plugin_id(&self) -> &str;

    /// Get plugin configuration
    fn config(&self) -> &serde_json::Value;
}

// ============================================================================
// PLUGIN ENTRY POINT TRAIT
// ============================================================================

/// Plugin lifecycle hooks — implemented by the plugin
pub trait Plugin {
    /// Called once when plugin is loaded
    fn init(&mut self, api: &mut dyn PluginApi) -> PluginResult<()>;

    /// Called when plugin is about to be unloaded
    fn shutdown(&mut self) -> PluginResult<()>;

    /// Called when a project is opened
    fn on_project_open(&mut self, project: ProjectHandle) -> PluginResult<()>;

    /// Called when a project is closed
    fn on_project_close(&mut self, project: ProjectHandle) -> PluginResult<()>;

    /// Called periodically (if plugin registers for ticks)
    fn tick(&mut self, delta_ms: f64) -> PluginResult<()>;

    /// Handle a custom command from CLI/headless
    fn handle_command(&mut self, command: &str, args: &[String])
    -> PluginResult<serde_json::Value>;
}

// Default implementations
impl Plugin for () {
    fn init(&mut self, _api: &mut dyn PluginApi) -> PluginResult<()> {
        Ok(())
    }
    fn shutdown(&mut self) -> PluginResult<()> {
        Ok(())
    }
    fn on_project_open(&mut self, _project: ProjectHandle) -> PluginResult<()> {
        Ok(())
    }
    fn on_project_close(&mut self, _project: ProjectHandle) -> PluginResult<()> {
        Ok(())
    }
    fn tick(&mut self, _delta_ms: f64) -> PluginResult<()> {
        Ok(())
    }
    fn handle_command(
        &mut self,
        _command: &str,
        _args: &[String],
    ) -> PluginResult<serde_json::Value> {
        Err(PluginApiError::InvalidArgument {
            message: "Command not implemented".to_string(),
        })
    }
}
