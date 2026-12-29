use mop_plugin_sdk::path_policy::verify_dir_writable;
use mop_plugin_sdk::{DoctorCheck, DoctorResult};

use crate::config::DownloadConfig;

pub fn doctor(cfg: &DownloadConfig) -> DoctorResult {
    let mut checks = Vec::new();

    match cfg.validate_layout() {
        Ok(()) => checks.push(DoctorCheck {
            name: "layout".to_string(),
            status: "ok".to_string(),
            message: "download_dir is an existing permitted directory".to_string(),
        }),
        Err(e) => checks.push(DoctorCheck {
            name: "layout".to_string(),
            status: "error".to_string(),
            message: e,
        }),
    }

    match std::fs::symlink_metadata(&cfg.download_dir) {
        Ok(meta) if meta.is_dir() => checks.push(DoctorCheck {
            name: "download_dir".to_string(),
            status: "ok".to_string(),
            message: format!("{} exists", cfg.download_dir.display()),
        }),
        Ok(_) => checks.push(DoctorCheck {
            name: "download_dir".to_string(),
            status: "error".to_string(),
            message: format!(
                "{} exists but is not a directory",
                cfg.download_dir.display()
            ),
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => checks.push(DoctorCheck {
            name: "download_dir".to_string(),
            status: "error".to_string(),
            message: format!(
                "{} does not exist; create it explicitly and grant the plugin user write access (mop never creates it automatically)",
                cfg.download_dir.display()
            ),
        }),
        Err(e) => checks.push(DoctorCheck {
            name: "download_dir".to_string(),
            status: "error".to_string(),
            message: format!("cannot inspect {}: {e}", cfg.download_dir.display()),
        }),
    }

    match verify_dir_writable(&cfg.download_dir) {
        Ok(()) => checks.push(DoctorCheck {
            name: "writable".to_string(),
            status: "ok".to_string(),
            message: format!(
                "{} is writable by the plugin process",
                cfg.download_dir.display()
            ),
        }),
        Err(e) => checks.push(DoctorCheck {
            name: "writable".to_string(),
            status: "error".to_string(),
            message: e,
        }),
    }

    DoctorResult { checks }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_doctor_reports_existing_directory_and_write_access() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = DownloadConfig::default();
        cfg.download_dir = tmp.path().join("out");
        fs::create_dir(&cfg.download_dir).unwrap();
        let res = doctor(&cfg);
        for name in ["layout", "download_dir", "writable"] {
            let check = res.checks.iter().find(|c| c.name == name).unwrap();
            assert_eq!(check.status, "ok", "{name}: {}", check.message);
        }
    }

    #[test]
    fn test_doctor_errors_for_missing_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = DownloadConfig::default();
        cfg.download_dir = tmp.path().join("missing");
        let res = doctor(&cfg);
        assert_eq!(
            res.checks
                .iter()
                .find(|c| c.name == "layout")
                .unwrap()
                .status,
            "error"
        );
        assert!(!cfg.download_dir.exists());
    }
}
