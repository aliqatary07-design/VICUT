//! Analysis job definitions and infrastructure

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use chrono::{DateTime, Utc};
use vicut_core::{MediaTime, FrameRate};
use vicut_plugin::{PluginApi, PluginResult, TaskHandle, AssetHandle};
use crate::providers::{ProviderConfig, ProviderError};
use crate::capabilities::HardwareCapabilities;

/// Unique identifier for an analysis job
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct JobId(pub Uuid);

impl JobId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for JobId {
    fn default() -> Self {
        Self::new()
    }
}

/// Type of analysis job
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AnalysisJobType {
    SpeechToText,
    AutomaticCaptions,
    SilenceDetection,
    SceneDetection,
    BeatDetection,
    AutoReframe,
    BackgroundRemoval,
    ObjectDetection,
    ObjectTracking,
}

impl AnalysisJobType {
    pub fn display_name(&self) -> &'static str {
        match self {
            AnalysisJobType::SpeechToText => "Speech to Text",
            AnalysisJobType::AutomaticCaptions => "Automatic Captions",
            AnalysisJobType::SilenceDetection => "Silence Detection",
            AnalysisJobType::SceneDetection => "Scene Detection",
            AnalysisJobType::BeatDetection => "Beat Detection",
            AnalysisJobType::AutoReframe => "Auto Reframe",
            AnalysisJobType::BackgroundRemoval => "Background Removal",
            AnalysisJobType::ObjectDetection => "Object Detection",
            AnalysisJobType::ObjectTracking => "Object Tracking",
        }
    }

    pub fn required_capability(&self) -> vicut_plugin::Capability {
        match self {
            AnalysisJobType::SpeechToText => vicut_plugin::Capability::MediaRead,
            AnalysisJobType::AutomaticCaptions => vicut_plugin::Capability::MediaRead,
            AnalysisJobType::SilenceDetection => vicut_plugin::Capability::MediaRead,
            AnalysisJobType::SceneDetection => vicut_plugin::Capability::MediaRead,
            AnalysisJobType::BeatDetection => vicut_plugin::Capability::MediaRead,
            AnalysisJobType::AutoReframe => vicut_plugin::Capability::MediaRead,
            AnalysisJobType::BackgroundRemoval => vicut_plugin::Capability::MediaRead,
            AnalysisJobType::ObjectDetection => vicut_plugin::Capability::MediaRead,
            AnalysisJobType::ObjectTracking => vicut_plugin::Capability::MediaRead,
        }
    }
}

