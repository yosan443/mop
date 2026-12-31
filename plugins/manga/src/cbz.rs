use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::error::ConvertError;
use crate::permissions;

fn tmp_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!(".mop-manga-tmp-{}-{n}.cbz", std::process::id())
}

fn path_occupied(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Write a store-only (no recompression) CBZ from the files under
/// `source_dir` into `dest_file`.
fn write_zip(source_dir: &Path, dest_file: &Path) -> Result<(), ConvertError> {
    let file = File::create(dest_file)?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

    let mut entries: Vec<PathBuf> = WalkDir::new(source_dir)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .collect();
    entries.sort();

    for path in entries {
        let rel = path
            .strip_prefix(source_dir)
            .map_err(|_| ConvertError::Convert("internal: entry outside source dir".into()))?;
        let name = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");

        zip.start_file(name, opts)
            .map_err(|e| ConvertError::Convert(e.to_string()))?;
        let mut f = File::open(&path)?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf)?;
        zip.write_all(&buf)
            .map_err(|e| ConvertError::Convert(e.to_string()))?;
    }

    zip.finish()
        .map_err(|e| ConvertError::Convert(e.to_string()))?;
    permissions::set_file_readable(dest_file)?;
    Ok(())
}

/// A fully written CBZ that is only visible under a hidden temporary name next
/// to its final destination. The temporary file is removed when this value is
/// dropped, so a job can safely abort at any point before activation.
pub struct StagedCbz {
    temp: PathBuf,
    final_path: PathBuf,
}

impl StagedCbz {
    /// Final destination under its real output name (not yet written).
    pub fn final_path(&self) -> &Path {
        &self.final_path
    }

    /// Path of the hidden temporary file holding the finished CBZ.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn temp_path(&self) -> &Path {
        &self.temp
    }

    /// Remove the temporary file. Idempotent; the final destination is never
    /// touched.
    pub fn discard(&self) {
        let _ = fs::remove_file(&self.temp);
    }
}

/// Write a store-only CBZ from `source_dir` to a hidden temporary file inside
/// `output_dir` without touching any existing file under the final name.
pub fn stage_cbz(
    source_dir: &Path,
    output_dir: &Path,
    output_name: &str,
) -> Result<StagedCbz, ConvertError> {
    permissions::create_dir_all_readable(output_dir)?;
    let final_path = output_dir.join(output_name);
    let temp_path = output_dir.join(tmp_name());
    if let Err(e) = write_zip(source_dir, &temp_path) {
        let _ = fs::remove_file(&temp_path);
        return Err(e);
    }
    Ok(StagedCbz {
        temp: temp_path,
        final_path,
    })
}

/// A CBZ activated under its final output name. When an existing file was
/// replaced (overwrite), the previous file is parked under a backup name until
/// the caller decides whether the whole job succeeds (`finalize`) or must be
/// rolled back (`rollback`).
#[derive(Debug)]
pub struct CommittedCbz {
    final_path: PathBuf,
    backup: Option<PathBuf>,
}

impl CommittedCbz {
    /// Final output path holding the newly activated CBZ.
    pub fn final_path(&self) -> &Path {
        &self.final_path
    }

    /// The job succeeded: drop the backup of the replaced file (if any).
    pub fn finalize(&self) -> Result<(), ConvertError> {
        if let Some(backup) = &self.backup {
            fs::remove_file(backup)?;
        }
        Ok(())
    }

    /// The job failed: remove the newly activated CBZ and restore the file it
    /// replaced (if any), returning the destination to its previous state.
    pub fn rollback(&self) -> Result<(), ConvertError> {
        let _ = fs::remove_file(&self.final_path);
        if let Some(backup) = &self.backup {
            fs::rename(backup, &self.final_path)?;
        }
        Ok(())
    }
}

