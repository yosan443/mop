use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use mop_plugin_sdk::{
    DescribeResult, InitializeParams, JobFinishedParams, JobLogParams, JobProgressParams,
    PluginJobInfo, RpcError, RpcNotification, RpcRequest, RpcResponse, RuntimeStatus,
};
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;
use tokio::sync::RwLock;
use tracing::{info, warn};

use crate::config::DownloadConfig;
use crate::doctor;
use crate::download::{self, DownloadError};

#[derive(Clone)]
pub struct PluginState {
    pub plugin_id: String,
    pub host_socket: PathBuf,
    pub config: Arc<RwLock<DownloadConfig>>,
    pub cancels: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub runtime: Arc<RuntimeStatus>,
}

impl PluginState {
    pub fn new(plugin_id: String, host_socket: PathBuf) -> Self {
        PluginState {
            plugin_id,
            host_socket,
            config: Arc::new(RwLock::new(DownloadConfig::default())),
            cancels: Arc::new(Mutex::new(HashMap::new())),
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
        "config.validate" => handle_config_validate(req),
        "config.apply" => handle_config_apply(req, state).await,
        "status" => handle_status(req, state),
        "job.submit" => handle_job_submit(req, state).await,
        "job.cancel" => handle_job_cancel(req, state),
        "shutdown" => {
            tokio::spawn(async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                std::process::exit(0);
            });
            RpcResponse::success(req.id, serde_json::json!({ "status": "ok" }))
        }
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

async fn handle_initialize(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let mut parsed_config = DownloadConfig::default();

    if let Some(params) = req.params {
        if let Ok(init_params) = serde_json::from_value::<InitializeParams>(params) {
            if let Some(obj) = init_params.settings.as_object() {
                if !obj.is_empty() {
                    match serde_json::from_value::<DownloadConfig>(init_params.settings.clone()) {
                        Ok(cfg) => match cfg.validate_layout() {
                            Ok(()) => parsed_config = cfg,
                            Err(e) => {
                                warn!("Invalid download config in initialize: {e}. Using default.");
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
        "Initializing {} with download_dir={}",
        state.plugin_id,
        parsed_config.download_dir.display()
    );
    {
        let mut guard = state.config.write().await;
        *guard = parsed_config;
    }

    RpcResponse::success(req.id, serde_json::json!({ "status": "ok" }))
}

fn handle_describe(req: RpcRequest) -> RpcResponse {
    let desc = DescribeResult {
        jobs: vec![PluginJobInfo {
            kind: "download.url".to_string(),
            title: "Download URL".to_string(),
            description: Some(
                "Download an http/https URL into the managed download directory".to_string(),
            ),
        }],
        ui_meta: Some(serde_json::json!({
            "entry": "ui/index.js",
            "element": "mop-plugin-download",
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
    let doc = doctor::doctor(&cfg);
    RpcResponse::success(
        req.id,
        serde_json::to_value(doc).unwrap_or(serde_json::json!({})),
    )
}

fn handle_config_schema(req: RpcRequest) -> RpcResponse {
    RpcResponse::success(req.id, DownloadConfig::json_schema())
}

fn handle_config_validate(req: RpcRequest) -> RpcResponse {
    let params = match req.params {
        Some(p) => p,
        None => {
            return RpcResponse::error(req.id, RpcError::invalid_params("Missing params"));
        }
    };

    let cfg: DownloadConfig = match serde_json::from_value(params) {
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

    match cfg.validate_layout() {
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

    let cfg: DownloadConfig = match serde_json::from_value(params) {
        Ok(c) => c,
        Err(e) => {
            return RpcResponse::error(
                req.id,
                RpcError::invalid_params(format!("Invalid config parameters: {e}")),
            );
        }
    };

    if let Err(e) = cfg.validate_layout() {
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

async fn handle_job_submit(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let params = req.params.clone().unwrap_or(serde_json::json!({}));
    let job_id = params
        .get("job_id")
        .and_then(|j| j.as_str())
        .unwrap_or("unknown")
        .to_string();

    let job_type = params
        .get("job_type")
        .or_else(|| params.get("kind"))
        .and_then(|j| j.as_str())
        .unwrap_or("")
        .to_string();

    if job_type.is_empty() {
        return RpcResponse::error(
            req.id,
            RpcError::invalid_params("Missing 'job_type' or 'kind'"),
        );
    }

    let cancel_token = Arc::new(AtomicBool::new(false));
    {
        let mut cancels = state.cancels.lock().unwrap();
        cancels.insert(job_id.clone(), Arc::clone(&cancel_token));
    }

    let state_clone = state.clone();
    let job_id_clone = job_id.clone();
    let job_params = params.get("params").cloned().unwrap_or(params.clone());

    tokio::spawn(async move {
        match job_type.as_str() {
            "download.url" => {
                run_download_job(state_clone, job_id_clone, job_params, cancel_token).await;
            }
            other => {
                warn!("Unknown job_type: {other}");
                let _ = send_finished(
                    &state_clone.host_socket,
                    &job_id_clone,
                    "failed",
                    Some(format!("Unknown job_type: {other}")),
                )
                .await;
            }
        }
    });

    RpcResponse::success(
        req.id,
        serde_json::json!({
            "accepted": true,
            "job_id": job_id,
        }),
    )
}

fn handle_job_cancel(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let params = req.params.unwrap_or(serde_json::json!({}));
    let job_id = params.get("job_id").and_then(|j| j.as_str()).unwrap_or("");

    let cancels = state.cancels.lock().unwrap();
    if let Some(token) = cancels.get(job_id) {
        token.store(true, Ordering::SeqCst);
        RpcResponse::success(req.id, serde_json::json!({ "status": "canceled" }))
    } else {
        RpcResponse::error(
            req.id,
            RpcError::invalid_params(format!("No running job with id '{job_id}'")),
        )
    }
}

async fn run_download_job(
    state: PluginState,
    job_id: String,
    params: serde_json::Value,
    cancel_token: Arc<AtomicBool>,
) {
    let host_socket = state.host_socket.clone();

    let url = match params.get("url").and_then(|u| u.as_str()) {
        Some(url) if !url.trim().is_empty() => url.trim().to_string(),
        _ => {
            let msg = "Missing 'url' parameter".to_string();
            let _ = send_log(&host_socket, &job_id, "error", msg.clone()).await;
            let _ = send_finished(&host_socket, &job_id, "failed", Some(msg)).await;
            state.cancels.lock().unwrap().remove(&job_id);
            return;
        }
    };
    let filename = params
        .get("filename")
        .and_then(|f| f.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let cfg = {
        let guard = state.config.read().await;
        (*guard).clone()
    };

    let _ = send_progress(&host_socket, &job_id, 0, "Starting download".to_string()).await;
    let _ = send_log(
        &host_socket,
        &job_id,
        "info",
        "Starting download job".to_string(),
    )
    .await;

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(u64, Option<u64>)>();
    let progress_socket = host_socket.clone();
    let progress_job_id = job_id.clone();
    let forwarder = tokio::spawn(async move {
        while let Some((downloaded, total)) = rx.recv().await {
            let (percent, message) = match total {
                Some(total) if total > 0 => {
                    let pct =
                        ((downloaded.min(total) as f64 / total as f64) * 100.0).min(100.0) as u8;
                    (
                        pct,
                        format!(
                            "Downloading: {} / {}",
                            format_bytes(downloaded),
                            format_bytes(total)
                        ),
                    )
                }
                _ => (0, format!("Downloading: {}", format_bytes(downloaded))),
            };
            let _ = send_progress(&progress_socket, &progress_job_id, percent, message).await;
        }
    });

    let result = download::download_url(
        &cfg,
        &url,
        filename.as_deref(),
        &cancel_token,
        |downloaded, total| {
            let _ = tx.send((downloaded, total));
        },
    )
    .await;
    drop(tx);
    let _ = forwarder.await;

    match result {
        Ok((path, bytes)) => {
            state.runtime.record_success();
            state.runtime.record_event();
            let _ = send_log(
                &host_socket,
                &job_id,
                "info",
                format!("Downloaded {} to {}", format_bytes(bytes), path.display()),
            )
            .await;
            let _ =
                send_progress(&host_socket, &job_id, 100, "Download complete".to_string()).await;
            let _ = send_finished(&host_socket, &job_id, "completed", None).await;
        }
        Err(DownloadError::Canceled) => {
            state.runtime.record_event();
            let _ = send_log(
                &host_socket,
                &job_id,
                "warn",
                "Download canceled by user".to_string(),
            )
            .await;
            let _ = send_finished(&host_socket, &job_id, "canceled", None).await;
        }
        Err(e) => {
            state.runtime.record_event();
            let msg = format!("Download failed: {e}");
            let _ = send_log(&host_socket, &job_id, "error", msg.clone()).await;
            let _ = send_finished(&host_socket, &job_id, "failed", Some(msg)).await;
        }
    }

    state.cancels.lock().unwrap().remove(&job_id);
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, UNITS[0])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

async fn send_progress(
    host_socket: &Path,
    job_id: &str,
    percent: u8,
    message: String,
) -> Result<(), ()> {
    if let Ok(mut stream) = UnixStream::connect(host_socket).await {
        let notif = RpcNotification::new(
            "job.progress",
            Some(
                serde_json::to_value(JobProgressParams {
                    job_id: job_id.to_string(),
                    percent,
                    message,
                })
                .unwrap(),
            ),
        );
        let bytes = serde_json::to_vec(&notif).unwrap();
        let _ = stream.write_all(&bytes).await;
        let _ = stream.write_all(b"\n").await;
    }
    Ok(())
}

async fn send_log(
    host_socket: &Path,
    job_id: &str,
    level: &str,
    message: String,
) -> Result<(), ()> {
    if let Ok(mut stream) = UnixStream::connect(host_socket).await {
        let notif = RpcNotification::new(
            "job.log",
            Some(
                serde_json::to_value(JobLogParams {
                    job_id: job_id.to_string(),
                    level: level.to_string(),
                    message,
                    ts: Utc::now(),
                })
                .unwrap(),
            ),
        );
        let bytes = serde_json::to_vec(&notif).unwrap();
        let _ = stream.write_all(&bytes).await;
        let _ = stream.write_all(b"\n").await;
    }
    Ok(())
}

async fn send_finished(
    host_socket: &Path,
    job_id: &str,
    status: &str,
    error: Option<String>,
) -> Result<(), ()> {
    if let Ok(mut stream) = UnixStream::connect(host_socket).await {
        let notif = RpcNotification::new(
            "job.finished",
            Some(
                serde_json::to_value(JobFinishedParams {
                    job_id: job_id.to_string(),
                    status: status.to_string(),
                    error,
                })
                .unwrap(),
            ),
        );
        let bytes = serde_json::to_vec(&notif).unwrap();
        let _ = stream.write_all(&bytes).await;
        let _ = stream.write_all(b"\n").await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_bytes() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1024), "1.0 KiB");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MiB");
    }

    #[tokio::test]
    async fn test_config_validate_and_apply() {
        let state = PluginState::new(
            "mop.download".to_string(),
            PathBuf::from("/tmp/does-not-exist-host.sock"),
        );

        let bad = handle_config_validate(RpcRequest::new(
            1,
            "config.validate",
            Some(serde_json::json!({ "download_dir": "/etc" })),
        ));
        let bad_json = serde_json::to_value(bad.result.unwrap()).unwrap();
        assert_eq!(bad_json["valid"], false);

        let temp = tempfile::tempdir().unwrap();
        let existing = temp.path().join("existing");
        std::fs::create_dir(&existing).unwrap();
        let existing_str = existing.to_string_lossy().to_string();
        let good = handle_config_validate(RpcRequest::new(
            2,
            "config.validate",
            Some(serde_json::json!({ "download_dir": existing_str })),
        ));
        let good_json = serde_json::to_value(good.result.unwrap()).unwrap();
        assert_eq!(good_json["valid"], true);

        let apply = handle_config_apply(
            RpcRequest::new(
                3,
                "config.apply",
                Some(serde_json::json!({
                    "download_dir": existing_str,
                    "max_file_size_mib": 64,
                    "overwrite": true
                })),
            ),
            &state,
        )
        .await;
        assert!(apply.error.is_none());
        let cfg = state.config.read().await.clone();
        assert_eq!(cfg.download_dir, existing);
        assert_eq!(cfg.max_file_size_mib, 64);
        assert!(cfg.overwrite);
    }

    #[tokio::test]
    async fn test_describe_and_schema() {
        let desc = handle_describe(RpcRequest::new(1, "describe", None));
        let desc_json = serde_json::to_value(desc.result.unwrap()).unwrap();
        assert_eq!(desc_json["jobs"][0]["kind"], "download.url");

        let schema = handle_config_schema(RpcRequest::new(2, "config.schema", None));
        let schema_json = schema.result.unwrap();
        assert!(schema_json["properties"]["download_dir"].is_object());
    }
}
