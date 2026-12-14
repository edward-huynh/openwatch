//! Checks from the outside: an HTTPS call to each public address and the expiry date of its certificate. The checks the
//! collector makes inside the server cannot see DNS, Cloudflare or an expired certificate.

use ops_types::External;
use std::{sync::Arc, time::{Duration, Instant}};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

/// A certificate with fewer days than this left is worth a message (Caddy renews at 30, so this means renewal failed).
pub const TLS_WARN_DAYS: i64 = 14;

pub async fn check(client: &reqwest::Client, name: &str, url: &str, timeout: Duration) -> External {
    let started = Instant::now();
    let (up, status, detail) = match client.get(url).send().await {
        Ok(r) => {
            let code = r.status().as_u16();
            (code < 500, Some(code), format!("HTTP {code}"))
        }
        Err(e) if e.is_timeout() => (false, None, "hết thời gian chờ".into()),
        Err(e) if e.is_connect() => (false, None, "không kết nối được".into()),
        Err(_) => (false, None, "lỗi khi gọi".into()),
    };
    let latency_ms = status.map(|_| started.elapsed().as_millis() as u64);
    let tls_days_left = tokio::time::timeout(timeout, tls_days_left(url)).await.unwrap_or_default();
    External { name: name.to_string(), url: url.to_string(), up, status, latency_ms, tls_days_left, detail }
}

fn host_port(url: &str) -> Option<(String, u16)> {
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    match authority.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => Some((h.to_string(), p.parse().ok()?)),
        _ => Some((authority.to_string(), 443)),
    }
}

#[allow(deprecated)] // the replacement provider needs aws-lc; ring is enough for reading a certificate
async fn tls_days_left(url: &str) -> Option<i64> {
    let (host, port) = host_port(url)?;
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let tcp = TcpStream::connect((host.as_str(), port)).await.ok()?;
    let stream = TlsConnector::from(Arc::new(config)).connect(rustls::pki_types::ServerName::try_from(host).ok()?, tcp).await.ok()?;
    let (_, connection) = stream.get_ref();
    let cert = connection.peer_certificates()?.first()?;
    let (_, parsed) = x509_parser::parse_x509_certificate(cert.as_ref()).ok()?;
    let expires = parsed.validity().not_after.timestamp();
    Some((expires - crate::snapshot::now() as i64).div_euclid(86_400))
}

/// The value of `<prefix>_<name> <number>` in a Prometheus text file. `openwatch_` is the prefix to use; `vxe_` is what
/// the first deployment's backup script wrote and is still read.
fn metric<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    ["openwatch_", "vxe_"].iter().find_map(|p| text.lines().find_map(|l| l.strip_prefix(format!("{p}{name} ").as_str())))
}

/// The number in `openwatch_backup_last_success_timestamp_seconds <unix time>` (the file the backup script writes).
pub fn parse_backup_metric(text: &str) -> Option<u64> {
    metric(text, "backup_last_success_timestamp_seconds").and_then(|v| v.trim().parse::<f64>().ok()).map(|v| v as u64)
}

/// The size line of the same file, when the backup script is new enough to write it.
pub fn parse_backup_size(text: &str) -> Option<u64> {
    metric(text, "backup_last_size_bytes").and_then(|v| v.trim().parse::<f64>().ok()).map(|v| v as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_host_and_port() {
        assert_eq!(host_port("https://app.example.com/login"), Some(("app.example.com".into(), 443)));
        assert_eq!(host_port("https://x.test:8443/a"), Some(("x.test".into(), 8443)));
        assert_eq!(host_port("http://x.test"), None);
    }

    #[test]
    fn reads_the_backup_metric() {
        let text = "# HELP x y\n# TYPE x gauge\nvxe_backup_last_success_timestamp_seconds 1.7e9\n";
        assert_eq!(parse_backup_metric(text), Some(1_700_000_000));
        assert_eq!(parse_backup_metric("nothing"), None);
        assert_eq!(parse_backup_size("vxe_backup_last_size_bytes 2048\n"), Some(2048));
        assert_eq!(parse_backup_size("openwatch_backup_last_size_bytes 4096\n"), Some(4096));
    }
}

#[cfg(test)]
mod network_tests {
    /// Needs the internet: `cargo test -p ops-collector -- --ignored live_check`
    #[tokio::test]
    #[ignore]
    async fn live_check() {
        let client = reqwest::Client::new();
        let r = super::check(&client, "x", "https://example.com", std::time::Duration::from_secs(5)).await;
        println!("{r:?}");
        assert!(r.tls_days_left.is_some());
    }
}
