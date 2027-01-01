use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use http_body_util::BodyExt;
use mop_core::config::{Config, RegistrationMode};
use mop_core::models::{AuditResult, Resource, Role, UserResponse};
use mop_db::{
    create_sqlite_pool, repos::AuditRepo, repos::PluginPermissionsRepo, repos::UserRepo,
    run_migrations,
};
use mop_http::create_app;
use mop_watch::FakeResourceCollector;
use std::sync::Arc;
use tempfile::NamedTempFile;
use tower::ServiceExt;

async fn setup_test_app() -> (axum::Router, sqlx::SqlitePool, NamedTempFile) {
    let tmp_file = NamedTempFile::new().unwrap();
    let pool = create_sqlite_pool(tmp_file.path()).await.unwrap();
    run_migrations(&pool).await.unwrap();

    let config = Config::default();
    let collector = Arc::new(FakeResourceCollector::new());
    let app = create_app(pool.clone(), config, collector);

    (app, pool, tmp_file)
}

async fn setup_custom_app(config: Config) -> (axum::Router, sqlx::SqlitePool, NamedTempFile) {
    let tmp_file = NamedTempFile::new().unwrap();
    let pool = create_sqlite_pool(tmp_file.path()).await.unwrap();
    run_migrations(&pool).await.unwrap();

    let collector = Arc::new(FakeResourceCollector::new());
    let app = create_app(pool.clone(), config, collector);

    (app, pool, tmp_file)
}

#[tokio::test]
async fn test_health_check() {
    let (app, _, _tmp) = setup_test_app().await;

    let req = Request::builder()
        .uri("/health")
        .body(Body::empty())
        .unwrap();

    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let body = res.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], "ok");
}

#[tokio::test]
async fn test_auth_meta_and_setup() {
    let (app, _pool, _tmp) = setup_test_app().await;

    // 1. Check meta initially (needs_setup: true)
    let meta_req = Request::builder()
        .uri("/api/v1/auth/meta")
        .body(Body::empty())
        .unwrap();
    let meta_res = app.clone().oneshot(meta_req).await.unwrap();
    assert_eq!(meta_res.status(), StatusCode::OK);

    let body = meta_res.into_body().collect().await.unwrap().to_bytes();
    let meta: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(meta["needs_setup"], true);
    assert_eq!(meta["registration"], "first_user");

    // 2. Register first user (should become admin)
    let reg_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/register")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, "http://localhost")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "admin",
                "password": "InitialAdminPassword123"
            }))
            .unwrap(),
        ))
        .unwrap();

    let reg_res = app.clone().oneshot(reg_req).await.unwrap();
    assert_eq!(reg_res.status(), StatusCode::CREATED);

    let cookie_header = reg_res
        .headers()
        .get(header::SET_COOKIE)
        .cloned()
        .expect("Session cookie should be set");

    let body = reg_res.into_body().collect().await.unwrap().to_bytes();
    let user: UserResponse = serde_json::from_slice(&body).unwrap();
    assert_eq!(user.username, "admin");
    assert_eq!(user.role, Role::Admin);

    // 3. /api/v1/auth/me using session cookie
    let me_req = Request::builder()
        .uri("/api/v1/auth/me")
        .header(header::COOKIE, cookie_header.clone())
        .body(Body::empty())
        .unwrap();

    let me_res = app.clone().oneshot(me_req).await.unwrap();
    assert_eq!(me_res.status(), StatusCode::OK);
    let body = me_res.into_body().collect().await.unwrap().to_bytes();
    let me: UserResponse = serde_json::from_slice(&body).unwrap();
    assert_eq!(me.username, "admin");
}

#[tokio::test]
async fn test_auth_rate_limiting_429() {
    let (app, _pool, _tmp) = setup_test_app().await;

    // First user setup
    let reg_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/register")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, "http://localhost")
        .header("x-forwarded-for", "192.0.2.1")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "admin",
                "password": "Password12345"
            }))
            .unwrap(),
        ))
        .unwrap();
    let reg_res = app.clone().oneshot(reg_req).await.unwrap();
    assert_eq!(reg_res.status(), StatusCode::CREATED);

    // Send 5 login attempts from the same IP (allowed by limiter, 5 req/min)
    for i in 1..=5 {
        let login_req = Request::builder()
            .method("POST")
            .uri("/api/v1/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ORIGIN, "http://localhost")
            .header("x-forwarded-for", "192.0.2.1")
            .body(Body::from(
                serde_json::to_vec(&serde_json::json!({
                    "username": "admin",
                    "password": format!("WrongPassword_{i}")
                }))
                .unwrap(),
            ))
            .unwrap();

        let res = app.clone().oneshot(login_req).await.unwrap();
        // The first 4 login attempts (after 1 register) exceed the 5 req limit on the 5th attempt
        if i < 5 {
            assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        } else {
            // 1 register + 4 attempts = 5 requests. The 5th login attempt is the 6th request from this IP!
            assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
            let body = res.into_body().collect().await.unwrap().to_bytes();
            let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(json["error"]["code"], "RATE_LIMIT_EXCEEDED");
        }
    }

    // A different IP address should still be allowed
    let diff_ip_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, "http://localhost")
        .header("x-forwarded-for", "198.51.100.2")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "admin",
                "password": "Password12345"
            }))
            .unwrap(),
        ))
        .unwrap();

    let diff_ip_res = app.clone().oneshot(diff_ip_req).await.unwrap();
    assert_eq!(diff_ip_res.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_audit_events_recorded() {
    let (app, pool, _tmp) = setup_test_app().await;

    // 1. Register admin
    let reg_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/register")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, "http://localhost")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "audit_admin",
                "password": "AuditAdminPassword123"
            }))
            .unwrap(),
        ))
        .unwrap();
    let reg_res = app.clone().oneshot(reg_req).await.unwrap();
    assert_eq!(reg_res.status(), StatusCode::CREATED);

    // 2. Failed login attempt
    let bad_login = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, "http://localhost")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "audit_admin",
                "password": "WrongPassword!"
            }))
            .unwrap(),
        ))
        .unwrap();
    let bad_res = app.clone().oneshot(bad_login).await.unwrap();
    assert_eq!(bad_res.status(), StatusCode::UNAUTHORIZED);

    // 3. Successful login
    let good_login = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, "http://localhost")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "audit_admin",
                "password": "AuditAdminPassword123"
            }))
            .unwrap(),
        ))
        .unwrap();
    let good_res = app.clone().oneshot(good_login).await.unwrap();
    assert_eq!(good_res.status(), StatusCode::OK);

    // 4. Verify audit_events in DB
    let events = AuditRepo::list(&pool).await.unwrap();
    assert!(events.len() >= 3);

    let actions: Vec<&str> = events.iter().map(|e| e.action.as_str()).collect();
    assert!(actions.contains(&"auth.register"));
    assert!(actions.contains(&"auth.login"));

    let denied_events: Vec<_> = events
        .iter()
        .filter(|e| e.result == AuditResult::Denied)
        .collect();
    assert!(!denied_events.is_empty());
}

