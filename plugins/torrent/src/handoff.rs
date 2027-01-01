use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use librqbit::Session;
use tracing::{info, warn};

use crate::config::TorrentConfig;
use crate::manager::verify_contained_path;

/// Per-torrent record of relative file paths that already reached a terminal
/// handoff decision (transferred or skipped because the destination exists).
#[derive(Clone, Default)]
pub struct HandoffTracker {
    processed: Arc<Mutex<HashMap<String, HashSet<PathBuf>>>>,
}

impl HandoffTracker {
    pub fn reset_torrent(&self, info_hash: &str) {
        self.processed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(info_hash);
    }

    fn is_processed(&self, info_hash: &str, rel: &Path) -> bool {
        self.processed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(info_hash)
            .is_some_and(|files| files.contains(rel))
    }

    fn mark_processed(&self, info_hash: &str, rel: PathBuf) {
        self.processed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(info_hash.to_string())
            .or_default()
            .insert(rel);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransferOutcome {
    Transferred,
    AlreadyExists,
}

fn is_safe_relative(rel: &Path) -> bool {
    !rel.as_os_str().is_empty()
        && rel
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn prepare_parent(dest_root: &Path, rel: &Path) -> io::Result<PathBuf> {
    let parent = rel.parent().unwrap_or_else(|| Path::new(""));
    let mut current = dest_root.to_path_buf();
    for component in parent.components() {
        let Component::Normal(segment) = component else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsafe destination path",
            ));
        };
        current.push(segment);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "destination parent {} is not a real directory",
                        current.display()
                    ),
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&current)?;
                let meta = fs::symlink_metadata(&current)?;
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!(
                            "destination parent {} is not a real directory",
                            current.display()
                        ),
                    ));
                }
            }
            Err(e) => return Err(e),
        }
    }
    let dest = dest_root.join(rel);
    if dest.parent() != Some(dest_root) && dest.parent() != Some(current.as_path()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "destination path escaped completed_dir",
        ));
    }
    Ok(dest)
}

fn copy_via_hidden_temp(src: &Path, dest: &Path) -> io::Result<()> {
    let parent = dest
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "destination has no parent"))?;
    let temp = parent.join(format!(".mop-handoff-{}.tmp", ulid::Ulid::new()));
    let result = (|| -> io::Result<()> {
        let mut source = File::open(src)?;
        let mut target = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        io::copy(&mut source, &mut target)?;
        target.sync_all()?;
        drop(target);
        if let Ok(meta) = fs::metadata(src) {
            let _ = fs::set_permissions(&temp, meta.permissions());
        }
        // hard_link is atomic and fails instead of replacing an existing file.
        match fs::hard_link(&temp, dest) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
            Err(e) => Err(e),
        }
    })();
    let _ = fs::remove_file(&temp);
    result
}

fn transfer_file(src: &Path, dest: &Path) -> io::Result<TransferOutcome> {
    if fs::symlink_metadata(dest).is_ok() {
        return Ok(TransferOutcome::AlreadyExists);
    }
    match fs::hard_link(src, dest) {
        Ok(()) => Ok(TransferOutcome::Transferred),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(TransferOutcome::AlreadyExists),
        Err(_) => match copy_via_hidden_temp(src, dest) {
            Ok(()) => Ok(TransferOutcome::Transferred),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                Ok(TransferOutcome::AlreadyExists)
            }
            Err(e) => Err(e),
        },
    }
}

