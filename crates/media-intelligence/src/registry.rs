//! Media Intelligence Registry and Job Queue
//!
//! Manages analysis jobs, provider registry, and plugin lifecycle.

use super::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use uuid::Uuid;
use vicut_plugin::{PluginApi, PluginResult, TaskHandle, AssetHandle};
use crate::jobs::{AnalysisJob, AnalysisJobType, AnalysisJobStatus, JobId, JobProgress, JobOptions, ProviderConfig};
use crate::providers::{ProviderRegistry, AnalysisProvider, ProviderError};
use crate::plugins::create_all_plugins;

/// Handle to a running analysis job
#[derive(Debug, Clone)]
pub struct JobHandle {
    pub job_id: JobId,
    pub job_type: AnalysisJobType,
    pub asset_handle: AssetHandle,
    pub status: Arc<Mutex<AnalysisJobStatus>>,
    pub progress: Arc<Mutex<JobProgress>>,
    pub cancelled: Arc<Mutex<bool>>,
    pub result: Arc<Mutex<Option<crate::jobs::AnalysisResult>>>,
    pub started_at: Instant,
    pub task_handle: Option<TaskHandle>,
}

impl JobHandle {
    pub fn new(
        job_id: JobId,
        job_type: AnalysisJobType,
        asset_handle: AssetHandle,
    ) -> Self {
        Self {
            job_id,
            job_type,
            asset_handle,
            status: Arc::new(Mutex::new(AnalysisJobStatus::Pending)),
            progress: Arc::new(Mutex::new(JobProgress {
                job_id,
                status: AnalysisJobStatus::Pending,
                progress: 0.0,
                current_step: "Queued".to_string(),
                processed_frames: 0,
                total_frames: 0,
                elapsed_sec: 0.0,
                eta_sec: None,
                error: None,
            })),
            cancelled: Arc::new(Mutex::new(false)),
            result: Arc::new(Mutex::new(None)),
            started_at: Instant::now(),
            task_handle: None,
        }
    }
    
    pub fn cancel(&self) -> PluginResult<()> {
        *self.cancelled.lock().unwrap() = true;
        *self.status.lock().unwrap() = AnalysisJobStatus::Cancelled;
        if let Some(task) = &self.task_handle {
            // Would cancel the background task
        }
        Ok(())
    }
    
    pub fn get_progress(&self) -> JobProgress {
        self.progress.lock().unwrap().clone()
    }
    
    pub fn get_status(&self) -> AnalysisJobStatus {
        *self.status.lock().unwrap()
    }
    
    pub fn get_result(&self) -> Option<crate::jobs::AnalysisResult> {
        self.result.lock().unwrap().clone()
    }
    
    pub fn is_complete(&self) -> bool {
        matches!(
            *self.status.lock().unwrap(),
            AnalysisJobStatus::Completed | AnalysisJobStatus::Failed | AnalysisJobStatus::Cancelled
        )
    }
}

/// Job queue for managing analysis jobs
pub struct JobQueue {
    pending: Mutex<Vec<JobHandle>>,
    running: Mutex<HashMap<JobId, JobHandle>>,
    completed: Mutex<HashMap<JobId, JobHandle>>,
    max_concurrent: usize,
    api: Arc<dyn PluginApi + Send + Sync>,
}

impl JobQueue {
    pub fn new(api: Arc<dyn PluginApi + Send + Sync>, max_concurrent: usize) -> Self {
        Self {
            pending: Mutex::new(Vec::new()),
            running: Mutex::new(HashMap::new()),
            completed: Mutex::new(HashMap::new()),
            max_concurrent,
            api,
        }
    }
    
    /// Submit a new analysis job
    pub fn submit(
        &self,
        job_type: AnalysisJobType,
        asset_handle: AssetHandle,
        options: JobOptions,
        provider_config: Option<ProviderConfig>,
    ) -> PluginResult<JobHandle> {
        let job = self.create_job(job_type, asset_handle, options, provider_config)?;
        let handle = job.handle.clone();
        
        self.pending.lock().unwrap().push(job);
        self.process_queue();
        
        Ok(handle)
    }
    
    fn create_job(
        &self,
        job_type: AnalysisJobType,
        asset_handle: AssetHandle,
        options: JobOptions,
        provider_config: Option<ProviderConfig>,
    ) -> PluginResult<Box<dyn AnalysisJob>> {
        let job: Box<dyn AnalysisJob> = match job_type {
            AnalysisJobType::SpeechToText => Box::new(crate::jobs::SpeechToTextJob::new(asset_handle, options, provider_config)),
            AnalysisJobType::AutomaticCaptions => Box::new(crate::jobs::CaptionJob::new(asset_handle, options, provider_config)),
            AnalysisJobType::SilenceDetection => Box::new(crate::jobs::SilenceDetectionJob::new(asset_handle, options, provider_config)),
            AnalysisJobType::SceneDetection => Box::new(crate::jobs::SceneDetectionJob::new(asset_handle, options, provider_config)),
            AnalysisJobType::BeatDetection => Box::new(crate::jobs::BeatDetectionJob::new(asset_handle, options, provider_config)),
            AnalysisJobType::AutoReframe => Box::new(crate::jobs::AutoReframeJob::new(asset_handle, options, provider_config)),
            AnalysisJobType::BackgroundRemoval => Box::new(crate::jobs::BackgroundRemovalJob::new(asset_handle, options, provider_config)),
            AnalysisJobType::ObjectDetection => Box::new(crate::jobs::ObjectDetectionJob::new(asset_handle, options, provider_config)),
            AnalysisJobType::ObjectTracking => Box::new(crate::jobs::ObjectTrackingJob::new(asset_handle, options, provider_config)),
        };
        Ok(job)
    }
    
