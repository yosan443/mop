use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use chrono::{SecondsFormat, Utc};
use librqbit::{Magnet, Session};
use mop_plugin_sdk::{
    DescribeResult, InitializeParams, RpcError, RpcRequest, RpcResponse, RuntimeStatus,
};
use serde::Serialize;
use tokio::sync::{Mutex as AsyncMutex, RwLock};
use tracing::{info, warn};
use url::Url;

use crate::config::{managed_root, TorrentConfig};
use crate::doctor;
use crate::fetch;
use crate::handoff::{self, HandoffTracker};
use crate::manager::{self, AddSource, TorrentError, MAX_TORRENT_FILE_BYTES};

const MAX_PENDING_ADDITIONS: usize = 10;
const MAX_ADDITION_RECORDS: usize = 50;

#[derive(Debug, Clone, Serialize)]
pub struct AddRecord {
    pub id: String,
    pub source: String,
    pub status: String,
    pub name: Option<String>,
    pub info_hash: Option<String>,
    pub trackers: Vec<String>,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone)]
pub struct PluginState {
    pub plugin_id: String,
    pub allowed_root: PathBuf,
    pub config: Arc<RwLock<TorrentConfig>>,
    pub session: Arc<AsyncMutex<Option<Arc<Session>>>>,
    pub init_error: Arc<Mutex<Option<String>>>,
    pub additions: Arc<Mutex<Vec<AddRecord>>>,
    pub handoffs: HandoffTracker,
    pub handoff_monitor_started: Arc<AtomicBool>,
    pub runtime: Arc<RuntimeStatus>,
}

impl PluginState {
    pub fn new(plugin_id: String) -> Self {
        Self::new_with_root(plugin_id, managed_root())
    }

    pub fn new_with_root(plugin_id: String, allowed_root: PathBuf) -> Self {
        PluginState {
            plugin_id,
            allowed_root,
            config: Arc::new(RwLock::new(TorrentConfig::default())),
            session: Arc::new(AsyncMutex::new(None)),
            init_error: Arc::new(Mutex::new(None)),
            additions: Arc::new(Mutex::new(Vec::new())),
            handoffs: HandoffTracker::default(),
            handoff_monitor_started: Arc::new(AtomicBool::new(false)),
            runtime: Arc::new(RuntimeStatus::new()),
        }
    }
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// Remove credentials and query values from tracker URLs before returning
/// them over RPC or displaying them in the UI.
pub fn redact_tracker_url(raw: &str) -> String {
    let Ok(mut url) = Url::parse(raw.trim()) else {
        return "<invalid tracker URL>".to_string();
    };
    let _ = url.set_username("");
    let _ = url.set_password(None);
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(key, _)| (key.into_owned(), "redacted".to_string()))
        .collect();
    if !pairs.is_empty() {
        url.query_pairs_mut().clear().extend_pairs(pairs);
    }
    url.to_string()
}

fn redact_trackers(trackers: &[String]) -> Vec<String> {
    let mut out: Vec<String> = trackers.iter().map(|t| redact_tracker_url(t)).collect();
    out.sort();
    out.dedup();
    out
}

pub async fn handle_rpc_request(req: RpcRequest, state: &PluginState) -> RpcResponse {
    match req.method.as_str() {
        "initialize" => handle_initialize(req, state).await,
        "describe" => handle_describe(req),
        "doctor" => handle_doctor(req, state).await,
        "config.schema" => handle_config_schema(req),
        "config.validate" => handle_config_validate(req, state),
        "config.apply" => handle_config_apply(req, state).await,
        "status" => handle_status(req, state),
        "torrents.list" => handle_torrents_list(req, state).await,
        "torrents.add" => handle_torrents_add(req, state),
        "torrents.additions" => handle_torrents_additions(req, state),
        "torrents.dismiss" => handle_torrents_dismiss(req, state),
        "torrents.diagnostics" => handle_torrents_diagnostics(req, state).await,
        "torrents.pause" => handle_torrents_action(req, state, TorrentAction::Pause).await,
        "torrents.resume" => handle_torrents_action(req, state, TorrentAction::Resume).await,
        "torrents.remove" => handle_torrents_action(req, state, TorrentAction::Remove).await,
        "shutdown" => handle_shutdown(req, state).await,
        _ => RpcResponse::error(
            req.id,
            RpcError::method_not_found(format!("Unknown method '{}'", req.method)),
        ),
    }
}

