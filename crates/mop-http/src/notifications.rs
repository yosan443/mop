//! Durable job-completion webhook delivery (M7 R6).
//!
//! Verified plugin `job.finished` events are recorded by
//! [`mop_jobs::JobService::complete_job`], which - when configured - inserts a
//! row into the `notification_outbox` table inside the same transaction as the
//! terminal job transition. This module owns the bounded delivery worker:
//!
//! - payloads are ntfy-compatible `{ topic, title, message }` POSTed as JSON to
//!   the webhook endpoint root (https://docs.ntfy.sh/publish),
//! - the bearer token comes from runtime config only (env var name / secret
//!   file reference) and is never persisted,
//! - the outbox stores only ids/counters/timestamps plus a short non-sensitive
//!   error code (`http_<status>` / `network_error`) - never the endpoint URL,
//!   the token, or the payload,
//! - delivery is at-least-once with bounded attempts, per-request timeouts,
//!   exponential backoff, and restart recovery via the durable outbox. There is
//!   no exactly-once guarantee.

use chrono::Utc;
use mop_core::config::{Config, WebhookConfig};
use mop_core::error::AppError;
use mop_jobs::JobService;
use sqlx::{Row, SqlitePool};
use std::time::Duration;
use tokio::task::JoinHandle;
use tracing::{debug, error, info, warn};

/// Fallback ntfy topic used when `webhook.topic` is not configured.
pub const DEFAULT_TOPIC: &str = "mop";
/// How often the worker scans for due outbox rows when idle.
const POLL_INTERVAL: Duration = Duration::from_secs(2);
/// Per-HTTP-request timeout.
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum delivery attempts before the worker gives up on a row.
pub const MAX_ATTEMPTS: u32 = 8;
/// Cap for the exponential backoff delay.
const MAX_BACKOFF_SECS: u64 = 300;
/// Upper bound of outbox rows handled per pass.
const CLAIM_BATCH: i64 = 16;

/// Start the notification webhook worker.
///
/// Returns an already-finished task when notifications are not configured, so
/// callers can spawn it unconditionally.
///
/// The parent (router) is expected to construct the shared [`JobService`] with
/// [`JobService::with_outbox`] matching `config.notifications.webhook.is_some()`
/// so that outbox rows are only enqueued while a worker exists to drain them.
pub fn spawn_webhook_worker(
    pool: SqlitePool,
    config: Config,
    job_service: JobService,
) -> JoinHandle<()> {
    let Some(webhook) = config.notifications.webhook else {
        return tokio::spawn(async {});
    };
    spawn_webhook_worker_inner(pool, webhook, job_service)
}

fn spawn_webhook_worker_inner(
    pool: SqlitePool,
    webhook: WebhookConfig,
    job_service: JobService,
) -> JoinHandle<()> {
    if let Err(e) = webhook.validate() {
        error!("Notification webhook disabled: invalid configuration: {e}");
        return tokio::spawn(async {});
    }

    let client = match reqwest::Client::builder()
        // Never follow redirects: publishing must target the configured endpoint.
        .redirect(reqwest::redirect::Policy::none())
        .timeout(HTTP_TIMEOUT)
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            error!("Notification webhook disabled: failed to build HTTP client: {e}");
            return tokio::spawn(async {});
        }
    };

    let bearer = match webhook.resolve_bearer_token() {
        Ok(token) => token,
        Err(e) => {
            // An unreadable token must not crash the daemon; requests will be
            // rejected by the endpoint (4xx) and exhaust the bounded retries.
            warn!("Notification webhook bearer token unavailable: {e}");
            None
        }
    };

    info!(
        "Notification webhook worker active for endpoint {}",
        webhook.endpoint
    );

    // Subscribe before spawning so terminal-job broadcasts wake the worker.
    let mut rx = job_service.subscribe();
    let mut tick = tokio::time::interval(POLL_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    tokio::spawn(async move {
        loop {
            if let Err(e) = process_due(&pool, &client, &webhook, bearer.as_deref()).await {
                error!("Notification webhook delivery pass failed: {e}");
            }

            tokio::select! {
                _ = tick.tick() => {}
                recv = rx.recv() => match recv {
                    Ok(_job) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        debug!("Notification worker lagged behind {n} job broadcasts");
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        // All senders dropped (shutdown); keep draining until aborted.
                    }
                },
            }
        }
    })
}

