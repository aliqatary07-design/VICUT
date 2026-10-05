//! Provider abstraction for media intelligence models
//!
//! Providers encapsulate the actual ML/AI model execution. They can be:
//! - Local (ONNX Runtime, Candle, native)
//! - External (HTTP API, gRPC)
//! - Hybrid (local with optional cloud fallback)

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use vicut_core::MediaTime;
use crate::jobs::{
    SpeechToTextResult, CaptionResult, SilenceDetectionResult, SceneDetectionResult,
    BeatDetectionResult, AutoReframeResult, BackgroundRemovalResult,
    ObjectDetectionResult, ObjectTrackingResult,
};
use crate::capabilities::HardwareCapabilities;

/// Provider capability - what this provider can do
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderCapability {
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

impl ProviderCapability {
    pub fn to_job_type(&self) -> crate::jobs::AnalysisJobType {
        match self {
            ProviderCapability::SpeechToText => crate::jobs::AnalysisJobType::SpeechToText,
            ProviderCapability::AutomaticCaptions => crate::jobs::AnalysisJobType::AutomaticCaptions,
            ProviderCapability::SilenceDetection => crate::jobs::AnalysisJobType::SilenceDetection,
            ProviderCapability::SceneDetection => crate::jobs::AnalysisJobType::SceneDetection,
            ProviderCapability::BeatDetection => crate::jobs::AnalysisJobType::BeatDetection,
            ProviderCapability::AutoReframe => crate::jobs::AnalysisJobType::AutoReframe,
            ProviderCapability::BackgroundRemoval => crate::jobs::AnalysisJobType::BackgroundRemoval,
            ProviderCapability::ObjectDetection => crate::jobs::AnalysisJobType::ObjectDetection,
            ProviderCapability::ObjectTracking => crate::jobs::AnalysisJobType::ObjectTracking,
        }
    }
}

/// Metadata about a provider
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderMetadata {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub capabilities: Vec<ProviderCapability>,
    pub supported_models: Vec<ModelInfo>,
    pub requires_gpu: bool,
    pub requires_network: bool,
    pub min_memory_mb: u32,
    pub license: String,
}

/// Information about a model
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub capability: ProviderCapability,
    pub description: String,
    pub languages: Vec<String>, // For speech/captions
    pub input_formats: Vec<String>,
    pub output_formats: Vec<String>,
    pub size_mb: u64,
    pub accuracy_score: Option<f32>,
    pub speed_score: Option<f32>, // Relative performance
    pub requires_gpu: bool,
    pub min_memory_mb: u32,
}

/// Provider execution error
#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("Model not found: {0}")]
    ModelNotFound(String),
    #[error("Model load failed: {0}")]
    ModelLoadFailed(String),
    #[error("Inference failed: {0}")]
    InferenceFailed(String),
    #[error("Invalid input: {0}")]
    InvalidInput(String),
    #[error("Provider not available: {0}")]
    NotAvailable(String),
    #[error("Insufficient resources: {0}")]
    InsufficientResources(String),
    #[error("Network error: {0}")]
    NetworkError(String),
    #[error("Authentication failed")]
    AuthFailed,
    #[error("Rate limited")]
    RateLimited,
    #[error("Cancelled")]
    Cancelled,
    #[error("Internal error: {0}")]
    Internal(String),
}

/// Trait for analysis providers
#[async_trait]
pub trait AnalysisProvider: Send + Sync {
    fn metadata(&self) -> &ProviderMetadata;
    
    fn capabilities(&self) -> &[ProviderCapability] {
        &self.metadata().capabilities
    }
    
    fn supports(&self, capability: ProviderCapability) -> bool {
        self.capabilities().contains(&capability)
    }
    
    fn models_for(&self, capability: ProviderCapability) -> Vec<&ModelInfo> {
        self.metadata().supported_models.iter()
            .filter(|m| m.capability == capability)
            .collect()
    }
    
