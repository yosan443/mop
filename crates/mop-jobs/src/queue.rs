use chrono::{DateTime, Utc};
use mop_core::error::AppError;
use mop_core::models::{Job, JobEvent, JobStatus, JobTrigger};
use sqlx::{Row, SqlitePool};
use tokio::sync::broadcast;
use ulid::Ulid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteJobOutcome {
    Deleted { kind: String, status: String },
    NotFound,
    Active { status: String },
    NotificationPending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClearJobsOutcome {
    pub deleted: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobSort {
    CreatedAt,
    Trigger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    Desc,
}

#[derive(Clone)]
pub struct JobService {
    pool: SqlitePool,
    job_tx: broadcast::Sender<Job>,
    outbox_enabled: bool,
}

fn row_to_job(row: &sqlx::sqlite::SqliteRow) -> Result<Job, AppError> {
    let id: String = row.get("id");
    let kind: String = row.get("kind");
    let plugin_id: Option<String> = row.get("plugin_id");
    let trigger_str: String = row.get("trigger");
    let status_str: String = row.get("status");
    let params_json: String = row.get("params_json");
    let created_by: String = row.get("created_by");
    let created_at_str: String = row.get("created_at");
    let started_at_str: Option<String> = row.get("started_at");
    let finished_at_str: Option<String> = row.get("finished_at");
    let error: Option<String> = row.get("error");

    let parse_time = |value: &str| {
        DateTime::parse_from_rfc3339(value)
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now())
    };
    let status = match status_str.as_str() {
        "queued" => JobStatus::Queued,
        "running" => JobStatus::Running,
        "succeeded" => JobStatus::Succeeded,
        "failed" => JobStatus::Failed,
        "canceled" => JobStatus::Canceled,
        _ => JobStatus::Queued,
    };
    Ok(Job {
        id,
        kind,
        plugin_id,
        trigger: JobTrigger::parse(&trigger_str).unwrap_or(JobTrigger::Manual),
        status,
        params_json,
        created_by,
        created_at: parse_time(&created_at_str),
        started_at: started_at_str.as_deref().map(parse_time),
        finished_at: finished_at_str.as_deref().map(parse_time),
        error,
    })
}

impl JobService {
    pub fn new(pool: SqlitePool) -> Self {
        let (job_tx, _) = broadcast::channel(256);
        Self {
            pool,
            job_tx,
            outbox_enabled: false,
        }
    }

    /// Enable durable enqueueing into `notification_outbox` when a job reaches
    /// a terminal state through [`JobService::complete_job`].
    pub fn with_outbox(mut self, enabled: bool) -> Self {
        self.outbox_enabled = enabled;
        self
    }

    pub fn outbox_enabled(&self) -> bool {
        self.outbox_enabled
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Job> {
        self.job_tx.subscribe()
    }

    pub async fn submit(
        &self,
        kind: &str,
        plugin_id: Option<&str>,
        params_json: &str,
        created_by: &str,
    ) -> Result<Job, AppError> {
        let now = Utc::now();
        let job = Job {
            id: Ulid::new().to_string(),
            kind: kind.to_string(),
            plugin_id: plugin_id.map(|s| s.to_string()),
            trigger: JobTrigger::Manual,
            status: JobStatus::Queued,
            params_json: params_json.to_string(),
            created_by: created_by.to_string(),
            created_at: now,
            started_at: None,
            finished_at: None,
            error: None,
        };

        sqlx::query(
            "INSERT INTO jobs (id, kind, plugin_id, trigger, status, params_json, created_by, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&job.id)
        .bind(&job.kind)
        .bind(&job.plugin_id)
        .bind(job.trigger.as_str())
        .bind(job.status.as_str())
        .bind(&job.params_json)
        .bind(&job.created_by)
        .bind(job.created_at.to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(|e| AppError::Database(format!("Failed to submit job: {e}")))?;

        let _ = self.job_tx.send(job.clone());
        Ok(job)
    }

    pub async fn list(&self) -> Result<Vec<Job>, AppError> {
        self.list_filtered(None, JobSort::CreatedAt, SortOrder::Desc)
            .await
    }

    /// List jobs newest-first by default, optionally filtered by execution
    /// trigger. Sort columns are selected from fixed variants so user input is
    /// never interpolated into SQL.
    pub async fn list_filtered(
        &self,
        trigger: Option<JobTrigger>,
        sort: JobSort,
        order: SortOrder,
    ) -> Result<Vec<Job>, AppError> {
        let mut sql = String::from(
            "SELECT id, kind, plugin_id, trigger, status, params_json, created_by, created_at, started_at, finished_at, error FROM jobs",
        );
        if trigger.is_some() {
            sql.push_str(" WHERE trigger = ?");
        }
        let direction = match order {
            SortOrder::Asc => "ASC",
            SortOrder::Desc => "DESC",
        };
        match sort {
            JobSort::CreatedAt => {
                sql.push_str(&format!(" ORDER BY created_at {direction}, id {direction}"));
            }
            JobSort::Trigger => {
                sql.push_str(&format!(
                    " ORDER BY trigger {direction}, created_at DESC, id DESC"
                ));
            }
        }
        sql.push_str(" LIMIT 100");

        let rows = match trigger {
            Some(trigger) => {
                sqlx::query(&sql)
                    .bind(trigger.as_str())
                    .fetch_all(&self.pool)
                    .await
            }
            None => sqlx::query(&sql).fetch_all(&self.pool).await,
        }
        .map_err(|e| AppError::Database(format!("Failed to list jobs: {e}")))?;

        rows.iter().map(row_to_job).collect()
    }

    /// Start an automatic plugin-owned job after the host has validated the
    /// sender and manifest capability. The caller supplies the ULID so the
    /// plugin can immediately attach progress events to the same identity.
    pub async fn start_automatic_job(
        &self,
        id: &str,
        plugin_id: &str,
        kind: &str,
        params_json: &str,
    ) -> Result<Job, AppError> {
        if Ulid::from_string(id).is_err() {
            return Err(AppError::Validation(format!(
                "Automatic job id '{id}' is not a valid ULID"
            )));
        }
        if !self.plugin_allows_job_kind(plugin_id, kind).await? {
            return Err(AppError::Forbidden(format!(
                "Plugin {plugin_id} is not allowed to create job kind {kind}"
            )));
        }
        if self.get(id).await?.is_some() {
            return Err(AppError::Validation(format!("Job {id} already exists")));
        }

        let now = Utc::now();
        let job = Job {
            id: id.to_string(),
            kind: kind.to_string(),
            plugin_id: Some(plugin_id.to_string()),
            trigger: JobTrigger::Automatic,
            status: JobStatus::Running,
            params_json: params_json.to_string(),
            created_by: "automatic".to_string(),
            created_at: now,
            started_at: Some(now),
            finished_at: None,
            error: None,
        };

        let result = sqlx::query(
            "INSERT INTO jobs (id, kind, plugin_id, trigger, status, params_json, created_by, created_at, started_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&job.id)
        .bind(&job.kind)
        .bind(&job.plugin_id)
        .bind(job.trigger.as_str())
        .bind(job.status.as_str())
        .bind(&job.params_json)
        .bind(&job.created_by)
        .bind(job.created_at.to_rfc3339())
        .bind(job.started_at.map(|t| t.to_rfc3339()))
        .execute(&self.pool)
        .await;

        if let Err(e) = result {
            let message = e.to_string();
            if message.contains("UNIQUE constraint failed") {
                return Err(AppError::Validation(format!("Job {id} already exists")));
            }
            return Err(AppError::Database(format!(
                "Failed to start automatic job: {e}"
            )));
        }

        let _ = self.job_tx.send(job.clone());
        Ok(job)
    }

    async fn plugin_allows_job_kind(&self, plugin_id: &str, kind: &str) -> Result<bool, AppError> {
        let manifest_json: Option<String> =
            sqlx::query_scalar("SELECT manifest_json FROM plugins WHERE id = ?")
                .bind(plugin_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(|e| AppError::Database(format!("Failed to load plugin manifest: {e}")))?;
        let Some(manifest_json) = manifest_json else {
            return Ok(false);
        };
        let manifest: serde_json::Value = serde_json::from_str(&manifest_json)
            .map_err(|e| AppError::Database(format!("Invalid stored plugin manifest: {e}")))?;
        Ok(manifest
            .pointer("/capabilities/jobs")
            .and_then(|v| v.as_array())
            .map(|jobs| jobs.iter().any(|v| v.as_str() == Some(kind)))
            .unwrap_or(false))
    }

    pub async fn get(&self, id: &str) -> Result<Option<Job>, AppError> {
        let row = sqlx::query(
            "SELECT id, kind, plugin_id, trigger, status, params_json, created_by, created_at, started_at, finished_at, error
             FROM jobs WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| AppError::Database(format!("Failed to get job: {e}")))?;

        row.as_ref().map(row_to_job).transpose()
    }

    pub async fn get_events(&self, job_id: &str) -> Result<Vec<JobEvent>, AppError> {
        let rows = sqlx::query(
            "SELECT job_id, seq, ts, level, message, data_json
             FROM job_events WHERE job_id = ? ORDER BY seq ASC",
        )
        .bind(job_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| AppError::Database(format!("Failed to get job events: {e}")))?;

        let mut events = Vec::new();
        for row in rows {
            let job_id: String = row.get("job_id");
            let seq: i64 = row.get("seq");
            let ts_str: String = row.get("ts");
            let level: String = row.get("level");
            let message: String = row.get("message");
            let data_json: Option<String> = row.get("data_json");

            let ts = DateTime::parse_from_rfc3339(&ts_str)
                .map(|dt| dt.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now());

            events.push(JobEvent {
                job_id,
                seq,
                ts,
                level,
                message,
                data_json,
            });
        }

        Ok(events)
    }

    pub async fn append_event(
        &self,
        job_id: &str,
        seq: i64,
        level: &str,
        message: &str,
        data_json: Option<&str>,
    ) -> Result<(), AppError> {
        let now_str = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO job_events (job_id, seq, ts, level, message, data_json)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(job_id)
        .bind(seq)
        .bind(now_str)
        .bind(level)
        .bind(message)
        .bind(data_json)
        .execute(&self.pool)
        .await
        .map_err(|e| AppError::Database(format!("Failed to append job event: {e}")))?;

        Ok(())
    }

    pub async fn update_status(
        &self,
        job_id: &str,
        status: JobStatus,
        error: Option<&str>,
    ) -> Result<Job, AppError> {
        let now_str = Utc::now().to_rfc3339();
        match status {
            JobStatus::Running => {
                sqlx::query(
                    "UPDATE jobs SET status = ?, started_at = ? WHERE id = ? AND status = 'queued'",
                )
                .bind(status.as_str())
                .bind(&now_str)
                .bind(job_id)
                .execute(&self.pool)
                .await
                .map_err(|e| AppError::Database(format!("Failed to update job status: {e}")))?;
            }
            JobStatus::Succeeded | JobStatus::Failed | JobStatus::Canceled => {
                sqlx::query("UPDATE jobs SET status = ?, finished_at = ?, error = ? WHERE id = ?")
                    .bind(status.as_str())
                    .bind(&now_str)
                    .bind(error)
                    .bind(job_id)
                    .execute(&self.pool)
                    .await
                    .map_err(|e| AppError::Database(format!("Failed to update job status: {e}")))?;
            }
            JobStatus::Queued => {}
        }

        let updated = self
            .get(job_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("Job {job_id}")))?;
        let _ = self.job_tx.send(updated.clone());
        Ok(updated)
    }

    /// Idempotent terminal-state transition used for verified plugin
    /// `job.finished` notifications.
    ///
    /// Transitions the job out of `queued`/`running` into `status` and, when the
    /// service is configured with an outbox, enqueues a durable notification
    /// outbox row in the same transaction.
    ///
    /// Returns:
    /// - `Ok(Some(job))` when the job was transitioned (and possibly enqueued),
    /// - `Ok(None)` when the job was already in a terminal state (duplicate /
    ///   idempotent no-op, no outbox row added),
    /// - `Err` for unknown jobs or database failures.
    ///
    /// The job result is never altered by later notification delivery failures:
    /// delivery state lives only in `notification_outbox`.
    pub async fn complete_job(
        &self,
        job_id: &str,
        status: JobStatus,
        error: Option<&str>,
    ) -> Result<Option<Job>, AppError> {
        if !matches!(
            status,
            JobStatus::Succeeded | JobStatus::Failed | JobStatus::Canceled
        ) {
            return Err(AppError::Validation(format!(
                "complete_job requires a terminal status, got '{}'",
                status.as_str()
            )));
        }

        let now = Utc::now();
        let now_str = now.to_rfc3339();

        let mut tx = self.pool.begin().await.map_err(|e| {
            AppError::Database(format!("Failed to begin complete_job transaction: {e}"))
        })?;

        let res = sqlx::query(
            "UPDATE jobs SET status = ?, finished_at = ?, error = ? WHERE id = ? AND status IN ('queued', 'running')",
        )
        .bind(status.as_str())
        .bind(&now_str)
        .bind(error)
        .bind(job_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(format!("Failed to complete job {job_id}: {e}")))?;

        if res.rows_affected() == 0 {
            // Either the job does not exist or it is already terminal. Distinguish
            // the two so a duplicate finished notification is a silent no-op.
            let exists: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM jobs WHERE id = ?")
                .bind(job_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| {
                    AppError::Database(format!("Failed to check job {job_id} existence: {e}"))
                })?;
            tx.commit().await.map_err(|e| {
                AppError::Database(format!("Failed to commit complete_job transaction: {e}"))
            })?;
            return if exists.is_some() {
                Ok(None)
            } else {
                Err(AppError::NotFound(format!("Job {job_id}")))
            };
        }

        if self.outbox_enabled {
            let outbox_id = Ulid::new().to_string();
            sqlx::query(
                "INSERT INTO notification_outbox (id, job_id, attempt_count, next_attempt_at, created_at)
                 VALUES (?, ?, 0, ?, ?)",
            )
            .bind(&outbox_id)
            .bind(job_id)
            .bind(&now_str)
            .bind(&now_str)
            .execute(&mut *tx)
            .await
            .map_err(|e| {
                AppError::Database(format!("Failed to enqueue notification for job {job_id}: {e}"))
            })?;
        }

        tx.commit().await.map_err(|e| {
            AppError::Database(format!("Failed to commit complete_job transaction: {e}"))
        })?;

        let updated = self
            .get(job_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("Job {job_id}")))?;
        let _ = self.job_tx.send(updated.clone());
        Ok(Some(updated))
    }

    /// Delete a single terminal job and its events, refusing active jobs and
    /// jobs with a pending notification outbox row.
    pub async fn delete_terminal(&self, job_id: &str) -> Result<DeleteJobOutcome, AppError> {
        let mut tx = self.pool.begin().await.map_err(|e| {
            AppError::Database(format!("Failed to begin job deletion transaction: {e}"))
        })?;

        let row = sqlx::query(
            "SELECT kind, status,
                    EXISTS(SELECT 1 FROM notification_outbox WHERE job_id = jobs.id) AS has_outbox
             FROM jobs WHERE id = ?",
        )
        .bind(job_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| {
            AppError::Database(format!("Failed to load job {job_id} for deletion: {e}"))
        })?;

        let Some(row) = row else {
            tx.rollback().await.map_err(|e| {
                AppError::Database(format!("Failed to roll back job deletion: {e}"))
            })?;
            return Ok(DeleteJobOutcome::NotFound);
        };

        let kind: String = row.get("kind");
        let status: String = row.get("status");
        let has_outbox: i64 = row.get("has_outbox");

        if !matches!(status.as_str(), "succeeded" | "failed" | "canceled") {
            tx.rollback().await.map_err(|e| {
                AppError::Database(format!("Failed to roll back job deletion: {e}"))
            })?;
            return Ok(DeleteJobOutcome::Active { status });
        }
        if has_outbox != 0 {
            tx.rollback().await.map_err(|e| {
                AppError::Database(format!("Failed to roll back job deletion: {e}"))
            })?;
            return Ok(DeleteJobOutcome::NotificationPending);
        }

        sqlx::query("DELETE FROM job_events WHERE job_id = ?")
            .bind(job_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(format!("Failed to delete job events: {e}")))?;

        let res = sqlx::query(
            "DELETE FROM jobs
             WHERE id = ? AND status IN ('succeeded', 'failed', 'canceled')
               AND NOT EXISTS (SELECT 1 FROM notification_outbox WHERE job_id = jobs.id)",
        )
        .bind(job_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(format!("Failed to delete job {job_id}: {e}")))?;

        if res.rows_affected() == 0 {
            tx.rollback().await.map_err(|e| {
                AppError::Database(format!("Failed to roll back job deletion: {e}"))
            })?;
            return Ok(DeleteJobOutcome::Active { status });
        }

        tx.commit()
            .await
            .map_err(|e| AppError::Database(format!("Failed to commit job deletion: {e}")))?;

        Ok(DeleteJobOutcome::Deleted { kind, status })
    }

    /// Delete all terminal jobs whose notification has already been delivered.
    /// Active jobs and jobs with pending notification rows are skipped.
    pub async fn clear_terminal(&self) -> Result<ClearJobsOutcome, AppError> {
        let mut tx = self.pool.begin().await.map_err(|e| {
            AppError::Database(format!(
                "Failed to begin job history deletion transaction: {e}"
            ))
        })?;

        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs")
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| AppError::Database(format!("Failed to count jobs: {e}")))?;

        let ids: Vec<(String,)> = sqlx::query_as(
            "SELECT id FROM jobs
             WHERE status IN ('succeeded', 'failed', 'canceled')
               AND NOT EXISTS (SELECT 1 FROM notification_outbox WHERE job_id = jobs.id)",
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| AppError::Database(format!("Failed to list deletable jobs: {e}")))?;

        for (job_id,) in &ids {
            sqlx::query("DELETE FROM job_events WHERE job_id = ?")
                .bind(job_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(format!("Failed to delete job events: {e}")))?;
            sqlx::query("DELETE FROM jobs WHERE id = ?")
                .bind(job_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(format!("Failed to delete job {job_id}: {e}")))?;
        }

        tx.commit().await.map_err(|e| {
            AppError::Database(format!("Failed to commit job history deletion: {e}"))
        })?;

        let deleted = ids.len();
        Ok(ClearJobsOutcome {
            deleted,
            skipped: (total.max(0) as usize).saturating_sub(deleted),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mop_db::{create_sqlite_pool, run_migrations};
    use sqlx::SqlitePool;

    async fn setup() -> (JobService, SqlitePool, tempfile::TempDir) {
        let tmp = tempfile::tempdir().unwrap();
        let pool = create_sqlite_pool(&tmp.path().join("queue.db"))
            .await
            .unwrap();
        run_migrations(&pool).await.unwrap();
        (JobService::new(pool.clone()), pool, tmp)
    }

    async fn insert_plugin(pool: &SqlitePool, id: &str, kinds: &[&str]) {
        let manifest = serde_json::json!({ "capabilities": { "jobs": kinds } }).to_string();
        sqlx::query(
            "INSERT INTO plugins (id, name, version, enabled, state, manifest_json, installed_at)
             VALUES (?, ?, '1.0.0', 1, 'enabled', ?, ?)",
        )
        .bind(id)
        .bind(id)
        .bind(manifest)
        .bind(Utc::now().to_rfc3339())
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn automatic_job_requires_allowed_kind_and_valid_ulid() {
        let (service, pool, _tmp) = setup().await;
        insert_plugin(&pool, "mop.manga", &["manga.convert"]).await;
        let id = Ulid::new().to_string();
        let job = service
            .start_automatic_job(&id, "mop.manga", "manga.convert", "{}")
            .await
            .unwrap();
        assert_eq!(job.trigger, JobTrigger::Automatic);
        assert_eq!(job.status, JobStatus::Running);

        let invalid = service
            .start_automatic_job("not-a-ulid", "mop.manga", "manga.convert", "{}")
            .await
            .unwrap_err();
        assert!(matches!(invalid, AppError::Validation(_)));

        let disallowed = service
            .start_automatic_job(&Ulid::new().to_string(), "mop.manga", "manga.batch", "{}")
            .await
            .unwrap_err();
        assert!(matches!(disallowed, AppError::Forbidden(_)));

        let duplicate = service
            .start_automatic_job(&id, "mop.manga", "manga.convert", "{}")
            .await
            .unwrap_err();
        assert!(matches!(duplicate, AppError::Validation(_)));

        let unknown_plugin = service
            .start_automatic_job(
                &Ulid::new().to_string(),
                "mop.unknown",
                "manga.convert",
                "{}",
            )
            .await
            .unwrap_err();
        assert!(matches!(unknown_plugin, AppError::Forbidden(_)));
    }

    #[tokio::test]
    async fn filters_and_sorts_without_losing_rows_beyond_default_limit() {
        let (service, pool, _tmp) = setup().await;
        insert_plugin(&pool, "mop.manga", &["manga.convert"]).await;
        for _ in 0..105 {
            service
                .submit("host.old", None, "{}", "admin")
                .await
                .unwrap();
        }
        let auto = service
            .start_automatic_job(&Ulid::new().to_string(), "mop.manga", "manga.convert", "{}")
            .await
            .unwrap();
        let manual = service
            .submit("manga.convert", Some("mop.manga"), "{}", "admin")
            .await
            .unwrap();

        let automatic = service
            .list_filtered(
                Some(JobTrigger::Automatic),
                JobSort::CreatedAt,
                SortOrder::Desc,
            )
            .await
            .unwrap();
        assert_eq!(automatic.len(), 1);
        assert_eq!(automatic[0].id, auto.id);

        let manual_only = service
            .list_filtered(
                Some(JobTrigger::Manual),
                JobSort::CreatedAt,
                SortOrder::Desc,
            )
            .await
            .unwrap();
        assert_eq!(manual_only.len(), 100);
        assert!(manual_only.iter().all(|j| j.trigger == JobTrigger::Manual));
        assert_eq!(manual_only[0].id, manual.id);

        let asc = service
            .list_filtered(
                Some(JobTrigger::Automatic),
                JobSort::Trigger,
                SortOrder::Asc,
            )
            .await
            .unwrap();
        assert_eq!(asc[0].id, auto.id);
    }
}