fn handle_status(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let status = state.runtime.snapshot();
    RpcResponse::success(
        req.id,
        serde_json::to_value(&status).unwrap_or(serde_json::json!({})),
    )
}

async fn ensure_session(
    state: &PluginState,
) -> Result<(Arc<Session>, TorrentConfig), TorrentError> {
    let cfg = {
        let guard = state.config.read().await;
        (*guard).clone()
    };
    let mut guard = state.session.lock().await;
    if let Some(session) = guard.as_ref() {
        return Ok((session.clone(), cfg));
    }
    match manager::create_session(&cfg, &state.allowed_root).await {
        Ok(session) => {
            *guard = Some(session.clone());
            drop(guard);
            *state.init_error.lock().unwrap_or_else(|p| p.into_inner()) = None;
            ensure_handoff_monitor(state);
            Ok((session, cfg))
        }
        Err(e) => {
            *state.init_error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.to_string());
            Err(e)
        }
    }
}

fn ensure_handoff_monitor(state: &PluginState) {
    if state.handoff_monitor_started.swap(true, Ordering::SeqCst) {
        return;
    }
    let config = Arc::downgrade(&state.config);
    let session = Arc::downgrade(&state.session);
    let handoffs = state.handoffs.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let Some(config) = config.upgrade() else {
                break;
            };
            let Some(session) = session.upgrade() else {
                break;
            };
            let cfg = config.read().await.clone();
            if cfg.completed_dir.is_none() {
                continue;
            }
            let active = session.lock().await.clone();
            let Some(active) = active else {
                continue;
            };
            let handoffs = handoffs.clone();
            let _ = tokio::task::spawn_blocking(move || {
                handoff::handoff_completed_torrents(&active, &cfg, &handoffs);
            })
            .await;
        }
    });
}

async fn handle_initialize(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let mut parsed_config = TorrentConfig::default();

    if let Some(params) = req.params {
        if let Ok(init_params) = serde_json::from_value::<InitializeParams>(params) {
            if let Some(obj) = init_params.settings.as_object() {
                if !obj.is_empty() {
                    match serde_json::from_value::<TorrentConfig>(init_params.settings.clone()) {
                        Ok(cfg) => match cfg.validate_layout_in_root(&state.allowed_root) {
                            Ok(()) => parsed_config = cfg,
                            Err(e) => {
                                warn!("Invalid torrent config in initialize: {e}. Using default.");
                            }
                        },
                        Err(e) => {
                            warn!(
                                "Failed to deserialize settings in initialize: {e}. Using default."
                            );
                        }
                    }
                }
            }
        }
    }

    info!(
        "Initializing {} with download_dir={} state_dir={} listen_port={} utp={}",
        state.plugin_id,
        parsed_config.download_dir.display(),
        parsed_config.state_dir.display(),
        parsed_config.listen_port,
        parsed_config.enable_utp
    );
    {
        let mut guard = state.config.write().await;
        *guard = parsed_config;
    }

    if let Err(e) = ensure_session(state).await {
        warn!("Failed to initialize librqbit session: {e}");
    }

    RpcResponse::success(req.id, serde_json::json!({ "status": "ok" }))
}

fn handle_describe(req: RpcRequest) -> RpcResponse {
    let desc = DescribeResult {
        jobs: Vec::new(),
        ui_meta: Some(serde_json::json!({
            "entry": "ui/index.js",
            "element": "mop-plugin-torrent",
        })),
    };
    RpcResponse::success(
        req.id,
        serde_json::to_value(desc).unwrap_or(serde_json::json!({})),
    )
}

