use mop_core::error::AppError;
use mop_core::models::JobStatus;
use mop_jobs::JobService;
use mop_plugin_sdk::{JobFinishedParams, JobLogParams, JobProgressParams, RpcNotification};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::RwLock;
use tracing::{debug, error, info, warn};

/// Handler for receiving notifications from plugins (Plugin -> Host via single Unix socket)
#[derive(Clone)]
pub struct HostNotificationHandler {
    job_service: JobService,
    socket_path: PathBuf,
    pid_to_plugin: Arc<RwLock<HashMap<u32, String>>>,
    event_seq: Arc<AtomicI64>,
}

impl HostNotificationHandler {
    pub fn new(
        job_service: JobService,
        socket_path: impl Into<PathBuf>,
        pid_to_plugin: Arc<RwLock<HashMap<u32, String>>>,
    ) -> Self {
        Self {
            job_service,
            socket_path: socket_path.into(),
            pid_to_plugin,
            event_seq: Arc::new(AtomicI64::new(1)),
        }
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Register a plugin PID for SO_PEERCRED lookups
    pub async fn register_plugin_pid(&self, pid: u32, plugin_id: &str) {
        let mut map = self.pid_to_plugin.write().await;
        map.insert(pid, plugin_id.to_string());
    }

    /// Unregister a plugin PID
    pub async fn unregister_plugin_pid(&self, pid: u32) {
        let mut map = self.pid_to_plugin.write().await;
        map.remove(&pid);
    }

    /// Process a single incoming notification with strict job_id/plugin_id verification
    pub async fn handle_notification(
        &self,
        sender_plugin_id: &str,
        notification: RpcNotification,
    ) -> Result<(), AppError> {
        debug!(
            "Received notification from plugin '{}': method={}",
            sender_plugin_id, notification.method
        );

        match notification.method.as_str() {
            "job.progress" => {
                let params_val = notification.params.ok_or_else(|| {
                    AppError::Plugin("job.progress notification missing params".to_string())
                })?;
                let params: JobProgressParams = serde_json::from_value(params_val)
                    .map_err(|e| AppError::Plugin(format!("Invalid job.progress params: {e}")))?;

                self.verify_job_ownership(&params.job_id, sender_plugin_id)
                    .await?;

                let seq = self.event_seq.fetch_add(1, Ordering::SeqCst);
                let data = serde_json::json!({ "percent": params.percent });
                self.job_service
                    .append_event(
                        &params.job_id,
                        seq,
                        "info",
                        &params.message,
                        Some(&data.to_string()),
                    )
                    .await?;

                // Also update job to running if it was queued
                if let Some(job) = self.job_service.get(&params.job_id).await? {
                    if job.status == JobStatus::Queued {
                        self.job_service
                            .update_status(&params.job_id, JobStatus::Running, None)
                            .await?;
                    }
                }
            }

            "job.log" => {
                let params_val = notification.params.ok_or_else(|| {
                    AppError::Plugin("job.log notification missing params".to_string())
                })?;
                let params: JobLogParams = serde_json::from_value(params_val)
                    .map_err(|e| AppError::Plugin(format!("Invalid job.log params: {e}")))?;

                self.verify_job_ownership(&params.job_id, sender_plugin_id)
                    .await?;

                let seq = self.event_seq.fetch_add(1, Ordering::SeqCst);
                self.job_service
                    .append_event(&params.job_id, seq, &params.level, &params.message, None)
                    .await?;
            }

            "job.finished" => {
                let params_val = notification.params.ok_or_else(|| {
                    AppError::Plugin("job.finished notification missing params".to_string())
                })?;
                let params: JobFinishedParams = serde_json::from_value(params_val)
                    .map_err(|e| AppError::Plugin(format!("Invalid job.finished params: {e}")))?;

                self.verify_job_ownership(&params.job_id, sender_plugin_id)
                    .await?;

                let status = match params.status.as_str() {
                    "completed" | "succeeded" => JobStatus::Succeeded,
                    "failed" => JobStatus::Failed,
                    "cancelled" | "canceled" => JobStatus::Canceled,
                    _ => JobStatus::Failed,
                };

                // Idempotent terminal transition + (if configured) durable outbox
                // enqueue, all atomic. Ok(None) means the job was already terminal
                // (e.g. a duplicate finished notification), so nothing is enqueued
                // a second time and no event is appended.
                match self
                    .job_service
                    .complete_job(&params.job_id, status, params.error.as_deref())
                    .await?
                {
                    Some(_job) => {
                        let seq = self.event_seq.fetch_add(1, Ordering::SeqCst);
                        let finish_msg = if let Some(err) = &params.error {
                            format!("Job finished with status '{}': {}", params.status, err)
                        } else {
                            format!("Job finished with status '{}'", params.status)
                        };
                        self.job_service
                            .append_event(
                                &params.job_id,
                                seq,
                                if status == JobStatus::Succeeded {
                                    "info"
                                } else {
                                    "error"
                                },
                                &finish_msg,
                                None,
                            )
                            .await?;
                    }
                    None => {
                        debug!(
                            "Ignored duplicate job.finished for job '{}' from plugin '{}' (already terminal)",
                            params.job_id, sender_plugin_id
                        );
                    }
                }
            }

            other => {
                warn!(
                    "Ignored unknown notification method '{}' from plugin '{}'",
                    other, sender_plugin_id
                );
            }
        }

        Ok(())
    }

    /// Verify that the job belongs to the specified plugin (SPEC requirement: anti-spoofing)
    async fn verify_job_ownership(
        &self,
        job_id: &str,
        sender_plugin_id: &str,
    ) -> Result<(), AppError> {
        let job = self
            .job_service
            .get(job_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("Job {job_id} not found")))?;

        match job.plugin_id.as_deref() {
            Some(pid) if pid == sender_plugin_id => Ok(()),
            Some(pid) => {
                error!(
                    "Security violation: plugin '{}' attempted to report notification for job '{}' owned by '{}'",
                    sender_plugin_id, job_id, pid
                );
                Err(AppError::Forbidden(format!(
                    "Job {job_id} does not belong to plugin {sender_plugin_id}"
                )))
            }
            None => {
                error!(
                    "Security violation: plugin '{}' attempted to report notification for non-plugin job '{}'",
                    sender_plugin_id, job_id
                );
                Err(AppError::Forbidden(format!(
                    "Job {job_id} is not a plugin job"
                )))
            }
        }
    }