#[tokio::test]
async fn test_authorization_matrix() {
    let (app, _pool, _tmp) = setup_test_app().await;

    // 1. Unauthenticated request to /api/v1/users -> 401 Unauthorized
    let unauth_req = Request::builder()
        .uri("/api/v1/users")
        .body(Body::empty())
        .unwrap();
    let unauth_res = app.clone().oneshot(unauth_req).await.unwrap();
    assert_eq!(unauth_res.status(), StatusCode::UNAUTHORIZED);

    // 2. Register first user (admin)
    let reg_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/register")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, "http://localhost")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "super_admin",
                "password": "SuperAdminPass123"
            }))
            .unwrap(),
        ))
        .unwrap();
    let reg_res = app.clone().oneshot(reg_req).await.unwrap();
    let cookie_header = reg_res.headers().get(header::SET_COOKIE).cloned().unwrap();

    // 3. Admin creates an 'operator' user
    let create_op_req = Request::builder()
        .method("POST")
        .uri("/api/v1/users")
        .header(header::COOKIE, cookie_header.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "operator_user",
                "password": "OperatorPass123",
                "role": "operator"
            }))
            .unwrap(),
        ))
        .unwrap();
    let create_op_res = app.clone().oneshot(create_op_req).await.unwrap();
    assert_eq!(create_op_res.status(), StatusCode::CREATED);

    // 4. Admin creates a 'viewer' user
    let create_vi_req = Request::builder()
        .method("POST")
        .uri("/api/v1/users")
        .header(header::COOKIE, cookie_header.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "viewer_user",
                "password": "ViewerPass123",
                "role": "viewer"
            }))
            .unwrap(),
        ))
        .unwrap();
    let create_vi_res = app.clone().oneshot(create_vi_req).await.unwrap();
    assert_eq!(create_vi_res.status(), StatusCode::CREATED);

    // 5. Operator login and attempt to access /api/v1/users -> 403 Forbidden
    let op_login_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ORIGIN, "http://localhost")
                .body(Body::from(
                    serde_json::to_vec(&serde_json::json!({
                        "username": "operator_user",
                        "password": "OperatorPass123"
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(op_login_res.status(), StatusCode::OK);
    let op_cookie = op_login_res
        .headers()
        .get(header::SET_COOKIE)
        .cloned()
        .unwrap();

    let op_users_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/users")
                .header(header::COOKIE, op_cookie.clone())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(op_users_res.status(), StatusCode::FORBIDDEN);

    // 6. Viewer login and attempt to access /api/v1/users -> 403 Forbidden
    let vi_login_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ORIGIN, "http://localhost")
                .body(Body::from(
                    serde_json::to_vec(&serde_json::json!({
                        "username": "viewer_user",
                        "password": "ViewerPass123"
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(vi_login_res.status(), StatusCode::OK);
    let vi_cookie = vi_login_res
        .headers()
        .get(header::SET_COOKIE)
        .cloned()
        .unwrap();

    let vi_users_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/users")
                .header(header::COOKIE, vi_cookie.clone())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(vi_users_res.status(), StatusCode::FORBIDDEN);

    // 7. CSRF / Origin mismatch check -> 403 Forbidden
    let evil_req = Request::builder()
        .method("POST")
        .uri("/api/v1/users")
        .header(header::COOKIE, cookie_header.clone())
        .header(header::ORIGIN, "https://evil-attacker.com")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "hacked_user",
                "password": "Password12345",
                "role": "admin"
            }))
            .unwrap(),
        ))
        .unwrap();
    let evil_res = app.oneshot(evil_req).await.unwrap();
    assert_eq!(evil_res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_closed_registration_mode() {
    let mut config = Config::default();
    config.auth.registration = RegistrationMode::Closed;

    let (app, pool, _tmp) = setup_custom_app(config).await;

    // Pre-create admin user so it's not first user setup
    let admin_user = mop_core::models::User {
        id: ulid::Ulid::new().to_string(),
        username: "admin".to_string(),
        password_hash: mop_auth::hash_password("AdminPassword123").unwrap(),
        role: Role::Admin,
        disabled: false,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    };
    UserRepo::create(&pool, &admin_user).await.unwrap();

    // /api/v1/auth/register in closed mode must return 403 Forbidden
    let reg_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/register")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, "http://localhost")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "newbie",
                "password": "NewbiePassword123"
            }))
            .unwrap(),
        ))
        .unwrap();

    let reg_res = app.oneshot(reg_req).await.unwrap();
    assert_eq!(reg_res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_resources_and_actions_api() {
    let (app, pool, _tmp) = setup_test_app().await;

    // 1. Register admin
    let reg_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/register")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, "http://localhost")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "res_admin",
                "password": "ResAdminPassword123"
            }))
            .unwrap(),
        ))
        .unwrap();
    let reg_res = app.clone().oneshot(reg_req).await.unwrap();
    assert_eq!(reg_res.status(), StatusCode::CREATED);
    let admin_cookie = reg_res.headers().get(header::SET_COOKIE).cloned().unwrap();

    // 2. Admin creates a viewer user
    let create_vi_req = Request::builder()
        .method("POST")
        .uri("/api/v1/users")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "res_viewer",
                "password": "ResViewerPassword123",
                "role": "viewer"
            }))
            .unwrap(),
        ))
        .unwrap();
    let create_vi_res = app.clone().oneshot(create_vi_req).await.unwrap();
    assert_eq!(create_vi_res.status(), StatusCode::CREATED);

    // 3. List resources
    let list_req = Request::builder()
        .uri("/api/v1/resources")
        .header(header::COOKIE, admin_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let list_res = app.clone().oneshot(list_req).await.unwrap();
    assert_eq!(list_res.status(), StatusCode::OK);

    let body = list_res.into_body().collect().await.unwrap().to_bytes();
    let resources: Vec<Resource> = serde_json::from_slice(&body).unwrap();
    assert_eq!(resources.len(), 8);
    let names: Vec<&str> = resources.iter().map(|r| r.name.as_str()).collect();
    assert!(names.contains(&"demo-api.service"));
    assert!(names.contains(&"demo-worker.service"));
    assert!(names.contains(&"demo-db"));
    assert!(names.contains(&"media-stack"));
    assert!(names.contains(&"manga-worker"));
    assert!(names.contains(&"db"));

    // 4. Get resource detail
    let detail_req = Request::builder()
        .uri("/api/v1/resources/systemd:demo-api.service")
        .header(header::COOKIE, admin_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let detail_res = app.clone().oneshot(detail_req).await.unwrap();
    assert_eq!(detail_res.status(), StatusCode::OK);

    // 5. Get resource logs (systemd and compose service)
    let logs_req = Request::builder()
        .uri("/api/v1/resources/systemd:demo-api.service/logs?tail=10")
        .header(header::COOKIE, admin_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let logs_res = app.clone().oneshot(logs_req).await.unwrap();
    assert_eq!(logs_res.status(), StatusCode::OK);

    let compose_logs_req = Request::builder()
        .uri("/api/v1/resources/compose_service:media-stack:manga-worker/logs?tail=10")
        .header(header::COOKIE, admin_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let compose_logs_res = app.clone().oneshot(compose_logs_req).await.unwrap();
    assert_eq!(compose_logs_res.status(), StatusCode::OK);
    let compose_logs_body = compose_logs_res
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let compose_logs: Vec<serde_json::Value> = serde_json::from_slice(&compose_logs_body).unwrap();
    assert!(!compose_logs.is_empty());
    assert!(compose_logs.iter().any(|l| l["line"]
        .as_str()
        .unwrap()
        .contains("[manga-worker|media-stack-manga-worker-1]")));

    // 6. Viewer login and try to execute action -> 403 Forbidden
    let vi_login_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ORIGIN, "http://localhost")
                .body(Body::from(
                    serde_json::to_vec(&serde_json::json!({
                        "username": "res_viewer",
                        "password": "ResViewerPassword123"
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(vi_login_res.status(), StatusCode::OK);
    let vi_cookie = vi_login_res
        .headers()
        .get(header::SET_COOKIE)
        .cloned()
        .unwrap();

    let vi_act_req = Request::builder()
        .method("POST")
        .uri("/api/v1/resources/systemd:demo-api.service/actions")
        .header(header::COOKIE, vi_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "action": "restart"
            }))
            .unwrap(),
        ))
        .unwrap();
    let vi_act_res = app.clone().oneshot(vi_act_req).await.unwrap();
    assert_eq!(vi_act_res.status(), StatusCode::FORBIDDEN);

    // 7. Admin executes action -> 202 Accepted + job_id
    let act_req = Request::builder()
        .method("POST")
        .uri("/api/v1/resources/systemd:demo-api.service/actions")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "action": "restart"
            }))
            .unwrap(),
        ))
        .unwrap();
    let act_res = app.clone().oneshot(act_req).await.unwrap();
    assert_eq!(act_res.status(), StatusCode::ACCEPTED);

    let body = act_res.into_body().collect().await.unwrap().to_bytes();
    let act_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let job_id = act_json["job_id"].as_str().unwrap();

    // 7b. Attempt immediate concurrent action on the SAME resource while job is running -> 409 Conflict
    let concurrent_req = Request::builder()
        .method("POST")
        .uri("/api/v1/resources/systemd:demo-api.service/actions")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "action": "restart"
            }))
            .unwrap(),
        ))
        .unwrap();
    let concurrent_res = app.clone().oneshot(concurrent_req).await.unwrap();
    assert_eq!(concurrent_res.status(), StatusCode::CONFLICT);

    // 8. Wait for job to execute and verify job details
    tokio::time::sleep(tokio::time::Duration::from_millis(600)).await;

    let job_req = Request::builder()
        .uri(format!("/api/v1/jobs/{job_id}"))
        .header(header::COOKIE, admin_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let job_res = app.clone().oneshot(job_req).await.unwrap();
    assert_eq!(job_res.status(), StatusCode::OK);

    let body = job_res.into_body().collect().await.unwrap().to_bytes();
    let job_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(job_json["job"]["status"], "succeeded");
    assert!(!job_json["events"].as_array().unwrap().is_empty());

    // 8b. Unmanaged compose service action -> 403 Forbidden (SPEC §9.3 & 不変条件 3)
    let unmanaged_req = Request::builder()
        .method("POST")
        .uri("/api/v1/resources/compose_service:media-stack:db/actions")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "action": "restart"
            }))
            .unwrap(),
        ))
        .unwrap();
    let unmanaged_res = app.clone().oneshot(unmanaged_req).await.unwrap();
    assert_eq!(unmanaged_res.status(), StatusCode::FORBIDDEN);

    // 8c. Managed compose service action -> 202 Accepted
    let managed_req = Request::builder()
        .method("POST")
        .uri("/api/v1/resources/compose_service:media-stack:manga-worker/actions")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "action": "restart"
            }))
            .unwrap(),
        ))
        .unwrap();
    let managed_res = app.clone().oneshot(managed_req).await.unwrap();
    assert_eq!(managed_res.status(), StatusCode::ACCEPTED);

    // 9. Verify audit log entry for resource.restart
    let audits = AuditRepo::list(&pool).await.unwrap();
    assert!(audits
        .iter()
        .any(|a| a.action == "resource.restart" && a.result == AuditResult::Success));
}

