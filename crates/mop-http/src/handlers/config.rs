use crate::handlers::auth::AppState;
use axum::{extract::State, http::StatusCode, Json};
use mop_auth::RequireAdmin;
use mop_core::config::Config;
use mop_core::error::{AppError, ErrorResponse};
use mop_core::models::AuditResult;
use mop_db::repos::AppSettingsRepo;
use mop_jobs::{AuditLogger, AuditParams};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use tracing::{error, info, warn};

const HOST_CONFIG_DRAFT_KEY: &str = "host_config_draft";

#[derive(Debug, Deserialize)]
pub struct SaveConfigRequest {
    pub config: Config,
}

fn masked_config(config: &Config) -> Result<Value, AppError> {
    let mut value = serde_json::to_value(config)
        .map_err(|e| AppError::Internal(format!("Failed to serialize config: {e}")))?;
    mop_db::backup::mask_json_value(&mut value);
    Ok(value)
}

fn load_persisted_config(path: Option<&Path>) -> Option<Config> {
    let path = path?;
    let content = std::fs::read_to_string(path).ok()?;
    toml::from_str::<Config>(&content).ok()
}

fn read_draft_from_value(raw: Option<String>) -> Option<Config> {
    let raw = raw?;
    if raw.trim().is_empty() || raw.trim() == "null" {
        return None;
    }
    serde_json::from_str::<Config>(&raw).ok()
}

async fn load_draft(state: &AppState) -> Result<Option<Config>, AppError> {
    let raw = AppSettingsRepo::get(&state.pool, HOST_CONFIG_DRAFT_KEY).await?;
    Ok(read_draft_from_value(raw))
}

fn contains_masked_placeholder(config: &Config) -> bool {
    serde_json::to_value(config)
        .ok()
        .is_some_and(|value| contains_masked_value(&value))
}

fn contains_masked_value(value: &Value) -> bool {
    match value {
        Value::String(s) => s == "***",
        Value::Array(items) => items.iter().any(contains_masked_value),
        Value::Object(map) => map.values().any(contains_masked_value),
        _ => false,
    }
}

fn changed_keys(old: &Value, new: &Value) -> Vec<String> {
    let mut keys = Vec::new();
    collect_changed_keys("", old, new, &mut keys);
    keys.sort();
    keys.dedup();
    keys
}

fn collect_changed_keys(prefix: &str, old: &Value, new: &Value, out: &mut Vec<String>) {
    if old == new {
        return;
    }
    match (old, new) {
        (Value::Object(a), Value::Object(b)) => {
            let mut all: Vec<&String> = a.keys().chain(b.keys()).collect();
            all.sort();
            all.dedup();
            for key in all {
                let path = if prefix.is_empty() {
                    key.to_string()
                } else {
                    format!("{prefix}.{key}")
                };
                match (a.get(key), b.get(key)) {
                    (Some(av), Some(bv)) => collect_changed_keys(&path, av, bv, out),
                    _ => out.push(path),
                }
            }
        }
        _ => out.push(if prefix.is_empty() {
            "(config)".to_string()
        } else {
            prefix.to_string()
        }),
    }
}

fn app_error_response(err: AppError) -> (StatusCode, Json<ErrorResponse>) {
    let status = match &err {
        AppError::Validation(_) | AppError::BadRequest(_) => StatusCode::BAD_REQUEST,
        AppError::Forbidden(_) => StatusCode::FORBIDDEN,
        AppError::NotFound(_) => StatusCode::NOT_FOUND,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(ErrorResponse::from(err)))
}

/// GET /api/v1/config (Admin)
pub async fn get_host_config(
    State(state): State<AppState>,
    RequireAdmin(_admin): RequireAdmin,
) -> Result<Json<Value>, (StatusCode, Json<ErrorResponse>)> {
    let persisted = load_persisted_config(state.config_path.as_deref());
    let applied = persisted.clone().unwrap_or_else(|| state.config.clone());
    let draft = load_draft(&state).await.map_err(app_error_response)?;

    let restart_required =
        serde_json::to_value(&applied).ok() != serde_json::to_value(&state.config).ok();
    let config_path = state
        .config_path
        .as_ref()
        .map(|p| p.to_string_lossy().to_string());
    let config_exists = state.config_path.as_ref().is_some_and(|p| p.exists());

    Ok(Json(json!({
        "applied": masked_config(&applied).map_err(app_error_response)?,
        "draft": match &draft {
            Some(cfg) => Some(masked_config(cfg).map_err(app_error_response)?),
            None => None,
        },
        "config_path": config_path,
        "config_exists": config_exists,
        "restart_required": restart_required,
    })))
}

