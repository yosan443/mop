use crate::handlers::auth::AppState;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::sse::{Event, KeepAlive, Sse},
    Json,
};
use futures_util::StreamExt;
use mop_auth::{RequireAdmin, RequireAuth, RequireOperator};
use mop_core::error::{AppError, ErrorResponse};
use mop_core::models::{AuditResult, Job, JobEvent, JobStatus, JobTrigger};
use mop_jobs::{AuditLogger, AuditParams, DeleteJobOutcome, JobSort, SortOrder};
use mop_plugin::rpc::UnixRpcClient;
use mop_plugin_sdk::{RpcError, RpcRequest};
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use tokio_stream::wrappers::BroadcastStream;

#[derive(Debug, Serialize)]
pub struct JobDetailResponse {
    pub job: Job,
    pub events: Vec<JobEvent>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ListJobsQuery {
    pub trigger: Option<String>,
    pub sort: Option<String>,
    pub order: Option<String>,
}

struct ParsedListJobsQuery {
    trigger: Option<JobTrigger>,
    sort: JobSort,
    order: SortOrder,
}

fn parse_list_jobs_query(query: ListJobsQuery) -> Result<ParsedListJobsQuery, AppError> {
    let trigger = match query.trigger.as_deref() {
        None => None,
        Some("manual") => Some(JobTrigger::Manual),
        Some("automatic") => Some(JobTrigger::Automatic),
        Some(other) => {
            return Err(AppError::Validation(format!(
                "Invalid trigger '{other}': expected manual or automatic"
            )))
        }
    };
    let sort = match query.sort.as_deref() {
        None | Some("created_at") => JobSort::CreatedAt,
        Some("trigger") => JobSort::Trigger,
        Some(other) => {
            return Err(AppError::Validation(format!(
                "Invalid sort '{other}': expected created_at or trigger"
            )))
        }
    };
    let order = match query.order.as_deref() {
        None | Some("desc") => SortOrder::Desc,
        Some("asc") => SortOrder::Asc,
        Some(other) => {
            return Err(AppError::Validation(format!(
                "Invalid order '{other}': expected asc or desc"
            )))
        }
    };
    Ok(ParsedListJobsQuery {
        trigger,
        sort,
        order,
    })
}

pub async fn list_jobs(
    State(state): State<AppState>,
    RequireAuth(_user): RequireAuth,
    Query(query): Query<ListJobsQuery>,
) -> Result<Json<Vec<Job>>, (StatusCode, Json<ErrorResponse>)> {
    let parsed = parse_list_jobs_query(query).map_err(job_error_response)?;
    let jobs = state
        .job_service
        .list_filtered(parsed.trigger, parsed.sort, parsed.order)
        .await
        .map_err(job_error_response)?;
    Ok(Json(jobs))
}

pub async fn get_job(
    State(state): State<AppState>,
    RequireAuth(_user): RequireAuth,
    Path(id): Path<String>,
) -> Result<Json<JobDetailResponse>, (StatusCode, Json<ErrorResponse>)> {
    let job = state
        .job_service
        .get(&id)
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse::from(e)),
            )
        })?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(ErrorResponse::from(AppError::NotFound(format!("Job {id}")))),
            )
        })?;

    let events = state.job_service.get_events(&id).await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse::from(e)),
        )
    })?;

    Ok(Json(JobDetailResponse { job, events }))
}

pub async fn stream_jobs(
    State(state): State<AppState>,
    RequireAuth(_user): RequireAuth,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let rx = state.job_service.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|res| async move {
        match res {
            Ok(job) => {
                let json = serde_json::to_string(&job).ok()?;
                Some(Ok(Event::default().data(json)))
            }
            Err(_) => None,
        }
    });

    Sse::new(stream).keep_alive(KeepAlive::default().interval(std::time::Duration::from_secs(15)))
}

#[derive(Debug, Serialize)]
pub struct ClearJobsResponse {
    pub deleted: usize,
    pub skipped: usize,
}

