use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;
use url::Url;

use mop_plugin_sdk::path_policy::validate_existing_dir;

use crate::config::DownloadConfig;

const MAX_REDIRECTS: usize = 10;
const MAX_FILENAME_BYTES: usize = 255;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(300);

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("download canceled")]
    Canceled,
    #[error("invalid config: {0}")]
    InvalidConfig(String),
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("invalid filename: {0}")]
    InvalidFilename(String),
    #[error("HTTP error: {0}")]
    Http(String),
    #[error("file too large: limit {limit} bytes, got {actual} bytes")]
    TooLarge { limit: u64, actual: u64 },
    #[error("destination already exists: {0}")]
    AlreadyExists(String),
    #[error("path escapes download directory: {0}")]
    EscapesRoot(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("HTTP client error: {0}")]
    Reqwest(#[from] reqwest::Error),
}

/// Download `raw_url` into `cfg.download_dir`, which must live under the
/// production root `/var/lib/mop/downloads`.
pub async fn download_url<F>(
    cfg: &DownloadConfig,
    raw_url: &str,
    explicit_filename: Option<&str>,
    cancel: &AtomicBool,
    progress: F,
) -> Result<(PathBuf, u64), DownloadError>
where
    F: Fn(u64, Option<u64>),
{
    download_url_with_root(cfg, None, raw_url, explicit_filename, cancel, progress).await
}

/// Download implementation with an optional allowed root restriction.
pub async fn download_url_with_root<F>(
    cfg: &DownloadConfig,
    allowed_root: Option<&Path>,
    raw_url: &str,
    explicit_filename: Option<&str>,
    cancel: &AtomicBool,
    progress: F,
) -> Result<(PathBuf, u64), DownloadError>
where
    F: Fn(u64, Option<u64>),
{
    let start_url = validate_url(raw_url, cfg.allow_private_networks).await?;
    let max_bytes = cfg.max_file_size_bytes();
    let idle_timeout = Duration::from_secs(cfg.timeout_secs.max(1));

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(30))
        .user_agent(concat!("mop-plugin-download/", env!("CARGO_PKG_VERSION")))
        .build()?;

    let mut current = start_url;
    let mut response = None;

    for hop in 0..=MAX_REDIRECTS {
        if cancel.load(Ordering::SeqCst) {
            return Err(DownloadError::Canceled);
        }
        let resp = client.get(current.clone()).send().await?;
        if resp.status().is_redirection() {
            if hop == MAX_REDIRECTS {
                return Err(DownloadError::Http(format!(
                    "too many redirects (limit {MAX_REDIRECTS})"
                )));
            }
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    DownloadError::Http("redirect response without Location header".to_string())
                })?;
            let next = current.join(location).map_err(|e| {
                DownloadError::Http(format!("invalid redirect location '{location}': {e}"))
            })?;
            current = validate_url(next.as_str(), cfg.allow_private_networks).await?;
            continue;
        }
        if !resp.status().is_success() {
            return Err(DownloadError::Http(format!(
                "unexpected HTTP status {}",
                resp.status()
            )));
        }
        response = Some(resp);
        break;
    }

    let resp =
        response.ok_or_else(|| DownloadError::Http("no HTTP response received".to_string()))?;

    let total_hint = resp.content_length();
    if let Some(total) = total_hint {
        if total > max_bytes {
            return Err(DownloadError::TooLarge {
                limit: max_bytes,
                actual: total,
            });
        }
    }

    let content_disposition = resp
        .headers()
        .get(reqwest::header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok());
    let filename = resolve_filename(explicit_filename, content_disposition, &current)?;

    let download_dir =
        validate_existing_dir(&cfg.download_dir).map_err(DownloadError::InvalidConfig)?;
    if let Some(root) = allowed_root {
        let canonical_root = validate_existing_dir(root).map_err(DownloadError::InvalidConfig)?;
        if !download_dir.starts_with(&canonical_root) {
            return Err(DownloadError::EscapesRoot(format!(
                "{} is outside {}",
                download_dir.display(),
                canonical_root.display()
            )));
        }
    }

    let dest = download_dir.join(&filename);
    match tokio::fs::symlink_metadata(&dest).await {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(DownloadError::EscapesRoot(format!(
                    "destination {} is a symlink",
                    dest.display()
                )));
            }
            if !cfg.overwrite {
                return Err(DownloadError::AlreadyExists(dest.display().to_string()));
            }
            if meta.is_dir() {
                return Err(DownloadError::AlreadyExists(format!(
                    "{} is a directory",
                    dest.display()
                )));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(DownloadError::Io(e)),
    }

    let part = download_dir.join(format!(".part-{}", ulid::Ulid::new()));
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part)
        .await?;

    let write_result = write_stream(
        resp,
        &mut file,
        max_bytes,
        total_hint,
        idle_timeout,
        cancel,
        &progress,
    )
    .await;

    let downloaded = match write_result {
        Ok(n) => n,
        Err(e) => {
            drop(file);
            let _ = tokio::fs::remove_file(&part).await;
            return Err(e);
        }
    };

    if let Err(e) = finalize_file(&mut file).await {
        drop(file);
        let _ = tokio::fs::remove_file(&part).await;
        return Err(e);
    }
    drop(file);

    // Re-check the destination immediately before the atomic rename.
    match tokio::fs::symlink_metadata(&dest).await {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                let _ = tokio::fs::remove_file(&part).await;
                return Err(DownloadError::EscapesRoot(format!(
                    "destination {} is a symlink",
                    dest.display()
                )));
            }
            if !cfg.overwrite || meta.is_dir() {
                let _ = tokio::fs::remove_file(&part).await;
                return Err(DownloadError::AlreadyExists(dest.display().to_string()));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(DownloadError::Io(e));
        }
    }

    if let Err(e) = tokio::fs::rename(&part, &dest).await {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(DownloadError::Io(e));
    }

    progress(downloaded, Some(total_hint.unwrap_or(downloaded)));
    Ok((dest, downloaded))
}

