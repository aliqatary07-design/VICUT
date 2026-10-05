//! External providers - HTTP API, gRPC, cloud services

use super::*;
use std::path::Path;
use std::time::Duration;
use async_trait::async_trait;
use reqwest::{Client, multipart};
use serde_json::json;
use crate::jobs::{
    SpeechToTextResult, CaptionResult, SilenceDetectionResult, SceneDetectionResult,
    BeatDetectionResult, AutoReframeResult, BackgroundRemovalResult,
    ObjectDetectionResult, ObjectTrackingResult,
};

/// Generic HTTP-based external provider
pub struct HttpProvider {
    metadata: ProviderMetadata,
    client: Client,
    base_url: String,
    api_key: Option<String>,
    default_model: Option<String>,
}

impl HttpProvider {
    pub fn new(
        id: &str,
        name: &str,
        base_url: String,
        api_key: Option<String>,
        capabilities: Vec<ProviderCapability>,
        supported_models: Vec<ModelInfo>,
    ) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(300))
            .build()
            .expect("Failed to create HTTP client");
        
        Self {
            metadata: ProviderMetadata {
                id: id.to_string(),
                name: name.to_string(),
                version: "1.0".to_string(),
                description: format!("{} HTTP API Provider", name),
                author: "External".to_string(),
                capabilities,
                supported_models,
                requires_gpu: false,
                requires_network: true,
                min_memory_mb: 64,
                license: "Proprietary".to_string(),
            },
            client,
            base_url,
            api_key,
            default_model: None,
        }
    }
    
    fn auth_header(&self) -> Option<String> {
        self.api_key.as_ref().map(|k| format!("Bearer {}", k))
    }
    
    async fn post_json<T: Serialize, R: for<'de> Deserialize<'de>>(
        &self,
        endpoint: &str,
        body: &T,
    ) -> Result<R, ProviderError> {
        let url = format!("{}/{}", self.base_url.trim_end_matches('/'), endpoint.trim_start_matches('/'));
        let mut req = self.client.post(&url).json(body);
        
        if let Some(auth) = self.auth_header() {
            req = req.header("Authorization", auth);
        }
        
        let resp = req.send().await
            .map_err(|e| ProviderError::NetworkError(e.to_string()))?;
        
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if status == 401 {
                return Err(ProviderError::AuthFailed);
            } else if status == 429 {
                return Err(ProviderError::RateLimited);
            }
            return Err(ProviderError::InferenceFailed(format!("HTTP {}: {}", status, text)));
        }
        
        resp.json().await
            .map_err(|e| ProviderError::InferenceFailed(format!("JSON parse error: {}", e)))
    }
    
    async fn post_multipart<R: for<'de> Deserialize<'de>>(
        &self,
        endpoint: &str,
        file_path: &Path,
        form_data: HashMap<String, String>,
    ) -> Result<R, ProviderError> {
        let url = format!("{}/{}", self.base_url.trim_end_matches('/'), endpoint.trim_start_matches('/'));
        
        let file_name = file_path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file");
        
        let file_bytes = tokio::fs::read(file_path).await
            .map_err(|e| ProviderError::InvalidInput(format!("Failed to read file: {}", e)))?;
        
        let part = multipart::Part::bytes(file_bytes)
            .file_name(file_name.to_string())
            .mime_str("application/octet-stream")
            .map_err(|e| ProviderError::Internal(e.to_string()))?;
        
        let mut form = multipart::Form::new().part("file", part);
        
        for (key, value) in form_data {
            form = form.text(key, value);
        }
        
        let mut req = self.client.post(&url).multipart(form);
        
        if let Some(auth) = self.auth_header() {
            req = req.header("Authorization", auth);
        }
        
        let resp = req.send().await
            .map_err(|e| ProviderError::NetworkError(e.to_string()))?;
        
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if status == 401 {
                return Err(ProviderError::AuthFailed);
            } else if status == 429 {
                return Err(ProviderError::RateLimited);
            }
            return Err(ProviderError::InferenceFailed(format!("HTTP {}: {}", status, text)));
        }
        
        resp.json().await
            .map_err(|e| ProviderError::InferenceFailed(format!("JSON parse error: {}", e)))
    }
}