    fn default_model(&self, capability: ProviderCapability) -> Option<&ModelInfo> {
        self.models_for(capability).into_iter().next()
    }
    
    /// Check if provider is ready (models loaded, etc.)
    async fn is_ready(&self) -> bool;
    
    /// Initialize provider (load models, connect to services)
    async fn initialize(&mut self) -> Result<(), ProviderError>;
    
    /// Shutdown provider (unload models, disconnect)
    async fn shutdown(&mut self) -> Result<(), ProviderError>;
    
    // Speech-to-text
    async fn transcribe(
        &self,
        audio_path: &Path,
        language: Option<&str>,
        confidence_threshold: Option<f32>,
        progress_callback: impl Fn(f32) + Send + Sync,
    ) -> Result<SpeechToTextResult, ProviderError>;
    
    // Automatic captions
    async fn generate_captions(
        &self,
        audio_path: &Path,
        language: Option<&str>,
        confidence_threshold: Option<f32>,
        progress_callback: impl Fn(f32) + Send + Sync,
    ) -> Result<CaptionResult, ProviderError>;
    
    // Silence detection
    async fn detect_silence(
        &self,
        audio_path: &Path,
        threshold_db: f32,
        min_duration_sec: f32,
        progress_callback: impl Fn(f32) + Send + Sync,
    ) -> Result<SilenceDetectionResult, ProviderError>;
    
    // Scene detection
    async fn detect_scenes(
        &self,
        video_path: &Path,
        threshold: f32,
        method: &str,
        progress_callback: impl Fn(f32) + Send + Sync,
    ) -> Result<SceneDetectionResult, ProviderError>;
    
    // Beat detection
    async fn detect_beats(
        &self,
        audio_path: &Path,
        progress_callback: impl Fn(f32) + Send + Sync,
    ) -> Result<BeatDetectionResult, ProviderError>;
    
    // Auto reframe
    async fn auto_reframe(
        &self,
        video_path: &Path,
        target_aspect_ratio: f32,
        smoothing: f32,
        progress_callback: impl Fn(f32) + Send + Sync,
    ) -> Result<AutoReframeResult, ProviderError>;
    
    // Background removal
    async fn remove_background(
        &self,
        video_path: &Path,
        quality: crate::jobs::BackgroundQuality,
        progress_callback: impl Fn(f32) + Send + Sync,
    ) -> Result<BackgroundRemovalResult, ProviderError>;
    
    // Object detection
    async fn detect_objects(
        &self,
        video_path: &Path,
        confidence: f32,
        classes: &[String],
        progress_callback: impl Fn(f32) + Send + Sync,
    ) -> Result<ObjectDetectionResult, ProviderError>;
    
    // Object tracking
    async fn track_objects(
        &self,
        video_path: &Path,
        confidence: f32,
        classes: &[String],
        progress_callback: impl Fn(f32) + Send + Sync,
    ) -> Result<ObjectTrackingResult, ProviderError>;
}

/// Local provider - runs models on-device
pub mod local;

/// External provider - calls remote APIs
pub mod external;

/// Provider registry - manages available providers
pub struct ProviderRegistry {
    providers: Mutex<HashMap<String, Arc<dyn AnalysisProvider>>>,
    capabilities_index: Mutex<HashMap<ProviderCapability, Vec<String>>>,
}

