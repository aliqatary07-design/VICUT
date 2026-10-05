//! Media Intelligence Plugins
//!
//! Each capability is exposed as a VICUT plugin with proper manifest,
//! capability declarations, and lifecycle management.

use super::*;
use vicut_plugin::{
    Plugin, PluginApi, PluginResult, PluginManifest, Capability, InstalledPlugin,
    PluginError, PluginRuntime, ApiVersion, PluginEntryPoint,
};
use std::sync::Arc;
use async_trait::async_trait;

/// Base media intelligence plugin
pub struct MediaIntelligencePlugin {
    manifest: PluginManifest,
    capability: crate::providers::ProviderCapability,
    job_creator: Arc<dyn Fn(crate::jobs::AssetHandle, crate::jobs::JobOptions, Option<crate::providers::ProviderConfig>) -> Box<dyn crate::jobs::AnalysisJob> + Send + Sync>,
}

impl MediaIntelligencePlugin {
    pub fn new(
        capability: crate::providers::ProviderCapability,
        job_creator: Arc<dyn Fn(crate::jobs::AssetHandle, crate::jobs::JobOptions, Option<crate::providers::ProviderConfig>) -> Box<dyn crate::jobs::AnalysisJob> + Send + Sync>,
    ) -> Self {
        let capability_str = format!("{:?}", capability);
        let id = format!("vicut.media-intelligence.{}", capability_str.to_lowercase().replace(" ", "-"));
        
        let manifest = PluginManifest {
            manifest_version: 1,
            id: id.clone(),
            name: format!("Media Intelligence: {}", capability.display_name()),
            version: env!("CARGO_PKG_VERSION").to_string(),
            description: format!("{} analysis capability", capability.display_name()).to_string(),
            author: vicut_plugin::PluginAuthor {
                name: "VICUT".to_string(),
                email: None,
                url: Some("https://vicut.example.com".to_string()),
            },
            license: "MIT".to_string(),
            homepage: None,
            repository: None,
            runtime: PluginRuntime::Native,
            api_version: ApiVersion::V1,
            min_host_version: "0.1.0".to_string(),
            max_host_version: None,
            entry_points: vec![PluginEntryPoint {
                module: "media_intelligence".to_string(),
                export: "create_plugin".to_string(),
                init: Some("init".to_string()),
                cleanup: Some("shutdown".to_string()),
            }],
            capabilities: vec![
                capability.required_capability(),
                Capability::MediaRead,
                Capability::BackgroundTask,
                Capability::LogWrite,
                Capability::TelemetryEvent,
            ],
            commands: vec![],
            ui_extensions: vec![],
            config_schema: None,
            dependencies: vec![],
            keywords: vec![
                "media-intelligence".to_string(),
                "ai".to_string(),
                "ml".to_string(),
                capability_str.to_lowercase(),
            ],
            icon: None,
        };
        
        Self {
            manifest,
            capability,
            job_creator,
        }
    }
    
    pub fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }
}

#[async_trait]
impl Plugin for MediaIntelligencePlugin {
    async fn init(&mut self, _api: &mut dyn PluginApi) -> PluginResult<()> {
        // Register with provider registry
        Ok(())
    }
    
    async fn shutdown(&mut self) -> PluginResult<()> {
        Ok(())
    }
    
    async fn on_project_open(&mut self, _project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        Ok(())
    }
    
    async fn on_project_close(&mut self, _project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        Ok(())
    }
    
    async fn tick(&mut self, _delta_ms: f64) -> PluginResult<()> {
        Ok(())
    }
    
    async fn handle_command(&mut self, command: &str, args: &[String]) -> PluginResult<serde_json::Value> {
        match command {
            "analyze" => {
                // Parse args and create job
                Ok(serde_json::json!({ "status": "started" }))
            }
            "cancel" => {
                Ok(serde_json::json!({ "status": "cancelled" }))
            }
            _ => Err(vicut_plugin::PluginApiError::InvalidArgument { 
                message: format!("Unknown command: {}", command) 
            }),
        }
    }
}

