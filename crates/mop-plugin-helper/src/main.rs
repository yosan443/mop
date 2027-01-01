use mop_core::plugin_helper::{
    PluginStartRequest, PluginStartResponse, PLUGIN_HELPER_SOCKET, PLUGIN_HELPER_SOCKET_ENV,
};
use mop_plugin_helper::{
    build_start_plan, lookup_user, peer_uid_allowed, real_user_can_write, start_transient_unit,
    HelperError, PLUGIN_RUN_DIR,
};
use nix::unistd::{chown, geteuid, Gid, Uid};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tracing::{error, info, warn};

const PLUGINS_ROOT: &str = "/var/lib/mop/plugins";
const MAX_REQUEST_BYTES: usize = 64 * 1024;

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
}

async fn read_request_line(stream: &mut UnixStream) -> Result<Option<String>, HelperError> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(pos) = chunk[..n].iter().position(|b| *b == b'\n') {
            if buf.len() + pos > MAX_REQUEST_BYTES {
                return Err(HelperError::InvalidRequest(
                    "request exceeds maximum size".to_string(),
                ));
            }
            buf.extend_from_slice(&chunk[..pos]);
            break;
        }
        if buf.len() + n > MAX_REQUEST_BYTES {
            return Err(HelperError::InvalidRequest(
                "request exceeds maximum size".to_string(),
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| HelperError::InvalidRequest("request is not valid UTF-8".to_string()))
}

async fn send_response(stream: &mut UnixStream, response: &PluginStartResponse) {
    if let Ok(mut bytes) = serde_json::to_vec(response) {
        bytes.push(b'\n');
        let _ = stream.write_all(&bytes).await;
        let _ = stream.shutdown().await;
    }
}

async fn handle_connection(mut stream: UnixStream, mop_uid: u32) {
    match stream.peer_cred() {
        Ok(cred) if peer_uid_allowed(cred.uid(), mop_uid) => {}
        Ok(cred) => {
            warn!("rejected plugin helper connection from uid {}", cred.uid());
            return;
        }
        Err(e) => {
            warn!("failed to read peer credentials: {e}");
            return;
        }
    }

    let line = match read_request_line(&mut stream).await {
        Ok(Some(line)) => line,
        Ok(None) => return,
        Err(e) => {
            warn!("invalid plugin helper request: {e}");
            send_response(&mut stream, &PluginStartResponse::failure(e.to_string())).await;
            return;
        }
    };
    let request: PluginStartRequest = match serde_json::from_str(&line) {
        Ok(req) => req,
        Err(e) => {
            warn!("failed to parse plugin helper request: {e}");
            send_response(
                &mut stream,
                &PluginStartResponse::failure(format!("invalid request JSON: {e}")),
            )
            .await;
            return;
        }
    };
    info!(
        "start request for plugin '{}' version '{}'",
        request.plugin_id, request.version
    );

    let plan = match build_start_plan(
        &request,
        Path::new(PLUGINS_ROOT),
        Path::new(PLUGIN_RUN_DIR),
        0,
        lookup_user,
        real_user_can_write,
    ) {
        Ok(plan) => plan,
        Err(e) => {
            warn!(
                "rejected plugin start request for '{}': {e}",
                request.plugin_id
            );
            send_response(&mut stream, &PluginStartResponse::failure(e.to_string())).await;
            return;
        }
    };

    match start_transient_unit(&plan).await {
        Ok((unit_name, pid)) => {
            info!("plugin unit '{unit_name}' started with MainPID {pid}");
            send_response(&mut stream, &PluginStartResponse::success(unit_name, pid)).await;
        }
        Err(e) => {
            error!("failed to start plugin unit '{}': {e}", plan.unit_name);
            send_response(&mut stream, &PluginStartResponse::failure(e.to_string())).await;
        }
    }
}

fn prepare_socket_dir(socket_path: &Path, mop_gid: u32) -> Result<(), HelperError> {
    let Some(parent) = socket_path.parent() else {
        return Err(HelperError::InvalidRequest(
            "helper socket path has no parent directory".to_string(),
        ));
    };
    std::fs::create_dir_all(parent)?;
    if socket_path == Path::new(PLUGIN_HELPER_SOCKET) {
        chown(parent, Some(Uid::from_raw(0)), Some(Gid::from_raw(mop_gid))).map_err(|e| {
            HelperError::InvalidInstallation(format!("failed to chown helper socket dir: {e}"))
        })?;
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o750))?;
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    init_logging();
    if geteuid().as_raw() != 0 {
        error!("mop-plugin-helper must run as root");
        std::process::exit(1);
    }
    let Some((mop_uid, mop_gid)) = lookup_user("mop") else {
        error!("required 'mop' user does not exist");
        std::process::exit(1);
    };
    let socket_path = std::env::var(PLUGIN_HELPER_SOCKET_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(PLUGIN_HELPER_SOCKET));
    if let Err(e) = prepare_socket_dir(&socket_path, mop_gid) {
        error!("{e}");
        std::process::exit(1);
    }
    if socket_path.exists() {
        if let Err(e) = std::fs::remove_file(&socket_path) {
            warn!("failed to remove stale helper socket: {e}");
        }
    }
    let listener = match UnixListener::bind(&socket_path) {
        Ok(listener) => listener,
        Err(e) => {
            error!("failed to bind {}: {e}", socket_path.display());
            std::process::exit(1);
        }
    };
    if let Err(e) = chown(
        &socket_path,
        Some(Uid::from_raw(0)),
        Some(Gid::from_raw(mop_gid)),
    ) {
        error!("failed to chown helper socket: {e}");
        std::process::exit(1);
    }
    if let Err(e) = std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o660)) {
        error!("failed to chmod helper socket: {e}");
        std::process::exit(1);
    }
    info!(
        "mop-plugin-helper listening on {} (mop uid {mop_uid})",
        socket_path.display()
    );

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                info!("shutting down mop-plugin-helper");
                break;
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        tokio::spawn(handle_connection(stream, mop_uid));
                    }
                    Err(e) => {
                        warn!("failed to accept helper connection: {e}");
                    }
                }
            }
        }
    }
    let _ = std::fs::remove_file(&socket_path);
}
