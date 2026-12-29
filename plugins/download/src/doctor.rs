use mop_plugin_sdk::{DoctorCheck, DoctorResult};

use crate::config::DownloadConfig;

pub fn doctor(cfg: &DownloadConfig) -> DoctorResult {
    let mut checks = Vec::new();

    match cfg.validate_layout() {
        Ok(()) => checks.push(DoctorCheck {
            name: "layout".to_string(),
            status: "ok".to_string(),
            message: "download_dir is inside the managed root".to_string(),
        }),
        Err(e) => checks.push(DoctorCheck {
            name: "layout".to_string(),
            status: "error".to_string(),
            message: e,
        }),
    }

    match std::fs::metadata(&cfg.download_dir) {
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
            status: "warn".to_string(),
            message: format!(
                "{} does not exist yet; the installer or first download creates it",
                cfg.download_dir.display()
            ),
        }),
        Err(e) => checks.push(DoctorCheck {
            name: "download_dir".to_string(),
            status: "error".to_string(),
            message: format!("cannot inspect {}: {e}", cfg.download_dir.display()),
        }),
    }

    DoctorResult { checks }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_doctor_reports_layout_and_directory_checks() {
        let cfg = DownloadConfig::default();
        let res = doctor(&cfg);
        assert_eq!(res.checks.len(), 2);
        let layout = res.checks.iter().find(|c| c.name == "layout").unwrap();
        assert_eq!(layout.status, "ok");
        assert!(res.checks.iter().any(|c| c.name == "download_dir"));
    }
}
