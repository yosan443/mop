use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use librqbit::api::{ApiTorrentListOpts, TorrentIdOrHash};
use librqbit::{
    AddTorrent, AddTorrentOptions, Api, DhtSessionConfig, ListenerMode, ListenerOptions, Magnet,
    Session, SessionOptions, SessionPersistenceConfig, TorrentStatsState,
};
use serde::Serialize;
use serde_json::Value;

use crate::config::TorrentConfig;
use crate::paths::lexiclean;

#[derive(Debug, thiserror::Error)]
pub enum TorrentError {
    #[error("invalid config: {0}")]
    Config(String),
    #[error("invalid parameters: {0}")]
    InvalidParams(String),
    #[error("invalid torrent file: {0}")]
    InvalidTorrentFile(String),
    #[error("session error: {0}")]
    Session(String),
    #[error("path verification failed: {0}")]
    PathVerification(String),
    #[error("torrent URL error: {0}")]
    Fetch(#[from] crate::fetch::FetchError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize)]
pub struct TorrentView {
    pub id: Option<usize>,
    pub info_hash: String,
    pub name: String,
    pub state: String,
    pub progress: u8,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub uploaded_bytes: u64,
    pub download_bps: u64,
    pub upload_bps: u64,
    pub peers: u32,
    pub output_folder: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AddedTorrent {
    pub id: Option<usize>,
    pub info_hash: String,
    pub name: Option<String>,
}

pub enum AddSource {
    Magnet(String),
    TorrentBytes(Vec<u8>),
    TorrentUrl(String),
}

pub fn validate_magnet(magnet: &str) -> Result<(), TorrentError> {
    let trimmed = magnet.trim();
    if trimmed.is_empty() {
        return Err(TorrentError::InvalidParams(
            "magnet link cannot be empty".to_string(),
        ));
    }
    if !trimmed.starts_with("magnet:") {
        return Err(TorrentError::InvalidParams(
            "magnet link must start with 'magnet:'".to_string(),
        ));
    }
    Magnet::parse(trimmed)
        .map_err(|e| TorrentError::InvalidParams(format!("invalid magnet link: {e}")))?;
    Ok(())
}

pub fn parse_torrent_id(value: Option<&Value>) -> Result<TorrentIdOrHash, TorrentError> {
    match value {
        Some(Value::Number(n)) => {
            let raw = n
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .ok_or_else(|| TorrentError::InvalidParams("invalid torrent id".to_string()))?;
            Ok(TorrentIdOrHash::Id(raw))
        }
        Some(Value::String(s)) => TorrentIdOrHash::parse(s.trim())
            .map_err(|e| TorrentError::InvalidParams(format!("invalid torrent id: {e}"))),
        _ => Err(TorrentError::InvalidParams(
            "missing or invalid 'id' parameter".to_string(),
        )),
    }
}

pub const MAX_TORRENT_FILE_BYTES: usize = 10 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct TorrentFileSummary {
    pub name: Option<String>,
    pub trackers: Vec<String>,
}

/// Validate uploaded .torrent bytes and extract display metadata.
pub fn validate_torrent_bytes(bytes: &[u8]) -> Result<TorrentFileSummary, TorrentError> {
    if bytes.is_empty() {
        return Err(TorrentError::InvalidTorrentFile(
            "file is empty".to_string(),
        ));
    }
    if bytes.len() > MAX_TORRENT_FILE_BYTES {
        return Err(TorrentError::InvalidTorrentFile(format!(
            "file exceeds {MAX_TORRENT_FILE_BYTES} bytes"
        )));
    }
    let parsed = librqbit::torrent_from_bytes(bytes)
        .map_err(|e| TorrentError::InvalidTorrentFile(format!("not a valid .torrent file: {e}")))?;
    let name = parsed
        .info
        .data
        .name
        .as_ref()
        .map(|n| String::from_utf8_lossy(n.as_ref()).into_owned())
        .filter(|n| !n.trim().is_empty());
    let mut trackers: Vec<String> = Vec::new();
    if let Some(announce) = parsed.announce.as_ref() {
        trackers.push(String::from_utf8_lossy(announce.as_ref()).into_owned());
    }
    for tier in &parsed.announce_list {
        for tracker in tier {
            trackers.push(String::from_utf8_lossy(tracker.as_ref()).into_owned());
        }
    }
    trackers.retain(|t| !t.trim().is_empty());
    trackers.sort();
    trackers.dedup();
    Ok(TorrentFileSummary { name, trackers })
}

/// Create a librqbit session configured from `cfg`. Directories must already
/// exist; they are never created automatically. `state_dir` stays under the
/// managed root, while `download_dir` may be an existing permitted external
/// directory.
pub async fn create_session(
    cfg: &TorrentConfig,
    root: &Path,
) -> Result<Arc<Session>, TorrentError> {
    cfg.validate_layout_in_root(root)
        .map_err(TorrentError::Config)?;

    let canonical_root = tokio::fs::canonicalize(root).await?;
    let download_dir = tokio::fs::canonicalize(&cfg.download_dir).await?;
    let state_dir = tokio::fs::canonicalize(&cfg.state_dir).await?;
    if !state_dir.starts_with(&canonical_root) {
        return Err(TorrentError::Config(format!(
            "state_dir {} escapes {}",
            state_dir.display(),
            canonical_root.display()
        )));
    }
    if download_dir.starts_with(&state_dir) || state_dir.starts_with(&download_dir) {
        return Err(TorrentError::Config(
            "download_dir and state_dir must not overlap".to_string(),
        ));
    }

    let mut options = SessionOptions {
        persistence: Some(SessionPersistenceConfig::Json {
            folder: Some(state_dir),
        }),
        client_name_and_version: Some(format!("mop-plugin-torrent/{}", env!("CARGO_PKG_VERSION"))),
        ..Default::default()
    };
    options.dht = if cfg.enable_dht {
        Some(DhtSessionConfig {
            bootstrap_addrs: None,
            port: None,
            persistence: None,
        })
    } else {
        None
    };

    let mut listen = ListenerOptions::default();
    listen.listen_addr.set_port(cfg.listen_port);
    listen.mode = if cfg.enable_utp {
        ListenerMode::TcpAndUtp
    } else {
        ListenerMode::TcpOnly
    };
    options.listen = Some(listen);

    Session::new_with_opts(download_dir, options)
        .await
        .map_err(|e| TorrentError::Session(e.to_string()))
}

pub fn list_torrents(session: &Arc<Session>) -> Vec<TorrentView> {
    let api = Api::new(session.clone(), None);
    let list = api.api_torrent_list_ext(ApiTorrentListOpts { with_stats: true });
    list.torrents
        .into_iter()
        .map(|t| {
            let (
                state,
                progress,
                downloaded_bytes,
                total_bytes,
                uploaded_bytes,
                download_bps,
                upload_bps,
                peers,
                error,
            ) = match &t.stats {
                Some(stats) => {
                    let state = match &stats.state {
                        TorrentStatsState::Initializing { paused } => {
                            if *paused {
                                "paused".to_string()
                            } else {
                                "initializing".to_string()
                            }
                        }
                        TorrentStatsState::Live => "running".to_string(),
                        TorrentStatsState::Paused => "paused".to_string(),
                        TorrentStatsState::Error => "error".to_string(),
                    };
                    let progress = if stats.finished {
                        100
                    } else if stats.total_bytes > 0 {
                        ((stats.progress_bytes.min(stats.total_bytes) as f64
                            / stats.total_bytes as f64)
                            * 100.0)
                            .min(100.0) as u8
                    } else {
                        0
                    };
                    let (down_bps, up_bps, peers) = match stats.live.as_ref() {
                        Some(live) => (
                            live.download_speed.as_bytes(),
                            live.upload_speed.as_bytes(),
                            live.snapshot.peer_stats.live,
                        ),
                        None => (0, 0, 0),
                    };
                    (
                        state,
                        progress,
                        stats.progress_bytes,
                        stats.total_bytes,
                        stats.uploaded_bytes,
                        down_bps,
                        up_bps,
                        peers,
                        stats.error.clone(),
                    )
                }
                None => ("unknown".to_string(), 0, 0, 0, 0, 0, 0, 0, None),
            };

            TorrentView {
                id: t.id,
                info_hash: t.info_hash.clone(),
                name: t.name.unwrap_or_else(|| t.info_hash.clone()),
                state,
                progress,
                downloaded_bytes,
                total_bytes,
                uploaded_bytes,
                download_bps,
                upload_bps,
                peers,
                output_folder: t.output_folder,
                error,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct PeerDiagnostics {
    pub queued: u32,
    pub connecting: u32,
    pub live: u32,
    pub live_tcp: u32,
    pub live_utp: u32,
    pub live_socks: u32,
    pub live_seeders: u32,
    pub seen: u32,
    pub dead: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct TorrentDiagnostics {
    pub id: Option<usize>,
    pub info_hash: String,
    pub name: String,
    pub state: String,
    pub output_folder: String,
    pub progress_bytes: u64,
    pub total_bytes: u64,
    pub uploaded_bytes: u64,
    pub error: Option<String>,
    pub peer_stats: Option<PeerDiagnostics>,
}

pub fn torrent_diagnostics(
    session: &Arc<Session>,
    id: TorrentIdOrHash,
) -> Result<TorrentDiagnostics, TorrentError> {
    let handle = session
        .get(id)
        .ok_or_else(|| TorrentError::InvalidParams(format!("torrent '{id}' not found")))?;
    let stats = handle.stats();
    let state = match &stats.state {
        TorrentStatsState::Initializing { paused } if *paused => "paused".to_string(),
        TorrentStatsState::Initializing { .. } => "initializing".to_string(),
        TorrentStatsState::Live => "running".to_string(),
        TorrentStatsState::Paused => "paused".to_string(),
        TorrentStatsState::Error => "error".to_string(),
    };
    let peer_stats = stats.live.as_ref().map(|live| {
        let p = &live.snapshot.peer_stats;
        PeerDiagnostics {
            queued: p.queued,
            connecting: p.connecting,
            live: p.live,
            live_tcp: p.live_tcp,
            live_utp: p.live_utp,
            live_socks: p.live_socks,
            live_seeders: p.live_seeders,
            seen: p.seen,
            dead: p.dead,
        }
    });
    let info_hash = handle.shared().info_hash.as_string();
    Ok(TorrentDiagnostics {
        id: Some(handle.id()),
        name: handle.name().unwrap_or_else(|| info_hash.clone()),
        info_hash,
        state,
        output_folder: handle.output_folder().to_string_lossy().into_owned(),
        progress_bytes: stats.progress_bytes,
        total_bytes: stats.total_bytes,
        uploaded_bytes: stats.uploaded_bytes,
        error: stats.error,
        peer_stats,
    })
}

pub async fn add_torrent(
    session: &Arc<Session>,
    source: AddSource,
) -> Result<AddedTorrent, TorrentError> {
    let options = AddTorrentOptions {
        overwrite: false,
        ..Default::default()
    };
    let add = match source {
        AddSource::Magnet(magnet) => AddTorrent::from_url(magnet),
        AddSource::TorrentBytes(bytes) => AddTorrent::from_bytes(bytes),
        AddSource::TorrentUrl(_) => {
            return Err(TorrentError::InvalidParams(
                "torrent URL must be fetched before adding".to_string(),
            ))
        }
    };
    let api = Api::new(session.clone(), None);
    let resp = api
        .api_add_torrent(add, Some(options))
        .await
        .map_err(|e| TorrentError::Session(e.to_string()))?;
    Ok(AddedTorrent {
        id: resp.id,
        info_hash: resp.details.info_hash,
        name: resp.details.name,
    })
}

pub async fn pause_torrent(
    session: &Arc<Session>,
    id: TorrentIdOrHash,
) -> Result<(), TorrentError> {
    let api = Api::new(session.clone(), None);
    api.api_torrent_action_pause(id)
        .await
        .map_err(|e| TorrentError::Session(e.to_string()))?;
    Ok(())
}

pub async fn resume_torrent(
    session: &Arc<Session>,
    id: TorrentIdOrHash,
) -> Result<(), TorrentError> {
    let api = Api::new(session.clone(), None);
    api.api_torrent_action_start(id)
        .await
        .map_err(|e| TorrentError::Session(e.to_string()))?;
    Ok(())
}

pub async fn remove_torrent(
    session: &Arc<Session>,
    cfg: &TorrentConfig,
    managed_root: &Path,
    id: TorrentIdOrHash,
    delete_files: bool,
) -> Result<(), TorrentError> {
    if delete_files {
        verify_torrent_files_removable(session, cfg, managed_root, id)?;
    }
    let api = Api::new(session.clone(), None);
    if delete_files {
        api.api_torrent_action_delete(id)
            .await
            .map_err(|e| TorrentError::Session(e.to_string()))?;
    } else {
        api.api_torrent_action_forget(id)
            .await
            .map_err(|e| TorrentError::Session(e.to_string()))?;
    }
    Ok(())
}

fn allowed_removal_roots(
    cfg: &TorrentConfig,
    managed_root: &Path,
) -> Result<Vec<PathBuf>, TorrentError> {
    let download_dir = cfg.download_dir.canonicalize().map_err(|e| {
        TorrentError::PathVerification(format!(
            "cannot canonicalize download_dir {}: {e}",
            cfg.download_dir.display()
        ))
    })?;
    let root_canon = managed_root.canonicalize().map_err(|e| {
        TorrentError::PathVerification(format!(
            "cannot canonicalize managed root {}: {e}",
            managed_root.display()
        ))
    })?;

    let mut roots = vec![download_dir];
    // Torrents added before download_dir was customized are persisted with
    // the old managed default output folder. That one legacy root remains
    // removable, but only when it is a real directory inside managed_root.
    let legacy = managed_root.join("output");
    if let Ok(meta) = std::fs::symlink_metadata(&legacy) {
        if !meta.file_type().is_symlink() && meta.is_dir() {
            if let Ok(canon) = legacy.canonicalize() {
                if canon.starts_with(&root_canon) && !roots.contains(&canon) {
                    roots.push(canon);
                }
            }
        }
    }
    Ok(roots)
}

fn select_removal_root<'a>(path: &Path, roots: &'a [PathBuf]) -> Option<&'a Path> {
    roots
        .iter()
        .find(|root| path.starts_with(root))
        .map(PathBuf::as_path)
}

fn verify_relative_file_paths(
    output_folder: &Path,
    relative_files: &[PathBuf],
    allowed_root: &Path,
) -> Result<(), TorrentError> {
    for rel in relative_files {
        if rel.as_os_str().is_empty()
            || !rel.components().all(|c| matches!(c, Component::Normal(_)))
        {
            return Err(TorrentError::PathVerification(format!(
                "torrent contains unsafe relative path: {}",
                rel.display()
            )));
        }
        let candidate = output_folder.join(rel);
        verify_contained_path(&candidate, allowed_root)?;
    }
    Ok(())
}

fn verify_torrent_files_removable(
    session: &Arc<Session>,
    cfg: &TorrentConfig,
    managed_root: &Path,
    id: TorrentIdOrHash,
) -> Result<(), TorrentError> {
    let handle = session
        .get(id)
        .ok_or_else(|| TorrentError::InvalidParams(format!("torrent '{id}' not found")))?;
    let allowed_roots = allowed_removal_roots(cfg, managed_root)?;
    let output_folder = handle.output_folder().canonicalize().map_err(|e| {
        TorrentError::PathVerification(format!(
            "cannot canonicalize torrent output folder {}: {e}",
            handle.output_folder().display()
        ))
    })?;
    let Some(allowed_root) = select_removal_root(&output_folder, &allowed_roots) else {
        let allowed = allowed_roots
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(TorrentError::PathVerification(format!(
            "torrent output folder {} is outside allowed removal roots: {}",
            output_folder.display(),
            allowed
        )));
    };

    let relative_files: Vec<PathBuf> = handle
        .with_metadata(|meta| {
            meta.file_infos
                .iter()
                .map(|f| f.relative_filename.clone())
                .collect::<Vec<_>>()
        })
        .map_err(|e| {
            TorrentError::PathVerification(format!(
                "cannot verify torrent file list while metadata is unresolved: {e}"
            ))
        })?;

    verify_relative_file_paths(&output_folder, &relative_files, allowed_root)
}

pub(crate) fn verify_contained_path(path: &Path, root_canon: &Path) -> Result<(), TorrentError> {
    let normalized = lexiclean(path);
    if !normalized.starts_with(root_canon) {
        return Err(TorrentError::PathVerification(format!(
            "{} escapes {}",
            normalized.display(),
            root_canon.display()
        )));
    }
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(TorrentError::PathVerification(format!(
                "{} is a symlink",
                path.display()
            )));
        }
    }
    let mut cur = path.to_path_buf();
    loop {
        if let Ok(canon) = cur.canonicalize() {
            if !canon.starts_with(root_canon) {
                return Err(TorrentError::PathVerification(format!(
                    "{} resolves to {} outside {}",
                    path.display(),
                    canon.display(),
                    root_canon.display()
                )));
            }
            return Ok(());
        }
        if !cur.pop() {
            return Err(TorrentError::PathVerification(format!(
                "{} has no existing ancestor under {}",
                path.display(),
                root_canon.display()
            )));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_magnet_validation() {
        assert!(
            validate_magnet("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567").is_ok()
        );
        assert!(validate_magnet("").is_err());
        assert!(validate_magnet("http://example.com/a.torrent").is_err());
        assert!(validate_magnet("magnet:?xt=urn:btih:xyz").is_err());
    }

    #[test]
    fn test_parse_torrent_id() {
        let id = parse_torrent_id(Some(&serde_json::json!(7))).unwrap();
        assert!(matches!(id, TorrentIdOrHash::Id(7)));
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let id = parse_torrent_id(Some(&serde_json::json!(hash))).unwrap();
        assert!(matches!(id, TorrentIdOrHash::Hash(_)));
        assert!(parse_torrent_id(None).is_err());
        assert!(parse_torrent_id(Some(&serde_json::json!(true))).is_err());
    }

    #[test]
    fn test_verify_contained_path() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let inside = root.join("sub/file.bin");
        assert!(verify_contained_path(&inside, &root).is_ok());

        let outside = tmp.path().parent().unwrap().join("outside-mop-test-file");
        assert!(verify_contained_path(&outside, &root).is_err());

        #[cfg(unix)]
        {
            let link = root.join("link");
            std::os::unix::fs::symlink(tmp.path().parent().unwrap(), &link).unwrap();
            assert!(verify_contained_path(&link.join("x"), &root).is_err());
            let file_link = root.join("file-link");
            std::os::unix::fs::symlink(&inside, &file_link).unwrap();
            assert!(verify_contained_path(&file_link, &root).is_err());
        }
    }

    fn torrent_config(download_dir: &Path, state_dir: &Path) -> TorrentConfig {
        TorrentConfig {
            download_dir: download_dir.to_path_buf(),
            state_dir: state_dir.to_path_buf(),
            listen_port: 0,
            enable_dht: false,
            enable_utp: true,
            allow_private_networks: true,
            completed_dir: None,
        }
    }

    #[test]
    fn test_removal_roots_allow_current_and_legacy_managed_output() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("torrents");
        let output = root.join("output");
        let state = root.join("state");
        let current = tmp.path().join("current");
        let outside = tmp.path().join("outside");
        for dir in [&output, &state, &current, &outside] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let cfg = torrent_config(&current, &state);
        let roots = allowed_removal_roots(&cfg, &root).unwrap();
        let current_canon = current.canonicalize().unwrap();
        let output_canon = output.canonicalize().unwrap();

        assert_eq!(roots.len(), 2);
        assert_eq!(
            select_removal_root(&current_canon, &roots),
            Some(current_canon.as_path())
        );
        assert_eq!(
            select_removal_root(&output_canon, &roots),
            Some(output_canon.as_path())
        );
        let nested = output.join("nested");
        std::fs::create_dir(&nested).unwrap();
        assert_eq!(
            select_removal_root(&nested.canonicalize().unwrap(), &roots),
            Some(output_canon.as_path())
        );
        assert_eq!(
            select_removal_root(&outside.canonicalize().unwrap(), &roots),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_removal_roots_reject_symlinked_legacy_output() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("torrents");
        let state = root.join("state");
        let current = tmp.path().join("current");
        let outside = tmp.path().join("outside");
        for dir in [&state, &current, &outside] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::os::unix::fs::symlink(&outside, root.join("output")).unwrap();
        let cfg = torrent_config(&current, &state);
        let roots = allowed_removal_roots(&cfg, &root).unwrap();

        assert_eq!(roots, vec![current.canonicalize().unwrap()]);
        let outside_file = outside.join("file.bin");
        std::fs::write(&outside_file, b"x").unwrap();
        assert_eq!(
            select_removal_root(&outside_file.canonicalize().unwrap(), &roots),
            None
        );
    }

    #[test]
    fn test_verify_relative_file_paths_checks_legacy_root_and_escapes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("torrents");
        let output = root.join("output");
        let state = root.join("state");
        let current = tmp.path().join("current");
        for dir in [&output, &state, &current] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let cfg = torrent_config(&current, &state);
        let roots = allowed_removal_roots(&cfg, &root).unwrap();
        let output_canon = output.canonicalize().unwrap();
        let allowed_root = select_removal_root(&output_canon, &roots).unwrap();
        std::fs::write(output.join("file.bin"), b"x").unwrap();

        assert!(verify_relative_file_paths(
            &output_canon,
            &[PathBuf::from("file.bin")],
            allowed_root
        )
        .is_ok());
        assert!(verify_relative_file_paths(
            &output_canon,
            &[PathBuf::from("../escape.bin")],
            allowed_root
        )
        .is_err());
        assert!(verify_relative_file_paths(
            &output_canon,
            &[PathBuf::from("/etc/passwd")],
            allowed_root
        )
        .is_err());

        #[cfg(unix)]
        {
            let outside_file = tmp.path().join("outside.bin");
            std::fs::write(&outside_file, b"x").unwrap();
            std::os::unix::fs::symlink(&outside_file, output.join("link.bin")).unwrap();
            assert!(verify_relative_file_paths(
                &output_canon,
                &[PathBuf::from("link.bin")],
                allowed_root
            )
            .is_err());
        }
    }

    #[tokio::test]
    async fn test_session_creation_and_list_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("torrents");
        std::fs::create_dir_all(root.join("output")).unwrap();
        std::fs::create_dir_all(root.join("state")).unwrap();
        let cfg = TorrentConfig {
            download_dir: root.join("output"),
            state_dir: root.join("state"),
            listen_port: 0,
            enable_dht: false,
            enable_utp: true,
            allow_private_networks: true,
            completed_dir: None,
        };
        let session = create_session(&cfg, &root).await.unwrap();
        assert!(list_torrents(&session).is_empty());
        assert!(pause_torrent(&session, TorrentIdOrHash::Id(999))
            .await
            .is_err());
        session.stop().await;
    }
}