    fn process_queue(&self) {
        let mut pending = self.pending.lock().unwrap();
        let mut running = self.running.lock().unwrap();
        
        while running.len() < self.max_concurrent {
            if let Some(mut job) = pending.pop() {
                let handle = job.handle.clone();
                *handle.status.lock().unwrap() = AnalysisJobStatus::Running;
                running.insert(handle.job_id, handle.clone());
                
                // Spawn background task
                let api = self.api.clone();
                let progress_tx = handle.progress.clone();
                let status_tx = handle.status.clone();
                let result_tx = handle.result.clone();
                let cancelled = handle.cancelled.clone();
                let job_id = handle.job_id;
                
                let task_handle = api.spawn_task(crate::api::TaskOptions {
                    name: format!("analysis-{:?}", job.job_type()),
                    payload: serde_json::json!({ "job_id": job_id.0 }),
                })?;
                
                handle.task_handle = Some(task_handle);
                
                tokio::spawn(async move {
                    let (tx, mut rx) = mpsc::channel::<JobProgress>(32);
                    
                    let exec_handle = tokio::spawn(async move {
                        job.execute(&*api, tx).await
                    });
                    
                    while let Some(progress) = rx.recv().await {
                        *progress_tx.lock().unwrap() = progress.clone();
                        *status_tx.lock().unwrap() = progress.status;
                    }
                    
                    match exec_handle.await {
                        Ok(Ok(result)) => {
                            *result_tx.lock().unwrap() = Some(result);
                            *status_tx.lock().unwrap() = AnalysisJobStatus::Completed;
                        }
                        Ok(Err(e)) => {
                            let mut p = progress_tx.lock().unwrap();
                            p.status = AnalysisJobStatus::Failed;
                            p.error = Some(e.to_string());
                            *status_tx.lock().unwrap() = AnalysisJobStatus::Failed;
                        }
                        Err(_) => {
                            *status_tx.lock().unwrap() = AnalysisJobStatus::Failed;
                        }
                    }
                });
                
                break; // Process one at a time for now
            }
        }
    }
    
    /// Get job by ID
    pub fn get_job(&self, job_id: JobId) -> Option<JobHandle> {
        // Check running
        if let Some(handle) = self.running.lock().unwrap().get(&job_id) {
            return Some(handle.clone());
        }
        // Check completed
        if let Some(handle) = self.completed.lock().unwrap().get(&job_id) {
            return Some(handle.clone());
        }
        // Check pending
        self.pending.lock().unwrap().iter().find(|h| h.job_id == job_id).cloned()
    }
    
    /// Cancel a job
    pub fn cancel_job(&self, job_id: JobId) -> PluginResult<()> {
        if let Some(handle) = self.get_job(job_id) {
            handle.cancel()?;
        }
        Ok(())
    }
    
    /// List all jobs
    pub fn list_jobs(&self, status_filter: Option<AnalysisJobStatus>) -> Vec<JobHandle> {
        let mut jobs = Vec::new();
        
        for handle in self.pending.lock().unwrap().iter() {
            if status_filter.map_or(true, |s| *handle.status.lock().unwrap() == s) {
                jobs.push(handle.clone());
            }
        }
        
        for handle in self.running.lock().unwrap().values() {
            if status_filter.map_or(true, |s| *handle.status.lock().unwrap() == s) {
                jobs.push(handle.clone());
            }
        }
        
        for handle in self.completed.lock().unwrap().values() {
            if status_filter.map_or(true, |s| *handle.status.lock().unwrap() == s) {
                jobs.push(handle.clone());
            }
        }
        
        jobs
    }
    
    /// Clean up completed jobs older than max_age
    pub fn cleanup(&self, max_age: Duration) {
        let mut completed = self.completed.lock().unwrap();
        let now = Instant::now();
        completed.retain(|_, handle| now.duration_since(handle.started_at) < max_age);
    }
}

/// Main media intelligence registry
pub struct MediaIntelligenceRegistry {
    provider_registry: Arc<ProviderRegistry>,
    job_queue: Arc<JobQueue>,
    plugins: RwLock<Vec<Box<dyn Plugin + Send>>>,
    capability_detector: Arc<crate::capabilities::CapabilityDetector>,
    config: Arc<RwLock<MediaIntelligenceConfig>>,
}