/// Job execution status
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnalysisJobStatus {
    Pending,
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

/// Progress information for a running job
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobProgress {
    pub job_id: JobId,
    pub status: AnalysisJobStatus,
    pub progress: f32, // 0.0 - 1.0
    pub current_step: String,
    pub processed_frames: u64,
    pub total_frames: u64,
    pub elapsed_sec: f64,
    pub eta_sec: Option<f64>,
    pub error: Option<String>,
}

/// Options for configuring an analysis job
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobOptions {
    pub provider: Option<String>, // Provider ID, None = auto-select
    pub model: Option<String>,    // Model ID, None = provider default
    pub language: Option<String>, // For speech/captions
    pub confidence_threshold: Option<f32>,
    pub min_duration_sec: Option<f32>,
    pub max_duration_sec: Option<f32>,
    pub custom_params: HashMap<String, serde_json::Value>,
    pub priority: JobPriority,
    pub timeout_sec: Option<u32>,
}

impl Default for JobOptions {
    fn default() -> Self {
        Self {
            provider: None,
            model: None,
            language: None,
            confidence_threshold: Some(0.5),
            min_duration_sec: None,
            max_duration_sec: None,
            custom_params: HashMap::new(),
            priority: JobPriority::Normal,
            timeout_sec: Some(300),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobPriority {
    Low,
    Normal,
    High,
    Critical,
}

/// Configuration for an external provider
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConfig {
    pub provider_id: String,
    pub api_key: Option<String>,
    pub endpoint: Option<String>,
    pub model: Option<String>,
    pub params: HashMap<String, serde_json::Value>,
    pub enabled: bool,
}

/// Base analysis job trait
pub trait AnalysisJob: Send + Sync {
    fn job_type(&self) -> AnalysisJobType;
    fn job_id(&self) -> JobId;
    fn asset_handle(&self) -> AssetHandle;
    fn options(&self) -> &JobOptions;
    fn provider_config(&self) -> Option<&ProviderConfig>;
    
    /// Execute the analysis job
    async fn execute(&self, api: &dyn PluginApi, progress_tx: tokio::sync::mpsc::Sender<JobProgress>) 
        -> PluginResult<AnalysisResult>;
    
    /// Cancel the job
    fn cancel(&self) -> PluginResult<()>;
    
    /// Get current progress
    fn progress(&self) -> JobProgress;
}

/// Result of an analysis job
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum AnalysisResult {
    SpeechToText(SpeechToTextResult),
    AutomaticCaptions(CaptionResult),
    SilenceDetection(SilenceDetectionResult),
    SceneDetection(SceneDetectionResult),
    BeatDetection(BeatDetectionResult),
    AutoReframe(AutoReframeResult),
    BackgroundRemoval(BackgroundRemovalResult),
    ObjectDetection(ObjectDetectionResult),
    ObjectTracking(ObjectTrackingResult),
    Error { message: String },
}

/// Speech-to-text result
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechToTextResult {
    pub language: String,
    pub segments: Vec<SpeechSegment>,
    pub full_text: String,
    pub confidence: f32,
    pub duration_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechSegment {
    pub id: u32,
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    pub confidence: f32,
    pub speaker_id: Option<String>,
    pub words: Option<Vec<WordTimestamp>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordTimestamp {
    pub word: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub confidence: f32,
}

/// Automatic captions result
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionResult {
    pub language: String,
    pub cues: Vec<CaptionCue>,
    pub style: Option<CaptionStyle>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionCue {
    pub id: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    pub confidence: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionStyle {
    pub font_family: String,
    pub font_size: u32,
    pub color: String,
    pub background_color: String,
    pub background_opacity: f32,
    pub position: CaptionPosition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptionPosition {
    Bottom,
    Top,
    Center,
}

/// Silence detection result
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SilenceDetectionResult {
    pub segments: Vec<SilenceSegment>,
    pub threshold_db: f32,
    pub min_duration_sec: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SilenceSegment {
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
    pub avg_level_db: f32,
}

/// Scene detection result
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneDetectionResult {
    pub scenes: Vec<SceneBoundary>,
    pub algorithm: String,
    pub threshold: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneBoundary {
    pub scene_id: u32,
    pub start_sec: f64,
    pub end_sec: f64,
    pub start_frame: u64,
    pub end_frame: u64,
    pub confidence: f32,
    pub detection_method: SceneDetectionMethod,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SceneDetectionMethod {
    ContentAware,
    HistogramDiff,
    EdgeChange,
    Adaptive,
}

/// Beat detection result
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BeatDetectionResult {
    pub beats: Vec<Beat>,
    pub bpm: f32,
    pub confidence: f32,
    pub time_signature: Option<TimeSignature>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Beat {
    pub time_sec: f64,
    pub strength: f32,
    pub bar_number: Option<u32>,
    pub beat_number: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeSignature {
    pub numerator: u32,
    pub denominator: u32,
}

/// Auto reframe result
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoReframeResult {
    pub keyframes: Vec<ReframeKeyframe>,
    pub target_aspect_ratio: f32,
    pub smoothing: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReframeKeyframe {
    pub time_sec: f64,
    pub x: f32,      // Normalized 0-1
    pub y: f32,      // Normalized 0-1
    pub scale: f32,  // Normalized 0-1
    pub confidence: f32,
}

/// Background removal result
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundRemovalResult {
    pub mask_asset: AssetHandle, // Alpha mask as asset
    pub foreground_asset: Option<AssetHandle>, // Separated foreground
    pub model: String,
    pub quality: BackgroundQuality,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackgroundQuality {
    Fast,
    Balanced,
    High,
}

/// Object detection result
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectDetectionResult {
    pub detections: Vec<ObjectDetection>,
    pub model: String,
    pub classes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectDetection {
    pub id: u32,
    pub class_id: u32,
    pub class_name: String,
    pub confidence: f32,
    pub bbox: BoundingBox,
    pub time_sec: f64, // For video: timestamp of detection
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoundingBox {
    pub x: f32,      // Normalized 0-1
    pub y: f32,      // Normalized 0-1
    pub width: f32,  // Normalized 0-1
    pub height: f32, // Normalized 0-1
}

/// Object tracking result
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectTrackingResult {
    pub tracks: Vec<ObjectTrack>,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectTrack {
    pub track_id: u32,
    pub class_id: u32,
    pub class_name: String,
    pub detections: Vec<TrackedDetection>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedDetection {
    pub time_sec: f64,
    pub bbox: BoundingBox,
    pub confidence: f32,
    pub occluded: bool,
}

/// Concrete job implementations
pub mod speech_to_text;
pub mod captions;
pub mod silence;
pub mod scene;
pub mod beat;
pub mod reframe;
pub mod background;
pub mod object;

// Re-export concrete job types
pub use speech_to_text::SpeechToTextJob;
pub use captions::CaptionJob;
pub use silence::SilenceDetectionJob;
pub use scene::SceneDetectionJob;
pub use beat::BeatDetectionJob;
pub use reframe::AutoReframeJob;
pub use background::BackgroundRemovalJob;
pub use object::{ObjectDetectionJob, ObjectTrackingJob};