async fn write_stream<F>(
    resp: reqwest::Response,
    file: &mut tokio::fs::File,
    max_bytes: u64,
    total_hint: Option<u64>,
    idle_timeout: Duration,
    cancel: &AtomicBool,
    progress: &F,
) -> Result<u64, DownloadError>
where
    F: Fn(u64, Option<u64>),
{
    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    let mut last_report: Option<Instant> = None;
    let mut last_percent: Option<u8> = None;
    let mut last_data = Instant::now();
    let cancel_check_interval = idle_timeout.min(Duration::from_secs(1));

    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(DownloadError::Canceled);
        }

        let next = match tokio::time::timeout(cancel_check_interval, stream.next()).await {
            Err(_) => {
                if last_data.elapsed() >= idle_timeout {
                    return Err(DownloadError::Http(format!(
                        "timed out after {}s without receiving data",
                        idle_timeout.as_secs()
                    )));
                }
                continue;
            }
            Ok(next) => next,
        };
        let Some(chunk) = next else {
            break;
        };
        let chunk = chunk?;
        last_data = Instant::now();

        downloaded =
            downloaded
                .checked_add(chunk.len() as u64)
                .ok_or_else(|| DownloadError::TooLarge {
                    limit: max_bytes,
                    actual: u64::MAX,
                })?;
        if downloaded > max_bytes {
            return Err(DownloadError::TooLarge {
                limit: max_bytes,
                actual: downloaded,
            });
        }

        file.write_all(&chunk).await?;

        let percent = total_hint.map(|total| {
            if total == 0 {
                100
            } else {
                ((downloaded.min(total) as f64 / total as f64) * 100.0).min(100.0) as u8
            }
        });
        let due = last_report
            .map(|at| at.elapsed() >= PROGRESS_INTERVAL)
            .unwrap_or(true);
        if due || percent != last_percent {
            progress(downloaded, total_hint);
            last_report = Some(Instant::now());
            last_percent = percent;
        }
    }

    Ok(downloaded)
}

