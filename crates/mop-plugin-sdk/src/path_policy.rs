use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Directories that must never be used as a plugin download destination.
const FORBIDDEN_TREES: &[&str] = &[
    "/proc",
    "/sys",
    "/dev",
    "/etc",
    "/boot",
    "/bin",
    "/sbin",
    "/lib",
    "/lib64",
    "/usr",
    "/run",
    "/root",
    "/snap",
    "/var/lib/mop/plugins",
    "/var/lib/mop/backups",
];

/// Broad directories that may contain user data and must not themselves be
/// selected as a download root. Their subdirectories remain eligible.
const FORBIDDEN_EXACT: &[&str] = &[
    "/",
    "/home",
    "/var",
    "/var/lib",
    "/var/lib/mop",
    "/tmp",
    "/opt",
    "/mnt",
    "/media",
    "/srv",
];

/// Validate an existing directory without creating or modifying it.
///
/// The returned path is the canonical path. Symlinks at any component are
/// rejected, as are relative paths, traversal components, and sensitive
/// system locations.
pub fn validate_existing_dir(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err(format!("{} must be an absolute path", path.display()));
    }
    if path
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(format!(
            "{} must not contain '.' or '..' components",
            path.display()
        ));
    }

    let mut current = PathBuf::from("/");
    for component in path.components() {
        match component {
            Component::RootDir => continue,
            Component::Normal(part) => current.push(part),
            Component::Prefix(_) | Component::CurDir | Component::ParentDir => {
                return Err(format!("invalid path component in {}", path.display()));
            }
        }
        let meta = fs::symlink_metadata(&current).map_err(|e| {
            format!(
                "{} must already exist (missing {}: {e}); directories are never created automatically",
                path.display(),
                current.display()
            )
        })?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "{} contains a symlink component at {}",
                path.display(),
                current.display()
            ));
        }
    }

    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("cannot inspect {}: {e}", path.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a directory", path.display()));
    }
    let canonical = fs::canonicalize(path)
        .map_err(|e| format!("cannot canonicalize {}: {e}", path.display()))?;
    if canonical != path {
        return Err(format!(
            "{} resolves to {}; symlinks and non-canonical paths are not allowed",
            path.display(),
            canonical.display()
        ));
    }

    let as_str = canonical.to_string_lossy();
    if FORBIDDEN_EXACT.iter().any(|p| *p == as_str) {
        return Err(format!(
            "{} is a protected system directory and cannot be used",
            canonical.display()
        ));
    }
    for forbidden in FORBIDDEN_TREES {
        let prefix = *forbidden;
        if as_str == prefix
            || as_str
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('/'))
        {
            return Err(format!(
                "{} is inside protected directory {}",
                canonical.display(),
                prefix
            ));
        }
    }
    Ok(canonical)
}

/// Verify that the current process can create a temporary probe file in an
/// existing directory, then remove that probe. No existing content is touched.
pub fn verify_dir_writable(path: &Path) -> Result<(), String> {
    let dir = validate_existing_dir(path)?;
    let base = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut last_err = None;
    for attempt in 0..3u32 {
        let probe = dir.join(format!(
            ".mop-write-probe-{}-{base}-{attempt}",
            std::process::id()
        ));
        match OpenOptions::new().write(true).create_new(true).open(&probe) {
            Ok(mut file) => {
                let write_result = file.write_all(b"mop").and_then(|_| file.flush());
                drop(file);
                let remove_result = fs::remove_file(&probe);
                return write_result
                    .map_err(|e| format!("cannot write to {}: {e}", dir.display()))
                    .and_then(|_| {
                        remove_result
                            .map_err(|e| format!("cannot cleanup probe in {}: {e}", dir.display()))
                    });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                last_err = Some(e);
            }
            Err(e) => {
                return Err(format!(
                    "directory {} is not writable by this plugin user: {e}",
                    dir.display()
                ));
            }
        }
    }
    Err(format!(
        "could not create write probe in {}: {}",
        dir.display(),
        last_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| "unknown error".to_string())
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_existing_directory_and_rejects_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("media");
        fs::create_dir(&dir).unwrap();
        assert_eq!(
            validate_existing_dir(&dir).unwrap(),
            dir.canonicalize().unwrap()
        );
        assert!(validate_existing_dir(&tmp.path().join("missing")).is_err());
        verify_dir_writable(&dir).unwrap();
    }

    #[test]
    fn rejects_relative_traversal_symlink_and_system_paths() {
        assert!(validate_existing_dir(Path::new("relative")).is_err());
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(validate_existing_dir(&link).is_err());
        assert!(validate_existing_dir(Path::new("/etc")).is_err());
        assert!(validate_existing_dir(Path::new("/home")).is_err());
        assert!(validate_existing_dir(Path::new("/")).is_err());
        assert!(validate_existing_dir(Path::new("/tmp/../etc")).is_err());
    }
}