/// PUT /api/v1/config (Admin) - Save draft only.
pub async fn save_host_config(
    State(state): State<AppState>,
    RequireAdmin(admin): RequireAdmin,
    Json(payload): Json<SaveConfigRequest>,
) -> Result<Json<Value>, (StatusCode, Json<ErrorResponse>)> {
    if let Err(e) = state.action_limiter.check(admin.id.clone()).await {
        return Err(app_error_response(e));
    }
    if contains_masked_placeholder(&payload.config) {
        return Err(app_error_response(AppError::Validation(
            "Masked placeholder values cannot be saved".to_string(),
        )));
    }
    if let Err(e) = payload.config.validate() {
        return Err(app_error_response(e));
    }

    let value_json = serde_json::to_string(&payload.config).map_err(|e| {
        app_error_response(AppError::Internal(format!(
            "Failed to serialize config draft: {e}"
        )))
    })?;
    if let Err(e) = AppSettingsRepo::set(&state.pool, HOST_CONFIG_DRAFT_KEY, &value_json).await {
        return Err(app_error_response(e));
    }

    let _ = AuditLogger::log(
        &state.pool,
        AuditParams {
            user_id: Some(&admin.id),
            username: Some(&admin.username),
            action: "config.save",
            resource_kind: Some("config"),
            resource_id: Some("host"),
            detail_json: Some(&json!({ "draft": true }).to_string()),
            result: AuditResult::Success,
        },
    )
    .await;

    Ok(Json(json!({
        "status": "draft_saved",
        "draft": masked_config(&payload.config).map_err(app_error_response)?,
    })))
}

/// POST /api/v1/config/apply (Admin) - validate, write config.toml, and
/// schedule a service restart when running under systemd.
pub async fn apply_host_config(
    State(state): State<AppState>,
    RequireAdmin(admin): RequireAdmin,
) -> Result<Json<Value>, (StatusCode, Json<ErrorResponse>)> {
    if let Err(e) = state.action_limiter.check(admin.id.clone()).await {
        return Err(app_error_response(e));
    }

    let draft = match load_draft(&state).await {
        Ok(Some(cfg)) => cfg,
        Ok(None) => {
            return Err(app_error_response(AppError::BadRequest(
                "No host configuration draft to apply".to_string(),
            )))
        }
        Err(e) => return Err(app_error_response(e)),
    };
    if let Err(e) = draft.validate() {
        return Err(app_error_response(e));
    }

    let config_path = match &state.config_path {
        Some(path) if path.exists() => path.clone(),
        Some(path) => {
            return Err(app_error_response(AppError::BadRequest(format!(
            "Configuration file {} does not exist; applying from the host UI will not create it",
            path.display()
        ))))
        }
        None => {
            return Err(app_error_response(AppError::BadRequest(
                "Host configuration file path is not configured for this process".to_string(),
            )))
        }
    };

    let old_content = std::fs::read_to_string(&config_path).map_err(|e| {
        app_error_response(AppError::Internal(format!(
            "Failed to read existing configuration file: {e}"
        )))
    })?;
    let old_config = toml::from_str::<Config>(&old_content).map_err(|e| {
        app_error_response(AppError::Internal(format!(
            "Existing configuration file is not valid TOML: {e}"
        )))
    })?;
    if let Err(e) = old_config.validate() {
        warn!("Existing host config failed validation before apply: {e}");
    }

    let old_value = serde_json::to_value(&old_config).unwrap_or(Value::Null);
    let new_value = serde_json::to_value(&draft).unwrap_or(Value::Null);
    let keys = changed_keys(&old_value, &new_value);

    if keys.is_empty() {
        AppSettingsRepo::delete(&state.pool, HOST_CONFIG_DRAFT_KEY)
            .await
            .map_err(app_error_response)?;
        return Ok(Json(json!({
            "status": "applied",
            "restart_required": false,
            "restart_scheduled": false,
            "changed_keys": [],
            "applied": masked_config(&draft).map_err(app_error_response)?,
        })));
    }

    let new_toml = toml::to_string_pretty(&draft).map_err(|e| {
        app_error_response(AppError::Internal(format!(
            "Failed to serialize configuration: {e}"
        )))
    })?;

    if let Err(e) = std::fs::write(&config_path, new_toml) {
        let _ = std::fs::write(&config_path, &old_content);
        return Err(app_error_response(AppError::Internal(format!(
            "Failed to write configuration file: {e}"
        ))));
    }

    // Draft is consumed only after the file write succeeds. If a restart is
    // needed but unavailable, the new config remains on disk for the next
    // service restart and the UI reports that explicitly.
    if let Err(e) = AppSettingsRepo::delete(&state.pool, HOST_CONFIG_DRAFT_KEY).await {
        let _ = std::fs::write(&config_path, &old_content);
        return Err(app_error_response(e));
    }

    let restart_scheduled = schedule_self_restart().await;
    let message = if restart_scheduled {
        "設定ファイルを更新し、mop サービスの再起動を予約しました。"
    } else {
        "設定ファイルを更新しました。サービスを手動で再起動すると反映されます。"
    };

    let _ = AuditLogger::log(
        &state.pool,
        AuditParams {
            user_id: Some(&admin.id),
            username: Some(&admin.username),
            action: "config.apply",
            resource_kind: Some("config"),
            resource_id: Some("host"),
            detail_json: Some(
                &json!({
                    "changed_keys": keys,
                    "restart_scheduled": restart_scheduled,
                    "config_path": config_path.to_string_lossy(),
                })
                .to_string(),
            ),
            result: AuditResult::Success,
        },
    )
    .await;

    Ok(Json(json!({
        "status": "applied",
        "restart_required": true,
        "restart_scheduled": restart_scheduled,
        "changed_keys": keys,
        "message": message,
        "applied": masked_config(&draft).map_err(app_error_response)?,
    })))
}