/// Hand off completed torrent files to `completed_dir`. The source tree is
/// never modified or removed. Existing destination entries are never
/// overwritten. Unsafe relative paths and missing source files are skipped.
fn handoff_torrent_files(
    info_hash: &str,
    source_root: &Path,
    completed_root: &Path,
    relative_files: &[PathBuf],
    finished: bool,
    tracker: &HandoffTracker,
) -> Vec<PathBuf> {
    if !finished {
        return Vec::new();
    }
    let mut transferred = Vec::new();
    for rel in relative_files {
        if tracker.is_processed(info_hash, rel) {
            continue;
        }
        if !is_safe_relative(rel) {
            warn!(
                "Skipping unsafe torrent relative path {} for {}",
                rel.display(),
                info_hash
            );
            tracker.mark_processed(info_hash, rel.clone());
            continue;
        }
        let src = source_root.join(rel);
        if verify_contained_path(&src, source_root).is_err() {
            warn!(
                "Skipping torrent file {} outside download_dir for {}",
                src.display(),
                info_hash
            );
            tracker.mark_processed(info_hash, rel.clone());
            continue;
        }
        let meta = match fs::symlink_metadata(&src) {
            Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => meta,
            Ok(_) => {
                warn!(
                    "Skipping non-regular torrent source {} for {}",
                    src.display(),
                    info_hash
                );
                tracker.mark_processed(info_hash, rel.clone());
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                warn!(
                    "Cannot inspect torrent source {} for {}: {e}",
                    src.display(),
                    info_hash
                );
                continue;
            }
        };
        let _ = meta;
        let dest = match prepare_parent(completed_root, rel) {
            Ok(dest) => dest,
            Err(e) => {
                warn!(
                    "Skipping unsafe completed_dir destination for {}: {e}",
                    rel.display()
                );
                tracker.mark_processed(info_hash, rel.clone());
                continue;
            }
        };
        match transfer_file(&src, &dest) {
            Ok(TransferOutcome::Transferred) => {
                info!(
                    "Handed off completed torrent file {} to {}",
                    src.display(),
                    dest.display()
                );
                tracker.mark_processed(info_hash, rel.clone());
                transferred.push(dest);
            }
            Ok(TransferOutcome::AlreadyExists) => {
                info!(
                    "Destination {} already exists; leaving it untouched",
                    dest.display()
                );
                tracker.mark_processed(info_hash, rel.clone());
            }
            Err(e) => {
                warn!(
                    "Failed to hand off {} to {}: {e}; will retry",
                    src.display(),
                    dest.display()
                );
            }
        }
    }
    transferred
}