async fn finalize_file(file: &mut tokio::fs::File) -> Result<(), DownloadError> {
    file.flush().await?;
    file.sync_all().await?;
    Ok(())
}

/// Validate a URL, including scheme, credentials, and destination addresses.
pub async fn validate_url(raw: &str, allow_private_networks: bool) -> Result<Url, DownloadError> {
    let url = Url::parse(raw).map_err(|e| DownloadError::InvalidUrl(e.to_string()))?;
    validate_parsed_url(url, allow_private_networks).await
}

async fn validate_parsed_url(url: Url, allow_private_networks: bool) -> Result<Url, DownloadError> {
    match url.scheme() {
        "http" | "https" => {}
        other => {
            return Err(DownloadError::InvalidUrl(format!(
                "unsupported scheme '{other}'"
            )))
        }
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(DownloadError::InvalidUrl(
            "URL credentials are not allowed".to_string(),
        ));
    }
    let host = url
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| DownloadError::InvalidUrl("URL has no host".to_string()))?;
    let host_clean = host.trim_start_matches('[').trim_end_matches(']');

    if let Ok(ip) = host_clean.parse::<IpAddr>() {
        check_ip(ip, allow_private_networks)?;
    } else {
        let port = url.port_or_known_default().unwrap_or(80);
        let addrs: Vec<_> = tokio::net::lookup_host((host_clean, port))
            .await
            .map_err(|e| {
                DownloadError::InvalidUrl(format!("failed to resolve host '{host}': {e}"))
            })?
            .collect();
        if addrs.is_empty() {
            return Err(DownloadError::InvalidUrl(format!(
                "host '{host}' resolved to no addresses"
            )));
        }
        for addr in addrs {
            check_ip(addr.ip(), allow_private_networks)?;
        }
    }

    Ok(url)
}

fn check_ip(ip: IpAddr, allow_private_networks: bool) -> Result<(), DownloadError> {
    let reason = match ip {
        IpAddr::V4(v4) => classify_v4(v4, allow_private_networks),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => classify_v4(v4, allow_private_networks),
            None => classify_v6(v6, allow_private_networks),
        },
    };
    if let Some(reason) = reason {
        return Err(DownloadError::InvalidUrl(format!(
            "destination address {ip} is not allowed ({reason})"
        )));
    }
    Ok(())
}

fn classify_v4(ip: Ipv4Addr, allow_private: bool) -> Option<&'static str> {
    let o = ip.octets();
    if ip == Ipv4Addr::UNSPECIFIED {
        return Some("unspecified address");
    }
    if ip == Ipv4Addr::BROADCAST {
        return Some("broadcast address");
    }
    if ip.is_multicast() {
        return Some("multicast address");
    }
    if ip.is_link_local() {
        return Some("link-local address");
    }
    if !allow_private {
        if ip.is_loopback() {
            return Some("loopback address");
        }
        if ip.is_private() {
            return Some("private address");
        }
        if o[0] == 0 {
            return Some("current network address");
        }
        if o[0] == 100 && (o[1] & 0xc0) == 64 {
            return Some("carrier-grade NAT address");
        }
        if o[0] == 198 && (o[1] & 0xfe) == 18 {
            return Some("benchmarking address");
        }
    }
    None
}

fn classify_v6(ip: Ipv6Addr, allow_private: bool) -> Option<&'static str> {
    let seg = ip.segments();
    if ip == Ipv6Addr::UNSPECIFIED {
        return Some("unspecified address");
    }
    if ip.is_multicast() {
        return Some("multicast address");
    }
    if (seg[0] & 0xffc0) == 0xfe80 {
        return Some("link-local address");
    }
    if !allow_private {
        if ip.is_loopback() {
            return Some("loopback address");
        }
        if (seg[0] & 0xfe00) == 0xfc00 {
            return Some("unique local address");
        }
    }
    None
}

