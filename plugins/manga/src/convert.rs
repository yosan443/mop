use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use tracing::{debug, info, warn};

use crate::archive;
use crate::cbz;
use crate::comicinfo;
use crate::config::MangaConfig;
use crate::error::{ConvertError, Reason};
use crate::image;
use crate::layout::{self, VolumeUnit};
use crate::paths;
use crate::publish;
use crate::series::{self, ResolveInput, SeriesResolver};
use crate::title::{self, VolumeKey};

/// Per-invocation options for a single conversion job.
pub struct ConvertOptions {
    pub password: Option<String>,
    pub keep_work_dir_on_error: bool,
    pub dry_run: bool,
}

/// Outcome of a single conversion job, ready for status logging.
pub struct ConvertResult {
    pub status: &'static str,
    pub reason: Option<Reason>,
    pub output: Option<PathBuf>,
    pub outputs: Vec<PathBuf>,
    pub pages: Option<u32>,
    pub videos: Option<u32>,
    pub error: Option<String>,
}

/// Per-volume result inside one job.
#[derive(Debug)]
pub enum VolumeOutcome {
    Built(PathBuf, u32),
    Skipped(PathBuf),
}

/// Log a greppable, journald-friendly status line.
pub fn log_status(result: &ConvertResult, input: &Path) {
    let mut line = format!("status={} input={}", result.status, input.display());
    if let Some(r) = result.reason {
        line.push_str(&format!(" reason={}", r.as_str()));
    }
    if let Some(out) = &result.output {
        line.push_str(&format!(" output={}", out.display()));
    }
    if !result.outputs.is_empty() {
        let joined = result
            .outputs
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(",");
        line.push_str(&format!(" outputs=[{joined}]"));
    }
    if let Some(p) = result.pages {
        line.push_str(&format!(" pages={p}"));
    }
    if let Some(v) = result.videos {
        line.push_str(&format!(" videos={v}"));
    }
    if let Some(e) = &result.error {
        line.push_str(&format!(" error=\"{e}\""));
    }
    info!("{line}");
}

/// Convert a single archive to one or more WebP-based CBZs.
#[cfg(test)]
pub fn convert_one(input: &Path, cfg: &MangaConfig, opts: &ConvertOptions) -> ConvertResult {
    convert_one_cancellable(input, cfg, opts, &AtomicBool::new(false))
}

/// Convert a single archive while observing `cancel` at safe checkpoints.
/// Cancellation discards only hidden staging files and the per-job temporary
/// work directory; existing final media files are never deleted.
#[cfg(test)]
pub fn convert_one_cancellable(
    input: &Path,
    cfg: &MangaConfig,
    opts: &ConvertOptions,
    cancel: &AtomicBool,
) -> ConvertResult {
    convert_one_cancellable_with_resolver(input, cfg, opts, cancel, None)
}

/// Convert a single archive with an optional shared series resolver. The
/// resolver is used for split-volume output and shares cache/singleflight with
/// other conversions and cook migration.
pub fn convert_one_cancellable_with_resolver(
    input: &Path,
    cfg: &MangaConfig,
    opts: &ConvertOptions,
    cancel: &AtomicBool,
    resolver: Option<&SeriesResolver>,
) -> ConvertResult {
    debug!("status=started input={}", input.display());

    let result =
        |status, reason: Option<Reason>, output, outputs: Vec<PathBuf>, pages, videos, error| {
            ConvertResult {
                status,
                reason,
                output,
                outputs,
                pages,
                videos,
                error,
            }
        };

    let outcome = run(input, cfg, opts, cancel, resolver);
    let res = match outcome {
        Err(ConvertError::OutputExists) => result(
            "skipped",
            Some(Reason::OutputExists),
            Some(effective_output_path(input, cfg)),
            Vec::new(),
            None,
            None,
            None,
        ),
        Err(ConvertError::PasswordRequired) => result(
            "skipped",
            Some(Reason::PasswordRequired),
            None,
            Vec::new(),
            None,
            None,
            None,
        ),
        Err(ConvertError::Canceled) => result(
            "canceled",
            Some(Reason::Canceled),
            None,
            Vec::new(),
            None,
            None,
            None,
        ),
        Err(e) => {
            let reason = e.reason();
            result(
                "failed",
                Some(reason),
                None,
                Vec::new(),
                None,
                None,
                Some(e.to_string()),
            )
        }
        Ok(outcomes) => {
            let built: Vec<PathBuf> = outcomes
                .iter()
                .filter_map(|o| match o {
                    VolumeOutcome::Built(p, _) => Some(p.clone()),
                    VolumeOutcome::Skipped(_) => None,
                })
                .collect();
            let skipped: Vec<PathBuf> = outcomes
                .iter()
                .filter_map(|o| match o {
                    VolumeOutcome::Skipped(p) => Some(p.clone()),
                    VolumeOutcome::Built(_, _) => None,
                })
                .collect();
            let total_pages: u32 = outcomes
                .iter()
                .filter_map(|o| match o {
                    VolumeOutcome::Built(_, p) => Some(*p),
                    VolumeOutcome::Skipped(_) => None,
                })
                .sum();
            if built.is_empty() {
                result(
                    "skipped",
                    Some(Reason::OutputExists),
                    None,
                    skipped,
                    None,
                    None,
                    None,
                )
            } else {
                result(
                    "success",
                    None,
                    built.first().cloned(),
                    built,
                    Some(total_pages),
                    None,
                    None,
                )
            }
        }
    };
    log_status(&res, input);
    res
}