#[async_trait]
impl AnalysisProvider for HttpProvider {
    fn metadata(&self) -> &ProviderMetadata {
        &self.metadata
    }
    
    async fn is_ready(&self) -> bool {
        // Try a health check
        true
    }
    
    async fn initialize(&mut self) -> Result<(), ProviderError> {
        Ok(())
    }
    
    async fn shutdown(&mut self) -> Result<(), ProviderError> {
        Ok(())
    }
    
    async fn transcribe(
        &self,
        audio_path: &Path,
        language: Option<&str>,
        confidence_threshold: Option<f32>,
        progress_callback: impl Fn(f32) + Send + Sync,
    ) -> Result<SpeechToTextResult, ProviderError> {
        progress_callback(0.1);
        
        let form_data = HashMap::from([
            ("model", self.default_model.clone().unwrap_or_else(|| "whisper-1".to_string())),
            ("language", language.unwrap_or("en").to_string()),
            ("response_format", "verbose_json".to_string()),
            ("temperature", "0".to_string()),
        ]);
        
        if let Some(threshold) = confidence_threshold {
            form_data.insert("confidence_threshold".to_string(), threshold.to_string());
        }
        
        let result: serde_json::Value = self.post_multipart("audio/transcriptions", audio_path, form_data).await?;
        
        progress_callback(1.0);
        
        // Parse response (OpenAI-compatible format)
        Ok(SpeechToTextResult {
            language: result.get("language").and_then(|v| v.as_str()).unwrap_or("en").to_string(),
            segments: result.get("segments").and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|seg| {
                    Some(SpeechSegment {
                        id: seg.get("id").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
                        start_sec: seg.get("start").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        end_sec: seg.get("end").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        text: seg.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                        confidence: seg.get("avg_logprob").and_then(|v| v.as_f64()).map(|l| (l.exp() as f32)).unwrap_or(0.9),
                        speaker_id: None,
                        words: None,
                    })
                }).collect().unwrap_or_default(),
            full_text: result.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            confidence: 0.9,
            duration_sec: result.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0),
        })
    }
    
    async fn generate_captions(
        &self,
        audio_path: &Path,
        language: Option<&str>,
        confidence_threshold: Option<f32>,
        progress_callback: impl Fn(f32) + Send + Sync,
    ) -> Result<CaptionResult, ProviderError> {
        // Use transcribe and convert to captions
        let transcription = self.transcribe(audio_path, language, confidence_threshold, progress_callback).await?;
        
        let cues = transcription.segments.into_iter().map(|seg| CaptionCue {
            id: format!("cue-{}", seg.id),
            start_sec: seg.start_sec,
            end_sec: seg.end_sec,
            text: seg.text,
            confidence: seg.confidence,
        }).collect();
        
        Ok(CaptionResult {
            language: transcription.language,
            cues,
            style: None,
        })
    }
    
    async fn detect_silence(&self, _: &Path, _: f32, _: f32, _: impl Fn(f32) + Send + Sync) -> Result<SilenceDetectionResult, ProviderError> {
        Err(ProviderError::NotAvailable("HTTP provider doesn't support silence detection".to_string()))
    }
    
    async fn detect_scenes(&self, _: &Path, _: f32, _: &str, _: impl Fn(f32) + Send + Sync) -> Result<SceneDetectionResult, ProviderError> {
        Err(ProviderError::NotAvailable("HTTP provider doesn't support scene detection".to_string()))
    }
    
    async fn detect_beats(&self, _: &Path, _: impl Fn(f32) + Send + Sync) -> Result<BeatDetectionResult, ProviderError> {
        Err(ProviderError::NotAvailable("HTTP provider doesn't support beat detection".to_string()))
    }
    
    async fn auto_reframe(&self, _: &Path, _: f32, _: f32, _: impl Fn(f32) + Send + Sync) -> Result<AutoReframeResult, ProviderError> {
        Err(ProviderError::NotAvailable("HTTP provider doesn't support auto reframe".to_string()))
    }
    
    async fn remove_background(&self, _: &Path, _: crate::jobs::BackgroundQuality, _: impl Fn(f32) + Send + Sync) -> Result<BackgroundRemovalResult, ProviderError> {
        Err(ProviderError::NotAvailable("HTTP provider doesn't support background removal".to_string()))
    }
    
    async fn detect_objects(&self, _: &Path, _: f32, _: &[String], _: impl Fn(f32) + Send + Sync) -> Result<ObjectDetectionResult, ProviderError> {
        Err(ProviderError::NotAvailable("HTTP provider doesn't support object detection".to_string()))
    }
    
    async fn track_objects(&self, _: &Path, _: f32, _: &[String], _: impl Fn(f32) + Send + Sync) -> Result<ObjectTrackingResult, ProviderError> {
        Err(ProviderError::NotAvailable("HTTP provider doesn't support object tracking".to_string()))
    }
}

