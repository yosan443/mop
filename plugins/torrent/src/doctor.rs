use mop_plugin_sdk::{DoctorCheck, DoctorResult};

use crate::config::TorrentConfig;

pub fn doctor(
    cfg: &TorrentConfig,
    allowed_root: &std::path::Path,
    session_ready: bool,
    init_error: Option<String>,
) -> DoctorResult {
    let mut checks = Vec::new();

    match cfg.validate_layout_in_root(allowed_root) {
        Ok(()) => checks.push(DoctorCheck {
            name: "layout".to_string(),
            status: "ok".to_string(),
            message: "download_dir and state_dir are inside the managed root".to_string(),
        }),
        Err(e) => checks.push(DoctorCheck {
            name: "layout".to_string(),
            status: "error".to_string(),
            message: e,
        }),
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

    DoctorResult { checks }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn test_doctor_reports_layout_and_session() {
        let cfg = TorrentConfig::default();
        let res = doctor(&cfg, Path::new("/var/lib/mop/torrents"), true, None);
        assert_eq!(res.checks.len(), 2);
        assert_eq!(
            res.checks
                .iter()
                .find(|c| c.name == "layout")
                .unwrap()
                .status,
            "ok"
        );
        assert_eq!(
            res.checks
                .iter()
                .find(|c| c.name == "session")
                .unwrap()
                .status,
            "ok"
        );

        let err_res = doctor(
            &cfg,
            Path::new("/var/lib/mop/torrents"),
            false,
            Some("bind failed".to_string()),
        );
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
