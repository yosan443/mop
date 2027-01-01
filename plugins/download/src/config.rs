use std::path::PathBuf;

use mop_plugin_sdk::path_policy::validate_existing_dir;
use serde::{Deserialize, Serialize};

pub const DEFAULT_DOWNLOAD_DIR: &str = "/var/lib/mop/downloads";
pub const DEFAULT_MAX_FILE_SIZE_MIB: u64 = 4096;
pub const DEFAULT_TIMEOUT_SECS: u64 = 600;

/// Debug builds honor a test-only override so end-to-end tests never touch
/// production directories. Release builds always use the fixed default.
pub fn managed_root() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Ok(value) = std::env::var("MOP_TEST_DOWNLOAD_MANAGED_ROOT") {
        if !value.trim().is_empty() {
            return PathBuf::from(value);
        }
    }
    PathBuf::from(DEFAULT_DOWNLOAD_DIR)
}

fn default_download_dir() -> PathBuf {
    managed_root()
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
    /// Validate settings. `download_dir` must already exist, may live outside
    /// the managed root, and is checked against the strict path policy (no
    /// symlinks, no protected system directories, no automatic creation).
    pub fn validate_layout(&self) -> Result<(), String> {
        if self.max_file_size_mib == 0 {
            return Err("max_file_size_mib must be at least 1".to_string());
        }
        if self.timeout_secs == 0 {
            return Err("timeout_secs must be at least 1".to_string());
        }
        validate_existing_dir(&self.download_dir).map_err(|e| format!("download_dir: {e}"))?;
        Ok(())
    }

    pub fn max_file_size_bytes(&self) -> u64 {
        self.max_file_size_mib.saturating_mul(1024 * 1024)
    }

    /// JSON Schema definition for config.schema RPC.
    pub fn json_schema() -> serde_json::Value {
        let default_dir = managed_root().to_string_lossy().into_owned();
        serde_json::json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "DownloadConfig",
            "title_ja": "ダウンロード設定",
            "type": "object",
            "properties": {
                "download_dir": {
                    "type": "string",
                    "format": "path",
                    "default": default_dir,
                    "title": "Download directory",
                    "description": "Existing destination directory for downloaded files. External directories are allowed when already present, writable by the plugin user, free of symlinks, and not protected system locations. The directory is never created automatically.",
                    "title_ja": "ダウンロード先ディレクトリ",
                    "description_ja": "ダウンロードしたファイルの保存先。既存のディレクトリで、プラグインユーザーが書き込め、シンボリックリンクを含まず、保護されたシステム領域でなければ外部パスも指定できます。ディレクトリは自動作成されません。"
                },
                "overwrite": {
                    "type": "boolean",
                    "default": false,
                    "title": "Overwrite",
                    "description": "Overwrite an existing destination file instead of failing",
                    "title_ja": "上書き",
                    "description_ja": "既存の保存先ファイルを上書きする（失敗にしない）"
                },
                "max_file_size_mib": {
                    "type": "integer",
                    "minimum": 1,
                    "default": DEFAULT_MAX_FILE_SIZE_MIB,
                    "title": "Max file size (MiB)",
                    "description": "Maximum size of a single download in mebibytes",
                    "title_ja": "最大ファイルサイズ (MiB)",
                    "description_ja": "1 回のダウンロードの最大サイズ（MiB）"
                },
                "allow_private_networks": {
                    "type": "boolean",
                    "default": false,
                    "title": "Allow private networks",
                    "description": "Allow loopback and private network destinations (link-local addresses stay blocked)",
                    "title_ja": "プライベートネットワークを許可",
                    "description_ja": "ループバックおよびプライベートネットワーク宛先を許可（リンクローカルは常に拒否）"
                },
                "timeout_secs": {
                    "type": "integer",
                    "minimum": 1,
                    "default": DEFAULT_TIMEOUT_SECS,
                    "title": "Idle timeout (seconds)",
                    "description": "Maximum time to wait without receiving data before failing the download",
                    "title_ja": "アイドルタイムアウト (秒)",
                    "description_ja": "データを受信しない状態が続いた場合にダウンロードを失敗させるまでの時間"
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn test_config_defaults_and_schema() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = DownloadConfig::default();
        cfg.download_dir = tmp.path().join("out");
        fs::create_dir(&cfg.download_dir).unwrap();
        assert!(!cfg.overwrite);
        assert_eq!(cfg.max_file_size_mib, DEFAULT_MAX_FILE_SIZE_MIB);
        assert!(!cfg.allow_private_networks);
        assert_eq!(cfg.timeout_secs, DEFAULT_TIMEOUT_SECS);
        assert!(cfg.validate_layout().is_ok());

        let cfg_value = serde_json::to_value(&cfg).unwrap();
        let schema = DownloadConfig::json_schema();
        let props = schema.get("properties").unwrap().as_object().unwrap();
        for key in cfg_value.as_object().unwrap().keys() {
            assert!(props.contains_key(key), "schema missing {key}");
        }
        assert_eq!(props["download_dir"]["format"], "path");
    }

    #[test]
    fn test_accepts_existing_external_and_managed_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let external = tmp.path().join("media");
        fs::create_dir(&external).unwrap();
        let mut cfg = DownloadConfig::default();
        cfg.download_dir = external.clone();
        assert!(cfg.validate_layout().is_ok());
        cfg.download_dir = managed_root().join("downloads");
        if cfg.download_dir.exists() {
            assert!(cfg.validate_layout().is_ok());
        }
    }

    #[test]
    fn test_rejects_missing_without_creating_and_zero_limits() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("missing");
        let mut cfg = DownloadConfig::default();
        cfg.download_dir = missing.clone();
        assert!(cfg.validate_layout().is_err());
        assert!(!missing.exists());

        cfg.download_dir = tmp.path().to_path_buf();
        cfg.max_file_size_mib = 0;
        assert!(cfg.validate_layout().is_err());
        cfg.max_file_size_mib = 1;
        cfg.timeout_secs = 0;
        assert!(cfg.validate_layout().is_err());
    }

    #[test]
    fn test_rejects_traversal_symlink_and_protected_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = tmp.path().join("link");
        symlink(&real, &link).unwrap();
        let mut cfg = DownloadConfig::default();
        for bad in [
            PathBuf::from("/etc"),
            PathBuf::from("/"),
            PathBuf::from("/home"),
            PathBuf::from("relative/downloads"),
            PathBuf::from("/tmp/../etc"),
            link,
        ] {
            cfg.download_dir = bad.clone();
            assert!(cfg.validate_layout().is_err(), "accepted {}", bad.display());
        }
    }

    #[test]
    fn test_deserialization_preserves_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let input = serde_json::json!({
            "download_dir": tmp.path().to_string_lossy(),
            "overwrite": true,
            "max_file_size_mib": 128,
            "allow_private_networks": true,
            "timeout_secs": 30,
        });
        let cfg: DownloadConfig = serde_json::from_value(input).unwrap();
        assert!(cfg.overwrite);
        assert_eq!(cfg.max_file_size_mib, 128);
        assert!(cfg.validate_layout().is_ok());
    }
}
