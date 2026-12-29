use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mop_plugin_sdk::RuntimeStatus;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::config::MangaConfig;
use crate::worker::WorkerPool;

const DEBOUNCE_DURATION: Duration = Duration::from_secs(2);
const TICK_INTERVAL: Duration = Duration::from_millis(500);

pub struct ResidentWatcher {
    _watcher: RecommendedWatcher,
}

impl ResidentWatcher {
    pub fn start(
        cfg: Arc<MangaConfig>,
        pool: Arc<WorkerPool>,
        runtime: Arc<RuntimeStatus>,
    ) -> Result<Self, notify::Error> {
        let (tx, mut rx) = mpsc::unbounded_channel::<notify::Result<Event>>();

        let mut watcher = RecommendedWatcher::new(
            move |res| {
                let _ = tx.send(res);
            },
            notify::Config::default(),
        )?;

        register_watches(&mut watcher, &cfg.watch_dirs, &runtime);

        if cfg.scan_on_start {
            scan_existing(&cfg, &pool);
        }

        let cfg_clone = Arc::clone(&cfg);
        let pool_clone = Arc::clone(&pool);
        let runtime_clone = Arc::clone(&runtime);
        tokio::spawn(async move {
            let mut pending: HashMap<PathBuf, Instant> = HashMap::new();
            let mut ticker = tokio::time::interval(TICK_INTERVAL);

            loop {
                tokio::select! {
                    Some(event_res) = rx.recv() => {
                        match event_res {
                            Ok(event) => {
                                handle_event(&event, &cfg_clone, &runtime_clone, &mut pending, Instant::now());
                            }
                            Err(e) => {
                                warn!("notify error: {e}");
                                runtime_clone.report_watch_error(format!("notify error: {e}"));
                            }
                        }
                    }
                    _ = ticker.tick() => {
                        let now = Instant::now();
                        let ready: Vec<PathBuf> = pending
                            .iter()
                            .filter(|(_, seen)| now.duration_since(**seen) >= DEBOUNCE_DURATION)
                            .map(|(p, _)| p.clone())
                            .collect();

                        for path in ready {
                            pending.remove(&path);
                            if path.exists() && is_candidate_file(&path, &cfg_clone) {
                                debug!("watcher debounce ready, submitting: {}", path.display());
                                pool_clone.submit(path);
                            }
                        }
                    }
                }
            }
        });

        Ok(ResidentWatcher { _watcher: watcher })
    }
}

/// Register each configured directory that exists and record the number that
/// were actually watched (never the configured count) plus any failure.
fn register_watches(watcher: &mut RecommendedWatcher, dirs: &[PathBuf], runtime: &RuntimeStatus) {
    let mut registered = 0usize;
    let mut failures: Vec<String> = Vec::new();
    for dir in dirs {
        if !dir.exists() {
            failures.push(format!("watch directory does not exist: {}", dir.display()));
            continue;
        }
        info!("watching directory: {}", dir.display());
        match watcher.watch(dir, RecursiveMode::Recursive) {
            Ok(()) => registered += 1,
            Err(e) => failures.push(format!("failed to watch {}: {e}", dir.display())),
        }
    }
    let error = if failures.is_empty() {
        None
    } else {
        Some(failures.join("; "))
    };
    runtime.set_watch_state(registered, error);
}

/// Apply a notify event to the debounce map. Returns whether the event was a
/// relevant one; `last_event_at` is only recorded once an actual input
/// candidate is observed.
fn handle_event(
    event: &Event,
    cfg: &MangaConfig,
    runtime: &RuntimeStatus,
    pending: &mut HashMap<PathBuf, Instant>,
    now: Instant,
) {
    if !matches!(
        event.kind,
        notify::EventKind::Create(_) | notify::EventKind::Modify(_)
    ) {
        return;
    }
    let mut observed = false;
    for path in &event.paths {
        if is_candidate_file(path, cfg) {
            observed = true;
            pending.insert(path.clone(), now);
        }
    }
    if observed {
        runtime.record_event();
    }
}

pub fn scan_existing(cfg: &MangaConfig, pool: &WorkerPool) {
    info!("scanning existing files in watch_dirs (scan_on_start=true)");
    for dir in &cfg.watch_dirs {
        if !dir.exists() {
            continue;
        }
        for entry in walkdir::WalkDir::new(dir)
            .follow_links(false)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            let path = entry.path();
            if is_candidate_file(path, cfg) {
                info!("scan_on_start found: {}", path.display());
                pool.submit(path.to_path_buf());
            }
        }
    }
}

