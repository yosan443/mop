use mop_core::models::plugin::PluginState;
use mop_db::migration::run_migrations;
use mop_db::pool::create_sqlite_pool;
use mop_db::repos::{PluginPermissionsRepo, PluginRepo, PluginSettingsRepo};
use mop_jobs::JobService;
use mop_plugin::host_notification::HostNotificationHandler;
use mop_plugin::rpc::UnixRpcClient;
use mop_plugin::supervisor::PluginSupervisor;
use mop_plugin_sdk::*;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tempfile::tempdir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::RwLock;

/// Minimal, long-running plugin backend fixture used for auto-approval/start,
/// resume and runtime status tests. Behavior is keyed off `MOP_PLUGIN_ID`:
///
/// - `mop.video` answers `status` with method-not-found (unsupported) and
///   rejects `config.apply`.
/// - every other plugin reports a healthy status and accepts config.apply.
///
/// Each start appends a line to `started.log` in its working directory so
/// tests can prove a process was started exactly once.
const BACKEND_PY: &str = r#"#!/usr/bin/env python3
import os, socket, json, sys

sock_path = os.environ.get("MOP_PLUGIN_SOCKET", "")
if not sock_path:
    sys.exit(1)
plugin_id = os.environ.get("MOP_PLUGIN_ID", "")

try:
    with open("started.log", "a") as f:
        f.write(plugin_id + "\n")
except Exception:
    pass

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

/// Write a plugin fixture directory with the given manifest body and,
/// optionally, an executable backend script.
#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
}

fn write_plugin(
    plugins_dir: &Path,
    id: &str,
    version: &str,
    manifest_toml: &str,
    backend_script: Option<&str>,
) {
    let plugin_dir = plugins_dir.join(id);
    let dir = plugin_dir.join(version);
    std::fs::create_dir_all(&dir).unwrap();
    // Fixture directories must not be group/world-writable regardless of the
    // test runner's umask; trusted plugin provenance rejects writable trees.
    #[cfg(unix)]
    {
        set_mode(plugins_dir, 0o755);
        set_mode(&plugin_dir, 0o755);
        set_mode(&dir, 0o755);
    }
    let manifest_path = dir.join("plugin.toml");
    std::fs::write(&manifest_path, manifest_toml).unwrap();
    #[cfg(unix)]
    set_mode(&manifest_path, 0o644);
    if let Some(script) = backend_script {
        let script_path = dir.join("backend.py");
        std::fs::write(&script_path, script).unwrap();
        #[cfg(unix)]
        set_mode(&script_path, 0o755);
    }
}

fn manifest(id: &str, version: &str, jobs: &[&str]) -> String {
    let jobs_list = jobs
        .iter()
        .map(|j| format!("\"{j}\""))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        r#"
id = "{id}"
name = "{id}"
version = "{version}"
api_version = "1"

[ui]
entry = "ui/index.js"
element = "mop-plugin-{id}"

[capabilities]
jobs = [{jobs_list}]
"#
    )
}

/// Expand a fresh in-memory-style SQLite supervisor fixture in the current
/// test scope. The macro keeps the sqlx pool type anonymous so the integration
/// test crate does not need a direct sqlx dependency.
macro_rules! supervisor_fixture {
    ($plugins_dir:expr, $run_dir:expr) => {{
        let db_path = $run_dir.join("test.db");
        let pool = create_sqlite_pool(&db_path).await.unwrap();
        run_migrations(&pool).await.unwrap();
        let plugin_repo = PluginRepo::new(pool.clone());
        let perms_repo = PluginPermissionsRepo::new(pool.clone());
        let settings_repo = PluginSettingsRepo::new(pool.clone());
        let job_service = JobService::new(pool.clone());
        let supervisor = PluginSupervisor::new(
            $plugins_dir,
            $run_dir,
            plugin_repo.clone(),
            perms_repo.clone(),
            settings_repo,
            job_service,
        );
        (supervisor, pool, plugin_repo, perms_repo)
    }};
}

