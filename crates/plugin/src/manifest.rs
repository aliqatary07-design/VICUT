//! Plugin manifest schema — defines plugin identity, capabilities, and requirements.
//!
//! This is the single source of truth for plugin metadata. The manifest is validated
//! at install time and immutable thereafter. All fields are mandatory unless marked optional.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

/// Current manifest schema version. Increment on breaking changes.
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

/// Supported plugin API versions. Plugins declare the API version they target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApiVersion {
    V1,
}

impl ApiVersion {
    pub fn as_str(&self) -> &'static str {
        match self {
            ApiVersion::V1 => "1.0",
        }
    }

    pub fn all() -> &'static [ApiVersion] {
        &[ApiVersion::V1]
    }
}

impl Default for ApiVersion {
    fn default() -> Self {
        ApiVersion::V1
    }
}

/// Plugin execution environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginRuntime {
    /// WebAssembly (WASM) — sandboxed, portable, deterministic
    Wasm,
    /// JavaScript (QuickJS/V8 isolate) — sandboxed, dynamic
    Js,
    /// Native dynamic library — full trust, not sandboxed (internal only)
    #[serde(skip)]
    Native,
}

/// Plugin capability — a specific permission to access an API surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    // Project document access
    ProjectRead,
    ProjectWrite,
    ProjectValidate,
    ProjectInspect,

    // Timeline operations
    TimelineRead,
    TimelineWrite,
    TimelinePlayback,

    // Media/assets
    MediaRead,
    MediaWrite,
    MediaImport,
    MediaProxy,

    // Render/export
    RenderPlanRead,
    RenderPlanWrite,
    RenderExecute,
    ExportEdl,
    ExportMp4,

    // UI/UX (desktop only)
    UiPanelCreate,
    UiMenuExtend,
    UiShortcutRegister,
    UiNotification,

    // File system (scoped)
    FsReadProject,
    FsWriteProject,
    FsReadTemp,
    FsWriteTemp,

    // Network (scoped)
    NetFetch,
    NetWebSocket,

    // Background tasks
    BackgroundTask,

    // Clipboard
    ClipboardRead,
    ClipboardWrite,

    // Settings/preferences
    SettingsRead,
    SettingsWrite,

    // Logging/telemetry
    LogWrite,
    TelemetryEvent,
}

impl Capability {
    /// Human-readable description
    pub fn description(&self) -> &'static str {
        match self {
            Capability::ProjectRead => "Read project documents",
            Capability::ProjectWrite => "Modify project documents",
            Capability::ProjectValidate => "Validate project documents",
            Capability::ProjectInspect => "Inspect project structure",
            Capability::TimelineRead => "Read timeline state",
            Capability::TimelineWrite => "Modify timeline",
            Capability::TimelinePlayback => "Control playback",
            Capability::MediaRead => "Read media metadata",
            Capability::MediaWrite => "Modify media registry",
            Capability::MediaImport => "Import new media",
            Capability::MediaProxy => "Generate media proxies",
            Capability::RenderPlanRead => "Read render plans",
            Capability::RenderPlanWrite => "Create/modify render plans",
            Capability::RenderExecute => "Execute renders",
            Capability::ExportEdl => "Export EDL files",
            Capability::ExportMp4 => "Export MP4 files",
            Capability::UiPanelCreate => "Create UI panels",
            Capability::UiMenuExtend => "Extend menus",
            Capability::UiShortcutRegister => "Register keyboard shortcuts",
            Capability::UiNotification => "Show notifications",
            Capability::FsReadProject => "Read files in project directory",
            Capability::FsWriteProject => "Write files in project directory",
            Capability::FsReadTemp => "Read temporary files",
            Capability::FsWriteTemp => "Write temporary files",
            Capability::NetFetch => "Make HTTP requests",
            Capability::NetWebSocket => "Open WebSocket connections",
            Capability::BackgroundTask => "Run background tasks",
            Capability::ClipboardRead => "Read clipboard",
            Capability::ClipboardWrite => "Write clipboard",
            Capability::SettingsRead => "Read user settings",
            Capability::SettingsWrite => "Modify user settings",
            Capability::LogWrite => "Write to plugin log",
            Capability::TelemetryEvent => "Emit telemetry events",
        }
    }

    /// Capability group for UI organization
    pub fn group(&self) -> CapabilityGroup {
        match self {
            Capability::ProjectRead
            | Capability::ProjectWrite
            | Capability::ProjectValidate
            | Capability::ProjectInspect => CapabilityGroup::Project,

            Capability::TimelineRead
            | Capability::TimelineWrite
            | Capability::TimelinePlayback => CapabilityGroup::Timeline,

            Capability::MediaRead
            | Capability::MediaWrite
            | Capability::MediaImport
            | Capability::MediaProxy => CapabilityGroup::Media,

            Capability::RenderPlanRead
            | Capability::RenderPlanWrite
            | Capability::RenderExecute
            | Capability::ExportEdl
            | Capability::ExportMp4 => CapabilityGroup::Render,

            Capability::UiPanelCreate
            | Capability::UiMenuExtend
            | Capability::UiShortcutRegister
            | Capability::UiNotification => CapabilityGroup::Ui,

            Capability::FsReadProject
            | Capability::FsWriteProject
            | Capability::FsReadTemp
            | Capability::FsWriteTemp => CapabilityGroup::FileSystem,

            Capability::NetFetch
            | Capability::NetWebSocket => CapabilityGroup::Network,

            Capability::BackgroundTask => CapabilityGroup::Background,

            Capability::ClipboardRead
            | Capability::ClipboardWrite => CapabilityGroup::Clipboard,

            Capability::SettingsRead
            | Capability::SettingsWrite => CapabilityGroup::Settings,

            Capability::LogWrite
            | Capability::TelemetryEvent => CapabilityGroup::Telemetry,
        }
    }
}

