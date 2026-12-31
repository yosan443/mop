//! Publish completed CBZ archives into a configured library directory.
//!
//! Semantics:
//! - Every input volume is fully converted before publication starts.
//! - The path of an output CBZ relative to `output_dir` is preserved under
//!   `publish_dir`.
//! - Existing destinations are never overwritten, even when the manga
//!   `overwrite` option is enabled: publication is no-clobber only.
//! - On the same filesystem the output file is hard-linked into place;
//!   elsewhere it is copied to a temporary sibling (never under a `*.cbz`
//!   name), durably flushed, verified byte-for-byte, and only then linked
//!   atomically into its final name.
//! - Output copies are unlinked only after every volume is published.
//! - A failure keeps the original input and every completed output copy, and
//!   removes only artifacts this run created.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use tracing::warn;

use crate::config::MangaConfig;
use crate::error::ConvertError;
use crate::permissions;

const COPY_CHUNK_SIZE: usize = 128 * 1024;

/// Result of a successful publication run.
#[derive(Debug)]
pub struct PublishSummary {
    /// Final published paths (each is visible under its destination name).
    pub published: Vec<PathBuf>,
    /// Output-dir archives unlinked after every volume was published.
    #[cfg_attr(not(test), allow(dead_code))]
    pub removed_outputs: Vec<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Strategy {
    /// Prefer a hard link and fall back to a staged copy on `EXDEV`.
    Auto,
    /// Force the staged-copy branch (used to test the cross-filesystem path).
    #[cfg_attr(not(test), allow(dead_code))]
    Copy,
}

fn tmp_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    // Never a `*.cbz` name so a leftover temp cannot be picked up as content.
    format!(".mop-manga-pub-{}-{n}.tmp", std::process::id())
}

fn path_occupied(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// True when the effective destination of a freshly converted output is
/// already occupied and must not be produced again.
///
/// When publishing, the publish destination is the real final destination and
/// is never overwritten regardless of `overwrite`. Without a publish_dir this
/// mirrors the historical output-exists skip (only when `overwrite` is off).
pub fn destination_blocked(output: &Path, cfg: &MangaConfig) -> Result<bool, ConvertError> {
    if cfg.publish_dir.is_some() {
        Ok(path_occupied(&dest_for(output, cfg)?))
    } else {
        Ok(output.exists() && !cfg.overwrite)
    }
}

/// Compute where a completed output CBZ must appear under `publish_dir`,
/// preserving its path relative to `output_dir`.
pub fn dest_for(output: &Path, cfg: &MangaConfig) -> Result<PathBuf, ConvertError> {
    let Some(publish_dir) = &cfg.publish_dir else {
        return Err(ConvertError::Convert(
            "publish_dir is not configured".to_string(),
        ));
    };
    let rel = output.strip_prefix(&cfg.output_dir).map_err(|_| {
        ConvertError::UnsafePath(format!(
            "output path {} is outside output_dir {}",
            output.display(),
            cfg.output_dir.display()
        ))
    })?;
    validate_rel(rel)?;
    Ok(publish_dir.join(rel))
}

fn validate_rel(rel: &Path) -> Result<(), ConvertError> {
    for comp in rel.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            other => {
                return Err(ConvertError::UnsafePath(format!(
                    "unsafe relative publish path component: {other:?}"
                )));
            }
        }
    }
    Ok(())
}

fn plan(outputs: &[PathBuf], cfg: &MangaConfig) -> Result<Vec<PathBuf>, ConvertError> {
    outputs.iter().map(|o| dest_for(o, cfg)).collect()
}

/// Publish completed output CBZs into `publish_dir`.
///
/// `dry_run` performs the read-only collision check and reports the planned
/// destinations without linking, copying, creating directories, or deleting.
pub fn publish_all(
    outputs: &[PathBuf],
    cfg: &MangaConfig,
    dry_run: bool,
) -> Result<PublishSummary, ConvertError> {
    publish_all_impl(outputs, cfg, dry_run, Strategy::Auto)
}