async fn handle_doctor(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let cfg = {
        let guard = state.config.read().await;
        (*guard).clone()
    };
    let session_ready = state.session.lock().await.is_some();
    let init_error = state
        .init_error
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    let doc = doctor::doctor(&cfg, &state.allowed_root, session_ready, init_error);
    RpcResponse::success(
        req.id,
        serde_json::to_value(doc).unwrap_or(serde_json::json!({})),
    )
}

fn handle_config_schema(req: RpcRequest) -> RpcResponse {
    RpcResponse::success(req.id, TorrentConfig::json_schema())
}

fn handle_config_validate(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let params = match req.params {
        Some(p) => p,
        None => {
            return RpcResponse::error(req.id, RpcError::invalid_params("Missing params"));
        }
    };
    let cfg: TorrentConfig = match serde_json::from_value(params) {
        Ok(c) => c,
        Err(e) => {
            return RpcResponse::success(
                req.id,
                serde_json::json!({
                    "valid": false,
                    "errors": [format!("Schema validation error: {e}")]
                }),
            );
        }
    };
    match cfg.validate_layout_in_root(&state.allowed_root) {
        Ok(()) => RpcResponse::success(req.id, serde_json::json!({ "valid": true, "errors": [] })),
        Err(e) => RpcResponse::success(
            req.id,
            serde_json::json!({
                "valid": false,
                "message": e,
                "errors": [e]
            }),
        ),
    }
}

async fn handle_config_apply(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let params = match req.params {
        Some(p) => p,
        None => {
            return RpcResponse::error(req.id, RpcError::invalid_params("Missing params"));
        }
    };
    let cfg: TorrentConfig = match serde_json::from_value(params) {
        Ok(c) => c,
        Err(e) => {
            return RpcResponse::error(
                req.id,
                RpcError::invalid_params(format!("Invalid config parameters: {e}")),
            );
        }
    };
    if let Err(e) = cfg.validate_layout_in_root(&state.allowed_root) {
        return RpcResponse::error(
            req.id,
            RpcError::invalid_params(format!("Layout validation failed: {e}")),
        );
    }
    {
        let mut guard = state.config.write().await;
        *guard = cfg;
    }
    RpcResponse::success(req.id, serde_json::json!({ "status": "ok" }))
}

async fn handle_torrents_list(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let (session, _) = match ensure_session(state).await {
        Ok(v) => v,
        Err(e) => return RpcResponse::error(req.id, to_rpc_error(e)),
    };
    let torrents = manager::list_torrents(&session);
    RpcResponse::success(req.id, serde_json::json!({ "torrents": torrents }))
}

fn validate_upload_base64(raw: &str) -> Result<Vec<u8>, String> {
    let payload = match raw.split_once(";base64,") {
        Some((meta, encoded)) if meta.starts_with("data:") => encoded,
        _ => raw,
    }
    .trim();
    if payload.is_empty() {
        return Err("torrent_file cannot be empty".to_string());
    }
    let max_encoded = MAX_TORRENT_FILE_BYTES.div_ceil(3) * 4;
    if payload.len() > max_encoded {
        return Err(format!(
            "torrent_file exceeds maximum size of {MAX_TORRENT_FILE_BYTES} bytes"
        ));
    }
    base64::engine::general_purpose::STANDARD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(payload))
        .map_err(|e| format!("torrent_file is not valid base64: {e}"))
}

fn validate_torrent_url_syntax(raw: &str) -> Result<(), String> {
    let url = Url::parse(raw).map_err(|e| format!("invalid torrent URL: {e}"))?;
    match url.scheme() {
        "http" | "https" => {}
        other => return Err(format!("unsupported torrent URL scheme '{other}'")),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("torrent URL credentials are not allowed".to_string());
    }
    if url.host_str().is_none() {
        return Err("torrent URL has no host".to_string());
    }
    Ok(())
}

fn update_addition<F>(state: &PluginState, id: &str, update: F)
where
    F: FnOnce(&mut AddRecord),
{
    let mut guard = state.additions.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(record) = guard.iter_mut().find(|r| r.id == id) {
        update(record);
        record.updated_at = now_rfc3339();
    }
}

fn handle_torrents_additions(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let mut guard = state.additions.lock().unwrap_or_else(|p| p.into_inner());
    guard.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    RpcResponse::success(req.id, serde_json::json!({ "items": *guard }))
}