/// The output path reported for an input: the final output location, or its
/// publish-dir location when publication is configured.
fn effective_output_path(input: &Path, cfg: &MangaConfig) -> PathBuf {
    mapped_output(output_path(input, cfg), cfg)
}

/// Map an output-dir path to its publish-dir equivalent when publishing.
fn mapped_output(out: PathBuf, cfg: &MangaConfig) -> PathBuf {
    if cfg.publish_dir.is_some() {
        if let Ok(p) = publish::dest_for(&out, cfg) {
            return p;
        }
    }
    out
}

fn output_path(input: &Path, cfg: &MangaConfig) -> PathBuf {
    cfg.output_dir.join(paths::output_stem(input))
}

fn is_canceled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::SeqCst)
}

fn run(
    input: &Path,
    cfg: &MangaConfig,
    opts: &ConvertOptions,
    cancel: &AtomicBool,
    resolver: Option<&SeriesResolver>,
) -> Result<Vec<VolumeOutcome>, ConvertError> {
    if is_canceled(cancel) {
        return Err(ConvertError::Canceled);
    }
    // Validate the input is a regular file.
    let meta = fs::metadata(input)?;
    if !meta.is_file() {
        return Err(ConvertError::UnsupportedFileType(format!(
            "{} is not a regular file",
            input.display()
        )));
    }

    // Input size guard.
    if meta.len() > cfg.max_input_size_gib * (1 << 30) {
        return Err(ConvertError::LimitExceeded(format!(
            "input exceeds {} GiB",
            cfg.max_input_size_gib
        )));
    }

    let outer_stem = paths::output_base(input);

    if !cfg.split_volumes {
        return run_legacy(input, cfg, opts, &outer_stem, cancel);
    }

    let has_password = opts.password.is_some();

    if opts.dry_run {
        return dry_run(input, cfg, has_password, &outer_stem, cancel);
    }

    // Unique temp work dir under cfg.work_dir.
    fs::create_dir_all(&cfg.work_dir)?;
    let temp = tempfile::Builder::new()
        .prefix("job-")
        .tempdir_in(&cfg.work_dir)
        .map_err(ConvertError::Io)?;
    let work = temp.keep();

    let cleanup = |keep: bool| {
        if !keep {
            let _ = fs::remove_dir_all(&work);
        }
    };

    // Open archive (with passphrase if provided).
    let mut archive = match archive::open(input, opts.password.as_deref()) {
        Ok(a) => a,
        Err(e) => {
            cleanup(false);
            return Err(e);
        }
    };

    // Cumulative limits across outer + nested extraction.
    let limits = cfg.as_extract_limits();
    let mut tracker = archive::ExtractTracker::new(&limits);

    // Extract to <work>/raw preserving structure.
    let raw = work.join("raw");
    fs::create_dir_all(&raw)?;
    let extracted = match archive::extract_cancellable(
        &mut archive,
        &raw,
        &limits,
        has_password,
        &mut tracker,
        cancel,
    ) {
        Ok(r) => r,
        Err(e) => {
            cleanup(opts.keep_work_dir_on_error && !matches!(e, ConvertError::Canceled));
            return Err(e);
        }
    };
    if is_canceled(cancel) {
        cleanup(false);
        return Err(ConvertError::Canceled);
    }

    if extracted.file_count == 0 {
        cleanup(false);
        return Err(ConvertError::Convert(format!(
            "{}: no files extracted",
            input.display()
        )));
    }

    // Peel single-directory wrappers (repeatedly).
    let mut root = raw;
    if let Err(e) = unwrap_wrappers(&mut root, cancel) {
        cleanup(opts.keep_work_dir_on_error && !matches!(e, ConvertError::Canceled));
        return Err(e);
    }

    // Re-expand nested archives (depth-limited, cumulative limits).
    if let Err(e) = unpack_nested(
        &root,
        cfg,
        &mut tracker,
        cfg.max_nested_extract_depth,
        cancel,
    ) {
        cleanup(opts.keep_work_dir_on_error && !matches!(e, ConvertError::Canceled));
        return Err(e);
    }
    if is_canceled(cancel) {
        cleanup(false);
        return Err(ConvertError::Canceled);
    }

    // Detect volume units.
    let units = layout::find_volumes(&root, cfg, &outer_stem)?;
    if units.is_empty() {
        cleanup(false);
        return Err(ConvertError::Convert(format!(
            "{}: no volume units found in extracted tree",
            input.display()
        )));
    }
    let units = layout::dedupe(units, cfg);

    // Series name and output roots. Deterministic clues are always available;
    // external resolution can refine them when enabled.
    let series = resolve_series(&outer_stem, &root, &units, cfg, resolver);
    let series_root = if cfg.series_subdir {
        cfg.output_dir.join(&series)
    } else {
        cfg.output_dir.clone()
    };
    let review_root = cfg
        .output_dir
        .join("_review")
        .join(paths::sanitize_filename(&outer_stem));

    // Build each volume into a hidden temporary file first. Final output names
    // are only touched after every volume of this job has been built (see
    // `finalize`), so pre-existing CBZ files stay intact when a later volume
    // fails.
    let mut outcomes: Vec<VolumeOutcome> = Vec::new();
    let mut built: Vec<BuiltVolume> = Vec::new();
    let mut failed: Option<ConvertError> = None;
    for (i, unit) in units.iter().enumerate() {
        if is_canceled(cancel) {
            discard_staged(&built);
            cleanup(false);
            return Err(ConvertError::Canceled);
        }
        let file_name = title::volume_file_name(&series, &unit.volume_key, &unit.raw_name);
        let dest_dir = if low_confidence_unit(unit, &units) {
            review_root.clone()
        } else {
            series_root.clone()
        };
        let final_path = dest_dir.join(&file_name);

        if publish::destination_blocked(&final_path, cfg)? {
            // Report the real final location (publish destination when
            // publishing) that caused the skip.
            let reported = mapped_output(final_path.clone(), cfg);
            info!(
                "status=skipped input={} output={} reason=output_exists",
                input.display(),
                reported.display()
            );
            outcomes.push(VolumeOutcome::Skipped(reported));
            continue;
        }

        let staging = work.join(format!("staging-{i}"));
        fs::create_dir_all(&staging)?;

        let mut pages: u32 = 0;
        if let Err(e) = stage_files(&unit.dir, &staging, cfg, &mut pages, cancel) {
            failed = Some(e);
            break;
        }
        if is_canceled(cancel) {
            discard_staged(&built);
            cleanup(false);
            return Err(ConvertError::Canceled);
        }

        // Carry the outer ComicInfo.xml into the volume, then fill in
        // Series/Volume/Title.
        let _ = comicinfo::copy_if_present(&root, &staging)?;
        let display_title = file_name.trim_end_matches(".cbz");
        let volume_number = match unit.volume_key {
            VolumeKey::Number(n) => Some(n),
            VolumeKey::Part(p) => Some(p.number()),
            _ => None,
        };
        if let Err(e) = comicinfo::ensure(&staging, &series, volume_number, display_title) {
            failed = Some(e);
            break;
        }

        match cbz::stage_cbz(&staging, &dest_dir, &file_name) {
            Ok(staged) => {
                if is_canceled(cancel) {
                    staged.discard();
                    discard_staged(&built);
                    cleanup(false);
                    return Err(ConvertError::Canceled);
                }
                info!(
                    "status=volume input={} output={} pages={}",
                    input.display(),
                    staged.final_path().display(),
                    pages
                );
                built.push(BuiltVolume { staged, pages });
            }
            Err(e) => {
                failed = Some(e);
                break;
            }
        }
    }

    if let Some(e) = failed {
        discard_staged(&built);
        cleanup(opts.keep_work_dir_on_error && !matches!(e, ConvertError::Canceled));
        return Err(e);
    }
    if is_canceled(cancel) {
        discard_staged(&built);
        cleanup(false);
        return Err(ConvertError::Canceled);
    }

    cleanup(false);
    match finalize(built, cfg) {
        Ok(finalized) => {
            outcomes.extend(finalized);
            Ok(outcomes)
        }
        Err(e) => Err(e),
    }
}