/// Inspect the active librqbit session once and hand off any finished torrent
/// files to the configured existing `completed_dir`.
pub fn handoff_completed_torrents(
    session: &Arc<Session>,
    cfg: &TorrentConfig,
    tracker: &HandoffTracker,
) {
    let Some(completed_dir) = cfg.completed_dir.as_ref() else {
        return;
    };
    let Ok(download_root) = cfg.download_dir.canonicalize() else {
        return;
    };
    let Ok(completed_root) = completed_dir.canonicalize() else {
        return;
    };
    let handles = session.with_torrents(|torrents| {
        torrents
            .map(|(_, handle)| handle.clone())
            .collect::<Vec<_>>()
    });
    for handle in handles {
        let stats = handle.stats();
        if !stats.finished {
            continue;
        }
        let Ok(output_folder) = handle.output_folder().canonicalize() else {
            continue;
        };
        if !output_folder.starts_with(&download_root)
            || verify_contained_path(&output_folder, &download_root).is_err()
        {
            warn!(
                "Skipping handoff for torrent {} outside download_dir ({})",
                handle.shared().info_hash.as_string(),
                output_folder.display()
            );
            continue;
        }
        let Ok(relative_files) = handle.with_metadata(|meta| {
            let only = handle.only_files();
            meta.file_infos
                .iter()
                .enumerate()
                .filter(|(idx, _)| only.as_ref().is_none_or(|set| set.contains(idx)))
                .map(|(_, file)| file.relative_filename.clone())
                .collect::<Vec<_>>()
        }) else {
            continue;
        };
        let info_hash = handle.shared().info_hash.as_string();
        let _ = handoff_torrent_files(
            &info_hash,
            &output_folder,
            &completed_root,
            &relative_files,
            true,
            tracker,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("raw");
        let completed = tmp.path().join("watch");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&completed).unwrap();
        (tmp, source, completed)
    }

    #[test]
    fn test_handoff_waits_until_finished_and_preserves_source() {
        let (_tmp, source, completed) = setup();
        let file = source.join("volume.cbz");
        fs::write(&file, b"archive-bytes").unwrap();
        let rels = vec![PathBuf::from("volume.cbz")];
        let tracker = HandoffTracker::default();

        assert!(
            handoff_torrent_files("hash", &source, &completed, &rels, false, &tracker).is_empty()
        );
        assert!(!completed.join("volume.cbz").exists());

        let done = handoff_torrent_files("hash", &source, &completed, &rels, true, &tracker);
        assert_eq!(done, vec![completed.join("volume.cbz")]);
        assert_eq!(
            fs::read(completed.join("volume.cbz")).unwrap(),
            b"archive-bytes"
        );
        assert_eq!(fs::read(&file).unwrap(), b"archive-bytes");
        assert!(
            handoff_torrent_files("hash", &source, &completed, &rels, true, &tracker).is_empty()
        );
    }

    #[test]
    fn test_handoff_never_overwrites_existing_destination() {
        let (_tmp, source, completed) = setup();
        fs::write(source.join("show.mp4"), b"new-video").unwrap();
        fs::write(completed.join("show.mp4"), b"existing-video").unwrap();
        let tracker = HandoffTracker::default();

        let done = handoff_torrent_files(
            "hash",
            &source,
            &completed,
            &[PathBuf::from("show.mp4")],
            true,
            &tracker,
        );
        assert!(done.is_empty());
        assert_eq!(
            fs::read(completed.join("show.mp4")).unwrap(),
            b"existing-video"
        );
        assert_eq!(fs::read(source.join("show.mp4")).unwrap(), b"new-video");
    }

    #[test]
    fn test_handoff_nested_paths_and_rejects_unsafe_paths() {
        let (_tmp, source, completed) = setup();
        fs::create_dir_all(source.join("series/vol1")).unwrap();
        fs::write(source.join("series/vol1/page.cbz"), b"nested").unwrap();
        let tracker = HandoffTracker::default();

        let done = handoff_torrent_files(
            "hash",
            &source,
            &completed,
            &[
                PathBuf::from("series/vol1/page.cbz"),
                PathBuf::from("../escape.cbz"),
            ],
            true,
            &tracker,
        );
        assert_eq!(done, vec![completed.join("series/vol1/page.cbz")]);
        assert_eq!(
            fs::read(completed.join("series/vol1/page.cbz")).unwrap(),
            b"nested"
        );
        assert!(!completed.parent().unwrap().join("escape.cbz").exists());
    }

    #[test]
    fn test_copy_fallback_uses_hidden_temp_and_no_overwrite() {
        let (_tmp, source, completed) = setup();
        let src = source.join("file.bin");
        let dest = completed.join("file.bin");
        fs::write(&src, b"copied").unwrap();
        copy_via_hidden_temp(&src, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"copied");
        assert!(copy_via_hidden_temp(&src, &dest).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"copied");
        let leftovers = fs::read_dir(&completed)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(".mop-handoff-"))
            .count();
        assert_eq!(leftovers, 0);
    }

    #[cfg(unix)]
    #[test]
    fn test_handoff_rejects_symlinked_destination_parent() {
        let (tmp, source, completed) = setup();
        fs::create_dir_all(source.join("sub")).unwrap();
        fs::write(source.join("sub/file.bin"), b"x").unwrap();
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, completed.join("sub")).unwrap();
        let tracker = HandoffTracker::default();
        let done = handoff_torrent_files(
            "hash",
            &source,
            &completed,
            &[PathBuf::from("sub/file.bin")],
            true,
            &tracker,
        );
        assert!(done.is_empty());
        assert!(!outside.join("file.bin").exists());
    }
}