fn handle_torrents_dismiss(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let params = req.params.clone().unwrap_or(serde_json::json!({}));
    let Some(id) = params.get("id").and_then(|v| v.as_str()) else {
        return RpcResponse::error(req.id, RpcError::invalid_params("Missing 'id'"));
    };
    let mut guard = state.additions.lock().unwrap_or_else(|p| p.into_inner());
    let Some(index) = guard.iter().position(|r| r.id == id) else {
        return RpcResponse::error(req.id, RpcError::invalid_params("Unknown add id"));
    };
    if matches!(guard[index].status.as_str(), "pending" | "adding") {
        return RpcResponse::error(
            req.id,
            RpcError::invalid_params("Cannot dismiss an add that is still in progress"),
        );
    }
    guard.remove(index);
    RpcResponse::success(req.id, serde_json::json!({ "status": "ok" }))
}

fn handle_torrents_add(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let params = req.params.clone().unwrap_or(serde_json::json!({}));
    let magnet = params
        .get("magnet")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let torrent_url = params
        .get("torrent_url")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let torrent_file = params
        .get("torrent_file")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty());

    let provided = usize::from(magnet.is_some())
        + usize::from(torrent_url.is_some())
        + usize::from(torrent_file.is_some());
    if provided == 0 {
        return RpcResponse::error(
            req.id,
            RpcError::invalid_params(
                "Missing 'magnet', 'torrent_url', or 'torrent_file'".to_string(),
            ),
        );
    }
    if provided > 1 {
        return RpcResponse::error(
            req.id,
            RpcError::invalid_params(
                "specify exactly one of 'magnet', 'torrent_url', or 'torrent_file'".to_string(),
            ),
        );
    }

    let (source_kind, initial_name, initial_trackers, source) = if let Some(magnet) = magnet {
        if let Err(e) = manager::validate_magnet(&magnet) {
            return RpcResponse::error(req.id, to_rpc_error(e));
        }
        let trackers = Magnet::parse(&magnet)
            .map(|m| redact_trackers(&m.trackers))
            .unwrap_or_default();
        let name = Magnet::parse(&magnet).ok().and_then(|m| m.name);
        ("magnet", name, trackers, AddSource::Magnet(magnet))
    } else if let Some(url) = torrent_url {
        if let Err(e) = validate_torrent_url_syntax(&url) {
            return RpcResponse::error(req.id, RpcError::invalid_params(e));
        }
        ("torrent_url", None, Vec::new(), AddSource::TorrentUrl(url))
    } else {
        let raw = torrent_file.unwrap_or_default();
        let bytes = match validate_upload_base64(raw) {
            Ok(b) => b,
            Err(e) => return RpcResponse::error(req.id, RpcError::invalid_params(e)),
        };
        let summary = match manager::validate_torrent_bytes(&bytes) {
            Ok(s) => s,
            Err(e) => return RpcResponse::error(req.id, to_rpc_error(e)),
        };
        (
            "torrent_file",
            summary.name,
            redact_trackers(&summary.trackers),
            AddSource::TorrentBytes(bytes),
        )
    };

    let add_id = ulid::Ulid::new().to_string();
    {
        let mut guard = state.additions.lock().unwrap_or_else(|p| p.into_inner());
        let in_progress = guard
            .iter()
            .filter(|r| matches!(r.status.as_str(), "pending" | "adding"))
            .count();
        if in_progress >= MAX_PENDING_ADDITIONS {
            return RpcResponse::error(
                req.id,
                RpcError::invalid_params("too many torrent additions are already in progress"),
            );
        }
        let now = now_rfc3339();
        guard.push(AddRecord {
            id: add_id.clone(),
            source: source_kind.to_string(),
            status: "pending".to_string(),
            name: initial_name,
            info_hash: None,
            trackers: initial_trackers,
            error: None,
            created_at: now.clone(),
            updated_at: now,
        });
        // Keep the newest records bounded.
        guard.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        guard.truncate(MAX_ADDITION_RECORDS);
    }

    let state_clone = state.clone();
    let id_for_task = add_id.clone();
    tokio::spawn(async move {
        update_addition(&state_clone, &id_for_task, |r| {
            r.status = "adding".to_string();
        });
        let result = process_add(&state_clone, &id_for_task, source).await;
        match result {
            Ok(added) => {
                update_addition(&state_clone, &id_for_task, |r| {
                    r.status = "added".to_string();
                    r.info_hash = Some(added.info_hash);
                    if added.name.is_some() {
                        r.name = added.name;
                    }
                });
                state_clone.runtime.record_success();
                state_clone.runtime.record_event();
            }
            Err(e) => {
                update_addition(&state_clone, &id_for_task, |r| {
                    r.status = "failed".to_string();
                    r.error = Some(e.to_string());
                });
            }
        }
    });

    RpcResponse::success(
        req.id,
        serde_json::json!({
            "queued": true,
            "add_id": add_id,
        }),
    )
}

