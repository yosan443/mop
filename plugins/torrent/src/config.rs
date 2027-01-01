use std::path::{Path, PathBuf};

use mop_plugin_sdk::path_policy::validate_existing_dir;
use serde::{Deserialize, Serialize};

pub const TORRENTS_ROOT: &str = "/var/lib/mop/torrents";
pub const DEFAULT_LISTEN_PORT: u16 = 4240;

/// Managed root for torrent state. Debug builds honor a test-only override
/// so end-to-end tests never touch production directories.
pub fn managed_root() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Ok(value) = std::env::var("MOP_TEST_TORRENT_MANAGED_ROOT") {
        if !value.trim().is_empty() {
            return PathBuf::from(value);
        }
    }
    PathBuf::from(TORRENTS_ROOT)
}

fn default_listen_port() -> u16 {
    #[cfg(debug_assertions)]
    if let Ok(value) = std::env::var("MOP_TEST_TORRENT_LISTEN_PORT") {
        if let Ok(port) = value.trim().parse::<u16>() {
            return port;
        }
    }
    DEFAULT_LISTEN_PORT
}

fn default_download_dir() -> PathBuf {
    managed_root().join("output")
}

fn default_state_dir() -> PathBuf {
    managed_root().join("state")
}

/// Runtime configuration for mop-plugin-torrent.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TorrentConfig {
    pub download_dir: PathBuf,
    pub state_dir: PathBuf,
    pub listen_port: u16,
    pub enable_dht: bool,
    pub enable_utp: bool,
    pub allow_private_networks: bool,
    pub completed_dir: Option<PathBuf>,
}

impl Default for TorrentConfig {
    fn default() -> Self {
        TorrentConfig {
            download_dir: default_download_dir(),
            state_dir: default_state_dir(),
            listen_port: default_listen_port(),
            enable_dht: true,
            enable_utp: true,
            allow_private_networks: false,
            completed_dir: None,
        }
    }
}

impl TorrentConfig {
    /// Validate that both directories already exist and are safe. `state_dir`
    /// must stay under the managed root; `download_dir` may be an existing
    /// external directory subject to the strict path policy (no symlinks,
    /// no protected system directories, no automatic creation).
    pub fn validate_layout_in_root(&self, root: &Path) -> Result<(), String> {
        let root_canon = validate_existing_dir(root)
            .map_err(|e| format!("managed torrent root {} must exist: {e}", root.display()))?;

        let state =
            validate_existing_dir(&self.state_dir).map_err(|e| format!("state_dir: {e}"))?;
        if !state.starts_with(&root_canon) {
            return Err(format!(
                "state_dir ({}) must be inside {}",
                state.display(),
                root_canon.display()
            ));
        }

        let download =
            validate_existing_dir(&self.download_dir).map_err(|e| format!("download_dir: {e}"))?;
        if download.starts_with(&state) || state.starts_with(&download) {
            return Err(format!(
                "download_dir ({}) and state_dir ({}) must not overlap",
                download.display(),
                state.display()
            ));
        }
        if let Some(completed) = &self.completed_dir {
            let completed =
                validate_existing_dir(completed).map_err(|e| format!("completed_dir: {e}"))?;
            if completed.starts_with(&download)
                || download.starts_with(&completed)
                || completed.starts_with(&state)
                || state.starts_with(&completed)
            {
                return Err(format!(
                    "completed_dir ({}) must not overlap download_dir ({}) or state_dir ({})",
                    completed.display(),
                    download.display(),
                    state.display()
                ));
            }
        }
        Ok(())
    }