#[tokio::test]
async fn test_unix_rpc_client_and_timeout() {
    let tmp = tempdir().unwrap();
    let sock_path = tmp.path().join("test_rpc.sock");

    // 1. Mock server that responds properly
    let listener = UnixListener::bind(&sock_path).unwrap();
    tokio::spawn(async move {
        if let Ok((stream, _)) = listener.accept().await {
            let (reader, mut writer) = stream.into_split();
            let mut lines = BufReader::new(reader).lines();
            if let Ok(Some(line)) = lines.next_line().await {
                let req: RpcRequest = serde_json::from_str(&line).unwrap();
                let res = RpcResponse::success(req.id, serde_json::json!({ "status": "ok" }));
                let res_bytes = serde_json::to_vec(&res).unwrap();
                let _ = writer.write_all(&res_bytes).await;
                let _ = writer.write_all(b"\n").await;
            }
        }
    });

    let client = UnixRpcClient::new(&sock_path);
    let res = client.call("describe", None).await.unwrap();
    assert_eq!(res["status"], "ok");

    // 2. Mock server that times out
    let timeout_sock = tmp.path().join("timeout.sock");
    let timeout_listener = UnixListener::bind(&timeout_sock).unwrap();
    tokio::spawn(async move {
        if let Ok((_stream, _)) = timeout_listener.accept().await {
            // Never write response to trigger timeout
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });

    let timeout_client = UnixRpcClient::with_timeout(&timeout_sock, Duration::from_millis(200));
    let err = timeout_client.call("describe", None).await.unwrap_err();
    assert!(err.to_string().contains("timed out"));
}

#[tokio::test]
async fn test_host_notification_anti_spoofing() {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("test.db");
    let pool = create_sqlite_pool(&db_path).await.unwrap();
    run_migrations(&pool).await.unwrap();

    let job_service = JobService::new(pool.clone());
    let host_sock = tmp.path().join("host.sock");
    let pid_to_plugin = Arc::new(RwLock::new(HashMap::new()));

    let handler = HostNotificationHandler::new(job_service.clone(), &host_sock, pid_to_plugin);

    // Create a legitimate job owned by "mop.hello"
    let legitimate_job = job_service
        .submit("hello.ping", Some("mop.hello"), "{}", "admin")
        .await
        .unwrap();

    // Create another job owned by "mop.manga"
    let other_job = job_service
        .submit("manga.convert", Some("mop.manga"), "{}", "admin")
        .await
        .unwrap();

    // 1. Valid notification from owner
    let progress_notif = RpcNotification::new(
        "job.progress",
        Some(serde_json::json!({
            "job_id": legitimate_job.id,
            "percent": 50,
            "message": "Processing..."
        })),
    );
    handler
        .handle_notification("mop.hello", progress_notif)
        .await
        .unwrap();

    let events = job_service.get_events(&legitimate_job.id).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].message, "Processing...");

    // 2. Spoofed notification from different plugin -> MUST be rejected (403 / Forbidden)
    let spoofed_notif = RpcNotification::new(
        "job.progress",
        Some(serde_json::json!({
            "job_id": other_job.id,
            "percent": 100,
            "message": "Spoofed!"
        })),
    );
    let err = handler
        .handle_notification("mop.hello", spoofed_notif)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("does not belong to plugin"));
}

