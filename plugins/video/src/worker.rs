use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use mop_plugin_common::paths::lexiclean;
use mop_plugin_sdk::RuntimeStatus;
use tracing::debug;

use crate::config::VideoConfig;
use crate::dispatch;
use crate::video::{VideoConvertOptions, VideoResult};

type ProcessFn = dyn Fn(&PathBuf, &VideoConvertOptions) -> VideoResult + Send + Sync + 'static;

/// Whether a dispatch result is a real, successful transcode. The video plugin
/// never moves unknown files, so a `"success"` status is exclusively produced
/// by completed transcodes.
pub fn is_successful_conversion(res: &VideoResult) -> bool {
    res.status == "success"
}

pub struct WorkerPool {
    tx: Sender<PathBuf>,
    inflight: Arc<Mutex<HashSet<PathBuf>>>,
    _handles: Vec<JoinHandle<()>>,
}

impl WorkerPool {
    pub fn new(workers: usize, cfg: Arc<VideoConfig>, runtime: Arc<RuntimeStatus>) -> Self {
        let process: Arc<ProcessFn> = Arc::new(move |job: &PathBuf, opts: &VideoConvertOptions| {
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
    let opts = VideoConvertOptions {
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
    std::fs::canonicalize(p).unwrap_or_else(|_| lexiclean(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mop_plugin_common::error::Reason;

    fn result(status: &'static str, reason: Option<Reason>) -> VideoResult {
        VideoResult {
            status,
            reason,
            output: None,
            outputs: Vec::new(),
            error: None,
        }
    }

    #[test]
    fn successful_conversion_predicate() {
        assert!(is_successful_conversion(&result("success", None)));
        assert!(!is_successful_conversion(&result(
            "skipped",
            Some(Reason::UnsupportedFileType)
        )));
        assert!(!is_successful_conversion(&result(
            "failed",
            Some(Reason::ConvertError)
        )));
    }

    #[test]
    fn worker_counts_only_successful_transcodes() {
        let runtime = Arc::new(RuntimeStatus::new());
        let process: Arc<ProcessFn> = Arc::new(|job: &PathBuf, _opts: &VideoConvertOptions| {
            let name = job.file_name().unwrap().to_string_lossy();
            if name.starts_with("ok_") {
                result("success", None)
            } else {
                result("skipped", Some(Reason::UnsupportedFileType))
            }
        });
        let test_pool = WorkerPool::spawn(2, process, Arc::clone(&runtime));

        for name in ["ok_a.mp4", "skip_b.mp4", "ok_c.mkv"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(name);
            std::fs::write(&path, b"x").unwrap();
            assert!(test_pool.submit(path));
        }

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while runtime.snapshot().files_processed < 2 {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for processed transcodes"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        drop(test_pool);
        let snapshot = runtime.snapshot();
        assert_eq!(snapshot.files_processed, 2);
        assert_eq!(snapshot.watched_dirs, 0);
    }
}