    /// JSON Schema definition for config.schema RPC.
    pub fn json_schema() -> serde_json::Value {
        let root = managed_root();
        let default_download = root.join("output").to_string_lossy().into_owned();
        let default_state = root.join("state").to_string_lossy().into_owned();
        serde_json::json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "TorrentConfig",
            "title_ja": "Torrent 設定",
            "type": "object",
            "properties": {
                "download_dir": {
                    "type": "string",
                    "format": "path",
                    "default": default_download,
                    "title": "Download directory",
                    "description": "Existing destination directory for downloaded files. External directories are allowed when already present, writable by the plugin user, free of symlinks, and not protected system locations. The directory is never created automatically.",
                    "title_ja": "ダウンロード先ディレクトリ",
                    "description_ja": "ダウンロードしたファイルの保存先。既存のディレクトリで、プラグインユーザーが書き込め、シンボリックリンクを含まず、保護されたシステム領域でなければ外部パスも指定できます。ディレクトリは自動作成されません。"
                },
                "state_dir": {
                    "type": "string",
                    "format": "path",
                    "default": default_state,
                    "title": "State directory",
                    "description": "Existing directory for librqbit session persistence (must be inside the managed torrents root and must not overlap download_dir; never created automatically)",
                    "title_ja": "状態ディレクトリ",
                    "description_ja": "librqbit のセッション保存用の既存ディレクトリ（管理対象の torrents ルート内にあり、download_dir と重複してはなりません。自動作成されません）"
                },
                "listen_port": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": 65535,
                    "default": default_listen_port(),
                    "title": "Listen port",
                    "description": "BitTorrent peer listen port (0 lets the OS choose a free port)",
                    "title_ja": "待受ポート",
                    "description_ja": "BitTorrent ピアの待受ポート（0 で OS が空きポートを自動選択）"
                },
                "enable_dht": {
                    "type": "boolean",
                    "default": true,
                    "title": "Enable DHT",
                    "description": "Enable the DHT for peer discovery",
                    "title_ja": "DHT を有効にする",
                    "description_ja": "ピア探索のため DHT を有効にする"
                },
                "enable_utp": {
                    "type": "boolean",
                    "default": true,
                    "title": "Enable uTP",
                    "description": "Enable uTP peer connections in addition to TCP. Disable for TCP-only compatibility.",
                    "title_ja": "uTP を有効にする",
                    "description_ja": "TCP に加えて uTP のピア接続を有効にする。TCP のみの互換性が必要なら無効にする"
                },
                "allow_private_networks": {
                    "type": "boolean",
                    "default": false,
                    "title": "Allow private networks",
                    "description": "Allow fetching .torrent URLs from loopback/private networks (link-local stays blocked)",
                    "title_ja": "プライベートネットワークを許可",
                    "description_ja": "ループバック・プライベートネットワークから .torrent URL を取得することを許可（リンクローカルは拒否）"
                },
                "completed_dir": {
                    "type": ["string", "null"],
                    "format": "path",
                    "default": null,
                    "title": "Completed directory",
                    "description": "Optional existing directory for completed torrent files. Completed files are handed off without deleting or modifying the source used for seeding; existing destination files are never overwritten. Leave empty to disable handoff. The directory is never created automatically.",
                    "title_ja": "完了ファイルの引き渡し先",
                    "description_ja": "完成した torrent ファイルを引き渡す既存の任意ディレクトリ。シード用の元ファイルは削除・変更せず、既存のファイルは上書きしません。空欄で引き渡しを無効化します。ディレクトリは自動作成されません。"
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

    fn workspace() -> (tempfile::TempDir, PathBuf, TorrentConfig) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("torrents");
        let output = root.join("output");
        let state = root.join("state");
        fs::create_dir_all(&output).unwrap();
        fs::create_dir_all(&state).unwrap();
        let cfg = TorrentConfig {
            download_dir: output,
            state_dir: state,
            listen_port: 0,
            enable_dht: false,
            enable_utp: true,
            allow_private_networks: true,
            completed_dir: None,
        };
        (tmp, root, cfg)
    }

    #[test]
    fn test_config_schema_matches_fields_and_defaults() {
        let cfg = TorrentConfig::default();
        assert!(cfg.enable_dht);
        assert!(cfg.enable_utp);
        let schema = TorrentConfig::json_schema();
        let props = schema["properties"].as_object().unwrap();
        let value = serde_json::to_value(&cfg).unwrap();
        for key in value.as_object().unwrap().keys() {
            assert!(props.contains_key(key), "schema missing {key}");
        }
        assert_eq!(props["download_dir"]["format"], "path");
        assert_eq!(props["state_dir"]["format"], "path");
        assert_eq!(props["enable_utp"]["default"], true);
        assert_eq!(props["completed_dir"]["default"], serde_json::Value::Null);
        assert_eq!(
            props["completed_dir"]["type"],
            serde_json::json!(["string", "null"])
        );
    }

    #[test]
    fn test_validate_accepts_existing_managed_and_external_dirs() {
        let (tmp, root, mut cfg) = workspace();
        assert!(cfg.validate_layout_in_root(&root).is_ok());

        let external = tmp.path().join("external-media");
        fs::create_dir(&external).unwrap();
        cfg.download_dir = external.clone();
        assert!(cfg.validate_layout_in_root(&root).is_ok());
        assert_eq!(cfg.download_dir, external);
    }

    #[test]
    fn test_validate_rejects_missing_directories_without_creating_them() {
        let (tmp, root, mut cfg) = workspace();
        let missing = tmp.path().join("does-not-exist");
        cfg.download_dir = missing.clone();
        assert!(cfg.validate_layout_in_root(&root).is_err());
        assert!(!missing.exists());

        cfg.download_dir = root.join("output");
        cfg.state_dir = root.join("missing-state");
        assert!(cfg.validate_layout_in_root(&root).is_err());
        assert!(!root.join("missing-state").exists());
    }

    #[test]
    fn test_validate_rejects_symlinks_protected_paths_and_state_outside() {
        let (tmp, root, mut cfg) = workspace();
        let real = tmp.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = tmp.path().join("link");
        symlink(&real, &link).unwrap();
        cfg.download_dir = link;
        assert!(cfg.validate_layout_in_root(&root).is_err());

        let outside_state = tmp.path().join("outside-state");
        fs::create_dir(&outside_state).unwrap();
        cfg.download_dir = root.join("output");
        cfg.state_dir = outside_state;
        assert!(cfg.validate_layout_in_root(&root).is_err());

        for bad in ["/", "/etc", "/home", "/var/lib/mop/plugins", "relative"] {
            cfg.download_dir = PathBuf::from(bad);
            cfg.state_dir = root.join("state");
            assert!(
                cfg.validate_layout_in_root(&root).is_err(),
                "accepted {bad}"
            );
        }
    }

    #[test]
    fn test_validate_completed_dir_existing_only_and_non_overlapping() {
        let (tmp, root, mut cfg) = workspace();
        let completed = tmp.path().join("completed");
        fs::create_dir(&completed).unwrap();
        cfg.completed_dir = Some(completed.clone());
        assert!(cfg.validate_layout_in_root(&root).is_ok());
        assert_eq!(cfg.completed_dir, Some(completed));

        let missing = tmp.path().join("missing-completed");
        cfg.completed_dir = Some(missing.clone());
        assert!(cfg.validate_layout_in_root(&root).is_err());
        assert!(!missing.exists());

        cfg.completed_dir = Some(root.join("output").join("nested"));
        fs::create_dir(&root.join("output").join("nested")).unwrap();
        assert!(cfg.validate_layout_in_root(&root).is_err());

        let real = tmp.path().join("real-completed");
        fs::create_dir(&real).unwrap();
        let link = tmp.path().join("link-completed");
        symlink(&real, &link).unwrap();
        cfg.completed_dir = Some(link);
        assert!(cfg.validate_layout_in_root(&root).is_err());
        cfg.completed_dir = Some(PathBuf::from("/etc"));
        assert!(cfg.validate_layout_in_root(&root).is_err());
    }

    #[test]
    fn test_validate_rejects_overlap() {
        let (_tmp, root, mut cfg) = workspace();
        cfg.download_dir = root.join("state").join("nested");
        fs::create_dir_all(&cfg.download_dir).unwrap();
        assert!(cfg.validate_layout_in_root(&root).is_err());
    }
}
