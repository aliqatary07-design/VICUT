//! MCP (Model Context Protocol) integration for plugins.
//!
//! This module provides MCP server capabilities on top of the validated
//! project/document APIs. Plugins can expose MCP tools/resources through
//! the capability model.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use thiserror::Error;
use uuid::Uuid;

use crate::{api::*, manifest::*, render::*};

/// MCP tool definition
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value, // JSON Schema
    pub required_capabilities: Vec<Capability>,
}

/// MCP resource definition
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpResource {
    pub uri: String,
    pub name: String,
    pub description: String,
    pub mime_type: Option<String>,
    pub required_capabilities: Vec<Capability>,
}

/// MCP prompt definition
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpPrompt {
    pub name: String,
    pub description: String,
    pub arguments: Vec<McpPromptArgument>,
    pub required_capabilities: Vec<Capability>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpPromptArgument {
    pub name: String,
    pub description: String,
    pub required: bool,
}

/// MCP server capabilities exposed by a plugin
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCapabilities {
    pub tools: Vec<McpTool>,
    pub resources: Vec<McpResource>,
    pub prompts: Vec<McpPrompt>,
}

/// MCP request from client
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "method")]
pub enum McpRequest {
    #[serde(rename = "initialize")]
    Initialize { params: InitializeParams },
    #[serde(rename = "tools/list")]
    ToolsList,
    #[serde(rename = "tools/call")]
    ToolsCall { params: ToolsCallParams },
    #[serde(rename = "resources/list")]
    ResourcesList,
    #[serde(rename = "resources/read")]
    ResourcesRead { params: ResourcesReadParams },
    #[serde(rename = "prompts/list")]
    PromptsList,
    #[serde(rename = "prompts/get")]
    PromptsGet { params: PromptsGetParams },
    #[serde(rename = "ping")]
    Ping,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    pub protocol_version: String,
    pub capabilities: ClientCapabilities,
    pub client_info: ClientInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientCapabilities {
    pub tools: Option<bool>,
    pub resources: Option<bool>,
    pub prompts: Option<bool>,
    pub experimental: Option<HashMap<String, Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientInfo {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsCallParams {
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourcesReadParams {
    pub uri: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptsGetParams {
    pub name: String,
    pub arguments: Option<HashMap<String, Value>>,
}

/// MCP response to client
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", untagged)]
pub enum McpResponse {
    Initialize(InitializeResult),
    ToolsList(ToolsListResult),
    ToolsCall(ToolsCallResult),
    ResourcesList(ResourcesListResult),
    ResourcesRead(ResourcesReadResult),
    PromptsList(PromptsListResult),
    PromptsGet(PromptsGetResult),
    Error(McpErrorResponse),
    Ping,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    pub protocol_version: String,
    pub capabilities: ServerCapabilities,
    pub server_info: ServerInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerCapabilities {
    pub tools: Option<ToolsCapability>,
    pub resources: Option<ResourcesCapability>,
    pub prompts: Option<PromptsCapability>,
    pub experimental: Option<HashMap<String, Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsCapability {
    pub list_changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourcesCapability {
    pub subscribe: bool,
    pub list_changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptsCapability {
    pub list_changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsListResult {
    pub tools: Vec<McpTool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsCallResult {
    pub content: Vec<McpContent>,
    pub is_error: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourcesListResult {
    pub resources: Vec<McpResource>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourcesReadResult {
    pub contents: Vec<McpResourceContent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptsListResult {
    pub prompts: Vec<McpPrompt>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptsGetResult {
    pub description: String,
    pub messages: Vec<McpPromptMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpErrorResponse {
    pub code: i32,
    pub message: String,
    pub data: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum McpContent {
    Text { text: String },
    Image { data: String, mime_type: String },
    Resource { resource: McpResourceContent },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpResourceContent {
    pub uri: String,
    pub mime_type: Option<String>,
    pub text: Option<String>,
    pub blob: Option<String>, // base64
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpPromptMessage {
    pub role: String,
    pub content: McpContent,
}

/// MCP server implementation for a plugin
pub struct McpServer {
    plugin_id: String,
    manifest: PluginManifest,
    capabilities: McpCapabilities,
    api: Arc<dyn PluginApi + Send + Sync>,
    project_handle: Option<ProjectHandle>,
}

impl McpServer {
    pub fn new(
        plugin_id: String,
        manifest: PluginManifest,
        capabilities: McpCapabilities,
        api: Arc<dyn PluginApi + Send + Sync>,
    ) -> Self {
        Self {
            plugin_id,
            manifest,
            capabilities,
            api,
            project_handle: None,
        }
    }

    pub fn set_project(&mut self, handle: ProjectHandle) {
        self.project_handle = Some(handle);
    }

    pub fn clear_project(&mut self) {
        self.project_handle = None;
    }

    /// Handle an MCP request
    pub async fn handle_request(&self, request: McpRequest) -> McpResponse {
        match request {
            McpRequest::Initialize { params } => self.handle_initialize(params).await,
            McpRequest::ToolsList => self.handle_tools_list().await,
            McpRequest::ToolsCall { params } => self.handle_tools_call(params).await,
            McpRequest::ResourcesList => self.handle_resources_list().await,
            McpRequest::ResourcesRead { params } => self.handle_resources_read(params).await,
            McpRequest::PromptsList => self.handle_prompts_list().await,
            McpRequest::PromptsGet { params } => self.handle_prompts_get(params).await,
            McpRequest::Ping => McpResponse::Ping,
        }
    }

    async fn handle_initialize(&self, _params: InitializeParams) -> McpResponse {
        McpResponse::Initialize(InitializeResult {
            protocol_version: "2024-11-05".to_string(),
            capabilities: ServerCapabilities {
                tools: Some(ToolsCapability { list_changed: true }),
                resources: Some(ResourcesCapability {
                    subscribe: true,
                    list_changed: true,
                }),
                prompts: Some(PromptsCapability { list_changed: true }),
                experimental: None,
            },
            server_info: ServerInfo {
                name: format!("vicut-plugin-{}", self.plugin_id),
                version: self.manifest.version.clone(),
            },
        })
    }

    async fn handle_tools_list(&self) -> McpResponse {
        // Filter tools by granted capabilities
        let available_tools: Vec<McpTool> = self
            .capabilities
            .tools
            .iter()
            .filter(|tool| self.has_capabilities(&tool.required_capabilities))
            .cloned()
            .collect();

        McpResponse::ToolsList(ToolsListResult {
            tools: available_tools,
        })
    }

    async fn handle_tools_call(&self, params: ToolsCallParams) -> McpResponse {
        let tool = self
            .capabilities
            .tools
            .iter()
            .find(|t| t.name == params.name);

        let Some(tool) = tool else {
            return McpResponse::Error(McpErrorResponse {
                code: -32601,
                message: format!("Tool not found: {}", params.name),
                data: None,
            });
        };

        // Check capabilities
        if !self.has_capabilities(&tool.required_capabilities) {
            return McpResponse::Error(McpErrorResponse {
                code: -32603,
                message: "Capability denied for this tool".to_string(),
                data: None,
            });
        }

        // Execute tool - dispatch to plugin API
        let result = self.execute_tool(&tool.name, params.arguments).await;

        match result {
            Ok(content) => McpResponse::ToolsCall(ToolsCallResult {
                content,
                is_error: false,
            }),
            Err(e) => McpResponse::ToolsCall(ToolsCallResult {
                content: vec![McpContent::Text {
                    text: e.to_string(),
                }],
                is_error: true,
            }),
        }
    }

    async fn handle_resources_list(&self) -> McpResponse {
        let available_resources: Vec<McpResource> = self
            .capabilities
            .resources
            .iter()
            .filter(|r| self.has_capabilities(&r.required_capabilities))
            .cloned()
            .collect();

        McpResponse::ResourcesList(ResourcesListResult {
            resources: available_resources,
        })
    }

    async fn handle_resources_read(&self, params: ResourcesReadParams) -> McpResponse {
        let resource = self
            .capabilities
            .resources
            .iter()
            .find(|r| r.uri == params.uri);

        let Some(resource) = resource else {
            return McpResponse::Error(McpErrorResponse {
                code: -32601,
                message: format!("Resource not found: {}", params.uri),
                data: None,
            });
        };

        if !self.has_capabilities(&resource.required_capabilities) {
            return McpResponse::Error(McpErrorResponse {
                code: -32603,
                message: "Capability denied for this resource".to_string(),
                data: None,
            });
        }

        let result = self.read_resource(&resource.uri).await;

        match result {
            Ok(contents) => McpResponse::ResourcesRead(ResourcesReadResult { contents }),
            Err(e) => McpResponse::Error(McpErrorResponse {
                code: -32603,
                message: e.to_string(),
                data: None,
            }),
        }
    }

    async fn handle_prompts_list(&self) -> McpResponse {
        let available_prompts: Vec<McpPrompt> = self
            .capabilities
            .prompts
            .iter()
            .filter(|p| self.has_capabilities(&p.required_capabilities))
            .cloned()
            .collect();

        McpResponse::PromptsList(PromptsListResult {
            prompts: available_prompts,
        })
    }

    async fn handle_prompts_get(&self, params: PromptsGetParams) -> McpResponse {
        let prompt = self
            .capabilities
            .prompts
            .iter()
            .find(|p| p.name == params.name);

        let Some(prompt) = prompt else {
            return McpResponse::Error(McpErrorResponse {
                code: -32601,
                message: format!("Prompt not found: {}", params.name),
                data: None,
            });
        };

        if !self.has_capabilities(&prompt.required_capabilities) {
            return McpResponse::Error(McpErrorResponse {
                code: -32603,
                message: "Capability denied for this prompt".to_string(),
                data: None,
            });
        }

        let result = self
            .get_prompt(prompt, params.arguments.unwrap_or_default())
            .await;

        match result {
            Ok(messages) => McpResponse::PromptsGet(PromptsGetResult {
                description: prompt.description.clone(),
                messages,
            }),
            Err(e) => McpResponse::Error(McpErrorResponse {
                code: -32603,
                message: e.to_string(),
                data: None,
            }),
        }
    }

    fn has_capabilities(&self, required: &[Capability]) -> bool {
        // In reality, this would check against the plugin's granted capabilities
        // For now, assume all declared capabilities are granted
        true
    }

    async fn execute_tool(
        &self,
        name: &str,
        arguments: Value,
    ) -> Result<Vec<McpContent>, McpError> {
        // Dispatch to appropriate API method based on tool name
        // This is a simplified version - real implementation would have a registry
        match name {
            "project_inspect" => self.tool_project_inspect(arguments).await,
            "project_validate" => self.tool_project_validate(arguments).await,
            "timeline_add_clip" => self.tool_timeline_add_clip(arguments).await,
            "timeline_remove_clip" => self.tool_timeline_remove_clip(arguments).await,
            "media_list" => self.tool_media_list(arguments).await,
            "render_start" => self.tool_render_start(arguments).await,
            "render_status" => self.tool_render_status(arguments).await,
            "export_edl" => self.tool_export_edl(arguments).await,
            _ => Err(McpError::ToolNotFound(name.to_string())),
        }
    }

    async fn tool_project_inspect(&self, args: Value) -> Result<Vec<McpContent>, McpError> {
        let handle = self.get_project_handle(&args)?;
        let summary = self.api.get_summary(handle)?;
        Ok(vec![McpContent::Text {
            text: serde_json::to_string_pretty(&summary)?,
        }])
    }

    async fn tool_project_validate(&self, args: Value) -> Result<Vec<McpContent>, McpError> {
        let handle = self.get_project_handle(&args)?;
        let report = self.api.validate_project(handle)?;
        Ok(vec![McpContent::Text {
            text: serde_json::to_string_pretty(&report)?,
        }])
    }

    async fn tool_timeline_add_clip(&self, args: Value) -> Result<Vec<McpContent>, McpError> {
        let handle = self.get_project_handle(&args)?;
        let options: crate::api::ClipCreateOptions = serde_json::from_value(args)?;
        let clip_id = self.api.add_clip(handle, options)?;
        Ok(vec![McpContent::Text { text: clip_id }])
    }

    async fn tool_timeline_remove_clip(&self, args: Value) -> Result<Vec<McpContent>, McpError> {
        let handle = self.get_project_handle(&args)?;
        let track_id = args
            .get("track_id")
            .and_then(|v| v.as_str())
            .ok_or(McpError::InvalidArgs("track_id required".to_string()))?;
        let clip_id = args
            .get("clip_id")
            .and_then(|v| v.as_str())
            .ok_or(McpError::InvalidArgs("clip_id required".to_string()))?;
        self.api.remove_clip(handle, track_id, clip_id)?;
        Ok(vec![McpContent::Text {
            text: "ok".to_string(),
        }])
    }

    async fn tool_media_list(&self, args: Value) -> Result<Vec<McpContent>, McpError> {
        let handle = self.get_project_handle(&args)?;
        let kind = args.get("kind").and_then(|v| v.as_str());
        let assets = self.api.list_assets(
            handle,
            kind.map(|k| match k {
                "video" => crate::api::AssetKind::Video,
                "audio" => crate::api::AssetKind::Audio,
                "image" => crate::api::AssetKind::Image,
                _ => crate::api::AssetKind::Other,
            }),
        )?;
        Ok(vec![McpContent::Text {
            text: serde_json::to_string_pretty(&assets)?,
        }])
    }

    async fn tool_render_start(&self, args: Value) -> Result<Vec<McpContent>, McpError> {
        let handle = self.get_project_handle(&args)?;
        let options: crate::api::RenderOptions = serde_json::from_value(args)?;
        let job = self.api.start_render(handle, options)?;
        Ok(vec![McpContent::Text {
            text: format!("{:?}", job),
        }])
    }

    async fn tool_render_status(&self, args: Value) -> Result<Vec<McpContent>, McpError> {
        let job_id = args
            .get("job_id")
            .and_then(|v| v.as_str())
            .ok_or(McpError::InvalidArgs("job_id required".to_string()))?;
        // Parse job handle from string (simplified)
        let job = RenderJobHandle(job_id.parse().unwrap_or(0));
        let status = self.api.get_render_status(job)?;
        Ok(vec![McpContent::Text {
            text: serde_json::to_string_pretty(&status)?,
        }])
    }

    async fn tool_export_edl(&self, args: Value) -> Result<Vec<McpContent>, McpError> {
        let handle = self.get_project_handle(&args)?;
        let path = args
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or(McpError::InvalidArgs("path required".to_string()))?;
        self.api.export_edl(handle, path)?;
        Ok(vec![McpContent::Text {
            text: "ok".to_string(),
        }])
    }

    async fn read_resource(&self, uri: &str) -> Result<Vec<McpResourceContent>, McpError> {
        // Handle resource URIs like vicut://project/{id}/render-plan
        if uri.starts_with("vicut://project/") {
            let handle = self.project_handle.ok_or(McpError::NoProject)?;
            if uri.contains("/render-plan") {
                let plan = self.api.get_render_plan(handle)?;
                return Ok(vec![McpResourceContent {
                    uri: uri.to_string(),
                    mime_type: Some("application/json".to_string()),
                    text: Some(serde_json::to_string_pretty(&plan)?),
                    blob: None,
                }]);
            } else if uri.contains("/edl") {
                // Generate EDL
                let plan = self.api.get_render_plan(handle)?;
                let edl = crate::render::render_plan_to_edl(&plan.into()); // Would need conversion
                return Ok(vec![McpResourceContent {
                    uri: uri.to_string(),
                    mime_type: Some("text/plain".to_string()),
                    text: Some(edl),
                    blob: None,
                }]);
            }
        }
        Err(McpError::ResourceNotFound(uri.to_string()))
    }

    async fn get_prompt(
        &self,
        prompt: &McpPrompt,
        arguments: HashMap<String, Value>,
    ) -> Result<Vec<McpPromptMessage>, McpError> {
        // Execute prompt template
        Ok(vec![McpPromptMessage {
            role: "user".to_string(),
            content: McpContent::Text {
                text: prompt.description.clone(),
            },
        }])
    }

    fn get_project_handle(&self, args: &Value) -> Result<ProjectHandle, McpError> {
        if let Some(handle_val) = args.get("project_handle") {
            if let Some(handle_str) = handle_val.as_str() {
                // Parse handle (simplified)
                return Ok(ProjectHandle(handle_str.parse().unwrap_or(0)));
            }
        }
        self.project_handle.ok_or(McpError::NoProject)
    }
}

#[derive(Debug, Error)]
pub enum McpError {
    #[error("Tool not found: {0}")]
    ToolNotFound(String),
    #[error("Resource not found: {0}")]
    ResourceNotFound(String),
    #[error("Invalid arguments: {0}")]
    InvalidArgs(String),
    #[error("No project handle available")]
    NoProject,
    #[error("Capability denied")]
    CapabilityDenied,
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("API error: {0}")]
    Api(#[from] PluginApiError),
}

/// Built-in MCP tools for common operations
pub fn builtin_tools() -> Vec<McpTool> {
    vec![
        McpTool {
            name: "project_inspect".to_string(),
            description: "Get project summary and structure".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "project_handle": { "type": "string" }
                },
                "required": ["project_handle"]
            }),
            required_capabilities: vec![Capability::ProjectInspect],
        },
        McpTool {
            name: "project_validate".to_string(),
            description: "Validate a project document".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "project_handle": { "type": "string" }
                },
                "required": ["project_handle"]
            }),
            required_capabilities: vec![Capability::ProjectValidate],
        },
        McpTool {
            name: "timeline_add_clip".to_string(),
            description: "Add a clip to the timeline".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "project_handle": { "type": "string" },
                    "track_id": { "type": "string" },
                    "name": { "type": "string" },
                    "start_ticks": { "type": "integer" },
                    "duration_ticks": { "type": "integer" },
                    "source_in_ticks": { "type": "integer" },
                    "asset_id": { "type": "string" },
                    "speed": { "type": "number" },
                    "volume": { "type": "number" }
                },
                "required": ["project_handle", "track_id", "name", "start_ticks", "duration_ticks"]
            }),
            required_capabilities: vec![Capability::TimelineWrite],
        },
        McpTool {
            name: "timeline_remove_clip".to_string(),
            description: "Remove a clip from the timeline".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "project_handle": { "type": "string" },
                    "track_id": { "type": "string" },
                    "clip_id": { "type": "string" }
                },
                "required": ["project_handle", "track_id", "clip_id"]
            }),
            required_capabilities: vec![Capability::TimelineWrite],
        },
        McpTool {
            name: "media_list".to_string(),
            description: "List media assets in project".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "project_handle": { "type": "string" },
                    "kind": { "type": "string", "enum": ["video", "audio", "image"] }
                },
                "required": ["project_handle"]
            }),
            required_capabilities: vec![Capability::MediaRead],
        },
        McpTool {
            name: "render_start".to_string(),
            description: "Start a render job".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "project_handle": { "type": "string" },
                    "codec": { "type": "string", "enum": ["h264", "hevc", "vp9", "av1"] },
                    "resolution": { "type": "string" },
                    "fps": { "type": "integer" },
                    "bitrate_mbps": { "type": "integer" },
                    "audio_codec": { "type": "string", "enum": ["aac", "opus", "mp3"] },
                    "audio_bitrate_kbps": { "type": "integer" },
                    "output_path": { "type": "string" }
                },
                "required": ["project_handle", "codec", "resolution", "output_path"]
            }),
            required_capabilities: vec![Capability::RenderExecute],
        },
        McpTool {
            name: "render_status".to_string(),
            description: "Get render job status".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "job_id": { "type": "string" }
                },
                "required": ["job_id"]
            }),
            required_capabilities: vec![Capability::RenderPlanRead],
        },
        McpTool {
            name: "export_edl".to_string(),
            description: "Export project as EDL".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "project_handle": { "type": "string" },
                    "path": { "type": "string" }
                },
                "required": ["project_handle", "path"]
            }),
            required_capabilities: vec![Capability::ExportEdl],
        },
    ]
}

/// Built-in MCP resources
pub fn builtin_resources() -> Vec<McpResource> {
    vec![
        McpResource {
            uri: "vicut://project/{id}/render-plan".to_string(),
            name: "Render Plan".to_string(),
            description: "Full render plan for the project".to_string(),
            mime_type: Some("application/json".to_string()),
            required_capabilities: vec![Capability::RenderPlanRead],
        },
        McpResource {
            uri: "vicut://project/{id}/edl".to_string(),
            name: "EDL Export".to_string(),
            description: "Edit Decision List for the project".to_string(),
            mime_type: Some("text/plain".to_string()),
            required_capabilities: vec![Capability::ExportEdl],
        },
    ]
}
