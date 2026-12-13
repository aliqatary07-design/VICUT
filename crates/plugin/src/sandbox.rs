//! Sandboxed worker-based execution model for plugins.
//!
//! This module provides the runtime for executing plugins in isolated workers
//! with timeout, cancellation, and capability enforcement.

use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use thiserror::Error;
use uuid::Uuid;

use crate::{api::*, manifest::*, render::*};

/// Maximum execution time for a single plugin call (default: 30 seconds)
pub const DEFAULT_CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// Maximum execution time for background tasks (default: 10 minutes)
pub const DEFAULT_TASK_TIMEOUT: Duration = Duration::from_secs(600);

/// Message sent from host to plugin worker
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum HostToPlugin {
    /// Initialize plugin with manifest and config
    Init {
        manifest: PluginManifest,
        config: Value,
        capabilities: Vec<Capability>,
    },
    /// Call a plugin API method
    Call {
        call_id: u64,
        method: String,
        args: Value,
    },
    /// Shutdown plugin
    Shutdown,
    /// Project opened notification
    ProjectOpen { handle: ProjectHandle },
    /// Project closed notification
    ProjectClose { handle: ProjectHandle },
    /// Tick notification
    Tick { delta_ms: f64 },
    /// Handle CLI command
    Command { command: String, args: Vec<String> },
}

/// Message sent from plugin worker to host
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum PluginToHost {
    /// Response to a Call message
    Response {
        call_id: u64,
        result: PluginResult<Value>,
    },
    /// Plugin-initiated log
    Log {
        level: String,
        message: String,
        fields: Option<HashMap<String, Value>>,
    },
    /// Plugin-initiated telemetry event
    Telemetry {
        name: String,
        properties: HashMap<String, Value>,
    },
    /// Plugin error (uncaught)
    Error {
        message: String,
        stack: Option<String>,
    },
    /// Plugin heartbeat (for long-running operations)
    Heartbeat,
}

/// Worker handle for managing a plugin instance
pub struct PluginWorker {
    id: Uuid,
    manifest: PluginManifest,
    config: Value,
    capabilities: Vec<Capability>,
    sender: Sender<HostToPlugin>,
    receiver: Receiver<PluginToHost>,
    call_counter: Arc<Mutex<u64>>,
    pending_calls: Arc<Mutex<HashMap<u64, Sender<PluginResult<Value>>>>>,
    running: Arc<Mutex<bool>>,
    thread_handle: Option<thread::JoinHandle<()>>,
    last_heartbeat: Arc<Mutex<Instant>>,
}

impl PluginWorker {
    /// Spawn a new plugin worker
    pub fn spawn(
        manifest: PluginManifest,
        config: Value,
        api_impl: Box<dyn PluginApi + Send + 'static>,
    ) -> PluginResult<Self> {
        let (host_tx, host_rx) = bounded::<HostToPlugin>(64);
        let (plugin_tx, plugin_rx) = bounded::<PluginToHost>(64);

        let call_counter = Arc::new(Mutex::new(0u64));
        let pending_calls = Arc::new(Mutex::new(HashMap::new()));
        let running = Arc::new(Mutex::new(true));
        let last_heartbeat = Arc::new(Mutex::new(Instant::now()));

        let worker_id = Uuid::new_v4();
        let manifest_clone = manifest.clone();
        let capabilities = manifest.capabilities.clone();

        let thread_handle = thread::Builder::new()
            .name(format!("plugin-{}", manifest.id))
            .spawn(move || {
                run_plugin_worker(
                    worker_id,
                    manifest_clone,
                    config,
                    capabilities,
                    host_rx,
                    plugin_tx,
                    api_impl,
                    call_counter,
                    pending_calls,
                    running,
                    last_heartbeat,
                );
            })
            .map_err(|e| PluginApiError::Internal {
                message: format!("Failed to spawn worker: {}", e),
            })?;

        Ok(Self {
            id: worker_id,
            manifest,
            config,
            capabilities,
            sender: host_tx,
            receiver: plugin_rx,
            call_counter,
            pending_calls,
            running,
            thread_handle: Some(thread_handle),
            last_heartbeat,
        })
    }

