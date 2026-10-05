//! VICUT Media Intelligence — Optional AI/ML analysis capabilities
//!
//! This crate provides job-based media analysis capabilities that are:
//! - Optional (feature-gated, plugin-based)
//! - Non-blocking (worker/job infrastructure)
//! - Pluggable (provider abstraction)
//! - Privacy-respecting (local-first, explicit external provider config)
//! - Capability-aware (graceful fallbacks)

pub mod jobs;
pub mod providers;
pub mod capabilities;
pub mod plugins;
pub mod registry;

// Re-exports
pub use jobs::{
    AnalysisJob, AnalysisJobType, AnalysisJobStatus, AnalysisResult,
    SpeechToTextJob, CaptionJob, SilenceDetectionJob, SceneDetectionJob,
    BeatDetectionJob, AutoReframeJob, BackgroundRemovalJob, 
    ObjectDetectionJob, ObjectTrackingJob,
    JobProgress, JobOptions, ProviderConfig,
    SpeechSegment, WordTimestamp, CaptionCue, CaptionStyle, CaptionPosition,
    SilenceSegment, SceneBoundary, SceneDetectionMethod,
    Beat, TimeSignature, ReframeKeyframe, BackgroundQuality,
    ObjectDetection, BoundingBox, ObjectTrack, TrackedDetection,
};

pub use providers::{
    AnalysisProvider, ProviderCapability, ProviderMetadata, ModelInfo,
    LocalProvider, ExternalProvider, ProviderRegistry, ProviderError,
    ProviderConfig,
};

pub use capabilities::{
    HardwareCapabilities, ModelRequirements, FallbackStrategy,
    CapabilityDetector, ProviderRecommendation,
    SimdSupport,
};

pub use plugins::{
    MediaIntelligencePlugin, SpeechToTextPlugin, CaptionPlugin,
    SilenceDetectionPlugin, SceneDetectionPlugin, BeatDetectionPlugin,
    AutoReframePlugin, BackgroundRemovalPlugin, ObjectDetectionPlugin,
    ObjectTrackingPlugin,
    create_all_plugins,
};

pub use registry::{
    MediaIntelligenceRegistry, JobQueue, JobHandle, MediaIntelligenceConfig,
};