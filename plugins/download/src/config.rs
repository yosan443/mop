use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

fn lexiclean(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

fn normalize(p: &Path) -> PathBuf {
    if p.exists() {
        p.canonicalize().unwrap_or_else(|_| lexiclean(p))
    } else {
        lexiclean(p)
    }
}

pub const DEFAULT_DOWNLOAD_DIR: &str = "/var/lib/mop/downloads";
pub const ALLOWED_DOWNLOAD_ROOT: &str = "/var/lib/mop/downloads";
pub const DEFAULT_MAX_FILE_SIZE_MIB: u64 = 4096;
pub const DEFAULT_TIMEOUT_SECS: u64 = 600;

fn default_download_dir() -> PathBuf {
    PathBuf::from(DEFAULT_DOWNLOAD_DIR)
}

/// Runtime configuration for mop-plugin-download.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadConfig {
    pub download_dir: PathBuf,
    pub overwrite: bool,
    pub max_file_size_mib: u64,
    pub allow_private_networks: bool,
    pub timeout_secs: u64,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        DownloadConfig {
            download_dir: default_download_dir(),
            overwrite: false,
            max_file_size_mib: DEFAULT_MAX_FILE_SIZE_MIB,
            allow_private_networks: false,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
        }
    }
}

impl DownloadConfig {
    pub fn validate_layout(&self) -> Result<(), String> {
        if self.max_file_size_mib == 0 {
            return Err("max_file_size_mib must be at least 1".to_string());
        }
        if self.timeout_secs == 0 {
            return Err("timeout_secs must be at least 1".to_string());
        }
        if !self.download_dir.is_absolute() {
            return Err(format!(
                "download_dir ({}) must be an absolute path",
                self.download_dir.display()
            ));
        }

        let allowed_root = normalize(std::path::Path::new(ALLOWED_DOWNLOAD_ROOT));
        let dir_norm = normalize(&self.download_dir);
        if !dir_norm.starts_with(&allowed_root) {
            return Err(format!(
                "download_dir ({}) must be inside {}",
                dir_norm.display(),
                allowed_root.display()
            ));
        }

        if self.download_dir.exists() {
            let canonical_dir = self
                .download_dir
                .canonicalize()
                .map_err(|e| format!("cannot canonicalize download_dir: {e}"))?;
            let canonical_root = allowed_root
                .canonicalize()
                .unwrap_or_else(|_| allowed_root.clone());
            if !canonical_dir.starts_with(&canonical_root) {
                return Err(format!(
                    "download_dir ({}) escapes {} after resolving symlinks",
                    canonical_dir.display(),
                    canonical_root.display()
                ));
            }
        }

        Ok(())
    }

    pub fn max_file_size_bytes(&self) -> u64 {
        self.max_file_size_mib.saturating_mul(1024 * 1024)
    }

    /// JSON Schema definition for config.schema RPC
    pub fn json_schema() -> serde_json::Value {
        serde_json::json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "DownloadConfig",
            "type": "object",
            "properties": {
                "download_dir": {
                    "type": "string",
                    "format": "path",
                    "default": DEFAULT_DOWNLOAD_DIR,
                    "title": "Download directory",
                    "description": "Destination directory for downloaded files (must stay inside /var/lib/mop/downloads)"
                },
                "overwrite": {
                    "type": "boolean",
                    "default": false,
                    "title": "Overwrite",
                    "description": "Overwrite an existing destination file instead of failing"
                },
                "max_file_size_mib": {
                    "type": "integer",
                    "minimum": 1,
                    "default": DEFAULT_MAX_FILE_SIZE_MIB,
                    "title": "Max file size (MiB)",
                    "description": "Maximum size of a single download in mebibytes"
                },
                "allow_private_networks": {
                    "type": "boolean",
                    "default": false,
                    "title": "Allow private networks",
                    "description": "Allow loopback and private network destinations (link-local addresses stay blocked)"
                },
                "timeout_secs": {
                    "type": "integer",
                    "minimum": 1,
                    "default": DEFAULT_TIMEOUT_SECS,
                    "title": "Idle timeout (seconds)",
                    "description": "Maximum time to wait without receiving data before failing the download"
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_defaults_and_schema() {
        let cfg = DownloadConfig::default();
        assert_eq!(cfg.download_dir, PathBuf::from(DEFAULT_DOWNLOAD_DIR));
        assert!(!cfg.overwrite);
        assert_eq!(cfg.max_file_size_mib, DEFAULT_MAX_FILE_SIZE_MIB);
        assert!(!cfg.allow_private_networks);
        assert_eq!(cfg.timeout_secs, DEFAULT_TIMEOUT_SECS);
        assert!(cfg.validate_layout().is_ok());

        let cfg_value = serde_json::to_value(&cfg).unwrap();
        let schema = DownloadConfig::json_schema();
        let props = schema.get("properties").unwrap().as_object().unwrap();
        for key in cfg_value.as_object().unwrap().keys() {
            assert!(
                props.contains_key(key),
                "schema must describe every config field, missing: {key}"
            );
        }
        assert_eq!(props["download_dir"]["format"], "path");
    }

    #[test]
    fn test_deserialization_preserves_explicit_settings() {
        let input = serde_json::json!({
            "download_dir": "/var/lib/mop/downloads/sub",
            "overwrite": true,
            "max_file_size_mib": 128,
            "allow_private_networks": true,
            "timeout_secs": 30,
        });
        let cfg: DownloadConfig = serde_json::from_value(input).unwrap();
        assert_eq!(
            cfg.download_dir,
            PathBuf::from("/var/lib/mop/downloads/sub")
        );
        assert!(cfg.overwrite);
        assert_eq!(cfg.max_file_size_mib, 128);
        assert!(cfg.allow_private_networks);
        assert_eq!(cfg.timeout_secs, 30);
        assert!(cfg.validate_layout().is_ok());
    }

    #[test]
    fn test_layout_rejects_outside_root_and_traversal() {
        let mut cfg = DownloadConfig::default();
        for bad in [
            "/srv/downloads",
            "/var/lib/mop/downloads/../manga",
            "/var/lib/mop/downloads-evil",
            "relative/downloads",
            "/",
        ] {
            cfg.download_dir = PathBuf::from(bad);
            assert!(
                cfg.validate_layout().is_err(),
                "expected rejection for {bad}"
            );
        }

        cfg.download_dir = PathBuf::from("/var/lib/mop/downloads/./nested");
        assert!(cfg.validate_layout().is_ok());
    }

    #[test]
    fn test_layout_rejects_zero_limits() {
        let mut cfg = DownloadConfig::default();
        cfg.max_file_size_mib = 0;
        assert!(cfg.validate_layout().is_err());

        let mut cfg = DownloadConfig::default();
        cfg.timeout_secs = 0;
        assert!(cfg.validate_layout().is_err());
    }

    #[test]
    fn test_layout_accepts_allowed_root_itself() {
        let mut cfg = DownloadConfig::default();
        cfg.download_dir = PathBuf::from(ALLOWED_DOWNLOAD_ROOT);
        assert!(cfg.validate_layout().is_ok());
    }
}