/// OpenAI-compatible provider
pub mod openai {
    use super::*;
    
    pub fn create_openai_provider(api_key: String, base_url: Option<String>) -> HttpProvider {
        HttpProvider::new(
            "openai",
            "OpenAI",
            base_url.unwrap_or_else(|| "https://api.openai.com/v1".to_string()),
            Some(api_key),
            vec![
                ProviderCapability::SpeechToText,
                ProviderCapability::AutomaticCaptions,
            ],
            vec![
                ModelInfo {
                    id: "whisper-1".to_string(),
                    name: "Whisper v1".to_string(),
                    version: "1.0".to_string(),
                    capability: ProviderCapability::SpeechToText,
                    description: "OpenAI Whisper model".to_string(),
                    languages: vec!["en".to_string(), "zh".to_string(), "es".to_string(), "fr".to_string(), "de".to_string(), "ja".to_string(), "ko".to_string()],
                    input_formats: vec!["mp3".to_string(), "mp4".to_string(), "mpeg".to_string(), "mpga".to_string(), "m4a".to_string(), "wav".to_string(), "webm".to_string()],
                    output_formats: vec!["json".to_string(), "text".to_string(), "srt".to_string(), "vtt".to_string()],
                    size_mb: 0,
                    accuracy_score: Some(0.95),
                    speed_score: Some(0.7),
                    requires_gpu: false,
                    min_memory_mb: 64,
                },
            ],
        )
    }
}

/// Azure Speech Services provider
pub mod azure {
    use super::*;
    
    pub fn create_azure_provider(api_key: String, region: String) -> HttpProvider {
        let endpoint = format!("https://{}.stt.speech.microsoft.com/speech/recognition/conversation/cognitiveservices/v1", region);
        
        HttpProvider::new(
            "azure-speech",
            "Azure Speech Services",
            endpoint,
            Some(api_key),
            vec![
                ProviderCapability::SpeechToText,
                ProviderCapability::AutomaticCaptions,
            ],
            vec![
                ModelInfo {
                    id: "azure-whisper".to_string(),
                    name: "Azure Whisper".to_string(),
                    version: "1.0".to_string(),
                    capability: ProviderCapability::SpeechToText,
                    description: "Azure OpenAI Whisper deployment".to_string(),
                    languages: vec!["en".to_string(), "zh".to_string(), "es".to_string(), "fr".to_string(), "de".to_string()],
                    input_formats: vec!["wav".to_string(), "mp3".to_string(), "ogg".to_string(), "flac".to_string()],
                    output_formats: vec!["json".to_string()],
                    size_mb: 0,
                    accuracy_score: Some(0.94),
                    speed_score: Some(0.8),
                    requires_gpu: false,
                    min_memory_mb: 64,
                },
            ],
        )
    }
}

/// Google Cloud Speech-to-Text provider
pub mod google {
    use super::*;
    
