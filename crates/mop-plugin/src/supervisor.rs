use crate::host_notification::HostNotificationHandler;
use crate::rpc::UnixRpcClient;
use chrono::Utc;
use mop_core::error::AppError;
use mop_core::models::plugin::{PluginRecord, PluginState};
use mop_core::models::AuditResult;
use mop_db::repos::{PluginPermissionsRepo, PluginRepo, PluginSettingsRepo};
use mop_jobs::{AuditLogger, AuditParams, JobService};
use mop_plugin_sdk::*;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, RwLock};
use tracing::{error, info, warn};

pub const DEFAULT_CRASH_LIMIT: usize = 5;
pub const DEFAULT_CRASH_WINDOW: Duration = Duration::from_secs(300);

/// Host-trusted first-party plugin IDs. Auto-approval is limited to the first
/// DB registration of these IDs from a confined, non-writable install tree.
/// This list is intentionally NOT configurable: distribution origin is never
/// proven by the manifest alone, so trust must stay a host-side constant.
pub const HOST_TRUSTED_PLUGIN_IDS: [&str; 5] = [
    "mop.manga",
    "mop.video",
    "mop.hello",
    "mop.download",
    "mop.torrent",
];

/// Per-plugin status RPC timeout. Status reads must never block the plugin
/// list endpoint for long.
const STATUS_RPC_TIMEOUT: Duration = Duration::from_millis(1500);
/// Short TTL so UI polling does not hammer every running plugin.
const STATUS_CACHE_TTL: Duration = Duration::from_secs(2);
/// Bounds the number of simultaneous status RPCs across requests/plugins.
const STATUS_MAX_CONCURRENCY: usize = 4;

/// Aggregated runtime view of one plugin for the GET /plugins response.
///
/// `status` holds the SDK `PluginStatus` payload returned by the plugin's
/// read-only `status` RPC. When the plugin is running but does not implement
/// the RPC (`unsupported`) or no live status can be obtained (`unavailable`),
/// `status` is `None` and `error` explains why in a stable, distinguishable
/// form.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RuntimeStatusProbe {
    pub status: Option<PluginStatus>,
    pub error: Option<String>,
}

#[derive(Clone)]
struct CachedRuntimeStatus {
    fetched_at: Instant,
    probe: RuntimeStatusProbe,
}

struct RunningPluginProcess {
    child: Option<Child>,
    pid: Option<u32>,
    is_transient_unit: bool,
    unit_name: Option<String>,
    socket_path: PathBuf,
    #[allow(dead_code)]
    manifest: PluginManifest,
}

#[derive(Clone)]
pub struct PluginSupervisor {
    plugins_dir: PathBuf,
    run_dir: PathBuf,
    plugin_repo: PluginRepo,
    permissions_repo: PluginPermissionsRepo,
    settings_repo: PluginSettingsRepo,
    #[allow(dead_code)]
    job_service: JobService,
    processes: Arc<RwLock<HashMap<String, Arc<Mutex<RunningPluginProcess>>>>>,
    #[allow(dead_code)]
    pid_to_plugin: Arc<RwLock<HashMap<u32, String>>>,
    host_handler: HostNotificationHandler,
    host_listener_handle: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    crash_history: Arc<RwLock<HashMap<String, VecDeque<Instant>>>>,
    crash_limit: usize,
    crash_window: Duration,
    use_systemd_transient: bool,
    /// Serializes plugin directory scans so concurrent boot/refresh scans can
    /// never double-register, double-approve or double-start a plugin.
    scan_lock: Arc<Mutex<()>>,
    /// Short-TTL cache of per-plugin `status` RPC probes.
    status_cache: Arc<RwLock<HashMap<String, CachedRuntimeStatus>>>,
    /// Bounds concurrent status RPCs so list aggregation cannot fan out
    /// unbounded load against running plugins.
    status_attempt_limit: Arc<tokio::sync::Semaphore>,
}

impl PluginSupervisor {
    pub fn new(
        plugins_dir: impl Into<PathBuf>,
        run_dir: impl Into<PathBuf>,
        plugin_repo: PluginRepo,
        permissions_repo: PluginPermissionsRepo,
        settings_repo: PluginSettingsRepo,
        job_service: JobService,
    ) -> Self {
        let plugins_dir = plugins_dir.into();
        let run_dir = run_dir.into();
        let host_socket = run_dir.join("host.sock");
        let pid_to_plugin = Arc::new(RwLock::new(HashMap::new()));
        let host_handler =
            HostNotificationHandler::new(job_service.clone(), &host_socket, pid_to_plugin.clone());

        Self {
            plugins_dir,
            run_dir,
            plugin_repo,
            permissions_repo,
            settings_repo,
            job_service,
            processes: Arc::new(RwLock::new(HashMap::new())),
            pid_to_plugin,
            host_handler,
            host_listener_handle: Arc::new(Mutex::new(None)),
            crash_history: Arc::new(RwLock::new(HashMap::new())),
            crash_limit: DEFAULT_CRASH_LIMIT,
            crash_window: DEFAULT_CRASH_WINDOW,
            use_systemd_transient: false, // Default to direct execution for dev/tests, can be enabled on Linux
            scan_lock: Arc::new(Mutex::new(())),
            status_cache: Arc::new(RwLock::new(HashMap::new())),
            status_attempt_limit: Arc::new(tokio::sync::Semaphore::new(STATUS_MAX_CONCURRENCY)),
        }
    }

    pub fn with_systemd_transient(mut self, enabled: bool) -> Self {
        self.use_systemd_transient = enabled;
        self
    }

    pub fn with_crash_policy(mut self, limit: usize, window_secs: u64) -> Self {
        self.crash_limit = limit;
        self.crash_window = Duration::from_secs(window_secs);
        self
    }

    pub fn plugins_dir(&self) -> &Path {
        &self.plugins_dir
    }

    pub fn run_dir(&self) -> &Path {
        &self.run_dir
    }

    pub fn host_notification_handler(&self) -> &HostNotificationHandler {
        &self.host_handler
    }

    pub fn job_service(&self) -> &JobService {
        &self.job_service
    }

    /// Register a custom PID to plugin_id mapping (useful for testing or external workers)
    pub async fn register_plugin_pid(&self, pid: u32, plugin_id: &str) {
        self.host_handler.register_plugin_pid(pid, plugin_id).await;
    }

    /// Unregister a PID from plugin_id mapping
    pub fn plugin_socket_path(&self, plugin_id: &str) -> PathBuf {
        self.run_dir
            .join("plugins")
            .join(format!("{plugin_id}.sock"))
    }

    pub async fn unregister_plugin_pid(&self, pid: u32) {
        self.host_handler.unregister_plugin_pid(pid).await;
    }

    /// Ensure the single host.sock listener is active and plugin socket directory is prepared
    pub async fn ensure_host_listener(&self) -> Result<(), AppError> {
        let mut handle_guard = self.host_listener_handle.lock().await;
        if handle_guard.is_none() {
            let _ = std::fs::create_dir_all(&self.run_dir);
            #[cfg(unix)]
            crate::ipc::ensure_group_and_permissions(
                &self.run_dir,
                crate::ipc::MOP_IPC_GROUP,
                0o750,
            );
            let plugins_run_dir = self.run_dir.join("plugins");
            let _ = std::fs::create_dir_all(&plugins_run_dir);
            #[cfg(unix)]
            crate::ipc::ensure_group_and_permissions(
                &plugins_run_dir,
                crate::ipc::MOP_IPC_GROUP,
                0o2770,
            );

            let handle = self.host_handler.start_host_listener().await?;
            *handle_guard = Some(handle);
        }
        Ok(())
    }

