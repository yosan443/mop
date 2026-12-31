use crate::error::AppError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationMode {
    #[default]
    FirstUser,
    Open,
    Closed,
}

impl std::fmt::Display for RegistrationMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RegistrationMode::FirstUser => write!(f, "first_user"),
            RegistrationMode::Open => write!(f, "open"),
            RegistrationMode::Closed => write!(f, "closed"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    #[serde(default = "default_bind")]
    pub bind: String,
    pub public_url: Option<String>,
}

fn default_bind() -> String {
    "127.0.0.1:8787".to_string()
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: default_bind(),
            public_url: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatabaseConfig {
    #[serde(default = "default_db_path")]
    pub path: PathBuf,
}

fn default_db_path() -> PathBuf {
    PathBuf::from("/var/lib/mop/mop.db")
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            path: default_db_path(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthConfig {
    #[serde(default)]
    pub registration: RegistrationMode,
    #[serde(default = "default_min_password_len")]
    pub min_password_len: usize,
    #[serde(default = "default_session_hours")]
    pub session_hours: u64,
}

fn default_min_password_len() -> usize {
    10
}

fn default_session_hours() -> u64 {
    12
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            registration: RegistrationMode::FirstUser,
            min_password_len: default_min_password_len(),
            session_hours: default_session_hours(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemdResourcesConfig {
    #[serde(default)]
    pub units: Vec<String>,
    #[serde(default = "default_allow_actions")]
    pub allow_actions: Vec<String>,
}

fn default_allow_actions() -> Vec<String> {
    vec![
        "start".to_string(),
        "stop".to_string(),
        "restart".to_string(),
    ]
}

impl Default for SystemdResourcesConfig {
    fn default() -> Self {
        Self {
            units: Vec::new(),
            allow_actions: default_allow_actions(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DockerResourcesConfig {
    #[serde(default)]
    pub containers: Vec<String>,
    #[serde(default = "default_label_selector")]
    pub label_selector: String,
    #[serde(default = "default_allow_actions")]
    pub allow_actions: Vec<String>,
}

fn default_label_selector() -> String {
    "mop.managed=true".to_string()
}

impl Default for DockerResourcesConfig {
    fn default() -> Self {
        Self {
            containers: Vec::new(),
            label_selector: default_label_selector(),
            allow_actions: default_allow_actions(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ResourcesConfig {
    #[serde(default)]
    pub fake: bool,
    #[serde(default)]
    pub systemd: SystemdResourcesConfig,
    #[serde(default)]
    pub docker: DockerResourcesConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogsLimitsConfig {
    #[serde(default = "default_history_lines")]
    pub history_lines_per_resource: usize,
    #[serde(default = "default_ring_buffer_lines")]
    pub ring_buffer_lines_per_resource: usize,
    #[serde(default = "default_max_line_bytes")]
    pub max_line_bytes: usize,
    #[serde(default = "default_max_streams_user")]
    pub max_streams_per_user: usize,
    #[serde(default = "default_max_streams_instance")]
    pub max_streams_per_instance: usize,
}

fn default_history_lines() -> usize {
    500
}
fn default_ring_buffer_lines() -> usize {
    5000
}
fn default_max_line_bytes() -> usize {
    65536
}
fn default_max_streams_user() -> usize {
    5
}
fn default_max_streams_instance() -> usize {
    50
}

impl Default for LogsLimitsConfig {
    fn default() -> Self {
        Self {
            history_lines_per_resource: default_history_lines(),
            ring_buffer_lines_per_resource: default_ring_buffer_lines(),
            max_line_bytes: default_max_line_bytes(),
            max_streams_per_user: default_max_streams_user(),
            max_streams_per_instance: default_max_streams_instance(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionsLimitsConfig {
    #[serde(default = "default_action_rate_limit")]
    pub rate_limit_per_user_per_minute: u32,
}

fn default_action_rate_limit() -> u32 {
    10
}

impl Default for ActionsLimitsConfig {
    fn default() -> Self {
        Self {
            rate_limit_per_user_per_minute: default_action_rate_limit(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LimitsConfig {
    #[serde(default)]
    pub logs: LogsLimitsConfig,
    #[serde(default)]
    pub actions: ActionsLimitsConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginsConfig {
    #[serde(default = "default_plugins_dir")]
    pub dir: PathBuf,
    #[serde(default = "default_run_dir")]
    pub run_dir: PathBuf,
    #[serde(default = "default_crash_limit")]
    pub crash_limit: u32,
    #[serde(default = "default_crash_window_secs")]
    pub crash_window_secs: u64,
    #[serde(default)]
    pub use_systemd_transient: bool,
}

fn default_plugins_dir() -> PathBuf {
    PathBuf::from("/var/lib/mop/plugins")
}
fn default_run_dir() -> PathBuf {
    PathBuf::from("/run/mop")
}
fn default_crash_limit() -> u32 {
    5
}
fn default_crash_window_secs() -> u64 {
    300
}

impl Default for PluginsConfig {
    fn default() -> Self {
        Self {
            dir: default_plugins_dir(),
            run_dir: default_run_dir(),
            crash_limit: default_crash_limit(),
            crash_window_secs: default_crash_window_secs(),
            use_systemd_transient: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupConfig {
    #[serde(default = "default_backup_dir")]
    pub dir: PathBuf,
}

fn default_backup_dir() -> PathBuf {
    PathBuf::from("/var/lib/mop/backups")
}

impl Default for BackupConfig {
    fn default() -> Self {
        Self {
            dir: default_backup_dir(),
        }
    }
}

/// Job completion webhook notifications (M7 R6).
///
/// Notifications are disabled when `webhook` is absent. The bearer token is
/// never stored in config: it is referenced either by environment variable
/// name (`bearer_env`) or by a secret file path (`bearer_file`).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NotificationsConfig {
    #[serde(default)]
    pub webhook: Option<WebhookConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookConfig {
    /// ntfy-compatible publish endpoint (http/https only, no credentials).
    pub endpoint: String,
    /// Optional ntfy topic. Falls back to the host default ("mop") when absent.
    #[serde(default)]
    pub topic: Option<String>,
    /// Name of the environment variable holding the bearer token.
    #[serde(default)]
    pub bearer_env: Option<String>,
    /// Path to a file holding the bearer token (single line, trimmed).
    #[serde(default)]
    pub bearer_file: Option<PathBuf>,
}

impl WebhookConfig {
    pub fn validate(&self) -> Result<(), AppError> {
        if self.bearer_env.is_some() && self.bearer_file.is_some() {
            return Err(AppError::Validation(
                "notifications.webhook: set at most one of bearer_env or bearer_file".to_string(),
            ));
        }

        let parsed = url::Url::parse(&self.endpoint).map_err(|e| {
            AppError::Validation(format!(
                "notifications.webhook.endpoint is not a valid URL: {e}"
            ))
        })?;
        match parsed.scheme() {
            "http" | "https" => {}
            scheme => {
                return Err(AppError::Validation(format!(
                    "notifications.webhook.endpoint must use http or https, got scheme '{scheme}'"
                )))
            }
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(AppError::Validation(
                "notifications.webhook.endpoint must not embed URL credentials".to_string(),
            ));
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(AppError::Validation(
                "notifications.webhook.endpoint must not contain a query string or fragment"
                    .to_string(),
            ));
        }

        if let Some(topic) = &self.topic {
            if topic.trim().is_empty() {
                return Err(AppError::Validation(
                    "notifications.webhook.topic must not be empty".to_string(),
                ));
            }
        }

        Ok(())
    }

    /// Resolve the bearer token from its configured reference (env var or file).
    /// Returns `Ok(None)` when no bearer source is configured.
    pub fn resolve_bearer_token(&self) -> Result<Option<String>, AppError> {
        if let Some(env_name) = &self.bearer_env {
            let value = std::env::var(env_name).map_err(|_| {
                AppError::Config(format!(
                    "notifications.webhook: environment variable '{env_name}' referenced by bearer_env is not set"
                ))
            })?;
            let trimmed = value.trim().to_string();
            if trimmed.is_empty() {
                return Err(AppError::Config(format!(
                    "notifications.webhook: environment variable '{env_name}' referenced by bearer_env is empty"
                )));
            }
            return Ok(Some(trimmed));
        }

        if let Some(path) = &self.bearer_file {
            let content = std::fs::read_to_string(path).map_err(|e| {
                AppError::Config(format!(
                    "notifications.webhook: failed to read bearer_file {}: {e}",
                    path.display()
                ))
            })?;
            let trimmed = content.trim().to_string();
            if trimmed.is_empty() {
                return Err(AppError::Config(format!(
                    "notifications.webhook: bearer_file {} is empty",
                    path.display()
                )));
            }
            return Ok(Some(trimmed));
        }

        Ok(None)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Config {
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub database: DatabaseConfig,
    #[serde(default)]
    pub auth: AuthConfig,
    #[serde(default)]
    pub resources: ResourcesConfig,
    #[serde(default)]
    pub limits: LimitsConfig,
    #[serde(default)]
    pub plugins: PluginsConfig,
    #[serde(default)]
    pub backup: BackupConfig,
    #[serde(default)]
    pub notifications: NotificationsConfig,
}

impl Config {
    pub fn load_from_file_or_default(path: Option<&Path>) -> Result<Self, AppError> {
        let mut cfg = if let Some(p) = path {
            if p.exists() {
                let content = std::fs::read_to_string(p).map_err(|e| {
                    AppError::Config(format!("Failed to read config from {}: {e}", p.display()))
                })?;
                toml::from_str::<Config>(&content)
                    .map_err(|e| AppError::Config(format!("Failed to parse config file: {e}")))?
            } else {
                Config::default()
            }
        } else {
            let default_path = Path::new("/etc/mop/config.toml");
            if default_path.exists() {
                let content = std::fs::read_to_string(default_path)
                    .map_err(|e| AppError::Config(format!("Failed to read default config: {e}")))?;
                toml::from_str::<Config>(&content)
                    .map_err(|e| AppError::Config(format!("Failed to parse default config: {e}")))?
            } else {
                Config::default()
            }
        };

        cfg.apply_env_overrides();
        Ok(cfg)
    }

    /// Validate the complete host configuration before saving or applying it.
    pub fn validate(&self) -> Result<(), AppError> {
        use std::net::SocketAddr;

        self.server.bind.parse::<SocketAddr>().map_err(|e| {
            AppError::Validation(format!(
                "server.bind '{}' is not a valid socket address: {e}",
                self.server.bind
            ))
        })?;

        if let Some(public_url) = &self.server.public_url {
            let parsed = url::Url::parse(public_url).map_err(|e| {
                AppError::Validation(format!("server.public_url is not a valid URL: {e}"))
            })?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(AppError::Validation(
                    "server.public_url must use http or https".to_string(),
                ));
            }
            if !parsed.username().is_empty() || parsed.password().is_some() {
                return Err(AppError::Validation(
                    "server.public_url must not embed credentials".to_string(),
                ));
            }
            if parsed.query().is_some() || parsed.fragment().is_some() {
                return Err(AppError::Validation(
                    "server.public_url must not contain a query string or fragment".to_string(),
                ));
            }
            if parsed.path() != "/" && !parsed.path().is_empty() {
                return Err(AppError::Validation(
                    "server.public_url must be an origin without a path".to_string(),
                ));
            }
        }

        for (label, path) in [
            ("database.path", &self.database.path),
            ("plugins.dir", &self.plugins.dir),
            ("plugins.run_dir", &self.plugins.run_dir),
            ("backup.dir", &self.backup.dir),
        ] {
            validate_absolute_clean_path(label, path)?;
        }

        if !(8..=1024).contains(&self.auth.min_password_len) {
            return Err(AppError::Validation(
                "auth.min_password_len must be between 8 and 1024".to_string(),
            ));
        }
        if !(1..=8760).contains(&self.auth.session_hours) {
            return Err(AppError::Validation(
                "auth.session_hours must be between 1 and 8760".to_string(),
            ));
        }

        validate_allow_actions(
            "resources.systemd.allow_actions",
            &self.resources.systemd.allow_actions,
        )?;
        validate_allow_actions(
            "resources.docker.allow_actions",
            &self.resources.docker.allow_actions,
        )?;

        let mut units = std::collections::HashSet::new();
        for unit in &self.resources.systemd.units {
            if unit.trim().is_empty()
                || unit != unit.trim()
                || unit.contains('*')
                || unit.contains('?')
                || unit.contains('/')
                || unit.chars().any(char::is_whitespace)
            {
                return Err(AppError::Validation(format!(
                    "resources.systemd.units entry '{unit}' is not a valid unit allowlist entry"
                )));
            }
            if !units.insert(unit.as_str()) {
                return Err(AppError::Validation(format!(
                    "resources.systemd.units contains duplicate entry '{unit}'"
                )));
            }
        }

        let mut containers = std::collections::HashSet::new();
        for container in &self.resources.docker.containers {
            if container.trim().is_empty()
                || container != container.trim()
                || container.contains('/')
                || container.chars().any(char::is_whitespace)
            {
                return Err(AppError::Validation(format!(
                    "resources.docker.containers entry '{container}' is not a valid container name"
                )));
            }
            if !containers.insert(container.as_str()) {
                return Err(AppError::Validation(format!(
                    "resources.docker.containers contains duplicate entry '{container}'"
                )));
            }
        }
        if self.resources.docker.label_selector.trim().is_empty()
            || self
                .resources
                .docker
                .label_selector
                .chars()
                .any(|c| c == '\n' || c == '\r')
        {
            return Err(AppError::Validation(
                "resources.docker.label_selector must not be empty".to_string(),
            ));
        }

        let logs = &self.limits.logs;
        if logs.history_lines_per_resource == 0
            || logs.history_lines_per_resource > 100_000
            || logs.ring_buffer_lines_per_resource == 0
            || logs.ring_buffer_lines_per_resource > 1_000_000
            || logs.max_line_bytes < 64
            || logs.max_line_bytes > 16 * 1024 * 1024
            || logs.max_streams_per_user == 0
            || logs.max_streams_per_user > 100
            || logs.max_streams_per_instance == 0
            || logs.max_streams_per_instance > 10_000
            || logs.max_streams_per_instance < logs.max_streams_per_user
        {
            return Err(AppError::Validation(
                "limits.logs values are outside the supported range".to_string(),
            ));
        }
        if !(1..=10_000).contains(&self.limits.actions.rate_limit_per_user_per_minute) {
            return Err(AppError::Validation(
                "limits.actions.rate_limit_per_user_per_minute must be between 1 and 10000"
                    .to_string(),
            ));
        }

        if !(1..=1000).contains(&self.plugins.crash_limit) {
            return Err(AppError::Validation(
                "plugins.crash_limit must be between 1 and 1000".to_string(),
            ));
        }
        if !(1..=86_400).contains(&self.plugins.crash_window_secs) {
            return Err(AppError::Validation(
                "plugins.crash_window_secs must be between 1 and 86400".to_string(),
            ));
        }

        if let Some(webhook) = &self.notifications.webhook {
            webhook.validate()?;
            if let Some(path) = &webhook.bearer_file {
                validate_absolute_clean_path("notifications.webhook.bearer_file", path)?;
            }
        }

        Ok(())
    }

    pub fn apply_env_overrides(&mut self) {
        if let Ok(val) = std::env::var("MOP_SERVER_BIND") {
            self.server.bind = val;
        }
        if let Ok(val) = std::env::var("MOP_SERVER_PUBLIC_URL") {
            self.server.public_url = Some(val);
        }
        if let Ok(val) = std::env::var("MOP_DATABASE_PATH") {
            self.database.path = PathBuf::from(val);
        }
        if let Ok(val) = std::env::var("MOP_AUTH_REGISTRATION") {
            match val.to_lowercase().as_str() {
                "first_user" => self.auth.registration = RegistrationMode::FirstUser,
                "open" => self.auth.registration = RegistrationMode::Open,
                "closed" => self.auth.registration = RegistrationMode::Closed,
                _ => {}
            }
        }
        if let Ok(val) = std::env::var("MOP_RESOURCES_FAKE") {
            if val == "1" || val.eq_ignore_ascii_case("true") {
                self.resources.fake = true;
            }
        }
    }
}

fn validate_absolute_clean_path(label: &str, path: &Path) -> Result<(), AppError> {
    if !path.is_absolute() {
        return Err(AppError::Validation(format!(
            "{label} must be an absolute path"
        )));
    }
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(AppError::Validation(format!(
            "{label} must not contain '..'"
        )));
    }
    Ok(())
}

fn validate_allow_actions(label: &str, actions: &[String]) -> Result<(), AppError> {
    let mut seen = std::collections::HashSet::new();
    for action in actions {
        if !matches!(action.as_str(), "start" | "stop" | "restart") {
            return Err(AppError::Validation(format!(
                "{label} contains unsupported action '{action}'"
            )));
        }
        if !seen.insert(action.as_str()) {
            return Err(AppError::Validation(format!(
                "{label} contains duplicate action '{action}'"
            )));
        }
    }
    Ok(())
}