/// A volume whose CBZ has been fully written to a hidden temp file.
struct BuiltVolume {
    staged: cbz::StagedCbz,
    pages: u32,
}

fn discard_staged(built: &[BuiltVolume]) {
    for b in built {
        b.staged.discard();
    }
}

/// Activate every staged CBZ under its output name, then publish the complete
/// set when a publish_dir is configured.
///
/// - Existing output files are replaced only after every volume was built and
///   (when publishing) the whole set can be published. A replaced file is kept
///   under a backup until the job succeeds, so a later failure restores it.
/// - With a publish_dir the output dir is only an intermediate staging area:
///   `overwrite` applies to the never-replaced publish destinations, not to the
///   scratch output copies.
/// - Output copies are unlinked only after every volume is visible in the
///   publish area. Returned `Built` paths point at the final visible location.
fn finalize(
    built: Vec<BuiltVolume>,
    cfg: &MangaConfig,
) -> Result<Vec<VolumeOutcome>, ConvertError> {
    if built.is_empty() {
        return Ok(Vec::new());
    }
    let publish = cfg.publish_dir.is_some();
    let overwrite_output = cfg.overwrite || publish;

    // Preflight the publish area before touching any existing output file.
    if publish {
        for b in &built {
            let dest = publish::dest_for(b.staged.final_path(), cfg)?;
            if fs::symlink_metadata(&dest).is_ok() {
                discard_staged(&built);
                return Err(ConvertError::OutputExists);
            }
        }
    }

    let mut outcomes: Vec<VolumeOutcome> = Vec::new();
    let mut committed: Vec<cbz::CommittedCbz> = Vec::new();
    let mut page_counts: Vec<u32> = Vec::new();
    let mut remaining: Vec<Option<BuiltVolume>> = built.into_iter().map(Some).collect();
    for i in 0..remaining.len() {
        let volume = remaining[i].take().expect("volume present");
        let final_path = volume.staged.final_path().to_path_buf();
        match cbz::activate(volume.staged, overwrite_output) {
            Ok(c) => {
                page_counts.push(volume.pages);
                committed.push(c);
            }
            Err(ConvertError::OutputExists) => {
                // Another file appeared under this output name while building
                // (a race); keep the same skip semantics as pre-existing
                // outputs.
                outcomes.push(VolumeOutcome::Skipped(final_path));
            }
            Err(e) => {
                for c in committed.iter().rev() {
                    let _ = c.rollback();
                }
                for slot in remaining.iter().flatten() {
                    slot.staged.discard();
                }
                return Err(e);
            }
        }
    }

    if publish {
        if committed.is_empty() {
            return Ok(outcomes);
        }
        let outputs: Vec<PathBuf> = committed
            .iter()
            .map(|c| c.final_path().to_path_buf())
            .collect();
        match publish::publish_all(&outputs, cfg, false) {
            Ok(summary) => {
                for c in &committed {
                    let _ = c.finalize();
                }
                for (dest, pages) in summary.published.iter().zip(&page_counts) {
                    outcomes.push(VolumeOutcome::Built(dest.clone(), *pages));
                }
                Ok(outcomes)
            }
            Err(e) => {
                // Publication failed: keep the completed output copies and drop
                // their backups; nothing pre-existing was deleted.
                for c in &committed {
                    let _ = c.finalize();
                }
                Err(e)
            }
        }
    } else {
        for (c, pages) in committed.iter().zip(&page_counts) {
            outcomes.push(VolumeOutcome::Built(c.final_path().to_path_buf(), *pages));
        }
        for c in &committed {
            let _ = c.finalize();
        }
        Ok(outcomes)
    }
}