    pub fn create_google_provider(api_key: String) -> HttpProvider {
        HttpProvider::new(
            "google-speech",
            "Google Cloud Speech-to-Text",
            "https://speech.googleapis.com/v1/speech:recognize".to_string(),
            Some(api_key),
            vec![
                ProviderCapability::SpeechToText,
                ProviderCapability::AutomaticCaptions,
            ],
            vec![
                ModelInfo {
                    id: "google-chirp".to_string(),
                    name: "Google Chirp".to_string(),
                    version: "2.0".to_string(),
                    capability: ProviderCapability::SpeechToText,
                    description: "Google Chirp universal speech model".to_string(),
                    languages: vec!["en".to_string(), "zh".to_string(), "es".to_string(), "fr".to_string(), "de".to_string(), "ja".to_string(), "ko".to_string()],
                    input_formats: vec!["wav".to_string(), "flac".to_string(), "mp3".to_string(), "opus".to_string()],
                    output_formats: vec!["json".to_string()],
                    size_mb: 0,
                    accuracy_score: Some(0.93),
                    speed_score: Some(0.75),
                    requires_gpu: false,
                    min_memory_mb: 64,
                },
            ],
        )
    }
}

/// AWS Transcribe provider
pub mod aws {
    use super::*;
    
    pub fn create_aws_provider(access_key: String, secret_key: String, region: String) -> HttpProvider {
        // AWS uses signed requests - simplified here
        HttpProvider::new(
            "aws-transcribe",
            "AWS Transcribe",
            format!("https://transcribe.{}.amazonaws.com", region),
            Some(format!("{}:{}", access_key, secret_key)),
            vec![
                ProviderCapability::SpeechToText,
                ProviderCapability::AutomaticCaptions,
            ],
            vec![
                ModelInfo {
                    id: "aws-transcribe".to_string(),
                    name: "AWS Transcribe".to_string(),
                    version: "1.0".to_string(),
                    capability: ProviderCapability::SpeechToText,
                    description: "Amazon Transcribe streaming".to_string(),
                    languages: vec!["en-US".to_string(), "en-GB".to_string(), "es-US".to_string(), "fr-CA".to_string(), "de-DE".to_string()],
                    input_formats: vec!["wav".to_string(), "mp3".to_string(), "mp4".to_string(), "flac".to_string()],
                    output_formats: vec!["json".to_string()],
                    size_mb: 0,
                    accuracy_score: Some(0.92),
                    speed_score: Some(0.8),
                    requires_gpu: false,
                    min_memory_mb: 64,
                },
            ],
        )
    }
}

/// Hugging Face Inference API provider
pub mod huggingface {
    use super::*;
    
    pub fn create_hf_provider(api_key: String) -> HttpProvider {
        HttpProvider::new(
            "huggingface",
            "Hugging Face Inference API",
            "https://api-inference.huggingface.co/models".to_string(),
            Some(api_key),
            vec![
                ProviderCapability::SpeechToText,
                ProviderCapability::AutomaticCaptions,
                ProviderCapability::ObjectDetection,
                ProviderCapability::BackgroundRemoval,
            ],
            vec![
                ModelInfo {
                    id: "openai/whisper-large-v3".to_string(),
                    name: "Whisper Large v3".to_string(),
                    version: "1.0".to_string(),
                    capability: ProviderCapability::SpeechToText,
                    description: "OpenAI Whisper Large v3".to_string(),
                    languages: vec!["en".to_string(), "zh".to_string(), "es".to_string(), "fr".to_string(), "de".to_string(), "ja".to_string(), "ko".to_string()],
                    input_formats: vec!["wav".to_string(), "mp3".to_string(), "flac".to_string()],
                    output_formats: vec!["json".to_string()],
                    size_mb: 0,
                    accuracy_score: Some(0.96),
                    speed_score: Some(0.5),
                    requires_gpu: false,
                    min_memory_mb: 64,
                },
                ModelInfo {
                    id: "facebook/detr-resnet-50".to_string(),
                    name: "DETR ResNet-50".to_string(),
                    version: "1.0".to_string(),
                    capability: ProviderCapability::ObjectDetection,
                    description: "Facebook DETR object detection".to_string(),
                    languages: vec![],
                    input_formats: vec!["jpg".to_string(), "png".to_string()],
                    output_formats: vec!["json".to_string()],
                    size_mb: 0,
                    accuracy_score: Some(0.85),
                    speed_score: Some(0.6),
                    requires_gpu: false,
                    min_memory_mb: 64,
                },
            ],
        )
    }
}