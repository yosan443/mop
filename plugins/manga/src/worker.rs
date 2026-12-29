use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use mop_plugin_sdk::RuntimeStatus;
use tracing::debug;

use crate::config::MangaConfig;
use crate::convert::{ConvertOptions, ConvertResult};
use crate::dispatch;

type ProcessFn = dyn Fn(&PathBuf, &ConvertOptions) -> ConvertResult + Send + Sync + 'static;

/// Whether a dispatch result is a real, successful input conversion.
///
/// Unknown-file moves also report `status == "success"`, but never set
/// `pages`; skipping them keeps the processed counter conversion-only.
/// Conversion results only reach this counter when the final publish step
/// (when configured) also succeeded, because a failed publish is reported
/// with a non-`success` status.
pub fn is_successful_conversion(res: &ConvertResult) -> bool {
    res.status == "success" && res.pages.is_some()
}

pub struct WorkerPool {
    tx: Sender<PathBuf>,
    inflight: Arc<Mutex<HashSet<PathBuf>>>,
    _handles: Vec<JoinHandle<()>>,
}

impl WorkerPool {
    pub fn new(workers: usize, cfg: Arc<MangaConfig>, runtime: Arc<RuntimeStatus>) -> Self {
        let process: Arc<ProcessFn> = Arc::new(move |job: &PathBuf, opts: &ConvertOptions| {
            dispatch::process(job, &cfg, opts)
        });
        Self::spawn(workers, process, runtime)
    }

    /// Start a pool with an explicit per-job function (tests inject a stub).
    fn spawn(workers: usize, process: Arc<ProcessFn>, runtime: Arc<RuntimeStatus>) -> Self {
        let (tx, rx) = mpsc::channel::<PathBuf>();
        let rx: Arc<Mutex<Receiver<PathBuf>>> = Arc::new(Mutex::new(rx));
        let inflight: Arc<Mutex<HashSet<PathBuf>>> = Arc::new(Mutex::new(HashSet::new()));

        let mut handles = Vec::new();
        for _ in 0..workers.max(1) {
            let rx = Arc::clone(&rx);
            let inflight = Arc::clone(&inflight);
            let process = Arc::clone(&process);
            let runtime = Arc::clone(&runtime);
            handles.push(thread::spawn(move || {
                worker_loop(rx, inflight, process, runtime)
            }));
        }

        WorkerPool {
            tx,
            inflight,
            _handles: handles,
        }
    }

    /// Enqueue a path for processing. Returns false when already in flight.
    pub fn submit(&self, path: PathBuf) -> bool {
        let canon = normalize_path(&path);
        {
            let mut set = self.inflight.lock().unwrap();
            if !set.insert(canon.clone()) {
                debug!("dedup: already in flight {}", canon.display());
                return false;
            }
        }
        if self.tx.send(canon.clone()).is_err() {
            self.inflight.lock().unwrap().remove(&canon);
            return false;
        }
        true
    }
}

fn worker_loop(
    rx: Arc<Mutex<Receiver<PathBuf>>>,
    inflight: Arc<Mutex<HashSet<PathBuf>>>,
    process: Arc<ProcessFn>,
    runtime: Arc<RuntimeStatus>,
) {
    let opts = ConvertOptions {
        password: None,
        keep_work_dir_on_error: false,
        dry_run: false,
    };
    loop {
        let job = match rx.lock().unwrap().recv() {
            Ok(j) => j,
            Err(_) => break,
        };
        let res = process(&job, &opts);
        if is_successful_conversion(&res) {
            runtime.record_success();
        }
        inflight.lock().unwrap().remove(&job);
    }
}

fn normalize_path(p: &PathBuf) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| crate::config::lexiclean(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Reason;
    use std::path::Path;

    fn result(status: &'static str, pages: Option<u32>, reason: Option<Reason>) -> ConvertResult {
        ConvertResult {
            status,
            reason,
            output: None,
            outputs: Vec::new(),
            pages,
            videos: None,
            error: None,
        }
    }

    #[test]
    fn successful_conversion_predicate() {
        assert!(is_successful_conversion(&result("success", Some(24), None)));
        // Unknown-file moves are "success" but have no pages and never count.
        assert!(!is_successful_conversion(&result("success", None, None)));
        assert!(!is_successful_conversion(&result(
            "skipped",
            None,
            Some(Reason::OutputExists)
        )));
        assert!(!is_successful_conversion(&result(
            "failed",
            None,
            Some(Reason::ConvertError)
        )));
        assert!(!is_successful_conversion(&result(
            "skipped",
            None,
            Some(Reason::UnsupportedFileType)
        )));
    }

    #[test]
    fn worker_counts_only_successful_conversions() {
        let runtime = Arc::new(RuntimeStatus::new());
        // A stub that mirrors the real dispatch outcomes: real conversions
        // report success with pages; unknown moves report success without;
        // collisions are skipped.
        let process: Arc<ProcessFn> = Arc::new(|job: &PathBuf, _opts: &ConvertOptions| {
            let name = job.file_name().unwrap().to_string_lossy();
            if name.starts_with("ok_") {
                result("success", Some(10), None)
            } else if name.starts_with("unknown_") {
                result("success", None, None)
            } else {
                result("skipped", None, Some(Reason::OutputExists))
            }
        });
        let test_pool = WorkerPool::spawn(2, process, Arc::clone(&runtime));

        for name in ["ok_a.cbz", "unknown_b.zip", "skip_c.cbz", "ok_d.cbz"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(name);
            std::fs::write(&path, b"x").unwrap();
            assert!(test_pool.submit(path));
        }

        // All four jobs were processed; only the two ok_* results are real
        // conversions, and each input is counted exactly once.
        wait_for_files_processed(&runtime, 2);
        drop(test_pool);
        let snapshot = runtime.snapshot();
        assert_eq!(snapshot.files_processed, 2);
        assert_eq!(snapshot.watched_dirs, 0);
    }

    fn wait_for_files_processed(runtime: &RuntimeStatus, expected: u64) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while runtime.snapshot().files_processed < expected {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for {} processed files",
                expected
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn lexiclean_fallback_is_absolute_safe() {
        let p = Path::new("/nonexistent/../foo/cbz");
        let n = crate::config::lexiclean(p);
        assert_eq!(n, PathBuf::from("/foo/cbz"));
    }
}