/// A unit goes to `_review/<outer-stem>/` when it is low confidence and the
/// job has more than one volume (a single flat volume stays in the series
/// folder so plain inputs keep their normal output path).
fn low_confidence_unit(unit: &VolumeUnit, units: &[VolumeUnit]) -> bool {
    units.len() > 1 && unit.confidence == title::Confidence::Low
}

/// Strip single-directory wrappers: while the root contains no files and
/// exactly one subdirectory, descend into it.
fn unwrap_wrappers(root: &mut PathBuf, cancel: &AtomicBool) -> Result<(), ConvertError> {
    loop {
        if is_canceled(cancel) {
            return Err(ConvertError::Canceled);
        }
        let mut files = 0usize;
        let mut dirs = Vec::new();
        for entry in fs::read_dir(&*root)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if archive::is_macos_metadata(&name) {
                continue;
            }
            let ft = entry.file_type()?;
            if ft.is_dir() {
                dirs.push(entry.path());
            } else if ft.is_file() {
                files += 1;
            }
        }
        if files == 0 && dirs.len() == 1 {
            *root = dirs.pop().expect("one dir");
        } else {
            return Ok(());
        }
    }
}

/// Re-expand archives inside the extracted tree, depth-limited. Each nested
/// archive is replaced by a directory of the same stem. Cumulative limits are
/// shared through `tracker`. Corrupt/non-archive files are skipped with a
/// warning; safety errors (limits, unsafe paths, passwords) abort the job.
fn unpack_nested(
    root: &Path,
    cfg: &MangaConfig,
    tracker: &mut archive::ExtractTracker,
    depth: usize,
    cancel: &AtomicBool,
) -> Result<(), ConvertError> {
    if is_canceled(cancel) {
        return Err(ConvertError::Canceled);
    }
    if depth == 0 {
        return Ok(());
    }
    let archives: Vec<PathBuf> = walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file() && paths::has_archive_extension(e.path()))
        .map(|e| e.into_path())
        .collect();

    for ar in archives {
        if is_canceled(cancel) {
            return Err(ConvertError::Canceled);
        }
        let mut handle = match archive::open(&ar, None) {
            Ok(a) => a,
            Err(e) => {
                warn!("skipping nested archive {}: {e}", ar.display());
                continue;
            }
        };
        let parent = ar.parent().unwrap_or(root).to_path_buf();
        let stem = paths::output_base(&ar);
        let dest = paths::unique_dest(&parent.join(stem));
        fs::create_dir_all(&dest)?;
        let limits = cfg.as_extract_limits();
        match archive::extract_cancellable(&mut handle, &dest, &limits, false, tracker, cancel) {
            Ok(_) => {
                debug!(
                    "unpacked nested archive {} -> {}",
                    ar.display(),
                    dest.display()
                );
                if let Err(e) = fs::remove_file(&ar) {
                    warn!("failed to remove nested archive {}: {e}", ar.display());
                }
            }
            Err(e) => {
                let _ = fs::remove_dir_all(&dest);
                match e {
                    ConvertError::LimitExceeded(_)
                    | ConvertError::UnsafePath(_)
                    | ConvertError::PasswordRequired
                    | ConvertError::Canceled => return Err(e),
                    other => warn!("skipping nested archive {}: {other}", ar.display()),
                }
            }
        }
    }

    unpack_nested(root, cfg, tracker, depth - 1, cancel)
}