/// Capability groups for UI organization
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CapabilityGroup {
    Project,
    Timeline,
    Media,
    Render,
    Ui,
    FileSystem,
    Network,
    Background,
    Clipboard,
    Settings,
    Telemetry,
}

/// Plugin entry point definition
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginEntryPoint {
    /// Module path relative to plugin root
    pub module: String,
    /// Exported function name
    pub export: String,
    /// Optional: initialization function (called once on load)
    pub init: Option<String>,
    /// Optional: cleanup function (called on unload)
    pub cleanup: Option<String>,
}

/// Plugin command definition (for CLI/headless)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginCommand {
    pub name: String,
    pub description: String,
    pub usage: String,
    pub capabilities: Vec<Capability>,
}

/// Plugin UI extension point
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginUiExtension {
    pub id: String,
    pub kind: UiExtensionKind,
    pub label: String,
    pub capabilities: Vec<Capability>,
    pub config: serde_json::Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UiExtensionKind {
    Panel,
    MenuItem,
    ToolbarButton,
    ContextMenu,
    Modal,
    Sidebar,
    StatusBar,
}

/// Plugin configuration schema (JSON Schema)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginConfigSchema {
    pub schema: serde_json::Value,
    pub defaults: serde_json::Value,
}

/// Complete plugin manifest
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    /// Manifest schema version
    pub manifest_version: u32,
    /// Unique plugin identifier (reverse-DNS recommended)
    pub id: String,
    /// Human-readable name
    pub name: String,
    /// Semantic version
    pub version: String,
    /// Description
    pub description: String,
    /// Author info
    pub author: PluginAuthor,
    /// License SPDX identifier
    pub license: String,
    /// Homepage URL
    pub homepage: Option<String>,
    /// Repository URL
    pub repository: Option<String>,
    /// Plugin runtime
    pub runtime: PluginRuntime,
    /// Target API version
    pub api_version: ApiVersion,
    /// Minimum host version required
    pub min_host_version: String,
    /// Maximum host version (exclusive) - optional
    pub max_host_version: Option<String>,
    /// Entry points
    pub entry_points: Vec<PluginEntryPoint>,
    /// Declared capabilities (permissions)
    pub capabilities: Vec<Capability>,
    /// Optional: commands for CLI/headless
    pub commands: Vec<PluginCommand>,
    /// Optional: UI extensions
    pub ui_extensions: Vec<PluginUiExtension>,
    /// Optional: configuration schema
    pub config_schema: Option<PluginConfigSchema>,
    /// Optional: dependencies on other plugins
    pub dependencies: Vec<PluginDependency>,
    /// Optional: keywords for discovery
    pub keywords: Vec<String>,
    /// Optional: icon (data URL or path)
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginAuthor {
    pub name: String,
    pub email: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginDependency {
    pub id: String,
    pub version: String, // semver range
    pub optional: bool,
}

/// Installed plugin metadata (extends manifest with runtime info)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPlugin {
    pub manifest: PluginManifest,
    pub install_id: Uuid,
    pub install_path: String,
    pub installed_at: chrono::DateTime<chrono::Utc>,
    pub enabled: bool,
    pub config: serde_json::Value,
    pub checksum: String, // SHA256 of plugin bundle
}