#[tokio::test]
async fn test_third_party_scan_registers_installed_and_manual_enable_grants() {
    let tmp = tempdir().unwrap();
    let plugins_dir = tmp.path().join("plugins");
    let run_dir = tmp.path().join("run");
    std::fs::create_dir_all(&plugins_dir).unwrap();
    std::fs::create_dir_all(&run_dir).unwrap();

    // A non-trusted third-party plugin keeps the existing manual approval flow.
    write_plugin(
        &plugins_dir,
        "com.example.greeter",
        "0.1.0",
        &manifest("com.example.greeter", "0.1.0", &["greet.ping"]),
        None,
    );

    let (supervisor, pool, plugin_repo, perms_repo) = supervisor_fixture!(&plugins_dir, &run_dir);
    let settings_repo = PluginSettingsRepo::new(pool.clone());

    // 1. Scan registers as Installed/disabled; no grants are auto-created.
    let registered = supervisor.scan_and_register_plugins().await.unwrap();
    assert_eq!(registered.len(), 1);
    assert_eq!(registered[0].id, "com.example.greeter");
    assert!(!registered[0].enabled);
    assert_eq!(registered[0].state, PluginState::Installed);
    let perms = perms_repo
        .list_permissions("com.example.greeter")
        .await
        .unwrap();
    assert!(perms.is_empty());

    // 2. Manual enable grants declared capabilities.
    let enabled = supervisor
        .enable_plugin("com.example.greeter", "admin")
        .await
        .unwrap();
    assert!(enabled.enabled);
    assert_eq!(enabled.state, PluginState::Enabled);

    let perms = perms_repo
        .list_permissions("com.example.greeter")
        .await
        .unwrap();
    assert_eq!(perms.len(), 1);
    assert_eq!(perms[0].capability, "jobs");
    assert_eq!(perms[0].value_json, "greet.ping");
    assert_eq!(perms[0].granted_by, "admin");

    // 3. Settings Save / Diff / Apply lifecycle is unchanged.
    settings_repo
        .save_draft_setting(
            "com.example.greeter",
            "greeting",
            &serde_json::json!("Konnichiwa"),
            "admin",
        )
        .await
        .unwrap();

    let diff = settings_repo
        .get_settings_diff("com.example.greeter")
        .await
        .unwrap();
    assert_eq!(diff.items.len(), 1);
    assert_eq!(diff.items[0].key, "greeting");
    assert_eq!(diff.items[0].change_type, "added");

    settings_repo
        .apply_draft_settings("com.example.greeter")
        .await
        .unwrap();
    let applied = settings_repo
        .get_applied_settings("com.example.greeter")
        .await
        .unwrap();
    assert_eq!(applied["greeting"], "Konnichiwa");

    // 4. Rescanning must not touch the third-party record's approval.
    let rescanned = supervisor.scan_and_register_plugins().await.unwrap();
    assert_eq!(rescanned.len(), 1);
    assert!(rescanned[0].enabled);
    let record = plugin_repo
        .find_by_id("com.example.greeter")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.state, PluginState::Enabled);

    // 5. Disable plugin
    let disabled = supervisor
        .disable_plugin("com.example.greeter")
        .await
        .unwrap();
    assert!(!disabled.enabled);
    assert_eq!(disabled.state, PluginState::Disabled);
}

#[tokio::test]
async fn test_trusted_first_registration_auto_approves_and_disable_survives_rescan() {
    let tmp = tempdir().unwrap();
    let plugins_dir = tmp.path().join("plugins");
    let run_dir = tmp.path().join("run");
    std::fs::create_dir_all(&plugins_dir).unwrap();
    std::fs::create_dir_all(&run_dir).unwrap();

    // mop.hello is host-trusted; no backend, so auto-approval stops at grant +
    // enable without spawning a process.
    write_plugin(
        &plugins_dir,
        "mop.hello",
        "0.1.0",
        &manifest("mop.hello", "0.1.0", &["hello.ping"]),
        None,
    );

    let (supervisor, _pool, plugin_repo, perms_repo) = supervisor_fixture!(&plugins_dir, &run_dir);

    // 1. First-ever registration: auto-approved (enabled) with grants created.
    let registered = supervisor.scan_and_register_plugins().await.unwrap();
    assert_eq!(registered.len(), 1);
    assert!(registered[0].enabled);
    assert_eq!(registered[0].state, PluginState::Enabled);
    let record = plugin_repo.find_by_id("mop.hello").await.unwrap().unwrap();
    assert!(record.enabled);
    let perms = perms_repo.list_permissions("mop.hello").await.unwrap();
    assert_eq!(perms.len(), 1);
    assert_eq!(perms[0].capability, "jobs");
    assert_eq!(perms[0].value_json, "hello.ping");
    assert_eq!(perms[0].granted_by, "host");

    // 2. Explicit disable sticks across rescans.
    let disabled = supervisor.disable_plugin("mop.hello").await.unwrap();
    assert!(!disabled.enabled);
    let rescan = supervisor.scan_and_register_plugins().await.unwrap();
    assert_eq!(rescan.len(), 1);
    assert!(!rescan[0].enabled, "explicit disable must survive a rescan");
    let after = plugin_repo.find_by_id("mop.hello").await.unwrap().unwrap();
    assert!(!after.enabled);
    assert_eq!(after.state, PluginState::Disabled);

    // 3. Grants are not removed by disable/rescan; re-enabling via the manual
    //    path is still the intended grant-replacement action.
    let perms = perms_repo.list_permissions("mop.hello").await.unwrap();
    assert_eq!(perms.len(), 1);
    assert_eq!(perms[0].value_json, "hello.ping");

    let reenabled = supervisor
        .enable_plugin("mop.hello", "admin")
        .await
        .unwrap();
    assert!(reenabled.enabled);
    let perms = perms_repo.list_permissions("mop.hello").await.unwrap();
    assert_eq!(perms.len(), 1);
    assert_eq!(perms[0].granted_by, "admin");
}