fn publish_all_impl(
    outputs: &[PathBuf],
    cfg: &MangaConfig,
    dry_run: bool,
    strategy: Strategy,
) -> Result<PublishSummary, ConvertError> {
    if outputs.is_empty() {
        return Ok(PublishSummary {
            published: Vec::new(),
            removed_outputs: Vec::new(),
        });
    }
    let publish_dir = cfg.publish_dir.as_ref().expect("plan requires publish_dir");
    let dests = plan(outputs, cfg)?;

    // Never touch an existing destination, even for overwrite=true runs.
    for dest in &dests {
        if path_occupied(dest) {
            return Err(ConvertError::OutputExists);
        }
    }

    if dry_run {
        return Ok(PublishSummary {
            published: dests,
            removed_outputs: Vec::new(),
        });
    }

    let mut created_dirs: Vec<PathBuf> = Vec::new();
    for (i, (output, dest)) in outputs.iter().zip(dests.iter()).enumerate() {
        match publish_one(output, dest, publish_dir, strategy) {
            Ok(mut dirs) => created_dirs.append(&mut dirs),
            Err(e) => {
                // Remove only what this run published so far; outputs and any
                // pre-existing files are left intact.
                for earlier in dests.iter().take(i) {
                    let _ = fs::remove_file(earlier);
                }
                remove_empty_dirs(&created_dirs);
                return Err(e);
            }
        }
    }

    // Every volume is visible under its destination name; only now may the
    // output-dir copies be unlinked.
    let mut removed = Vec::new();
    for output in outputs {
        match fs::remove_file(output) {
            Ok(()) => removed.push(output.clone()),
            Err(e) => warn!(
                "publish: failed to unlink output copy {}: {e}",
                output.display()
            ),
        }
    }

    Ok(PublishSummary {
        published: dests,
        removed_outputs: removed,
    })
}

fn publish_one(
    output: &Path,
    dest: &Path,
    publish_dir: &Path,
    strategy: Strategy,
) -> Result<Vec<PathBuf>, ConvertError> {
    let created = ensure_parent_dirs(publish_dir, dest)?;
    let persist = match strategy {
        Strategy::Auto => match fs::hard_link(output, dest) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                Err(ConvertError::OutputExists)
            }
            Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => copy_publish(output, dest),
            Err(e) => Err(e.into()),
        },
        Strategy::Copy => copy_publish(output, dest),
    };
    if let Err(e) = persist {
        remove_empty_dirs(&created);
        return Err(e);
    }
    if let Err(e) = permissions::set_file_readable(dest) {
        let _ = fs::remove_file(dest);
        remove_empty_dirs(&created);
        return Err(e.into());
    }
    sync_parent(dest);
    Ok(created)
}

/// Copy `src` to `dest` via a temporary sibling that is durably flushed and
/// byte-verified before an atomic no-clobber persist under `dest`.
fn copy_publish(src: &Path, dest: &Path) -> Result<(), ConvertError> {
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| ConvertError::Convert("publish destination has no parent".into()))?;
    let temp = parent.join(tmp_name());

    let copied = (|| -> Result<(), ConvertError> {
        let mut reader = File::open(src)?;
        let mut writer = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        let mut buf = [0u8; COPY_CHUNK_SIZE];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
        }
        // Durable flush of the file contents before the copy becomes visible.
        writer.sync_all()?;
        permissions::set_file_readable(&temp)?;
        Ok(())
    })();
    if let Err(e) = copied {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }

    // Integrity verification: same length and identical bytes.
    if !files_match(src, &temp)? {
        let _ = fs::remove_file(&temp);
        return Err(ConvertError::Convert(format!(
            "integrity check failed copying {} to publish area",
            src.display()
        )));
    }

    // Atomic no-clobber persist: hard-link the flushed temp into the final
    // name (fails with EEXIST if a destination appeared meanwhile), then drop
    // the temp name.
    let persist = fs::hard_link(&temp, dest);
    let _ = fs::remove_file(&temp);
    match persist {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(ConvertError::OutputExists),
        Err(e) => Err(e.into()),
    }
}

