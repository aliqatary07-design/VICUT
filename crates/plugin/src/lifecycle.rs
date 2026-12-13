//! Plugin lifecycle management — install, enable, disable, uninstall, update.

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use thiserror::Error;
use uuid::Uuid;

use crate::{api::*, manifest::*, sandbox::*};

/// Plugin registry — manages installed plugins and their state
pub struct PluginRegistry {
    /// Root directory for plugin storage
    root_dir: PathBuf,
    /// Installed plugins (persisted)
    installed: Arc<RwLock<HashMap<String, InstalledPlugin>>>,
    /// Currently loaded workers
    loaded: Arc<Mutex<HashMap<Uuid, PluginWorker>>>,
    /// Plugin host for API access
    host: Arc<PluginHost>,
    /// Capability grants per plugin (user-approved)
    capability_grants: Arc<RwLock<HashMap<String, Vec<Capability>>>>,
    /// Dependency resolution cache
    dep_cache: Arc<Mutex<HashMap<String, Vec<String>>>>,
}

impl PluginRegistry {
    pub fn new(root_dir: PathBuf, host: Arc<PluginHost>) -> PluginResult<Self> {
        fs::create_dir_all(&root_dir)?;
        let registry = Self {
            root_dir,
            installed: Arc::new(RwLock::new(HashMap::new())),
            loaded: Arc::new(Mutex::new(HashMap::new())),
            host: host.clone(),
            capability_grants: Arc::new(RwLock::new(HashMap::new())),
            dep_cache: Arc::new(Mutex::new(HashMap::new())),
        };
        registry.load_from_disk()?;
        Ok(registry)
    }

    /// Install a plugin from a directory/bundle
    pub fn install(&self, source_path: &Path) -> PluginResult<InstalledPlugin> {
        // Read and validate manifest
        let manifest_path = source_path.join("manifest.json");
        let manifest_json = fs::read_to_string(&manifest_path).map_err(|e| PluginError::Io(e))?;
        let manifest: PluginManifest = serde_json::from_str(&manifest_json)
            .map_err(|e| PluginError::InvalidManifest(e.to_string()))?;
        manifest
            .validate()
            .map_err(|e| PluginError::InvalidManifest(e.to_string()))?;

        // Check if already installed
        let mut installed = self.installed.write().unwrap();
        if installed.contains_key(&manifest.id) {
            return Err(PluginError::AlreadyInstalled(manifest.id));
        }

        // Compute checksum of plugin bundle
        let checksum = compute_checksum(source_path)?;

        // Copy to install directory
        let install_dir = self.root_dir.join(&manifest.id).join(&manifest.version);
        fs::create_dir_all(&install_dir)?;
        copy_dir_all(source_path, &install_dir)?;

        // Verify dependencies can be satisfied
        self.check_dependencies(&manifest)?;

        // Create installed plugin record
        let installed_plugin = InstalledPlugin {
            manifest: manifest.clone(),
            install_id: Uuid::new_v4(),
            install_path: install_dir.to_string_lossy().to_string(),
            installed_at: Utc::now(),
            enabled: false,
            config: serde_json::json!({}),
            checksum,
        };

        // Persist
        installed.insert(manifest.id.clone(), installed_plugin.clone());
        self.save_to_disk()?;

        // Grant default capabilities (none by default - user must approve)
        self.grant_default_capabilities(&manifest.id)?;

        Ok(installed_plugin)
    }

    /// Uninstall a plugin
    pub fn uninstall(&self, plugin_id: &str) -> PluginResult<()> {
        let mut installed = self.installed.write().unwrap();
        let plugin = installed
            .get(plugin_id)
            .ok_or(PluginError::NotInstalled(plugin_id.to_string()))?;

        // Unload if loaded
        if plugin.enabled {
            self.disable(plugin_id)?;
        }

        // Remove install directory
        let install_dir = PathBuf::from(&plugin.install_path);
        if install_dir.exists() {
            fs::remove_dir_all(&install_dir)?;
        }

        // Remove from registry
        installed.remove(plugin_id);
        self.capability_grants.write().unwrap().remove(plugin_id);
        self.save_to_disk()?;

        Ok(())
    }

