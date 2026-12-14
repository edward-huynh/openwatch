use ops_types::{Containers, Databases, Events, Externals, Jobs, DiskScan, History, Migrations, Overview, Queues, Requests};
use serde::de::DeserializeOwned;
use std::time::Duration;

#[derive(Debug, Clone, Default)]
pub struct Data {
    pub overview: Option<Overview>,
    pub containers: Option<Containers>,
    pub queues: Option<Queues>,
    pub databases: Option<Databases>,
    pub migrations: Option<Migrations>,
    pub requests: Option<Requests>,
    pub history: Option<History>,
    pub events: Option<Events>,
    pub externals: Option<Externals>,
    pub jobs: Option<Jobs>,
    pub disk_scan: Option<DiskScan>,
    /// The newest commit in the repository named by `OPS_REPO` (this Mac), to compare with what runs on the server.
    pub latest_commit: Option<String>,
}

pub fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder().timeout(Duration::from_secs(10)).user_agent("openwatch-app").build().expect("http client")
}

/// Reads every section. The overview is required (it also proves the token works); the rest may be missing, for
/// example a source the collector has not got data for yet.
pub fn fetch(client: &reqwest::blocking::Client, base: &str, token: &str) -> Result<Data, String> {
    let overview = get::<Overview>(client, base, token, "overview")?.ok_or("Collector chưa có dữ liệu (lần poll đầu chưa xong).")?;
    Ok(Data {
        overview: Some(overview),
        containers: get(client, base, token, "containers").ok().flatten(),
        queues: get(client, base, token, "queues").ok().flatten(),
        databases: get(client, base, token, "databases").ok().flatten(),
        migrations: get(client, base, token, "migrations").ok().flatten(),
        requests: get(client, base, token, "requests").ok().flatten(),
        history: get(client, base, token, "history?minutes=60").ok().flatten(),
        events: get(client, base, token, "events").ok().flatten(),
        externals: get(client, base, token, "externals").ok().flatten(),
        jobs: get(client, base, token, "jobs").ok().flatten(),
        disk_scan: get(client, base, token, "diskscan").ok().flatten(),
        latest_commit: latest_commit(),
    })
}

/// Removes every image no container uses. Needs the admin token (a different one from the token that reads).
pub fn prune_images(client: &reqwest::blocking::Client, base: &str, admin_token: &str) -> Result<String, String> {
    let response = client
        .post(format!("{base}/v1/actions/prune-images"))
        .bearer_auth(admin_token)
        .timeout(Duration::from_secs(150))
        .send()
        .map_err(|e| if e.is_timeout() { "Hết thời gian chờ (việc dọn có thể vẫn đang chạy trên server).".to_string() } else { "Không kết nối được collector.".to_string() })?;
    match response.status().as_u16() {
        200 => {
            let body: serde_json::Value = response.json().map_err(|_| "Collector trả dữ liệu không đọc được.".to_string())?;
            let removed = body["removed"].as_u64().unwrap_or(0);
            let bytes = body["reclaimed_bytes"].as_u64().unwrap_or(0);
            Ok(format!("Đã xoá {removed} image, giải phóng {}.", crate::format::bytes(bytes)))
        }
        401 => Err("Token thao tác sai (401).".into()),
        403 => Err("Collector chưa bật thao tác (thiếu OPS_ADMIN_TOKEN trên server).".into()),
        409 => Err("Đang có một lần dọn khác chạy.".into()),
        code => Err(format!("Collector trả HTTP {code}.")),
    }
}

/// The short hash (12 characters, like the image tags) of HEAD in `OPS_REPO`, when that is set and git answers.
fn latest_commit() -> Option<String> {
    let repo = std::env::var("OPS_REPO").ok().filter(|v| !v.is_empty())?;
    let out = std::process::Command::new("git").args(["-C", &repo, "rev-parse", "--short=12", "HEAD"]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

/// `Ok(None)` for 503: the collector is up but has nothing for this section.
fn get<T: DeserializeOwned>(client: &reqwest::blocking::Client, base: &str, token: &str, path: &str) -> Result<Option<T>, String> {
    let response = client.get(format!("{base}/v1/{path}")).bearer_auth(token).send().map_err(|e| {
        if e.is_timeout() {
            "Hết thời gian chờ collector.".to_string()
        } else if e.is_connect() {
            "Không kết nối được collector.".to_string()
        } else {
            "Lỗi mạng khi gọi collector.".to_string()
        }
    })?;
    match response.status().as_u16() {
        200 => response.json::<T>().map(Some).map_err(|_| format!("Collector trả dữ liệu không đọc được ({path}).")),
        503 | 404 => Ok(None),
        401 => Err("Collector từ chối token (401).".into()),
        code => Err(format!("Collector trả HTTP {code} ({path}).")),
    }
}
