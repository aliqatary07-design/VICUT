//! VICUT Plugin System — Sandboxed extensions with capability model

pub mod api;
pub mod lifecycle;
pub mod manifest;
pub mod mcp;
pub mod render;
pub mod sandbox;

// Re-exports
pub use manifest::{
    ApiVersion, Capability, CapabilityGroup, InstalledPlugin, MANIFEST_SCHEMA_VERSION,
    ManifestError, PluginAuthor, PluginCommand, PluginConfigSchema, PluginDependency,
    PluginEntryPoint, PluginManifest, PluginRuntime, PluginUiExtension, UiExtensionKind,
};

pub use api::{
    AssetHandle, AssetInfo, AssetKind, AudioCodec, ClipCreateOptions, ClipUpdateOptions, ClipView,
    ClipboardApi, EffectView, FetchOptions, FetchResponse, FileInfo, FsApi, HttpMethod,
    ImportOptions, KeyframeView, LogApi, LogLevel, McpCapabilities, McpPrompt, McpResource,
    McpTool, MediaApi, NetApi, NotificationLevel, PanelHandle, PanelKind, PanelOptions, PanelSize,
    Plugin, PluginApi, PluginApiError, PluginResult, ProjectApi, ProjectCreateOptions,
    ProjectHandle, ProjectOpenOptions, ProjectSummary, ProjectView, RenderApi, RenderJobHandle,
    RenderJobState, RenderJobStatus, RenderOptions, RenderPlanView, RenderSegmentView,
    RenderTrackView, Resolution, SettingsApi, TaskApi, TaskHandle, TaskOptions, TaskState,
    TaskStatus, TelemetryApi, TimelineApi, TrackView, TrackViewList, UiApi, ValidationError,
    ValidationReport, ValidationWarning, VideoCodec,
};

pub use sandbox::{
    CapabilityEnforcer, DEFAULT_CALL_TIMEOUT, DEFAULT_TASK_TIMEOUT, HostToPlugin, PluginHost,
    PluginToHost, PluginWorker,
};

pub use lifecycle::{PluginError, PluginRegistry, PluginResult, compute_checksum, copy_dir_all};

pub use mcp::{
    ClientCapabilities, ClientInfo, InitializeParams, InitializeResult, McpCapabilities,
    McpContent, McpError, McpPrompt, McpPromptMessage, McpRequest, McpResource, McpResourceContent,
    McpResponse, McpServer, McpTool, PromptsCapability, PromptsGetParams, ResourcesCapability,
    ResourcesReadParams, ServerCapabilities, ServerInfo, ToolsCallParams, ToolsCallResult,
    ToolsCapability, builtin_resources, builtin_tools,
};

pub use render::render_plan_to_edl;