/// Speech-to-text plugin
pub struct SpeechToTextPlugin {
    base: MediaIntelligencePlugin,
}

impl SpeechToTextPlugin {
    pub fn new() -> Self {
        let job_creator = Arc::new(|asset, options, provider_config| {
            Box::new(crate::jobs::SpeechToTextJob::new(asset, options, provider_config))
        });
        
        Self {
            base: MediaIntelligencePlugin::new(
                crate::providers::ProviderCapability::SpeechToText,
                job_creator,
            ),
        }
    }
}

#[async_trait]
impl Plugin for SpeechToTextPlugin {
    async fn init(&mut self, api: &mut dyn PluginApi) -> PluginResult<()> {
        self.base.init(api).await
    }
    
    async fn shutdown(&mut self) -> PluginResult<()> {
        self.base.shutdown().await
    }
    
    async fn on_project_open(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_open(project).await
    }
    
    async fn on_project_close(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_close(project).await
    }
    
    async fn tick(&mut self, delta_ms: f64) -> PluginResult<()> {
        self.base.tick(delta_ms).await
    }
    
    async fn handle_command(&mut self, command: &str, args: &[String]) -> PluginResult<serde_json::Value> {
        self.base.handle_command(command, args).await
    }
}

/// Automatic captions plugin
pub struct CaptionPlugin {
    base: MediaIntelligencePlugin,
}

impl CaptionPlugin {
    pub fn new() -> Self {
        let job_creator = Arc::new(|asset, options, provider_config| {
            Box::new(crate::jobs::CaptionJob::new(asset, options, provider_config))
        });
        
        Self {
            base: MediaIntelligencePlugin::new(
                crate::providers::ProviderCapability::AutomaticCaptions,
                job_creator,
            ),
        }
    }
}

#[async_trait]
impl Plugin for CaptionPlugin {
    async fn init(&mut self, api: &mut dyn PluginApi) -> PluginResult<()> {
        self.base.init(api).await
    }
    
    async fn shutdown(&mut self) -> PluginResult<()> {
        self.base.shutdown().await
    }
    
    async fn on_project_open(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_open(project).await
    }
    
    async fn on_project_close(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_close(project).await
    }
    
    async fn tick(&mut self, delta_ms: f64) -> PluginResult<()> {
        self.base.tick(delta_ms).await
    }
    
    async fn handle_command(&mut self, command: &str, args: &[String]) -> PluginResult<serde_json::Value> {
        self.base.handle_command(command, args).await
    }
}

/// Silence detection plugin
pub struct SilenceDetectionPlugin {
    base: MediaIntelligencePlugin,
}

impl SilenceDetectionPlugin {
    pub fn new() -> Self {
        let job_creator = Arc::new(|asset, options, provider_config| {
            Box::new(crate::jobs::SilenceDetectionJob::new(asset, options, provider_config))
        });
        
        Self {
            base: MediaIntelligencePlugin::new(
                crate::providers::ProviderCapability::SilenceDetection,
                job_creator,
            ),
        }
    }
}

#[async_trait]
impl Plugin for SilenceDetectionPlugin {
    async fn init(&mut self, api: &mut dyn PluginApi) -> PluginResult<()> {
        self.base.init(api).await
    }
    
    async fn shutdown(&mut self) -> PluginResult<()> {
        self.base.shutdown().await
    }
    
    async fn on_project_open(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_open(project).await
    }
    
    async fn on_project_close(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_close(project).await
    }
    
    async fn tick(&mut self, delta_ms: f64) -> PluginResult<()> {
        self.base.tick(delta_ms).await
    }
    
    async fn handle_command(&mut self, command: &str, args: &[String]) -> PluginResult<serde_json::Value> {
        self.base.handle_command(command, args).await
    }
}

/// Scene detection plugin
pub struct SceneDetectionPlugin {
    base: MediaIntelligencePlugin,
}