    /// Scan plugins directory, validate manifests, and upsert records into DB.
    ///
    /// Scans are serialized (boot scan vs. admin refresh). The first-ever DB
    /// registration of a host-trusted first-party plugin from a confined,
    /// non-writable install tree is auto-approved and auto-started. Existing
    /// records are never re-approved or re-granted: explicit disables stay
    /// disabled and previously enabled plugins simply resume with their
    /// existing grants after a daemon restart. Upgrades never regrant.
    pub async fn scan_and_register_plugins(&self) -> Result<Vec<PluginRecord>, AppError> {
        let _guard = self.scan_lock.lock().await;
        self.scan_and_register_plugins_locked().await
    }

    async fn scan_and_register_plugins_locked(&self) -> Result<Vec<PluginRecord>, AppError> {
        if !self.plugins_dir.exists() {
            info!(
                "Plugins directory {} does not exist, creating it",
                self.plugins_dir.display()
            );
            let _ = std::fs::create_dir_all(&self.plugins_dir);
            return Ok(Vec::new());
        }

        struct Candidate {
            manifest: PluginManifest,
            base_dir: PathBuf,
        }

        let mut candidates: Vec<Candidate> = Vec::new();
        let read_dir = std::fs::read_dir(&self.plugins_dir).map_err(|e| {
            AppError::Plugin(format!(
                "Failed to read plugins dir {}: {e}",
                self.plugins_dir.display()
            ))
        })?;

        for entry in read_dir.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let dir_name = entry.file_name().to_string_lossy().into_owned();

            // Path may be <plugins>/<id>/plugin.toml (flat) or
            // <plugins>/<id>/<version>/plugin.toml (versioned). A directory
            // containing more than one plugin.toml (e.g. several version
            // subdirectories) is ambiguous and never auto-approved/started.
            let mut found: Vec<PathBuf> = Vec::new(); // manifest paths
            let direct = path.join("plugin.toml");
            if direct.is_file() {
                found.push(direct);
            }
            if let Ok(sub_entries) = std::fs::read_dir(&path) {
                for sub in sub_entries.flatten() {
                    let sub_p = sub.path();
                    if sub_p.is_dir() && sub_p.join("plugin.toml").is_file() {
                        found.push(sub_p.join("plugin.toml"));
                    }
                }
            }

            if found.is_empty() {
                continue;
            }
            if found.len() > 1 {
                warn!(
                    "Ambiguous plugin layout in {}: multiple plugin.toml candidates found; skipping",
                    path.display()
                );
                continue;
            }

            let manifest_path = &found[0];
            let content = match std::fs::read_to_string(manifest_path) {
                Ok(c) => c,
                Err(e) => {
                    warn!(
                        "Failed to read manifest at {}: {e}",
                        manifest_path.display()
                    );
                    continue;
                }
            };

            let manifest = match PluginManifest::parse_and_validate(&content) {
                Ok(m) => m,
                Err(e) => {
                    warn!(
                        "Invalid plugin manifest at {}: {e}",
                        manifest_path.display()
                    );
                    continue;
                }
            };

            // Require the on-disk directory name to equal the manifest ID so a
            // plugin cannot masquerade under another plugin's directory.
            if manifest.id != dir_name {
                warn!(
                    "Plugin directory name '{}' does not match manifest id '{}'; skipping",
                    dir_name, manifest.id
                );
                continue;
            }

            let base_dir = manifest_path.parent().unwrap_or(&path).to_path_buf();
            candidates.push(Candidate { manifest, base_dir });
        }

