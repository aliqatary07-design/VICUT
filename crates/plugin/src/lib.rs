//! VICUT Plugin System — Sandboxed extensions with capability model

pub mod manifest;
pub mod api;
pub mod sandbox;
pub mod lifecycle;
pub mod mcp;
pub mod render;

// Re-exports
pub use manifest::{
    ManifestError, PluginManifest, InstalledPlugin, PluginDependency,
    Capability, CapabilityGroup, ApiVersion, PluginRuntime,
    PluginEntryPoint, PluginCommand, PluginUiExtension, UiExtensionKind,
    PluginConfigSchema, PluginAuthor, MANIFEST_SCHEMA_VERSION,
};

pub use api::{
    PluginApi, Plugin, PluginResult, PluginApiError,
    ProjectHandle, AssetHandle, RenderJobHandle, TaskHandle, PanelHandle,
    ProjectApi, TimelineApi, MediaApi, RenderApi, UiApi, FsApi, NetApi,
    TaskApi, ClipboardApi, SettingsApi, LogApi, TelemetryApi,
    ProjectSummary, ProjectCreateOptions, ProjectOpenOptions, ProjectView,
    TrackViewList, TrackView, ClipView, ClipCreateOptions, ClipUpdateOptions,
    ValidationReport, ValidationError, ValidationWarning,
    AssetInfo, AssetKind, ImportOptions,
    RenderOptions, VideoCodec, AudioCodec, Resolution, RenderJobStatus, RenderJobState,
    RenderPlanView, RenderTrackView, RenderSegmentView, EffectView, KeyframeView,
    PanelOptions, PanelKind, PanelSize, NotificationLevel,
    FileInfo, FetchOptions, HttpMethod, FetchResponse,
    TaskOptions, TaskStatus, TaskState, LogLevel,
    McpCapabilities, McpTool, McpResource, McpPrompt,
};

pub use sandbox::{
    PluginWorker, PluginHost, CapabilityEnforcer,
    HostToPlugin, PluginToHost,
    DEFAULT_CALL_TIMEOUT, DEFAULT_TASK_TIMEOUT,
};

pub use lifecycle::{
    PluginRegistry, PluginError, PluginResult,
    compute_checksum, copy_dir_all,
};

pub use mcp::{
    McpServer, McpCapabilities, McpTool, McpResource, McpPrompt,
    McpRequest, McpResponse, McpError,
    builtin_tools, builtin_resources,
    InitializeParams, InitializeResult, ToolsCallParams, ToolsCallResult,
    ResourcesReadParams, PromptsGetParams,
    McpContent, McpResourceContent, McpPromptMessage,
    ServerCapabilities, ServerInfo, ClientCapabilities, ClientInfo,
    ToolsCapability, ResourcesCapability, PromptsCapability,
};

pub use render::{
    render_plan_to_edl,
};