    /// Enable a plugin (load into worker)
    pub fn enable(&self, plugin_id: &str) -> PluginResult<()> {
        let installed = self.installed.read().unwrap();
        let plugin = installed
            .get(plugin_id)
            .ok_or(PluginError::NotInstalled(plugin_id.to_string()))?;

        if plugin.enabled {
            return Ok(()); // Already enabled
        }

        // Check capability grants
        let granted = self.capability_grants.read().unwrap();
        let grants = granted.get(plugin_id).cloned().unwrap_or_default();
        let required: Vec<Capability> = plugin.manifest.capabilities.clone();
        for cap in &required {
            if !grants.contains(cap) {
                return Err(PluginError::CapabilityNotGranted(format!("{:?}", cap)));
            }
        }
        drop(granted);
        drop(installed);

        // Load worker
        let installed = self.installed.read().unwrap();
        let plugin = installed.get(plugin_id).unwrap().clone();
        drop(installed);

        let worker = PluginWorker::spawn(
            plugin.manifest.clone(),
            plugin.config.clone(),
            self.host.api_impl.clone(),
        )?;

        let worker_id = worker.id;
        self.loaded.lock().unwrap().insert(worker_id, worker);

        // Update enabled state
        let mut installed = self.installed.write().unwrap();
        if let Some(p) = installed.get_mut(plugin_id) {
            p.enabled = true;
        }
        self.save_to_disk()?;

        Ok(())
    }

    /// Disable a plugin (unload worker)
    pub fn disable(&self, plugin_id: &str) -> PluginResult<()> {
        let installed = self.installed.read().unwrap();
        let plugin = installed
            .get(plugin_id)
            .ok_or(PluginError::NotInstalled(plugin_id.to_string()))?;

        if !plugin.enabled {
            return Ok(()); // Already disabled
        }
        drop(installed);

        // Find and shutdown worker
        let mut loaded = self.loaded.lock().unwrap();
        let worker_id = loaded.keys().next().copied(); // Simplified - in reality match by plugin_id
        if let Some(id) = worker_id {
            if let Some(mut worker) = loaded.remove(&id) {
                worker.shutdown()?;
            }
        }

        // Update enabled state
        let mut installed = self.installed.write().unwrap();
        if let Some(p) = installed.get_mut(plugin_id) {
            p.enabled = false;
        }
        self.save_to_disk()?;

        Ok(())
    }

    /// Update a plugin to a new version
    pub fn update(&self, plugin_id: &str, source_path: &Path) -> PluginResult<InstalledPlugin> {
        // Read new manifest
        let manifest_path = source_path.join("manifest.json");
        let manifest_json = fs::read_to_string(&manifest_path)?;
        let new_manifest: PluginManifest = serde_json::from_str(&manifest_json)?;
        new_manifest.validate()?;

        // Verify it's the same plugin ID
        if new_manifest.id != plugin_id {
            return Err(PluginError::IdMismatch);
        }

        // Check version is newer
        let installed = self.installed.read().unwrap();
        let current = installed
            .get(plugin_id)
            .ok_or(PluginError::NotInstalled(plugin_id.to_string()))?;
        let current_version = semver::Version::parse(&current.manifest.version)?;
        let new_version = semver::Version::parse(&new_manifest.version)?;
        if new_version <= current_version {
            return Err(PluginError::VersionNotNewer);
        }
        drop(installed);

        // Disable current version
        if current.enabled {
            self.disable(plugin_id)?;
        }

        // Install new version alongside
        let install_dir = self
            .root_dir
            .join(&new_manifest.id)
            .join(&new_manifest.version);
        fs::create_dir_all(&install_dir)?;
        copy_dir_all(source_path, &install_dir)?;

        let checksum = compute_checksum(source_path)?;

        let updated_plugin = InstalledPlugin {
            manifest: new_manifest.clone(),
            install_id: Uuid::new_v4(),
            install_path: install_dir.to_string_lossy().to_string(),
            installed_at: Utc::now(),
            enabled: false,
            config: current.config.clone(), // Preserve config
            checksum,
        };

        // Update registry
        let mut installed = self.installed.write().unwrap();
        installed.insert(plugin_id.to_string(), updated_plugin.clone());
        self.save_to_disk()?;

        Ok(updated_plugin)
    }