#[tokio::test]
async fn test_plugin_api_and_rbac_and_ui_serving() {
    let tmp_dir = tempfile::tempdir().unwrap();
    let plugins_dir = tmp_dir.path().join("plugins");
    let run_dir = tmp_dir.path().join("run");
    std::fs::create_dir_all(&plugins_dir).unwrap();
    std::fs::create_dir_all(&run_dir).unwrap();

    // Create hello plugin structure
    let hello_dir = plugins_dir.join("mop.hello").join("0.1.0");
    let ui_dir = hello_dir.join("ui");
    std::fs::create_dir_all(&ui_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for dir in [
            &plugins_dir,
            &plugins_dir.join("mop.hello"),
            &hello_dir,
            &ui_dir,
        ] {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    let manifest_toml = r#"
id = "mop.hello"
name = "Hello Plugin"
version = "0.1.0"
api_version = "1"

[ui]
entry = "ui/index.js"
element = "mop-plugin-hello"

[capabilities]
jobs = ["hello.ping"]
"#;
    let manifest_path = hello_dir.join("plugin.toml");
    std::fs::write(&manifest_path, manifest_toml).unwrap();
    std::fs::write(ui_dir.join("index.js"), "console.log('hello');").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&manifest_path, std::fs::Permissions::from_mode(0o644)).unwrap();
    }

    let mut config = Config::default();
    config.plugins.dir = plugins_dir;
    config.plugins.run_dir = run_dir;

    let (app, _pool, _tmp) = setup_custom_app(config).await;

    // 1. Initial setup admin
    let setup_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/register")
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "admin",
                "password": "Password12345!"
            }))
            .unwrap(),
        ))
        .unwrap();
    let setup_res = app.clone().oneshot(setup_req).await.unwrap();
    assert_eq!(setup_res.status(), StatusCode::CREATED);
    let admin_cookie = setup_res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // 2. Create viewer user
    let create_viewer_req = Request::builder()
        .method("POST")
        .uri("/api/v1/users")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "viewer",
                "password": "Password12345!",
                "role": "viewer"
            }))
            .unwrap(),
        ))
        .unwrap();
    let create_viewer_res = app.clone().oneshot(create_viewer_req).await.unwrap();
    assert_eq!(create_viewer_res.status(), StatusCode::CREATED);

    // Login as viewer
    let viewer_login_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/login")
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "viewer",
                "password": "Password12345!"
            }))
            .unwrap(),
        ))
        .unwrap();
    let viewer_login_res = app.clone().oneshot(viewer_login_req).await.unwrap();
    assert_eq!(viewer_login_res.status(), StatusCode::OK);
    let viewer_cookie = viewer_login_res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // Ensure discovery completed before listing (boot scan runs asynchronously).
    let refresh_req = Request::builder()
        .method("POST")
        .uri("/api/v1/plugins/refresh")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .body(Body::empty())
        .unwrap();
    let refresh_res = app.clone().oneshot(refresh_req).await.unwrap();
    assert_eq!(refresh_res.status(), StatusCode::OK);

    // 3. GET /api/v1/plugins (Viewer can list plugins)
    let list_req = Request::builder()
        .uri("/api/v1/plugins")
        .header(header::COOKIE, viewer_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let list_res = app.clone().oneshot(list_req).await.unwrap();
    assert_eq!(list_res.status(), StatusCode::OK);
    let body = list_res.into_body().collect().await.unwrap().to_bytes();
    let plugins_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(plugins_json.as_array().unwrap().len(), 1);
    assert_eq!(plugins_json[0]["id"], "mop.hello");

    // 4. PUT /api/v1/plugins/{id}/settings (Admin only, viewer gets 403)
    let viewer_settings_req = Request::builder()
        .method("PUT")
        .uri("/api/v1/plugins/mop.hello/settings")
        .header(header::COOKIE, viewer_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "settings": { "greeting": "Bonjour" }
            }))
            .unwrap(),
        ))
        .unwrap();
    let viewer_settings_res = app.clone().oneshot(viewer_settings_req).await.unwrap();
    assert_eq!(viewer_settings_res.status(), StatusCode::FORBIDDEN);

    let admin_settings_req = Request::builder()
        .method("PUT")
        .uri("/api/v1/plugins/mop.hello/settings")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "settings": { "greeting": "Bonjour" }
            }))
            .unwrap(),
        ))
        .unwrap();
    let admin_settings_res = app.clone().oneshot(admin_settings_req).await.unwrap();
    assert_eq!(admin_settings_res.status(), StatusCode::OK);

    // 5. GET /api/v1/plugins/{id}/settings/diff
    let diff_req = Request::builder()
        .uri("/api/v1/plugins/mop.hello/settings/diff")
        .header(header::COOKIE, admin_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let diff_res = app.clone().oneshot(diff_req).await.unwrap();
    assert_eq!(diff_res.status(), StatusCode::OK);
    let diff_body = diff_res.into_body().collect().await.unwrap().to_bytes();
    let diff_json: serde_json::Value = serde_json::from_slice(&diff_body).unwrap();
    assert_eq!(diff_json["items"].as_array().unwrap().len(), 1);
    assert_eq!(diff_json["items"][0]["key"], "greeting");
    assert_eq!(
        diff_json["items"][0]["applied_value"],
        serde_json::Value::Null
    );
    assert_eq!(diff_json["items"][0]["draft_value"], "Bonjour");
    assert_eq!(diff_json["items"][0]["change_type"], "added");

    // 6. POST /api/v1/plugins/{id}/settings/apply
    let apply_req = Request::builder()
        .method("POST")
        .uri("/api/v1/plugins/mop.hello/settings/apply")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .body(Body::empty())
        .unwrap();
    let apply_res = app.clone().oneshot(apply_req).await.unwrap();
    assert_eq!(apply_res.status(), StatusCode::OK);

    // Verify diff after apply has empty items because all drafts have been applied
    let diff_after_req = Request::builder()
        .uri("/api/v1/plugins/mop.hello/settings/diff")
        .header(header::COOKIE, admin_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let diff_after_res = app.clone().oneshot(diff_after_req).await.unwrap();
    assert_eq!(diff_after_res.status(), StatusCode::OK);
    let diff_after_body = diff_after_res
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let diff_after_json: serde_json::Value = serde_json::from_slice(&diff_after_body).unwrap();
    assert_eq!(diff_after_json["items"].as_array().unwrap().len(), 0);

    // Now save a modified draft setting and verify modified change_type with applied_value and draft_value
    let modify_req = Request::builder()
        .method("PUT")
        .uri("/api/v1/plugins/mop.hello/settings")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "settings": { "greeting": "Hello Revised" }
            }))
            .unwrap(),
        ))
        .unwrap();
    let modify_res = app.clone().oneshot(modify_req).await.unwrap();
    assert_eq!(modify_res.status(), StatusCode::OK);

    let diff_mod_req = Request::builder()
        .uri("/api/v1/plugins/mop.hello/settings/diff")
        .header(header::COOKIE, admin_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let diff_mod_res = app.clone().oneshot(diff_mod_req).await.unwrap();
    assert_eq!(diff_mod_res.status(), StatusCode::OK);
    let diff_mod_body = diff_mod_res.into_body().collect().await.unwrap().to_bytes();
    let diff_mod_json: serde_json::Value = serde_json::from_slice(&diff_mod_body).unwrap();
    assert_eq!(diff_mod_json["items"].as_array().unwrap().len(), 1);
    assert_eq!(diff_mod_json["items"][0]["key"], "greeting");
    assert_eq!(diff_mod_json["items"][0]["applied_value"], "Bonjour");
    assert_eq!(diff_mod_json["items"][0]["draft_value"], "Hello Revised");
    assert_eq!(diff_mod_json["items"][0]["change_type"], "modified");

    // Verify /api/v1/plugins/refresh (Admin only, viewer forbidden)
    let viewer_refresh_req = Request::builder()
        .method("POST")
        .uri("/api/v1/plugins/refresh")
        .header(header::COOKIE, viewer_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .body(Body::empty())
        .unwrap();
    let viewer_refresh_res = app.clone().oneshot(viewer_refresh_req).await.unwrap();
    assert_eq!(viewer_refresh_res.status(), StatusCode::FORBIDDEN);

    let admin_refresh_req = Request::builder()
        .method("POST")
        .uri("/api/v1/plugins/refresh")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .body(Body::empty())
        .unwrap();
    let admin_refresh_res = app.clone().oneshot(admin_refresh_req).await.unwrap();
    assert_eq!(admin_refresh_res.status(), StatusCode::OK);

    // 7. POST /api/v1/plugins/{id}/rpc (RBAC check for job.submit)
    let viewer_rpc_req = Request::builder()
        .method("POST")
        .uri("/api/v1/plugins/mop.hello/rpc")
        .header(header::COOKIE, viewer_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "jsonrpc": "2.0",
                "method": "job.submit",
                "params": { "job_type": "hello.ping" },
                "id": 1
            }))
            .unwrap(),
        ))
        .unwrap();
    let viewer_rpc_res = app.clone().oneshot(viewer_rpc_req).await.unwrap();
    assert_eq!(viewer_rpc_res.status(), StatusCode::FORBIDDEN);

    // Grant capability 'jobs': 'hello.ping' for mop.hello
    let perms_repo = PluginPermissionsRepo::new(_pool.clone());
    perms_repo
        .grant_permission("mop.hello", "jobs", "hello.ping", "admin")
        .await
        .unwrap();

    // Condition 1: job_type other than hello.ping is rejected with 403 (CAPABILITY_REQUIRED)
    let evil_rpc_req = Request::builder()
        .method("POST")
        .uri("/api/v1/plugins/mop.hello/rpc")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "jsonrpc": "2.0",
                "method": "job.submit",
                "params": { "job_type": "evil.hack" },
                "id": 2
            }))
            .unwrap(),
        ))
        .unwrap();
    let evil_rpc_res = app.clone().oneshot(evil_rpc_req).await.unwrap();
    assert_eq!(evil_rpc_res.status(), StatusCode::FORBIDDEN);
    let evil_body = evil_rpc_res.into_body().collect().await.unwrap().to_bytes();
    let evil_json: serde_json::Value = serde_json::from_slice(&evil_body).unwrap();
    assert!(evil_json["error"]["message"]
        .as_str()
        .unwrap()
        .contains("CAPABILITY_REQUIRED"));

    // Missing job_type returns 400 BAD_REQUEST
    let missing_kind_req = Request::builder()
        .method("POST")
        .uri("/api/v1/plugins/mop.hello/rpc")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "jsonrpc": "2.0",
                "method": "job.submit",
                "params": {},
                "id": 25
            }))
            .unwrap(),
        ))
        .unwrap();
    let missing_kind_res = app.clone().oneshot(missing_kind_req).await.unwrap();
    assert_eq!(missing_kind_res.status(), StatusCode::BAD_REQUEST);
    let missing_body = missing_kind_res
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let missing_json: serde_json::Value = serde_json::from_slice(&missing_body).unwrap();
    assert!(missing_json["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Missing 'job_type'"));

    // Condition 2: allowed job_type "hello.ping" submitted, but process is not running.
    // Job must be failed immediately and NOT left orphaned in Queued state.
    let valid_job_req = Request::builder()
        .method("POST")
        .uri("/api/v1/plugins/mop.hello/rpc")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "jsonrpc": "2.0",
                "method": "job.submit",
                "params": { "job_type": "hello.ping" },
                "id": 3
            }))
            .unwrap(),
        ))
        .unwrap();
    let valid_job_res = app.clone().oneshot(valid_job_req).await.unwrap();
    assert_eq!(valid_job_res.status(), StatusCode::OK);
    let valid_job_body = valid_job_res
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let valid_job_json: serde_json::Value = serde_json::from_slice(&valid_job_body).unwrap();
    assert!(valid_job_json["error"]["message"]
        .as_str()
        .unwrap()
        .contains("process is not running"));

    // Verify job in JobService was marked as failed (no queued orphan)
    let list_jobs_req = Request::builder()
        .uri("/api/v1/jobs")
        .header(header::COOKIE, admin_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let list_jobs_res = app.clone().oneshot(list_jobs_req).await.unwrap();
    let list_jobs_body = list_jobs_res
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let list_jobs_json: serde_json::Value = serde_json::from_slice(&list_jobs_body).unwrap();
    let job_item = list_jobs_json
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["kind"] == "hello.ping")
        .unwrap();
    assert_eq!(job_item["status"], "failed");

    // 8. GET /api/v1/plugins/{id}/ui/index.js (Static asset serving)
    let ui_req = Request::builder()
        .uri("/api/v1/plugins/mop.hello/ui/index.js")
        .header(header::COOKIE, viewer_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let ui_res = app.clone().oneshot(ui_req).await.unwrap();
    assert_eq!(ui_res.status(), StatusCode::OK);
    let content_type = ui_res
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(content_type.contains("javascript"));

    // 9. Path traversal protection: GET /api/v1/plugins/{id}/ui/../plugin.toml -> 403 Forbidden
    let traversal_req = Request::builder()
        .uri("/api/v1/plugins/mop.hello/ui/..%2Fplugin.toml")
        .header(header::COOKIE, viewer_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let traversal_res = app.clone().oneshot(traversal_req).await.unwrap();
    assert_eq!(traversal_res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_plugin_settings_apply_validation_blocks_promotion() {
    let tmp_dir = tempfile::tempdir().unwrap();
    let plugins_dir = tmp_dir.path().join("plugins");
    let run_dir = tmp_dir.path().join("run");
    let plugin_sockets_dir = run_dir.join("plugins");
    std::fs::create_dir_all(&plugins_dir).unwrap();
    std::fs::create_dir_all(&plugin_sockets_dir).unwrap();

    let plugin_dir = plugins_dir.join("mop.valtest").join("0.1.0");
    std::fs::create_dir_all(&plugin_dir).unwrap();

    let manifest_toml = r#"
id = "mop.valtest"
name = "Validation Test Plugin"
version = "0.1.0"
api_version = "1"
"#;
    std::fs::write(plugin_dir.join("plugin.toml"), manifest_toml).unwrap();

    let mut config = Config::default();
    config.plugins.dir = plugins_dir;
    config.plugins.run_dir = run_dir.clone();

    let (app, _pool, _tmp) = setup_custom_app(config).await;

    // 1. Setup admin user
    let setup_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/register")
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "admin",
                "password": "Password12345!"
            }))
            .unwrap(),
        ))
        .unwrap();
    let setup_res = app.clone().oneshot(setup_req).await.unwrap();
    assert_eq!(setup_res.status(), StatusCode::CREATED);
    let admin_cookie = setup_res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // 2. Scan plugin
    let refresh_req = Request::builder()
        .method("POST")
        .uri("/api/v1/plugins/refresh")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .body(Body::empty())
        .unwrap();
    let refresh_res = app.clone().oneshot(refresh_req).await.unwrap();
    assert_eq!(refresh_res.status(), StatusCode::OK);

    // 3. Save draft setting
    let save_req = Request::builder()
        .method("PUT")
        .uri("/api/v1/plugins/mop.valtest/settings")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "settings": { "port": 99999 }
            }))
            .unwrap(),
        ))
        .unwrap();
    let save_res = app.clone().oneshot(save_req).await.unwrap();
    assert_eq!(save_res.status(), StatusCode::OK);

    // 4. Mock Unix socket for mop.valtest that returns valid: false for config.validate
    let socket_path = plugin_sockets_dir.join("mop.valtest.sock");
    let listener = tokio::net::UnixListener::bind(&socket_path).unwrap();

    let server_task = tokio::spawn(async move {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        if let Ok((stream, _)) = listener.accept().await {
            let (reader, mut writer) = stream.into_split();
            let mut lines = BufReader::new(reader).lines();
            if let Ok(Some(line)) = lines.next_line().await {
                let rpc_req: serde_json::Value = serde_json::from_str(&line).unwrap();
                if rpc_req["method"] == "config.validate" {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": rpc_req["id"],
                        "result": {
                            "valid": false,
                            "message": "Port 99999 is out of allowed range"
                        }
                    });
                    let resp_str = format!("{}\n", resp);
                    let _ = writer.write_all(resp_str.as_bytes()).await;
                    let _ = writer.flush().await;
                }
            }
        }
    });

    // 5. Attempt apply: must be rejected with 400 Bad Request
    let apply_req = Request::builder()
        .method("POST")
        .uri("/api/v1/plugins/mop.valtest/settings/apply")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .body(Body::empty())
        .unwrap();
    let apply_res = app.clone().oneshot(apply_req).await.unwrap();
    assert_eq!(apply_res.status(), StatusCode::BAD_REQUEST);

    let _ = server_task.await;

    // 6. Verify that draft was NOT promoted
    let diff_req = Request::builder()
        .uri("/api/v1/plugins/mop.valtest/settings/diff")
        .header(header::COOKIE, admin_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let diff_res = app.clone().oneshot(diff_req).await.unwrap();
    assert_eq!(diff_res.status(), StatusCode::OK);
    let diff_body = diff_res.into_body().collect().await.unwrap().to_bytes();
    let diff_json: serde_json::Value = serde_json::from_slice(&diff_body).unwrap();
    assert_eq!(
        diff_json["items"][0]["applied_value"],
        serde_json::Value::Null
    );
    assert_eq!(diff_json["items"][0]["draft_value"], 99999);
    assert_eq!(diff_json["items"][0]["change_type"], "added");
}

