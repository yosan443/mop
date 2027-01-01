use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

pub const STABILITY_CHECK_INTERVAL: Duration = Duration::from_secs(2);
pub const STABILITY_REQUIRED_CHECKS: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileSignature {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: Option<SystemTime>,
}

#[derive(Debug)]
pub struct PendingCandidate {
    signature: FileSignature,
    last_check: Instant,
    stable_checks: u8,
}

pub type PendingMap = HashMap<PathBuf, PendingCandidate>;

pub fn is_temporary_filename(file_name: &str) -> bool {
    if file_name.starts_with('.') {
        return true;
    }
    let lower = file_name.to_ascii_lowercase();
    lower.ends_with(".tmp")
        || lower.ends_with(".part")
        || lower.ends_with(".crdownload")
        || lower.ends_with(".download")
        || lower.ends_with(".aria2")
        || file_name.ends_with(".!qB")
}

pub fn file_signature(path: &Path) -> Option<FileSignature> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() == 0 {
        return None;
    }
    #[cfg(unix)]
    let (dev, ino) = (metadata.dev(), metadata.ino());
    #[cfg(not(unix))]
    let (dev, ino) = (0, 0);
    Some(FileSignature {
        dev,
        ino,
        size: metadata.len(),
        mtime: metadata.modified().ok(),
    })
}

/// Start or reset stabilization for a candidate after a create/modify/close-write
/// notification. A new signature restarts the three-check window.
pub fn note_candidate(pending: &mut PendingMap, path: &Path, now: Instant) -> bool {
    let Some(signature) = file_signature(path) else {
        pending.remove(path);
        return false;
    };
    pending.insert(
        path.to_path_buf(),
        PendingCandidate {
            signature,
            last_check: now,
            stable_checks: 0,
        },
    );
    true
}

pub fn remove_candidate(pending: &mut PendingMap, path: &Path) {
    pending.remove(path);
}

/// Advance stabilization checks due at `now`, returning files that stayed
/// unchanged for three consecutive checks spaced two seconds apart.
pub fn take_ready_candidates<F>(
    pending: &mut PendingMap,
    now: Instant,
    is_candidate: F,
) -> Vec<PathBuf>
where
    F: Fn(&Path) -> bool,
{
    let mut ready = Vec::new();
    let paths: Vec<PathBuf> = pending.keys().cloned().collect();
    for path in paths {
        let Some(state) = pending.get_mut(&path) else {
            continue;
        };
        if now.duration_since(state.last_check) < STABILITY_CHECK_INTERVAL {
            continue;
        }
        state.last_check = now;
        if !is_candidate(&path) {
            pending.remove(&path);
            continue;
        }
        let Some(signature) = file_signature(&path) else {
            pending.remove(&path);
            continue;
        };
        if signature == state.signature {
            state.stable_checks = state.stable_checks.saturating_add(1);
            if state.stable_checks >= STABILITY_REQUIRED_CHECKS {
                pending.remove(&path);
                ready.push(path);
            }
        } else {
            state.signature = signature;
            state.stable_checks = 0;
        }
    }
    ready
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_names_are_rejected() {
        for name in [
            ".hidden",
            "file.tmp",
            "file.PART",
            "file.crdownload",
            "file.download",
            "file.aria2",
            "file.!qB",
        ] {
            assert!(is_temporary_filename(name), "{name}");
        }
        assert!(!is_temporary_filename("volume.cbz"));
        assert!(!is_temporary_filename("clip.mp4"));
    }

    #[test]
    fn requires_three_unchanged_checks_spaced_two_seconds() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("volume.cbz");
        std::fs::write(&path, b"stable").unwrap();
        let start = Instant::now();
        let mut pending = PendingMap::new();
        assert!(note_candidate(&mut pending, &path, start));

        assert!(
            take_ready_candidates(&mut pending, start + Duration::from_secs(1), |_| true)
                .is_empty()
        );
        assert!(
            take_ready_candidates(&mut pending, start + Duration::from_secs(2), |_| true)
                .is_empty()
        );
        assert!(
            take_ready_candidates(&mut pending, start + Duration::from_secs(4), |_| true)
                .is_empty()
        );
        let ready = take_ready_candidates(&mut pending, start + Duration::from_secs(6), |_| true);
        assert_eq!(ready, vec![path]);
    }

    #[test]
    fn modification_resets_stability_window() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("clip.mp4");
        std::fs::write(&path, b"one").unwrap();
        let start = Instant::now();
        let mut pending = PendingMap::new();
        note_candidate(&mut pending, &path, start);
        assert!(
            take_ready_candidates(&mut pending, start + Duration::from_secs(2), |_| true)
                .is_empty()
        );
        assert!(
            take_ready_candidates(&mut pending, start + Duration::from_secs(4), |_| true)
                .is_empty()
        );

        std::fs::write(&path, b"longer-content").unwrap();
        note_candidate(&mut pending, &path, start + Duration::from_secs(5));
        assert!(
            take_ready_candidates(&mut pending, start + Duration::from_secs(6), |_| true)
                .is_empty()
        );
        assert!(
            take_ready_candidates(&mut pending, start + Duration::from_secs(7), |_| true)
                .is_empty()
        );
        assert!(
            take_ready_candidates(&mut pending, start + Duration::from_secs(9), |_| true)
                .is_empty()
        );
        let ready = take_ready_candidates(&mut pending, start + Duration::from_secs(11), |_| true);
        assert_eq!(ready, vec![path]);
    }

    #[test]
    fn empty_files_are_not_candidates() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("empty.cbz");
        std::fs::write(&path, b"").unwrap();
        let mut pending = PendingMap::new();
        assert!(!note_candidate(&mut pending, &path, Instant::now()));
    }
}