#[tokio::test]
async fn test_trusted_auto_approve_starts_backend_and_reports_ok_status() {
    let tmp = tempdir().unwrap();
    let plugins_dir = tmp.path().join("plugins");
    let run_dir = tmp.path().join("run");
    std::fs::create_dir_all(&plugins_dir).unwrap();
    std::fs::create_dir_all(&run_dir).unwrap();

    let mut toml = manifest("mop.manga", "1.0.0", &["manga.convert"]);
    toml.push_str("\n[backend]\nexec = \"backend.py\"\n");
    write_plugin(&plugins_dir, "mop.manga", "1.0.0", &toml, Some(BACKEND_PY));

    let (supervisor, _pool, plugin_repo, perms_repo) = supervisor_fixture!(&plugins_dir, &run_dir);

    // Auto-approval starts the backend process.
    let registered = supervisor.scan_and_register_plugins().await.unwrap();
    assert_eq!(registered.len(), 1);
    assert_eq!(registered[0].state, PluginState::Running);
    assert!(supervisor.is_process_live("mop.manga").await);

    let perms = perms_repo.list_permissions("mop.manga").await.unwrap();
    assert_eq!(perms.len(), 1);
    assert_eq!(perms[0].granted_by, "host");

    // Status aggregation sees a live, supported plugin.
    let record = plugin_repo.find_by_id("mop.manga").await.unwrap().unwrap();
    let probes = supervisor.runtime_statuses_for(&[record]).await;
    let probe = probes.get("mop.manga").expect("probe present");
    assert!(probe.error.is_none(), "unexpected error: {:?}", probe.error);
    let status = probe.status.as_ref().expect("status payload");
    assert!(!status.watching);
    assert_eq!(status.watched_dirs, 0);
    assert_eq!(status.files_processed, 0);
    assert!(status.started_at.contains("2026-09-07T00:00:00"));

    // A re-scan does not start a second process (started.log written once).
    let started_log = plugins_dir
        .join("mop.manga")
        .join("1.0.0")
        .join("started.log");
    let before = std::fs::read_to_string(&started_log).unwrap();
    assert_eq!(before.lines().count(), 1);
    let _rescan = supervisor.scan_and_register_plugins().await.unwrap();
    let after = std::fs::read_to_string(&started_log).unwrap();
    assert_eq!(after.lines().count(), 1);

    let _ = supervisor.disable_plugin("mop.manga").await;
}

