use mop_core::plugin_helper::PluginStartRequest;
use mop_plugin_sdk::PluginManifest;
use std::collections::{BTreeSet, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use thiserror::Error;
use tracing::{info, warn};

pub const MOP_IPC_GROUP: &str = "mop-ipc";
pub const PLUGIN_RUN_DIR: &str = "/run/mop/plugins";
pub const HOST_SOCKET_PATH: &str = "/run/mop/host.sock";

#[derive(Debug, Error)]
pub enum HelperError {
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("invalid plugin installation: {0}")]
    InvalidInstallation(String),
    #[error("plugin user not found: {0}")]
    UnknownUser(String),
    #[error("path is not writable by the plugin user: {0}")]
    PathNotWritable(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("systemd error: {0}")]
    Systemd(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartPlan {
    pub plugin_id: String,
    pub unit_name: String,
    pub user_name: String,
    pub uid: u32,
    pub gid: u32,
    pub exec_path: PathBuf,
    pub working_dir: PathBuf,
    pub plugin_socket: PathBuf,
    pub host_socket: PathBuf,
    pub read_write_paths: Vec<String>,
}

pub fn validate_plugin_id(plugin_id: &str) -> Result<(), HelperError> {
    if plugin_id.is_empty() || plugin_id.len() > 128 {
        return Err(HelperError::InvalidRequest(
            "plugin_id must be 1..=128 characters".to_string(),
        ));
    }
    if plugin_id.starts_with('.')
        || plugin_id.starts_with('-')
        || plugin_id.contains("..")
        || !plugin_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(HelperError::InvalidRequest(format!(
            "invalid plugin_id '{plugin_id}'"
        )));
    }
    Ok(())
}

pub fn validate_version(version: &str) -> Result<(), HelperError> {
    if version.is_empty() || version.len() > 64 {
        return Err(HelperError::InvalidRequest(
            "version must be 1..=64 characters".to_string(),
        ));
    }
    if version.starts_with('.')
        || version.contains("..")
        || !version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'))
    {
        return Err(HelperError::InvalidRequest(format!(
            "invalid version '{version}'"
        )));
    }
    Ok(())
}

/// Only the unprivileged mop service user may request plugin starts.
pub fn peer_uid_allowed(peer_uid: u32, expected_mop_uid: u32) -> bool {
    peer_uid == expected_mop_uid
}

pub fn derive_user_name(plugin_id: &str) -> String {
    let sanitized = plugin_id
        .strip_prefix("mop.")
        .unwrap_or(plugin_id)
        .replace('.', "-");
    format!("mop-plugin-{sanitized}")
}

fn require_trusted_metadata(
    path: &Path,
    expected_owner: u32,
    description: &str,
) -> Result<std::fs::Metadata, HelperError> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.uid() != expected_owner {
        return Err(HelperError::InvalidInstallation(format!(
            "{description} is not owned by the expected uid {expected_owner}"
        )));
    }
    if meta.mode() & 0o022 != 0 {
        return Err(HelperError::InvalidInstallation(format!(
            "{description} is group or world writable"
        )));
    }
    Ok(meta)
}

fn validate_directory_chain(
    plugins_root: &Path,
    target: &Path,
    expected_owner: u32,
) -> Result<(), HelperError> {
    let relative = target.strip_prefix(plugins_root).map_err(|_| {
        HelperError::InvalidInstallation("plugin directory escapes plugins root".to_string())
    })?;
    let mut current = plugins_root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return Err(HelperError::InvalidInstallation(
                "plugin directory contains non-normal path components".to_string(),
            ));
        };
        current.push(part);
        require_trusted_metadata(&current, expected_owner, "plugin directory")?;
    }
    Ok(())
}

