//! Permissions for files and directories created in user-facing manga output.
//!
//! Converted archives must be readable by media servers (for example Komga)
//! even when the configured output/publish directory carries a restrictive
//! default ACL. Existing directories are never modified here: only files and
//! directories created by the manga plugin are adjusted.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub const PUBLIC_FILE_MODE: u32 = 0o644;
pub const PUBLIC_DIR_MODE: u32 = 0o755;

pub fn set_file_readable(path: &Path) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(PUBLIC_FILE_MODE))
}

pub fn set_dir_readable(path: &Path) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(PUBLIC_DIR_MODE))
}

/// Create `path` and any missing ancestors, setting mode 0755 only on
/// directories created by this call. Pre-existing directories are left as-is.
pub fn create_dir_all_readable(path: &Path) -> io::Result<()> {
    let mut missing: Vec<PathBuf> = Vec::new();
    let mut cur = path.to_path_buf();
    loop {
        match fs::metadata(&cur) {
            Ok(meta) => {
                if meta.is_dir() {
                    break;
                }
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} exists and is not a directory", cur.display()),
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                missing.push(cur.clone());
                if !cur.pop() {
                    break;
                }
                if cur.as_os_str().is_empty() {
                    cur = PathBuf::from(".");
                }
            }
            Err(e) => return Err(e),
        }
    }

    for dir in missing.into_iter().rev() {
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
        if let Err(e) = set_dir_readable(&dir) {
            let _ = fs::remove_dir(&dir);
            return Err(e);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_new_directories_readable_without_changing_existing_ones() {
        let root = tempfile::tempdir().unwrap();
        let root_mode_before = fs::metadata(root.path()).unwrap().permissions().mode() & 0o777;
        let existing = root.path().join("series");
        fs::create_dir_all(&existing).unwrap();
        fs::set_permissions(&existing, fs::Permissions::from_mode(0o700)).unwrap();
        let existing_mode_before = fs::metadata(&existing).unwrap().permissions().mode() & 0o777;

        let nested = existing.join("library").join("volume");
        create_dir_all_readable(&nested).unwrap();

        assert_eq!(
            fs::metadata(root.path()).unwrap().permissions().mode() & 0o777,
            root_mode_before
        );
        assert_eq!(
            fs::metadata(&existing).unwrap().permissions().mode() & 0o777,
            existing_mode_before
        );
        assert_eq!(
            fs::metadata(existing.join("library"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            PUBLIC_DIR_MODE
        );
        assert_eq!(
            fs::metadata(&nested).unwrap().permissions().mode() & 0o777,
            PUBLIC_DIR_MODE
        );
    }
}
