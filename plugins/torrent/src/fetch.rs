use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use futures_util::StreamExt;
use url::Url;

const MAX_REDIRECTS: usize = 10;
const MAX_TORRENT_BYTES: u64 = 10 * 1024 * 1024;
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("HTTP error: {0}")]
    Http(String),
    #[error("torrent file too large: limit {limit} bytes, got {actual} bytes")]
    TooLarge { limit: u64, actual: u64 },
    #[error("HTTP client error: {0}")]
    Reqwest(#[from] reqwest::Error),
}

/// Fetch a .torrent file over http/https with size, redirect, timeout, and
/// destination-address restrictions.
pub async fn fetch_torrent_bytes(
    raw_url: &str,
    allow_private_networks: bool,
) -> Result<Vec<u8>, FetchError> {
    let start_url = validate_url(raw_url, allow_private_networks).await?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(30))
        .user_agent(concat!("mop-plugin-torrent/", env!("CARGO_PKG_VERSION")))
        .build()?;

    let mut current = start_url;
    let mut response = None;
    for hop in 0..=MAX_REDIRECTS {
        let resp = client.get(current.clone()).send().await?;
        if resp.status().is_redirection() {
            if hop == MAX_REDIRECTS {
                return Err(FetchError::Http(format!(
                    "too many redirects (limit {MAX_REDIRECTS})"
                )));
            }
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    FetchError::Http("redirect response without Location header".to_string())
                })?;
            let next = current.join(location).map_err(|e| {
                FetchError::Http(format!("invalid redirect location '{location}': {e}"))
            })?;
            current = validate_url(next.as_str(), allow_private_networks).await?;
            continue;
        }
        if !resp.status().is_success() {
            return Err(FetchError::Http(format!(
                "unexpected HTTP status {}",
                resp.status()
            )));
        }
        response = Some(resp);
        break;
    }

    let resp = response.ok_or_else(|| FetchError::Http("no HTTP response received".to_string()))?;
    if let Some(total) = resp.content_length() {
        if total > MAX_TORRENT_BYTES {
            return Err(FetchError::TooLarge {
                limit: MAX_TORRENT_BYTES,
                actual: total,
            });
        }
    }

    let mut stream = resp.bytes_stream();
    let mut out = Vec::new();
    let mut received: u64 = 0;
    loop {
        let next = match tokio::time::timeout(IDLE_TIMEOUT, stream.next()).await {
            Err(_) => {
                return Err(FetchError::Http(
                    "timed out while receiving .torrent file".to_string(),
                ))
            }
            Ok(next) => next,
        };
        let Some(chunk) = next else { break };
        let chunk = chunk?;
        received = received.saturating_add(chunk.len() as u64);
        if received > MAX_TORRENT_BYTES {
            return Err(FetchError::TooLarge {
                limit: MAX_TORRENT_BYTES,
                actual: received,
            });
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

async fn validate_url(raw: &str, allow_private_networks: bool) -> Result<Url, FetchError> {
    let url = Url::parse(raw).map_err(|e| FetchError::InvalidUrl(e.to_string()))?;
    match url.scheme() {
        "http" | "https" => {}
        other => {
            return Err(FetchError::InvalidUrl(format!(
                "unsupported scheme '{other}'"
            )))
        }
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(FetchError::InvalidUrl(
            "URL credentials are not allowed".to_string(),
        ));
    }
    let host = url
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| FetchError::InvalidUrl("URL has no host".to_string()))?;
    let host_clean = host.trim_start_matches('[').trim_end_matches(']');

    if let Ok(ip) = host_clean.parse::<IpAddr>() {
        check_ip(ip, allow_private_networks)?;
    } else {
        let port = url.port_or_known_default().unwrap_or(80);
        let addrs: Vec<_> = tokio::net::lookup_host((host_clean, port))
            .await
            .map_err(|e| FetchError::InvalidUrl(format!("failed to resolve host '{host}': {e}")))?
            .collect();
        if addrs.is_empty() {
            return Err(FetchError::InvalidUrl(format!(
                "host '{host}' resolved to no addresses"
            )));
        }
        for addr in addrs {
            check_ip(addr.ip(), allow_private_networks)?;
        }
    }
    Ok(url)
}

fn check_ip(ip: IpAddr, allow_private_networks: bool) -> Result<(), FetchError> {
    let reason = match ip {
        IpAddr::V4(v4) => classify_v4(v4, allow_private_networks),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => classify_v4(v4, allow_private_networks),
            None => classify_v6(v6, allow_private_networks),
        },
    };
    if let Some(reason) = reason {
        return Err(FetchError::InvalidUrl(format!(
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

#[cfg(test)]
mod tests {
    use super::*;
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

    #[tokio::test]
    async fn test_url_validation_rules() {
        assert!(validate_url("http://127.0.0.1/a.torrent", false)
            .await
            .is_err());
        assert!(validate_url("http://127.0.0.1/a.torrent", true)
            .await
            .is_ok());
        assert!(validate_url("http://10.0.0.2/a.torrent", false)
            .await
            .is_err());
        assert!(validate_url("http://169.254.169.254/a.torrent", true)
            .await
            .is_err());
        assert!(validate_url("ftp://example.com/a.torrent", true)
            .await
            .is_err());
        assert!(validate_url("http://user:pass@example.com/a.torrent", true)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn test_fetch_success_and_limits() {
        let router = Router::new()
            .route("/a.torrent", get(|| async { b"d8:announce".to_vec() }))
            .route(
                "/redirect",
                get(|| async { axum::response::Redirect::temporary("/a.torrent") }),
            )
            .route("/big", get(|| async { vec![0u8; 10 * 1024 * 1024 + 1] }));
        let (base, _handle) = spawn_server(router).await;

        let bytes = fetch_torrent_bytes(&format!("{base}/redirect"), true)
            .await
            .unwrap();
        assert_eq!(bytes, b"d8:announce");

        let err = fetch_torrent_bytes(&format!("{base}/big"), true)
            .await
            .unwrap_err();
        assert!(matches!(err, FetchError::TooLarge { .. }));
    }
}