#[tokio::test]
async fn test_status_unsupported_and_unavailable_are_distinct() {
    let tmp = tempdir().unwrap();
    let plugins_dir = tmp.path().join("plugins");
    let run_dir = tmp.path().join("run");
    std::fs::create_dir_all(&plugins_dir).unwrap();
    std::fs::create_dir_all(&run_dir).unwrap();

    // mop.video: running backend that does not implement `status`.
    let mut video_toml = manifest("mop.video", "1.0.0", &["video.transcode"]);
    video_toml.push_str("\n[backend]\nexec = \"backend.py\"\n");
    write_plugin(
        &plugins_dir,
        "mop.video",
        "1.0.0",
        &video_toml,
        Some(BACKEND_PY),
    );

    // mop.hello: trusted but without a backend -> enabled with no process.
    write_plugin(
        &plugins_dir,
        "mop.hello",
        "0.1.0",
        &manifest("mop.hello", "0.1.0", &["hello.ping"]),
        None,
    );

    // com.example.legacy: non-trusted, remains Installed -> no probe.
    write_plugin(
        &plugins_dir,
        "com.example.legacy",
        "0.1.0",
        &manifest("com.example.legacy", "0.1.0", &["legacy.run"]),
        None,
    );

    let (supervisor, _pool, plugin_repo, _perms_repo) = supervisor_fixture!(&plugins_dir, &run_dir);

    let registered = supervisor.scan_and_register_plugins().await.unwrap();
    assert_eq!(registered.len(), 3);
    assert!(supervisor.is_process_live("mop.video").await);

    let records = plugin_repo.list_plugins().await.unwrap();
    let probes = supervisor.runtime_statuses_for(&records).await;

    // Unsupported: running but no `status` method.
    let video = probes.get("mop.video").expect("video probe present");
    assert!(video.status.is_none());
    let video_err = video.error.as_deref().expect("video error present");
    assert!(
        video_err.starts_with("status unsupported:"),
        "unexpected error: {video_err}"
    );

    // Unavailable: enabled but no process/socket.
    let hello = probes.get("mop.hello").expect("hello probe present");
    assert!(hello.status.is_none());
    let hello_err = hello.error.as_deref().expect("hello error present");
    assert!(
        hello_err.starts_with("status unavailable:"),
        "unexpected error: {hello_err}"
    );

    // Not enabled plugins are not probed at all.
    assert!(!probes.contains_key("com.example.legacy"));

    let _ = supervisor.disable_plugin("mop.video").await;
    let _ = supervisor.disable_plugin("mop.hello").await;
}

#[tokio::test]
async fn test_trusted_spoof_and_untrusted_and_ambiguous_trees_rejected() {
    let tmp = tempdir().unwrap();
    let plugins_dir = tmp.path().join("plugins");
    let run_dir = tmp.path().join("run");
    std::fs::create_dir_all(&plugins_dir).unwrap();
    std::fs::create_dir_all(&run_dir).unwrap();

    // 1. Directory name does not match the trusted id (spoof via mismatched dir).
    write_plugin(
        &plugins_dir,
        "rogue",
        "0.1.0",
        &manifest("mop.hello", "0.1.0", &["hello.ping"]),
        None,
    );

    // 2. Trusted id in a world/group-writable tree: provenance validation fails.
    write_plugin(
        &plugins_dir,
        "mop.video",
        "1.0.0",
        &manifest("mop.video", "1.0.0", &["video.transcode"]),
        None,
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let writable_dir = plugins_dir.join("mop.video").join("1.0.0");
        let _ = std::fs::set_permissions(&writable_dir, std::fs::Permissions::from_mode(0o777));
    }

    // 3. Ambiguous multi-version layout for a trusted id.
    write_plugin(
        &plugins_dir,
        "mop.dup",
        "1.0.0",
        &manifest("mop.dup", "1.0.0", &["dup.run"]),
        None,
    );
    write_plugin(
        &plugins_dir,
        "mop.dup",
        "2.0.0",
        &manifest("mop.dup", "2.0.0", &["dup.run"]),
        None,
    );

    // 4. A legitimate trusted fixture so the scan exercises the good path too.
    write_plugin(
        &plugins_dir,
        "mop.hello",
        "0.1.0",
        &manifest("mop.hello", "0.1.0", &["hello.ping"]),
        None,
    );

    let (supervisor, _pool, plugin_repo, _perms_repo) = supervisor_fixture!(&plugins_dir, &run_dir);

    let registered = supervisor.scan_and_register_plugins().await.unwrap();
    assert_eq!(registered.len(), 1, "only the legitimate fixture registers");
    assert_eq!(registered[0].id, "mop.hello");
    assert!(registered[0].enabled);

    assert!(
        plugin_repo.find_by_id("mop.hello").await.unwrap().is_some(),
        "legitimate trusted plugin registered"
    );
    assert!(
        plugin_repo.find_by_id("mop.video").await.unwrap().is_none(),
        "untrusted writable tree must not create a trusted record"
    );
    assert!(
        plugin_repo.find_by_id("mop.dup").await.unwrap().is_none(),
        "ambiguous multi-version layout must be skipped"
    );
}