impl SceneDetectionPlugin {
    pub fn new() -> Self {
        let job_creator = Arc::new(|asset, options, provider_config| {
            Box::new(crate::jobs::SceneDetectionJob::new(asset, options, provider_config))
        });
        
        Self {
            base: MediaIntelligencePlugin::new(
                crate::providers::ProviderCapability::SceneDetection,
                job_creator,
            ),
        }
    }
}

#[async_trait]
impl Plugin for SceneDetectionPlugin {
    async fn init(&mut self, api: &mut dyn PluginApi) -> PluginResult<()> {
        self.base.init(api).await
    }
    
    async fn shutdown(&mut self) -> PluginResult<()> {
        self.base.shutdown().await
    }
    
    async fn on_project_open(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_open(project).await
    }
    
    async fn on_project_close(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_close(project).await
    }
    
    async fn tick(&mut self, delta_ms: f64) -> PluginResult<()> {
        self.base.tick(delta_ms).await
    }
    
    async fn handle_command(&mut self, command: &str, args: &[String]) -> PluginResult<serde_json::Value> {
        self.base.handle_command(command, args).await
    }
}

/// Beat detection plugin
pub struct BeatDetectionPlugin {
    base: MediaIntelligencePlugin,
}

impl BeatDetectionPlugin {
    pub fn new() -> Self {
        let job_creator = Arc::new(|asset, options, provider_config| {
            Box::new(crate::jobs::BeatDetectionJob::new(asset, options, provider_config))
        });
        
        Self {
            base: MediaIntelligencePlugin::new(
                crate::providers::ProviderCapability::BeatDetection,
                job_creator,
            ),
        }
    }
}

#[async_trait]
impl Plugin for BeatDetectionPlugin {
    async fn init(&mut self, api: &mut dyn PluginApi) -> PluginResult<()> {
        self.base.init(api).await
    }
    
    async fn shutdown(&mut self) -> PluginResult<()> {
        self.base.shutdown().await
    }
    
    async fn on_project_open(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_open(project).await
    }
    
    async fn on_project_close(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_close(project).await
    }
    
    async fn tick(&mut self, delta_ms: f64) -> PluginResult<()> {
        self.base.tick(delta_ms).await
    }
    
    async fn handle_command(&mut self, command: &str, args: &[String]) -> PluginResult<serde_json::Value> {
        self.base.handle_command(command, args).await
    }
}

/// Auto reframe plugin
pub struct AutoReframePlugin {
    base: MediaIntelligencePlugin,
}

impl AutoReframePlugin {
    pub fn new() -> Self {
        let job_creator = Arc::new(|asset, options, provider_config| {
            Box::new(crate::jobs::AutoReframeJob::new(asset, options, provider_config))
        });
        
        Self {
            base: MediaIntelligencePlugin::new(
                crate::providers::ProviderCapability::AutoReframe,
                job_creator,
            ),
        }
    }
}

#[async_trait]
impl Plugin for AutoReframePlugin {
    async fn init(&mut self, api: &mut dyn PluginApi) -> PluginResult<()> {
        self.base.init(api).await
    }
    
    async fn shutdown(&mut self) -> PluginResult<()> {
        self.base.shutdown().await
    }
    
    async fn on_project_open(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_open(project).await
    }
    
    async fn on_project_close(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_close(project).await
    }
    
    async fn tick(&mut self, delta_ms: f64) -> PluginResult<()> {
        self.base.tick(delta_ms).await
    }
    
    async fn handle_command(&mut self, command: &str, args: &[String]) -> PluginResult<serde_json::Value> {
        self.base.handle_command(command, args).await
    }
}

/// Background removal plugin
pub struct BackgroundRemovalPlugin {
    base: MediaIntelligencePlugin,
}

impl BackgroundRemovalPlugin {
    pub fn new() -> Self {
        let job_creator = Arc::new(|asset, options, provider_config| {
            Box::new(crate::jobs::BackgroundRemovalJob::new(asset, options, provider_config))
        });
        
        Self {
            base: MediaIntelligencePlugin::new(
                crate::providers::ProviderCapability::BackgroundRemoval,
                job_creator,
            ),
        }
    }
}

