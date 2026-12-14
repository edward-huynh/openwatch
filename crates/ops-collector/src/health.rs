use ops_types::ServiceHealth;
use std::time::Instant;

/// Calls `{url}/api/health` and reports whether it answered 2xx, and how long it took.
pub async fn check(client: &reqwest::Client, name: &str, url: &str) -> ServiceHealth {
    let started = Instant::now();
    match client.get(format!("{url}/api/health")).send().await {
        Ok(response) => ServiceHealth {
            name: name.to_string(),
            up: response.status().is_success(),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            detail: format!("HTTP {}", response.status().as_u16()),
        },
        Err(error) => ServiceHealth {
            name: name.to_string(),
            up: false,
            latency_ms: None,
            detail: if error.is_timeout() { "timeout".into() } else if error.is_connect() { "connection refused".into() } else { "request failed".into() },
        },
    }
}