#[tokio::test]
async fn test_existing_enabled_plugin_resumes_after_restart_with_existing_grants() {
    let tmp = tempdir().unwrap();
    let plugins_dir = tmp.path().join("plugins");
    let run_dir = tmp.path().join("run");
    std::fs::create_dir_all(&plugins_dir).unwrap();
    std::fs::create_dir_all(&run_dir).unwrap();

    let mut toml = manifest("mop.manga", "1.0.0", &["manga.convert", "manga.batch"]);
    toml.push_str("\n[backend]\nexec = \"backend.py\"\n");
    write_plugin(&plugins_dir, "mop.manga", "1.0.0", &toml, Some(BACKEND_PY));

    let (supervisor, _pool, plugin_repo, perms_repo) = supervisor_fixture!(&plugins_dir, &run_dir);

    let registered = supervisor.scan_and_register_plugins().await.unwrap();
    assert_eq!(registered.len(), 1);
    assert!(supervisor.is_process_live("mop.manga").await);
    let grant_count_before = perms_repo
        .list_permissions("mop.manga")
        .await
        .unwrap()
        .len();
    assert_eq!(grant_count_before, 2);
    let first_started_log = plugins_dir
        .join("mop.manga")
        .join("1.0.0")
        .join("started.log");
    let starts_before = std::fs::read_to_string(&first_started_log)
        .unwrap()
        .lines()
        .count();
    assert_eq!(starts_before, 1);

    // Simulate a daemon restart: the process disappears while the DB record
    // stays enabled with its existing grants.
    supervisor.stop_plugin_process("mop.manga").await.unwrap();
    assert!(!supervisor.is_process_live("mop.manga").await);
    let record = plugin_repo.find_by_id("mop.manga").await.unwrap().unwrap();
    assert!(record.enabled, "DB record stays enabled across the restart");

    // Scan resumes the enabled plugin with its existing grants (no regrant).
    let rescanned = supervisor.scan_and_register_plugins().await.unwrap();
    assert_eq!(rescanned.len(), 1);
    assert_eq!(rescanned[0].state, PluginState::Running);
    assert!(supervisor.is_process_live("mop.manga").await);

    let grant_count_after = perms_repo
        .list_permissions("mop.manga")
        .await
        .unwrap()
        .len();
    assert_eq!(
        grant_count_after, grant_count_before,
        "resume must not regrant"
    );
    let granted_by: Vec<String> = perms_repo
        .list_permissions("mop.manga")
        .await
        .unwrap()
        .iter()
        .map(|p| p.granted_by.clone())
        .collect();
    assert!(granted_by.iter().all(|g| g == "host"));

    let starts_after = std::fs::read_to_string(&first_started_log)
        .unwrap()
        .lines()
        .count();
    assert_eq!(starts_after, 2, "one initial start + one resumed start");

    let _ = supervisor.disable_plugin("mop.manga").await;
}