struct DueOutboxRow {
    id: String,
    job_id: String,
    attempt_count: i64,
}

async fn process_due(
    pool: &SqlitePool,
    client: &reqwest::Client,
    webhook: &WebhookConfig,
    bearer: Option<&str>,
) -> Result<(), AppError> {
    let now = Utc::now().to_rfc3339();

    let rows = sqlx::query(
        "SELECT id, job_id, attempt_count FROM notification_outbox
         WHERE next_attempt_at IS NOT NULL AND next_attempt_at <= ?
         ORDER BY next_attempt_at LIMIT ?",
    )
    .bind(&now)
    .bind(CLAIM_BATCH)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::Database(format!("Failed to fetch due notification rows: {e}")))?;

    for row in rows {
        let due = DueOutboxRow {
            id: row.get("id"),
            job_id: row.get("job_id"),
            attempt_count: row.get("attempt_count"),
        };

        let claimed = sqlx::query(
            "UPDATE notification_outbox SET attempt_count = attempt_count + 1, last_attempt_at = ?
             WHERE id = ? AND next_attempt_at IS NOT NULL AND next_attempt_at <= ?",
        )
        .bind(&now)
        .bind(&due.id)
        .bind(&now)
        .execute(pool)
        .await
        .map_err(|e| AppError::Database(format!("Failed to claim notification row: {e}")))?
        .rows_affected();

        if claimed == 0 {
            continue;
        }

        let job = sqlx::query("SELECT kind, status FROM jobs WHERE id = ?")
            .bind(&due.job_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| {
                AppError::Database(format!("Failed to fetch job for notification: {e}"))
            })?;

        let Some(job_row) = job else {
            // Job vanished; nothing meaningful to publish. Drop the row.
            sqlx::query("DELETE FROM notification_outbox WHERE id = ?")
                .bind(&due.id)
                .execute(pool)
                .await
                .map_err(|e| {
                    AppError::Database(format!("Failed to drop orphan notification row: {e}"))
                })?;
            continue;
        };
        let kind: String = job_row.get("kind");
        let state: String = job_row.get("status");

        let attempt = (due.attempt_count + 1) as u32;
        match send_notification(client, webhook, bearer, &due.job_id, &kind, &state).await {
            Ok(()) => {
                debug!("Delivered job completion webhook for job '{}'", due.job_id);
                sqlx::query("DELETE FROM notification_outbox WHERE id = ?")
                    .bind(&due.id)
                    .execute(pool)
                    .await
                    .map_err(|e| {
                        AppError::Database(format!(
                            "Failed to delete delivered notification row: {e}"
                        ))
                    })?;
            }
            Err(code) => {
                let (next_attempt_at, gave_up) = if attempt >= MAX_ATTEMPTS {
                    (None, true)
                } else {
                    let delay = backoff_secs(attempt);
                    let due_at = Utc::now() + chrono::Duration::seconds(delay as i64);
                    (Some(due_at.to_rfc3339()), false)
                };

                if gave_up {
                    warn!(
                        "Gave up on webhook delivery for job '{}' after {attempt} attempts (last error {code})",
                        due.job_id
                    );
                } else {
                    debug!(
                        "Webhook delivery failed for job '{}' (attempt {attempt}, error {code}); will retry",
                        due.job_id
                    );
                }

                sqlx::query(
                    "UPDATE notification_outbox SET next_attempt_at = ?, last_error = ? WHERE id = ?",
                )
                .bind(&next_attempt_at)
                .bind(&code)
                .bind(&due.id)
                .execute(pool)
                .await
                .map_err(|e| {
                    AppError::Database(format!("Failed to record notification retry state: {e}"))
                })?;
            }
        }
    }

    Ok(())
}

