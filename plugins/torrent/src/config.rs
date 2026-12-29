use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::normalize;

pub const TORRENTS_ROOT: &str = "/var/lib/mop/torrents";
pub const DEFAULT_DOWNLOAD_DIR: &str = "/var/lib/mop/torrents/output";
pub const DEFAULT_STATE_DIR: &str = "/var/lib/mop/torrents/state";
pub const DEFAULT_LISTEN_PORT: u16 = 4240;

fn default_download_dir() -> PathBuf {
    PathBuf::from(DEFAULT_DOWNLOAD_DIR)
}

fn default_state_dir() -> PathBuf {
    PathBuf::from(DEFAULT_STATE_DIR)
}

/// Runtime configuration for mop-plugin-torrent.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TorrentConfig {
    pub download_dir: PathBuf,
    pub state_dir: PathBuf,
    pub listen_port: u16,
    pub enable_dht: bool,
    pub allow_private_networks: bool,
}

impl Default for TorrentConfig {
    fn default() -> Self {
        TorrentConfig {
            download_dir: default_download_dir(),
            state_dir: default_state_dir(),
            listen_port: DEFAULT_LISTEN_PORT,
            enable_dht: true,
            allow_private_networks: false,
        }
    }
}

impl TorrentConfig {
    pub fn validate_layout_in_root(&self, root: &Path) -> Result<(), String> {
        let root_norm = normalize(root);

        for (name, dir) in [
            ("download_dir", &self.download_dir),
            ("state_dir", &self.state_dir),
        ] {
            if !dir.is_absolute() {
                return Err(format!(
                    "{name} ({}) must be an absolute path",
                    dir.display()
                ));
            }
            let dir_norm = normalize(dir);
            if !dir_norm.starts_with(&root_norm) {
                return Err(format!(
                    "{name} ({}) must be inside {}",
                    dir_norm.display(),
                    root_norm.display()
                ));
            }
        }

        let download_norm = normalize(&self.download_dir);
        let state_norm = normalize(&self.state_dir);
        if download_norm.starts_with(&state_norm) || state_norm.starts_with(&download_norm) {
            return Err(format!(
                "download_dir ({}) and state_dir ({}) must not overlap",
                download_norm.display(),
                state_norm.display()
            ));
        }

        let root_existing = root_norm.canonicalize().ok();
        for (name, dir) in [
            ("download_dir", &self.download_dir),
            ("state_dir", &self.state_dir),
        ] {
            if dir.exists() {
                let canonical = dir
                    .canonicalize()
                    .map_err(|e| format!("cannot canonicalize {name}: {e}"))?;
                if let Some(root_canon) = &root_existing {
                    if !canonical.starts_with(root_canon) {
                        return Err(format!(
                            "{name} ({}) escapes {} after resolving symlinks",
                            canonical.display(),
                            root_canon.display()
                        ));
                    }
                }
            }
        }

        Ok(())
    }

    /// JSON Schema definition for config.schema RPC
    pub fn json_schema() -> serde_json::Value {
        serde_json::json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "TorrentConfig",
            "type": "object",
            "properties": {
                "download_dir": {
                    "type": "string",
                    "format": "path",
                    "default": DEFAULT_DOWNLOAD_DIR,
                    "title": "Download directory",
                    "description": "Destination directory for downloaded torrent files (inside /var/lib/mop/torrents)"
                },
                "state_dir": {
                    "type": "string",
                    "format": "path",
                    "default": DEFAULT_STATE_DIR,
                    "title": "State directory",
                    "description": "Directory for librqbit session persistence (inside /var/lib/mop/torrents, must not overlap download_dir)"
                },
                "listen_port": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": 65535,
                    "default": DEFAULT_LISTEN_PORT,
                    "title": "Listen port",
                    "description": "BitTorrent peer listen port (0 lets the OS choose a free port)"
                },
                "enable_dht": {
                    "type": "boolean",
                    "default": true,
                    "title": "Enable DHT",
                    "description": "Enable the DHT for peer discovery"
                },
                "allow_private_networks": {
                    "type": "boolean",
                    "default": false,
                    "title": "Allow private networks",
                    "description": "Allow fetching .torrent URLs from loopback/private networks (link-local stays blocked)"
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn validate_layout(cfg: &TorrentConfig) -> Result<(), String> {
        cfg.validate_layout_in_root(Path::new(TORRENTS_ROOT))
    }

    #[test]
    fn test_config_defaults_and_schema() {
        let cfg = TorrentConfig::default();
        assert_eq!(cfg.download_dir, PathBuf::from(DEFAULT_DOWNLOAD_DIR));
        assert_eq!(cfg.state_dir, PathBuf::from(DEFAULT_STATE_DIR));
        assert_eq!(cfg.listen_port, DEFAULT_LISTEN_PORT);
        assert!(cfg.enable_dht);
        assert!(!cfg.allow_private_networks);
        assert!(validate_layout(&cfg).is_ok());

        let cfg_value = serde_json::to_value(&cfg).unwrap();
        let schema = TorrentConfig::json_schema();
        let props = schema.get("properties").unwrap().as_object().unwrap();
        for key in cfg_value.as_object().unwrap().keys() {
            assert!(
                props.contains_key(key),
                "schema must describe every config field, missing: {key}"
            );
        }
        assert_eq!(props["download_dir"]["format"], "path");
        assert_eq!(props["state_dir"]["format"], "path");
    }

    #[test]
    fn test_deserialization_preserves_explicit_settings() {
        let input = serde_json::json!({
            "download_dir": "/var/lib/mop/torrents/files",
            "state_dir": "/var/lib/mop/torrents/state2",
            "listen_port": 6881,
            "enable_dht": false,
            "allow_private_networks": true,
        });
        let cfg: TorrentConfig = serde_json::from_value(input).unwrap();
        assert_eq!(
            cfg.download_dir,
            PathBuf::from("/var/lib/mop/torrents/files")
        );
        assert_eq!(cfg.state_dir, PathBuf::from("/var/lib/mop/torrents/state2"));
        assert_eq!(cfg.listen_port, 6881);
        assert!(!cfg.enable_dht);
        assert!(cfg.allow_private_networks);
        assert!(validate_layout(&cfg).is_ok());
    }

    #[test]
    fn test_layout_rejects_outside_root_and_overlap() {
        let mut cfg = TorrentConfig::default();
        for bad in [
            "/srv/torrents",
            "/var/lib/mop/torrents/../manga",
            "/var/lib/mop/torrents-evil",
            "relative",
        ] {
            cfg.download_dir = PathBuf::from(bad);
            assert!(validate_layout(&cfg).is_err(), "expected reject: {bad}");
        }

        let mut cfg = TorrentConfig::default();
        cfg.state_dir = PathBuf::from("/var/lib/mop/torrents/output/state");
        assert!(validate_layout(&cfg).is_err());

        let mut cfg = TorrentConfig::default();
        cfg.download_dir = PathBuf::from("/var/lib/mop/torrents/state/downloads");
        assert!(validate_layout(&cfg).is_err());
    }

    #[test]
    fn test_layout_uses_injected_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let cfg = TorrentConfig {
            download_dir: root.join("output"),
            state_dir: root.join("state"),
            listen_port: 0,
            enable_dht: false,
            allow_private_networks: true,
        };
        assert!(cfg.validate_layout_in_root(&root).is_ok());
        assert!(validate_layout(&cfg).is_err());
    }
}