    /// Get installed plugin info
    pub fn get(&self, plugin_id: &str) -> Option<InstalledPlugin> {
        self.installed.read().unwrap().get(plugin_id).cloned()
    }

    /// List all installed plugins
    pub fn list(&self) -> Vec<InstalledPlugin> {
        self.installed.read().unwrap().values().cloned().collect()
    }

    /// List enabled plugins
    pub fn list_enabled(&self) -> Vec<InstalledPlugin> {
        self.installed
            .read()
            .unwrap()
            .values()
            .filter(|p| p.enabled)
            .cloned()
            .collect()
    }

    /// Grant a capability to a plugin
    pub fn grant_capability(&self, plugin_id: &str, capability: Capability) -> PluginResult<()> {
        let mut grants = self.capability_grants.write().unwrap();
        let entry = grants.entry(plugin_id.to_string()).or_default();
        if !entry.contains(&capability) {
            entry.push(capability);
        }
        Ok(())
    }

    /// Revoke a capability from a plugin
    pub fn revoke_capability(&self, plugin_id: &str, capability: Capability) -> PluginResult<()> {
        let mut grants = self.capability_grants.write().unwrap();
        if let Some(entry) = grants.get_mut(plugin_id) {
            entry.retain(|c| *c != capability);
        }
        // If plugin is enabled, it needs to be reloaded with new capabilities
        Ok(())
    }