    /// Start a single host-wide listener on host.sock
    /// Inbound connections are verified via SO_PEERCRED against supervisor's pid_to_plugin table.
    pub async fn start_host_listener(&self) -> Result<tokio::task::JoinHandle<()>, AppError> {
        if self.socket_path.exists() {
            let _ = std::fs::remove_file(&self.socket_path);
        }

        if let Some(parent) = self.socket_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        let listener = UnixListener::bind(&self.socket_path).map_err(|e| {
            AppError::Plugin(format!(
                "Failed to bind host notification socket {}: {e}",
                self.socket_path.display()
            ))
        })?;

        #[cfg(unix)]
        {
            crate::ipc::ensure_group_and_permissions(
                &self.socket_path,
                crate::ipc::MOP_IPC_GROUP,
                0o660,
            );
        }

        info!(
            "Host notification listener active on {}",
            self.socket_path.display()
        );

        let handler = self.clone();

        let handle = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, _)) => {
                        let h = handler.clone();
                        tokio::spawn(async move {
                            // Extract peer PID via SO_PEERCRED
                            let peer_pid = match stream.peer_cred() {
                                Ok(ucred) => ucred.pid().map(|p| p as u32),
                                Err(e) => {
                                    warn!("Failed to get peer credentials from plugin socket: {e}");
                                    None
                                }
                            };

                            let sender_plugin_id = if let Some(pid) = peer_pid {
                                let map = h.pid_to_plugin.read().await;
                                map.get(&pid).cloned()
                            } else {
                                None
                            };

                            let Some(sender_plugin_id) = sender_plugin_id else {
                                warn!(
                                    "Security check failed: rejected connection on host.sock from unregistered peer PID {:?}",
                                    peer_pid
                                );
                                return;
                            };

                            let mut lines = BufReader::new(stream).lines();
                            while let Ok(Some(line)) = lines.next_line().await {
                                if line.trim().is_empty() {
                                    continue;
                                }
                                match serde_json::from_str::<RpcNotification>(&line) {
                                    Ok(notif) => {
                                        info!(
                                            "Received notification from {sender_plugin_id}: {}",
                                            notif.method
                                        );
                                        if let Err(e) =
                                            h.handle_notification(&sender_plugin_id, notif).await
                                        {
                                            error!("Error handling notification from {sender_plugin_id}: {e}");
                                        }
                                    }
                                    Err(e) => {
                                        error!("Failed to parse notification JSON from {sender_plugin_id}: {e}; raw line: {line}");
                                    }
                                }
                            }
                        });
                    }
                    Err(e) => {
                        debug!("Host notification listener stopped: {e}");
                        break;
                    }
                }
            }
        });

        Ok(handle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mop_db::{create_sqlite_pool, run_migrations};
    use sqlx::SqlitePool;

    async fn setup(
        outbox_enabled: bool,
    ) -> (HostNotificationHandler, SqlitePool, tempfile::TempDir) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db_path = tmp.path().join("test.db");
        let pool = create_sqlite_pool(&db_path).await.expect("pool");
        run_migrations(&pool).await.expect("migrations");

        let job_service = JobService::new(pool.clone()).with_outbox(outbox_enabled);
        let pid_to_plugin = Arc::new(RwLock::new(HashMap::new()));
        let handler = HostNotificationHandler::new(
            job_service.clone(),
            tmp.path().join("host.sock"),
            pid_to_plugin,
        );
        (handler, pool, tmp)
    }

    async fn outbox_count(pool: &SqlitePool) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM notification_outbox")
            .fetch_one(pool)
            .await
            .expect("outbox count")
    }

    fn finished(job_id: &str, status: &str, error: Option<&str>) -> RpcNotification {
        RpcNotification::new(
            "job.finished",
            Some(serde_json::json!({
                "job_id": job_id,
                "status": status,
                "error": error,
            })),
        )
    }

    #[tokio::test]
    async fn test_verified_finish_transitions_and_enqueues_once() {
        let (handler, pool, _tmp) = setup(true).await;
        let job = handler
            .job_service
            .submit("manga.convert", Some("mop.manga"), "{}", "admin")
            .await
            .unwrap();

        handler
            .handle_notification("mop.manga", finished(&job.id, "completed", None))
            .await
            .unwrap();

        let stored = handler.job_service.get(&job.id).await.unwrap().unwrap();
        assert_eq!(stored.status, JobStatus::Succeeded);
        assert!(stored.finished_at.is_some());
        assert_eq!(outbox_count(&pool).await, 1);

        // Duplicate finished notification from the same verified plugin: no second
        // outbox row, no second finish event.
        handler
            .handle_notification(
                "mop.manga",
                finished(&job.id, "completed", Some("duplicate")),
            )
            .await
            .unwrap();
        assert_eq!(outbox_count(&pool).await, 1);
        let events = handler.job_service.get_events(&job.id).await.unwrap();
        assert_eq!(events.len(), 1);
        let stored = handler.job_service.get(&job.id).await.unwrap().unwrap();
        assert_eq!(stored.error, None, "duplicate must not rewrite result");
    }

    #[tokio::test]
    async fn test_spoofed_finish_rejected_no_outbox() {
        let (handler, pool, _tmp) = setup(true).await;
        let job = handler
            .job_service
            .submit("manga.convert", Some("mop.manga"), "{}", "admin")
            .await
            .unwrap();

        let err = handler
            .handle_notification("mop.hello", finished(&job.id, "completed", None))
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("does not belong to plugin"),
            "got: {err}"
        );

        let stored = handler.job_service.get(&job.id).await.unwrap().unwrap();
        assert_eq!(stored.status, JobStatus::Queued);
        assert_eq!(outbox_count(&pool).await, 0);
    }

    #[tokio::test]
    async fn test_finish_without_outbox_still_transitions() {
        let (handler, pool, _tmp) = setup(false).await;
        let job = handler
            .job_service
            .submit("hello.ping", Some("mop.hello"), "{}", "admin")
            .await
            .unwrap();

        handler
            .handle_notification("mop.hello", finished(&job.id, "failed", Some("boom")))
            .await
            .unwrap();

        let stored = handler.job_service.get(&job.id).await.unwrap().unwrap();
        assert_eq!(stored.status, JobStatus::Failed);
        assert_eq!(stored.error.as_deref(), Some("boom"));
        assert_eq!(outbox_count(&pool).await, 0);
    }

    #[tokio::test]
    async fn test_unknown_finish_method_ignored() {
        let (handler, pool, _tmp) = setup(true).await;
        handler
            .handle_notification(
                "mop.hello",
                RpcNotification::new("job.unknown", Some(serde_json::json!({}))),
            )
            .await
            .unwrap();
        assert_eq!(outbox_count(&pool).await, 0);
    }
}