    /// Call a plugin API method with timeout
    pub fn call(&self, method: &str, args: Value, timeout: Duration) -> PluginResult<Value> {
        let call_id = {
            let mut counter = self.call_counter.lock().unwrap();
            *counter += 1;
            *counter
        };

        let (tx, rx) = bounded(1);
        {
            let mut pending = self.pending_calls.lock().unwrap();
            pending.insert(call_id, tx);
        }

        self.sender
            .send(HostToPlugin::Call {
                call_id,
                method: method.to_string(),
                args,
            })
            .map_err(|_| PluginApiError::Internal {
                message: "Worker channel closed".to_string(),
            })?;

        // Wait for response with timeout
        match rx.recv_timeout(timeout) {
            Ok(result) => result,
            Err(_) => Err(PluginApiError::Timeout),
        }
    }

    /// Call with default timeout
    pub fn call_default(&self, method: &str, args: Value) -> PluginResult<Value> {
        self.call(method, args, DEFAULT_CALL_TIMEOUT)
    }

    /// Notify plugin of project open
    pub fn notify_project_open(&self, handle: ProjectHandle) -> PluginResult<()> {
        self.sender
            .send(HostToPlugin::ProjectOpen { handle })
            .map_err(|_| PluginApiError::Internal {
                message: "Worker channel closed".to_string(),
            })
    }

    /// Notify plugin of project close
    pub fn notify_project_close(&self, handle: ProjectHandle) -> PluginResult<()> {
        self.sender
            .send(HostToPlugin::ProjectClose { handle })
            .map_err(|_| PluginApiError::Internal {
                message: "Worker channel closed".to_string(),
            })
    }

    /// Send tick notification
    pub fn tick(&self, delta_ms: f64) -> PluginResult<()> {
        self.sender
            .send(HostToPlugin::Tick { delta_ms })
            .map_err(|_| PluginApiError::Internal {
                message: "Worker channel closed".to_string(),
            })
    }

    /// Send CLI command
    pub fn command(&self, command: &str, args: Vec<String>) -> PluginResult<Value> {
        self.call(
            "handleCommand",
            serde_json::json!({ "command": command, "args": args }),
            DEFAULT_CALL_TIMEOUT,
        )
    }

    /// Check if worker is still running
    pub fn is_running(&self) -> bool {
        *self.running.lock().unwrap()
    }

    /// Get time since last heartbeat
    pub fn time_since_heartbeat(&self) -> Duration {
        Instant::now().saturating_sub(*self.last_heartbeat.lock().unwrap())
    }

    /// Shutdown the worker gracefully
    pub fn shutdown(&mut self) -> PluginResult<()> {
        if !*self.running.lock().unwrap() {
            return Ok(());
        }

        // Send shutdown signal
        let _ = self.sender.send(HostToPlugin::Shutdown);

        // Wait for thread to finish
        if let Some(handle) = self.thread_handle.take() {
            let _ = handle.join();
        }

        *self.running.lock().unwrap() = false;
        Ok(())
    }

    /// Force terminate (if graceful shutdown fails)
    pub fn terminate(&mut self) {
        *self.running.lock().unwrap() = false;
        if let Some(handle) = self.thread_handle.take() {
            // Note: thread::JoinHandle doesn't support forced termination
            // In production, would use a separate process for true isolation
            drop(handle);
        }
    }

    /// Get plugin manifest
    pub fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    /// Get plugin capabilities
    pub fn capabilities(&self) -> &[Capability] {
        &self.capabilities
    }
}