fn job_error_response(err: AppError) -> (StatusCode, Json<ErrorResponse>) {
    let status = match &err {
        AppError::Validation(_) | AppError::BadRequest(_) => StatusCode::BAD_REQUEST,
        AppError::NotFound(_) => StatusCode::NOT_FOUND,
        AppError::Forbidden(_) => StatusCode::FORBIDDEN,
        AppError::RateLimitExceeded => StatusCode::TOO_MANY_REQUESTS,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(ErrorResponse::from(err)))
}

fn conflict_response(message: String) -> (StatusCode, Json<ErrorResponse>) {
    (
        StatusCode::CONFLICT,
        Json(ErrorResponse::from(AppError::BadRequest(message))),
    )
}

/// DELETE /api/v1/jobs/{id} (Admin) - delete one terminal job history entry.
pub async fn delete_job(
    State(state): State<AppState>,
    RequireAdmin(admin): RequireAdmin,
    Path(id): Path<String>,
) -> Result<StatusCode, (StatusCode, Json<ErrorResponse>)> {
    if let Err(e) = state.action_limiter.check(admin.id.clone()).await {
        return Err(job_error_response(e));
    }

    match state
        .job_service
        .delete_terminal(&id)
        .await
        .map_err(job_error_response)?
    {
        DeleteJobOutcome::Deleted { kind, status } => {
            let detail = serde_json::json!({
                "job_id": id,
                "kind": kind,
                "status": status,
            })
            .to_string();
            let _ = AuditLogger::log(
                &state.pool,
                AuditParams {
                    user_id: Some(&admin.id),
                    username: Some(&admin.username),
                    action: "job.delete",
                    resource_kind: Some("job"),
                    resource_id: Some(&id),
                    detail_json: Some(&detail),
                    result: AuditResult::Success,
                },
            )
            .await;
            Ok(StatusCode::NO_CONTENT)
        }
        DeleteJobOutcome::NotFound => Err((
            StatusCode::NOT_FOUND,
            Json(ErrorResponse::from(AppError::NotFound(format!("Job {id}")))),
        )),
        DeleteJobOutcome::Active { status } => Err(conflict_response(format!(
            "Job {id} is still {status}; only succeeded, failed, or canceled jobs can be deleted"
        ))),
        DeleteJobOutcome::NotificationPending => Err(conflict_response(format!(
            "Job {id} has a pending notification and cannot be deleted yet"
        ))),
    }
}

/// DELETE /api/v1/jobs (Admin) - delete delivered terminal job history.
pub async fn clear_jobs(
    State(state): State<AppState>,
    RequireAdmin(admin): RequireAdmin,
) -> Result<Json<ClearJobsResponse>, (StatusCode, Json<ErrorResponse>)> {
    if let Err(e) = state.action_limiter.check(admin.id.clone()).await {
        return Err(job_error_response(e));
    }

    let outcome = state
        .job_service
        .clear_terminal()
        .await
        .map_err(job_error_response)?;
    let detail = serde_json::json!({
        "deleted": outcome.deleted,
        "skipped": outcome.skipped,
    })
    .to_string();
    let _ = AuditLogger::log(
        &state.pool,
        AuditParams {
            user_id: Some(&admin.id),
            username: Some(&admin.username),
            action: "job.delete_history",
            resource_kind: Some("job"),
            resource_id: None,
            detail_json: Some(&detail),
            result: AuditResult::Success,
        },
    )
    .await;

    Ok(Json(ClearJobsResponse {
        deleted: outcome.deleted,
        skipped: outcome.skipped,
    }))
}

#[derive(Debug, Serialize)]
pub struct CancelJobResponse {
    pub job_id: String,
    pub status: &'static str,
}