/// Validate a request against the root-owned plugin tree and produce the fixed
/// systemd unit plan. `user_lookup` resolves a user name to `(uid, gid)` and
/// `is_writable` checks whether that uid/gid may write to a canonical path.
pub fn build_start_plan<U, W>(
    request: &PluginStartRequest,
    plugins_root: &Path,
    plugin_run_dir: &Path,
    expected_owner: u32,
    user_lookup: U,
    is_writable: W,
) -> Result<StartPlan, HelperError>
where
    U: Fn(&str) -> Option<(u32, u32)>,
    W: Fn(&str, u32, u32, &Path) -> bool,
{
    validate_plugin_id(&request.plugin_id)?;
    validate_version(&request.version)?;

    let root_canon = std::fs::canonicalize(plugins_root)?;
    let root_meta = require_trusted_metadata(&root_canon, expected_owner, "plugins root")?;
    if !root_meta.is_dir() {
        return Err(HelperError::InvalidInstallation(
            "plugins root is not a directory".to_string(),
        ));
    }

    let requested_base = plugins_root.join(&request.plugin_id).join(&request.version);
    let base = std::fs::canonicalize(&requested_base).map_err(|e| {
        HelperError::InvalidInstallation(format!(
            "plugin directory {} is unavailable: {e}",
            requested_base.display()
        ))
    })?;
    validate_directory_chain(&root_canon, &base, expected_owner)?;
    let base_meta = require_trusted_metadata(&base, expected_owner, "plugin directory")?;
    if !base_meta.is_dir() {
        return Err(HelperError::InvalidInstallation(
            "plugin path is not a directory".to_string(),
        ));
    }

    let manifest_path = base.join("plugin.toml");
    let manifest_canon = std::fs::canonicalize(&manifest_path)?;
    if manifest_canon.parent() != Some(base.as_path()) {
        return Err(HelperError::InvalidInstallation(
            "plugin.toml must be a regular file inside the plugin directory".to_string(),
        ));
    }
    let manifest_meta =
        require_trusted_metadata(&manifest_canon, expected_owner, "plugin manifest")?;
    if !manifest_meta.is_file() {
        return Err(HelperError::InvalidInstallation(
            "plugin.toml is not a regular file".to_string(),
        ));
    }
    let manifest_content = std::fs::read_to_string(&manifest_canon)?;
    let manifest = PluginManifest::parse_and_validate(&manifest_content)
        .map_err(|e| HelperError::InvalidInstallation(format!("invalid plugin.toml: {e}")))?;
    if manifest.id != request.plugin_id {
        return Err(HelperError::InvalidInstallation(
            "manifest id does not match requested plugin_id".to_string(),
        ));
    }
    if manifest.version != request.version {
        return Err(HelperError::InvalidInstallation(
            "manifest version does not match requested version".to_string(),
        ));
    }
    let backend = manifest.backend.as_ref().ok_or_else(|| {
        HelperError::InvalidInstallation("plugin has no backend executable".to_string())
    })?;
    let exec_raw = base.join(&backend.exec);
    let exec_canon = std::fs::canonicalize(&exec_raw).map_err(|e| {
        HelperError::InvalidInstallation(format!(
            "plugin executable {} is unavailable: {e}",
            exec_raw.display()
        ))
    })?;
    if !exec_canon.starts_with(&base) || exec_canon == base {
        return Err(HelperError::InvalidInstallation(
            "plugin executable escapes the plugin directory".to_string(),
        ));
    }
    let exec_meta = require_trusted_metadata(&exec_canon, expected_owner, "plugin executable")?;
    if !exec_meta.is_file() || exec_meta.mode() & 0o111 == 0 {
        return Err(HelperError::InvalidInstallation(
            "plugin executable is not an executable regular file".to_string(),
        ));
    }

    let user_name = derive_user_name(&request.plugin_id);
    let (uid, gid) =
        user_lookup(&user_name).ok_or_else(|| HelperError::UnknownUser(user_name.clone()))?;
    if uid == 0 {
        return Err(HelperError::UnknownUser(format!(
            "plugin user '{user_name}' must not be root"
        )));
    }

    let mut candidates: Vec<String> = manifest.capabilities.filesystem_write.clone();
    candidates.extend(request.read_write_paths.iter().cloned());

    let mut read_write_paths = BTreeSet::new();
    for raw in &candidates {
        if let Some(path) = normalize_writable_path(raw, &user_name, uid, gid, &is_writable)? {
            read_write_paths.insert(path);
        }
    }
    let run_dir_str = plugin_run_dir.to_string_lossy().to_string();
    if let Some(path) = normalize_writable_path(&run_dir_str, &user_name, uid, gid, &is_writable)? {
        read_write_paths.insert(path);
    } else {
        return Err(HelperError::InvalidInstallation(format!(
            "plugin socket directory {} is missing",
            plugin_run_dir.display()
        )));
    }

    let unit_name = format!("mop-plugin-{}.service", request.plugin_id);
    let plugin_socket = plugin_run_dir.join(format!("{}.sock", request.plugin_id));

    Ok(StartPlan {
        plugin_id: request.plugin_id.clone(),
        unit_name,
        user_name,
        uid,
        gid,
        exec_path: exec_canon,
        working_dir: base,
        plugin_socket,
        host_socket: PathBuf::from(HOST_SOCKET_PATH),
        read_write_paths: read_write_paths.into_iter().collect(),
    })
}

