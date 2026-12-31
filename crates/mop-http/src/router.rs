use axum::{
    middleware,
    routing::{get, patch, post},
    Router,
};
use axum_login::AuthManagerLayerBuilder;
use mop_auth::{csrf_protection_middleware, IpRateLimiter, KeyRateLimiter, MopAuthBackend};
use mop_core::config::Config;
use mop_db::repos::{PluginPermissionsRepo, PluginRepo, PluginSettingsRepo};
use mop_jobs::JobService;
use mop_plugin::supervisor::PluginSupervisor;
use mop_watch::ResourceCollector;
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration as StdDuration;
use tokio::sync::Mutex;
use tower_http::trace::TraceLayer;
use tower_sessions::{
    cookie::{time::Duration as CookieDuration, SameSite},
    Expiry, SessionManagerLayer,
};
use tower_sessions_sqlx_store::SqliteStore;

use crate::handlers::{
    auth::{get_auth_meta, get_me, login, logout, register, AppState},
    backup::{create_backup_handler, list_backups_handler},
    config::{
        apply_host_config, get_host_config, list_docker_candidates, list_systemd_candidates,
        restore_backup_handler, save_host_config,
    },
    events::stream_events,
    health::health_check,
    jobs::{cancel_job, clear_jobs, delete_job, get_job, list_jobs, stream_jobs},
    plugins::{
        apply_plugin_settings, disable_plugin, enable_plugin, get_plugin_settings,
        get_plugin_settings_diff, list_plugins, proxy_plugin_rpc, refresh_plugins,
        save_plugin_setting, serve_plugin_ui,
    },
    resources::{
        execute_resource_action, get_resource_detail, get_resource_logs, list_resources,
        stream_resource_logs,
    },
    users::{create_user, list_users, update_user},
};
use crate::static_files::static_handler;

pub fn create_app(
    pool: SqlitePool,
    config: Config,
    collector: Arc<dyn ResourceCollector>,
) -> Router {
    create_app_with_config_path(pool, config, None, collector)
}

pub fn create_app_with_config_path(
    pool: SqlitePool,
    config: Config,
    config_path: Option<std::path::PathBuf>,
    collector: Arc<dyn ResourceCollector>,
) -> Router {
    let plugin_repo = PluginRepo::new(pool.clone());
    let perms_repo = PluginPermissionsRepo::new(pool.clone());
    let settings_repo = PluginSettingsRepo::new(pool.clone());
    let job_service = JobService::new(pool.clone());

    let plugin_supervisor = PluginSupervisor::new(
        &config.plugins.dir,
        &config.plugins.run_dir,
        plugin_repo,
        perms_repo,
        settings_repo,
        job_service.clone(),
    )
    .with_crash_policy(
        config.plugins.crash_limit as usize,
        config.plugins.crash_window_secs,
    )
    .with_systemd_transient(config.plugins.use_systemd_transient);

    create_app_with_supervisor_inner(pool, config, collector, plugin_supervisor, config_path)
}

pub fn create_app_with_supervisor(
    pool: SqlitePool,
    config: Config,
    collector: Arc<dyn ResourceCollector>,
    plugin_supervisor: PluginSupervisor,
) -> Router {
    create_app_with_supervisor_inner(pool, config, collector, plugin_supervisor, None)
}

