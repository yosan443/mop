//! Safe migration of existing converted CBZ files into canonical series
//! folders. Never overwrites, copies, or deletes media files.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde::Serialize;
use walkdir::WalkDir;

use crate::config::MangaConfig;
use crate::error::ConvertError;
use crate::paths;
use crate::series::{self, ResolveInput, SeriesResolver};
use crate::title;

static MIGRATION_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize)]
pub struct MigrationItem {
    pub action: &'static str,
    pub source: String,
    pub destination: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MigrationReport {
    pub dry_run: bool,
    pub scanned: usize,
    pub moved: usize,
    pub planned: usize,
    pub unchanged: usize,
    pub conflicts: usize,
    pub failed: usize,
    pub items: Vec<MigrationItem>,
}

impl MigrationReport {
    pub fn summary_line(&self) -> String {
        format!(
            "status={} dry_run={} scanned={} moved={} planned={} unchanged={} conflicts={} failed={}",
            if self.failed > 0 { "partial" } else { "success" },
            self.dry_run,
            self.scanned,
            self.moved,
            self.planned,
            self.unchanged,
            self.conflicts,
            self.failed
        )
    }
}

/// Move existing `.cbz` files under `output_dir` into `<series>/` folders.
/// Dry-run only computes the plan. The process holds a plugin-local lock so
/// two migration jobs cannot race each other.
pub fn migrate_cook(
    cfg: &MangaConfig,
    resolver: &SeriesResolver,
    dry_run: bool,
    cancel: &AtomicBool,
) -> Result<MigrationReport, ConvertError> {
    let _guard = MIGRATION_LOCK
        .lock()
        .map_err(|_| ConvertError::Convert("migration lock poisoned".into()))?;
    let output_dir = &cfg.output_dir;
    let meta = fs::symlink_metadata(output_dir).map_err(|e| {
        ConvertError::Convert(format!(
            "output_dir {} is not accessible: {e}",
            output_dir.display()
        ))
    })?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(ConvertError::Convert(format!(
            "output_dir {} must be a real directory, not a symlink or file",
            output_dir.display()
        )));
    }