fn normalize_writable_path<W>(
    raw: &str,
    user_name: &str,
    uid: u32,
    gid: u32,
    is_writable: &W,
) -> Result<Option<String>, HelperError>
where
    W: Fn(&str, u32, u32, &Path) -> bool,
{
    if raw.is_empty()
        || raw.len() > 4096
        || raw.trim() != raw
        || raw
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\\'))
    {
        return Err(HelperError::InvalidRequest(
            "invalid read_write_paths entry".to_string(),
        ));
    }
    let path = Path::new(raw);
    if !path.is_absolute() {
        return Err(HelperError::InvalidRequest(format!(
            "read_write_paths entry '{raw}' is not absolute"
        )));
    }
    if path
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::Prefix(_)))
    {
        return Err(HelperError::InvalidRequest(format!(
            "read_write_paths entry '{raw}' contains forbidden components"
        )));
    }
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    let canon = std::fs::canonicalize(path).map_err(|e| {
        HelperError::InvalidRequest(format!("read_write_paths entry '{raw}' is invalid: {e}"))
    })?;
    if canon == Path::new("/") {
        return Err(HelperError::PathNotWritable(
            "root directory is forbidden".to_string(),
        ));
    }
    let meta = std::fs::metadata(&canon)?;
    if !meta.is_dir() {
        return Err(HelperError::InvalidRequest(format!(
            "read_write_paths entry '{raw}' is not a directory"
        )));
    }
    if !is_writable(user_name, uid, gid, &canon) {
        return Err(HelperError::PathNotWritable(canon.display().to_string()));
    }
    let canon_str = canon
        .to_str()
        .ok_or_else(|| HelperError::InvalidRequest("non-UTF-8 path".to_string()))?
        .to_string();
    Ok(Some(canon_str))
}

/// Check write access using the effective credentials and supplementary groups
/// of the plugin user, matching how systemd launches the plugin unit.
///
/// The helper runs a single-threaded Tokio runtime and performs this check
/// without awaiting, so the temporary credential switch cannot race with other
/// request handling.
pub fn real_user_can_write(user_name: &str, uid: u32, gid: u32, path: &Path) -> bool {
    use nix::fcntl::{AtFlags, AT_FDCWD};
    use nix::unistd::{
        faccessat, getegid, geteuid, getgroups, setegid, seteuid, setgroups, AccessFlags, Gid, Uid,
    };

    let orig_euid = geteuid();
    let orig_egid = getegid();
    if orig_euid.as_raw() != 0 {
        warn!("plugin helper must run as root for ACL-aware write checks");
        return false;
    }
    let orig_groups = match getgroups() {
        Ok(groups) => groups,
        Err(e) => {
            warn!("getgroups failed: {e}");
            return false;
        }
    };
    let target_gid = Gid::from_raw(gid);
    let groups: Vec<Gid> = user_groups(user_name, gid)
        .into_iter()
        .map(Gid::from_raw)
        .collect();
    if !groups.contains(&target_gid) {
        return false;
    }

    let switched = setgroups(&groups)
        .and_then(|_| setegid(target_gid))
        .and_then(|_| seteuid(Uid::from_raw(uid)));
    let allowed = if switched.is_ok() {
        // glibc's eaccess() mis-evaluates ACLs on some parent directory
        // configurations when called after seteuid(). Use faccessat() with an
        // explicit AT_EACCESS flag so the check uses the effective credentials.
        faccessat(AT_FDCWD, path, AccessFlags::W_OK, AtFlags::AT_EACCESS).is_ok()
    } else {
        false
    };

    let restore_euid = seteuid(orig_euid);
    let restore_egid = setegid(orig_egid);
    let restore_groups = setgroups(&orig_groups);
    if let Err(e) = restore_euid.and(restore_egid).and(restore_groups) {
        warn!("failed to restore helper credentials: {e}");
        return false;
    }
    allowed
}