fn is_candidate_file(path: &Path, cfg: &MangaConfig) -> bool {
    if !path.is_file() {
        return false;
    }
    let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if file_name.starts_with('.')
        || file_name.ends_with(".tmp")
        || file_name.ends_with(".part")
        || file_name.ends_with(".crdownload")
    {
        return false;
    }
    if path.starts_with(&cfg.output_dir)
        || path.starts_with(&cfg.unknown_dir)
        || path.starts_with(&cfg.work_dir)
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{CreateKind, EventAttributes};
    use notify::EventKind;

    fn cfg_with(temp: &Path) -> MangaConfig {
        MangaConfig {
            watch_dirs: vec![temp.join("incoming")],
            output_dir: temp.join("output"),
            unknown_dir: temp.join("unknown"),
            work_dir: temp.join("work"),
            scan_on_start: false,
            ..MangaConfig::default()
        }
    }

    #[test]
    fn register_watches_counts_only_actual_dirs() {
        let runtime = RuntimeStatus::new();
        let temp = tempfile::tempdir().unwrap();
        let existing = temp.path().join("incoming");
        std::fs::create_dir_all(&existing).unwrap();
        let missing = temp.path().join("missing");

        let (tx, _rx) = mpsc::unbounded_channel::<notify::Result<Event>>();
        let mut watcher = RecommendedWatcher::new(
            move |res: notify::Result<Event>| {
                let _ = tx.send(res);
            },
            notify::Config::default(),
        )
        .unwrap();

        register_watches(&mut watcher, &[existing, missing], &runtime);
        drop(watcher);

        let snapshot = runtime.snapshot();
        // Configured count is 2 but only the existing dir was registered.
        assert_eq!(snapshot.watched_dirs, 1);
        assert!(snapshot.watching);
        let error = snapshot.error.expect("missing dir must surface an error");
        assert!(
            error.contains("does not exist"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn no_registered_dirs_reports_not_watching_with_error() {
        let runtime = RuntimeStatus::new();
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("does-not-exist");

        let (tx, _rx) = mpsc::unbounded_channel::<notify::Result<Event>>();
        let mut watcher = RecommendedWatcher::new(
            move |res: notify::Result<Event>| {
                let _ = tx.send(res);
            },
            notify::Config::default(),
        )
        .unwrap();

        register_watches(&mut watcher, &[missing], &runtime);
        drop(watcher);

        let snapshot = runtime.snapshot();
        assert_eq!(snapshot.watched_dirs, 0);
        assert!(!snapshot.watching);
        assert!(snapshot.error.is_some());
    }

    #[test]
    fn last_event_at_stays_null_until_candidate_event() {
        let runtime = RuntimeStatus::new();
        let temp = tempfile::tempdir().unwrap();
        let cfg = cfg_with(temp.path());
        let mut pending = HashMap::new();

        assert!(runtime.snapshot().last_event_at.is_none());

        // Non-file event (a directory create) is irrelevant.
        let ev = Event {
            kind: EventKind::Create(CreateKind::Folder),
            paths: vec![cfg.watch_dirs[0].clone()],
            attrs: EventAttributes::default(),
        };
        handle_event(&ev, &cfg, &runtime, &mut pending, Instant::now());
        assert!(pending.is_empty());
        assert!(runtime.snapshot().last_event_at.is_none());

        // A Remove event is irrelevant too.
        let ev = Event {
            kind: notify::EventKind::Remove(notify::event::RemoveKind::File),
            paths: vec![cfg.watch_dirs[0].join("x.cbz")],
            attrs: EventAttributes::default(),
        };
        handle_event(&ev, &cfg, &runtime, &mut pending, Instant::now());
        assert!(runtime.snapshot().last_event_at.is_none());
    }

    #[test]
    fn candidate_event_updates_last_event_and_pending() {
        let runtime = RuntimeStatus::new();
        let temp = tempfile::tempdir().unwrap();
        let cfg = cfg_with(temp.path());
        std::fs::create_dir_all(&cfg.watch_dirs[0]).unwrap();
        let candidate = cfg.watch_dirs[0].join("vol_1.cbz");
        std::fs::write(&candidate, b"zip").unwrap();
        let mut pending = HashMap::new();

        assert!(runtime.snapshot().last_event_at.is_none());
        let ev = Event {
            kind: EventKind::Create(CreateKind::File),
            paths: vec![candidate.clone()],
            attrs: EventAttributes::default(),
        };
        handle_event(&ev, &cfg, &runtime, &mut pending, Instant::now());
        assert!(pending.contains_key(&candidate));
        assert!(
            runtime.snapshot().last_event_at.is_some(),
            "observed event must set last_event_at"
        );

        // Events inside output/unknown/work directories are not candidates.
        let output_file = cfg.output_dir.join("something.cbz");
        std::fs::create_dir_all(&cfg.output_dir).unwrap();
        std::fs::write(&output_file, b"zip").unwrap();
        let ev = Event {
            kind: EventKind::Create(CreateKind::File),
            paths: vec![output_file],
            attrs: EventAttributes::default(),
        };
        handle_event(&ev, &cfg, &runtime, &mut pending, Instant::now());
        assert!(!pending.contains_key(&cfg.output_dir.join("something.cbz")));
    }
}
