//! Speech-to-text analysis job

use super::*;
use std::sync::Arc;
use tokio::sync::Mutex;
use vicut_plugin::{PluginApi, PluginResult, AssetHandle};
use crate::providers::{AnalysisProvider, ProviderRegistry};
use crate::providers::ProviderRegistry;
use std::path::Path;

pub struct SpeechToTextJob {
    job_id: JobId,
    asset: AssetHandle,
    options: JobOptions,
    provider_config: Option<ProviderConfig>,
    progress: Arc<Mutex<JobProgress>>,
    cancelled: Arc<Mutex<bool>>,
}

impl SpeechToTextJob {
    pub fn new(asset: AssetHandle, options: JobOptions, provider_config: Option<ProviderConfig>) -> Self {
        let job_id = JobId::new();
        Self {
            job_id,
            asset,
            options,
            provider_config,
            progress: Arc::new(Mutex::new(JobProgress {
                job_id,
                status: AnalysisJobStatus::Pending,
                progress: 0.0,
                current_step: "Initializing".to_string(),
                processed_frames: 0,
                total_frames: 0,
                elapsed_sec: 0.0,
                eta_sec: None,
                error: None,
            })),
            cancelled: Arc::new(Mutex::new(false)),
        }
    }

    async fn update_progress(&self, progress: f32, step: &str, processed: u64, total: u64, elapsed: f64) {
        let mut p = self.progress.lock().await;
        p.progress = progress.clamp(0.0, 1.0);
        p.current_step = step.to_string();
        p.processed_frames = processed;
        p.total_frames = total;
        p.elapsed_sec = elapsed;
        if progress > 0.0 && progress < 1.0 {
            p.eta_sec = Some(elapsed / progress as f64 * (1.0 - progress as f64));
        }
    }
}

impl AnalysisJob for SpeechToTextJob {
    fn job_type(&self) -> AnalysisJobType {
        AnalysisJobType::SpeechToText
    }

    fn job_id(&self) -> JobId {
        self.job_id
    }

    fn asset_handle(&self) -> AssetHandle {
        self.asset
    }

    fn options(&self) -> &JobOptions {
        &self.options
    }

    fn provider_config(&self) -> Option<&ProviderConfig> {
        self.provider_config.as_ref()
    }

    async fn execute(&self, api: &dyn PluginApi, progress_tx: tokio::sync::mpsc::Sender<JobProgress>) 
        -> PluginResult<AnalysisResult> 
    {
        *self.progress.lock().await = JobProgress {
            status: AnalysisJobStatus::Running,
            ..self.progress.lock().await.clone()
        };
        let _ = progress_tx.send(self.progress.lock().await.clone()).await;

        // Check cancellation
        if *self.cancelled.lock().await {
            return Ok(AnalysisResult::Error { message: "Cancelled".to_string() });
        }

        // Get provider
        let provider_registry = ProviderRegistry::global();
        let provider = if let Some(provider_id) = &self.options.provider {
            provider_registry.get(provider_id)
        } else {
            provider_registry.get_best_for(AnalysisJobType::SpeechToText)
        }.ok_or_else(|| vicut_plugin::PluginApiError::Internal { 
            message: "No suitable speech-to-text provider found".to_string() 
        })?;

        // Get asset path
        let asset_path = api.get_asset_path(None, &self.asset.to_string())?; // Simplified

        self.update_progress(0.1, "Loading audio", 0, 1, 0.0).await;
        let _ = progress_tx.send(self.progress.lock().await.clone()).await;

        // Check cancellation
        if *self.cancelled.lock().await {
            return Ok(AnalysisResult::Error { message: "Cancelled".to_string() });
        }

        // Execute provider
        let result = provider.transcribe(
            &Path::new(&asset_path),
            self.options.language.as_deref(),
            self.options.confidence_threshold,
            |p| {
                let _ = self.update_progress(p * 0.8 + 0.1, "Transcribing", 0, 1, 0.0);
            },
        ).await;

        // Check cancellation
        if *self.cancelled.lock().await {
            return Ok(AnalysisResult::Error { message: "Cancelled".to_string() });
        }

        match result {
            Ok(transcription) => {
                self.update_progress(1.0, "Complete", 1, 1, 0.0).await;
                let _ = progress_tx.send(self.progress.lock().await.clone()).await;
                
                *self.progress.lock().await = JobProgress {
                    status: AnalysisJobStatus::Completed,
                    ..self.progress.lock().await.clone()
                };

                Ok(AnalysisResult::SpeechToText(transcription))
            }
            Err(e) => {
                *self.progress.lock().await = JobProgress {
                    status: AnalysisJobStatus::Failed,
                    error: Some(e.to_string()),
                    ..self.progress.lock().await.clone()
                };
                let _ = progress_tx.send(self.progress.lock().await.clone()).await;
                
                Ok(AnalysisResult::Error { message: e.to_string() })
            }
        }
    }

    fn cancel(&self) -> PluginResult<()> {
        *self.cancelled.lock().await = true;
        Ok(())
    }

    fn progress(&self) -> JobProgress {
        self.progress.lock().await.clone()
    }
}