/// Series name: deterministic clues from ComicInfo, outer input stem, inner
/// volume folder names, and the common prefix, optionally refined by the
/// configured search+LLM resolver.
fn resolve_series(
    outer_stem: &str,
    extracted_root: &Path,
    units: &[VolumeUnit],
    cfg: &MangaConfig,
    resolver: Option<&SeriesResolver>,
) -> String {
    let inner_names: Vec<String> = units.iter().map(|u| u.raw_name.clone()).collect();
    let common = layout::common_series(units);
    let comic_series = comicinfo::read_from_dir(extracted_root).and_then(|ci| ci.series);
    let mut authors = title::extract_bracket_clues(outer_stem);
    for name in &inner_names {
        for clue in title::extract_bracket_clues(name) {
            if !authors.contains(&clue) {
                authors.push(clue);
            }
        }
    }
    let input: ResolveInput = series::build_input(
        outer_stem,
        &inner_names,
        if common.trim().is_empty() {
            None
        } else {
            Some(&common)
        },
        comic_series.as_deref(),
        &authors,
    );
    match resolver {
        Some(r) => r.resolve(cfg, &input),
        None => input.deterministic(),
    }
}

/// Legacy path: 1 input -> 1 CBZ at `output_dir/<stem>.cbz` (flat staging).
fn run_legacy(
    input: &Path,
    cfg: &MangaConfig,
    opts: &ConvertOptions,
    outer_stem: &str,
    cancel: &AtomicBool,
) -> Result<Vec<VolumeOutcome>, ConvertError> {
    if is_canceled(cancel) {
        return Err(ConvertError::Canceled);
    }
    let final_path = output_path(input, cfg);

    // Early output-exists check (cheap; avoids wasted CPU). Without a
    // publish_dir this also covers the historical overwrite=false skip.
    if publish::destination_blocked(&final_path, cfg)? {
        return Err(ConvertError::OutputExists);
    }

    let has_password = opts.password.is_some();

    if opts.dry_run {
        return dry_run(input, cfg, has_password, outer_stem, cancel);
    }

    fs::create_dir_all(&cfg.work_dir)?;
    let temp = tempfile::Builder::new()
        .prefix("job-")
        .tempdir_in(&cfg.work_dir)
        .map_err(ConvertError::Io)?;
    let work = temp.keep();

    let cleanup = |keep: bool| {
        if !keep {
            let _ = fs::remove_dir_all(&work);
        }
    };

    let mut archive = match archive::open(input, opts.password.as_deref()) {
        Ok(a) => a,
        Err(e) => {
            cleanup(false);
            return Err(e);
        }
    };

    let raw = work.join("raw");
    fs::create_dir_all(&raw)?;
    let limits = cfg.as_extract_limits();
    let mut tracker = archive::ExtractTracker::new(&limits);
    let extracted = match archive::extract_cancellable(
        &mut archive,
        &raw,
        &limits,
        has_password,
        &mut tracker,
        cancel,
    ) {
        Ok(r) => r,
        Err(e) => {
            cleanup(opts.keep_work_dir_on_error && !matches!(e, ConvertError::Canceled));
            return Err(e);
        }
    };
    if is_canceled(cancel) {
        cleanup(false);
        return Err(ConvertError::Canceled);
    }

    if extracted.file_count == 0 {
        cleanup(false);
        return Err(ConvertError::Convert(format!(
            "{}: no files extracted",
            input.display()
        )));
    }

    let staging = work.join("staging");
    fs::create_dir_all(&staging)?;

    let mut pages: u32 = 0;
    if let Err(e) = stage_files(&raw, &staging, cfg, &mut pages, cancel) {
        cleanup(opts.keep_work_dir_on_error && !matches!(e, ConvertError::Canceled));
        return Err(e);
    }
    if is_canceled(cancel) {
        cleanup(false);
        return Err(ConvertError::Canceled);
    }

    let out_name = paths::output_stem(input);
    let staged = match cbz::stage_cbz(&staging, &cfg.output_dir, &out_name) {
        Ok(s) => s,
        Err(e) => {
            cleanup(false);
            return Err(e);
        }
    };
    if is_canceled(cancel) {
        staged.discard();
        cleanup(false);
        return Err(ConvertError::Canceled);
    }
    cleanup(false);
    finalize(vec![BuiltVolume { staged, pages }], cfg)
}