async fn process_add(
    state: &PluginState,
    add_id: &str,
    source: AddSource,
) -> Result<manager::AddedTorrent, TorrentError> {
    let source = match source {
        AddSource::Magnet(magnet) => AddSource::Magnet(magnet),
        AddSource::TorrentBytes(bytes) => AddSource::TorrentBytes(bytes),
        AddSource::TorrentUrl(url) => {
            let allow_private = {
                let guard = state.config.read().await;
                guard.allow_private_networks
            };
            let bytes = fetch::fetch_torrent_bytes(&url, allow_private).await?;
            let summary = manager::validate_torrent_bytes(&bytes)?;
            update_addition(state, add_id, |r| {
                if summary.name.is_some() {
                    r.name = summary.name.clone();
                }
                r.trackers = redact_trackers(&summary.trackers);
            });
            AddSource::TorrentBytes(bytes)
        }
    };
    let (session, _) = ensure_session(state).await?;
    manager::add_torrent(&session, source).await
}

async fn handle_torrents_diagnostics(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let params = req.params.clone().unwrap_or(serde_json::json!({}));
    let cfg = {
        let guard = state.config.read().await;
        (*guard).clone()
    };
    let session_ready = state.session.lock().await.is_some();
    let mut payload = serde_json::json!({
        "session_ready": session_ready,
        "listen_port": cfg.listen_port,
        "enable_dht": cfg.enable_dht,
        "enable_utp": cfg.enable_utp,
        "allow_private_networks": cfg.allow_private_networks,
        "download_dir": cfg.download_dir.to_string_lossy(),
        "state_dir": cfg.state_dir.to_string_lossy(),
        "completed_dir": cfg.completed_dir.as_ref().map(|p| p.to_string_lossy().into_owned()),
    });

    if params.get("id").is_some() {
        let id = match manager::parse_torrent_id(params.get("id")) {
            Ok(id) => id,
            Err(e) => return RpcResponse::error(req.id, to_rpc_error(e)),
        };
        let (session, _) = match ensure_session(state).await {
            Ok(v) => v,
            Err(e) => return RpcResponse::error(req.id, to_rpc_error(e)),
        };
        match manager::torrent_diagnostics(&session, id) {
            Ok(diag) => {
                let info_hash = diag.info_hash.clone();
                let trackers: Vec<String> = {
                    let guard = state.additions.lock().unwrap_or_else(|p| p.into_inner());
                    guard
                        .iter()
                        .find(|r| r.info_hash.as_deref() == Some(info_hash.as_str()))
                        .map(|r| r.trackers.clone())
                        .unwrap_or_default()
                };
                let mut value =
                    serde_json::to_value(&diag).unwrap_or_else(|_| serde_json::json!({}));
                if let Some(obj) = value.as_object_mut() {
                    obj.insert("trackers".to_string(), serde_json::json!(trackers));
                }
                payload["torrent"] = value;
            }
            Err(e) => return RpcResponse::error(req.id, to_rpc_error(e)),
        }
    }

    RpcResponse::success(req.id, payload)
}

enum TorrentAction {
    Pause,
    Resume,
    Remove,
}