#[tokio::test]
async fn test_concurrent_scans_start_plugin_once() {
    let tmp = tempdir().unwrap();
    let plugins_dir = tmp.path().join("plugins");
    let run_dir = tmp.path().join("run");
    std::fs::create_dir_all(&plugins_dir).unwrap();
    std::fs::create_dir_all(&run_dir).unwrap();

    let mut toml = manifest("mop.manga", "1.0.0", &["manga.convert"]);
    toml.push_str("\n[backend]\nexec = \"backend.py\"\n");
    write_plugin(&plugins_dir, "mop.manga", "1.0.0", &toml, Some(BACKEND_PY));

    let (supervisor, _pool, _plugin_repo, perms_repo) = supervisor_fixture!(&plugins_dir, &run_dir);

    // Two concurrent scans: the scan lock serializes them and the second sees
    // an already running plugin, so exactly one process is ever spawned.
    let (a, b) = tokio::join!(
        supervisor.scan_and_register_plugins(),
        supervisor.scan_and_register_plugins()
    );
    let _a = a.unwrap();
    let _b = b.unwrap();

    assert!(supervisor.is_process_live("mop.manga").await);
    let started_log = plugins_dir
        .join("mop.manga")
        .join("1.0.0")
        .join("started.log");
    let starts = std::fs::read_to_string(&started_log).unwrap();
    assert_eq!(
        starts.lines().count(),
        1,
        "plugin must be started exactly once"
    );

    let perms = perms_repo.list_permissions("mop.manga").await.unwrap();
    assert_eq!(perms.len(), 1);

    let _ = supervisor.disable_plugin("mop.manga").await;
}

#[tokio::test]
async fn test_crash_limit_auto_disable() {
    let tmp = tempdir().unwrap();
    let plugins_dir = tmp.path().join("plugins");
    let run_dir = tmp.path().join("run");
    std::fs::create_dir_all(&plugins_dir).unwrap();
    std::fs::create_dir_all(&run_dir).unwrap();

    // Create a plugin that starts up, responds to initialize, and then immediately crashes
    let crash_dir = plugins_dir.join("com.example.crasher").join("0.1.0");
    std::fs::create_dir_all(&crash_dir).unwrap();
    #[cfg(unix)]
    {
        set_mode(&plugins_dir, 0o755);
        set_mode(&plugins_dir.join("com.example.crasher"), 0o755);
        set_mode(&crash_dir, 0o755);
    }

    let script_path = crash_dir.join("crasher.py");
    let script_content = r#"#!/usr/bin/env python3
import os, sys, socket, json, time

sock_path = os.environ.get("MOP_PLUGIN_SOCKET")
if not sock_path:
    sys.exit(1)

if os.path.exists(sock_path):
    try:
        os.remove(sock_path)
    except:
        pass

s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.bind(sock_path)
s.listen(5)

while True:
    conn, _ = s.accept()
    f = conn.makefile("rwb", buffering=0)
    line = f.readline()
    if line:
        try:
            req = json.loads(line.decode("utf-8").strip())
            if req.get("method") == "initialize":
                res = {"jsonrpc": "2.0", "result": {"status": "ok"}, "id": req.get("id", 1)}
                f.write((json.dumps(res) + "\n").encode("utf-8"))
                f.flush()
                time.sleep(0.05)
                conn.close()
                s.close()
                sys.exit(1)
            else:
                res = {"jsonrpc": "2.0", "result": {"status": "ok"}, "id": req.get("id", 1)}
                f.write((json.dumps(res) + "\n").encode("utf-8"))
                f.flush()
        except Exception as e:
            pass
    conn.close()
"#;
    std::fs::write(&script_path, script_content).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755));
    }

    let manifest_toml = r#"
id = "com.example.crasher"
name = "Crasher Plugin"
version = "0.1.0"
api_version = "1"

[backend]
exec = "crasher.py"