/// Walk the raw extracted tree and produce the staged tree that becomes the
/// CBZ. Returns an error if any image fails to transcode.
fn stage_files(
    raw: &Path,
    staging: &Path,
    cfg: &MangaConfig,
    pages: &mut u32,
    cancel: &AtomicBool,
) -> Result<(), ConvertError> {
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(raw)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .collect();
    files.sort();

    for path in files {
        if is_canceled(cancel) {
            return Err(ConvertError::Canceled);
        }
        let rel = path
            .strip_prefix(raw)
            .map_err(|_| ConvertError::Convert("internal: path outside raw tree".into()))?;
        let ext = rel.extension().map(|e| e.to_string_lossy().into_owned());
        let is_comicinfo = rel
            .file_name()
            .map(|f| f.to_string_lossy().eq_ignore_ascii_case("comicinfo.xml"))
            .unwrap_or(false);

        let keep = is_comicinfo || cfg.keep_non_images;
        // Every image (including already-WebP input) is re-encoded via libvips
        // at the configured quality, so webp_quality always applies.
        let dest_rel = if image::is_image_ext(ext.as_deref()) {
            rel.with_extension("webp")
        } else if keep {
            rel.to_path_buf()
        } else {
            // images_only: drop non-image, non-ComicInfo files.
            continue;
        };

        let src_path = &path;
        let dest_path = staging.join(&dest_rel);
        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent)?;
        }

        if image::is_image_ext(ext.as_deref()) {
            image::transcode_to_webp(src_path, &dest_path, cfg.webp_quality, cfg.lossless)?;
            *pages += 1;
        } else {
            fs::copy(src_path, &dest_path)?;
        }
    }
    Ok(())
}

/// Validate an archive and report what would be done, writing nothing.
fn dry_run(
    input: &Path,
    cfg: &MangaConfig,
    has_password: bool,
    outer_stem: &str,
    cancel: &AtomicBool,
) -> Result<Vec<VolumeOutcome>, ConvertError> {
    let mut archive = archive::open(input, None)?;
    let mut count = 0usize;
    let mut encrypted = false;
    let mut image_count = 0usize;
    loop {
        if is_canceled(cancel) {
            return Err(ConvertError::Canceled);
        }
        let entry = match archive.next_entry() {
            Ok(Some(e)) => e,
            Ok(None) => break,
            Err(e) => return Err(ConvertError::Convert(format!("reading entry: {e}"))),
        };
        let name = entry.pathname().unwrap_or_default();
        if cfg.remove_macos_metadata && name == "__MACOSX" || name.starts_with("__MACOSX/") {
            continue;
        }
        if entry.is_encrypted() {
            encrypted = true;
        }
        if image::is_image_ext(Path::new(&name).extension().and_then(|e| e.to_str())) {
            image_count += 1;
        }
        count += 1;
    }

    if encrypted && !has_password {
        return Err(ConvertError::PasswordRequired);
    }

    let out = if cfg.split_volumes && cfg.series_subdir {
        let series = resolve_series_for_dry_run(outer_stem);
        mapped_output(
            cfg.output_dir.join(&series).join(format!("{series}.cbz")),
            cfg,
        )
    } else {
        mapped_output(cfg.output_dir.join(paths::output_stem(input)), cfg)
    };
    info!(
        "dry_run input={} entries={} images={} output={}",
        input.display(),
        count,
        image_count,
        out.display()
    );
    Ok(vec![VolumeOutcome::Built(out, image_count as u32)])
}