fn create_app_with_supervisor_inner(
    pool: SqlitePool,
    config: Config,
    collector: Arc<dyn ResourceCollector>,
    plugin_supervisor: PluginSupervisor,
    config_path: Option<std::path::PathBuf>,
) -> Router {
    let session_store = SqliteStore::new(pool.clone());
    let session_expiry_hours = config.auth.session_hours as i64;
    let is_https = config
        .server
        .public_url
        .as_deref()
        .is_some_and(|u| u.starts_with("https://"));

    let session_layer = SessionManagerLayer::new(session_store)
        .with_secure(is_https)
        .with_same_site(SameSite::Lax)
        .with_http_only(true)
        .with_path("/")
        .with_expiry(Expiry::OnInactivity(CookieDuration::hours(
            session_expiry_hours,
        )));

    let auth_backend = MopAuthBackend::new(pool.clone());
    let auth_layer = AuthManagerLayerBuilder::new(auth_backend, session_layer).build();

    let auth_limiter = IpRateLimiter::new_auth_limiter();
    let action_limiter = KeyRateLimiter::new(
        config.limits.actions.rate_limit_per_user_per_minute as usize,
        StdDuration::from_secs(60),
    );
    let active_resource_locks = Arc::new(Mutex::new(HashSet::new()));
    let job_service = plugin_supervisor.job_service().clone();

    let supervisor_scan = plugin_supervisor.clone();
    tokio::spawn(async move {
        if let Err(e) = supervisor_scan.scan_and_register_plugins().await {
            tracing::warn!("Initial plugin scan failed: {e}");
        }
    });

    let app_state = AppState {
        pool,
        config,
        auth_limiter,
        action_limiter,
        active_resource_locks,
        collector,
        job_service,
        plugin_supervisor,
        config_path,
    };

    let api_router = Router::new()
        // Auth API
        .route("/auth/meta", get(get_auth_meta))
        .route("/auth/register", post(register))
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/auth/me", get(get_me))
        // Users API (Admin)
        .route("/users", get(list_users).post(create_user))
        .route("/users/{id}", patch(update_user))
        // Resources API (Viewer+ / Operator+)
        .route("/resources", get(list_resources))
        .route("/resources/{id}", get(get_resource_detail))
        .route("/resources/{id}/logs", get(get_resource_logs))
        .route("/resources/{id}/logs/stream", get(stream_resource_logs))
        .route("/resources/{id}/actions", post(execute_resource_action))
        // Jobs API (Viewer+ / Operator+ for cancellation / Admin for history deletion)
        .route("/jobs", get(list_jobs).delete(clear_jobs))
        .route("/jobs/{id}", get(get_job).delete(delete_job))
        .route("/jobs/{id}/cancel", post(cancel_job))
        .route("/jobs/stream", get(stream_jobs))
        // Plugins API (Viewer+ / Admin)
        .route("/plugins", get(list_plugins))
        .route("/plugins/refresh", post(refresh_plugins))
        .route("/plugins/{id}/enable", post(enable_plugin))
        .route("/plugins/{id}/disable", post(disable_plugin))
        .route(
            "/plugins/{id}/settings",
            get(get_plugin_settings).put(save_plugin_setting),
        )
        .route("/plugins/{id}/settings/diff", get(get_plugin_settings_diff))
        .route("/plugins/{id}/settings/apply", post(apply_plugin_settings))
        .route("/plugins/{id}/rpc", post(proxy_plugin_rpc))
        .route("/plugins/{id}/ui/{*file_path}", get(serve_plugin_ui))
        // Host configuration API (Admin only + Audit logging)
        .route("/config", get(get_host_config).put(save_host_config))
        .route("/config/apply", post(apply_host_config))
        .route("/config/candidates/systemd", get(list_systemd_candidates))
        .route("/config/candidates/docker", get(list_docker_candidates))
        // Backup API (Admin only + Audit logging)
        .route("/backup", post(create_backup_handler))
        .route(
            "/backups",
            get(list_backups_handler).post(create_backup_handler),
        )
        .route("/restore", post(restore_backup_handler))
        // Events SSE (Viewer+)
        .route("/events/stream", get(stream_events));

    Router::new()
        .nest("/api/v1", api_router)
        .route("/health", get(health_check))
        .fallback(static_handler)
        .layer(middleware::from_fn(csrf_protection_middleware))
        .layer(auth_layer)
        .layer(TraceLayer::new_for_http())
        .with_state(app_state)
}