fn files_match(a: &Path, b: &Path) -> std::io::Result<bool> {
    let a_meta = fs::metadata(a)?;
    let b_meta = fs::metadata(b)?;
    if a_meta.len() != b_meta.len() {
        return Ok(false);
    }
    let mut fa = File::open(a)?;
    let mut fb = File::open(b)?;
    let mut buf_a = vec![0u8; COPY_CHUNK_SIZE];
    let mut buf_b = vec![0u8; COPY_CHUNK_SIZE];
    loop {
        let na = read_full(&mut fa, &mut buf_a)?;
        let nb = read_full(&mut fb, &mut buf_b)?;
        if na != nb || buf_a[..na] != buf_b[..nb] {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
    }
}

fn read_full(reader: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = reader.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

/// Create the destination's parent directories below `publish_dir`, rejecting
/// any existing symlink component (which could redirect output outside the
/// configured publish area). Returns the directories this call created so a
/// failed run can remove them.
fn ensure_parent_dirs(publish_dir: &Path, dest: &Path) -> Result<Vec<PathBuf>, ConvertError> {
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(publish_dir);
    let rel = parent.strip_prefix(publish_dir).map_err(|_| {
        ConvertError::UnsafePath(format!(
            "publish destination {} escapes publish_dir {}",
            dest.display(),
            publish_dir.display()
        ))
    })?;
    validate_rel(rel)?;

    let root = match fs::canonicalize(publish_dir) {
        Ok(r) => r,
        Err(_) => {
            permissions::create_dir_all_readable(publish_dir)?;
            fs::canonicalize(publish_dir)?
        }
    };
    if !root.is_dir() {
        return Err(ConvertError::Convert(format!(
            "publish_dir {} is not a directory",
            publish_dir.display()
        )));
    }

    let mut cur = root;
    let mut created = Vec::new();
    let mut error: Option<ConvertError> = None;
    for comp in rel.components() {
        let Component::Normal(_) = comp else { continue };
        cur.push(comp.as_os_str());
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    error = Some(ConvertError::UnsafePath(format!(
                        "publish path component is a symlink: {}",
                        cur.display()
                    )));
                    break;
                }
                if !meta.is_dir() {
                    error = Some(ConvertError::Convert(format!(
                        "publish path component is not a directory: {}",
                        cur.display()
                    )));
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Err(e) = fs::create_dir(&cur) {
                    error = Some(e.into());
                    break;
                }
                created.push(cur.clone());
                if let Err(e) = permissions::set_dir_readable(&cur) {
                    error = Some(e.into());
                    break;
                }
            }
            Err(e) => {
                error = Some(e.into());
                break;
            }
        }
    }

    if error.is_some() {
        remove_empty_dirs(&created);
    }
    match error {
        Some(e) => Err(e),
        None => Ok(created),
    }
}

fn remove_empty_dirs(dirs: &[PathBuf]) {
    for dir in dirs.iter().rev() {
        let _ = fs::remove_dir(dir);
    }
}