pub fn user_gid(group_name: &str) -> Option<u32> {
    use nix::unistd::Group;
    Group::from_name(group_name)
        .ok()
        .flatten()
        .map(|g| g.gid.as_raw())
}

pub fn lookup_user(name: &str) -> Option<(u32, u32)> {
    use nix::unistd::User;
    User::from_name(name)
        .ok()
        .flatten()
        .map(|u| (u.uid.as_raw(), u.gid.as_raw()))
}

/// All group IDs for a user, including the mop-ipc group attached by systemd.
pub fn user_groups(name: &str, primary_gid: u32) -> Vec<u32> {
    use nix::unistd::getgrouplist;
    use std::ffi::CString;

    let mut groups = HashSet::new();
    groups.insert(primary_gid);
    if let Ok(c_name) = CString::new(name) {
        if let Ok(list) = getgrouplist(&c_name, nix::unistd::Gid::from_raw(primary_gid)) {
            for gid in list {
                groups.insert(gid.as_raw());
            }
        }
    }
    if let Some(ipc_gid) = user_gid(MOP_IPC_GROUP) {
        groups.insert(ipc_gid);
    }
    let mut result: Vec<u32> = groups.into_iter().collect();
    result.sort_unstable();
    result
}

async fn clear_stale_unit(conn: &zbus::Connection, unit_name: &str) {
    let loaded: Result<zbus::zvariant::OwnedObjectPath, _> = conn
        .call_method(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "GetUnit",
            &(unit_name,),
        )
        .await
        .and_then(|r| r.body().deserialize());
    if loaded.is_err() {
        return;
    }
    let _: Result<zbus::zvariant::OwnedObjectPath, _> = conn
        .call_method(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "StopUnit",
            &(unit_name, "replace"),
        )
        .await
        .and_then(|r| r.body().deserialize());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        let _: Result<(), _> = conn
            .call_method(
                Some("org.freedesktop.systemd1"),
                "/org/freedesktop/systemd1",
                Some("org.freedesktop.systemd1.Manager"),
                "ResetFailedUnit",
                &(unit_name,),
            )
            .await
            .map(|_| ());
        let still_loaded: Result<zbus::zvariant::OwnedObjectPath, _> = conn
            .call_method(
                Some("org.freedesktop.systemd1"),
                "/org/freedesktop/systemd1",
                Some("org.freedesktop.systemd1.Manager"),
                "GetUnit",
                &(unit_name,),
            )
            .await
            .and_then(|r| r.body().deserialize());
        if still_loaded.is_err() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    warn!("Timed out waiting for stale transient unit '{unit_name}' to unload");
}