#[async_trait]
impl Plugin for BackgroundRemovalPlugin {
    async fn init(&mut self, api: &mut dyn PluginApi) -> PluginResult<()> {
        self.base.init(api).await
    }
    
    async fn shutdown(&mut self) -> PluginResult<()> {
        self.base.shutdown().await
    }
    
    async fn on_project_open(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_open(project).await
    }
    
    async fn on_project_close(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_close(project).await
    }
    
    async fn tick(&mut self, delta_ms: f64) -> PluginResult<()> {
        self.base.tick(delta_ms).await
    }
    
    async fn handle_command(&mut self, command: &str, args: &[String]) -> PluginResult<serde_json::Value> {
        self.base.handle_command(command, args).await
    }
}

/// Object detection plugin
pub struct ObjectDetectionPlugin {
    base: MediaIntelligencePlugin,
}

impl ObjectDetectionPlugin {
    pub fn new() -> Self {
        let job_creator = Arc::new(|asset, options, provider_config| {
            Box::new(crate::jobs::ObjectDetectionJob::new(asset, options, provider_config))
        });
        
        Self {
            base: MediaIntelligencePlugin::new(
                crate::providers::ProviderCapability::ObjectDetection,
                job_creator,
            ),
        }
    }
}

#[async_trait]
impl Plugin for ObjectDetectionPlugin {
    async fn init(&mut self, api: &mut dyn PluginApi) -> PluginResult<()> {
        self.base.init(api).await
    }
    
    async fn shutdown(&mut self) -> PluginResult<()> {
        self.base.shutdown().await
    }
    
    async fn on_project_open(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_open(project).await
    }
    
    async fn on_project_close(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_close(project).await
    }
    
    async fn tick(&mut self, delta_ms: f64) -> PluginResult<()> {
        self.base.tick(delta_ms).await
    }
    
    async fn handle_command(&mut self, command: &str, args: &[String]) -> PluginResult<serde_json::Value> {
        self.base.handle_command(command, args).await
    }
}

/// Object tracking plugin
pub struct ObjectTrackingPlugin {
    base: MediaIntelligencePlugin,
}

impl ObjectTrackingPlugin {
    pub fn new() -> Self {
        let job_creator = Arc::new(|asset, options, provider_config| {
            Box::new(crate::jobs::ObjectTrackingJob::new(asset, options, provider_config))
        });
        
        Self {
            base: MediaIntelligencePlugin::new(
                crate::providers::ProviderCapability::ObjectTracking,
                job_creator,
            ),
        }
    }
}

#[async_trait]
impl Plugin for ObjectTrackingPlugin {
    async fn init(&mut self, api: &mut dyn PluginApi) -> PluginResult<()> {
        self.base.init(api).await
    }
    
    async fn shutdown(&mut self) -> PluginResult<()> {
        self.base.shutdown().await
    }
    
    async fn on_project_open(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_open(project).await
    }
    
    async fn on_project_close(&mut self, project: vicut_plugin::ProjectHandle) -> PluginResult<()> {
        self.base.on_project_close(project).await
    }
    
    async fn tick(&mut self, delta_ms: f64) -> PluginResult<()> {
        self.base.tick(delta_ms).await
    }
    
    async fn handle_command(&mut self, command: &str, args: &[String]) -> PluginResult<serde_json::Value> {
        self.base.handle_command(command, args).await
    }
}

/// Create all media intelligence plugins
pub fn create_all_plugins() -> Vec<Box<dyn Plugin + Send>> {
    vec![
        Box::new(SpeechToTextPlugin::new()),
        Box::new(CaptionPlugin::new()),
        Box::new(SilenceDetectionPlugin::new()),
        Box::new(SceneDetectionPlugin::new()),
        Box::new(BeatDetectionPlugin::new()),
        Box::new(AutoReframePlugin::new()),
        Box::new(BackgroundRemovalPlugin::new()),
        Box::new(ObjectDetectionPlugin::new()),
        Box::new(ObjectTrackingPlugin::new()),
    ]
}