//! Capability detection and graceful fallbacks

use std::collections::HashMap;
use std::sync::OnceLock;
use serde::{Deserialize, Serialize};
use crate::providers::ProviderCapability;

/// Hardware capabilities detection
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareCapabilities {
    pub cpu_cores: u32,
    pub cpu_arch: String,
    pub total_memory_mb: u64,
    pub available_memory_mb: u64,
    pub gpu_available: bool,
    pub gpu_name: Option<String>,
    pub gpu_memory_mb: Option<u64>,
    pub gpu_compute_capability: Option<String>,
    pub cuda_available: bool,
    pub cuda_version: Option<String>,
    pub rocm_available: bool,
    pub metal_available: bool,
    pub vulkan_available: bool,
    pub opencl_available: bool,
    pub onnx_runtime_available: bool,
    pub onnx_runtime_version: Option<String>,
    pub candle_available: bool,
    pub ffmpeg_available: bool,
    pub ffmpeg_version: Option<String>,
    pub simd_support: SimdSupport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SimdSupport {
    None,
    Sse,
    Avx,
    Avx2,
    Avx512,
    Neon,
}

impl HardwareCapabilities {
    pub fn detect() -> Self {
        static INSTANCE: OnceLock<HardwareCapabilities> = OnceLock::new();
        INSTANCE.get_or_init(|| Self::detect_impl()).clone()
    }
    
    fn detect_impl() -> Self {
        let cpu_cores = num_cpus::get() as u32;
        let cpu_arch = std::env::consts::ARCH.to_string();
        
        // Memory detection
        let (total_memory_mb, available_memory_mb) = Self::detect_memory();
        
        // GPU detection
        let (gpu_available, gpu_name, gpu_memory_mb, gpu_compute_capability, cuda_available, cuda_version, rocm_available, metal_available, vulkan_available, opencl_available) = Self::detect_gpu();
        
        // ONNX Runtime detection
        let (onnx_runtime_available, onnx_runtime_version) = Self::detect_onnx_runtime();
        
        // Candle detection
        let candle_available = cfg!(feature = "candle");
        
        // FFmpeg detection
        let (ffmpeg_available, ffmpeg_version) = Self::detect_ffmpeg();
        
        // SIMD support
        let simd_support = Self::detect_simd();
        
        Self {
            cpu_cores,
            cpu_arch,
            total_memory_mb,
            available_memory_mb,
            gpu_available,
            gpu_name,
            gpu_memory_mb,
            gpu_compute_capability,
            cuda_available,
            cuda_version,
            rocm_available,
            metal_available,
            vulkan_available,
            opencl_available,
            onnx_runtime_available,
            onnx_runtime_version,
            candle_available,
            ffmpeg_available,
            ffmpeg_version,
            simd_support,
        }
    }
    
    fn detect_memory() -> (u64, u64) {
        #[cfg(target_os = "linux")]
        {
            use std::fs;
            let meminfo = fs::read_to_string("/proc/meminfo").unwrap_or_default();
            let mut total = 0u64;
            let mut available = 0u64;
            for line in meminfo.lines() {
                if line.starts_with("MemTotal:") {
                    total = line.split_whitespace().nth(1).unwrap_or("0").parse().unwrap_or(0) / 1024;
                } else if line.starts_with("MemAvailable:") {
                    available = line.split_whitespace().nth(1).unwrap_or("0").parse().unwrap_or(0) / 1024;
                }
            }
            (total, available)
        }
        #[cfg(target_os = "macos")]
        {
            use std::process::Command;
            let output = Command::new("sysctl")
                .args(["-n", "hw.memsize"])
                .output()
                .ok();
            let total = output.and_then(|o| String::from_utf8(o.stdout).ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
                .map(|b| b / 1024 / 1024)
                .unwrap_or(8192);
            (total, total / 2) // Approximate
        }
        #[cfg(target_os = "windows")]
        {
            use std::process::Command;
            let output = Command::new("wmic")
                .args(["OS", "get", "TotalVisibleMemorySize", "/Value"])
                .output()
                .ok();
            let total = output.and_then(|o| String::from_utf8(o.stdout).ok())
                .and_then(|s| s.lines().find(|l| l.starts_with("TotalVisibleMemorySize=")))
                .and_then(|l| l.split('=').nth(1))
                .and_then(|v| v.trim().parse::<u64>().ok())
                .map(|kb| kb / 1024)
                .unwrap_or(8192);
            (total, total / 2)
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            (8192, 4096)
        }
    }
    
    fn detect_gpu() -> (bool, Option<String>, Option<u64>, Option<String>, bool, Option<String>, bool, bool, bool, bool) {
        // Try to detect NVIDIA GPU
        #[cfg(target_os = "linux")]
        {
            use std::process::Command;
            if let Ok(output) = Command::new("nvidia-smi")
                .args(["--query-gpu=name,memory.total,driver_version", "--format=csv,noheader"])
                .output() 
            {
                if output.status.success() {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    let parts: Vec<&str> = stdout.trim().split(',').collect();
                    if parts.len() >= 3 {
                        let name = parts[0].trim().to_string();
                        let memory_str = parts[1].trim().replace(" MiB", "");
                        let memory = memory_str.parse::<u64>().ok();
                        let cuda_version = parts[2].trim().to_string();
                        return (true, Some(name), memory, None, true, Some(cuda_version), false, false, false, false);
                    }
                }
            }
        }
        
        // Try to detect AMD GPU
        #[cfg(target_os = "linux")]
        {
            use std::process::Command;
            if let Ok(output) = Command::new("rocm-smi")
                .args(["--showproductname", "--showmeminfo", "vram"])
                .output()
            {
                if output.status.success() {
                    return (true, Some("AMD GPU".to_string()), None, None, false, None, true, false, false, false);
                }
            }
        }
        
        // Metal on macOS
        #[cfg(target_os = "macos")]
        {
            return (true, Some("Apple GPU".to_string()), None, None, false, None, false, true, false, false);
        }
        
        (false, None, None, None, false, None, false, false, false, false)
    }
    
    fn detect_onnx_runtime() -> (bool, Option<String>) {
        // Try to load ONNX Runtime
        #[cfg(feature = "onnx")]
        {
            match ort::Environment::builder().with_name("detect").build() {
                Ok(env) => (true, Some(format!("{:?}", ort::version()))),
                Err(_) => (false, None),
            }
        }
        #[cfg(not(feature = "onnx"))]
        {
            (false, None)
        }
    }
    
    fn detect_ffmpeg() -> (bool, Option<String>) {
        use std::process::Command;
        if let Ok(output) = Command::new("ffmpeg")
            .arg("-version")
            .output()
        {
            if output.status.success() {
                let stdout = String::from_utf8_lossy(&output.stdout);
                let version_line = stdout.lines().next().unwrap_or("");
                return (true, Some(version_line.to_string()));
            }
        }
        (false, None)
    }
    
    fn detect_simd() -> SimdSupport {
        #[cfg(target_arch = "x86_64")]
        {
            if is_x86_feature_detected!("avx512f") {
                return SimdSupport::Avx512;
            }
            if is_x86_feature_detected!("avx2") {
                return SimdSupport::Avx2;
            }
            if is_x86_feature_detected!("avx") {
                return SimdSupport::Avx;
            }
            if is_x86_feature_detected!("sse4.2") {
                return SimdSupport::Sse;
            }
        }
        #[cfg(target_arch = "aarch64")]
        {
            // NEON is always available on aarch64
            return SimdSupport::Neon;
        }
        SimdSupport::None
    }
    
    /// Check if hardware meets minimum requirements for a model
    pub fn meets_requirements(&self, requirements: &ModelRequirements) -> bool {
        if self.total_memory_mb < requirements.min_memory_mb as u64 {
            return false;
        }
        
        if requirements.requires_gpu && !self.gpu_available {
            return false;
        }
        
        if requirements.requires_cuda && !self.cuda_available {
            return false;
        }
        
        if requirements.requires_metal && !self.metal_available {
            return false;
        }
        
        if requirements.min_compute_capability.is_some() {
            if let Some(ref gpu_cc) = self.gpu_compute_capability {
                if gpu_cc < requirements.min_compute_capability.as_ref().unwrap() {
                    return false;
                }
            } else {
                return false;
            }
        }
        
        true
    }
    
    /// Get recommended providers based on hardware
    pub fn recommended_providers(&self) -> Vec<ProviderRecommendation> {
        let mut recommendations = Vec::new();
        
        // Native FFmpeg - always available if FFmpeg is present
        if self.ffmpeg_available {
            recommendations.push(ProviderRecommendation {
                provider_id: "native-ffmpeg".to_string(),
                reason: "FFmpeg-based analysis (silence, scene, beat detection)".to_string(),
                priority: 100,
                capabilities: vec![
                    ProviderCapability::SilenceDetection,
                    ProviderCapability::SceneDetection,
                    ProviderCapability::BeatDetection,
                ],
            });
        }
        
        // ONNX Runtime
        if self.onnx_runtime_available {
            let mut caps = vec![
                ProviderCapability::ObjectDetection,
                ProviderCapability::BackgroundRemoval,
            ];
            if self.gpu_available {
                caps.push(ProviderCapability::SpeechToText);
            }
            recommendations.push(ProviderRecommendation {
                provider_id: "onnx-local".to_string(),
                reason: "ONNX Runtime local inference".to_string(),
                priority: if self.gpu_available { 90 } else { 80 },
                capabilities: caps,
            });
        }
        
        // Candle
        if self.candle_available {
            recommendations.push(ProviderRecommendation {
                provider_id: "candle-local".to_string(),
                reason: "Pure Rust Candle inference".to_string(),
                priority: 70,
                capabilities: vec![
                    ProviderCapability::SpeechToText,
                    ProviderCapability::ObjectDetection,
                    ProviderCapability::BackgroundRemoval,
                ],
            });
        }
        
        // External providers (always available if network)
        recommendations.push(ProviderRecommendation {
            provider_id: "external".to_string(),
            reason: "Cloud-based providers (OpenAI, Azure, Google, AWS, HF)".to_string(),
            priority: 50,
            capabilities: vec![
                ProviderCapability::SpeechToText,
                ProviderCapability::AutomaticCaptions,
                ProviderCapability::ObjectDetection,
                ProviderCapability::BackgroundRemoval,
            ],
        });
        
        recommendations.sort_by_key(|r| std::cmp::Reverse(r.priority));
        recommendations
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRequirements {
    pub min_memory_mb: u32,
    pub requires_gpu: bool,
    pub requires_cuda: bool,
    pub requires_metal: bool,
    pub min_compute_capability: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRecommendation {
    pub provider_id: String,
    pub reason: String,
    pub priority: u32,
    pub capabilities: Vec<ProviderCapability>,
}

/// Fallback strategy for when preferred provider fails
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FallbackStrategy {
    /// Try next best local provider
    LocalFirst,
    /// Try external provider if local fails
    ExternalFallback,
    /// Try all providers in priority order
    AllProviders,
    /// No fallback - fail fast
    None,
}

/// Capability detector for runtime provider selection
pub struct CapabilityDetector {
    hw_caps: HardwareCapabilities,
    provider_configs: HashMap<String, crate::providers::ProviderConfig>,
    fallback_strategy: FallbackStrategy,
}

impl CapabilityDetector {
    pub fn new(fallback_strategy: FallbackStrategy) -> Self {
        Self {
            hw_caps: HardwareCapabilities::detect(),
            provider_configs: HashMap::new(),
            fallback_strategy,
        }
    }
    
    pub fn with_configs(mut self, configs: HashMap<String, crate::providers::ProviderConfig>) -> Self {
        self.provider_configs = configs;
        self
    }
    
    /// Select best provider for a capability
    pub fn select_provider(&self, capability: ProviderCapability) -> Option<String> {
        let registry = crate::providers::ProviderRegistry::global();
        let providers = registry.list_by_capability(capability);
        
        // Filter by enabled config
        let enabled: Vec<_> = providers.into_iter()
            .filter(|p| {
                self.provider_configs.get(&p.metadata().id)
                    .map(|c| c.enabled)
                    .unwrap_or(true)
            })
            .collect();
        
        // Sort by hardware compatibility
        let mut scored: Vec<_> = enabled.into_iter()
            .map(|p| {
                let score = self.score_provider(&p);
                (p.metadata().id.clone(), score)
            })
            .collect();
        
        scored.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
        
        scored.first().map(|(id, _)| id.clone())
    }
    
    fn score_provider(&self, provider: &Arc<dyn crate::providers::AnalysisProvider>) -> i32 {
        let metadata = provider.metadata();
        let mut score = 0;
        
        // Prefer local providers
        if !metadata.requires_network {
            score += 100;
        }
        
        // GPU bonus
        if metadata.requires_gpu && self.hw_caps.gpu_available {
            score += 50;
        }
        
        // Memory check
        if self.hw_caps.total_memory_mb >= metadata.min_memory_mb as u64 {
            score += 20;
        }
        
        // Model availability
        score += metadata.supported_models.len() as i32 * 5;
        
        score
    }
    
    /// Get fallback chain for a capability
    pub fn get_fallback_chain(&self, capability: ProviderCapability) -> Vec<String> {
        let registry = crate::providers::ProviderRegistry::global();
        let mut providers = registry.list_by_capability(capability);
        
        // Filter enabled
        providers.retain(|p| {
            self.provider_configs.get(&p.metadata().id)
                .map(|c| c.enabled)
                .unwrap_or(true)
        });
        
        // Sort by priority
        providers.sort_by_key(|p| {
            let mut score = 0;
            if !p.metadata().requires_network { score += 100; }
            if p.metadata().requires_gpu && self.hw_caps.gpu_available { score += 50; }
            std::cmp::Reverse(score)
        });
        
        providers.into_iter().map(|p| p.metadata().id.clone()).collect()
    }
    
    /// Check if external provider is configured
    pub fn has_external_provider(&self, capability: ProviderCapability) -> bool {
        let registry = crate::providers::ProviderRegistry::global();
        registry.list_by_capability(capability).iter().any(|p| {
            p.metadata().requires_network && 
            self.provider_configs.get(&p.metadata().id)
                .map(|c| c.enabled && c.api_key.is_some())
                .unwrap_or(false)
        })
    }
}

/// Graceful degradation helper
pub struct GracefulDegradation;

impl GracefulDegradation {
    /// Execute with fallback chain
    pub async fn execute_with_fallback<T, F, Fut>(
        detector: &CapabilityDetector,
        capability: ProviderCapability,
        mut operation: F,
    ) -> Result<T, ProviderError>
    where
        F: FnMut(String) -> Fut,
        Fut: std::future::Future<Output = Result<T, ProviderError>>,
    {
        let chain = detector.get_fallback_chain(capability);
        
        let mut last_error = None;
        for provider_id in chain {
            match operation(provider_id).await {
                Ok(result) => return Ok(result),
                Err(e) => {
                    last_error = Some(e);
                    // Continue to next provider
                }
            }
        }
        
        Err(last_error.unwrap_or(ProviderError::NotAvailable(
            format!("No provider available for {:?}", capability)
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    
    #[test]
    fn test_hardware_detection() {
        let caps = HardwareCapabilities::detect();
        assert!(caps.cpu_cores > 0);
        assert!(caps.total_memory_mb > 0);
    }
    
    #[test]
    fn test_capability_detector() {
        let detector = CapabilityDetector::new(FallbackStrategy::LocalFirst);
        // Should at least have native provider
        let provider = detector.select_provider(ProviderCapability::SilenceDetection);
        assert!(provider.is_some());
    }
}