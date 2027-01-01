use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub mod path_policy;

#[derive(Debug, Error)]
pub enum PluginSdkError {
    #[error("Manifest parse error: {0}")]
    ManifestParse(String),
    #[error("Manifest validation error: {0}")]
    ManifestValidation(String),
    #[error("JSON-RPC error [{code}]: {message}")]
    Rpc {
        code: i64,
        message: String,
        data: Option<serde_json::Value>,
    },
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Timeout error: {0}")]
    Timeout(String),
}

// -----------------------------------------------------------------------------
// Plugin Manifest (SPEC.md §13.2)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api_version: String,
    #[serde(default)]
    pub description: Option<String>,
    pub backend: Option<BackendConfig>,
    pub ui: Option<UiConfig>,
    #[serde(default)]
    pub capabilities: PluginCapabilities,
    #[serde(default)]
    pub i18n: std::collections::BTreeMap<String, PluginManifestI18n>,
}

/// Localized plugin metadata (keyed by locale such as `ja` or `en`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PluginManifestI18n {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub nav_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendConfig {
    pub exec: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiConfig {
    pub entry: String,
    pub element: String,
    #[serde(default)]
    pub routes: Vec<String>,
    pub nav: Option<NavConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavConfig {
    pub title: String,
    pub icon: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PluginCapabilities {
    #[serde(default)]
    pub filesystem_read: Vec<String>,
    #[serde(default)]
    pub filesystem_write: Vec<String>,
    #[serde(default)]
    pub jobs: Vec<String>,
    #[serde(default)]
    pub resources_read: Vec<String>,
    #[serde(default)]
    pub resources_action: Vec<String>,
    #[serde(default)]
    pub network: bool,
}

impl PluginManifest {
    pub fn parse_and_validate(content: &str) -> Result<Self, PluginSdkError> {
        let manifest: PluginManifest =
            toml::from_str(content).map_err(|e| PluginSdkError::ManifestParse(e.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), PluginSdkError> {
        // 1. Validate ID (alphanumeric, dot, underscore, hyphen; no path traversal characters)
        if self.id.is_empty() {
            return Err(PluginSdkError::ManifestValidation(
                "Plugin id cannot be empty".to_string(),
            ));
        }
        if !self
            .id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
            || self.id.contains("..")
        {
            return Err(PluginSdkError::ManifestValidation(format!(
                "Invalid plugin id '{}': must contain only alphanumeric, dot, underscore, or hyphen",
                self.id
            )));
        }

        // 2. Validate API version (must be "1" for SPEC v1)
        if self.api_version != "1" {
            return Err(PluginSdkError::ManifestValidation(format!(
                "Unsupported api_version '{}': expected '1'",
                self.api_version
            )));
        }

        // 3. Validate backend exec path if present (relative path, no traversal)
        if let Some(backend) = &self.backend {
            if backend.exec.is_empty() {
                return Err(PluginSdkError::ManifestValidation(
                    "backend.exec cannot be empty".to_string(),
                ));
            }
            if backend.exec.starts_with('/') || backend.exec.contains("..") {
                return Err(PluginSdkError::ManifestValidation(format!(
                    "backend.exec '{}' must be a relative path without '..'",
                    backend.exec
                )));
            }
        }

        // 4. Validate UI entry path if present (relative path, no traversal)
        if let Some(ui) = &self.ui {
            if ui.entry.is_empty() {
                return Err(PluginSdkError::ManifestValidation(
                    "ui.entry cannot be empty".to_string(),
                ));
            }
            if ui.entry.starts_with('/') || ui.entry.contains("..") {
                return Err(PluginSdkError::ManifestValidation(format!(
                    "ui.entry '{}' must be a relative path without '..'",
                    ui.entry
                )));
            }
            if ui.element.is_empty() {
                return Err(PluginSdkError::ManifestValidation(
                    "ui.element cannot be empty".to_string(),
                ));
            }
            let mut seen_routes = std::collections::HashSet::new();
            for route in &ui.routes {
                let valid_shape = route.starts_with('/')
                    && route.len() > 1
                    && !route.contains("..")
                    && !route.contains('?')
                    && !route.contains('#')
                    && !route.chars().any(char::is_whitespace)
                    && route.trim_end_matches('/') == route;
                if !valid_shape {
                    return Err(PluginSdkError::ManifestValidation(format!(
                        "ui.routes entry '{route}' must be an absolute normalized path without query, fragment, whitespace, or '..'"
                    )));
                }
                let reserved = [
                    "/login",
                    "/setup",
                    "/register",
                    "/jobs",
                    "/plugins",
                    "/settings",
                    "/resources",
                    "/api",
                    "/health",
                    "/assets",
                    "/icons",
                ];
                let conflicts = reserved
                    .iter()
                    .any(|prefix| route == prefix || route.starts_with(&format!("{prefix}/")))
                    || matches!(
                        route.as_str(),
                        "/manifest.webmanifest" | "/sw.js" | "/favicon.ico"
                    );
                if conflicts {
                    return Err(PluginSdkError::ManifestValidation(format!(
                        "ui.routes entry '{route}' conflicts with a reserved host route"
                    )));
                }
                if !seen_routes.insert(route.as_str()) {
                    return Err(PluginSdkError::ManifestValidation(format!(
                        "ui.routes contains duplicate route '{route}'"
                    )));
                }
            }
            if let Some(nav) = &ui.nav {
                if nav.title.trim().is_empty() {
                    return Err(PluginSdkError::ManifestValidation(
                        "ui.nav.title cannot be empty".to_string(),
                    ));
                }
                if nav.icon.trim().is_empty()
                    || !nav
                        .icon
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                {
                    return Err(PluginSdkError::ManifestValidation(
                        "ui.nav.icon must contain lowercase letters, digits, or hyphen".to_string(),
                    ));
                }
                if ui.routes.is_empty() {
                    return Err(PluginSdkError::ManifestValidation(
                        "ui.nav requires at least one ui.routes entry".to_string(),
                    ));
                }
            }
        }

        // 6. Validate localized metadata (supported locales, non-empty, bounded length)
        for (locale, meta) in &self.i18n {
            if !matches!(locale.as_str(), "ja" | "en") {
                return Err(PluginSdkError::ManifestValidation(format!(
                    "Unsupported i18n locale '{locale}': expected 'ja' or 'en'"
                )));
            }
            for (field, value) in [
                ("name", &meta.name),
                ("description", &meta.description),
                ("nav_title", &meta.nav_title),
            ] {
                if let Some(text) = value {
                    if text.trim().is_empty() {
                        return Err(PluginSdkError::ManifestValidation(format!(
                            "i18n.{locale}.{field} cannot be empty"
                        )));
                    }
                    if text.chars().count() > 500 {
                        return Err(PluginSdkError::ManifestValidation(format!(
                            "i18n.{locale}.{field} exceeds 500 characters"
                        )));
                    }
                }
            }
        }

        Ok(())
    }
}

// -----------------------------------------------------------------------------
// JSON-RPC 2.0 Protocol (SPEC.md §13.3)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcRequest {
    pub jsonrpc: String,
    pub id: Option<serde_json::Value>,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
}

impl RpcRequest {
    pub fn new(
        id: impl Into<serde_json::Value>,
        method: impl Into<String>,
        params: Option<serde_json::Value>,
    ) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id: Some(id.into()),
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcNotification {
    pub jsonrpc: String,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
}

impl RpcNotification {
    pub fn new(method: impl Into<String>, params: Option<serde_json::Value>) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcResponse {
    pub jsonrpc: String,
    pub id: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl RpcResponse {
    pub fn success(id: Option<serde_json::Value>, result: serde_json::Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn error(id: Option<serde_json::Value>, error: RpcError) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            result: None,
            error: Some(error),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>, data: Option<serde_json::Value>) -> Self {
        Self {
            code,
            message: message.into(),
            data,
        }
    }

    // Standard JSON-RPC 2.0 error codes
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const INTERNAL_ERROR: i64 = -32603;

    // Custom mop error codes
    pub const TIMEOUT: i64 = -32000;
    pub const UNAUTHORIZED: i64 = -32001;
    pub const ACTION_NOT_ALLOWED: i64 = -32002;
    pub const CAPABILITY_REQUIRED: i64 = -32003;

    pub fn internal_error(message: impl Into<String>) -> Self {
        Self::new(Self::INTERNAL_ERROR, message, None)
    }

    pub fn method_not_found(message: impl Into<String>) -> Self {
        Self::new(Self::METHOD_NOT_FOUND, message, None)
    }

    pub fn parse_error(message: impl Into<String>) -> Self {
        Self::new(Self::PARSE_ERROR, message, None)
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(Self::INVALID_PARAMS, message, None)
    }
}

// -----------------------------------------------------------------------------
// Standard RPC Method Parameter & Result Types (SPEC.md §13.3)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitializeParams {
    pub capabilities: PluginCapabilities,
    pub settings: serde_json::Value,
    pub api_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginJobInfo {
    pub kind: String,
    pub title: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DescribeResult {
    pub jobs: Vec<PluginJobInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_meta: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorCheck {
    pub name: String,
    pub status: String, // "ok", "warn", "error"
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorResult {
    pub checks: Vec<DoctorCheck>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobSubmitParams {
    pub job_id: String,
    pub kind: String,
    pub params: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobCancelParams {
    pub job_id: String,
}

// -----------------------------------------------------------------------------
// Plugin Runtime Status (SPEC.md §13.3 status RPC)
// -----------------------------------------------------------------------------

/// Snapshot returned by the read-only `status` RPC.
///
/// `watching` is derived from the number of directories actually registered
/// with the OS watcher (not the configured count). `last_event_at` stays
/// `None` until the watcher observes a relevant filesystem event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginStatus {
    /// Whether the plugin is actively monitoring at least one directory.
    pub watching: bool,
    /// Number of watch directories successfully registered with the OS.
    pub watched_dirs: usize,
    /// UTC RFC 3339 timestamp of the most recent observed filesystem event.
    pub last_event_at: Option<String>,
    /// Number of successful input conversions since process start.
    pub files_processed: u64,
    /// UTC RFC 3339 accumulation start time (process start).
    pub started_at: String,
    /// Watch-related failure description, if any.
    pub error: Option<String>,
}

/// Shared, thread-safe runtime statistics used by the watcher, the worker
/// pool and the read-only `status` RPC so that all three observe one counter
/// set and never double-count.
#[derive(Debug, Clone, Default)]
pub struct RuntimeStatus {
    inner: Arc<std::sync::Mutex<RuntimeStatusInner>>,
}

#[derive(Debug)]
struct RuntimeStatusInner {
    started_at: DateTime<Utc>,
    watched_dirs: usize,
    error: Option<String>,
    last_event_at: Option<DateTime<Utc>>,
    files_processed: u64,
}

impl Default for RuntimeStatusInner {
    fn default() -> Self {
        Self {
            started_at: Utc::now(),
            watched_dirs: 0,
            error: None,
            last_event_at: None,
            files_processed: 0,
        }
    }
}

impl RuntimeStatus {
    /// Create a fresh tracker; accumulation starts at the current time.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(std::sync::Mutex::new(RuntimeStatusInner::default())),
        }
    }

    /// Record the number of directories actually watched and an optional
    /// failure explaining why some configured directories were not watched.
    pub fn set_watch_state(&self, watched_dirs: usize, error: Option<String>) {
        if let Ok(mut g) = self.inner.lock() {
            g.watched_dirs = watched_dirs;
            g.error = error;
        }
    }

    /// Record a runtime watch failure (e.g. an error from the notify stream).
    pub fn report_watch_error(&self, message: impl Into<String>) {
        if let Ok(mut g) = self.inner.lock() {
            g.error = Some(message.into());
        }
    }

    /// Record a relevant filesystem event at the current time.
    pub fn record_event(&self) {
        self.record_event_at(Utc::now());
    }

    /// Record a relevant filesystem event at an explicit time (testability).
    pub fn record_event_at(&self, at: DateTime<Utc>) {
        if let Ok(mut g) = self.inner.lock() {
            g.last_event_at = Some(at);
        }
    }

    /// Count one successfully processed input file.
    pub fn record_success(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.files_processed = g.files_processed.saturating_add(1);
        }
    }

    /// Take an immutable snapshot of the current runtime state.
    pub fn snapshot(&self) -> PluginStatus {
        let g = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        PluginStatus {
            watching: g.watched_dirs > 0,
            watched_dirs: g.watched_dirs,
            last_event_at: g.last_event_at.map(|t| t.to_rfc3339()),
            files_processed: g.files_processed,
            started_at: g.started_at.to_rfc3339(),
            error: g.error.clone(),
        }
    }
}

// Plugin -> Host Notifications
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobAutoStartParams {
    pub job_id: String,
    pub kind: String,
    #[serde(default)]
    pub params: serde_json::Value,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobProgressParams {
    pub job_id: String,
    pub percent: u8,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobLogParams {
    pub job_id: String,
    pub level: String, // "info", "warn", "error"
    pub message: String,
    #[serde(default = "Utc::now")]
    pub ts: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobFinishedParams {
    pub job_id: String,
    pub status: String, // "completed", "failed", "cancelled"
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_status_serializes_all_fields() {
        let status = PluginStatus {
            watching: true,
            watched_dirs: 2,
            last_event_at: Some("2026-09-07T02:00:00+00:00".to_string()),
            files_processed: 4,
            started_at: "2026-09-07T01:00:00+00:00".to_string(),
            error: None,
        };

        let v = serde_json::to_value(&status).unwrap();
        assert_eq!(v["watching"], true);
        assert_eq!(v["watched_dirs"], 2);
        assert_eq!(v["files_processed"], 4);
        assert_eq!(v["last_event_at"], "2026-09-07T02:00:00+00:00");
        assert_eq!(v["started_at"], "2026-09-07T01:00:00+00:00");
        assert!(v.get("error").unwrap().is_null());

        let back: PluginStatus = serde_json::from_value(v).unwrap();
        assert_eq!(back, status);
    }

    #[test]
    fn runtime_status_default_snapshot() {
        let status = RuntimeStatus::new().snapshot();
        assert!(!status.watching);
        assert_eq!(status.watched_dirs, 0);
        assert!(status.last_event_at.is_none());
        assert_eq!(status.files_processed, 0);
        assert!(status.error.is_none());
        assert!(DateTime::parse_from_rfc3339(&status.started_at).is_ok());
    }

    #[test]
    fn runtime_status_tracks_watch_state_events_and_counts() {
        let rs = RuntimeStatus::new();
        assert_eq!(rs.snapshot().watched_dirs, 0);

        rs.set_watch_state(2, None);
        let snapshot = rs.snapshot();
        assert!(snapshot.watching);
        assert_eq!(snapshot.watched_dirs, 2);
        assert!(snapshot.last_event_at.is_none());

        let event_at = DateTime::parse_from_rfc3339("2026-09-07T03:04:05+00:00")
            .unwrap()
            .with_timezone(&Utc);
        rs.record_event_at(event_at);
        rs.record_success();
        rs.record_success();

        let snapshot = rs.snapshot();
        assert_eq!(snapshot.files_processed, 2);
        let parsed =
            DateTime::parse_from_rfc3339(snapshot.last_event_at.as_deref().unwrap()).unwrap();
        assert_eq!(parsed, event_at);
    }

    #[test]
    fn runtime_status_watch_failure_clears_watching() {
        let rs = RuntimeStatus::new();
        rs.set_watch_state(
            0,
            Some("watch directory does not exist: /var/lib/mop/manga/incoming".to_string()),
        );
        let snapshot = rs.snapshot();
        assert!(!snapshot.watching);
        assert_eq!(snapshot.watched_dirs, 0);
        assert!(snapshot
            .error
            .as_deref()
            .unwrap()
            .contains("does not exist"));

        rs.report_watch_error("notify error: watcher stream broken");
        assert!(rs
            .snapshot()
            .error
            .as_deref()
            .unwrap()
            .contains("notify error"));
    }

    fn manifest_with_i18n(i18n: &str) -> String {
        format!(
            r#"
id = "mop.demo"
name = "Demo Plugin"
version = "1.0.0"
api_version = "1"

{i18n}
"#
        )
    }

    #[test]
    fn manifest_without_i18n_still_parses() {
        let manifest = PluginManifest::parse_and_validate(&manifest_with_i18n("")).unwrap();
        assert!(manifest.i18n.is_empty());
    }

    #[test]
    fn manifest_with_ja_and_en_i18n_parses() {
        let manifest = PluginManifest::parse_and_validate(&manifest_with_i18n(
            r#"
[i18n.ja]
name = "デモプラグイン"
description = "説明"
nav_title = "デモ"

[i18n.en]
name = "Demo Plugin"
"#,
        ))
        .unwrap();
        let ja = manifest.i18n.get("ja").unwrap();
        assert_eq!(ja.name.as_deref(), Some("デモプラグイン"));
        assert_eq!(ja.description.as_deref(), Some("説明"));
        assert_eq!(ja.nav_title.as_deref(), Some("デモ"));
        assert_eq!(
            manifest.i18n.get("en").unwrap().name.as_deref(),
            Some("Demo Plugin")
        );
    }

    #[test]
    fn manifest_rejects_unsupported_i18n_locale() {
        let err = PluginManifest::parse_and_validate(&manifest_with_i18n(
            r#"
[i18n.fr]
name = "Démo"
"#,
        ))
        .unwrap_err();
        assert!(err.to_string().contains("Unsupported i18n locale"));
    }

    #[test]
    fn manifest_rejects_empty_i18n_value() {
        let err = PluginManifest::parse_and_validate(&manifest_with_i18n(
            r#"
[i18n.ja]
name = "   "
"#,
        ))
        .unwrap_err();
        assert!(err.to_string().contains("cannot be empty"));
    }

    #[test]
    fn manifest_rejects_overlong_i18n_value() {
        let too_long = "a".repeat(501);
        let err = PluginManifest::parse_and_validate(&manifest_with_i18n(&format!(
            r#"
[i18n.en]
name = "{too_long}"
"#
        )))
        .unwrap_err();
        assert!(err.to_string().contains("exceeds 500 characters"));
    }
}