impl Drop for PluginWorker {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

/// Main worker loop
fn run_plugin_worker(
    worker_id: Uuid,
    manifest: PluginManifest,
    config: Value,
    capabilities: Vec<Capability>,
    host_rx: Receiver<HostToPlugin>,
    plugin_tx: Sender<PluginToHost>,
    mut api_impl: Box<dyn PluginApi + Send>,
    call_counter: Arc<Mutex<u64>>,
    pending_calls: Arc<Mutex<HashMap<u64, Sender<PluginResult<Value>>>>>,
    running: Arc<Mutex<bool>>,
    last_heartbeat: Arc<Mutex<Instant>>,
) {
    // Create plugin instance
    let mut plugin = create_plugin_instance(&manifest);

    // Initialize plugin
    let init_result = plugin.init(&mut api_impl);
    if let Err(e) = init_result {
        let _ = plugin_tx.send(PluginToHost::Error {
            message: format!("Plugin init failed: {}", e),
            stack: None,
        });
        return;
    }

    // Send init to plugin (for async init if needed)
    let _ = plugin_tx.send(PluginToHost::Response {
        call_id: 0,
        result: Ok(Value::Null),
    });

    // Main message loop
    while *running.lock().unwrap() {
        match host_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(msg) => {
                match msg {
                    HostToPlugin::Call {
                        call_id,
                        method,
                        args,
                    } => {
                        let result = dispatch_call(&mut plugin, &mut *api_impl, &method, args);
                        let _ = plugin_tx.send(PluginToHost::Response { call_id, result });
                    }
                    HostToPlugin::Shutdown => {
                        let _ = plugin.shutdown();
                        break;
                    }
                    HostToPlugin::ProjectOpen { handle } => {
                        let _ = plugin.on_project_open(handle);
                    }
                    HostToPlugin::ProjectClose { handle } => {
                        let _ = plugin.on_project_close(handle);
                    }
                    HostToPlugin::Tick { delta_ms } => {
                        let _ = plugin.tick(delta_ms);
                    }
                    HostToPlugin::Command { command, args } => {
                        let result = plugin.handle_command(&command, &args);
                        let _ = plugin_tx.send(PluginToHost::Response { call_id: 0, result });
                    }
                    HostToPlugin::Init { .. } => {
                        // Already initialized
                    }
                }
            }
            Err(TryRecvError::Timeout) => {
                // Check heartbeat timeout
                if last_heartbeat.lock().unwrap().elapsed() > Duration::from_secs(60) {
                    // No heartbeat for 60s, assume dead
                    break;
                }
            }
            Err(TryRecvError::Disconnected) => break,
        }

        // Update heartbeat
        *last_heartbeat.lock().unwrap() = Instant::now();
    }
}

/// Dispatch a method call to the plugin or API
fn dispatch_call(
    plugin: &mut dyn Plugin,
    api: &mut dyn PluginApi,
    method: &str,
    args: Value,
) -> PluginResult<Value> {
    // First check if it's a plugin lifecycle method
    match method {
        "handleCommand" => {
            let command = args.get("command").and_then(|v| v.as_str()).unwrap_or("");
            let args_arr = args
                .get("args")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            plugin
                .handle_command(command, &args_arr)
                .map(|v| serde_json::to_value(v).unwrap_or(Value::Null))
        }
        _ => {
            // Otherwise it's an API call - the plugin would call through the API trait
            // This is a simplified version; in reality the plugin holds a reference to the API
            // and makes calls through it. Here we just return not implemented.
            Err(PluginApiError::InvalidArgument {
                message: format!("Unknown method: {}", method),
            })
        }
    }
}

/// Create plugin instance from manifest
/// In production, this would load WASM/JS module and instantiate
fn create_plugin_instance(manifest: &PluginManifest) -> Box<dyn Plugin + Send> {
    // For now, return a no-op plugin
    // Real implementation would:
    // 1. Load WASM module from manifest.entry_points[0].module
    // 2. Instantiate with imports (the PluginApi)
    // 3. Call the exported init function
    // 4. Return a wrapper that implements Plugin trait
    Box::new(NoopPlugin)
}

