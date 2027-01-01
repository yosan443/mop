use std::path::Path;

use mop_plugin_sdk::path_policy::verify_dir_writable;
use mop_plugin_sdk::{DoctorCheck, DoctorResult};

use crate::config::TorrentConfig;

pub fn doctor(
    cfg: &TorrentConfig,
    allowed_root: &Path,
    session_ready: bool,
    init_error: Option<String>,
) -> DoctorResult {
    let mut checks = Vec::new();

    match cfg.validate_layout_in_root(allowed_root) {
        Ok(()) => checks.push(DoctorCheck {
            name: "layout".to_string(),
            status: "ok".to_string(),
            message: "state_dir is inside the managed root and download_dir is an existing permitted directory".to_string(),
        }),
        Err(e) => checks.push(DoctorCheck {
            name: "layout".to_string(),
            status: "error".to_string(),
            message: e,
        }),
    }

    let mut directories = vec![
        ("download_dir", &cfg.download_dir),
        ("state_dir", &cfg.state_dir),
    ];
    if let Some(completed_dir) = &cfg.completed_dir {
        directories.push(("completed_dir", completed_dir));
    }
    for (name, dir) in directories {
        match verify_dir_writable(dir) {
            Ok(()) => checks.push(DoctorCheck {
                name: format!("{name}_writable"),
                status: "ok".to_string(),
                message: format!("{} is writable by the plugin process", dir.display()),
            }),
            Err(e) => checks.push(DoctorCheck {
                name: format!("{name}_writable"),
                status: "error".to_string(),
                message: e,
            }),
        }
    }

    if session_ready {
        checks.push(DoctorCheck {
            name: "session".to_string(),
            status: "ok".to_string(),
            message: "librqbit session is initialized".to_string(),
        });
    } else if let Some(err) = init_error {
        checks.push(DoctorCheck {
            name: "session".to_string(),
            status: "error".to_string(),
            message: err,
        });
    } else {
        checks.push(DoctorCheck {
            name: "session".to_string(),
            status: "warn".to_string(),
            message: "librqbit session is not initialized yet".to_string(),
        });
    }

    checks.push(DoctorCheck {
        name: "transport".to_string(),
        status: "ok".to_string(),
        message: format!(
            "listen_port={} dht={} utp={} private_networks={}",
            cfg.listen_port, cfg.enable_dht, cfg.enable_utp, cfg.allow_private_networks
        ),
    });

    DoctorResult { checks }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_doctor_reports_layout_writable_and_session() {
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
        let res = doctor(&cfg, &root, true, None);
        for name in [
            "layout",
            "download_dir_writable",
            "state_dir_writable",
            "session",
            "transport",
        ] {
            let check = res.checks.iter().find(|c| c.name == name).unwrap();
            assert_eq!(check.status, "ok", "{name}: {}", check.message);
        }
        let err_res = doctor(&cfg, &root, false, Some("bind failed".to_string()));
        assert_eq!(
            err_res
                .checks
                .iter()
                .find(|c| c.name == "session")
                .unwrap()
                .status,
            "error"
        );
    }
}
