use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use librqbit::Session;
use mop_plugin_sdk::{
    DescribeResult, InitializeParams, RpcError, RpcRequest, RpcResponse, RuntimeStatus,
};
use tokio::sync::{Mutex as AsyncMutex, RwLock};
use tracing::{info, warn};

use crate::config::{TorrentConfig, TORRENTS_ROOT};
use crate::doctor;
use crate::fetch::{self, FetchError};
use crate::manager::{self, AddSource, TorrentError};

#[derive(Clone)]
pub struct PluginState {
    pub plugin_id: String,
    pub allowed_root: PathBuf,
    pub config: Arc<RwLock<TorrentConfig>>,
    pub session: Arc<AsyncMutex<Option<Arc<Session>>>>,
    pub init_error: Arc<Mutex<Option<String>>>,
    pub runtime: Arc<RuntimeStatus>,
}

impl PluginState {
    pub fn new(plugin_id: String) -> Self {
        Self::new_with_root(plugin_id, PathBuf::from(TORRENTS_ROOT))
    }

    pub fn new_with_root(plugin_id: String, allowed_root: PathBuf) -> Self {
        PluginState {
            plugin_id,
            allowed_root,
            config: Arc::new(RwLock::new(TorrentConfig::default())),
            session: Arc::new(AsyncMutex::new(None)),
            init_error: Arc::new(Mutex::new(None)),
            runtime: Arc::new(RuntimeStatus::new()),
        }
    }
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
        "torrents.add" => handle_torrents_add(req, state).await,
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
            *state.init_error.lock().unwrap_or_else(|p| p.into_inner()) = None;
            Ok((session, cfg))
        }
        Err(e) => {
            *state.init_error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.to_string());
            Err(e)
        }
    }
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
        "Initializing {} with download_dir={} state_dir={} listen_port={}",
        state.plugin_id,
        parsed_config.download_dir.display(),
        parsed_config.state_dir.display(),
        parsed_config.listen_port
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
                "message": e.to_string(),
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

async fn handle_torrents_add(req: RpcRequest, state: &PluginState) -> RpcResponse {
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

    let source = match (magnet, torrent_url) {
        (Some(magnet), None) => {
            if let Err(e) = manager::validate_magnet(&magnet) {
                return RpcResponse::error(req.id, to_rpc_error(e));
            }
            AddSource::Magnet(magnet)
        }
        (None, Some(url)) => {
            let allow_private = {
                let guard = state.config.read().await;
                guard.allow_private_networks
            };
            let bytes = match fetch::fetch_torrent_bytes(&url, allow_private).await {
                Ok(bytes) => bytes,
                Err(e) => return RpcResponse::error(req.id, fetch_to_rpc_error(e)),
            };
            AddSource::TorrentBytes(bytes)
        }
        (Some(_), Some(_)) => {
            return RpcResponse::error(
                req.id,
                RpcError::invalid_params(
                    "specify exactly one of 'magnet' or 'torrent_url'".to_string(),
                ),
            );
        }
        (None, None) => {
            return RpcResponse::error(
                req.id,
                RpcError::invalid_params("Missing 'magnet' or 'torrent_url'".to_string()),
            );
        }
    };

    let (session, _) = match ensure_session(state).await {
        Ok(v) => v,
        Err(e) => return RpcResponse::error(req.id, to_rpc_error(e)),
    };
    match manager::add_torrent(&session, source).await {
        Ok(added) => {
            state.runtime.record_success();
            state.runtime.record_event();
            RpcResponse::success(req.id, serde_json::json!({ "torrent": added }))
        }
        Err(e) => RpcResponse::error(req.id, to_rpc_error(e)),
    }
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
    let result = match action {
        TorrentAction::Pause => manager::pause_torrent(&session, id).await,
        TorrentAction::Resume => manager::resume_torrent(&session, id).await,
        TorrentAction::Remove => {
            let delete_files = params
                .get("delete_files")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            manager::remove_torrent(&session, &cfg, id, delete_files).await
        }
    };
    match result {
        Ok(()) => {
            if matches!(action, TorrentAction::Remove) {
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
        TorrentError::InvalidParams(msg) | TorrentError::Config(msg) => {
            RpcError::invalid_params(msg)
        }
        other => RpcError::internal_error(other.to_string()),
    }
}

fn fetch_to_rpc_error(err: FetchError) -> RpcError {
    match err {
        FetchError::InvalidUrl(msg) => RpcError::invalid_params(msg),
        other => RpcError::internal_error(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn temp_state() -> (PluginState, tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("torrents");
        let state = PluginState::new_with_root("mop.torrent".to_string(), root.clone());
        (state, tmp, root)
    }

    fn test_settings(root: &Path) -> serde_json::Value {
        serde_json::json!({
            "download_dir": root.join("output").to_string_lossy(),
            "state_dir": root.join("state").to_string_lossy(),
            "listen_port": 0,
            "enable_dht": false,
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
    fn test_config_validate_rejects_outside_root() {
        let (state, _tmp, _root) = temp_state();
        let bad = handle_config_validate(
            RpcRequest::new(
                1,
                "config.validate",
                Some(serde_json::json!({ "download_dir": "/etc/passwd" })),
            ),
            &state,
        );
        let json = serde_json::to_value(bad.result.unwrap()).unwrap();
        assert_eq!(json["valid"], false);
    }

    #[tokio::test]
    async fn test_initialize_list_and_invalid_add() {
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

        let unknown = handle_rpc_request(
            RpcRequest::new(5, "torrents.pause", Some(serde_json::json!({ "id": 999 }))),
            &state,
        )
        .await;
        assert!(unknown.error.is_some());

        let remove_bad = handle_rpc_request(
            RpcRequest::new(6, "torrents.remove", Some(serde_json::json!({}))),
            &state,
        )
        .await;
        assert!(remove_bad.error.is_some());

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
                    "download_dir": root.join("downloads2").to_string_lossy(),
                    "state_dir": root.join("state2").to_string_lossy(),
                    "listen_port": 0,
                    "enable_dht": false,
                    "allow_private_networks": false
                })),
            ),
            &state,
        )
        .await;
        assert!(res.error.is_none());
        let cfg = state.config.read().await.clone();
        assert_eq!(cfg.download_dir, root.join("downloads2"));
        assert!(!cfg.enable_dht);
    }
}