async fn handle_torrents_action(
    req: RpcRequest,
    state: &PluginState,
    action: TorrentAction,
) -> RpcResponse {
    let params = req.params.clone().unwrap_or(serde_json::json!({}));
    let id = match manager::parse_torrent_id(params.get("id")) {
        Ok(id) => id,
        Err(e) => return RpcResponse::error(req.id, to_rpc_error(e)),
    };
    let (session, cfg) = match ensure_session(state).await {
        Ok(v) => v,
        Err(e) => return RpcResponse::error(req.id, to_rpc_error(e)),
    };
    let removed_info_hash = (matches!(action, TorrentAction::Remove))
        .then(|| session.get(id))
        .flatten()
        .map(|handle| handle.shared().info_hash.as_string());
    let result = match action {
        TorrentAction::Pause => manager::pause_torrent(&session, id).await,
        TorrentAction::Resume => manager::resume_torrent(&session, id).await,
        TorrentAction::Remove => {
            let delete_files = params
                .get("delete_files")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            manager::remove_torrent(&session, &cfg, &state.allowed_root, id, delete_files).await
        }
    };
    match result {
        Ok(()) => {
            if matches!(action, TorrentAction::Remove) {
                if let Some(hash) = removed_info_hash {
                    state.handoffs.reset_torrent(&hash);
                }
                state.runtime.record_event();
            }
            RpcResponse::success(req.id, serde_json::json!({ "status": "ok" }))
        }
        Err(e) => RpcResponse::error(req.id, to_rpc_error(e)),
    }
}

async fn handle_shutdown(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let session = {
        let mut guard = state.session.lock().await;
        guard.take()
    };
    if let Some(session) = session {
        session.stop().await;
    }
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        std::process::exit(0);
    });
    RpcResponse::success(req.id, serde_json::json!({ "status": "ok" }))
}