/// Exponential backoff (seconds) for a given attempt number (1-based).
fn backoff_secs(attempt: u32) -> u64 {
    let exp = attempt.saturating_sub(1).min(MAX_ATTEMPTS);
    let base = 2u64.saturating_pow(exp);
    base.clamp(1, MAX_BACKOFF_SECS)
}

async fn send_notification(
    client: &reqwest::Client,
    webhook: &WebhookConfig,
    bearer: Option<&str>,
    job_id: &str,
    kind: &str,
    state: &str,
) -> Result<(), String> {
    let topic = webhook
        .topic
        .clone()
        .unwrap_or_else(|| DEFAULT_TOPIC.to_string());
    let payload = build_payload(&topic, job_id, kind, state);

    let mut req = client.post(webhook.endpoint.as_str()).json(&payload);
    if let Some(token) = bearer {
        req = req.bearer_auth(token);
    }

    let resp = req.send().await.map_err(|_e| "network_error".to_string())?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(format!("http_{}", resp.status().as_u16()))
    }
}

/// Build the ntfy-compatible publish payload.
///
/// The payload carries only the topic/title/message triplet. Job identity and
/// terminal state are included as text; raw log lines, error messages, and
/// filesystem paths are never part of a notification payload.
fn build_payload(topic: &str, job_id: &str, kind: &str, state: &str) -> serde_json::Value {
    let title = format!("Job {state}: {kind}");
    let message = format!("job_id: {job_id}\ntype: {kind}\nstate: {state}");
    serde_json::json!({
        "topic": topic,
        "title": title,
        "message": message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        extract::{Json, State},
        http::{header, HeaderMap, StatusCode},
        routing::post,
        Router,
    };
    use mop_core::config::{Config, WebhookConfig};
    use mop_core::models::JobStatus;
    use mop_db::{create_sqlite_pool, run_migrations};
    use std::net::SocketAddr;
    use tokio::net::TcpListener;
    use tokio::sync::mpsc;

    #[derive(Debug)]
    struct MockRequest {
        body: serde_json::Value,
        authorization: Option<String>,
    }

    type MockSender = mpsc::Sender<MockRequest>;

    async fn spawn_mock_server(
        fail: bool,
    ) -> (SocketAddr, MockSender, mpsc::Receiver<MockRequest>) {
        let (tx, rx) = mpsc::channel(32);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new()
            .route("/", post(handle_mock))
            .with_state((tx.clone(), fail));
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (addr, tx, rx)
    }

    async fn handle_mock(
        State((tx, fail)): State<(MockSender, bool)>,
        headers: HeaderMap,
        Json(body): Json<serde_json::Value>,
    ) -> StatusCode {
        let authorization = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        let _ = tx
            .send(MockRequest {
                body,
                authorization,
            })
            .await;
        if fail {
            StatusCode::INTERNAL_SERVER_ERROR
        } else {
            StatusCode::OK
        }
    }

    async fn setup_db(
        outbox_enabled: bool,
    ) -> (SqlitePool, mop_jobs::JobService, tempfile::TempDir) {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("test.db");
        let pool = create_sqlite_pool(&db_path).await.unwrap();
        run_migrations(&pool).await.unwrap();
        let service = mop_jobs::JobService::new(pool.clone()).with_outbox(outbox_enabled);
        (pool, service, tmp)
    }

    fn webhook_config(endpoint: &str, topic: Option<&str>) -> WebhookConfig {
        WebhookConfig {
            endpoint: endpoint.to_string(),
            topic: topic.map(|s| s.to_string()),
            bearer_env: None,
            bearer_file: None,
        }
    }

    async fn wait_for_request(rx: &mut mpsc::Receiver<MockRequest>) -> MockRequest {
        tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("timed out waiting for webhook delivery")
            .expect("mock channel closed")
    }

    #[tokio::test]
    async fn test_webhook_delivery_on_verified_finish() {
        let (pool, service, _tmp) = setup_db(true).await;
        let (addr, _tx, mut rx) = spawn_mock_server(false).await;
        let endpoint = format!("http://{addr}/");

        let mut config = Config::default();
        config.notifications.webhook = Some(webhook_config(&endpoint, None));

        let worker = spawn_webhook_worker(pool.clone(), config, service.clone());
        let job = service
            .submit("manga.convert", Some("mop.manga"), "{}", "admin")
            .await
            .unwrap();
        service
            .complete_job(&job.id, JobStatus::Succeeded, None)
            .await
            .unwrap();

        let req = wait_for_request(&mut rx).await;
        assert_eq!(req.body["topic"], "mop");
        let title = req.body["title"].as_str().unwrap();
        assert!(
            title.contains("succeeded") && title.contains("manga.convert"),
            "title: {title}"
        );
        let message = req.body["message"].as_str().unwrap();
        assert!(message.contains(&job.id));
        assert!(message.contains("manga.convert"));
        assert!(message.contains("succeeded"));
        assert_eq!(req.authorization, None);
        worker.abort();
    }

    #[tokio::test]
    async fn test_webhook_custom_topic_and_bearer() {
        let var = format!("MOP_TEST_HTTP_NOTIFY_{}", std::process::id());
        std::env::set_var(&var, "ntfy-secret-token");

        let (pool, service, _tmp) = setup_db(true).await;
        let (addr, _tx, mut rx) = spawn_mock_server(false).await;
        let endpoint = format!("http://{addr}/");

        let mut webhook = webhook_config(&endpoint, Some("ops-alerts"));
        webhook.bearer_env = Some(var.clone());
        let mut config = Config::default();
        config.notifications.webhook = Some(webhook);

        let worker = spawn_webhook_worker(pool.clone(), config, service.clone());
        let job = service
            .submit("hello.ping", Some("mop.hello"), "{}", "admin")
            .await
            .unwrap();
        service
            .complete_job(&job.id, JobStatus::Failed, None)
            .await
            .unwrap();

        let req = wait_for_request(&mut rx).await;
        assert_eq!(req.body["topic"], "ops-alerts");
        assert_eq!(
            req.authorization.as_deref(),
            Some("Bearer ntfy-secret-token")
        );
        worker.abort();
        std::env::remove_var(&var);
    }

    #[tokio::test]
    async fn test_webhook_disabled_zero_delivery() {
        let (pool, service, _tmp) = setup_db(false).await;
        let (addr, _tx, mut rx) = spawn_mock_server(false).await;

        // No notifications.webhook configured -> worker stays idle.
        let worker = spawn_webhook_worker(pool.clone(), Config::default(), service.clone());
        let job = service
            .submit("hello.ping", Some("mop.hello"), "{}", "admin")
            .await
            .unwrap();
        service
            .complete_job(&job.id, JobStatus::Succeeded, None)
            .await
            .unwrap();

        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(
            rx.try_recv().is_err(),
            "no delivery expected when notifications are disabled"
        );
        let _ = addr;
        worker.abort();
    }

    #[tokio::test]
    async fn test_duplicate_finish_single_delivery() {
        let (pool, service, _tmp) = setup_db(true).await;
        let (addr, _tx, mut rx) = spawn_mock_server(false).await;
        let endpoint = format!("http://{addr}/");

        let mut config = Config::default();
        config.notifications.webhook = Some(webhook_config(&endpoint, None));
        let worker = spawn_webhook_worker(pool.clone(), config, service.clone());

        let job = service
            .submit("manga.convert", Some("mop.manga"), "{}", "admin")
            .await
            .unwrap();
        service
            .complete_job(&job.id, JobStatus::Succeeded, None)
            .await
            .unwrap();
        // Duplicate terminal notification must not enqueue/deliver again.
        assert!(service
            .complete_job(&job.id, JobStatus::Failed, Some("dup"))
            .await
            .unwrap()
            .is_none());

        let req = wait_for_request(&mut rx).await;
        assert!(req.body["title"].as_str().unwrap().contains("succeeded"));
        assert!(rx.try_recv().is_err(), "only one delivery expected");
        worker.abort();
    }

    #[tokio::test]
    async fn test_http_failure_retries_without_altering_job_result() {
        let (pool, service, _tmp) = setup_db(true).await;
        let (addr, _tx, rx) = spawn_mock_server(true).await;
        let endpoint = format!("http://{addr}/");

        let mut config = Config::default();
        config.notifications.webhook = Some(webhook_config(&endpoint, None));
        let worker = spawn_webhook_worker(pool.clone(), config, service.clone());

        let job = service
            .submit("manga.convert", Some("mop.manga"), "{}", "admin")
            .await
            .unwrap();
        service
            .complete_job(&job.id, JobStatus::Failed, Some("convert exploded"))
            .await
            .unwrap();

        // Wait until at least one delivery attempt has been recorded.
        let mut attempts = 0i64;
        for _ in 0..50 {
            let attempt: i64 = sqlx::query_scalar(
                "SELECT attempt_count FROM notification_outbox WHERE job_id = ?",
            )
            .bind(&job.id)
            .fetch_one(&pool)
            .await
            .unwrap_or(0);
            if attempt >= 1 {
                attempts = attempt;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(attempts >= 1, "worker should have attempted delivery");

        // The failed HTTP delivery must not alter the recorded job result.
        let stored = service.get(&job.id).await.unwrap().unwrap();
        assert_eq!(stored.status, JobStatus::Failed);
        assert_eq!(stored.error.as_deref(), Some("convert exploded"));

        // Outbox records only a short error code, never the endpoint URL.
        let last_error: Option<String> =
            sqlx::query_scalar("SELECT last_error FROM notification_outbox WHERE job_id = ?")
                .bind(&job.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(last_error.as_deref(), Some("http_500"));

        // The failed row must not have been deleted: delivery is retried later.
        let remaining: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM notification_outbox WHERE job_id = ?")
                .bind(&job.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            remaining, 1,
            "failed delivery must keep the outbox row for retry"
        );
        let _ = rx;
        worker.abort();
    }

    #[tokio::test]
    async fn test_restart_recovery_delivers_pending_row() {
        let (pool, service, _tmp) = setup_db(true).await;
        let job = service
            .submit("hello.ping", Some("mop.hello"), "{}", "admin")
            .await
            .unwrap();
        // Finish while no worker is running (simulates daemon downtime).
        service
            .complete_job(&job.id, JobStatus::Succeeded, None)
            .await
            .unwrap();

        let (addr, _tx, mut rx) = spawn_mock_server(false).await;
        let endpoint = format!("http://{addr}/");
        let mut config = Config::default();
        config.notifications.webhook = Some(webhook_config(&endpoint, None));

        let worker = spawn_webhook_worker(pool.clone(), config, service.clone());
        let req = wait_for_request(&mut rx).await;
        assert!(req.body["message"].as_str().unwrap().contains(&job.id));
        worker.abort();
    }

    #[test]
    fn test_build_payload_shape() {
        let payload = build_payload("mop", "01JX", "manga.convert", "failed");
        let obj = payload.as_object().unwrap();
        assert_eq!(
            obj.len(),
            3,
            "payload must only contain topic/title/message"
        );
        assert_eq!(payload["topic"], "mop");
        assert_eq!(payload["title"], "Job failed: manga.convert");
        assert_eq!(
            payload["message"],
            "job_id: 01JX\ntype: manga.convert\nstate: failed"
        );
    }

    #[test]
    fn test_backoff_is_bounded() {
        assert_eq!(backoff_secs(1), 1);
        assert_eq!(backoff_secs(2), 2);
        assert_eq!(backoff_secs(3), 4);
        assert!(backoff_secs(20) <= MAX_BACKOFF_SECS);
    }
}