    /// Get granted capabilities for a plugin
    pub fn get_grants(&self, plugin_id: &str) -> Vec<Capability> {
        self.capability_grants
            .read()
            .unwrap()
            .get(plugin_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Get required but not granted capabilities
    pub fn get_missing_grants(&self, plugin_id: &str) -> Vec<Capability> {
        let installed = self.installed.read().unwrap();
        let plugin = installed.get(plugin_id);
        if let Some(plugin) = plugin {
            let grants = self.get_grants(plugin_id);
            plugin
                .manifest
                .capabilities
                .iter()
                .filter(|c| !grants.contains(c))
                .cloned()
                .collect()
        } else {
            vec![]
        }
    }

    /// Load a plugin worker (for enabled plugins)
    pub fn load_worker(&self, plugin_id: &str) -> PluginResult<PluginWorker> {
        let installed = self.installed.read().unwrap();
        let plugin = installed
            .get(plugin_id)
            .ok_or(PluginError::NotInstalled(plugin_id.to_string()))?;

        if !plugin.enabled {
            return Err(PluginError::NotEnabled(plugin_id.to_string()));
        }

        let worker = PluginWorker::spawn(
            plugin.manifest.clone(),
            plugin.config.clone(),
            self.host.api_impl.clone(),
        )?;

        Ok(worker)
    }

    /// Save plugin configuration
    pub fn set_config(&self, plugin_id: &str, config: serde_json::Value) -> PluginResult<()> {
        let mut installed = self.installed.write().unwrap();
        if let Some(plugin) = installed.get_mut(plugin_id) {
            plugin.config = config;
            self.save_to_disk()?;
            Ok(())
        } else {
            Err(PluginError::NotInstalled(plugin_id.to_string()))
        }
    }

    /// Get plugin configuration
    pub fn get_config(&self, plugin_id: &str) -> PluginResult<serde_json::Value> {
        let installed = self.installed.read().unwrap();
        if let Some(plugin) = installed.get(plugin_id) {
            Ok(plugin.config.clone())
        } else {
            Err(PluginError::NotInstalled(plugin_id.to_string()))
        }
    }

    /// Verify plugin integrity (checksum)
    pub fn verify_integrity(&self, plugin_id: &str) -> PluginResult<bool> {
        let installed = self.installed.read().unwrap();
        let plugin = installed
            .get(plugin_id)
            .ok_or(PluginError::NotInstalled(plugin_id.to_string()))?;
        let current_checksum = compute_checksum(Path::new(&plugin.install_path))?;
        Ok(current_checksum == plugin.checksum)
    }

    // Internal methods

    fn load_from_disk(&self) -> PluginResult<()> {
        let index_path = self.root_dir.join("index.json");
        if index_path.exists() {
            let json = fs::read_to_string(&index_path)?;
            let installed: HashMap<String, InstalledPlugin> = serde_json::from_str(&json)?;
            *self.installed.write().unwrap() = installed;
        }

        let grants_path = self.root_dir.join("grants.json");
        if grants_path.exists() {
            let json = fs::read_to_string(&grants_path)?;
            let grants: HashMap<String, Vec<Capability>> = serde_json::from_str(&json)?;
            *self.capability_grants.write().unwrap() = grants;
        }

        Ok(())
    }

    fn save_to_disk(&self) -> PluginResult<()> {
        let index_path = self.root_dir.join("index.json");
        let json = serde_json::to_string_pretty(&*self.installed.read().unwrap())?;
        fs::write(&index_path, json)?;

        let grants_path = self.root_dir.join("grants.json");
        let json = serde_json::to_string_pretty(&*self.capability_grants.read().unwrap())?;
        fs::write(&grants_path, json)?;

        Ok(())
    }

    fn grant_default_capabilities(&self, plugin_id: &str) -> PluginResult<()> {
        // By default, grant no capabilities - user must explicitly approve
        // Could be configured to grant "safe" defaults like LogWrite, TelemetryEvent
        let mut grants = self.capability_grants.write().unwrap();
        grants.entry(plugin_id.to_string()).or_default();
        Ok(())
    }

    fn check_dependencies(&self, manifest: &PluginManifest) -> PluginResult<()> {
        let installed = self.installed.read().unwrap();
        for dep in &manifest.dependencies {
            if let Some(installed_dep) = installed.get(&dep.id) {
                let req = semver::VersionReq::parse(&dep.version)
                    .map_err(|e| PluginError::InvalidDependencyVersion(e.to_string()))?;
                let ver = semver::Version::parse(&installed_dep.manifest.version)
                    .map_err(|e| PluginError::InvalidDependencyVersion(e.to_string()))?;
                if !req.matches(&ver) {
                    if !dep.optional {
                        return Err(PluginError::DependencyVersionMismatch {
                            plugin: dep.id.clone(),
                            required: dep.version.clone(),
                            found: installed_dep.manifest.version.clone(),
                        });
                    }
                }
            } else if !dep.optional {
                return Err(PluginError::MissingDependency(dep.id.clone()));
            }
        }
        Ok(())
    }
}

/// Compute SHA256 checksum of a directory
fn compute_checksum(path: &Path) -> PluginResult<String> {
    let mut hasher = Sha256::new();
    let mut files: Vec<_> = walkdir::WalkDir::new(path)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .collect();
    files.sort_by_key(|e| e.path().to_path_buf());

    for entry in files {
        let data = fs::read(entry.path())?;
        hasher.update(&data);
        // Include relative path in hash
        let rel_path = entry.path().strip_prefix(path).unwrap_or(entry.path());
        hasher.update(rel_path.to_string_lossy().as_bytes());
    }

    Ok(format!("{:x}", hasher.finalize()))
}

/// Recursively copy directory
fn copy_dir_all(src: &Path, dst: &Path) -> PluginResult<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_all(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

#[derive(Debug, Error)]
pub enum PluginError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid manifest: {0}")]
    InvalidManifest(String),
    #[error("Plugin already installed: {0}")]
    AlreadyInstalled(String),
    #[error("Plugin not installed: {0}")]
    NotInstalled(String),
    #[error("Plugin not enabled: {0}")]
    NotEnabled(String),
    #[error("Capability not granted: {0}")]
    CapabilityNotGranted(String),
    #[error("Plugin ID mismatch")]
    IdMismatch,
    #[error("New version not newer than current")]
    VersionNotNewer,
    #[error("Missing dependency: {0}")]
    MissingDependency(String),
    #[error("Dependency version mismatch: {plugin} requires {required}, found {found}")]
    DependencyVersionMismatch {
        plugin: String,
        required: String,
        found: String,
    },
    #[error("Invalid dependency version: {0}")]
    InvalidDependencyVersion(String),
    #[error("API error: {0}")]
    Api(#[from] PluginApiError),
}

pub type PluginResult<T> = Result<T, PluginError>;