async fn audit_job_cancel(
    state: &AppState,
    user_id: &str,
    username: &str,
    job_id: &str,
    job: Option<&Job>,
    outcome: &str,
    result: AuditResult,
) {
    let mut detail = serde_json::json!({
        "job_id": job_id,
        "outcome": outcome,
    });
    if let Some(job) = job {
        detail["kind"] = serde_json::Value::String(job.kind.clone());
        if let Some(plugin_id) = &job.plugin_id {
            detail["plugin_id"] = serde_json::Value::String(plugin_id.clone());
        }
        detail["from_status"] = serde_json::Value::String(job.status.as_str().to_string());
    }
    let detail = detail.to_string();
    let _ = AuditLogger::log(
        &state.pool,
        AuditParams {
            user_id: Some(user_id),
            username: Some(username),
            action: "job.cancel",
            resource_kind: Some("job"),
            resource_id: Some(job_id),
            detail_json: Some(&detail),
            result,
        },
    )
    .await;
}

/// POST /api/v1/jobs/{id}/cancel (Operator+) - request cancellation of an
/// active plugin job. The final canceled state is confirmed by the plugin's
/// `job.finished` notification; jobs whose plugin process is gone are
/// finalized immediately because they can no longer run.
pub async fn cancel_job(
    State(state): State<AppState>,
    RequireOperator(user): RequireOperator,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<CancelJobResponse>), (StatusCode, Json<ErrorResponse>)> {
    if let Err(e) = state.action_limiter.check(user.id.clone()).await {
        return Err(job_error_response(e));
    }

    let job = state
        .job_service
        .get(&id)
        .await
        .map_err(job_error_response)?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(ErrorResponse::from(AppError::NotFound(format!("Job {id}")))),
            )
        })?;

    if matches!(
        job.status,
        JobStatus::Succeeded | JobStatus::Failed | JobStatus::Canceled
    ) {
        audit_job_cancel(
            &state,
            &user.id,
            &user.username,
            &id,
            Some(&job),
            "already_terminal",
            AuditResult::Failure,
        )
        .await;
        return Err(conflict_response(format!(
            "Job {id} is already {}; only queued or running jobs can be canceled",
            job.status.as_str()
        )));
    }

    let Some(plugin_id) = job.plugin_id.clone() else {
        audit_job_cancel(
            &state,
            &user.id,
            &user.username,
            &id,
            Some(&job),
            "not_cancellable",
            AuditResult::Failure,
        )
        .await;
        return Err(conflict_response(format!(
            "Job {id} is a host-executed job and cannot be canceled safely"
        )));
    };

    let socket_path = state.plugin_supervisor.plugin_socket_path(&plugin_id);
    if !socket_path.exists() {
        let err_msg = "Canceled by user: plugin process is not running";
        match state
            .job_service
            .complete_job(&id, JobStatus::Canceled, Some(err_msg))
            .await
            .map_err(job_error_response)?
        {
            Some(_) => {
                audit_job_cancel(
                    &state,
                    &user.id,
                    &user.username,
                    &id,
                    Some(&job),
                    "canceled_plugin_not_running",
                    AuditResult::Success,
                )
                .await;
                return Ok((
                    StatusCode::ACCEPTED,
                    Json(CancelJobResponse {
                        job_id: id,
                        status: "canceled",
                    }),
                ));
            }
            None => {
                audit_job_cancel(
                    &state,
                    &user.id,
                    &user.username,
                    &id,
                    Some(&job),
                    "already_terminal",
                    AuditResult::Failure,
                )
                .await;
                return Err(conflict_response(format!(
                    "Job {id} finished before cancellation could be applied"
                )));
            }
        }
    }

    let client = UnixRpcClient::new(&socket_path);
    let request = RpcRequest::new(1, "job.cancel", Some(serde_json::json!({ "job_id": id })));
    match client.call_raw(request).await {
        Ok(response) if response.error.is_none() => {
            audit_job_cancel(
                &state,
                &user.id,
                &user.username,
                &id,
                Some(&job),
                "cancel_requested",
                AuditResult::Success,
            )
            .await;
            Ok((
                StatusCode::ACCEPTED,
                Json(CancelJobResponse {
                    job_id: id,
                    status: "cancel_requested",
                }),
            ))
        }
        Ok(response) => {
            let rpc_error = response.error.expect("error checked above");
            if rpc_error.code == RpcError::METHOD_NOT_FOUND {
                audit_job_cancel(
                    &state,
                    &user.id,
                    &user.username,
                    &id,
                    Some(&job),
                    "plugin_unsupported",
                    AuditResult::Failure,
                )
                .await;
                return Err(conflict_response(format!(
                    "Plugin '{plugin_id}' does not support job cancellation"
                )));
            }
            if rpc_error.code == RpcError::INVALID_PARAMS {
                let current = state
                    .job_service
                    .get(&id)
                    .await
                    .map_err(job_error_response)?;
                let outcome = if current.as_ref().is_some_and(|j| {
                    matches!(
                        j.status,
                        JobStatus::Succeeded | JobStatus::Failed | JobStatus::Canceled
                    )
                }) {
                    "already_terminal"
                } else {
                    "plugin_job_not_found"
                };
                audit_job_cancel(
                    &state,
                    &user.id,
                    &user.username,
                    &id,
                    current.as_ref().or(Some(&job)),
                    outcome,
                    AuditResult::Failure,
                )
                .await;
                let message = if outcome == "already_terminal" {
                    format!("Job {id} finished before cancellation could be applied")
                } else {
                    format!("Plugin '{plugin_id}' does not recognize job {id} as active")
                };
                return Err(conflict_response(message));
            }
            audit_job_cancel(
                &state,
                &user.id,
                &user.username,
                &id,
                Some(&job),
                "plugin_rejected",
                AuditResult::Failure,
            )
            .await;
            Err((
                StatusCode::BAD_GATEWAY,
                Json(ErrorResponse::from(AppError::Plugin(format!(
                    "Plugin '{plugin_id}' rejected cancellation: {}",
                    rpc_error.message
                )))),
            ))
        }
        Err(e) => {
            audit_job_cancel(
                &state,
                &user.id,
                &user.username,
                &id,
                Some(&job),
                "plugin_unreachable",
                AuditResult::Failure,
            )
            .await;
            Err((
                StatusCode::BAD_GATEWAY,
                Json(ErrorResponse::from(AppError::Plugin(format!(
                    "Failed to request cancellation from plugin '{plugin_id}': {e}"
                )))),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_query_defaults_and_valid_values() {
        let parsed = parse_list_jobs_query(ListJobsQuery::default()).unwrap();
        assert!(parsed.trigger.is_none());
        assert_eq!(parsed.sort, JobSort::CreatedAt);
        assert_eq!(parsed.order, SortOrder::Desc);

        let parsed = parse_list_jobs_query(ListJobsQuery {
            trigger: Some("automatic".into()),
            sort: Some("trigger".into()),
            order: Some("asc".into()),
        })
        .unwrap();
        assert_eq!(parsed.trigger, Some(JobTrigger::Automatic));
        assert_eq!(parsed.sort, JobSort::Trigger);
        assert_eq!(parsed.order, SortOrder::Asc);
    }

    #[test]
    fn list_query_rejects_unknown_values() {
        for query in [
            ListJobsQuery {
                trigger: Some("all".into()),
                ..Default::default()
            },
            ListJobsQuery {
                trigger: Some("".into()),
                ..Default::default()
            },
            ListJobsQuery {
                sort: Some("source".into()),
                ..Default::default()
            },
            ListJobsQuery {
                sort: Some("created_at; DROP TABLE jobs".into()),
                ..Default::default()
            },
            ListJobsQuery {
                order: Some("sideways".into()),
                ..Default::default()
            },
        ] {
            assert!(parse_list_jobs_query(query).is_err());
        }
    }
}