        candidates.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));

        let root_owner = self.plugins_root_owner();

        let mut discovered = Vec::new();
        let mut registered_routes = std::collections::HashSet::new();
        // Duplicate IDs across directories are rejected outright: with a
        // matching dir name they would be the same directory, so any repeated
        // ID means an inconsistent/spoofed install tree. Candidates are sorted
        // by ID, so duplicates are adjacent.
        for (idx, cand) in candidates.iter().enumerate() {
            let plugin_id = &cand.manifest.id;
            let is_duplicate = candidates
                .get(idx + 1)
                .is_some_and(|next| next.manifest.id == *plugin_id);
            if is_duplicate {
                warn!("Duplicate plugin id '{plugin_id}' found in multiple directories; skipping");
                continue;
            }

            if let Some(ui) = &cand.manifest.ui {
                if let Some(conflict) = ui
                    .routes
                    .iter()
                    .find(|route| registered_routes.contains(route.as_str()))
                {
                    warn!(
                        "Plugin '{plugin_id}' declares UI route '{conflict}' already used by another plugin; skipping"
                    );
                    continue;
                }
            }

            let trusted = Self::is_host_trusted(plugin_id);
            // Auto-approval trust applies only when the ID is host-trusted AND
            // the tree passes provenance validation. Dev/test trees owned by
            // the current user (not world/group writable) are the documented
            // exception; they do not relax the production root rules.
            let provenance_ok = root_owner.is_some_and(|owner| {
                self.plugin_dir_provenance_ok(&cand.base_dir, &cand.manifest, owner)
            });

            if trusted && !provenance_ok {
                warn!(
                    "Refusing to auto-approve first-party plugin '{plugin_id}' from untrusted install tree {}",
                    cand.base_dir.display()
                );
                self.log_auto_approval_audit(
                    plugin_id,
                    &cand.manifest,
                    AuditResult::Denied,
                    "untrusted_install_tree",
                )
                .await;
                if let Some(existing) = self.plugin_repo.find_by_id(plugin_id).await? {
                    // Never adopt a manifest or start a process from a tree
                    // that lost its provenance; surface the plugin as degraded.
                    if existing.enabled {
                        let _ = self
                            .plugin_repo
                            .update_state(plugin_id, PluginState::Degraded)
                            .await;
                    }
                    discovered.push(existing);
                }
                continue;
            }

            let manifest_json = serde_json::to_string(&cand.manifest).unwrap_or_default();
            let existing = self.plugin_repo.find_by_id(plugin_id).await?;

            match existing {
                None => {
                    if trusted {
                        // First-ever registration of a trusted first-party
                        // plugin: auto-approve with the existing grant path.
                        match self
                            .auto_approve_first_registration(plugin_id.clone(), &cand.manifest)
                            .await
                        {
                            Ok(record) => {
                                self.log_auto_approval_audit(
                                    plugin_id,
                                    &cand.manifest,
                                    AuditResult::Success,
                                    "auto_approved",
                                )
                                .await;
                                discovered.push(record);
                            }
                            Err(e) => {
                                error!("Auto-approval failed for plugin '{plugin_id}': {e}");
                                self.log_auto_approval_audit(
                                    plugin_id,
                                    &cand.manifest,
                                    AuditResult::Denied,
                                    "start_failed",
                                )
                                .await;
                                let _ = self
                                    .plugin_repo
                                    .update_state(plugin_id, PluginState::Degraded)
                                    .await;
                                if let Some(rec) = self.plugin_repo.find_by_id(plugin_id).await? {
                                    discovered.push(rec);
                                }
                            }
                        }
                    } else {
                        let rec = PluginRecord {
                            id: plugin_id.clone(),
                            name: cand.manifest.name.clone(),
                            version: cand.manifest.version.clone(),
                            enabled: false,
                            state: PluginState::Installed,
                            manifest_json,
                            installed_at: Utc::now(),
                            enabled_at: None,
                        };
                        self.plugin_repo.upsert_plugin(&rec).await?;
                        discovered.push(rec);
                    }
                }
                Some(mut rec) => {
                    // Existing record: adopt manifest metadata but never touch
                    // enabled/state/grants (upgrades never regrant).
                    rec.name = cand.manifest.name.clone();
                    rec.version = cand.manifest.version.clone();
                    rec.manifest_json = manifest_json;
                    self.plugin_repo.upsert_plugin(&rec).await?;

                    if rec.enabled
                        && cand.manifest.backend.is_some()
                        && !self.is_process_live(plugin_id).await
                    {
                        info!("Resuming enabled plugin '{plugin_id}' (existing grants preserved)");
                        if let Err(e) = self.start_plugin_process(plugin_id, &cand.manifest).await {
                            error!("Failed to resume plugin '{plugin_id}': {e}");
                            let _ = self
                                .plugin_repo
                                .update_state(plugin_id, PluginState::Degraded)
                                .await;
                        }
                    } else if rec.enabled && !self.is_process_live(plugin_id).await {
                        // Enabled but no backend process (e.g. state left as
                        // Running by an earlier daemon session): normalize.
                        let _ = self
                            .plugin_repo
                            .update_state(plugin_id, PluginState::Enabled)
                            .await;
                    }

                    let final_rec = self.plugin_repo.find_by_id(plugin_id).await?.unwrap_or(rec);
                    discovered.push(final_rec);
                }
            }

            if let Some(ui) = &cand.manifest.ui {
                for route in &ui.routes {
                    registered_routes.insert(route.clone());
                }
            }
        }

        Ok(discovered)
    }

    /// Grant the capabilities declared by a manifest. Used both by the manual
    /// enable flow (after revoke_all) and by first-registration auto-approval
    /// (brand-new record, nothing to revoke). Existing records are never
    /// re-granted by the host.
    async fn grant_manifest_capabilities(
        &self,
        plugin_id: &str,
        manifest: &PluginManifest,
        granted_by: &str,
    ) -> Result<(), AppError> {
        for fs_read in &manifest.capabilities.filesystem_read {
            self.permissions_repo
                .grant_permission(plugin_id, "filesystem_read", fs_read, granted_by)
                .await?;
        }
        for fs_write in &manifest.capabilities.filesystem_write {
            self.permissions_repo
                .grant_permission(plugin_id, "filesystem_write", fs_write, granted_by)
                .await?;
        }
        for job_kind in &manifest.capabilities.jobs {
            self.permissions_repo
                .grant_permission(plugin_id, "jobs", job_kind, granted_by)
                .await?;
        }
        for res_read in &manifest.capabilities.resources_read {
            self.permissions_repo
                .grant_permission(plugin_id, "resources_read", res_read, granted_by)
                .await?;
        }
        for res_action in &manifest.capabilities.resources_action {
            self.permissions_repo
                .grant_permission(plugin_id, "resources_action", res_action, granted_by)
                .await?;
        }
        if manifest.capabilities.network {
            self.permissions_repo
                .grant_permission(plugin_id, "network", "true", granted_by)
                .await?;
        }
        Ok(())
    }

    /// Register + grant + enable + start for a first-ever host-trusted plugin.
    async fn auto_approve_first_registration(
        &self,
        plugin_id: String,
        manifest: &PluginManifest,
    ) -> Result<PluginRecord, AppError> {
        let rec = PluginRecord {
            id: plugin_id.clone(),
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            enabled: false,
            state: PluginState::Installed,
            manifest_json: serde_json::to_string(manifest).unwrap_or_default(),
            installed_at: Utc::now(),
            enabled_at: None,
        };
        self.plugin_repo.upsert_plugin(&rec).await?;

        // Brand-new record: grant declared capabilities without revoking
        // anything (there is nothing to replace yet).
        self.grant_manifest_capabilities(&plugin_id, manifest, "host")
            .await?;
        self.plugin_repo.set_enabled(&plugin_id, true).await?;

        if manifest.backend.is_some() {
            if let Err(e) = self.start_plugin_process(&plugin_id, manifest).await {
                error!("Failed to start process for plugin {plugin_id}: {e}");
                let _ = self
                    .plugin_repo
                    .update_state(&plugin_id, PluginState::Degraded)
                    .await;
                return Err(e);
            }
        } else {
            self.plugin_repo
                .update_state(&plugin_id, PluginState::Enabled)
                .await?;
        }

        Ok(self.plugin_repo.find_by_id(&plugin_id).await?.unwrap())
    }

    /// Whether a plugin ID is host-trusted. Deliberately not configurable.
    pub fn is_host_trusted(plugin_id: &str) -> bool {
        HOST_TRUSTED_PLUGIN_IDS.contains(&plugin_id)
    }

    async fn log_auto_approval_audit(
        &self,
        plugin_id: &str,
        manifest: &PluginManifest,
        result: AuditResult,
        reason: &str,
    ) {
        let pool = self.plugin_repo.pool().clone();
        let detail = serde_json::json!({
            "id": plugin_id,
            "version": manifest.version,
            "reason": reason,
        })
        .to_string();
        let _ = AuditLogger::log(
            &pool,
            AuditParams {
                user_id: None,
                username: Some("host"),
                action: "plugin.auto_approve",
                resource_kind: Some("plugin"),
                resource_id: Some(plugin_id),
                detail_json: Some(&detail),
                result,
            },
        )
        .await;
    }

    /// Resolve and validate the plugins root itself: it must be canonical and
    /// not group/world-writable, owned by root (production) or by the current
    /// user (explicit dev/test mode). Returns the owning UID when acceptable.
    fn plugins_root_owner(&self) -> Option<u32> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            let canonical = self.plugins_dir.canonicalize().ok()?;
            let meta = std::fs::metadata(&canonical).ok()?;
            let mode = meta.permissions().mode();
            if mode & 0o022 != 0 {
                return None;
            }
            let uid = meta.uid();
            let euid = unsafe { libc::geteuid() };
            if uid == 0 || uid == euid {
                Some(uid)
            } else {
                None
            }
        }
        #[cfg(not(unix))]
        {
            let _ = self.plugins_dir;
            None
        }
    }

    /// Validate that a discovered plugin directory is confined inside the
    /// canonical plugins root, every directory from root to base is owned by
    /// the tree owner and is not group/world-writable, and the manifest and
    /// backend executable are regular non-writable files of the same owner.
    /// Parent directories (e.g. /tmp sticky dirs) are intentionally not part
    /// of the check: only the plugin tree itself must be confined.
    fn plugin_dir_provenance_ok(
        &self,
        base_dir: &Path,
        manifest: &PluginManifest,
        root_owner: u32,
    ) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            let Some(root) = self.plugins_dir.canonicalize().ok() else {
                return false;
            };
            let Some(base) = base_dir.canonicalize().ok() else {
                return false;
            };
            if base == root || !base.starts_with(&root) {
                return false;
            }
            let Ok(rel) = base.strip_prefix(&root) else {
                return false;
            };
            let mut cur = root;
            for comp in rel.components() {
                cur.push(comp);
                let Ok(meta) = std::fs::symlink_metadata(&cur) else {
                    return false;
                };
                if meta.file_type().is_symlink() {
                    return false;
                }
                if meta.uid() != root_owner {
                    return false;
                }
                if meta.permissions().mode() & 0o022 != 0 {
                    return false;
                }
            }
            if !Self::file_owned_readonly(&base.join("plugin.toml"), root_owner) {
                return false;
            }
            if let Some(backend) = &manifest.backend {
                if !Self::file_owned_readonly(&base.join(&backend.exec), root_owner) {
                    return false;
                }
            }
            true
        }
        #[cfg(not(unix))]
        {
            let _ = (base_dir, manifest, root_owner);
            true
        }
    }

    #[cfg(unix)]
    fn file_owned_readonly(path: &Path, owner: u32) -> bool {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return false;
        };
        !meta.file_type().is_symlink()
            && meta.uid() == owner
            && meta.permissions().mode() & 0o022 == 0
    }

    /// Whether a plugin process is currently tracked and alive.
    pub async fn is_process_live(&self, plugin_id: &str) -> bool {
        let procs = self.processes.read().await;
        match procs.get(plugin_id) {
            Some(proc_mutex) => {
                let proc = proc_mutex.lock().await;
                proc.child.is_some() || (proc.is_transient_unit && proc.pid.is_some())
            }
            None => false,
        }
    }

    /// Enable a plugin with granted capabilities and start its backend process
    pub async fn enable_plugin(
        &self,
        plugin_id: &str,
        granted_by: &str,
    ) -> Result<PluginRecord, AppError> {
        let record = self
            .plugin_repo
            .find_by_id(plugin_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("Plugin {plugin_id} not found")))?;

        let manifest: PluginManifest = serde_json::from_str(&record.manifest_json)
            .map_err(|e| AppError::Plugin(format!("Failed to deserialize manifest: {e}")))?;

        // Explicit admin enable is the intended grant replacement path:
        // revoke existing grants and grant the capabilities declared by the
        // currently installed manifest.
        self.permissions_repo.revoke_all(plugin_id).await?;
        self.grant_manifest_capabilities(plugin_id, &manifest, granted_by)
            .await?;

        self.plugin_repo.set_enabled(plugin_id, true).await?;

        // Start plugin backend if defined
        if manifest.backend.is_some() {
            if let Err(e) = self.start_plugin_process(plugin_id, &manifest).await {
                error!("Failed to start process for plugin {plugin_id}: {e}");
                self.plugin_repo
                    .update_state(plugin_id, PluginState::Degraded)
                    .await?;
                return Err(e);
            }
        } else {
            self.plugin_repo
                .update_state(plugin_id, PluginState::Enabled)
                .await?;
        }

        let updated = self.plugin_repo.find_by_id(plugin_id).await?.unwrap();
        Ok(updated)
    }

    /// Disable a plugin and terminate its process
    pub async fn disable_plugin(&self, plugin_id: &str) -> Result<PluginRecord, AppError> {
        let _record = self
            .plugin_repo
            .find_by_id(plugin_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("Plugin {plugin_id} not found")))?;

        self.stop_plugin_process(plugin_id).await?;
        self.plugin_repo.set_enabled(plugin_id, false).await?;

        let updated = self.plugin_repo.find_by_id(plugin_id).await?.unwrap();
        Ok(updated)
    }

    /// Gracefully restart an active plugin process
    pub async fn restart_plugin_process(&self, plugin_id: &str) -> Result<(), AppError> {
        let record = self
            .plugin_repo
            .find_by_id(plugin_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("Plugin {plugin_id} not found")))?;

        if !record.enabled {
            return Ok(());
        }

        let manifest: PluginManifest = serde_json::from_str(&record.manifest_json)
            .map_err(|e| AppError::Plugin(format!("Failed to deserialize manifest: {e}")))?;

        if manifest.backend.is_none() {
            return Ok(());
        }

        self.stop_plugin_process(plugin_id).await?;
        self.start_plugin_process(plugin_id, &manifest).await?;
        Ok(())
    }

    /// Start the backend process for a plugin and initialize it over Unix socket JSON-RPC
    pub async fn start_plugin_process(
        &self,
        plugin_id: &str,
        manifest: &PluginManifest,
    ) -> Result<(), AppError> {
        // Guard against double-starts: if a live process is already tracked
        // (e.g. a scan racing an explicit enable) there is nothing to spawn.
        // Dead/stale entries are not considered live so crash-monitor and
        // resume restarts can still proceed.
        if self.is_process_live(plugin_id).await {
            info!("Plugin '{plugin_id}' is already running, skipping start");
            return Ok(());
        }

        self.ensure_host_listener().await?;

        let backend = manifest.backend.as_ref().ok_or_else(|| {
            AppError::Plugin(format!(
                "Plugin {plugin_id} has no backend executable defined"
            ))
        })?;

        // Find executable location
        let plugin_base_dir = self.find_plugin_base_dir(plugin_id, &manifest.version)?;
        let exec_path = plugin_base_dir.join(&backend.exec);
        if !exec_path.exists() {
            return Err(AppError::Plugin(format!(
                "Executable not found at {}",
                exec_path.display()
            )));
        }

        let plugins_run_dir = self.run_dir.join("plugins");
        let _ = std::fs::create_dir_all(&plugins_run_dir);
        #[cfg(unix)]
        crate::ipc::ensure_group_and_permissions(
            &plugins_run_dir,
            crate::ipc::MOP_IPC_GROUP,
            0o2770,
        );

        let plugin_socket = plugins_run_dir.join(format!("{plugin_id}.sock"));
        let host_socket = self.run_dir.join("host.sock");

        if plugin_socket.exists() {
            let _ = std::fs::remove_file(&plugin_socket);
        }

        info!(
            "Starting plugin '{}' from {}",
            plugin_id,
            exec_path.display()
        );

        let mut child_proc: Option<Child> = None;
        let mut spawned_pid: Option<u32> = None;
        let mut is_transient = false;
        let mut transient_unit_name: Option<String> = None;

        // Applied settings are needed both for the transient unit sandbox
        // (writable paths derived from configured directory keys) and for the
        // initialize RPC below.
        let settings = self.settings_repo.get_applied_settings(plugin_id).await?;
        let mut read_write_paths: Vec<String> = Vec::new();
        for path in &manifest.capabilities.filesystem_write {
            push_abs_dir(path, &mut read_write_paths);
        }
        collect_settings_write_paths(&settings, &mut read_write_paths);
        read_write_paths.sort();
        read_write_paths.dedup();

        if self.use_systemd_transient {
            // Attempt systemd StartTransientUnit via D-Bus (zbus)
            let (unit_name, pid) = self
                .start_transient_unit(
                    plugin_id,
                    &exec_path,
                    &plugin_base_dir,
                    &plugin_socket,
                    &host_socket,
                    &read_write_paths,
                )
                .await?;

            info!(
                "Started plugin '{}' via systemd transient unit '{}' (PID: {})",
                plugin_id, unit_name, pid
            );
            is_transient = true;
            transient_unit_name = Some(unit_name);
            spawned_pid = Some(pid);
            self.register_plugin_pid(pid, plugin_id).await;
        }

        if !is_transient {
            // Direct spawn (fallback or testing mode)
            let mut cmd = Command::new(&exec_path);
            cmd.current_dir(&plugin_base_dir)
                .env("MOP_PLUGIN_ID", plugin_id)
                .env("MOP_PLUGIN_SOCKET", &plugin_socket)
                .env("MOP_HOST_SOCKET", &host_socket)
                .env("MOP_API_VERSION", "1")
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());

            let mut child = cmd.spawn().map_err(|e| {
                AppError::Plugin(format!(
                    "Failed to spawn plugin process {}: {e}",
                    exec_path.display()
                ))
            })?;

            if let Some(pid) = child.id() {
                spawned_pid = Some(pid);
                self.register_plugin_pid(pid, plugin_id).await;
            }

            // Capture stdout / stderr as structured logs
            let pid_str = plugin_id.to_string();
            if let Some(stdout) = child.stdout.take() {
                let pid = pid_str.clone();
                tokio::spawn(async move {
                    let mut lines = BufReader::new(stdout).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        info!(plugin_id = %pid, "[stdout] {}", line);
                    }
                });
            }
            if let Some(stderr) = child.stderr.take() {
                let pid = pid_str.clone();
                tokio::spawn(async move {
                    let mut lines = BufReader::new(stderr).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        warn!(plugin_id = %pid, "[stderr] {}", line);
                    }
                });
            }

            child_proc = Some(child);
        }

        // Wait for plugin socket to become available (up to 20s).
        // Debug builds and loaded hosts can take longer than a few seconds to
        // reach bind(), so keep this generous to avoid startup flakiness.
        let client = UnixRpcClient::new(&plugin_socket);
        let mut ready = false;
        for _ in 0..200 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if plugin_socket.exists() {
                // Ensure socket permissions are 0660
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(
                        &plugin_socket,
                        std::fs::Permissions::from_mode(0o660),
                    );
                }
                ready = true;
                break;
            }
        }

        if !ready {
            if let Some(mut child) = child_proc {
                let _ = child.kill().await;
            }
            if let Some(unit_name) = &transient_unit_name {
                if let Ok(conn) = zbus::Connection::system().await {
                    let _: Result<zbus::zvariant::OwnedObjectPath, _> = conn
                        .call_method(
                            Some("org.freedesktop.systemd1"),
                            "/org/freedesktop/systemd1",
                            Some("org.freedesktop.systemd1.Manager"),
                            "StopUnit",
                            &(unit_name.as_str(), "replace"),
                        )
                        .await
                        .and_then(|r| r.body().deserialize());
                }
            }
            if let Some(pid) = spawned_pid {
                self.unregister_plugin_pid(pid).await;
            }
            return Err(AppError::Plugin(format!(
                "Plugin socket {} was not ready within 20 seconds",
                plugin_socket.display()
            )));
        }

        // Initialize plugin over RPC
        let init_params = InitializeParams {
            capabilities: manifest.capabilities.clone(),
            settings: serde_json::to_value(settings).unwrap_or(serde_json::json!({})),
            api_version: "1".to_string(),
        };

        if let Err(e) = client
            .call(
                "initialize",
                Some(serde_json::to_value(init_params).unwrap()),
            )
            .await
        {
            error!("Failed to initialize plugin '{plugin_id}': {e}");
            if let Some(mut child) = child_proc {
                let _ = child.kill().await;
            }
            if let Some(unit_name) = &transient_unit_name {
                if let Ok(conn) = zbus::Connection::system().await {
                    let _: Result<zbus::zvariant::OwnedObjectPath, _> = conn
                        .call_method(
                            Some("org.freedesktop.systemd1"),
                            "/org/freedesktop/systemd1",
                            Some("org.freedesktop.systemd1.Manager"),
                            "StopUnit",
                            &(unit_name.as_str(), "replace"),
                        )
                        .await
                        .and_then(|r| r.body().deserialize());
                }
            }
            if let Some(pid) = spawned_pid {
                self.unregister_plugin_pid(pid).await;
            }
            return Err(e);
        }

        self.plugin_repo
            .update_state(plugin_id, PluginState::Running)
            .await?;

        let running_proc = RunningPluginProcess {
            child: child_proc,
            pid: spawned_pid,
            is_transient_unit: is_transient,
            unit_name: transient_unit_name,
            socket_path: plugin_socket,
            manifest: manifest.clone(),
        };

        {
            let mut procs = self.processes.write().await;
            procs.insert(plugin_id.to_string(), Arc::new(Mutex::new(running_proc)));
        }

        // Spawn process monitor task to handle crashes / backoff / auto-disable
        self.spawn_process_monitor(plugin_id.to_string(), manifest.clone());

        Ok(())
    }

    async fn clear_stale_transient_unit(conn: &zbus::Connection, unit_name: &str) {
        let loaded: Result<zbus::zvariant::OwnedObjectPath, _> = conn
            .call_method(
                Some("org.freedesktop.systemd1"),
                "/org/freedesktop/systemd1",
                Some("org.freedesktop.systemd1.Manager"),
                "GetUnit",
                &(unit_name,),
            )
            .await
            .and_then(|r| r.body().deserialize());
        if loaded.is_err() {
            return;
        }

        let _: Result<zbus::zvariant::OwnedObjectPath, _> = conn
            .call_method(
                Some("org.freedesktop.systemd1"),
                "/org/freedesktop/systemd1",
                Some("org.freedesktop.systemd1.Manager"),
                "StopUnit",
                &(unit_name, "replace"),
            )
            .await
            .and_then(|r| r.body().deserialize());

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            let _: Result<(), _> = conn
                .call_method(
                    Some("org.freedesktop.systemd1"),
                    "/org/freedesktop/systemd1",
                    Some("org.freedesktop.systemd1.Manager"),
                    "ResetFailedUnit",
                    &(unit_name,),
                )
                .await
                .map(|_| ());
            let still_loaded: Result<zbus::zvariant::OwnedObjectPath, _> = conn
                .call_method(
                    Some("org.freedesktop.systemd1"),
                    "/org/freedesktop/systemd1",
                    Some("org.freedesktop.systemd1.Manager"),
                    "GetUnit",
                    &(unit_name,),
                )
                .await
                .and_then(|r| r.body().deserialize());
            if still_loaded.is_err() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        warn!("Timed out waiting for stale transient unit '{unit_name}' to unload");
    }

    /// Start a transient systemd service unit via D-Bus (zbus)
    #[allow(clippy::too_many_arguments)]
    async fn start_transient_unit(
        &self,
        plugin_id: &str,
        exec_path: &std::path::Path,
        plugin_base_dir: &std::path::Path,
        plugin_socket: &std::path::Path,
        host_socket: &std::path::Path,
        read_write_paths: &[String],
    ) -> Result<(String, u32), AppError> {
        let unit_name = format!("mop-plugin-{plugin_id}.service");
        let conn = zbus::Connection::system()
            .await
            .map_err(|e| AppError::Internal(format!("Failed to connect to system D-Bus: {e}")))?;

        // A daemon restart can leave a previous transient unit loaded (for
        // example in the failed state). Remove it so StartTransientUnit does
        // not reject the new instance with UnitExists.
        Self::clear_stale_transient_unit(&conn, &unit_name).await;

        let exec_str = exec_path.to_string_lossy().to_string();
        let working_dir_str = plugin_base_dir.to_string_lossy().to_string();
        let socket_env = format!("MOP_PLUGIN_SOCKET={}", plugin_socket.display());
        let host_env = format!("MOP_HOST_SOCKET={}", host_socket.display());
        let id_env = format!("MOP_PLUGIN_ID={plugin_id}");
        let api_env = "MOP_API_VERSION=1".to_string();

        // DynamicUser=yes implies ProtectSystem=strict, so the plugin can only
        // write below the paths listed in ReadWritePaths=. Paths that do not
        // exist (yet) are prefixed with '-' so systemd ignores them instead of
        // refusing to start the unit. The socket directory (/run/mop/plugins)
        // must be writable as well: /run is read-only under ProtectSystem=strict.
        let socket_dir = plugin_socket
            .parent()
            .map(|p| p.to_string_lossy().to_string());
        let rw_paths: Vec<String> = read_write_paths
            .iter()
            .map(|p| {
                if std::path::Path::new(p).exists() {
                    p.clone()
                } else {
                    format!("-{p}")
                }
            })
            .chain(socket_dir.into_iter().map(|dir| {
                if std::path::Path::new(&dir).exists() {
                    dir
                } else {
                    format!("-{dir}")
                }
            }))
            .collect();
        let rw_path_refs: Vec<&str> = rw_paths.iter().map(String::as_str).collect();

        let desc = format!("mop plugin {plugin_id}");
        let sanitized_id = plugin_id
            .strip_prefix("mop.")
            .unwrap_or(plugin_id)
            .replace('.', "-");
        let user_name = format!("mop-plugin-{sanitized_id}");

        let mut properties: Vec<(&str, zbus::zvariant::Value)> = vec![
            ("Description", desc.as_str().into()),
            ("Type", "simple".into()),
            ("WorkingDirectory", working_dir_str.as_str().into()),
            (
                "Environment",
                vec![
                    socket_env.as_str(),
                    host_env.as_str(),
                    id_env.as_str(),
                    api_env.as_str(),
                ]
                .into(),
            ),
            (
                "ExecStart",
                vec![(
                    exec_str.as_str(),
                    vec![exec_str.as_str()],
                    false, // don't ignore failure
                )]
                .into(),
            ),
            ("DynamicUser", true.into()),
            ("User", user_name.as_str().into()),
            ("Restart", "no".into()),
        ];

        if !rw_path_refs.is_empty() {
            properties.push(("ReadWritePaths", rw_path_refs.clone().into()));
        }

        // Attach mop-ipc supplementary group if present in system
        if crate::ipc::get_group_gid(crate::ipc::MOP_IPC_GROUP).is_some() {
            properties.push((
                "SupplementaryGroups",
                vec![crate::ipc::MOP_IPC_GROUP].into(),
            ));
        }

        let job: zbus::zvariant::OwnedObjectPath = conn
            .call_method(
                Some("org.freedesktop.systemd1"),
                "/org/freedesktop/systemd1",
                Some("org.freedesktop.systemd1.Manager"),
                "StartTransientUnit",
                &(
                    &unit_name,
                    "replace",
                    properties,
                    Vec::<(&str, Vec<(&str, zbus::zvariant::Value)>)>::new(),
                ),
            )
            .await
            .map_err(|e| AppError::Internal(format!("D-Bus StartTransientUnit call failed: {e}")))?
            .body()
            .deserialize()
            .map_err(|e| AppError::Internal(format!("Failed to deserialize job path: {e}")))?;

        info!(
            "Started transient unit '{}' with job path '{}'",
            unit_name,
            job.as_str()
        );

        // Poll GetUnit / ActiveState / MainPID
        let mut main_pid = None;
        let start = std::time::Instant::now();
        let timeout = std::time::Duration::from_secs(20);
        let mut poll_interval = tokio::time::interval(std::time::Duration::from_millis(50));

        while start.elapsed() < timeout {
            poll_interval.tick().await;

            let unit_path_res: Result<zbus::zvariant::OwnedObjectPath, _> = conn
                .call_method(
                    Some("org.freedesktop.systemd1"),
                    "/org/freedesktop/systemd1",
                    Some("org.freedesktop.systemd1.Manager"),
                    "GetUnit",
                    &(&unit_name,),
                )
                .await
                .and_then(|r| r.body().deserialize());

            let Ok(unit_path) = unit_path_res else {
                continue;
            };

            // Check ActiveState
            if let Ok(reply) = conn
                .call_method(
                    Some("org.freedesktop.systemd1"),
                    unit_path.as_ref(),
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &("org.freedesktop.systemd1.Unit", "ActiveState"),
                )
                .await
            {
                if let Ok(val) = reply.body().deserialize::<zbus::zvariant::OwnedValue>() {
                    if String::try_from(val).is_ok_and(|state| state == "failed") {
                        let _: Result<zbus::zvariant::OwnedObjectPath, _> = conn
                            .call_method(
                                Some("org.freedesktop.systemd1"),
                                "/org/freedesktop/systemd1",
                                Some("org.freedesktop.systemd1.Manager"),
                                "StopUnit",
                                &(unit_name.as_str(), "replace"),
                            )
                            .await
                            .and_then(|r| r.body().deserialize());

                        return Err(AppError::Plugin(format!(
                            "Transient unit '{unit_name}' entered failed state"
                        )));
                    }
                }
            }

            // Check MainPID
            if let Ok(reply) = conn
                .call_method(
                    Some("org.freedesktop.systemd1"),
                    unit_path.as_ref(),
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &("org.freedesktop.systemd1.Service", "MainPID"),
                )
                .await
            {
                if let Ok(val) = reply.body().deserialize::<zbus::zvariant::OwnedValue>() {
                    if let Ok(pid) = u32::try_from(val) {
                        if pid > 0 {
                            info!("Retrieved MainPID {pid} for transient unit '{unit_name}'");
                            main_pid = Some(pid);
                            break;
                        }
                    }
                }
            }
        }

        let pid = match main_pid {
            Some(pid) => pid,
            None => {
                warn!(
                    "Timed out waiting for MainPID of transient unit '{unit_name}', stopping unit"
                );
                let _: Result<zbus::zvariant::OwnedObjectPath, _> = conn
                    .call_method(
                        Some("org.freedesktop.systemd1"),
                        "/org/freedesktop/systemd1",
                        Some("org.freedesktop.systemd1.Manager"),
                        "StopUnit",
                        &(unit_name.as_str(), "replace"),
                    )
                    .await
                    .and_then(|r| r.body().deserialize());

                return Err(AppError::Plugin(format!(
                    "Timed out waiting for MainPID of transient unit '{unit_name}'"
                )));
            }
        };

        Ok((unit_name, pid))
    }

    /// Stop a running plugin process or systemd transient unit
    pub async fn stop_plugin_process(&self, plugin_id: &str) -> Result<(), AppError> {
        let proc_mutex = {
            let mut procs = self.processes.write().await;
            procs.remove(plugin_id)
        };

        let Some(proc_mutex) = proc_mutex else {
            return Ok(());
        };

        let mut proc = proc_mutex.lock().await;

        // Unregister PID
        if let Some(pid) = proc.pid {
            self.unregister_plugin_pid(pid).await;
        }

        // Try graceful shutdown RPC
        let client = UnixRpcClient::new(&proc.socket_path);
        let _ = client.notify("shutdown", None).await;

        if proc.is_transient_unit {
            if let Some(unit_name) = &proc.unit_name {
                if let Ok(conn) = zbus::Connection::system().await {
                    let _: Result<zbus::zvariant::OwnedObjectPath, _> = conn
                        .call_method(
                            Some("org.freedesktop.systemd1"),
                            "/org/freedesktop/systemd1",
                            Some("org.freedesktop.systemd1.Manager"),
                            "StopUnit",
                            &(unit_name.as_str(), "replace"),
                        )
                        .await
                        .and_then(|r| r.body().deserialize());
                }
            }
        } else if let Some(mut child) = proc.child.take() {
            // Wait up to 3 seconds for process exit, then kill
            let wait_fut = async {
                let _ = child.wait().await;
            };
            if tokio::time::timeout(Duration::from_secs(3), wait_fut)
                .await
                .is_err()
            {
                warn!("Plugin '{plugin_id}' did not exit gracefully, killing");
                let _ = child.kill().await;
            }
        }

        // Remove socket file
        if proc.socket_path.exists() {
            let _ = std::fs::remove_file(&proc.socket_path);
        }

        Ok(())
    }

    /// Get an RPC client for an active plugin
    pub async fn get_rpc_client(&self, plugin_id: &str) -> Result<UnixRpcClient, AppError> {
        let procs = self.processes.read().await;
        let proc_mutex = procs
            .get(plugin_id)
            .ok_or_else(|| AppError::Plugin(format!("Plugin {plugin_id} is not running")))?;

        let proc = proc_mutex.lock().await;
        Ok(UnixRpcClient::new(&proc.socket_path))
    }

    async fn record_crash(&self, plugin_id: &str) -> usize {
        let mut history = self.crash_history.write().await;
        let deque = history.entry(plugin_id.to_string()).or_default();
        let now = Instant::now();
        deque.push_back(now);
        while let Some(front) = deque.front() {
            if now.duration_since(*front) > self.crash_window {
                deque.pop_front();
            } else {
                break;
            }
        }
        deque.len()
    }

    async fn auto_disable(&self, plugin_id: &str) {
        error!(
            "Plugin '{}' reached crash limit ({} crashes within {:?}), automatically disabling",
            plugin_id, self.crash_limit, self.crash_window
        );
        let _ = self
            .plugin_repo
            .update_state(plugin_id, PluginState::Disabled)
            .await;
        let _ = self.plugin_repo.set_enabled(plugin_id, false).await;
        let _ = self.stop_plugin_process(plugin_id).await;
    }

    /// Spawn a task to monitor the process for unexpected exits, handle backoff auto-restart, and enforce crash_limit (5 / 300s)
    fn spawn_process_monitor(&self, plugin_id: String, manifest: PluginManifest) {
        let supervisor = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(50)).await;

                let (is_running, exit_status) = {
                    let procs = supervisor.processes.read().await;
                    let Some(proc_mutex) = procs.get(&plugin_id) else {
                        break; // Process removed or stopped intentionally
                    };
                    let mut proc = proc_mutex.lock().await;
                    if let Some(child) = proc.child.as_mut() {
                        match child.try_wait() {
                            Ok(Some(status)) => (false, Some(status)),
                            Ok(None) => (true, None),
                            Err(_) => (false, None),
                        }
                    } else if proc.is_transient_unit {
                        let is_alive = if let Some(pid) = proc.pid {
                            #[cfg(unix)]
                            {
                                let res = unsafe { libc::kill(pid as i32, 0) };
                                if res == 0 {
                                    true
                                } else {
                                    let err = std::io::Error::last_os_error();
                                    err.raw_os_error() == Some(libc::EPERM)
                                }
                            }
                            #[cfg(not(unix))]
                            {
                                true
                            }
                        } else {
                            false
                        };
                        (is_alive, None)
                    } else {
                        break;
                    }
                };

                if !is_running {
                    warn!(
                        "Plugin '{}' process exited unexpectedly with status: {:?}",
                        plugin_id, exit_status
                    );

                    // Clean up dead child, PID, and transient unit
                    {
                        let procs = supervisor.processes.read().await;
                        if let Some(proc_mutex) = procs.get(&plugin_id) {
                            let mut proc = proc_mutex.lock().await;
                            let _ = proc.child.take();
                            if let Some(pid) = proc.pid.take() {
                                supervisor.unregister_plugin_pid(pid).await;
                            }
                            if proc.is_transient_unit {
                                if let Some(unit_name) = &proc.unit_name {
                                    if let Ok(conn) = zbus::Connection::system().await {
                                        let _: Result<zbus::zvariant::OwnedObjectPath, _> = conn
                                            .call_method(
                                                Some("org.freedesktop.systemd1"),
                                                "/org/freedesktop/systemd1",
                                                Some("org.freedesktop.systemd1.Manager"),
                                                "StopUnit",
                                                &(unit_name.as_str(), "replace"),
                                            )
                                            .await
                                            .and_then(|r| r.body().deserialize());
                                    }
                                }
                            }
                        }
                    }

                    let crash_count = supervisor.record_crash(&plugin_id).await;
                    info!(
                        "Plugin '{}' crash count in window: {} / {}",
                        plugin_id, crash_count, supervisor.crash_limit
                    );

                    if crash_count >= supervisor.crash_limit {
                        supervisor.auto_disable(&plugin_id).await;
                        break;
                    }

                    let _ = supervisor
                        .plugin_repo
                        .update_state(&plugin_id, PluginState::Degraded)
                        .await;

                    // Check if plugin is still enabled before backoff restart
                    let is_enabled = supervisor
                        .plugin_repo
                        .find_by_id(&plugin_id)
                        .await
                        .ok()
                        .flatten()
                        .map(|p| p.enabled)
                        .unwrap_or(false);

                    if !is_enabled {
                        break;
                    }

                    // Backoff before restarting
                    let backoff_ms = std::cmp::min(crash_count as u64 * 50, 500);
                    tokio::time::sleep(Duration::from_millis(backoff_ms)).await;

                    // Check enabled again after backoff
                    let is_enabled = supervisor
                        .plugin_repo
                        .find_by_id(&plugin_id)
                        .await
                        .ok()
                        .flatten()
                        .map(|p| p.enabled)
                        .unwrap_or(false);

                    if !is_enabled {
                        break;
                    }

                    // Attempt restart
                    if let Err(e) = supervisor.start_plugin_process(&plugin_id, &manifest).await {
                        warn!("Failed to restart plugin '{}': {e}", plugin_id);
                        let fail_count = supervisor.record_crash(&plugin_id).await;
                        if fail_count >= supervisor.crash_limit {
                            supervisor.auto_disable(&plugin_id).await;
                            break;
                        }
                    } else {
                        // Successfully started new process; a new monitor was spawned
                        break;
                    }
                }
            }
        });
    }

    /// Aggregate read-only `status` probes for the plugin list endpoint.
    ///
    /// Reads are served from a short-TTL cache, each live probe is bounded by
    /// a per-plugin RPC timeout and global semaphore, and this aggregation
    /// never consumes the HTTP action rate limiter (it performs no state
    /// changing calls).
    pub async fn runtime_statuses_for(
        &self,
        plugins: &[PluginRecord],
    ) -> HashMap<String, RuntimeStatusProbe> {
        let mut probes = HashMap::new();
        let mut to_fetch: Vec<(String, PathBuf)> = Vec::new();

        {
            let cache = self.status_cache.read().await;
            for plugin in plugins {
                if !plugin.enabled {
                    continue;
                }
                if let Some(cached) = cache.get(&plugin.id) {
                    if cached.fetched_at.elapsed() < STATUS_CACHE_TTL {
                        probes.insert(plugin.id.clone(), cached.probe.clone());
                        continue;
                    }
                }
                let socket = self.plugin_socket_path(&plugin.id);
                if socket.exists() {
                    to_fetch.push((plugin.id.clone(), socket));
                } else {
                    probes.insert(
                        plugin.id.clone(),
                        RuntimeStatusProbe {
                            status: None,
                            error: Some(format!(
                                "status unavailable: plugin '{}' is not running",
                                plugin.id
                            )),
                        },
                    );
                }
            }
        }

        for (plugin_id, socket) in to_fetch {
            let probe = self.probe_runtime_status(&plugin_id, &socket).await;
            {
                let mut cache = self.status_cache.write().await;
                cache.insert(
                    plugin_id.clone(),
                    CachedRuntimeStatus {
                        fetched_at: Instant::now(),
                        probe: probe.clone(),
                    },
                );
            }
            probes.insert(plugin_id, probe);
        }

        probes
    }

    async fn probe_runtime_status(&self, plugin_id: &str, socket: &Path) -> RuntimeStatusProbe {
        // Bounded concurrency across plugins and concurrent list requests.
        let _permit = match self.status_attempt_limit.clone().acquire_owned().await {
            Ok(permit) => permit,
            Err(_) => {
                return RuntimeStatusProbe {
                    status: None,
                    error: Some(format!(
                        "status unavailable: semaphore closed for plugin '{plugin_id}'"
                    )),
                }
            }
        };

        let client = UnixRpcClient::with_timeout(socket, STATUS_RPC_TIMEOUT);
        let request = RpcRequest::new(serde_json::json!("host-status"), "status", None);
        match client.call_raw(request).await {
            Ok(response) => {
                if let Some(err) = response.error {
                    if err.code == RpcError::METHOD_NOT_FOUND {
                        RuntimeStatusProbe {
                            status: None,
                            error: Some(format!(
                                "status unsupported: plugin '{plugin_id}' does not implement the 'status' RPC method"
                            )),
                        }
                    } else {
                        RuntimeStatusProbe {
                            status: None,
                            error: Some(format!(
                                "status unavailable: 'status' RPC failed for plugin '{plugin_id}': {}",
                                err.message
                            )),
                        }
                    }
                } else {
                    match response.result {
                        Some(result) if !result.is_null() => match serde_json::from_value::<PluginStatus>(result) {
                            Ok(status) => RuntimeStatusProbe {
                                status: Some(status),
                                error: None,
                            },
                            Err(e) => RuntimeStatusProbe {
                                status: None,
                                error: Some(format!(
                                    "status unavailable: malformed 'status' payload from plugin '{plugin_id}': {e}"
                                )),
                            },
                        },
                        _ => RuntimeStatusProbe {
                            status: None,
                            error: Some(format!(
                                "status unavailable: empty 'status' payload from plugin '{plugin_id}'"
                            )),
                        },
                    }
                }
            }
            Err(e) => RuntimeStatusProbe {
                status: None,
                error: Some(format!(
                    "status unavailable: could not reach plugin '{plugin_id}': {e}"
                )),
            },
        }
    }

    fn find_plugin_base_dir(&self, plugin_id: &str, version: &str) -> Result<PathBuf, AppError> {
        let candidate_versioned = self.plugins_dir.join(plugin_id).join(version);
        if candidate_versioned.exists() {
            return Ok(candidate_versioned);
        }
        let candidate_flat = self.plugins_dir.join(plugin_id);
        if candidate_flat.exists() {
            return Ok(candidate_flat);
        }
        Err(AppError::NotFound(format!(
            "Plugin directory for {plugin_id} not found in {}",
            self.plugins_dir.display()
        )))
    }
}