/// No-op plugin for testing
struct NoopPlugin;

impl Plugin for NoopPlugin {}

// ============================================================================
// PLUGIN HOST - manages multiple workers
// ============================================================================

/// Host-side plugin manager
pub struct PluginHost {
    workers: Arc<Mutex<HashMap<Uuid, PluginWorker>>>,
    api_impl: Arc<dyn PluginApi + Send + Sync>,
}

impl PluginHost {
    pub fn new(api_impl: Arc<dyn PluginApi + Send + Sync>) -> Self {
        Self {
            workers: Arc::new(Mutex::new(HashMap::new())),
            api_impl,
        }
    }

    /// Load a plugin from installed metadata
    pub fn load_plugin(&self, installed: &InstalledPlugin) -> PluginResult<Uuid> {
        let worker = PluginWorker::spawn(
            installed.manifest.clone(),
            installed.config.clone(),
            installed.manifest.capabilities.clone(),
            self.api_impl.clone(),
        )?;

        let id = worker.id;
        self.workers.lock().unwrap().insert(id, worker);
        Ok(id)
    }

    /// Unload a plugin
    pub fn unload_plugin(&self, id: Uuid) -> PluginResult<()> {
        let mut workers = self.workers.lock().unwrap();
        if let Some(mut worker) = workers.remove(&id) {
            worker.shutdown()?;
        }
        Ok(())
    }

    /// Get a worker by ID
    pub fn get_worker(&self, id: Uuid) -> Option<PluginWorker> {
        self.workers.lock().unwrap().get(&id).cloned()
    }

    /// List all loaded plugins
    pub fn list_plugins(&self) -> Vec<Uuid> {
        self.workers.lock().unwrap().keys().copied().collect()
    }

    /// Call a method on a plugin
    pub fn call(
        &self,
        id: Uuid,
        method: &str,
        args: Value,
        timeout: Duration,
    ) -> PluginResult<Value> {
        let workers = self.workers.lock().unwrap();
        if let Some(worker) = workers.get(&id) {
            worker.call(method, args, timeout)
        } else {
            Err(PluginApiError::NotFound {
                resource: format!("Plugin worker {}", id),
            })
        }
    }

    /// Shutdown all plugins
    pub fn shutdown_all(&self) -> PluginResult<()> {
        let mut workers = self.workers.lock().unwrap();
        for (_, mut worker) in workers.drain() {
            let _ = worker.shutdown();
        }
        Ok(())
    }
}

/// Capability enforcement wrapper for PluginApi
pub struct CapabilityEnforcer<A: PluginApi> {
    inner: A,
    capabilities: Vec<Capability>,
}

impl<A: PluginApi> CapabilityEnforcer<A> {
    pub fn new(inner: A, capabilities: Vec<Capability>) -> Self {
        Self {
            inner,
            capabilities,
        }
    }

    fn check(&self, capability: Capability) -> PluginResult<()> {
        if self.capabilities.contains(&capability) {
            Ok(())
        } else {
            Err(PluginApiError::CapabilityDenied {
                capability: format!("{:?}", capability),
            })
        }
    }
}

// Macro to generate capability checks for all API methods
macro_rules! enforce_capability {
    ($self:expr, $cap:expr, $body:expr) => {
        $self.check($cap)?;
        $body
    };
}

impl<A: PluginApi + Send + Sync> PluginApi for CapabilityEnforcer<A> {
    fn has_capability(&self, capability: &str) -> bool {
        self.capabilities
            .iter()
            .any(|c| format!("{:?}", c) == capability)
    }

    fn plugin_id(&self) -> &str {
        self.inner.plugin_id()
    }

    fn config(&self) -> &Value {
        self.inner.config()
    }