/// Best-effort durability for the parent directory entry.
fn sync_parent(dest: &Path) {
    if let Some(parent) = dest.parent() {
        if let Ok(dir) = File::open(parent) {
            let _ = dir.sync_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;

    fn cfg(output_dir: PathBuf, publish_dir: Option<PathBuf>) -> MangaConfig {
        MangaConfig {
            watch_dirs: vec![PathBuf::from("/nonexistent/watch")],
            output_dir,
            unknown_dir: PathBuf::from("/nonexistent/unknown"),
            work_dir: PathBuf::from("/nonexistent/work"),
            publish_dir,
            ..MangaConfig::default()
        }
    }

    fn write_cbz(dir: &Path, rel: &str, contents: &[u8]) -> PathBuf {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn same_fs_publish_hardlinks_keeps_inode_and_removes_source() {
        let work = tempfile::tempdir().unwrap();
        let output_dir = work.path().join("output");
        let publish_dir = work.path().join("publish");
        fs::create_dir_all(&publish_dir).unwrap();
        let cfg = cfg(output_dir.clone(), Some(publish_dir.clone()));

        let src = write_cbz(&output_dir, "Series/v01.cbz", b"cbz-data-v1");
        let src_inode = fs::metadata(&src).unwrap().ino();

        let summary = publish_all(std::slice::from_ref(&src), &cfg, false).unwrap();
        assert_eq!(summary.published, vec![publish_dir.join("Series/v01.cbz")]);
        assert_eq!(summary.removed_outputs, vec![src.clone()]);

        let dest = publish_dir.join("Series/v01.cbz");
        assert_eq!(fs::metadata(&dest).unwrap().ino(), src_inode);
        assert_eq!(fs::read(&dest).unwrap(), b"cbz-data-v1");
        assert!(
            !src.exists(),
            "output copy must be unlinked after publishing"
        );
    }

    #[test]
    fn publish_preserves_relative_layout_including_review_dir() {
        let work = tempfile::tempdir().unwrap();
        let output_dir = work.path().join("output");
        let publish_dir = work.path().join("publish");
        fs::create_dir_all(&publish_dir).unwrap();
        let cfg = cfg(output_dir.clone(), Some(publish_dir.clone()));

        let src = write_cbz(&output_dir, "_review/Outer/a01.cbz", b"review-vol");
        publish_all(std::slice::from_ref(&src), &cfg, false).unwrap();
        assert!(publish_dir.join("_review/Outer/a01.cbz").exists());
    }

    #[test]
    fn dry_run_links_copies_and_deletes_nothing() {
        let work = tempfile::tempdir().unwrap();
        let output_dir = work.path().join("output");
        let publish_dir = work.path().join("publish");
        fs::create_dir_all(&publish_dir).unwrap();
        let cfg = cfg(output_dir.clone(), Some(publish_dir.clone()));

        let src = write_cbz(&output_dir, "Series/v01.cbz", b"cbz-data-v1");
        let summary = publish_all(std::slice::from_ref(&src), &cfg, true).unwrap();
        assert_eq!(summary.published, vec![publish_dir.join("Series/v01.cbz")]);
        assert!(summary.removed_outputs.is_empty());
        assert!(src.exists());
        assert!(!publish_dir.join("Series/v01.cbz").exists());
        // The parent directory must not have been created either.
        assert!(!publish_dir.join("Series").exists());
    }

    #[test]
    fn collision_never_overwrites_existing_destination() {
        let work = tempfile::tempdir().unwrap();
        let output_dir = work.path().join("output");
        let publish_dir = work.path().join("publish");
        fs::create_dir_all(&publish_dir).unwrap();
        let mut cfg = cfg(output_dir.clone(), Some(publish_dir.clone()));
        cfg.overwrite = true; // publication policy still forbids replacing.

        let dest = write_cbz(&publish_dir, "Series/v01.cbz", b"precious library copy");
        let src = write_cbz(&output_dir, "Series/v01.cbz", b"new conversion");

        let err = publish_all(std::slice::from_ref(&src), &cfg, false).unwrap_err();
        assert!(matches!(err, ConvertError::OutputExists));
        assert_eq!(fs::read(&dest).unwrap(), b"precious library copy");
        assert_eq!(fs::read(&src).unwrap(), b"new conversion");
    }

    #[test]
    fn dangling_symlink_destination_counts_as_occupied() {
        let work = tempfile::tempdir().unwrap();
        let output_dir = work.path().join("output");
        let publish_dir = work.path().join("publish");
        fs::create_dir_all(&publish_dir).unwrap();
        let cfg = cfg(output_dir.clone(), Some(publish_dir.clone()));

        let dest = publish_dir.join("Series");
        fs::create_dir_all(&dest).unwrap();
        std::os::unix::fs::symlink("/nonexistent/target", dest.join("v01.cbz")).unwrap();
        let src = write_cbz(&output_dir, "Series/v01.cbz", b"new conversion");

        let err = publish_all(std::slice::from_ref(&src), &cfg, false).unwrap_err();
        assert!(matches!(err, ConvertError::OutputExists));
        assert!(src.exists());
        assert!(fs::symlink_metadata(dest.join("v01.cbz"))
            .unwrap()
            .is_symlink());
    }

    #[test]
    fn symlink_parent_dir_escape_is_rejected() {
        let work = tempfile::tempdir().unwrap();
        let outside = work.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        let output_dir = work.path().join("output");
        let publish_dir = work.path().join("publish");
        fs::create_dir_all(&publish_dir).unwrap();
        let cfg = cfg(output_dir.clone(), Some(publish_dir.clone()));

        // An attacker-controlled symlink below the publish root.
        std::os::unix::fs::symlink(&outside, publish_dir.join("Series")).unwrap();

        let src = write_cbz(&output_dir, "Series/v01.cbz", b"cbz-data");
        let err = publish_all(std::slice::from_ref(&src), &cfg, false).unwrap_err();
        assert!(matches!(err, ConvertError::UnsafePath(_)));
        assert!(src.exists());
        assert!(!outside.join("v01.cbz").exists());
        assert!(
            fs::read_dir(&outside).unwrap().next().is_none(),
            "nothing may be written through the symlink"
        );
    }

    #[test]
    fn relative_escape_outside_output_dir_is_rejected() {
        let work = tempfile::tempdir().unwrap();
        let output_dir = work.path().join("output");
        let publish_dir = work.path().join("publish");
        fs::create_dir_all(&publish_dir).unwrap();
        let cfg = cfg(output_dir.clone(), Some(publish_dir.clone()));

        // An output path that is not under output_dir cannot be mapped.
        let stray = write_cbz(work.path(), "stray.cbz", b"x");
        assert!(dest_for(&stray, &cfg).is_err());

        // A relative output that would resolve outside output_dir is rejected.
        let escaped = write_cbz(&output_dir, "nested/../../escaped.cbz", b"x");
        let err = dest_for(&escaped, &cfg).unwrap_err();
        assert!(matches!(err, ConvertError::UnsafePath(_)));
    }

    #[test]
    fn forced_copy_persists_verified_content_without_source() {
        let work = tempfile::tempdir().unwrap();
        let output_dir = work.path().join("output");
        let publish_dir = work.path().join("publish");
        fs::create_dir_all(&publish_dir).unwrap();
        let cfg = cfg(output_dir.clone(), Some(publish_dir.clone()));

        // Payload larger than one chunk so streaming is actually exercised.
        let payload: Vec<u8> = (0..(COPY_CHUNK_SIZE * 3 + 7))
            .map(|i| (i % 251) as u8)
            .collect();
        let src = write_cbz(&output_dir, "Series/v01.cbz", &payload);

        let summary =
            publish_all_impl(std::slice::from_ref(&src), &cfg, false, Strategy::Copy).unwrap();
        let dest = publish_dir.join("Series/v01.cbz");
        assert_eq!(summary.published, vec![dest.clone()]);
        assert_eq!(fs::read(&dest).unwrap(), payload);
        assert!(!src.exists());
        // No hidden temp may remain next to the destination.
        let leftovers: Vec<_> = publish_dir
            .join("Series")
            .read_dir()
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".mop-manga-pub-")
            })
            .collect();
        assert!(
            leftovers.is_empty(),
            "leftover publish temps: {leftovers:?}"
        );
    }

    #[test]
    fn real_cross_device_publish_falls_back_to_copy() {
        let work = tempfile::tempdir().unwrap();
        let output_dir = work.path().join("output");
        let src = write_cbz(&output_dir, "Series/v01.cbz", b"cross-device data");

        // /dev/shm is a separate tmpfs on Linux; when it is not usable or on
        // the same device the forced-copy test above already covers the branch.
        let shm = PathBuf::from("/dev/shm");
        let Ok(meta_out) = fs::metadata(&output_dir) else {
            return;
        };
        let Ok(meta_shm) = fs::metadata(&shm) else {
            return;
        };
        if meta_out.dev() == meta_shm.dev() {
            return;
        }
        let publish_dir = shm.join(format!("mop-pub-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&publish_dir);
        fs::create_dir_all(&publish_dir).unwrap();

        let cfg = cfg(output_dir, Some(publish_dir.clone()));
        let res = publish_all(std::slice::from_ref(&src), &cfg, false);
        let _ = fs::remove_dir_all(&publish_dir);
        let summary = res.unwrap();
        assert!(summary.published[0].starts_with(&shm));
        assert!(!src.exists());
    }

    #[test]
    fn partial_failure_removes_own_artifacts_and_keeps_originals() {
        let work = tempfile::tempdir().unwrap();
        let output_dir = work.path().join("output");
        let publish_dir = work.path().join("publish");
        fs::create_dir_all(&publish_dir).unwrap();
        let cfg = cfg(output_dir.clone(), Some(publish_dir.clone()));

        let v1 = write_cbz(&output_dir, "Series/v01.cbz", b"first volume");
        let v2 = write_cbz(&output_dir, "Series/v02.cbz", b"second volume");

        // The second destination is already occupied: the collision preflight
        // must fail the whole run before anything is published, leaving both
        // outputs and the existing library copy intact.
        let existing = write_cbz(&publish_dir, "Series/v02.cbz", b"pre-existing v2");

        let err = publish_all(&[v1.clone(), v2.clone()], &cfg, false).unwrap_err();
        assert!(matches!(err, ConvertError::OutputExists));
        assert!(
            v1.exists() && v2.exists(),
            "outputs must survive a partial failure"
        );
        assert_eq!(fs::read(&existing).unwrap(), b"pre-existing v2");
        assert!(!publish_dir.join("Series/v01.cbz").exists());
    }

    #[test]
    fn mid_run_failure_rolls_back_earlier_published_volumes() {
        use std::os::unix::fs::PermissionsExt;

        let work = tempfile::tempdir().unwrap();
        let output_dir = work.path().join("output");
        let publish_dir = work.path().join("publish");
        fs::create_dir_all(&publish_dir).unwrap();
        let cfg = cfg(output_dir.clone(), Some(publish_dir.clone()));

        let v1 = write_cbz(&output_dir, "Writable/v01.cbz", b"first volume");
        // A read-only destination dir makes the *second* publish fail after
        // the first one already succeeded.
        let ro = publish_dir.join("ReadOnly");
        fs::create_dir_all(&ro).unwrap();
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
        let v2 = write_cbz(&output_dir, "ReadOnly/v02.cbz", b"second volume");

        let err = publish_all(&[v1.clone(), v2.clone()], &cfg, false).unwrap_err();
        // Restore permissions so tempdir cleanup can always proceed.
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            matches!(err, ConvertError::Io(_)),
            "expected an io failure writing into the read-only dir"
        );

        assert!(
            v1.exists() && v2.exists(),
            "outputs must survive a mid-run failure"
        );
        assert!(
            !publish_dir.join("Writable/v01.cbz").exists(),
            "artifact from the failed run must be removed"
        );
        assert!(!publish_dir.join("ReadOnly/v02.cbz").exists());
    }

    #[test]
    fn published_files_and_created_publish_dirs_are_readable() {
        use std::os::unix::fs::PermissionsExt;

        let work = tempfile::tempdir().unwrap();
        let output_dir = work.path().join("output");
        let publish_dir = work.path().join("newlib");
        let cfg = cfg(output_dir.clone(), Some(publish_dir.clone()));

        let src = write_cbz(&output_dir, "Series/v01.cbz", b"cbz-data");
        fs::set_permissions(&src, fs::Permissions::from_mode(0o600)).unwrap();

        let summary =
            publish_all_impl(std::slice::from_ref(&src), &cfg, false, Strategy::Auto).unwrap();
        let dest = publish_dir.join("Series/v01.cbz");
        assert_eq!(summary.published, vec![dest.clone()]);
        assert_eq!(
            fs::metadata(&publish_dir).unwrap().permissions().mode() & 0o777,
            permissions::PUBLIC_DIR_MODE
        );
        assert_eq!(
            fs::metadata(dest.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            permissions::PUBLIC_DIR_MODE
        );
        assert_eq!(
            fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
            permissions::PUBLIC_FILE_MODE
        );
        assert!(!src.exists());
    }

    #[test]
    fn copied_published_file_is_readable() {
        use std::os::unix::fs::PermissionsExt;

        let work = tempfile::tempdir().unwrap();
        let output_dir = work.path().join("output");
        let publish_dir = work.path().join("publish");
        fs::create_dir_all(&publish_dir).unwrap();
        let cfg = cfg(output_dir.clone(), Some(publish_dir.clone()));

        let src = write_cbz(&output_dir, "Series/v01.cbz", b"copied-data");
        fs::set_permissions(&src, fs::Permissions::from_mode(0o600)).unwrap();

        publish_all_impl(std::slice::from_ref(&src), &cfg, false, Strategy::Copy).unwrap();
        let dest = publish_dir.join("Series/v01.cbz");
        assert_eq!(
            fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
            permissions::PUBLIC_FILE_MODE
        );
    }
}