/// Start the validated transient unit as root and return `(unit_name, MainPID)`.
pub async fn start_transient_unit(plan: &StartPlan) -> Result<(String, u32), HelperError> {
    let unit_name = plan.unit_name.clone();
    let conn = zbus::Connection::system()
        .await
        .map_err(|e| HelperError::Systemd(format!("failed to connect to system D-Bus: {e}")))?;
    clear_stale_unit(&conn, &unit_name).await;

    let exec_str = plan.exec_path.to_string_lossy().to_string();
    let working_dir_str = plan.working_dir.to_string_lossy().to_string();
    let socket_env = format!("MOP_PLUGIN_SOCKET={}", plan.plugin_socket.display());
    let host_env = format!("MOP_HOST_SOCKET={}", plan.host_socket.display());
    let id_env = format!("MOP_PLUGIN_ID={}", plan.plugin_id);
    let api_env = "MOP_API_VERSION=1".to_string();

    let rw_path_refs: Vec<&str> = plan.read_write_paths.iter().map(String::as_str).collect();
    let desc = format!("mop plugin {}", plan.user_name);
    let mut properties: Vec<(&str, zbus::zvariant::Value)> = vec![
        ("Description", desc.as_str().into()),
        ("Type", "simple".into()),
        ("WorkingDirectory", working_dir_str.as_str().into()),
        (
            "Environment",
            vec![
                socket_env.as_str(),
                host_env.as_str(),
                id_env.as_str(),
                api_env.as_str(),
            ]
            .into(),
        ),
        (
            "ExecStart",
            vec![(exec_str.as_str(), vec![exec_str.as_str()], false)].into(),
        ),
        ("DynamicUser", true.into()),
        ("User", plan.user_name.as_str().into()),
        ("Restart", "no".into()),
    ];
    if !rw_path_refs.is_empty() {
        properties.push(("ReadWritePaths", rw_path_refs.into()));
    }
    if user_gid(MOP_IPC_GROUP).is_some() {
        properties.push(("SupplementaryGroups", vec![MOP_IPC_GROUP].into()));
    }

    let job: zbus::zvariant::OwnedObjectPath = conn
        .call_method(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "StartTransientUnit",
            &(
                &unit_name,
                "replace",
                properties,
                Vec::<(&str, Vec<(&str, zbus::zvariant::Value)>)>::new(),
            ),
        )
        .await
        .map_err(|e| HelperError::Systemd(format!("D-Bus StartTransientUnit call failed: {e}")))?
        .body()
        .deserialize()
        .map_err(|e| HelperError::Systemd(format!("failed to deserialize job path: {e}")))?;
    info!(
        "Started transient unit '{}' with job path '{}'",
        unit_name,
        job.as_str()
    );

    let start = std::time::Instant::now();
    let timeout = std::time::Duration::from_secs(20);
    let mut poll_interval = tokio::time::interval(std::time::Duration::from_millis(50));
    let mut main_pid = None;

    while start.elapsed() < timeout {
        poll_interval.tick().await;
        let unit_path_res: Result<zbus::zvariant::OwnedObjectPath, _> = conn
            .call_method(
                Some("org.freedesktop.systemd1"),
                "/org/freedesktop/systemd1",
                Some("org.freedesktop.systemd1.Manager"),
                "GetUnit",
                &(&unit_name,),
            )
            .await
            .and_then(|r| r.body().deserialize());
        let Ok(unit_path) = unit_path_res else {
            continue;
        };
        if let Ok(reply) = conn
            .call_method(
                Some("org.freedesktop.systemd1"),
                unit_path.as_ref(),
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.freedesktop.systemd1.Unit", "ActiveState"),
            )
            .await
        {
            if let Ok(val) = reply.body().deserialize::<zbus::zvariant::OwnedValue>() {
                if String::try_from(val).is_ok_and(|state| state == "failed") {
                    let _: Result<zbus::zvariant::OwnedObjectPath, _> = conn
                        .call_method(
                            Some("org.freedesktop.systemd1"),
                            "/org/freedesktop/systemd1",
                            Some("org.freedesktop.systemd1.Manager"),
                            "StopUnit",
                            &(unit_name.as_str(), "replace"),
                        )
                        .await
                        .and_then(|r| r.body().deserialize());
                    return Err(HelperError::Systemd(format!(
                        "transient unit '{unit_name}' entered failed state"
                    )));
                }
            }
        }
        if let Ok(reply) = conn
            .call_method(
                Some("org.freedesktop.systemd1"),
                unit_path.as_ref(),
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.freedesktop.systemd1.Service", "MainPID"),
            )
            .await
        {
            if let Ok(val) = reply.body().deserialize::<zbus::zvariant::OwnedValue>() {
                if let Ok(pid) = u32::try_from(val) {
                    if pid > 0 {
                        info!("Retrieved MainPID {pid} for transient unit '{unit_name}'");
                        main_pid = Some(pid);
                        break;
                    }
                }
            }
        }
    }

    let Some(pid) = main_pid else {
        warn!("Timed out waiting for MainPID of transient unit '{unit_name}', stopping unit");
        let _: Result<zbus::zvariant::OwnedObjectPath, _> = conn
            .call_method(
                Some("org.freedesktop.systemd1"),
                "/org/freedesktop/systemd1",
                Some("org.freedesktop.systemd1.Manager"),
                "StopUnit",
                &(unit_name.as_str(), "replace"),
            )
            .await
            .and_then(|r| r.body().deserialize());
        return Err(HelperError::Systemd(format!(
            "timed out waiting for MainPID of transient unit '{unit_name}'"
        )));
    };

    Ok((unit_name, pid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn write_plugin(root: &Path, id: &str, version: &str, exec_mode: u32) -> PathBuf {
        let id_dir = root.join(id);
        let base = id_dir.join(version);
        fs::create_dir_all(&base).unwrap();
        let dir_mode = fs::Permissions::from_mode(0o755);
        fs::set_permissions(root, dir_mode.clone()).unwrap();
        fs::set_permissions(&id_dir, dir_mode.clone()).unwrap();
        fs::set_permissions(&base, dir_mode).unwrap();
        let manifest = format!(
            r#"id = "{}"
name = "Test"
version = "{}"
api_version = "1"

[backend]
exec = "plugin-bin"

[capabilities]
filesystem_write = []
"#,
            id, version
        );
        let manifest_path = base.join("plugin.toml");
        fs::write(&manifest_path, manifest).unwrap();
        fs::set_permissions(&manifest_path, fs::Permissions::from_mode(0o644)).unwrap();
        let exec = base.join("plugin-bin");
        fs::write(&exec, b"#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&exec, fs::Permissions::from_mode(exec_mode)).unwrap();
        base
    }

    fn request(id: &str, version: &str, paths: &[&str]) -> PluginStartRequest {
        PluginStartRequest {
            plugin_id: id.to_string(),
            version: version.to_string(),
            read_write_paths: paths.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn owner() -> u32 {
        nix::unistd::geteuid().as_raw()
    }

    fn run_dir_for(root: &Path) -> PathBuf {
        let run_dir = root.parent().unwrap().join("run-plugins");
        fs::create_dir_all(&run_dir).unwrap();
        fs::set_permissions(&run_dir, fs::Permissions::from_mode(0o755)).unwrap();
        run_dir
    }

    #[test]
    fn only_mop_uid_is_allowed_to_connect() {
        assert!(peer_uid_allowed(1000, 1000));
        assert!(!peer_uid_allowed(0, 1000));
        assert!(!peer_uid_allowed(1001, 1000));
    }

    #[test]
    fn rejects_invalid_plugin_ids_and_versions() {
        for bad in ["", "../etc", "a/b", ".hidden", "-x", "a..b", "bad id"] {
            assert!(validate_plugin_id(bad).is_err(), "id should fail: {bad}");
        }
        for bad in ["", "..", "../1", ".1", "1/2", "1 2"] {
            assert!(validate_version(bad).is_err(), "version should fail: {bad}");
        }
        assert!(validate_plugin_id("mop.manga").is_ok());
        assert!(validate_version("1.2.3").is_ok());
    }

    #[test]
    fn rejects_path_traversal_in_request_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("plugins");
        fs::create_dir_all(&root).unwrap();
        write_plugin(&root, "mop.test", "1.0.0", 0o755);
        let run_dir = run_dir_for(&root);
        for path in ["../escape", "relative", "/", "/tmp/bad path"] {
            let request = request("mop.test", "1.0.0", &[path]);
            let err = build_start_plan(
                &request,
                &root,
                &run_dir,
                owner(),
                |_| Some((1000, 1000)),
                |_, _, _, _| true,
            );
            assert!(
                matches!(
                    err,
                    Err(HelperError::InvalidRequest(_)) | Err(HelperError::PathNotWritable(_))
                ),
                "path {path} should be rejected, got {err:?}"
            );
        }
    }

    #[test]
    fn rejects_plugin_executable_not_owned_by_trusted_owner() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("plugins");
        write_plugin(&root, "mop.test", "1.0.0", 0o755);
        let bad_owner = owner().wrapping_add(1);
        let req = request("mop.test", "1.0.0", &[]);
        let run_dir = run_dir_for(&root);
        let result = build_start_plan(
            &req,
            &root,
            &run_dir,
            bad_owner,
            |_| Some((1000, 1000)),
            |_, _, _, _| true,
        );
        assert!(matches!(result, Err(HelperError::InvalidInstallation(_))));
    }

    #[test]
    fn rejects_non_executable_plugin_binary() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("plugins");
        write_plugin(&root, "mop.test", "1.0.0", 0o644);
        let req = request("mop.test", "1.0.0", &[]);
        let run_dir = run_dir_for(&root);
        let result = build_start_plan(
            &req,
            &root,
            &run_dir,
            owner(),
            |_| Some((1000, 1000)),
            |_, _, _, _| true,
        );
        assert!(matches!(result, Err(HelperError::InvalidInstallation(_))));
    }

    #[test]
    fn rejects_symlink_escape_for_plugin_directory() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("plugins");
        fs::create_dir_all(&root).unwrap();
        let outside = dir.path().join("outside");
        write_plugin(&outside, "mop.test", "1.0.0", 0o755);
        std::os::unix::fs::symlink(outside.join("mop.test"), root.join("mop.test")).unwrap();
        let req = request("mop.test", "1.0.0", &[]);
        let run_dir = run_dir_for(&root);
        let result = build_start_plan(
            &req,
            &root,
            &run_dir,
            owner(),
            |_| Some((1000, 1000)),
            |_, _, _, _| true,
        );
        assert!(matches!(result, Err(HelperError::InvalidInstallation(_))));
    }

    #[test]
    fn rejects_root_write_path_and_allows_normal_directory() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("plugins");
        let allowed_dir = dir.path().join("data");
        fs::create_dir_all(&allowed_dir).unwrap();
        write_plugin(&root, "mop.test", "1.0.0", 0o755);

        let req = request("mop.test", "1.0.0", &["/"]);
        let run_dir = run_dir_for(&root);
        let result = build_start_plan(
            &req,
            &root,
            &run_dir,
            owner(),
            |_| Some((1000, 1000)),
            |_, _, _, _| true,
        );
        assert!(
            matches!(result, Err(HelperError::PathNotWritable(_))),
            "root path should be rejected, got {result:?}"
        );

        let allowed_str = allowed_dir.to_string_lossy().to_string();
        let req = request("mop.test", "1.0.0", &[allowed_str.as_str()]);
        let plan = build_start_plan(
            &req,
            &root,
            &run_dir,
            owner(),
            |_| Some((1000, 1000)),
            |_, _, _, _| true,
        );
        assert!(plan.is_ok(), "normal directory should be allowed: {plan:?}");
    }

    #[test]
    fn rejects_write_path_not_writable_by_plugin_user() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("plugins");
        let denied_dir = dir.path().join("denied");
        fs::create_dir_all(&denied_dir).unwrap();
        write_plugin(&root, "mop.test", "1.0.0", 0o755);
        let denied_str = denied_dir.to_string_lossy().to_string();
        let req = request("mop.test", "1.0.0", &[denied_str.as_str()]);
        let run_dir = run_dir_for(&root);
        let result = build_start_plan(
            &req,
            &root,
            &run_dir,
            owner(),
            |_| Some((1000, 1000)),
            |_, _, _, _| false,
        );
        assert!(
            matches!(result, Err(HelperError::PathNotWritable(_))),
            "unwritable path should be rejected, got {result:?}"
        );
    }

    #[test]
    fn rejects_unknown_or_root_plugin_user() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("plugins");
        write_plugin(&root, "mop.test", "1.0.0", 0o755);
        write_plugin(&root, "mop.test", "1.0.0", 0o755);
        let req = request("mop.test", "1.0.0", &[]);
        let run_dir = run_dir_for(&root);
        let unknown = build_start_plan(&req, &root, &run_dir, owner(), |_| None, |_, _, _, _| true);
        assert!(
            matches!(unknown, Err(HelperError::UnknownUser(_))),
            "unknown user should be rejected, got {unknown:?}"
        );
        let root_user = build_start_plan(
            &req,
            &root,
            &run_dir,
            owner(),
            |_| Some((0, 0)),
            |_, _, _, _| true,
        );
        assert!(
            matches!(root_user, Err(HelperError::UnknownUser(_))),
            "root user should be rejected, got {root_user:?}"
        );
    }
}