fn resolve_series_for_dry_run(outer_stem: &str) -> String {
    series::build_input(outer_stem, &[], None, None, &[]).deterministic()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_cfg(output_dir: PathBuf, publish_dir: Option<PathBuf>) -> MangaConfig {
        MangaConfig {
            watch_dirs: vec![PathBuf::from("/nonexistent/watch")],
            output_dir,
            unknown_dir: PathBuf::from("/nonexistent/unknown"),
            work_dir: PathBuf::from("/nonexistent/work"),
            publish_dir,
            ..MangaConfig::default()
        }
    }

    fn read(path: &Path) -> Vec<u8> {
        fs::read(path).unwrap()
    }

    fn staged_volumes(dir: &Path, names: &[&str]) -> Vec<BuiltVolume> {
        let src = dir.join("src");
        fs::create_dir_all(&src).unwrap();
        names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                fs::write(src.join(format!("{i}.txt")), format!("page {i}")).unwrap();
                let staged = cbz::stage_cbz(&src, &dir.join("out"), name).expect("stage_cbz works");
                BuiltVolume { staged, pages: 1 }
            })
            .collect()
    }

    #[test]
    fn publish_success_moves_outputs_to_publish_dir() {
        let work = tempfile::tempdir().unwrap();
        let out = work.path().join("out");
        let pub_dir = work.path().join("published");
        let cfg = test_cfg(out.clone(), Some(pub_dir.clone()));

        let built = staged_volumes(work.path(), &["Series v1.cbz", "Series v2.cbz"]);
        let temp_paths: Vec<PathBuf> = built
            .iter()
            .map(|b| b.staged.temp_path().to_path_buf())
            .collect();
        let final_paths: Vec<PathBuf> = built
            .iter()
            .map(|b| b.staged.final_path().to_path_buf())
            .collect();
        for t in &temp_paths {
            assert!(t.exists(), "staged temp must exist before finalize");
        }

        let outcomes = finalize(built, &cfg).unwrap();
        let published: Vec<PathBuf> = outcomes
            .iter()
            .filter_map(|o| match o {
                VolumeOutcome::Built(p, _) => Some(p.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            published,
            vec![pub_dir.join("Series v1.cbz"), pub_dir.join("Series v2.cbz")]
        );
        for p in &published {
            assert!(p.exists());
        }
        for t in &temp_paths {
            assert!(!t.exists(), "staged temp must be removed");
        }
        for p in &final_paths {
            assert!(!p.exists(), "output copy must be unlinked after publishing");
        }
        // No hidden temps may remain in the output dir.
        let leftovers: Vec<_> = out
            .read_dir()
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.starts_with(".mop-manga-tmp") || n.starts_with(".mop-manga-pub")
            })
            .collect();
        assert!(leftovers.is_empty(), "leftover temps: {leftovers:?}");
    }

    #[test]
    fn publish_collision_keeps_existing_outputs_and_library_copies() {
        let work = tempfile::tempdir().unwrap();
        let out = work.path().join("out");
        let pub_dir = work.path().join("published");
        let cfg = test_cfg(out.clone(), Some(pub_dir.clone()));
        let cfg = MangaConfig {
            overwrite: true,
            ..cfg
        };

        // Old CBZ files produced by an earlier run.
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("Series v1.cbz"), b"old output v1").unwrap();
        fs::write(out.join("Series v2.cbz"), b"old output v2").unwrap();
        // Library already has volume two from that earlier run.
        let lib_v2 = pub_dir.join("Series v2.cbz");
        fs::create_dir_all(pub_dir.join("Series v1.cbz").parent().unwrap()).unwrap();
        fs::write(&lib_v2, b"old library v2").unwrap();

        // This job freshly converted both volumes (new content staged).
        let built = staged_volumes(work.path(), &["Series v1.cbz", "Series v2.cbz"]);

        let err = finalize(built, &cfg).unwrap_err();
        assert!(matches!(err, ConvertError::OutputExists));
        // Old outputs survive untouched.
        assert_eq!(read(&out.join("Series v1.cbz")), b"old output v1");
        assert_eq!(read(&out.join("Series v2.cbz")), b"old output v2");
        // Existing library copy untouched.
        assert_eq!(read(&lib_v2), b"old library v2");
        assert!(!pub_dir.join("Series v1.cbz").exists());
    }

    #[test]
    fn staging_never_touches_final_names_until_all_volumes_ready() {
        let work = tempfile::tempdir().unwrap();
        let out = work.path().join("out");

        // Existing outputs from a previous run.
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("Series v1.cbz"), b"previous v1").unwrap();
        fs::write(out.join("Series v2.cbz"), b"previous v2").unwrap();

        // All volumes of the new job are staged to hidden temp files only.
        let built = staged_volumes(work.path(), &["Series v1.cbz", "Series v2.cbz"]);
        for b in &built {
            assert!(b.staged.temp_path().exists());
        }
        // No final output name has been touched yet, so a failure of a later
        // volume (represented by simply discarding the staged work, exactly as
        // run() does on a build error) leaves the old outputs intact.
        assert_eq!(read(&out.join("Series v1.cbz")), b"previous v1");
        assert_eq!(read(&out.join("Series v2.cbz")), b"previous v2");

        discard_staged(&built);
        assert_eq!(read(&out.join("Series v1.cbz")), b"previous v1");
        assert_eq!(read(&out.join("Series v2.cbz")), b"previous v2");
        assert!(
            out.read_dir().unwrap().all(|e| !e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".mop-manga-tmp")),
            "discard must remove every staged temp"
        );
    }

    #[test]
    fn overwrite_commit_failure_rolls_back_replacing_old_outputs() {
        let work = tempfile::tempdir().unwrap();
        let out = work.path().join("out");
        let cfg = test_cfg(out.clone(), None);
        let cfg = MangaConfig {
            overwrite: true,
            ..cfg
        };

        // Old outputs from a previous run.
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("Series v1.cbz"), b"previous v1").unwrap();

        let built = staged_volumes(work.path(), &["Series v1.cbz", "Series v2.cbz"]);

        // Force the activation of volume two to fail deterministically by
        // removing its destination directory after staging.
        let v2_out = out.join("Series v2.cbz");
        fs::create_dir_all(v2_out.parent().unwrap()).unwrap();
        // No v2 file exists yet (staging only wrote a hidden temp).

        // Simulate a failure between volume activations: v2's temp lives in
        // `out`, whose parent is fine, so instead remove the staged temp to
        // mimic a vanished source of truth is not activation... We instead
        // call finalize normally and let v2 activate fine; to model a late
        // failure we remove v2's staged temp *before* finalize so activation
        // errors with NotFound.
        let vols = built;
        vols[1].staged.discard();
        let err = finalize(vols, &cfg).unwrap_err();
        assert!(err.to_string().contains("No such file") || matches!(err, ConvertError::Io(_)));
        // v1 was activated over the old file, then rolled back on v2's failure.
        assert_eq!(read(&out.join("Series v1.cbz")), b"previous v1");
        assert!(!out.join("Series v2.cbz").exists());
    }

    #[test]
    fn effective_output_maps_to_publish_dir_when_configured() {
        let work = tempfile::tempdir().unwrap();
        let out = work.path().join("out");
        let pub_dir = work.path().join("published");
        let cfg = test_cfg(out.clone(), Some(pub_dir.clone()));

        let input = work.path().join("Example Volume 01.zip");
        fs::write(&input, b"not read by path mapping").unwrap();
        assert_eq!(
            effective_output_path(&input, &cfg),
            pub_dir.join("Example Volume 01.cbz")
        );

        // Without a publish_dir the plain output path is reported.
        let plain = test_cfg(out.clone(), None);
        assert_eq!(
            effective_output_path(&input, &plain),
            out.join("Example Volume 01.cbz")
        );
    }

    #[test]
    fn legacy_destination_blocked_honours_publish_dest_and_overwrite() {
        let work = tempfile::tempdir().unwrap();
        let out = work.path().join("out");
        fs::create_dir_all(&out).unwrap();
        let output_cbz = out.join("Example.cbz");
        fs::write(&output_cbz, b"existing").unwrap();

        // Without publish_dir, overwrite=false blocks on the existing output...
        let plain = test_cfg(out.clone(), None);
        assert!(publish::destination_blocked(&output_cbz, &plain).unwrap());
        // ...and overwrite=true unblocks it.
        let overwrite = MangaConfig {
            overwrite: true,
            ..plain
        };
        assert!(!publish::destination_blocked(&output_cbz, &overwrite).unwrap());

        // With publish_dir the publish destination is authoritative: a present
        // output copy does not block, an occupied publish destination does.
        let pub_dir = work.path().join("published");
        let pub_cfg = test_cfg(out.clone(), Some(pub_dir.clone()));
        assert!(!publish::destination_blocked(&output_cbz, &pub_cfg).unwrap());
        fs::create_dir_all(&pub_dir).unwrap();
        fs::write(pub_dir.join("Example.cbz"), b"library copy").unwrap();
        assert!(publish::destination_blocked(&output_cbz, &pub_cfg).unwrap());

        // Even with overwrite=true an existing publish destination still blocks.
        let pub_cfg_over = MangaConfig {
            overwrite: true,
            ..pub_cfg
        };
        assert!(publish::destination_blocked(&output_cbz, &pub_cfg_over).unwrap());
    }

    #[test]
    fn canceled_conversion_cleans_work_and_preserves_existing_output() {
        use std::io::Write as _;
        use std::sync::Arc;
        use std::thread;
        use std::time::Duration;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let tmp = tempfile::tempdir().unwrap();
        let input = tmp.path().join("cancel.zip");
        {
            let file = fs::File::create(&input).unwrap();
            let mut zip = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            for i in 0..3000 {
                zip.start_file(format!("p{i:04}.txt"), opts).unwrap();
                zip.write_all(b"x").unwrap();
            }
            zip.finish().unwrap();
        }

        let out = tmp.path().join("out");
        fs::create_dir_all(&out).unwrap();
        let existing = out.join("cancel.cbz");
        fs::write(&existing, b"existing media must survive cancel").unwrap();
        let work_dir = tmp.path().join("work");

        let mut cfg = test_cfg(out.clone(), None);
        cfg.work_dir = work_dir.clone();
        cfg.split_volumes = false;
        cfg.keep_non_images = true;
        cfg.overwrite = true;
        let opts = ConvertOptions {
            password: None,
            keep_work_dir_on_error: true,
            dry_run: false,
        };

        let cancel = Arc::new(AtomicBool::new(false));
        let watcher_cancel = Arc::clone(&cancel);
        let watcher_dir = work_dir.clone();
        let watcher = thread::spawn(move || {
            for _ in 0..5000 {
                if let Ok(entries) = fs::read_dir(&watcher_dir) {
                    if entries.count() > 0 {
                        watcher_cancel.store(true, Ordering::SeqCst);
                        return;
                    }
                }
                thread::sleep(Duration::from_millis(1));
            }
        });

        let res = convert_one_cancellable(&input, &cfg, &opts, &cancel);
        watcher.join().unwrap();

        assert_eq!(res.status, "canceled");
        assert_eq!(res.reason, Some(Reason::Canceled));
        assert!(res.error.is_none());
        assert_eq!(read(&existing), b"existing media must survive cancel");
        assert!(input.exists(), "source archive must not be deleted");
        let leftovers: Vec<_> = fs::read_dir(&work_dir)
            .map(|rd| rd.filter_map(|e| e.ok()).collect())
            .unwrap_or_default();
        assert!(
            leftovers.is_empty(),
            "job work dir must be cleaned on cancel"
        );
        assert!(out.read_dir().unwrap().all(|e| {
            let name = e.unwrap().file_name().to_string_lossy().into_owned();
            !name.starts_with(".mop-manga-tmp")
        }));
    }
}