    // Project API
    fn create_project(
        &self,
        options: crate::api::ProjectCreateOptions,
    ) -> PluginResult<ProjectHandle> {
        enforce_capability!(
            self,
            Capability::ProjectWrite,
            self.inner.create_project(options)
        )
    }

    fn open_project(
        &self,
        path: &str,
        options: crate::api::ProjectOpenOptions,
    ) -> PluginResult<ProjectHandle> {
        enforce_capability!(
            self,
            Capability::ProjectRead,
            self.inner.open_project(path, options)
        )
    }

    fn close_project(&self, handle: ProjectHandle) -> PluginResult<()> {
        self.inner.close_project(handle)
    }

    fn get_summary(&self, handle: ProjectHandle) -> PluginResult<crate::api::ProjectSummary> {
        enforce_capability!(
            self,
            Capability::ProjectRead,
            self.inner.get_summary(handle)
        )
    }

    fn get_project(&self, handle: ProjectHandle) -> PluginResult<crate::api::ProjectView> {
        enforce_capability!(
            self,
            Capability::ProjectRead,
            self.inner.get_project(handle)
        )
    }

    fn save_project(&self, handle: ProjectHandle, path: Option<&str>) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::ProjectWrite,
            self.inner.save_project(handle, path)
        )
    }

    fn validate_project(
        &self,
        handle: ProjectHandle,
    ) -> PluginResult<crate::api::ValidationReport> {
        enforce_capability!(
            self,
            Capability::ProjectValidate,
            self.inner.validate_project(handle)
        )
    }

    fn to_json(&self, handle: ProjectHandle) -> PluginResult<Value> {
        enforce_capability!(self, Capability::ProjectRead, self.inner.to_json(handle))
    }

    // Timeline API
    fn add_clip(
        &self,
        project: ProjectHandle,
        options: crate::api::ClipCreateOptions,
    ) -> PluginResult<String> {
        enforce_capability!(
            self,
            Capability::TimelineWrite,
            self.inner.add_clip(project, options)
        )
    }

    fn remove_clip(
        &self,
        project: ProjectHandle,
        track_id: &str,
        clip_id: &str,
    ) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::TimelineWrite,
            self.inner.remove_clip(project, track_id, clip_id)
        )
    }

    fn update_clip(
        &self,
        project: ProjectHandle,
        track_id: &str,
        clip_id: &str,
        options: crate::api::ClipUpdateOptions,
    ) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::TimelineWrite,
            self.inner.update_clip(project, track_id, clip_id, options)
        )
    }

    fn move_clip(
        &self,
        project: ProjectHandle,
        clip_id: &str,
        new_track_id: &str,
        new_start_ticks: i64,
    ) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::TimelineWrite,
            self.inner
                .move_clip(project, clip_id, new_track_id, new_start_ticks)
        )
    }

    fn split_clip(
        &self,
        project: ProjectHandle,
        track_id: &str,
        clip_id: &str,
        at_ticks: i64,
    ) -> PluginResult<String> {
        enforce_capability!(
            self,
            Capability::TimelineWrite,
            self.inner.split_clip(project, track_id, clip_id, at_ticks)
        )
    }

    fn duplicate_clip(
        &self,
        project: ProjectHandle,
        track_id: &str,
        clip_id: &str,
        new_start_ticks: i64,
    ) -> PluginResult<String> {
        enforce_capability!(
            self,
            Capability::TimelineWrite,
            self.inner
                .duplicate_clip(project, track_id, clip_id, new_start_ticks)
        )
    }

    fn add_track(
        &self,
        project: ProjectHandle,
        kind: TrackKind,
        name: &str,
    ) -> PluginResult<String> {
        enforce_capability!(
            self,
            Capability::TimelineWrite,
            self.inner.add_track(project, kind, name)
        )
    }

    fn remove_track(&self, project: ProjectHandle, track_id: &str) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::TimelineWrite,
            self.inner.remove_track(project, track_id)
        )
    }

    fn rename_track(&self, project: ProjectHandle, track_id: &str, name: &str) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::TimelineWrite,
            self.inner.rename_track(project, track_id, name)
        )
    }

    fn set_track_flags(
        &self,
        project: ProjectHandle,
        track_id: &str,
        flags: crate::api::TrackFlags,
    ) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::TimelineWrite,
            self.inner.set_track_flags(project, track_id, flags)
        )
    }

    fn undo(&self, project: ProjectHandle) -> PluginResult<()> {
        enforce_capability!(self, Capability::TimelineWrite, self.inner.undo(project))
    }

    fn redo(&self, project: ProjectHandle) -> PluginResult<()> {
        enforce_capability!(self, Capability::TimelineWrite, self.inner.redo(project))
    }

    fn can_undo(&self, project: ProjectHandle) -> PluginResult<bool> {
        self.inner.can_undo(project)
    }

    fn can_redo(&self, project: ProjectHandle) -> PluginResult<bool> {
        self.inner.can_redo(project)
    }

    // Media API
    fn list_assets(
        &self,
        project: ProjectHandle,
        kind: Option<crate::api::AssetKind>,
    ) -> PluginResult<Vec<crate::api::AssetInfo>> {
        enforce_capability!(
            self,
            Capability::MediaRead,
            self.inner.list_assets(project, kind)
        )
    }

    fn get_asset(
        &self,
        project: ProjectHandle,
        asset_id: &str,
    ) -> PluginResult<crate::api::AssetInfo> {
        enforce_capability!(
            self,
            Capability::MediaRead,
            self.inner.get_asset(project, asset_id)
        )
    }

    fn import_asset(
        &self,
        project: ProjectHandle,
        path: &str,
        options: crate::api::ImportOptions,
    ) -> PluginResult<AssetHandle> {
        enforce_capability!(
            self,
            Capability::MediaImport,
            self.inner.import_asset(project, path, options)
        )
    }

    fn remove_asset(&self, project: ProjectHandle, asset_id: &str) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::MediaWrite,
            self.inner.remove_asset(project, asset_id)
        )
    }

    fn get_asset_path(&self, project: ProjectHandle, asset_id: &str) -> PluginResult<String> {
        enforce_capability!(
            self,
            Capability::MediaRead,
            self.inner.get_asset_path(project, asset_id)
        )
    }

    fn generate_proxy(
        &self,
        project: ProjectHandle,
        asset_id: &str,
        profile: &str,
    ) -> PluginResult<TaskHandle> {
        enforce_capability!(
            self,
            Capability::MediaProxy,
            self.inner.generate_proxy(project, asset_id, profile)
        )
    }

    // Render API
    fn get_render_plan(&self, project: ProjectHandle) -> PluginResult<crate::api::RenderPlanView> {
        enforce_capability!(
            self,
            Capability::RenderPlanRead,
            self.inner.get_render_plan(project)
        )
    }

    fn start_render(
        &self,
        project: ProjectHandle,
        options: crate::api::RenderOptions,
    ) -> PluginResult<RenderJobHandle> {
        enforce_capability!(
            self,
            Capability::RenderExecute,
            self.inner.start_render(project, options)
        )
    }

    fn get_render_status(&self, job: RenderJobHandle) -> PluginResult<crate::api::RenderJobStatus> {
        enforce_capability!(
            self,
            Capability::RenderPlanRead,
            self.inner.get_render_status(job)
        )
    }

    fn cancel_render(&self, job: RenderJobHandle) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::RenderExecute,
            self.inner.cancel_render(job)
        )
    }

    fn export_edl(&self, project: ProjectHandle, path: &str) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::ExportEdl,
            self.inner.export_edl(project, path)
        )
    }

    // Fs API
    fn read_file(&self, project: ProjectHandle, path: &str) -> PluginResult<Vec<u8>> {
        enforce_capability!(
            self,
            Capability::FsReadProject,
            self.inner.read_file(project, path)
        )
    }

    fn write_file(&self, project: ProjectHandle, path: &str, data: &[u8]) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::FsWriteProject,
            self.inner.write_file(project, path, data)
        )
    }

    fn list_dir(
        &self,
        project: ProjectHandle,
        path: &str,
    ) -> PluginResult<Vec<crate::api::FileInfo>> {
        enforce_capability!(
            self,
            Capability::FsReadProject,
            self.inner.list_dir(project, path)
        )
    }

    fn create_dir(&self, project: ProjectHandle, path: &str) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::FsWriteProject,
            self.inner.create_dir(project, path)
        )
    }

    fn remove_file(&self, project: ProjectHandle, path: &str) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::FsWriteProject,
            self.inner.remove_file(project, path)
        )
    }

    fn get_temp_dir(&self) -> PluginResult<String> {
        enforce_capability!(self, Capability::FsReadTemp, self.inner.get_temp_dir())
    }

    // Net API
    fn fetch(
        &self,
        url: &str,
        options: crate::api::FetchOptions,
    ) -> PluginResult<crate::api::FetchResponse> {
        enforce_capability!(self, Capability::NetFetch, self.inner.fetch(url, options))
    }

    // Task API
    fn spawn_task(&self, options: crate::api::TaskOptions) -> PluginResult<TaskHandle> {
        enforce_capability!(
            self,
            Capability::BackgroundTask,
            self.inner.spawn_task(options)
        )
    }

    fn get_task_status(&self, handle: TaskHandle) -> PluginResult<crate::api::TaskStatus> {
        self.inner.get_task_status(handle)
    }

    fn cancel_task(&self, handle: TaskHandle) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::BackgroundTask,
            self.inner.cancel_task(handle)
        )
    }

    fn await_task(&self, handle: TaskHandle, timeout_sec: Option<u32>) -> PluginResult<Value> {
        enforce_capability!(
            self,
            Capability::BackgroundTask,
            self.inner.await_task(handle, timeout_sec)
        )
    }

    // Clipboard API
    fn read_text(&self) -> PluginResult<String> {
        enforce_capability!(self, Capability::ClipboardRead, self.inner.read_text())
    }

    fn write_text(&self, text: &str) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::ClipboardWrite,
            self.inner.write_text(text)
        )
    }

    fn read_image(&self) -> PluginResult<Vec<u8>> {
        enforce_capability!(self, Capability::ClipboardRead, self.inner.read_image())
    }

    fn write_image(&self, png_data: &[u8]) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::ClipboardWrite,
            self.inner.write_image(png_data)
        )
    }

    // Settings API
    fn get(&self, key: &str) -> PluginResult<Option<Value>> {
        enforce_capability!(self, Capability::SettingsRead, self.inner.get(key))
    }

    fn set(&self, key: &str, value: Value) -> PluginResult<()> {
        enforce_capability!(self, Capability::SettingsWrite, self.inner.set(key, value))
    }

    fn delete(&self, key: &str) -> PluginResult<()> {
        enforce_capability!(self, Capability::SettingsWrite, self.inner.delete(key))
    }

    fn list(&self, prefix: &str) -> PluginResult<HashMap<String, Value>> {
        enforce_capability!(self, Capability::SettingsRead, self.inner.list(prefix))
    }

    // Log API
    fn log(
        &self,
        level: crate::api::LogLevel,
        message: &str,
        fields: Option<HashMap<String, Value>>,
    ) {
        enforce_capability!(self, Capability::LogWrite, {
            self.inner.log(level, message, fields);
            Ok(())
        })
        .unwrap_or_else(|_| {});
    }

    // Telemetry API
    fn event(&self, name: &str, properties: HashMap<String, Value>) -> PluginResult<()> {
        enforce_capability!(
            self,
            Capability::TelemetryEvent,
            self.inner.event(name, properties)
        )
    }
}
