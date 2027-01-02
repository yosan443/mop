use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use mop_plugin_sdk::{
    DescribeResult, InitializeParams, JobAutoStartParams, JobFinishedParams, JobLogParams,
    JobProgressParams, PluginJobInfo, RpcError, RpcNotification, RpcRequest, RpcResponse,
    RuntimeStatus,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::RwLock;
use tracing::{info, warn};

use crate::config::MangaConfig;
use crate::convert::{self, ConvertOptions, ConvertResult};
use crate::doctor;
use crate::inspect;
use crate::migration;
use crate::series::SeriesResolver;
use crate::watcher::ResidentWatcher;

#[derive(Clone)]
pub struct PluginState {
    pub plugin_id: String,
    pub host_socket: PathBuf,
    pub config: Arc<RwLock<MangaConfig>>,
    pub watcher: Arc<Mutex<Option<ResidentWatcher>>>,
    pub cancels: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub runtime: Arc<RuntimeStatus>,
    pub resolver: Arc<SeriesResolver>,
}

impl PluginState {
    pub fn new(plugin_id: String, host_socket: PathBuf) -> Self {
        let default_cfg = MangaConfig::default();
        Self {
            plugin_id,
            host_socket,
            config: Arc::new(RwLock::new(default_cfg.clone())),
            watcher: Arc::new(Mutex::new(None)),
            cancels: Arc::new(Mutex::new(HashMap::new())),
            runtime: Arc::new(RuntimeStatus::new()),
            resolver: Arc::new(SeriesResolver::new(&default_cfg.work_dir)),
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

/// Read-only `status` RPC: reports the actual watch registration state and
/// process-lifetime counters maintained by the watcher and worker pool.
fn handle_status(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let status = state.runtime.snapshot();
    RpcResponse::success(
        req.id,
        serde_json::to_value(&status).unwrap_or(serde_json::json!({})),
    )
}

async fn handle_initialize(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let mut parsed_config = MangaConfig::default();

    if let Some(params) = req.params {
        if let Ok(init_params) = serde_json::from_value::<InitializeParams>(params) {
            if let Some(obj) = init_params.settings.as_object() {
                if !obj.is_empty() {
                    match serde_json::from_value::<MangaConfig>(init_params.settings.clone()) {
                        Ok(cfg) => parsed_config = cfg,
                        Err(e) => {
                            warn!("Failed to parse initialize settings as MangaConfig: {e}. Using defaults.");
                        }
                    }
                }
            }
        }
    }

    info!(
        "Initializing {} with {} watch_dirs, output_dir={}",
        state.plugin_id,
        parsed_config.watch_dirs.len(),
        parsed_config.output_dir.display()
    );

    state.resolver.configure(&parsed_config.work_dir);
    let cfg_arc = Arc::new(parsed_config);
    {
        let mut cfg_guard = state.config.write().await;
        *cfg_guard = (*cfg_arc).clone();
    }

    let auto_state = state.clone();
    let submit: crate::watcher::CandidateCallback = Arc::new(move |path| {
        let state_for_job = auto_state.clone();
        tokio::spawn(async move {
            spawn_auto_convert_job(state_for_job, path).await;
        });
    });
    match ResidentWatcher::start(Arc::clone(&cfg_arc), Arc::clone(&state.runtime), submit) {
        Ok(w) => {
            let mut watcher_guard = state.watcher.lock().unwrap();
            *watcher_guard = Some(w);
            info!("ResidentWatcher initialized successfully.");
        }
        Err(e) => {
            warn!("Failed to start ResidentWatcher during initialize: {e}");
            state
                .runtime
                .set_watch_state(0, Some(format!("failed to start watcher: {e}")));
        }
    }

    RpcResponse::success(req.id, serde_json::json!({ "status": "ok" }))
}

fn handle_describe(req: RpcRequest) -> RpcResponse {
    let desc = DescribeResult {
        jobs: vec![
            PluginJobInfo {
                kind: "manga.convert".to_string(),
                title: "Convert Archive".to_string(),
                description: Some("Convert an archive into WebP CBZ".to_string()),
            },
            PluginJobInfo {
                kind: "manga.batch".to_string(),
                title: "Batch Convert Directory".to_string(),
                description: Some("Batch convert all archives in a directory".to_string()),
            },
            PluginJobInfo {
                kind: "manga.inspect".to_string(),
                title: "Inspect Archive".to_string(),
                description: Some("Inspect contents and structure of an archive".to_string()),
            },
            PluginJobInfo {
                kind: "manga.migrate_cook".to_string(),
                title: "Organize Cook Library".to_string(),
                description: Some(
                    "Move existing CBZ files into canonical series folders without overwriting"
                        .to_string(),
                ),
            },
        ],
        ui_meta: Some(serde_json::json!({
            "entry": "ui/index.js",
            "element": "mop-plugin-manga",
        })),
    };

    RpcResponse::success(
        req.id,
        serde_json::to_value(&desc).unwrap_or(serde_json::json!({})),
    )
}

async fn handle_doctor(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let cfg = {
        let guard = state.config.read().await;
        guard.clone()
    };
    let doc = doctor::doctor(&cfg);
    RpcResponse::success(
        req.id,
        serde_json::to_value(doc).unwrap_or(serde_json::json!({})),
    )
}

fn handle_config_schema(req: RpcRequest) -> RpcResponse {
    RpcResponse::success(req.id, MangaConfig::json_schema())
}

fn handle_config_validate(req: RpcRequest) -> RpcResponse {
    let params = req.params.unwrap_or(serde_json::json!({}));
    let cfg: MangaConfig = match serde_json::from_value(params) {
        Ok(c) => c,
        Err(e) => {
            return RpcResponse::success(
                req.id,
                serde_json::json!({
                    "valid": false,
                    "message": format!("Invalid config format: {e}")
                }),
            );
        }
    };

    match cfg.validate_layout() {
        Ok(()) => RpcResponse::success(req.id, serde_json::json!({ "valid": true })),
        Err(e) => RpcResponse::success(
            req.id,
            serde_json::json!({
                "valid": false,
                "message": e.to_string()
            }),
        ),
    }
}

async fn handle_config_apply(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let params = req.params.unwrap_or(serde_json::json!({}));
    let cfg: MangaConfig = match serde_json::from_value(params) {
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

    let resolver_work_dir = cfg.work_dir.clone();
    {
        let mut guard = state.config.write().await;
        *guard = cfg;
    }
    state.resolver.configure(&resolver_work_dir);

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
    let cleanup_state = state.clone();
    let job_id_clone = job_id.clone();
    let cleanup_job_id = job_id.clone();
    let job_params = params.get("params").cloned().unwrap_or(params.clone());

    tokio::spawn(async move {
        match job_type.as_str() {
            "manga.convert" => {
                run_convert_job(state_clone, job_id_clone, job_params, cancel_token).await;
            }
            "manga.batch" => {
                run_batch_job(state_clone, job_id_clone, job_params, cancel_token).await;
            }
            "manga.inspect" => {
                run_inspect_job(state_clone, job_id_clone, job_params, cancel_token).await;
            }
            "manga.migrate_cook" => {
                run_migrate_job(state_clone, job_id_clone, job_params, cancel_token).await;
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
        cleanup_state
            .cancels
            .lock()
            .unwrap()
            .remove(&cleanup_job_id);
    });

    RpcResponse::success(
        req.id,
        serde_json::json!({ "job_id": job_id, "status": "accepted" }),
    )
}

fn handle_job_cancel(req: RpcRequest, state: &PluginState) -> RpcResponse {
    let params = req.params.unwrap_or(serde_json::json!({}));
    let job_id = params
        .get("job_id")
        .and_then(|j| j.as_str())
        .unwrap_or_default();

    let cancels = state.cancels.lock().unwrap();
    if let Some(token) = cancels.get(job_id) {
        token.store(true, Ordering::SeqCst);
        RpcResponse::success(req.id, serde_json::json!({ "status": "canceled" }))
    } else {
        RpcResponse::error(
            req.id,
            RpcError::invalid_params(format!("Job '{job_id}' not found")),
        )
    }
}

async fn spawn_auto_convert_job(state: PluginState, input: PathBuf) {
    let job_id = ulid::Ulid::new().to_string();
    let kind = "manga.convert";
    let params = serde_json::json!({
        "input": input.to_string_lossy(),
    });
    let cancel_token = Arc::new(AtomicBool::new(false));
    {
        let mut cancels = state.cancels.lock().unwrap();
        cancels.insert(job_id.clone(), Arc::clone(&cancel_token));
    }
    let source = format!("Detected by manga watcher: {}", input.display());
    if !send_auto_start(&state.host_socket, &job_id, kind, params.clone(), &source).await {
        state.cancels.lock().unwrap().remove(&job_id);
        return;
    }
    let clone = state.clone();
    let id = job_id.clone();
    if run_convert_job(state, job_id, params, cancel_token).await {
        clone.runtime.record_success();
    }
    clone.cancels.lock().unwrap().remove(&id);
}

async fn run_convert_job(
    state: PluginState,
    job_id: String,
    params: serde_json::Value,
    cancel_token: Arc<AtomicBool>,
) -> bool {
    let host_socket = state.host_socket.clone();
    let input_path = params
        .get("input")
        .and_then(|p| p.as_str())
        .map(PathBuf::from);

    let Some(input) = input_path else {
        let _ = send_log(
            &host_socket,
            &job_id,
            "error",
            "Missing 'input' parameter in manga.convert job",
        )
        .await;
        let _ = send_finished(
            &host_socket,
            &job_id,
            "failed",
            Some("Missing 'input' parameter".to_string()),
        )
        .await;
        return false;
    };

    let password = params
        .get("password")
        .and_then(|p| p.as_str())
        .map(String::from);
    let dry_run = params
        .get("dry_run")
        .and_then(|d| d.as_bool())
        .unwrap_or(false);

    let opts = ConvertOptions {
        password,
        keep_work_dir_on_error: false,
        dry_run,
    };

    let cfg = {
        let guard = state.config.read().await;
        guard.clone()
    };

    let _ = send_progress(
        &host_socket,
        &job_id,
        10,
        format!("Converting {}", input.display()),
    )
    .await;

    // Run conversion with the shared resolver/cache.
    let cancel_for_convert = Arc::clone(&cancel_token);
    let resolver = Arc::clone(&state.resolver);
    let res = tokio::task::spawn_blocking(move || {
        convert::convert_one_cancellable_with_resolver(
            &input,
            &cfg,
            &opts,
            &cancel_for_convert,
            Some(resolver.as_ref()),
        )
    })
    .await
    .unwrap_or_else(|e| ConvertResult {
        status: "failed",
        reason: None,
        output: None,
        outputs: Vec::new(),
        pages: None,
        videos: None,
        error: Some(format!("Join error: {e}")),
    });

    let log_line = format_convert_log(
        &res,
        params.get("input").and_then(|p| p.as_str()).unwrap_or(""),
    );
    let level = match res.status {
        "failed" => "error",
        "canceled" => "warn",
        _ => "info",
    };
    let _ = send_log(&host_socket, &job_id, level, log_line).await;

    let (status, err) = match res.status {
        "failed" => ("failed", res.error),
        "canceled" => ("canceled", None),
        _ => ("completed", None),
    };

    if status == "completed" {
        let _ = send_progress(&host_socket, &job_id, 100, "Finished".to_string()).await;
    }

    let _ = send_finished(&host_socket, &job_id, status, err).await;
    res.status == "success" && res.pages.is_some()
}

async fn run_batch_job(
    state: PluginState,
    job_id: String,
    params: serde_json::Value,
    cancel_token: Arc<AtomicBool>,
) {
    let host_socket = state.host_socket.clone();
    let dir_path = params
        .get("dir")
        .and_then(|p| p.as_str())
        .map(PathBuf::from);

    let Some(dir) = dir_path else {
        let _ = send_log(
            &host_socket,
            &job_id,
            "error",
            "Missing 'dir' parameter in manga.batch job",
        )
        .await;
        let _ = send_finished(
            &host_socket,
            &job_id,
            "failed",
            Some("Missing 'dir' parameter".to_string()),
        )
        .await;
        return;
    };

    let password = params
        .get("password")
        .and_then(|p| p.as_str())
        .map(String::from);
    let dry_run = params
        .get("dry_run")
        .and_then(|d| d.as_bool())
        .unwrap_or(false);

    let cfg = {
        let guard = state.config.read().await;
        guard.clone()
    };

    let files: Vec<PathBuf> = walkdir::WalkDir::new(&dir)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .map(|e| e.into_path())
        .collect();

    let total = files.len();
    let _ = send_progress(
        &host_socket,
        &job_id,
        0,
        format!("Found {total} files to process"),
    )
    .await;

    let mut processed = 0;
    for file in files {
        if cancel_token.load(Ordering::SeqCst) {
            let _ = send_log(&host_socket, &job_id, "warn", "Batch canceled by user").await;
            let _ = send_finished(&host_socket, &job_id, "canceled", None).await;
            return;
        }

        let opts = ConvertOptions {
            password: password.clone(),
            keep_work_dir_on_error: false,
            dry_run,
        };
        let cfg_clone = cfg.clone();
        let file_clone = file.clone();
        let cancel_for_convert = Arc::clone(&cancel_token);
        let resolver = Arc::clone(&state.resolver);

        let res = tokio::task::spawn_blocking(move || {
            convert::convert_one_cancellable_with_resolver(
                &file_clone,
                &cfg_clone,
                &opts,
                &cancel_for_convert,
                Some(resolver.as_ref()),
            )
        })
        .await
        .unwrap_or_else(|e| ConvertResult {
            status: "failed",
            reason: None,
            output: None,
            outputs: Vec::new(),
            pages: None,
            videos: None,
            error: Some(format!("Join error: {e}")),
        });

        let log_line = format_convert_log(&res, &file.to_string_lossy());
        let level = match res.status {
            "failed" => "error",
            "canceled" => "warn",
            _ => "info",
        };
        let _ = send_log(&host_socket, &job_id, level, log_line).await;

        if res.status == "canceled" {
            let _ = send_finished(&host_socket, &job_id, "canceled", None).await;
            return;
        }

        processed += 1;
        let percent = ((processed as f64 / total.max(1) as f64) * 100.0) as u8;
        let _ = send_progress(
            &host_socket,
            &job_id,
            percent,
            format!("Processed {processed}/{total}: {}", file.display()),
        )
        .await;
    }

    let _ = send_finished(&host_socket, &job_id, "completed", None).await;
}

async fn run_migrate_job(
    state: PluginState,
    job_id: String,
    params: serde_json::Value,
    cancel_token: Arc<AtomicBool>,
) {
    let host_socket = state.host_socket.clone();
    let dry_run = params
        .get("dry_run")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let cfg = {
        let guard = state.config.read().await;
        guard.clone()
    };
    let resolver = Arc::clone(&state.resolver);
    let cancel = Arc::clone(&cancel_token);
    let _ = send_progress(
        &host_socket,
        &job_id,
        5,
        if dry_run {
            "Planning cook library migration (dry run)".to_string()
        } else {
            "Organizing cook library".to_string()
        },
    )
    .await;
    let result = tokio::task::spawn_blocking(move || {
        migration::migrate_cook(&cfg, &resolver, dry_run, &cancel)
    })
    .await;
    match result {
        Ok(Ok(report)) => {
            for item in &report.items {
                let mut line = format!("migration action={} source={}", item.action, item.source);
                if let Some(dest) = &item.destination {
                    line.push_str(&format!(" destination={dest}"));
                }
                if let Some(reason) = &item.reason {
                    line.push_str(&format!(" reason=\"{}\"", reason));
                }
                let level = match item.action {
                    "failed" => "error",
                    "conflict" => "warn",
                    _ => "info",
                };
                let _ = send_log(&host_socket, &job_id, level, line).await;
            }
            let summary = report.summary_line();
            let level = if report.failed > 0 { "warn" } else { "info" };
            let _ = send_log(&host_socket, &job_id, level, summary).await;
            if cancel_token.load(Ordering::SeqCst) {
                let _ = send_log(&host_socket, &job_id, "warn", "Migration canceled by user").await;
                let _ = send_finished(&host_socket, &job_id, "canceled", None).await;
            } else {
                let _ = send_progress(&host_socket, &job_id, 100, "Finished".to_string()).await;
                let _ = send_finished(&host_socket, &job_id, "completed", None).await;
            }
        }
        Ok(Err(crate::error::ConvertError::Canceled)) => {
            let _ = send_log(&host_socket, &job_id, "warn", "Migration canceled by user").await;
            let _ = send_finished(&host_socket, &job_id, "canceled", None).await;
        }
        Ok(Err(e)) => {
            let msg = format!("Migration failed: {e}");
            let _ = send_log(&host_socket, &job_id, "error", msg.clone()).await;
            let _ = send_finished(&host_socket, &job_id, "failed", Some(msg)).await;
        }
        Err(e) => {
            let msg = format!("Migration thread panicked: {e}");
            let _ = send_log(&host_socket, &job_id, "error", msg.clone()).await;
            let _ = send_finished(&host_socket, &job_id, "failed", Some(msg)).await;
        }
    }
}

async fn run_inspect_job(
    state: PluginState,
    job_id: String,
    params: serde_json::Value,
    cancel_token: Arc<AtomicBool>,
) {
    let host_socket = state.host_socket.clone();
    if cancel_token.load(Ordering::SeqCst) {
        let _ = send_log(&host_socket, &job_id, "warn", "Inspection canceled by user").await;
        let _ = send_finished(&host_socket, &job_id, "canceled", None).await;
        return;
    }
    let input_path = params
        .get("input")
        .and_then(|p| p.as_str())
        .map(PathBuf::from);

    let Some(input) = input_path else {
        let _ = send_log(
            &host_socket,
            &job_id,
            "error",
            "Missing 'input' parameter in manga.inspect job",
        )
        .await;
        let _ = send_finished(
            &host_socket,
            &job_id,
            "failed",
            Some("Missing 'input' parameter".to_string()),
        )
        .await;
        return;
    };

    let password = params
        .get("password")
        .and_then(|p| p.as_str())
        .map(String::from);

    let _ = send_progress(
        &host_socket,
        &job_id,
        20,
        format!("Inspecting {}", input.display()),
    )
    .await;

    let input_clone = input.clone();
    let inspect_res =
        tokio::task::spawn_blocking(move || inspect::inspect(&input_clone, password.as_deref()))
            .await;

    if cancel_token.load(Ordering::SeqCst) {
        let _ = send_log(&host_socket, &job_id, "warn", "Inspection canceled by user").await;
        let _ = send_finished(&host_socket, &job_id, "canceled", None).await;
        return;
    }

    match inspect_res {
        Ok(Ok(info)) => {
            let msg = format!(
                "Archive: {}, entries: {}, encrypted: {}",
                info.path, info.total_entries, info.any_encrypted
            );
            let _ = send_log(&host_socket, &job_id, "info", msg).await;

            for entry in info.entries.iter().take(20) {
                let _ = send_log(
                    &host_socket,
                    &job_id,
                    "info",
                    format!(
                        " - {} ({}, {} bytes)",
                        entry.name, entry.entry_type, entry.size
                    ),
                )
                .await;
            }
            if info.entries.len() > 20 {
                let _ = send_log(
                    &host_socket,
                    &job_id,
                    "info",
                    format!(" ... and {} more entries", info.entries.len() - 20),
                )
                .await;
            }

            let _ = send_progress(
                &host_socket,
                &job_id,
                100,
                "Inspection complete".to_string(),
            )
            .await;
            let _ = send_finished(&host_socket, &job_id, "completed", None).await;
        }
        Ok(Err(e)) => {
            let msg = format!("Inspect failed: {e}");
            let _ = send_log(&host_socket, &job_id, "error", msg.clone()).await;
            let _ = send_finished(&host_socket, &job_id, "failed", Some(msg)).await;
        }
        Err(e) => {
            let msg = format!("Inspect thread panicked: {e}");
            let _ = send_log(&host_socket, &job_id, "error", msg.clone()).await;
            let _ = send_finished(&host_socket, &job_id, "failed", Some(msg)).await;
        }
    }
}

fn format_convert_log(res: &ConvertResult, input: &str) -> String {
    let mut parts = Vec::new();
    parts.push(format!("status={}", res.status));
    parts.push(format!("input={input}"));
    if let Some(r) = res.reason {
        parts.push(format!("reason={}", r.as_str()));
    }
    if let Some(out) = &res.output {
        parts.push(format!("output={}", out.display()));
    }
    if let Some(pages) = res.pages {
        parts.push(format!("pages={pages}"));
    }
    if let Some(err) = &res.error {
        parts.push(format!("error=\"{err}\""));
    }
    parts.join(" ")
}

async fn send_auto_start(
    host_socket: &Path,
    job_id: &str,
    kind: &str,
    params: serde_json::Value,
    source: &str,
) -> bool {
    let notif = RpcNotification::new(
        "job.auto_start",
        Some(
            serde_json::to_value(JobAutoStartParams {
                job_id: job_id.to_string(),
                kind: kind.to_string(),
                params,
                source: Some(source.to_string()),
            })
            .unwrap(),
        ),
    );
    let connect = UnixStream::connect(host_socket);
    let Ok(Ok(mut stream)) = tokio::time::timeout(Duration::from_secs(5), connect).await else {
        warn!("automatic job start failed: cannot connect to host notification socket");
        return false;
    };
    let bytes = match serde_json::to_vec(&notif) {
        Ok(b) => b,
        Err(_) => return false,
    };
    if stream.write_all(&bytes).await.is_err() || stream.write_all(b"\n").await.is_err() {
        return false;
    }
    if stream.flush().await.is_err() {
        return false;
    }
    let mut reader = tokio::io::BufReader::new(stream);
    let mut line = String::new();
    let read = tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line)).await;
    match read {
        Ok(Ok(n)) if n > 0 => serde_json::from_str::<serde_json::Value>(&line)
            .ok()
            .and_then(|v| v.get("ok").and_then(|b| b.as_bool()))
            .unwrap_or(false),
        _ => false,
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
        let _ = send_notif(&mut stream, notif).await;
    }
    Ok(())
}

async fn send_log(
    host_socket: &Path,
    job_id: &str,
    level: &str,
    message: impl Into<String>,
) -> Result<(), ()> {
    if let Ok(mut stream) = UnixStream::connect(host_socket).await {
        let notif = RpcNotification::new(
            "job.log",
            Some(
                serde_json::to_value(JobLogParams {
                    job_id: job_id.to_string(),
                    level: level.to_string(),
                    message: message.into(),
                    ts: Utc::now(),
                })
                .unwrap(),
            ),
        );
        let _ = send_notif(&mut stream, notif).await;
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
        let _ = send_notif(&mut stream, notif).await;
    }
    Ok(())
}

async fn send_notif(
    stream: &mut UnixStream,
    notif: RpcNotification,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let bytes = serde_json::to_vec(&notif)?;
    stream.write_all(&bytes).await?;
    stream.write_all(b"\n").await?;
    stream.flush().await?;
    Ok(())
}