/// Schedule `RestartUnit` for mop.service when the daemon is actually managed
/// by systemd. Returns false for direct/dev runs or when the unit is inactive.
async fn schedule_self_restart() -> bool {
    let conn = match zbus::Connection::system().await {
        Ok(conn) => conn,
        Err(_) => return false,
    };

    let unit_path = match conn
        .call_method(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "GetUnit",
            &("mop.service",),
        )
        .await
        .and_then(|r| r.body().deserialize::<zbus::zvariant::OwnedObjectPath>())
    {
        Ok(path) => path,
        Err(_) => return false,
    };

    let active = conn
        .call_method(
            Some("org.freedesktop.systemd1"),
            unit_path.as_ref(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.systemd1.Unit", "ActiveState"),
        )
        .await
        .and_then(|r| r.body().deserialize::<zbus::zvariant::OwnedValue>())
        .map(|v| {
            let s = v.to_string();
            let trimmed = s.trim_matches('"');
            trimmed == "active" || trimmed == "activating"
        })
        .unwrap_or(false);
    if !active {
        return false;
    }

    // Only the process that is actually the systemd main PID of mop.service may
    // restart it. This prevents a dev/E2E instance on the same host from
    // restarting an unrelated production service.
    let main_pid = conn
        .call_method(
            Some("org.freedesktop.systemd1"),
            unit_path.as_ref(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.systemd1.Service", "MainPID"),
        )
        .await
        .and_then(|r| r.body().deserialize::<zbus::zvariant::OwnedValue>())
        .ok()
        .and_then(|v| u32::try_from(v).ok());
    if main_pid != Some(std::process::id()) {
        info!(
            "Not scheduling mop.service restart: current process {} is not unit MainPID {:?}",
            std::process::id(),
            main_pid
        );
        return false;
    }

    info!("Scheduling mop.service restart after host config apply");
    tokio::spawn(async move {
        // Give the HTTP response time to flush before systemd stops the unit.
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        match zbus::Connection::system().await {
            Ok(conn) => {
                let result: Result<zbus::zvariant::OwnedObjectPath, _> = conn
                    .call_method(
                        Some("org.freedesktop.systemd1"),
                        "/org/freedesktop/systemd1",
                        Some("org.freedesktop.systemd1.Manager"),
                        "RestartUnit",
                        &("mop.service", "replace"),
                    )
                    .await
                    .and_then(|r| r.body().deserialize());
                if let Err(e) = result {
                    error!("Failed to schedule mop.service restart via D-Bus: {e}");
                }
            }
            Err(e) => error!("Failed to connect to system D-Bus for restart: {e}"),
        }
    });
    true
}

#[derive(Debug, Serialize)]
pub struct SystemdCandidateDto {
    pub name: String,
    pub description: String,
    pub load_state: String,
    pub active_state: String,
    pub sub_state: String,
    pub allowlisted: bool,
}

#[derive(Debug, Serialize)]
pub struct DockerCandidateDto {
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub allowlisted: bool,
}

fn candidate_error_response(err: AppError) -> (StatusCode, Json<ErrorResponse>) {
    let status = match &err {
        AppError::Forbidden(_) => StatusCode::FORBIDDEN,
        AppError::RateLimitExceeded => StatusCode::TOO_MANY_REQUESTS,
        AppError::Internal(_) => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(ErrorResponse::from(err)))
}

/// GET /api/v1/config/candidates/systemd (Admin) - metadata-only unit
/// discovery for the allowlist editor. Units remain unmanaged until the saved
/// allowlist is applied.
pub async fn list_systemd_candidates(
    State(state): State<AppState>,
    RequireAdmin(_admin): RequireAdmin,
) -> Result<Json<Vec<SystemdCandidateDto>>, (StatusCode, Json<ErrorResponse>)> {
    let candidates = state
        .collector
        .list_systemd_candidates()
        .await
        .map_err(candidate_error_response)?;
    let allowlisted = &state.config.resources.systemd.units;
    Ok(Json(
        candidates
            .into_iter()
            .map(|c| SystemdCandidateDto {
                allowlisted: allowlisted.iter().any(|u| u == &c.name),
                name: c.name,
                description: c.description,
                load_state: c.load_state,
                active_state: c.active_state,
                sub_state: c.sub_state,
            })
            .collect(),
    ))
}

/// GET /api/v1/config/candidates/docker (Admin) - metadata-only container
/// discovery for the allowlist editor. Containers remain unmanaged until
/// allowlisted or labeled mop.managed=true and the saved config is applied.
pub async fn list_docker_candidates(
    State(state): State<AppState>,
    RequireAdmin(_admin): RequireAdmin,
) -> Result<Json<Vec<DockerCandidateDto>>, (StatusCode, Json<ErrorResponse>)> {
    let candidates = state
        .collector
        .list_docker_candidates()
        .await
        .map_err(candidate_error_response)?;
    let allowlisted = &state.config.resources.docker.containers;
    Ok(Json(
        candidates
            .into_iter()
            .map(|c| DockerCandidateDto {
                allowlisted: allowlisted.iter().any(|name| name == &c.name),
                name: c.name,
                image: c.image,
                state: c.state,
                status: c.status,
            })
            .collect(),
    ))
}

/// POST /api/v1/restore (Admin, maintenance mode only).
///
/// Online restore while the daemon is serving would violate the offline
/// restore invariant (SPEC §15). This endpoint never performs an online
/// restore; it explains the maintenance-mode procedure instead.
pub async fn restore_backup_handler(
    State(state): State<AppState>,
    RequireAdmin(admin): RequireAdmin,
) -> Result<Json<Value>, (StatusCode, Json<ErrorResponse>)> {
    let _ = state.action_limiter.check(admin.id.clone()).await;

    let _ = AuditLogger::log(
        &state.pool,
        AuditParams {
            user_id: Some(&admin.id),
            username: Some(&admin.username),
            action: "backup.restore",
            resource_kind: Some("backup"),
            resource_id: None,
            detail_json: Some(&json!({ "denied": "maintenance_mode_required" }).to_string()),
            result: AuditResult::Denied,
        },
    )
    .await;

    Err((
        StatusCode::CONFLICT,
        Json(ErrorResponse::from(AppError::BadRequest(
            "リストアは maintenance mode でのみ実行できます。mop.service を停止し、CLI で 'mop restore <backup.tar.zst>' を実行してから起動してください。"
                .to_string(),
        ))),
    ))
}