/// Validate a single filename component.
pub fn validate_filename(name: &str) -> Result<String, DownloadError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(DownloadError::InvalidFilename(
            "filename cannot be empty".to_string(),
        ));
    }
    if trimmed == "." || trimmed == ".." {
        return Err(DownloadError::InvalidFilename(format!(
            "filename '{trimmed}' is not allowed"
        )));
    }
    if trimmed.len() > MAX_FILENAME_BYTES {
        return Err(DownloadError::InvalidFilename(format!(
            "filename exceeds {MAX_FILENAME_BYTES} bytes"
        )));
    }
    if trimmed
        .chars()
        .any(|c| c == '/' || c == '\\' || c == '\0' || c.is_control())
    {
        return Err(DownloadError::InvalidFilename(format!(
            "filename contains forbidden characters: {trimmed:?}"
        )));
    }
    Ok(trimmed.to_string())
}

/// Resolve the destination filename from the explicit override, the
/// Content-Disposition header, the URL path, or a generated fallback.
pub fn resolve_filename(
    explicit: Option<&str>,
    content_disposition: Option<&str>,
    url: &Url,
) -> Result<String, DownloadError> {
    if let Some(explicit) = explicit {
        return validate_filename(explicit);
    }

    if let Some(header) = content_disposition {
        if let Some(name) = content_disposition_filename(header) {
            if let Ok(valid) = validate_filename(&name) {
                return Ok(valid);
            }
        }
    }

    if let Some(name) = url_filename(url) {
        if let Ok(valid) = validate_filename(&name) {
            return Ok(valid);
        }
    }

    Ok(format!("download-{}", ulid::Ulid::new()))
}

fn url_filename(url: &Url) -> Option<String> {
    let segment = url.path_segments()?.rfind(|segment| !segment.is_empty())?;
    percent_decode(segment)
}

pub fn content_disposition_filename(header: &str) -> Option<String> {
    let mut plain: Option<String> = None;
    let mut extended: Option<String> = None;

    for part in split_header_params(header) {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.eq_ignore_ascii_case("filename*") {
            extended = parse_extended_filename(value);
        } else if key.eq_ignore_ascii_case("filename") {
            let value = unquote_header_value(value.trim());
            if !value.is_empty() {
                plain = Some(value);
            }
        }
    }

    extended.or(plain)
}

fn split_header_params(header: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = header.as_bytes();
    let mut start = 0;
    let mut in_quotes = false;
    let mut escaped = false;

    for (i, &b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if b == b'\\' && in_quotes {
            escaped = true;
            continue;
        }
        if b == b'"' {
            in_quotes = !in_quotes;
        } else if b == b';' && !in_quotes {
            parts.push(header[start..i].trim());
            start = i + 1;
        }
    }
    parts.push(header[start..].trim());
    parts
}