/// Collect absolute directory paths from applied settings whose keys control
/// filesystem locations (`*_dir` and `*_dirs`). Only these keys are inspected,
/// so unrelated string settings can never widen the transient unit sandbox.
fn collect_settings_write_paths(
    settings: &HashMap<String, serde_json::Value>,
    out: &mut Vec<String>,
) {
    for (key, value) in settings {
        if !(key.ends_with("_dir") || key.ends_with("_dirs")) {
            continue;
        }
        match value {
            serde_json::Value::String(path) => push_abs_dir(path, out),
            serde_json::Value::Array(items) => {
                for item in items {
                    if let serde_json::Value::String(path) = item {
                        push_abs_dir(path, out);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Push `path` if it is an absolute, single path without whitespace, quotes,
/// backslashes, or control characters. `ReadWritePaths=` is a whitespace
/// separated list, so such paths would otherwise be split into extra entries.
fn push_abs_dir(path: &str, out: &mut Vec<String>) {
    let trimmed = path.trim();
    let safe = trimmed.starts_with('/')
        && !trimmed
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\\'));
    if safe {
        out.push(trimmed.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(pairs: &[(&str, serde_json::Value)]) -> HashMap<String, serde_json::Value> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    #[test]
    fn collects_only_directory_keys_with_absolute_paths() {
        let s = settings(&[
            (
                "watch_dirs",
                serde_json::json!(["/data/in", "relative/dir", "/data/two"]),
            ),
            ("output_dir", serde_json::json!("/data/out")),
            ("publish_dir", serde_json::Value::Null),
            ("ffmpeg_path", serde_json::json!("/usr/bin/ffmpeg")),
            ("series_subdir", serde_json::json!(true)),
        ]);
        let mut out = Vec::new();
        collect_settings_write_paths(&s, &mut out);
        out.sort();
        assert_eq!(out, vec!["/data/in", "/data/out", "/data/two"]);
    }

    #[test]
    fn ignores_non_directory_keys_and_non_string_values() {
        let s = settings(&[
            ("workers", serde_json::json!(4)),
            ("preset", serde_json::json!("/not/a/dir")),
            ("work_dir", serde_json::json!([1, true])),
        ]);
        let mut out = Vec::new();
        collect_settings_write_paths(&s, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn rejects_paths_that_would_split_read_write_paths() {
        let s = settings(&[
            ("output_dir", serde_json::json!("/data/with space")),
            ("work_dir", serde_json::json!("/data/with\"quote")),
            ("unknown_dir", serde_json::json!("/data/with\\backslash")),
            ("publish_dir", serde_json::json!("  /data/ok  ")),
        ]);
        let mut out = Vec::new();
        collect_settings_write_paths(&s, &mut out);
        assert_eq!(out, vec!["/data/ok"]);
    }
}
