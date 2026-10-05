//! Object detection and tracking analysis jobs

use super::*;
use std::sync::Arc;
use tokio::sync::Mutex;
use vicut_plugin::{PluginApi, PluginResult, AssetHandle};
use crate::providers::{AnalysisProvider, ProviderRegistry};

pub struct ObjectDetectionJob {
    job_id: JobId,
    asset: AssetHandle,
    options: JobOptions,
    provider_config: Option<ProviderConfig>,
    progress: Arc<Mutex<JobProgress>>,
    cancelled: Arc<Mutex<bool>>,
}

impl ObjectDetectionJob {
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

impl AnalysisJob for ObjectDetectionJob {
    fn job_type(&self) -> AnalysisJobType {
        AnalysisJobType::ObjectDetection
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
            provider_registry.get_best_for(AnalysisJobType::ObjectDetection)
        }.ok_or_else(|| vicut_plugin::PluginApiError::Internal { 
            message: "No suitable object detection provider found".to_string() 
        })?;

        let asset_path = api.get_asset_path(None, &self.asset.to_string())?;

        let confidence = self.options.confidence_threshold.unwrap_or(0.5);
        let classes: Vec<String> = self.options.custom_params.get("classes")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();

        let result = provider.detect_objects(
            &asset_path,
            confidence,
            &classes,
            |p| {
                let _ = self.update_progress(p, "Detecting objects", 0, 1, 0.0);
            },
        ).await;

        if *self.cancelled.lock().await {
            return Ok(AnalysisResult::Error { message: "Cancelled".to_string() });
        }

        match result {
            Ok(detections) => {
                self.update_progress(1.0, "Complete", 1, 1, 0.0).await;
                let _ = progress_tx.send(self.progress.lock().await.clone()).await;
                
                *self.progress.lock().await = JobProgress {
                    status: AnalysisJobStatus::Completed,
                    ..self.progress.lock().await.clone()
                };

                Ok(AnalysisResult::ObjectDetection(detections))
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

pub struct ObjectTrackingJob {
    job_id: JobId,
    asset: AssetHandle,
    options: JobOptions,
    provider_config: Option<ProviderConfig>,
    progress: Arc<Mutex<JobProgress>>,
    cancelled: Arc<Mutex<bool>>,
}

impl ObjectTrackingJob {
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

impl AnalysisJob for ObjectTrackingJob {
    fn job_type(&self) -> AnalysisJobType {
        AnalysisJobType::ObjectTracking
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
            provider_registry.get_best_for(AnalysisJobType::ObjectTracking)
        }.ok_or_else(|| vicut_plugin::PluginApiError::Internal { 
            message: "No suitable object tracking provider found".to_string() 
        })?;

        let asset_path = api.get_asset_path(None, &self.asset.to_string())?;

        let confidence = self.options.confidence_threshold.unwrap_or(0.5);
        let classes: Vec<String> = self.options.custom_params.get("classes")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();

        let result = provider.track_objects(
            &asset_path,
            confidence,
            &classes,
            |p| {
                let _ = self.update_progress(p, "Tracking objects", 0, 1, 0.0);
            },
        ).await;

        if *self.cancelled.lock().await {
            return Ok(AnalysisResult::Error { message: "Cancelled".to_string() });
        }

        match result {
            Ok(tracks) => {
                self.update_progress(1.0, "Complete", 1, 1, 0.0).await;
                let _ = progress_tx.send(self.progress.lock().await.clone()).await;
                
                *self.progress.lock().await = JobProgress {
                    status: AnalysisJobStatus::Completed,
                    ..self.progress.lock().await.clone()
                };

                Ok(AnalysisResult::ObjectTracking(tracks))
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