impl ProviderRegistry {
    pub fn global() -> &'static ProviderRegistry {
        static INSTANCE: OnceLock<ProviderRegistry> = OnceLock::new();
        INSTANCE.get_or_init(|| ProviderRegistry::new())
    }
    
    fn new() -> Self {
        Self {
            providers: Mutex::new(HashMap::new()),
            capabilities_index: Mutex::new(HashMap::new()),
        }
    }
    
    pub fn register(&self, provider: Arc<dyn AnalysisProvider>) {
        let id = provider.metadata().id.clone();
        let caps = provider.capabilities().to_vec();
        
        self.providers.lock().unwrap().insert(id.clone(), provider);
        
        for cap in caps {
            self.capabilities_index.lock().unwrap()
                .entry(cap)
                .or_default()
                .push(id.clone());
        }
    }
    
    pub fn unregister(&self, id: &str) {
        if let Some(provider) = self.providers.lock().unwrap().remove(id) {
            for cap in provider.capabilities() {
                if let Some(list) = self.capabilities_index.lock().unwrap().get_mut(cap) {
                    list.retain(|x| x != id);
                }
            }
        }
    }
    
    pub fn get(&self, id: &str) -> Option<Arc<dyn AnalysisProvider>> {
        self.providers.lock().unwrap().get(id).cloned()
    }
    
    pub fn get_best_for(&self, capability: crate::jobs::AnalysisJobType) -> Option<Arc<dyn AnalysisProvider>> {
        let cap = match capability {
            crate::jobs::AnalysisJobType::SpeechToText => ProviderCapability::SpeechToText,
            crate::jobs::AnalysisJobType::AutomaticCaptions => ProviderCapability::AutomaticCaptions,
            crate::jobs::AnalysisJobType::SilenceDetection => ProviderCapability::SilenceDetection,
            crate::jobs::AnalysisJobType::SceneDetection => ProviderCapability::SceneDetection,
            crate::jobs::AnalysisJobType::BeatDetection => ProviderCapability::BeatDetection,
            crate::jobs::AnalysisJobType::AutoReframe => ProviderCapability::AutoReframe,
            crate::jobs::AnalysisJobType::BackgroundRemoval => ProviderCapability::BackgroundRemoval,
            crate::jobs::AnalysisJobType::ObjectDetection => ProviderCapability::ObjectDetection,
            crate::jobs::AnalysisJobType::ObjectTracking => ProviderCapability::ObjectTracking,
        };
        
        let providers = self.capabilities_index.lock().unwrap();
        providers.get(&cap)
            .and_then(|list| list.first())
            .and_then(|id| self.providers.lock().unwrap().get(id).cloned())
    }
    
    pub fn list_all(&self) -> Vec<Arc<dyn AnalysisProvider>> {
        self.providers.lock().unwrap().values().cloned().collect()
    }
    
    pub fn list_by_capability(&self, capability: ProviderCapability) -> Vec<Arc<dyn AnalysisProvider>> {
        self.capabilities_index.lock().unwrap()
            .get(&capability)
            .map(|ids| {
                let providers = self.providers.lock().unwrap();
                ids.iter()
                    .filter_map(|id| providers.get(id).cloned())
                    .collect()
            })
            .unwrap_or_default()
    }
    
    pub async fn initialize_all(&self) -> Result<(), ProviderError> {
        let providers = self.providers.lock().unwrap().values().cloned().collect::<Vec<_>>();
        for provider in providers {
            let mut provider = Arc::into_inner(provider).unwrap(); // Simplified
            provider.initialize().await?;
        }
        Ok(())
    }
    
    pub async fn shutdown_all(&self) -> Result<(), ProviderError> {
        let providers = self.providers.lock().unwrap().values().cloned().collect::<Vec<_>>();
        for provider in providers {
            let mut provider = Arc::into_inner(provider).unwrap(); // Simplified
            provider.shutdown().await?;
        }
        Ok(())
    }
}

impl Default for ProviderRegistry {
    fn default() -> Self {
        Self::new()
    }
}

// Provider config for user settings
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConfig {
    pub provider_id: String,
    pub enabled: bool,
    pub preferred_model: Option<String>,
    pub api_key: Option<String>,
    pub endpoint: Option<String>,
    pub parameters: HashMap<String, serde_json::Value>,
    pub fallback_enabled: bool,
    pub fallback_providers: Vec<String>,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            provider_id: String::new(),
            enabled: true,
            preferred_model: None,
            api_key: None,
            endpoint: None,
            parameters: HashMap::new(),
            fallback_enabled: true,
            fallback_providers: vec![],
        }
    }
}