impl MediaIntelligenceRegistry {
    pub fn new(api: Arc<dyn PluginApi + Send + Sync>) -> PluginResult<Self> {
        let provider_registry = Arc::new(ProviderRegistry::default());
        let job_queue = Arc::new(JobQueue::new(api.clone(), 2));
        let capability_detector = Arc::new(crate::capabilities::CapabilityDetector::new(
            crate::capabilities::FallbackStrategy::LocalFirst
        ));
        let config = Arc::new(RwLock::new(MediaIntelligenceConfig::default()));
        
        let registry = Self {
            provider_registry: provider_registry.clone(),
            job_queue,
            plugins: RwLock::new(Vec::new()),
            capability_detector,
            config,
        };
        
        // Register built-in providers
        Self::register_builtin_providers(&provider_registry)?;
        
        Ok(registry)
    }
    
    fn register_builtin_providers(registry: &ProviderRegistry) -> PluginResult<()> {
        // Register native FFmpeg provider
        #[cfg(feature = "ffmpeg")]
        {
            if let Ok(provider) = crate::providers::local::native::NativeProvider::new() {
                registry.register(Arc::new(provider));
            }
        }
        
        // Register ONNX provider
        #[cfg(feature = "onnx")]
        {
            if let Ok(provider) = crate::providers::local::onnx::OnnxProvider::new() {
                registry.register(Arc::new(provider));
            }
        }
        
        // Register Candle provider
        #[cfg(feature = "candle")]
        {
            if let Ok(provider) = crate::providers::local::candle::CandleProvider::new() {
                registry.register(Arc::new(provider));
            }
        }
        
        Ok(())
    }
    
    /// Load all plugins
    pub fn load_plugins(&self) -> PluginResult<()> {
        let plugins = create_all_plugins();
        for mut plugin in plugins {
            // Initialize plugin (simplified - would need actual API)
            // plugin.init(&mut api).await?;
            self.plugins.write().unwrap().push(plugin);
        }
        Ok(())
    }
    
    /// Get provider registry
    pub fn providers(&self) -> &ProviderRegistry {
        &self.provider_registry
    }
    
    /// Get job queue
    pub fn jobs(&self) -> &JobQueue {
        &self.job_queue
    }
    
    /// Get capability detector
    pub fn detector(&self) -> &crate::capabilities::CapabilityDetector {
        &self.capability_detector
    }
    
    /// Get configuration
    pub fn config(&self) -> &MediaIntelligenceConfig {
        &self.config.read().unwrap()
    }
    
    /// Update configuration
    pub fn set_config(&self, config: MediaIntelligenceConfig) {
        *self.config.write().unwrap() = config;
    }
    
    /// Submit an analysis job
    pub fn analyze(
        &self,
        job_type: AnalysisJobType,
        asset_handle: AssetHandle,
        options: JobOptions,
    ) -> PluginResult<JobHandle> {
        let config = self.config.read().unwrap();
        let provider_config = config.provider_configs.get(&options.provider.clone().unwrap_or_default()).cloned();
        
        self.job_queue.submit(job_type, asset_handle, options, provider_config)
    }
    
    /// Get job handle
    pub fn get_job(&self, job_id: JobId) -> Option<JobHandle> {
        self.job_queue.get_job(job_id)
    }
    
    /// Cancel a job
    pub fn cancel_job(&self, job_id: JobId) -> PluginResult<()> {
        self.job_queue.cancel_job(job_id)
    }
    
    /// List jobs
    pub fn list_jobs(&self, status: Option<AnalysisJobStatus>) -> Vec<JobHandle> {
        self.job_queue.list_jobs(status)
    }
    
    /// Shutdown
    pub async fn shutdown(&self) -> PluginResult<()> {
        // Shutdown providers
        self.provider_registry.shutdown_all().await?;
        Ok(())
    }
}

/// Configuration for media intelligence
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaIntelligenceConfig {
    pub enabled: bool,
    pub auto_analyze_on_import: bool,
    pub default_provider: Option<String>,
    pub provider_configs: HashMap<String, crate::providers::ProviderConfig>,
    pub fallback_strategy: crate::capabilities::FallbackStrategy,
    pub max_concurrent_jobs: usize,
    pub job_timeout_sec: u32,
    pub cache_results: bool,
    pub result_retention_days: u32,
}

impl Default for MediaIntelligenceConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_analyze_on_import: false,
            default_provider: None,
            provider_configs: HashMap::new(),
            fallback_strategy: crate::capabilities::FallbackStrategy::LocalFirst,
            max_concurrent_jobs: 2,
            job_timeout_sec: 300,
            cache_results: true,
            result_retention_days: 30,
        }
    }
}

/// Global registry instance
static GLOBAL_REGISTRY: OnceLock<MediaIntelligenceRegistry> = OnceLock::new();

impl MediaIntelligenceRegistry {
    pub fn global() -> Option<&'static MediaIntelligenceRegistry> {
        GLOBAL_REGISTRY.get()
    }
    
    pub fn initialize_global(api: Arc<dyn PluginApi + Send + Sync>) -> PluginResult<&'static MediaIntelligenceRegistry> {
        GLOBAL_REGISTRY.get_or_try_init(|| Self::new(api))
    }
}