    // Collect and sort before changing anything so dry-run and apply see the
    // same plan, with normal library files winning over `_review` duplicates.
    let mut sources = Vec::new();
    for entry in WalkDir::new(output_dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0 || !entry.file_name().to_string_lossy().starts_with('.')
        })
    {
        let entry = entry.map_err(|e| ConvertError::Convert(format!("walk error: {e}")))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let is_cbz = entry
            .path()
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cbz"));
        if is_cbz {
            sources.push(entry.into_path());
        }
    }
    sources.sort_by(|a, b| {
        let a_review = is_in_review(output_dir, a);
        let b_review = is_in_review(output_dir, b);
        a_review.cmp(&b_review).then_with(|| a.cmp(b))
    });

    let mut report = MigrationReport {
        dry_run,
        scanned: sources.len(),
        moved: 0,
        planned: 0,
        unchanged: 0,
        conflicts: 0,
        failed: 0,
        items: Vec::new(),
    };
    let mut source_parents: HashSet<PathBuf> = HashSet::new();
    let mut planned_dests: HashSet<PathBuf> = HashSet::new();

    for source in &sources {
        if cancel.load(Ordering::SeqCst) {
            return Err(ConvertError::Canceled);
        }
        let input = build_migration_input(output_dir, source);
        let series_name = resolver.resolve_for_migration(cfg, &input, !dry_run);
        let Some(series_name) = series::safe_series_name(&series_name) else {
            report.failed += 1;
            report.items.push(MigrationItem {
                action: "failed",
                source: source.display().to_string(),
                destination: None,
                reason: Some("resolved series name is not a safe directory name".into()),
            });
            continue;
        };
        let volume_key = migration_volume_key(output_dir, source);
        let file_stem = source
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "volume".into());
        let file_name = match &volume_key {
            title::VolumeKey::Unknown => {
                let safe_stem = paths::sanitize_filename(file_stem.trim());
                let safe_stem = if safe_stem.trim().is_empty() || safe_stem.starts_with('.') {
                    "volume".to_string()
                } else {
                    safe_stem
                };
                format!("{safe_stem}.cbz")
            }
            _ => title::volume_file_name(&series_name, &volume_key, &file_stem),
        };
        let dest_dir = output_dir.join(&series_name);
        let dest = dest_dir.join(&file_name);

        // Path shape is derived from safe components; check again anyway.
        if dest_dir.parent() != Some(output_dir.as_path())
            || dest.parent() != Some(dest_dir.as_path())
            || dest == *output_dir
        {
            report.failed += 1;
            report.items.push(MigrationItem {
                action: "failed",
                source: source.display().to_string(),
                destination: Some(dest.display().to_string()),
                reason: Some("destination escaped output_dir".into()),
            });
            continue;
        }

        if dest == *source {
            report.unchanged += 1;
            report.items.push(MigrationItem {
                action: "unchanged",
                source: source.display().to_string(),
                destination: Some(dest.display().to_string()),
                reason: None,
            });
            continue;
        }

        if let Some(reason) = destination_conflict(&dest_dir, &dest) {
            report.conflicts += 1;
            report.items.push(MigrationItem {
                action: "conflict",
                source: source.display().to_string(),
                destination: Some(dest.display().to_string()),
                reason: Some(reason),
            });
            continue;
        }

        if planned_dests.contains(&dest) {
            report.conflicts += 1;
            report.items.push(MigrationItem {
                action: "conflict",
                source: source.display().to_string(),
                destination: Some(dest.display().to_string()),
                reason: Some(
                    "destination is already used by an earlier source in this migration".into(),
                ),
            });
            continue;
        }

        if dry_run {
            planned_dests.insert(dest.clone());
            report.planned += 1;
            report.items.push(MigrationItem {
                action: "planned",
                source: source.display().to_string(),
                destination: Some(dest.display().to_string()),
                reason: None,
            });
            continue;
        }

        match prepare_destination_dir(&dest_dir) {
            Ok(()) => {}
            Err(reason) => {
                report.failed += 1;
                report.items.push(MigrationItem {
                    action: "failed",
                    source: source.display().to_string(),
                    destination: Some(dest.display().to_string()),
                    reason: Some(reason),
                });
                continue;
            }
        }
        // Re-check immediately before rename to narrow the race window.
        if fs::symlink_metadata(&dest).is_ok() {
            report.conflicts += 1;
            report.items.push(MigrationItem {
                action: "conflict",
                source: source.display().to_string(),
                destination: Some(dest.display().to_string()),
                reason: Some("destination appeared before move".into()),
            });
            continue;
        }
        if let Err(e) = fs::rename(source, &dest) {
            let reason = if e.raw_os_error() == Some(18) || e.kind() == ErrorKind::CrossesDevices {
                "cross-device move refused (no copy/delete)".to_string()
            } else {
                format!("rename failed: {e}")
            };
            report.failed += 1;
            report.items.push(MigrationItem {
                action: "failed",
                source: source.display().to_string(),
                destination: Some(dest.display().to_string()),
                reason: Some(reason),
            });
            continue;
        }
        if let Err(e) = fs::set_permissions(&dest, fs::Permissions::from_mode(0o644)) {
            // Try to put the file back without overwriting anything.
            let rollback = fs::rename(&dest, source);
            report.failed += 1;
            report.items.push(MigrationItem {
                action: "failed",
                source: source.display().to_string(),
                destination: if rollback.is_ok() {
                    None
                } else {
                    Some(dest.display().to_string())
                },
                reason: Some(format!("permission update failed: {e}")),
            });
            continue;
        }
        report.moved += 1;
        report.items.push(MigrationItem {
            action: "moved",
            source: source.display().to_string(),
            destination: Some(dest.display().to_string()),
            reason: None,
        });
        if let Some(parent) = source.parent() {
            collect_source_dirs(output_dir, parent, &mut source_parents);
        }
    }

    if !dry_run && report.failed == 0 {
        cleanup_empty_dirs(output_dir, source_parents);
    }
    Ok(report)
}

fn is_in_review(output_dir: &Path, path: &Path) -> bool {
    path.strip_prefix(output_dir)
        .ok()
        .and_then(|rel| rel.components().next())
        .map(|c| {
            c.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case("_review")
        })
        .unwrap_or(false)
}