impl PluginManifest {
    /// Validate manifest structure and constraints
    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.manifest_version != MANIFEST_SCHEMA_VERSION {
            return Err(ManifestError::UnsupportedSchemaVersion {
                expected: MANIFEST_SCHEMA_VERSION,
                got: self.manifest_version,
            });
        }

        // Validate ID format (reverse-DNS)
        if !is_valid_plugin_id(&self.id) {
            return Err(ManifestError::InvalidId(self.id.clone()));
        }

        // Validate semver
        semver::Version::parse(&self.version)
            .map_err(|e| ManifestError::InvalidVersion(e.to_string()))?;

        semver::VersionReq::parse(&self.min_host_version)
            .map_err(|e| ManifestError::InvalidHostVersion(e.to_string()))?;

        if let Some(max) = &self.max_host_version {
            semver::VersionReq::parse(max)
                .map_err(|e| ManifestError::InvalidHostVersion(e.to_string()))?;
        }

        // Validate entry points
        if self.entry_points.is_empty() {
            return Err(ManifestError::NoEntryPoints);
        }
        for ep in &self.entry_points {
            if ep.module.is_empty() || ep.export.is_empty() {
                return Err(ManifestError::InvalidEntryPoint);
            }
        }

        // Validate capabilities are known
        for cap in &self.capabilities {
            // All variants are known at compile time
            let _ = cap.description();
        }

        // Validate commands
        for cmd in &self.commands {
            if cmd.name.is_empty() || cmd.description.is_empty() {
                return Err(ManifestError::InvalidCommand(cmd.name.clone()));
            }
        }

        // Validate UI extensions
        for ext in &self.ui_extensions {
            if ext.id.is_empty() || ext.label.is_empty() {
                return Err(ManifestError::InvalidUiExtension(ext.id.clone()));
            }
        }

        // Validate dependencies
        for dep in &self.dependencies {
            if dep.id.is_empty() {
                return Err(ManifestError::InvalidDependency);
            }
            semver::VersionReq::parse(&dep.version)
                .map_err(|e| ManifestError::InvalidDependencyVersion(e.to_string()))?;
        }

        // Validate config schema if present
        if let Some(cfg) = &self.config_schema {
            jsonschema::Draft::Draft7
                .compile(&cfg.schema)
                .map_err(|e| ManifestError::InvalidConfigSchema(e.to_string()))?;
            // Validate defaults against schema
            jsonschema::Draft::Draft7
                .compile(&cfg.schema)
                .unwrap()
                .validate(&cfg.defaults)
                .map_err(|e| ManifestError::InvalidConfigDefaults(e.to_string()))?;
        }

        Ok(())
    }
}

fn is_valid_plugin_id(id: &str) -> bool {
    // Reverse-DNS format: com.example.plugin-name
    let parts: Vec<&str> = id.split('.').collect();
    if parts.len() < 2 {
        return false;
    }
    for part in parts {
        if part.is_empty() {
            return false;
        }
        // Allow alphanumeric, hyphen, underscore
        if !part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return false;
        }
    }
    true
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum ManifestError {
    #[error("Unsupported manifest schema version: expected {expected}, got {got}")]
    UnsupportedSchemaVersion { expected: u32, got: u32 },
    #[error("Invalid plugin ID: {0} (must be reverse-DNS format)")]
    InvalidId(String),
    #[error("Invalid version: {0}")]
    InvalidVersion(String),
    #[error("Invalid host version requirement: {0}")]
    InvalidHostVersion(String),
    #[error("Plugin must declare at least one entry point")]
    NoEntryPoints,
    #[error("Invalid entry point (module and export required)")]
    InvalidEntryPoint,
    #[error("Invalid command: {0}")]
    InvalidCommand(String),
    #[error("Invalid UI extension: {0}")]
    InvalidUiExtension(String),
    #[error("Invalid dependency (id required)")]
    InvalidDependency,
    #[error("Invalid dependency version: {0}")]
    InvalidDependencyVersion(String),
    #[error("Invalid config schema: {0}")]
    InvalidConfigSchema(String),
    #[error("Invalid config defaults: {0}")]
    InvalidConfigDefaults(String),
}