fn unquote_header_value(value: &str) -> String {
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        let inner = &value[1..value.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut escaped = false;
        for ch in inner.chars() {
            if escaped {
                out.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else {
                out.push(ch);
            }
        }
        out
    } else {
        value.to_string()
    }
}

fn parse_extended_filename(value: &str) -> Option<String> {
    let value = unquote_header_value(value.trim());
    let mut split = value.splitn(3, '\'');
    let charset = split.next()?;
    let _language = split.next()?;
    let encoded = split.next()?;
    if !charset.eq_ignore_ascii_case("utf-8") {
        return None;
    }
    percent_decode(encoded)
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2])) {
                out.push(high * 16 + low);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Test helper kept as a root-restricted variant.
#[cfg(test)]
pub async fn download_url_in_root<F>(
    cfg: &DownloadConfig,
    allowed_root: &Path,
    raw_url: &str,
    explicit_filename: Option<&str>,
    cancel: &AtomicBool,
    progress: F,
) -> Result<(PathBuf, u64), DownloadError>
where
    F: Fn(u64, Option<u64>),
{
    download_url_with_root(
        cfg,
        Some(allowed_root),
        raw_url,
        explicit_filename,
        cancel,
        progress,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::header;
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    use axum::Router;

    async fn spawn_server(router: Router) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        (format!("http://{addr}"), handle)
    }

    fn test_config(dir: &Path) -> DownloadConfig {
        DownloadConfig {
            download_dir: dir.to_path_buf(),
            overwrite: false,
            max_file_size_mib: 1,
            allow_private_networks: true,
            timeout_secs: 5,
        }
    }

    #[test]
    fn test_filename_validation_and_resolution() {
        assert_eq!(validate_filename(" file.zip ").unwrap(), "file.zip");
        for bad in ["", ".", "..", "a/b", "a\\b", "a\0b", "a\nb"] {
            assert!(validate_filename(bad).is_err(), "expected reject: {bad:?}");
        }
        let too_long = "a".repeat(256);
        assert!(validate_filename(&too_long).is_err());

        let url = Url::parse("https://example.com/files/archive%20one.zip?x=1").unwrap();
        assert_eq!(
            resolve_filename(None, None, &url).unwrap(),
            "archive one.zip"
        );
        assert_eq!(
            resolve_filename(Some("custom.zip"), None, &url).unwrap(),
            "custom.zip"
        );
        assert!(resolve_filename(Some("../evil.zip"), None, &url).is_err());

        // Unsafe URL/header names fall through to the generated fallback.
        let unsafe_url = Url::parse("https://example.com/..%2Fevil").unwrap();
        let generated = resolve_filename(None, None, &unsafe_url).unwrap();
        assert!(generated.starts_with("download-"));

        let header = r#"attachment; filename="fallback.zip"; filename*=UTF-8''%E3%83%95%E3%82%A1%E3%82%A4%E3%83%AB.zip"#;
        assert_eq!(
            content_disposition_filename(header).as_deref(),
            Some("ファイル.zip")
        );
        let quoted = r#"attachment; filename="two words.zip""#;
        assert_eq!(
            content_disposition_filename(quoted).as_deref(),
            Some("two words.zip")
        );
        let malformed = r#"attachment; filename="../evil.zip""#;
        let resolved = resolve_filename(None, Some(malformed), &url).unwrap();
        assert_eq!(resolved, "archive one.zip");
    }

    #[tokio::test]
    async fn test_url_validation_rules() {
        assert!(validate_url("http://127.0.0.1/file.zip", false)
            .await
            .is_err());
        assert!(validate_url("http://127.0.0.1/file.zip", true)
            .await
            .is_ok());
        assert!(validate_url("http://10.0.0.5/file.zip", false)
            .await
            .is_err());
        assert!(validate_url("http://10.0.0.5/file.zip", true).await.is_ok());
        // Link-local (cloud metadata) must stay blocked even when private
        // networks are allowed.
        assert!(
            validate_url("http://169.254.169.254/latest/meta-data", true)
                .await
                .is_err()
        );
        assert!(validate_url("http://[::1]/file.zip", false).await.is_err());
        assert!(validate_url("http://[fe80::1]/file.zip", true)
            .await
            .is_err());
        assert!(validate_url("ftp://example.com/file.zip", true)
            .await
            .is_err());
        assert!(validate_url("http://user:pass@example.com/file.zip", true)
            .await
            .is_err());
        assert!(validate_url("http://example.com/file.zip", false)
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn test_download_success_redirect_and_cleanup() {
        async fn file_zip() -> impl IntoResponse {
            (
                [(
                    header::CONTENT_DISPOSITION,
                    r#"attachment; filename="sample.zip""#,
                )],
                b"PK\x03\x04sample".to_vec(),
            )
        }

        let router = Router::new()
            .route("/file.zip", get(file_zip))
            .route(
                "/redirect",
                get(|| async { axum::response::Redirect::temporary("/file.zip") }),
            )
            .route(
                "/loop",
                get(|| async { axum::response::Redirect::temporary("/loop") }),
            )
            .route("/too-big", get(|| async { vec![0u8; 1024 * 1024 + 1] }));

        let (base, _handle) = spawn_server(router).await;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("allowed");
        let dir = root.join("sub");
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = test_config(&dir);
        let cancel = AtomicBool::new(false);

        let (path, bytes) = download_url_in_root(
            &cfg,
            &root,
            &format!("{base}/redirect"),
            None,
            &cancel,
            |_, _| {},
        )
        .await
        .unwrap();
        assert_eq!(bytes, 10);
        assert_eq!(path, dir.canonicalize().unwrap().join("sample.zip"));
        assert_eq!(std::fs::read(&path).unwrap(), b"PK\x03\x04sample");

        // No partial files should remain after success.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".part-"))
            .collect();
        assert!(leftovers.is_empty());

        // Existing destination is not overwritten by default.
        let err = download_url_in_root(
            &cfg,
            &root,
            &format!("{base}/file.zip"),
            None,
            &cancel,
            |_, _| {},
        )
        .await
        .unwrap_err();
        assert!(matches!(err, DownloadError::AlreadyExists(_)));
        assert_eq!(std::fs::read(&path).unwrap(), b"PK\x03\x04sample");

        // Overwrite mode replaces atomically.
        let mut overwrite_cfg = cfg.clone();
        overwrite_cfg.overwrite = true;
        let (_, bytes) = download_url_in_root(
            &overwrite_cfg,
            &root,
            &format!("{base}/file.zip"),
            Some("sample.zip"),
            &cancel,
            |_, _| {},
        )
        .await
        .unwrap();
        assert_eq!(bytes, 10);

        // Oversized downloads fail and leave no partial files.
        let err = download_url_in_root(
            &cfg,
            &root,
            &format!("{base}/too-big"),
            Some("big.bin"),
            &cancel,
            |_, _| {},
        )
        .await
        .unwrap_err();
        assert!(matches!(err, DownloadError::TooLarge { .. }));
        assert!(!dir.join("big.bin").exists());
        assert!(!dir.join(".part-anything").exists());
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".part-"))
            .collect();
        assert!(leftovers.is_empty());

        // Redirect loop hits the redirect limit.
        let err = download_url_in_root(
            &cfg,
            &root,
            &format!("{base}/loop"),
            Some("loop.bin"),
            &cancel,
            |_, _| {},
        )
        .await
        .unwrap_err();
        assert!(matches!(err, DownloadError::Http(_)));
    }

    #[tokio::test]
    async fn test_download_cancel_removes_partial_and_rejects_escape() {
        let router = Router::new().route(
            "/slow",
            get(|| async {
                let stream = futures_util::stream::iter(vec![
                    Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"chunk")),
                    Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"chunk")),
                ]);
                Response::builder()
                    .header(header::CONTENT_LENGTH, "10")
                    .body(Body::from_stream(stream))
                    .unwrap()
            }),
        );

        let (base, _handle) = spawn_server(router).await;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("allowed");
        let dir = root.join("out");
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = test_config(&dir);
        let cancel = AtomicBool::new(false);

        let err = download_url_in_root(
            &cfg,
            &root,
            &format!("{base}/slow"),
            Some("slow.bin"),
            &cancel,
            |_, _| {
                cancel.store(true, Ordering::SeqCst);
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(err, DownloadError::Canceled));
        assert!(!dir.join("slow.bin").exists());
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".part-"))
            .collect();
        assert!(leftovers.is_empty());

        // A configured directory outside the injected root is rejected.
        let outside = tmp.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        let mut bad_cfg = test_config(&outside);
        bad_cfg.allow_private_networks = true;
        let cancel2 = AtomicBool::new(false);
        let err = download_url_in_root(
            &bad_cfg,
            &root,
            &format!("{base}/slow"),
            Some("x.bin"),
            &cancel2,
            |_, _| {},
        )
        .await
        .unwrap_err();
        assert!(matches!(err, DownloadError::EscapesRoot(_)));
    }
}