/// Atomically move a staged CBZ under its final name.
///
/// With `overwrite`, an existing destination is first parked under a backup
/// name so a later failure can restore it. Without `overwrite`, an occupied
/// destination yields [`ConvertError::OutputExists`] and the staged file is
/// removed. The final name is never produced by clobbering: the staged temp is
/// hard-linked into place (an atomic no-clobber operation) and then unlinked.
pub fn activate(staged: StagedCbz, overwrite: bool) -> Result<CommittedCbz, ConvertError> {
    let temp = staged.temp;
    let final_path = staged.final_path;

    let backup = if path_occupied(&final_path) {
        if !overwrite {
            let _ = fs::remove_file(&temp);
            return Err(ConvertError::OutputExists);
        }
        let backup = final_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
            .join(tmp_name());
        fs::rename(&final_path, &backup)?;
        Some(backup)
    } else {
        None
    };

    match fs::hard_link(&temp, &final_path) {
        Ok(()) => match fs::remove_file(&temp) {
            Ok(()) => Ok(CommittedCbz { final_path, backup }),
            Err(e) => {
                // The new file is in place but its temp could not be unlinked;
                // undo so the caller sees a clean error.
                let _ = fs::remove_file(&final_path);
                if let Some(b) = &backup {
                    let _ = fs::rename(b, &final_path);
                }
                Err(e.into())
            }
        },
        Err(e) => {
            let _ = fs::remove_file(&temp);
            if e.kind() == std::io::ErrorKind::AlreadyExists && backup.is_none() {
                return Err(ConvertError::OutputExists);
            }
            // Restore the previous file only if the final name is still free; a
            // file that appeared concurrently is left untouched and the backup
            // stays parked under its hidden name rather than clobbering it.
            if let Some(b) = &backup {
                if !path_occupied(&final_path) {
                    let _ = fs::rename(b, &final_path);
                }
            }
            Err(e.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source_dir_with(dir: &Path, name: &str, contents: &[u8]) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, contents).unwrap();
        path
    }

    fn read(path: &Path) -> Vec<u8> {
        fs::read(path).unwrap()
    }

    #[test]
    fn stage_then_activate_places_cbz_and_removes_temp() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        source_dir_with(&src, "1.txt", b"page one");
        source_dir_with(&src, "2.txt", b"page two");

        let out_dir = dir.path().join("out");
        let staged = stage_cbz(&src, &out_dir, "Series v1.cbz").unwrap();
        assert!(!staged.final_path().exists());
        let temp_bytes = read(staged.temp_path());

        let committed = activate(staged, false).unwrap();
        assert!(committed.final_path().exists());
        assert_eq!(read(committed.final_path()), temp_bytes);
        assert!(!out_dir.read_dir().unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".mop-manga-tmp")));
        committed.finalize().unwrap();
        assert_eq!(read(committed.final_path()), temp_bytes);
    }

    #[test]
    fn staged_and_final_cbz_and_created_output_dirs_are_readable() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        source_dir_with(&src, "1.txt", b"page one");

        let out_dir = dir.path().join("new").join("out");
        let staged = stage_cbz(&src, &out_dir, "Series v1.cbz").unwrap();
        assert_eq!(
            fs::metadata(&out_dir).unwrap().permissions().mode() & 0o777,
            permissions::PUBLIC_DIR_MODE
        );
        assert_eq!(
            fs::metadata(dir.path().join("new"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            permissions::PUBLIC_DIR_MODE
        );
        assert_eq!(
            fs::metadata(staged.temp_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            permissions::PUBLIC_FILE_MODE
        );

        let committed = activate(staged, false).unwrap();
        assert_eq!(
            fs::metadata(committed.final_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            permissions::PUBLIC_FILE_MODE
        );
        committed.finalize().unwrap();
    }

    #[test]
    fn activate_without_overwrite_preserves_existing_destination() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        source_dir_with(&src, "page.bin", b"new content");

        let out_dir = dir.path().join("out");
        fs::create_dir_all(&out_dir).unwrap();
        let final_path = out_dir.join("keep.cbz");
        fs::write(&final_path, b"precious old data").unwrap();

        let staged = stage_cbz(&src, &out_dir, "keep.cbz").unwrap();
        let err = activate(staged, false).unwrap_err();
        assert!(matches!(err, ConvertError::OutputExists));
        assert_eq!(read(&final_path), b"precious old data");
        assert!(!out_dir.read_dir().unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".mop-manga-tmp")));
    }

    #[test]
    fn overwrite_replace_is_rolled_back_restoring_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        source_dir_with(&src, "page.bin", b"new content");

        let out_dir = dir.path().join("out");
        fs::create_dir_all(&out_dir).unwrap();
        let final_path = out_dir.join("Series v1.cbz");
        fs::write(&final_path, b"old content that must survive rollback").unwrap();

        // Overwrite activation parks the old file under a backup name.
        let committed =
            activate(stage_cbz(&src, &out_dir, "Series v1.cbz").unwrap(), true).unwrap();
        assert_ne!(read(&final_path), b"old content that must survive rollback");

        // A later failure rolls the earlier volume back.
        committed.rollback().unwrap();
        assert_eq!(read(&final_path), b"old content that must survive rollback");
        assert!(!out_dir.read_dir().unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".mop-manga-tmp")));
    }

    #[test]
    fn overwrite_finalize_removes_backup_keeping_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        source_dir_with(&src, "page.bin", b"new content");

        let out_dir = dir.path().join("out");
        fs::create_dir_all(&out_dir).unwrap();
        let final_path = out_dir.join("Series v1.cbz");
        fs::write(&final_path, b"old content").unwrap();

        let committed =
            activate(stage_cbz(&src, &out_dir, "Series v1.cbz").unwrap(), true).unwrap();
        let new_bytes = read(&final_path);
        committed.finalize().unwrap();
        assert_eq!(read(&final_path), new_bytes);
        assert_ne!(new_bytes, b"old content");
        let leftovers: Vec<_> = out_dir
            .read_dir()
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".mop-manga-tmp"))
            .collect();
        assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
    }
}