[capabilities]
"#;
    let crash_manifest = crash_dir.join("plugin.toml");
    std::fs::write(&crash_manifest, manifest_toml).unwrap();
    #[cfg(unix)]
    set_mode(&crash_manifest, 0o644);

    // Set crash limit to 3 crashes within 10 seconds
    let db_path = run_dir.join("test.db");
    let pool = create_sqlite_pool(&db_path).await.unwrap();
    run_migrations(&pool).await.unwrap();
    let plugin_repo = PluginRepo::new(pool.clone());
    let perms_repo = PluginPermissionsRepo::new(pool.clone());
    let settings_repo = PluginSettingsRepo::new(pool.clone());
    let job_service = JobService::new(pool.clone());
    let supervisor = PluginSupervisor::new(
        &plugins_dir,
        &run_dir,
        plugin_repo.clone(),
        perms_repo,
        settings_repo,
        job_service,
    )
    .with_crash_policy(3, 10);

    let _ = supervisor.scan_and_register_plugins().await.unwrap();

    // Enable plugin -> process starts, initializes, and crashes repeatedly
    let enabled_res = supervisor
        .enable_plugin("com.example.crasher", "admin")
        .await;
    assert!(enabled_res.is_ok(), "Initial enable should succeed");

    // Wait and verify that supervisor detects repeated crashes and automatically transitions to Disabled
    let mut auto_disabled = false;
    for i in 0..60 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if let Some(record) = plugin_repo.find_by_id("com.example.crasher").await.unwrap() {
            println!(
                "Check #{i}: state={:?}, enabled={}",
                record.state, record.enabled
            );
            if record.state == PluginState::Disabled && !record.enabled {
                auto_disabled = true;
                break;
            }
        }
    }

    assert!(
        auto_disabled,
        "Plugin should have been automatically disabled after reaching crash limit"
    );

    // Crash-disable stays disabled across a rescan.
    let rescan = supervisor.scan_and_register_plugins().await.unwrap();
    let record = rescan
        .iter()
        .find(|r| r.id == "com.example.crasher")
        .unwrap();
    assert!(!record.enabled);
    assert_eq!(record.state, PluginState::Disabled);
}

#[tokio::test]
async fn test_supervisor_ipc_and_socket_permissions() {
    let tmp = tempdir().unwrap();
    let plugins_dir = tmp.path().join("plugins");
    let run_dir = tmp.path().join("run");
    let db_path = tmp.path().join("test.db");
    let pool = create_sqlite_pool(&db_path).await.unwrap();
    run_migrations(&pool).await.unwrap();

    let plugin_repo = PluginRepo::new(pool.clone());
    let perms_repo = PluginPermissionsRepo::new(pool.clone());
    let settings_repo = PluginSettingsRepo::new(pool.clone());
    let job_service = JobService::new(pool.clone());

    let supervisor = PluginSupervisor::new(
        &plugins_dir,
        &run_dir,
        plugin_repo,
        perms_repo,
        settings_repo,
        job_service,
    );

    // Start host listener
    supervisor.ensure_host_listener().await.unwrap();

    let host_sock = run_dir.join("host.sock");
    assert!(host_sock.exists(), "host.sock should exist");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(&host_sock).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o660);

        let run_meta = std::fs::metadata(&run_dir).unwrap();
        assert_eq!(run_meta.permissions().mode() & 0o777, 0o750);

        let plugins_run_dir = run_dir.join("plugins");
        assert!(plugins_run_dir.exists(), "plugins_run_dir should exist");
        let dir_meta = std::fs::metadata(&plugins_run_dir).unwrap();
        assert_eq!(dir_meta.permissions().mode() & 0o777, 0o770);
    }
}

#[test]
fn test_host_trusted_plugin_ids_are_fixed() {
    for id in [
        "mop.manga",
        "mop.video",
        "mop.hello",
        "mop.download",
        "mop.torrent",
    ] {
        assert!(
            PluginSupervisor::is_host_trusted(id),
            "expected trusted: {id}"
        );
    }
    for id in [
        "org.example.hello",
        "mop.unknown",
        "mop.download.evil",
        "mop.torrents",
        "",
    ] {
        assert!(
            !PluginSupervisor::is_host_trusted(id),
            "expected untrusted: {id}"
        );
    }
}