fn to_rpc_error(err: TorrentError) -> RpcError {
    match err {
        TorrentError::InvalidParams(msg)
        | TorrentError::Config(msg)
        | TorrentError::InvalidTorrentFile(msg) => RpcError::invalid_params(msg),
        other => RpcError::internal_error(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    fn temp_state() -> (PluginState, tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("torrents");
        fs::create_dir_all(root.join("output")).unwrap();
        fs::create_dir_all(root.join("state")).unwrap();
        let state = PluginState::new_with_root("mop.torrent".to_string(), root.clone());
        (state, tmp, root)
    }

    fn test_settings(root: &Path) -> serde_json::Value {
        serde_json::json!({
            "download_dir": root.join("output").to_string_lossy(),
            "state_dir": root.join("state").to_string_lossy(),
            "listen_port": 0,
            "enable_dht": false,
            "enable_utp": true,
            "allow_private_networks": true
        })
    }

    async fn stop_state(state: &PluginState) {
        let session = state.session.lock().await.take();
        if let Some(session) = session {
            session.stop().await;
        }
    }

    #[test]
    fn test_config_validate_rejects_missing_or_protected() {
        let (state, _tmp, root) = temp_state();
        for bad in ["/etc/passwd", "/etc", "/home", "relative"] {
            let bad_res = handle_config_validate(
                RpcRequest::new(
                    1,
                    "config.validate",
                    Some(serde_json::json!({ "download_dir": bad })),
                ),
                &state,
            );
            let json = serde_json::to_value(bad_res.result.unwrap()).unwrap();
            assert_eq!(json["valid"], false, "accepted {bad}");
        }
        let missing = root.join("missing-download");
        let res = handle_config_validate(
            RpcRequest::new(
                2,
                "config.validate",
                Some(serde_json::json!({
                    "download_dir": missing.to_string_lossy(),
                    "state_dir": root.join("state").to_string_lossy(),
                })),
            ),
            &state,
        );
        let json = serde_json::to_value(res.result.unwrap()).unwrap();
        assert_eq!(json["valid"], false);
        assert!(!missing.exists());

        let external = root.parent().unwrap().join("external-media");
        fs::create_dir(&external).unwrap();
        let res = handle_config_validate(
            RpcRequest::new(
                3,
                "config.validate",
                Some(serde_json::json!({
                    "download_dir": external.to_string_lossy(),
                    "state_dir": root.join("state").to_string_lossy(),
                })),
            ),
            &state,
        );
        let json = serde_json::to_value(res.result.unwrap()).unwrap();
        assert_eq!(json["valid"], true);
    }

    #[tokio::test]
    async fn test_initialize_list_and_validation_errors() {
        let (state, _tmp, root) = temp_state();
        let init = handle_rpc_request(
            RpcRequest::new(
                1,
                "initialize",
                Some(serde_json::json!({
                    "capabilities": {},
                    "settings": test_settings(&root),
                    "api_version": "1"
                })),
            ),
            &state,
        )
        .await;
        assert!(init.error.is_none());
        assert!(state.session.lock().await.is_some());

        let list = handle_rpc_request(RpcRequest::new(2, "torrents.list", None), &state).await;
        let list_json = serde_json::to_value(list.result.unwrap()).unwrap();
        assert_eq!(list_json["torrents"].as_array().unwrap().len(), 0);

        let both = handle_rpc_request(
            RpcRequest::new(
                3,
                "torrents.add",
                Some(serde_json::json!({
                    "magnet": "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
                    "torrent_url": "https://example.com/a.torrent"
                })),
            ),
            &state,
        )
        .await;
        assert!(both.error.is_some());

        let bad_magnet = handle_rpc_request(
            RpcRequest::new(
                4,
                "torrents.add",
                Some(serde_json::json!({ "magnet": "http://example.com/a.torrent" })),
            ),
            &state,
        )
        .await;
        assert!(bad_magnet.error.is_some());
        assert!(bad_magnet
            .error
            .unwrap()
            .message
            .contains("must start with 'magnet:'"));

        let bad_file = handle_rpc_request(
            RpcRequest::new(
                5,
                "torrents.add",
                Some(serde_json::json!({
                    "torrent_file": base64::engine::general_purpose::STANDARD.encode(b"not a torrent")
                })),
            ),
            &state,
        )
        .await;
        assert!(bad_file.error.is_some());
        assert!(bad_file
            .error
            .unwrap()
            .message
            .contains("not a valid .torrent file"));

        let unknown = handle_rpc_request(
            RpcRequest::new(6, "torrents.pause", Some(serde_json::json!({ "id": 999 }))),
            &state,
        )
        .await;
        assert!(unknown.error.is_some());

        let diagnostics =
            handle_rpc_request(RpcRequest::new(7, "torrents.diagnostics", None), &state).await;
        let diag_json = serde_json::to_value(diagnostics.result.unwrap()).unwrap();
        assert_eq!(diag_json["enable_utp"], true);
        assert_eq!(diag_json["session_ready"], true);

        stop_state(&state).await;
    }

    #[tokio::test]
    async fn test_apply_updates_config() {
        let (state, _tmp, root) = temp_state();
        let res = handle_rpc_request(
            RpcRequest::new(
                1,
                "config.apply",
                Some(serde_json::json!({
                    "download_dir": root.join("output").to_string_lossy(),
                    "state_dir": root.join("state").to_string_lossy(),
                    "listen_port": 0,
                    "enable_dht": false,
                    "enable_utp": false,
                    "allow_private_networks": false
                })),
            ),
            &state,
        )
        .await;
        assert!(res.error.is_none());
        let cfg = state.config.read().await.clone();
        assert!(!cfg.enable_dht);
        assert!(!cfg.enable_utp);
    }

    #[test]
    fn test_tracker_redaction_hides_credentials_and_query_values() {
        let redacted = redact_tracker_url(
            "https://user:secret@tracker.example.com/announce?passkey=abc123&x=1",
        );
        assert!(!redacted.contains("user"));
        assert!(!redacted.contains("secret"));
        assert!(!redacted.contains("abc123"));
        assert!(redacted.contains("tracker.example.com"));
        assert!(redacted.contains("passkey=redacted"));
        assert_eq!(
            redact_tracker_url("not a url secret"),
            "<invalid tracker URL>"
        );
    }
}