#[tokio::test]
async fn test_backup_api_rbac_and_execution() {
    let dir = tempfile::tempdir().unwrap();
    let backup_dir = dir.path().join("backups");
    std::fs::create_dir_all(&backup_dir).unwrap();

    let mut config = Config::default();
    config.backup.dir = backup_dir.clone();
    let (app, _pool, _tmp) = setup_custom_app(config).await;

    // 1. Unauthenticated request -> 401
    let list_req = Request::builder()
        .uri("/api/v1/backups")
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(list_req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // 2. Setup admin
    let setup_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/register")
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "admin",
                "password": "Password12345!"
            }))
            .unwrap(),
        ))
        .unwrap();
    let setup_res = app.clone().oneshot(setup_req).await.unwrap();
    assert_eq!(setup_res.status(), StatusCode::CREATED);
    let admin_cookie = setup_res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // 3. Create viewer user
    let create_viewer_req = Request::builder()
        .method("POST")
        .uri("/api/v1/users")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "viewer",
                "password": "Password12345!",
                "role": "viewer"
            }))
            .unwrap(),
        ))
        .unwrap();
    let create_viewer_res = app.clone().oneshot(create_viewer_req).await.unwrap();
    assert_eq!(create_viewer_res.status(), StatusCode::CREATED);

    // Login as viewer
    let viewer_login_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/login")
        .header(header::ORIGIN, "http://localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "username": "viewer",
                "password": "Password12345!"
            }))
            .unwrap(),
        ))
        .unwrap();
    let viewer_login_res = app.clone().oneshot(viewer_login_req).await.unwrap();
    assert_eq!(viewer_login_res.status(), StatusCode::OK);
    let viewer_cookie = viewer_login_res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // 4. Viewer cannot list or create backups -> 403 Forbidden
    let viewer_list_req = Request::builder()
        .uri("/api/v1/backups")
        .header(header::COOKIE, viewer_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(viewer_list_req).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let viewer_create_req = Request::builder()
        .method("POST")
        .uri("/api/v1/backup")
        .header(header::COOKIE, viewer_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(viewer_create_req).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // 5. Admin can list backups -> 200 OK (initially empty)
    let admin_list_req = Request::builder()
        .uri("/api/v1/backups")
        .header(header::COOKIE, admin_cookie.clone())
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(admin_list_req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let list_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(list_json["backups"].as_array().unwrap().len(), 0);

    // 6. Admin triggers backup -> 202 Accepted
    let admin_create_req = Request::builder()
        .method("POST")
        .uri("/api/v1/backup")
        .header(header::COOKIE, admin_cookie.clone())
        .header(header::ORIGIN, "http://localhost")
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(admin_create_req).await.unwrap();
    assert_eq!(res.status(), StatusCode::ACCEPTED);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let create_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let job_id = create_json["job_id"].as_str().unwrap().to_string();
    assert!(!job_id.is_empty());

    // Poll until background backup task finishes and archive appears in list
    let mut backups = Vec::new();
    for _ in 0..50 {
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        let admin_list_req2 = Request::builder()
            .uri("/api/v1/backups")
            .header(header::COOKIE, admin_cookie.clone())
            .body(Body::empty())
            .unwrap();
        let res2 = app.clone().oneshot(admin_list_req2).await.unwrap();
        assert_eq!(res2.status(), StatusCode::OK);
        let body2 = res2.into_body().collect().await.unwrap().to_bytes();
        let list_json2: serde_json::Value = serde_json::from_slice(&body2).unwrap();
        let b = list_json2["backups"].as_array().unwrap().clone();
        if !b.is_empty() {
            backups = b;
            break;
        }
    }
    assert_eq!(backups.len(), 1);
    assert!(backups[0]["filename"]
        .as_str()
        .unwrap()
        .starts_with("mop-backup-"));
    assert!(backups[0]["filename"]
        .as_str()
        .unwrap()
        .ends_with(".tar.zst"));
}

#[tokio::test]
async fn test_job_history_delete_rbac_protections_and_audit() {
    let (app, pool, _tmp) = setup_test_app().await;
    let admin_cookie = register_first_admin_cookie(&app, "job_admin").await;
    let operator_cookie =
        create_user_and_login_cookie(&app, &admin_cookie, "job_operator", "operator").await;
    let viewer_cookie =
        create_user_and_login_cookie(&app, &admin_cookie, "job_viewer", "viewer").await;

    insert_job_for_test(&pool, "job-ok", "succeeded").await;
    insert_job_event_for_test(&pool, "job-ok").await;
    insert_job_for_test(&pool, "job-outbox", "succeeded").await;
    sqlx::query(
        "INSERT INTO notification_outbox (id, job_id, created_at)
         VALUES (?, ?, ?)",
    )
    .bind("outbox-1")
    .bind("job-outbox")
    .bind("2026-01-01T00:00:00Z")
    .execute(&pool)
    .await
    .unwrap();
    insert_job_for_test(&pool, "job-queued", "queued").await;
    insert_job_for_test(&pool, "job-running", "running").await;
    insert_job_for_test(&pool, "job-canceled", "canceled").await;
    insert_job_event_for_test(&pool, "job-canceled").await;

    // Unauthenticated and non-admin callers cannot delete history.
    let (status, _) = api_call(&app, "DELETE", "/api/v1/jobs/job-ok", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = api_call(
        &app,
        "DELETE",
        "/api/v1/jobs/job-ok",
        Some(&viewer_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = api_call(
        &app,
        "DELETE",
        "/api/v1/jobs/job-ok",
        Some(&operator_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = api_call(&app, "DELETE", "/api/v1/jobs", Some(&viewer_cookie), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = api_call(&app, "DELETE", "/api/v1/jobs", Some(&operator_cookie), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Active jobs and jobs with pending notifications are protected.
    let (status, body) = api_call(
        &app,
        "DELETE",
        "/api/v1/jobs/job-queued",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
    let (status, body) = api_call(
        &app,
        "DELETE",
        "/api/v1/jobs/job-running",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
    let (status, body) = api_call(
        &app,
        "DELETE",
        "/api/v1/jobs/job-outbox",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");

    // Individual terminal deletion removes job_events and the job, then audits it.
    let (status, body) = api_call(
        &app,
        "DELETE",
        "/api/v1/jobs/job-ok",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "body: {body}");
    assert_eq!(count_jobs_for_test(&pool, "job-ok").await, 0);
    assert_eq!(count_job_events_for_test(&pool, "job-ok").await, 0);

    let audits = AuditRepo::list(&pool).await.unwrap();
    assert!(audits.iter().any(|a| {
        a.action == "job.delete"
            && a.resource_id.as_deref() == Some("job-ok")
            && a.result == AuditResult::Success
    }));

    // Bulk deletion removes delivered terminal jobs only and reports skips.
    let (status, body) = api_call(&app, "DELETE", "/api/v1/jobs", Some(&admin_cookie), None).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["deleted"], 1);
    assert_eq!(body["skipped"], 3);
    assert_eq!(count_jobs_for_test(&pool, "job-canceled").await, 0);
    assert_eq!(count_job_events_for_test(&pool, "job-canceled").await, 0);
    assert_eq!(count_jobs_for_test(&pool, "job-outbox").await, 1);
    assert_eq!(count_jobs_for_test(&pool, "job-queued").await, 1);
    assert_eq!(count_jobs_for_test(&pool, "job-running").await, 1);

    let audits = AuditRepo::list(&pool).await.unwrap();
    assert!(audits.iter().any(|a| {
        a.action == "job.delete_history"
            && a.resource_kind.as_deref() == Some("job")
            && a.result == AuditResult::Success
    }));
    assert!(audits.iter().any(|a| a.action == "job.delete"));
}

#[tokio::test]
async fn test_allowlist_candidate_apis_are_admin_only_and_metadata_only() {
    let mut config = Config::default();
    config.resources.systemd.units = vec!["demo-api.service".to_string()];
    config.resources.docker.containers = vec!["demo-db".to_string()];
    let (app, _pool, _tmp) = setup_custom_app(config).await;

    let admin_cookie = register_first_admin_cookie(&app, "cand_admin").await;
    let operator_cookie =
        create_user_and_login_cookie(&app, &admin_cookie, "cand_operator", "operator").await;
    let viewer_cookie =
        create_user_and_login_cookie(&app, &admin_cookie, "cand_viewer", "viewer").await;

    for uri in [
        "/api/v1/config/candidates/systemd",
        "/api/v1/config/candidates/docker",
    ] {
        let (status, _) = api_call(&app, "GET", uri, None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "uri: {uri}");
        let (status, _) = api_call(&app, "GET", uri, Some(&viewer_cookie), None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "uri: {uri}");
        let (status, _) = api_call(&app, "GET", uri, Some(&operator_cookie), None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "uri: {uri}");
    }

    let (status, systemd) = api_call(
        &app,
        "GET",
        "/api/v1/config/candidates/systemd",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let systemd = systemd.as_array().unwrap();
    let demo_api = systemd
        .iter()
        .find(|c| c["name"] == "demo-api.service")
        .expect("demo-api candidate present");
    assert_eq!(demo_api["allowlisted"], true);
    assert_eq!(demo_api["description"], "Demo API");
    assert_eq!(demo_api["active_state"], "active");
    let mop_unit = systemd
        .iter()
        .find(|c| c["name"] == "mop.service")
        .expect("mop candidate present");
    assert_eq!(mop_unit["allowlisted"], false);
    assert!(systemd.iter().any(|c| c["name"] == "postgresql.service"));

    let (status, docker) = api_call(
        &app,
        "GET",
        "/api/v1/config/candidates/docker",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let docker = docker.as_array().unwrap();
    let demo_db = docker
        .iter()
        .find(|c| c["name"] == "demo-db")
        .expect("demo-db candidate present");
    assert_eq!(demo_db["allowlisted"], true);
    assert_eq!(demo_db["image"], "postgres:16");
    let postgres = docker
        .iter()
        .find(|c| c["name"] == "postgres")
        .expect("postgres candidate present");
    assert_eq!(postgres["allowlisted"], false);
    assert_eq!(postgres["state"], "exited");

    // Candidate discovery must not register resources or expose logs/actions.
    let (status, resources) =
        api_call(&app, "GET", "/api/v1/resources", Some(&viewer_cookie), None).await;
    assert_eq!(status, StatusCode::OK);
    let resource_ids: Vec<&str> = resources
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["id"].as_str())
        .collect();
    assert!(!resource_ids.contains(&"systemd:mop.service"));
    assert!(!resource_ids.contains(&"systemd:postgresql.service"));
    assert!(!resource_ids.contains(&"docker:postgres"));
    assert!(!resource_ids.contains(&"docker:app-backup"));
}

const API_BACKEND_PY: &str = r#"#!/usr/bin/env python3
import os, socket, json, sys

sock_path = os.environ.get("MOP_PLUGIN_SOCKET", "")
if not sock_path:
    sys.exit(1)
plugin_id = os.environ.get("MOP_PLUGIN_ID", "")

if os.path.exists(sock_path):
    try:
        os.remove(sock_path)
    except Exception:
        pass

def respond(f, req, result=None, error=None):
    res = {"jsonrpc": "2.0", "id": req.get("id")}
    if error is not None:
        res["error"] = error
    else:
        res["result"] = result
    f.write((json.dumps(res) + "\n").encode("utf-8"))
    f.flush()

s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.bind(sock_path)
s.listen(16)

while True:
    conn, _ = s.accept()
    try:
        f = conn.makefile("rwb", buffering=0)
        line = f.readline()
        if not line:
            conn.close()
            continue
        req = json.loads(line.decode("utf-8").strip())
        method = req.get("method", "")
        if method == "initialize":
            respond(f, req, {"status": "ok"})
        elif method == "status":
            if plugin_id == "mop.video":
                respond(f, req, error={"code": -32601, "message": "Unknown method 'status'"})
            else:
                respond(f, req, {
                    "watching": False, "watched_dirs": 0, "last_event_at": None,
                    "files_processed": 0,
                    "started_at": "2026-09-07T00:00:00+00:00", "error": None,
                })
        elif method == "config.validate":
            respond(f, req, {"valid": True})
        elif method == "config.apply":
            if plugin_id == "mop.video":
                respond(f, req, error={"code": -32602, "message": "Layout validation failed: overlap"})
            else:
                respond(f, req, {"status": "ok"})
        elif method == "shutdown":
            try:
                respond(f, req, {"status": "ok"})
            except Exception:
                pass
            conn.close()
            sys.exit(0)
        else:
            respond(f, req, {"status": "ok"})
        conn.close()
    except Exception:
        try:
            conn.close()
        except Exception:
            pass
"#;

fn api_request(
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    json_body: Option<serde_json::Value>,
) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::ORIGIN, "http://localhost");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    if json_body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    let body = match json_body {
        Some(v) => Body::from(serde_json::to_vec(&v).unwrap()),
        None => Body::empty(),
    };
    builder.body(body).unwrap()
}

async fn api_body(res: axum::response::Response) -> serde_json::Value {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

async fn api_call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    json_body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let res = app
        .clone()
        .oneshot(api_request(method, uri, cookie, json_body))
        .await
        .unwrap();
    let status = res.status();
    let body = if status == StatusCode::NO_CONTENT {
        serde_json::Value::Null
    } else {
        api_body(res).await
    };
    (status, body)
}

async fn register_first_admin_cookie(app: &axum::Router, username: &str) -> String {
    let res = app
        .clone()
        .oneshot(api_request(
            "POST",
            "/api/v1/auth/register",
            None,
            Some(serde_json::json!({
                "username": username,
                "password": "Password12345!",
            })),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    res.headers()
        .get(header::SET_COOKIE)
        .expect("session cookie set")
        .to_str()
        .unwrap()
        .to_string()
}

async fn create_user_and_login_cookie(
    app: &axum::Router,
    admin_cookie: &str,
    username: &str,
    role: &str,
) -> String {
    let (status, body) = api_call(
        app,
        "POST",
        "/api/v1/users",
        Some(admin_cookie),
        Some(serde_json::json!({
            "username": username,
            "password": "Password12345!",
            "role": role,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");

    let res = app
        .clone()
        .oneshot(api_request(
            "POST",
            "/api/v1/auth/login",
            None,
            Some(serde_json::json!({
                "username": username,
                "password": "Password12345!",
            })),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    res.headers()
        .get(header::SET_COOKIE)
        .expect("session cookie set")
        .to_str()
        .unwrap()
        .to_string()
}

async fn insert_job_for_test(pool: &sqlx::SqlitePool, id: &str, status: &str) {
    insert_plugin_job_for_test(pool, id, None, status).await;
}

async fn insert_plugin_job_for_test(
    pool: &sqlx::SqlitePool,
    id: &str,
    plugin_id: Option<&str>,
    status: &str,
) {
    sqlx::query(
        "INSERT INTO jobs (id, kind, plugin_id, status, params_json, created_by, created_at, started_at, finished_at, error)
         VALUES (?, ?, ?, ?, '{}', 'admin', ?, NULL, ?, NULL)",
    )
    .bind(id)
    .bind("test.job")
    .bind(plugin_id)
    .bind(status)
    .bind("2026-01-01T00:00:00Z")
    .bind(if matches!(status, "succeeded" | "failed" | "canceled") {
        Some("2026-01-01T00:01:00Z")
    } else {
        None
    })
    .execute(pool)
    .await
    .unwrap();
}

async fn insert_job_event_for_test(pool: &sqlx::SqlitePool, job_id: &str) {
    sqlx::query(
        "INSERT INTO job_events (job_id, seq, ts, level, message, data_json)
         VALUES (?, 1, ?, 'info', 'done', NULL)",
    )
    .bind(job_id)
    .bind("2026-01-01T00:01:00Z")
    .execute(pool)
    .await
    .unwrap();
}

async fn count_jobs_for_test(pool: &sqlx::SqlitePool, id: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn count_job_events_for_test(pool: &sqlx::SqlitePool, job_id: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM job_events WHERE job_id = ?")
        .bind(job_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

fn write_api_plugin(plugins_dir: &std::path::Path, id: &str, jobs: &[&str]) {
    let plugin_dir = plugins_dir.join(id);
    let dir = plugin_dir.join("1.0.0");
    std::fs::create_dir_all(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&plugin_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let jobs_list = jobs
        .iter()
        .map(|j| format!("\"{j}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let manifest_toml = format!(
        r#"
id = "{id}"
name = "{id}"
version = "1.0.0"
api_version = "1"

[backend]
exec = "backend.py"

[capabilities]
jobs = [{jobs_list}]
"#
    );
    let manifest_path = dir.join("plugin.toml");
    std::fs::write(&manifest_path, manifest_toml).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&manifest_path, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let script_path = dir.join("backend.py");
    std::fs::write(&script_path, API_BACKEND_PY).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755));
    }
}

/// Live end-to-end coverage for M7 host behaviour:
/// - first-party trusted plugins auto-approve and start on the first scan;
/// - GET /plugins exposes runtime_status (ok) and distinguishes `status
///   unsupported` from an unavailable state via runtime_status_error without
///   consuming the action rate limiter;
/// - the read-only `status` RPC is viewer-allowed but still rate limited;
/// - settings Apply promotes only when the live plugin accepts config.apply,
///   and a rejection rolls the DB back and reopens the draft.
#[tokio::test]
async fn test_live_plugin_autoapproval_status_and_safe_apply() {
    let tmp_dir = tempfile::tempdir().unwrap();
    let plugins_dir = tmp_dir.path().join("plugins");
    let run_dir = tmp_dir.path().join("run");
    std::fs::create_dir_all(&plugins_dir).unwrap();
    std::fs::create_dir_all(&run_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&plugins_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    write_api_plugin(&plugins_dir, "mop.manga", &["manga.convert"]);
    write_api_plugin(&plugins_dir, "mop.video", &["video.transcode"]);

    let mut config = Config::default();
    config.plugins.dir = plugins_dir;
    config.plugins.run_dir = run_dir;
    let (app, pool, _tmp) = setup_custom_app(config).await;

    // Register admin (capture the session cookie) and a viewer.
    let reg_req = api_request(
        "POST",
        "/api/v1/auth/register",
        None,
        Some(serde_json::json!({
            "username": "admin",
            "password": "Password12345!"
        })),
    );
    let reg_res = app.clone().oneshot(reg_req).await.unwrap();
    assert_eq!(reg_res.status(), StatusCode::CREATED);
    let admin_cookie = reg_res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    let create_viewer = api_request(
        "POST",
        "/api/v1/users",
        Some(&admin_cookie),
        Some(serde_json::json!({
            "username": "viewer",
            "password": "Password12345!",
            "role": "viewer"
        })),
    );
    let create_res = app.clone().oneshot(create_viewer).await.unwrap();
    assert_eq!(create_res.status(), StatusCode::CREATED);

    let login_req = api_request(
        "POST",
        "/api/v1/auth/login",
        None,
        Some(serde_json::json!({
            "username": "viewer",
            "password": "Password12345!"
        })),
    );
    let login_res = app.clone().oneshot(login_req).await.unwrap();
    assert_eq!(login_res.status(), StatusCode::OK);
    let viewer_cookie = login_res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // Refresh serializes with the boot scan and auto-approves both trusted
    // first-party plugins.
    let (refresh_status, _) = api_call(
        &app,
        "POST",
        "/api/v1/plugins/refresh",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(refresh_status, StatusCode::OK);

    // Poll until the live runtime_status probe is visible for mop.manga.
    let mut manga_runtime: Option<serde_json::Value> = None;
    let mut video_error: Option<String> = None;
    for _ in 0..50 {
        let (status, body) =
            api_call(&app, "GET", "/api/v1/plugins", Some(&viewer_cookie), None).await;
        assert_eq!(status, StatusCode::OK);
        let plugins = body.as_array().unwrap().clone();
        let manga = plugins
            .iter()
            .find(|p| p["id"] == "mop.manga")
            .expect("mop.manga present");
        if !manga["runtime_status"].is_null() {
            manga_runtime = Some(manga["runtime_status"].clone());
        }
        if let Some(video) = plugins.iter().find(|p| p["id"] == "mop.video") {
            if let Some(err) = video["runtime_status_error"].as_str() {
                video_error = Some(err.to_string());
            }
        }
        if manga_runtime.is_some() && video_error.is_some() {
            break;
        }
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
    }

    // mop.manga: running + supported status payload.
    let manga_runtime = manga_runtime.expect("mop.manga runtime_status present");
    assert_eq!(manga_runtime["watching"], false);
    assert_eq!(manga_runtime["watched_dirs"], 0);
    assert_eq!(manga_runtime["files_processed"], 0);

    // mop.video: running but does not implement the status RPC.
    let video_error = video_error.expect("mop.video runtime_status_error present");
    assert!(
        video_error.starts_with("status unsupported:"),
        "unexpected error: {video_error}"
    );

    // Auto-approval is bootstrapped through the audit service.
    let audits = AuditRepo::list(&pool).await.unwrap();
    let approvals: Vec<_> = audits
        .iter()
        .filter(|a| a.action == "plugin.auto_approve" && a.result == AuditResult::Success)
        .collect();
    assert!(
        approvals
            .iter()
            .any(|a| a.resource_id.as_deref() == Some("mop.manga")),
        "mop.manga auto-approve must be audited"
    );
    assert!(
        approvals
            .iter()
            .any(|a| a.resource_id.as_deref() == Some("mop.video")),
        "mop.video auto-approve must be audited"
    );

    // GET aggregation must not consume the action rate limiter: 12 successive
    // list reads (over the 10/min action budget) all succeed.
    for _ in 0..12 {
        let (status, _) =
            api_call(&app, "GET", "/api/v1/plugins", Some(&viewer_cookie), None).await;
        assert_eq!(status, StatusCode::OK);
    }

    // Read-only `status` RPC is viewer-allowed but still action rate limited:
    // the 10 allowed calls succeed, the 11th is throttled.
    let mut last_status: Option<StatusCode> = None;
    for _ in 0..11 {
        let (status, _body) = api_call(
            &app,
            "POST",
            "/api/v1/plugins/mop.manga/rpc",
            Some(&viewer_cookie),
            Some(serde_json::json!({
                "jsonrpc": "2.0",
                "method": "status",
                "params": null,
                "id": 1
            })),
        )
        .await;
        last_status = Some(status);
    }
    assert_eq!(last_status, Some(StatusCode::TOO_MANY_REQUESTS));

    // State-changing job.submit stays forbidden for viewers.
    let (job_status, _) = api_call(
        &app,
        "POST",
        "/api/v1/plugins/mop.manga/rpc",
        Some(&viewer_cookie),
        Some(serde_json::json!({
            "jsonrpc": "2.0",
            "method": "job.submit",
            "params": { "job_type": "manga.convert" },
            "id": 2
        })),
    )
    .await;
    assert_eq!(job_status, StatusCode::FORBIDDEN);

    // Safe Apply success on mop.manga: promotion only after the live plugin
    // accepts config.apply, followed by a restart.
    let (save_status, _) = api_call(
        &app,
        "PUT",
        "/api/v1/plugins/mop.manga/settings",
        Some(&admin_cookie),
        Some(serde_json::json!({
            "settings": { "greeting": "Konnichiwa" }
        })),
    )
    .await;
    assert_eq!(save_status, StatusCode::OK);

    let (apply_status, apply_body) = api_call(
        &app,
        "POST",
        "/api/v1/plugins/mop.manga/settings/apply",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(apply_status, StatusCode::OK, "apply body: {apply_body}");

    let (settings_status, settings_body) = api_call(
        &app,
        "GET",
        "/api/v1/plugins/mop.manga/settings",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(settings_status, StatusCode::OK);
    assert_eq!(settings_body["applied"]["greeting"], "Konnichiwa");
    assert_eq!(settings_body["diff"]["items"].as_array().unwrap().len(), 0);

    // Safe Apply rejection on mop.video: the plugin's config.apply fails, so
    // the DB promotion is rolled back and the draft is reopened.
    let (save_status, _) = api_call(
        &app,
        "PUT",
        "/api/v1/plugins/mop.video/settings",
        Some(&admin_cookie),
        Some(serde_json::json!({
            "settings": { "port": 99999 }
        })),
    )
    .await;
    assert_eq!(save_status, StatusCode::OK);

    let (apply_status, apply_body) = api_call(
        &app,
        "POST",
        "/api/v1/plugins/mop.video/settings/apply",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(
        apply_status,
        StatusCode::BAD_REQUEST,
        "apply body: {apply_body}"
    );

    let (settings_status, settings_body) = api_call(
        &app,
        "GET",
        "/api/v1/plugins/mop.video/settings",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(settings_status, StatusCode::OK);
    assert_eq!(
        settings_body["diff"]["items"][0]["draft_value"], 99999,
        "failed Apply must reopen the draft"
    );
    assert_eq!(
        settings_body["diff"]["items"][0]["applied_value"],
        serde_json::Value::Null,
        "failed Apply must not promote the draft"
    );

    // Cleanup: stop the live plugin processes.
    let _ = api_call(
        &app,
        "POST",
        "/api/v1/plugins/mop.manga/disable",
        Some(&admin_cookie),
        None,
    )
    .await;
    let _ = api_call(
        &app,
        "POST",
        "/api/v1/plugins/mop.video/disable",
        Some(&admin_cookie),
        None,
    )
    .await;
}

#[tokio::test]
async fn test_job_cancel_api_rbac_forwarding_and_audit() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let tmp_dir = tempfile::tempdir().unwrap();
    let plugins_dir = tmp_dir.path().join("plugins");
    let run_dir = tmp_dir.path().join("run");
    let socket_dir = run_dir.join("plugins");
    std::fs::create_dir_all(&plugins_dir).unwrap();
    std::fs::create_dir_all(&socket_dir).unwrap();

    let mut config = Config::default();
    config.plugins.dir = plugins_dir;
    config.plugins.run_dir = run_dir;

    let (app, pool, _db_tmp) = setup_custom_app(config).await;
    let admin_cookie = register_first_admin_cookie(&app, "admin").await;
    let operator_cookie =
        create_user_and_login_cookie(&app, &admin_cookie, "operator1", "operator").await;
    let viewer_cookie =
        create_user_and_login_cookie(&app, &admin_cookie, "viewer1", "viewer").await;

    insert_plugin_job_for_test(&pool, "job-terminal", Some("mop.mock"), "succeeded").await;
    insert_plugin_job_for_test(&pool, "job-host", None, "running").await;
    insert_plugin_job_for_test(&pool, "job-orphan", Some("mop.gone"), "running").await;
    insert_plugin_job_for_test(&pool, "job-mock", Some("mop.mock"), "running").await;
    insert_plugin_job_for_test(&pool, "job-unsupported", Some("mop.nosupport"), "running").await;

    // Unauthenticated and viewer requests are rejected before touching the job.
    let (status, _) = api_call(&app, "POST", "/api/v1/jobs/job-mock/cancel", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = api_call(
        &app,
        "POST",
        "/api/v1/jobs/job-mock/cancel",
        Some(&viewer_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Terminal jobs and host-executed jobs are not cancellable.
    let (status, body) = api_call(
        &app,
        "POST",
        "/api/v1/jobs/job-terminal/cancel",
        Some(&operator_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
    let (status, body) = api_call(
        &app,
        "POST",
        "/api/v1/jobs/job-host/cancel",
        Some(&operator_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");

    // Missing plugin socket: finalized immediately as canceled.
    let (status, body) = api_call(
        &app,
        "POST",
        "/api/v1/jobs/job-orphan/cancel",
        Some(&operator_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "body: {body}");
    assert_eq!(body["job_id"], "job-orphan");
    assert_eq!(body["status"], "canceled");
    let orphan_status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id = ?")
        .bind("job-orphan")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(orphan_status, "canceled");

    // Mock plugin that accepts job.cancel.
    let mock_socket = socket_dir.join("mop.mock.sock");
    let mock_listener = tokio::net::UnixListener::bind(&mock_socket).unwrap();
    let mock_task = tokio::spawn(async move {
        let (stream, _) = mock_listener.accept().await.unwrap();
        let (reader, mut writer) = stream.into_split();
        let mut line = String::new();
        BufReader::new(reader).read_line(&mut line).await.unwrap();
        let request: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(request["method"], "job.cancel");
        assert_eq!(request["params"]["job_id"], "job-mock");
        writer
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"status\":\"canceled\"}}\n")
            .await
            .unwrap();
    });

    // Operator can request cancellation of a job created by someone else.
    let (status, body) = api_call(
        &app,
        "POST",
        "/api/v1/jobs/job-mock/cancel",
        Some(&operator_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "body: {body}");
    assert_eq!(body["job_id"], "job-mock");
    assert_eq!(body["status"], "cancel_requested");
    tokio::time::timeout(std::time::Duration::from_secs(2), mock_task)
        .await
        .expect("mock plugin received job.cancel")
        .unwrap();
    let mock_status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id = ?")
        .bind("job-mock")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        mock_status, "running",
        "host must wait for plugin job.finished before finalizing"
    );

    // A plugin without job.cancel support yields 409.
    let unsupported_socket = socket_dir.join("mop.nosupport.sock");
    let unsupported_listener = tokio::net::UnixListener::bind(&unsupported_socket).unwrap();
    let unsupported_task = tokio::spawn(async move {
        let (stream, _) = unsupported_listener.accept().await.unwrap();
        let (reader, mut writer) = stream.into_split();
        let mut line = String::new();
        BufReader::new(reader).read_line(&mut line).await.unwrap();
        writer
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":-32601,\"message\":\"Method not found\"}}\n")
            .await
            .unwrap();
    });
    let (status, body) = api_call(
        &app,
        "POST",
        "/api/v1/jobs/job-unsupported/cancel",
        Some(&operator_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
    tokio::time::timeout(std::time::Duration::from_secs(2), unsupported_task)
        .await
        .expect("mock plugin received job.cancel")
        .unwrap();

    // Cancellation attempts are audited with success and failure results.
    let events = AuditRepo::list(&pool).await.unwrap();
    let cancel_events: Vec<_> = events.iter().filter(|e| e.action == "job.cancel").collect();
    assert!(cancel_events.iter().any(|e| {
        e.result == AuditResult::Success
            && e.detail_json
                .as_deref()
                .is_some_and(|d| d.contains("cancel_requested"))
    }));
    assert!(cancel_events.iter().any(|e| {
        e.result == AuditResult::Success
            && e.detail_json
                .as_deref()
                .is_some_and(|d| d.contains("canceled_plugin_not_running"))
    }));
    assert!(cancel_events
        .iter()
        .any(|e| e.result == AuditResult::Failure));
}