fn build_migration_input(output_dir: &Path, source: &Path) -> ResolveInput {
    let mut candidates = Vec::new();
    if let Some(stem) = source.file_stem() {
        candidates.push(stem.to_string_lossy().into_owned());
    }
    let mut rel_dirs: Vec<String> = source
        .strip_prefix(output_dir)
        .ok()
        .map(|rel| {
            rel.parent()
                .map(|p| {
                    p.components()
                        .filter_map(|c| {
                            let s = c.as_os_str().to_string_lossy().into_owned();
                            if s.is_empty()
                                || s == "."
                                || s.eq_ignore_ascii_case("_review")
                                || s.starts_with('.')
                            {
                                None
                            } else {
                                Some(s)
                            }
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
        .unwrap_or_default();
    // Deepest folder first, then parent folders.
    rel_dirs.reverse();
    for dir in rel_dirs {
        if !candidates.contains(&dir) {
            candidates.push(dir);
        }
    }
    let mut authors = Vec::new();
    for candidate in &candidates {
        for author in title::extract_bracket_clues(candidate) {
            if !authors.contains(&author) {
                authors.push(author);
            }
        }
    }
    // Only keep candidates that still have a meaningful cleaned title.
    candidates.retain(|c| !title::clean_series_candidate(c).trim().is_empty());
    ResolveInput {
        candidates,
        authors,
    }
}

fn migration_volume_key(output_dir: &Path, source: &Path) -> title::VolumeKey {
    let mut keys = Vec::new();
    if let Some(stem) = source.file_stem() {
        keys.push(stem.to_string_lossy().into_owned());
    }
    if let Ok(rel) = source.strip_prefix(output_dir) {
        if let Some(parent) = rel.parent() {
            for c in parent.components().rev() {
                let s = c.as_os_str().to_string_lossy().into_owned();
                if !s.is_empty() && s != "." && !s.eq_ignore_ascii_case("_review") {
                    keys.push(s);
                }
            }
        }
    }
    for name in keys {
        let key = title::parse_volume(&name);
        if !matches!(key, title::VolumeKey::Unknown) {
            return key;
        }
    }
    title::VolumeKey::Unknown
}

fn destination_conflict(dest_dir: &Path, dest: &Path) -> Option<String> {
    if let Ok(meta) = fs::symlink_metadata(dest_dir) {
        if meta.file_type().is_symlink() {
            return Some("destination series path is a symlink".into());
        }
        if !meta.is_dir() {
            return Some("destination series path exists and is not a directory".into());
        }
    }
    if fs::symlink_metadata(dest).is_ok() {
        return Some("destination already exists; no overwrite".into());
    }
    None
}

fn prepare_destination_dir(dest_dir: &Path) -> Result<(), String> {
    match fs::symlink_metadata(dest_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err("destination series path is not a real directory".into());
            }
            Ok(())
        }
        Err(e) if e.kind() == ErrorKind::NotFound => match fs::create_dir(dest_dir) {
            Ok(()) => {
                fs::set_permissions(dest_dir, fs::Permissions::from_mode(0o755))
                    .map_err(|e| format!("cannot set new series directory mode: {e}"))?;
                Ok(())
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                let meta = fs::symlink_metadata(dest_dir)
                    .map_err(|e| format!("cannot verify series directory: {e}"))?;
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    Err("destination series path is not a real directory".into())
                } else {
                    Ok(())
                }
            }
            Err(e) => Err(format!("cannot create series directory: {e}")),
        },
        Err(e) => Err(format!("cannot inspect destination series directory: {e}")),
    }
}

fn collect_source_dirs(output_dir: &Path, start: &Path, out: &mut HashSet<PathBuf>) {
    let mut current = start.to_path_buf();
    while current != *output_dir && current.starts_with(output_dir) {
        out.insert(current.clone());
        match current.parent() {
            Some(parent) => current = parent.to_path_buf(),
            None => break,
        }
    }
}

fn cleanup_empty_dirs(output_dir: &Path, mut dirs: HashSet<PathBuf>) {
    let mut ordered: Vec<PathBuf> = dirs.drain().collect();
    ordered.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for dir in ordered {
        if dir == *output_dir || !dir.starts_with(output_dir) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&dir) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        // remove_dir refuses non-empty directories and never recurses.
        let _ = fs::remove_dir(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn cfg_for(output: &Path) -> MangaConfig {
        MangaConfig {
            output_dir: output.to_path_buf(),
            series_resolver_enabled: false,
            ..MangaConfig::default()
        }
    }

    #[test]
    fn migration_plans_then_moves_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("cook");
        fs::create_dir_all(out.join("DLRAW.AC_Make_Heroine_Ga_Osugiru vol 01-05")).unwrap();
        fs::create_dir_all(out.join("_review/hinakonote")).unwrap();
        fs::create_dir_all(out.join("hinakonote")).unwrap();
        let v1 = out
            .join("DLRAW.AC_Make_Heroine_Ga_Osugiru vol 01-05")
            .join("v01.cbz");
        fs::write(&v1, b"one").unwrap();
        let v2 = out.join("hinakonote").join("hinakonote v04.cbz");
        fs::write(&v2, b"two").unwrap();
        let review = out
            .join("_review/hinakonote")
            .join("13DL.me_[三月] ひなこのーと 第03巻.cbz");
        fs::write(&review, b"three").unwrap();
        let blocker = out.join("Make Heroine Ga Osugiru");
        fs::create_dir_all(&blocker).unwrap();
        let existing = blocker.join("Make Heroine Ga Osugiru v01.cbz");
        fs::write(&existing, b"existing").unwrap();

        let cfg = cfg_for(&out);
        let resolver = SeriesResolver::new(&dir.path().join("work"));
        let cancel = AtomicBool::new(false);

        let plan = migrate_cook(&cfg, &resolver, true, &cancel).unwrap();
        assert_eq!(plan.scanned, 4);
        assert_eq!(plan.planned, 1, "{:?}", plan.items); // hinakonote v04
        assert_eq!(plan.unchanged, 2); // canonical v04 and the existing blocker file
        assert_eq!(plan.conflicts, 1); // legacy v01 collides with existing
        assert_eq!(plan.failed, 0);
        assert!(v1.exists() && existing.exists());
        assert!(!out.join("hinakonote/hinakonote v02.cbz").exists());

        let report = migrate_cook(&cfg, &resolver, false, &cancel).unwrap();
        assert_eq!(report.moved, 1);
        assert_eq!(report.conflicts, 1);
        assert_eq!(report.failed, 0);
        // v04 was already in the canonical folder and stays untouched.
        assert!(v2.exists());
        assert_eq!(fs::read(&v2).unwrap(), b"two");
        // Conflict source and existing file remain byte-for-byte untouched.
        assert_eq!(fs::read(&v1).unwrap(), b"one");
        assert_eq!(fs::read(&existing).unwrap(), b"existing");
        // Review source moved to its series, duplicate folder removed after
        // becoming empty? The existing `hinakonote` series owns v04, so review
        // maps to its canonical title and moves.
        let review_moved = out.join("ひなこのーと/ひなこのーと v03.cbz");
        assert!(review_moved.exists());
        let mode = fs::metadata(&review_moved).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644);
        assert!(!out.join("_review/hinakonote").exists());
        assert_eq!(fs::read(&review_moved).unwrap(), b"three");

        // Re-run is idempotent for already moved files.
        let again = migrate_cook(&cfg, &resolver, false, &cancel).unwrap();
        assert_eq!(again.moved, 0);
        assert_eq!(again.unchanged, 3);
    }

    #[test]
    fn migration_never_removes_non_empty_legacy_directories() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("cook");
        let legacy = out.join("よわよわ先生-01");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join("よわよわ先生-01.cbz"), b"cbz").unwrap();
        fs::write(legacy.join("notes.txt"), b"keep").unwrap();
        let cfg = cfg_for(&out);
        let resolver = SeriesResolver::new(&dir.path().join("work"));
        let cancel = AtomicBool::new(false);
        let report = migrate_cook(&cfg, &resolver, false, &cancel).unwrap();
        assert_eq!(report.moved, 1);
        assert!(legacy.join("notes.txt").exists());
        let dest = out.join("よわよわ先生/よわよわ先生 v01.cbz");
        assert!(dest.exists(), "{:?}", report.items);
        assert_eq!(fs::read(dest).unwrap(), b"cbz");
        // The non-empty legacy folder stays.
        assert!(legacy.is_dir());
    }

    #[test]
    fn migration_dry_run_reports_duplicate_destinations_as_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("cook");
        fs::create_dir_all(out.join("legacy/a")).unwrap();
        fs::create_dir_all(out.join("legacy/b")).unwrap();
        fs::write(out.join("legacy/a/Same Series v01.cbz"), b"a").unwrap();
        fs::write(out.join("legacy/b/Same Series v01.cbz"), b"b").unwrap();
        fs::create_dir_all(out.join(".hidden")).unwrap();
        fs::write(out.join(".hidden/Same Series v02.cbz"), b"hidden").unwrap();
        let cfg = cfg_for(&out);
        let resolver = SeriesResolver::new(&dir.path().join("work"));
        let cancel = AtomicBool::new(false);
        let report = migrate_cook(&cfg, &resolver, true, &cancel).unwrap();
        assert_eq!(report.scanned, 2);
        assert_eq!(report.planned, 1);
        assert_eq!(report.conflicts, 1);
        assert_eq!(report.failed, 0);
        let report_again = migrate_cook(&cfg, &resolver, true, &cancel).unwrap();
        assert_eq!(report_again.planned, 1);
        assert_eq!(report_again.conflicts, 1);
        assert!(!report.items.iter().any(|i| i.source.contains(".hidden")));
    }

    #[test]
    fn migration_rejects_missing_output_dir() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = cfg_for(&dir.path().join("missing"));
        let resolver = SeriesResolver::new(dir.path());
        let cancel = AtomicBool::new(false);
        assert!(migrate_cook(&cfg, &resolver, false, &cancel).is_err());
        assert!(!dir.path().join("missing").exists());
    }
}
