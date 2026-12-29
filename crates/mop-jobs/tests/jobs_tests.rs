use mop_core::models::JobStatus;
use mop_db::{create_sqlite_pool, run_migrations};
use mop_jobs::JobService;
use sqlx::SqlitePool;
use std::path::PathBuf;
use ulid::Ulid;

async fn setup(outbox_enabled: bool) -> (SqlitePool, JobService, PathBuf) {
    let path = std::env::temp_dir().join(format!("mop-jobs-notif-test-{}.db", Ulid::new()));
    let pool = create_sqlite_pool(&path).await.expect("pool creation");
    run_migrations(&pool).await.expect("migrations");
    let service = JobService::new(pool.clone()).with_outbox(outbox_enabled);
    (pool, service, path)
}

async fn outbox_count(pool: &SqlitePool) -> i64 {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notification_outbox")
        .fetch_one(pool)
        .await
        .expect("count outbox");
    count
}

async fn cleanup(path: PathBuf) {
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
}

#[tokio::test]
async fn test_complete_job_transitions_and_enqueues_when_enabled() {
    let (pool, svc, path) = setup(true).await;
    let job = svc
        .submit("manga.convert", Some("mop.manga"), "{}", "admin")
        .await
        .unwrap();
    svc.update_status(&job.id, JobStatus::Running, None)
        .await
        .unwrap();

    let completed = svc
        .complete_job(&job.id, JobStatus::Succeeded, None)
        .await
        .unwrap()
        .expect("first completion should transition");

    assert_eq!(completed.status, JobStatus::Succeeded);
    assert!(completed.finished_at.is_some());
    assert_eq!(outbox_count(&pool).await, 1);

    let row_job: String =
        sqlx::query_scalar("SELECT job_id FROM notification_outbox WHERE job_id = ?")
            .bind(&job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(row_job, job.id);
    cleanup(path).await;
}

#[tokio::test]
async fn test_complete_job_idempotent_no_duplicate_outbox() {
    let (pool, svc, path) = setup(true).await;
    let job = svc
        .submit("hello.ping", Some("mop.hello"), "{}", "admin")
        .await
        .unwrap();

    let first = svc
        .complete_job(&job.id, JobStatus::Succeeded, None)
        .await
        .unwrap();
    assert!(first.is_some());

    // Duplicate terminal notification: job unchanged, no second outbox row.
    let second = svc
        .complete_job(&job.id, JobStatus::Succeeded, Some("late duplicate"))
        .await
        .unwrap();
    assert!(second.is_none());

    let stored = svc.get(&job.id).await.unwrap().unwrap();
    assert_eq!(stored.status, JobStatus::Succeeded);
    assert_eq!(
        stored.error, None,
        "duplicate must not overwrite the original result"
    );
    assert_eq!(outbox_count(&pool).await, 1);
    cleanup(path).await;
}

#[tokio::test]
async fn test_complete_job_disabled_writes_no_outbox() {
    let (pool, svc, path) = setup(false).await;
    let job = svc
        .submit("hello.ping", Some("mop.hello"), "{}", "admin")
        .await
        .unwrap();

    let completed = svc
        .complete_job(&job.id, JobStatus::Failed, Some("boom"))
        .await
        .unwrap()
        .expect("transition should still happen without outbox");

    assert_eq!(completed.status, JobStatus::Failed);
    assert_eq!(outbox_count(&pool).await, 0);
    cleanup(path).await;
}

#[tokio::test]
async fn test_complete_job_unknown_job_returns_not_found() {
    let (_pool, svc, path) = setup(true).await;
    let err = svc
        .complete_job("01JUNKNOWNJOB0000000000001", JobStatus::Succeeded, None)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("Not found"), "got: {err}");
    cleanup(path).await;
}

#[tokio::test]
async fn test_complete_job_rejects_non_terminal_status() {
    let (pool, svc, path) = setup(true).await;
    let job = svc
        .submit("hello.ping", Some("mop.hello"), "{}", "admin")
        .await
        .unwrap();
    let err = svc
        .complete_job(&job.id, JobStatus::Running, None)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("terminal"), "got: {err}");
    assert_eq!(outbox_count(&pool).await, 0);
    cleanup(path).await;
}

#[tokio::test]
async fn test_complete_job_keeps_result_across_repeated_finish() {
    let (_pool, svc, path) = setup(true).await;
    let job = svc
        .submit("manga.convert", Some("mop.manga"), "{}", "admin")
        .await
        .unwrap();

    let _ = svc
        .complete_job(&job.id, JobStatus::Failed, Some("original failure"))
        .await
        .unwrap();

    // A retried finished notification must not flip the recorded result.
    let dup = svc
        .complete_job(&job.id, JobStatus::Succeeded, None)
        .await
        .unwrap();
    assert!(dup.is_none());
    let stored = svc.get(&job.id).await.unwrap().unwrap();
    assert_eq!(stored.status, JobStatus::Failed);
    assert_eq!(stored.error.as_deref(), Some("original failure"));
    cleanup(path).await;
}
