//! Background removal analysis job

use super::*;
use std::sync::Arc;
use tokio::sync::Mutex;
use vicut_plugin::{PluginApi, PluginResult, AssetHandle};
use crate::providers::{AnalysisProvider, ProviderRegistry};

pub struct BackgroundRemovalJob {
    job_id: JobId,
    asset: AssetHandle,
    options: JobOptions,
    provider_config: Option<ProviderConfig>,
    progress: Arc<Mutex<JobProgress>>,
    cancelled: Arc<Mutex<bool>>,
}

impl BackgroundRemovalJob {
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
}

impl AnalysisJob for BackgroundRemovalJob {
    fn job_type(&self) -> AnalysisJobType {
        AnalysisJobType::BackgroundRemoval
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

        if *self.cancelled.lock().await {
            return Ok(AnalysisResult::Error { message: "Cancelled".to_string() });
        }

        let provider_registry = ProviderRegistry::global();
        let provider = if let Some(provider_id) = &self.options.provider {
            provider_registry.get(provider_id)
        } else {
            provider_registry.get_best_for(AnalysisJobType::BackgroundRemoval)
        }.ok_or_else(|| vicut_plugin::PluginApiError::Internal { 
            message: "No suitable background removal provider found".to_string() 
        })?;

        let asset_path = api.get_asset_path(None, &self.asset.to_string())?;

        let quality = match self.options.custom_params.get("quality")
            .and_then(|v| v.as_str()) {
            Some("fast") => crate::jobs::BackgroundQuality::Fast,
            Some("high") => crate::jobs::BackgroundQuality::High,
            _ => crate::jobs::BackgroundQuality::Balanced,
        };

        let result = provider.remove_background(
            &asset_path,
            quality,
            |p| {
                let _ = self.update_progress(p, "Removing background", 0, 1, 0.0);
            },
        ).await;

        if *self.cancelled.lock().await {
            return Ok(AnalysisResult::Error { message: "Cancelled".to_string() });
        }

        match result {
            Ok(removal) => {
                self.update_progress(1.0, "Complete", 1, 1, 0.0).await;
                let _ = progress_tx.send(self.progress.lock().await.clone()).await;
                
                *self.progress.lock().await = JobProgress {
                    status: AnalysisJobStatus::Completed,
                    ..self.progress.lock().await.clone()
                };

                Ok(AnalysisResult::BackgroundRemoval(removal))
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