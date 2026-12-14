//! Reads the Docker Engine API through a read-only socket proxy and turns it into `ops-types`.

use ops_types::{Container, Containers, DockerUsage, Health, Image};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawContainer {
    id: String,
    names: Vec<String>,
    image: String,
    #[serde(rename = "ImageID")]
    image_id: String,
    state: String,
    status: String,
    created: u64,
    #[serde(default)]
    labels: std::collections::HashMap<String, String>,
    #[serde(default)]
    ports: Vec<RawPort>,
    #[serde(default)]
    mounts: Vec<RawMount>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawPort {
    private_port: u16,
    public_port: Option<u16>,
    #[serde(rename = "Type", default)]
    kind: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawMount {
    destination: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(rename = "RW", default)]
    rw: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawImage {
    id: String,
    repo_tags: Option<Vec<String>>,
    size: i64,
    created: u64,
}

pub async fn fetch(client: &reqwest::Client, base: &str, now: u64) -> Result<Containers, String> {
    let raw_containers: Vec<RawContainer> = get_json(client, &format!("{base}/containers/json?all=1")).await?;
    let raw_images: Vec<RawImage> = get_json(client, &format!("{base}/images/json")).await?;
    // Usage numbers are nice to have: a Docker version that words them differently must not hide the containers.
    let docker = match get_json::<Value>(client, &format!("{base}/system/df")).await {
        Ok(df) => Some(usage(&df, &raw_images, &raw_containers)),
        Err(_) => None,
    };
    Ok(build(raw_containers, raw_images, docker, now))
}

async fn get_json<T: serde::de::DeserializeOwned>(client: &reqwest::Client, url: &str) -> Result<T, String> {
    let response = client.get(url).send().await.map_err(|e| format!("docker: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("docker: {} answered {}", url, response.status()));
    }
    response.json::<T>().await.map_err(|e| format!("docker: bad JSON from {url}: {e}"))
}

fn build(containers: Vec<RawContainer>, images: Vec<RawImage>, docker: Option<DockerUsage>, now: u64) -> Containers {
    let used: HashSet<&str> = containers.iter().map(|c| c.image_id.as_str()).collect();
    let mut image_list: Vec<Image> = images
        .iter()
        .map(|i| Image {
            id: short_id(&i.id),
            tags: i.repo_tags.clone().unwrap_or_default().into_iter().filter(|t| t != "<none>:<none>").collect(),
            size_bytes: i.size.max(0) as u64,
            created_at: i.created,
            in_use: used.contains(i.id.as_str()),
        })
        .collect();
    image_list.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));

    let mut list: Vec<Container> = containers
        .into_iter()
        .map(|c| {
            let (image, tag) = split_image(&c.image);
            Container {
                name: c.names.first().map(|n| n.trim_start_matches('/').to_string()).unwrap_or_default(),
                service: c.labels.get("com.docker.compose.service").cloned(),
                image,
                tag,
                image_id: short_id(&c.image_id),
                health: parse_health(&c.status),
                state: c.state,
                status: c.status,
                created_at: c.created,
                id: short_id(&c.id),
                cpu_percent: None,
                memory_bytes: None,
                restart_count: 0,
                oom_killed: false,
                started_at: None,
                ports: {
                    let mut ports: Vec<String> = c.ports.iter().map(|p| match p.public_port {
                        Some(public) => format!("{public}→{}/{}", p.private_port, p.kind),
                        None => format!("{}/{}", p.private_port, p.kind),
                    }).collect();
                    ports.sort();
                    ports.dedup();
                    ports
                },
                mounts: c.mounts.iter().map(|m| format!("{} ← {}{}", m.destination, m.name.clone().or(m.source.clone()).unwrap_or_default(), if m.rw { "" } else { " (chỉ đọc)" })).collect(),
            }
        })
        .collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));

    Containers { generated_at: now, containers: list, images: image_list, docker }
}

fn usage(df: &Value, images: &[RawImage], containers: &[RawContainer]) -> DockerUsage {
    let sum = |value: Option<&Value>, size: &dyn Fn(&Value) -> Option<i64>| -> u64 {
        value
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(size).filter(|n| *n > 0).sum::<i64>() as u64)
            .unwrap_or(0)
    };
    let used: HashSet<&str> = containers.iter().map(|c| c.image_id.as_str()).collect();
    DockerUsage {
        images_bytes: images.iter().map(|i| i.size.max(0) as u64).sum(),
        // Layers shared between images are counted once per image, so this over-states what removing them frees.
        images_reclaimable_bytes: images.iter().filter(|i| !used.contains(i.id.as_str())).map(|i| i.size.max(0) as u64).sum(),
        volumes_bytes: sum(df.get("Volumes"), &|v| v.pointer("/UsageData/Size").and_then(Value::as_i64)),
        build_cache_bytes: sum(df.get("BuildCache"), &|v| v.get("Size").and_then(Value::as_i64)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inspect {
    pub restart_count: u64,
    pub oom_killed: bool,
    pub started_at: Option<u64>,
}

pub fn parse_inspect(value: &Value) -> Inspect {
    Inspect {
        restart_count: value.get("RestartCount").and_then(Value::as_u64).unwrap_or(0),
        oom_killed: value.pointer("/State/OOMKilled").and_then(Value::as_bool).unwrap_or(false),
        started_at: value.pointer("/State/StartedAt").and_then(Value::as_str).and_then(parse_rfc3339),
    }
}

/// `2025-12-11T09:52:03.123456789Z` as Unix seconds. Docker's "never started" date (year 1) gives `None`.
pub fn parse_rfc3339(text: &str) -> Option<u64> {
    let (date, time) = text.get(..19)?.split_once('T')?;
    let mut d = date.split('-').map(|n| n.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let mut t = time.split(':').map(|n| n.parse::<i64>().ok());
    let (h, min, sec) = (t.next()??, t.next()??, t.next()??);
    if y < 1970 {
        return None;
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + h * 3600 + min * 60 + sec).ok()
}

/// Restart count, OOM flag and start time of each container (`/containers/{id}/json`), all at once.
pub async fn inspect(client: &reqwest::Client, base: &str, ids: &[String]) -> std::collections::HashMap<String, Inspect> {
    let tasks: Vec<_> = ids
        .iter()
        .map(|id| {
            let (client, url, id) = (client.clone(), format!("{base}/containers/{id}/json"), id.clone());
            tokio::spawn(async move {
                let value = client.get(url).send().await.ok()?.json::<Value>().await.ok()?;
                Some((id, parse_inspect(&value)))
            })
        })
        .collect();
    let mut out = std::collections::HashMap::new();
    for task in tasks {
        if let Ok(Some((id, i))) = task.await {
            out.insert(id, i);
        }
    }
    out
}

fn short_id(id: &str) -> String {
    id.trim_start_matches("sha256:").chars().take(12).collect()
}

/// `registry:5000/app:1.2` -> (`registry:5000/app`, Some(`1.2`)). A bare image id has no tag.
pub fn split_image(image: &str) -> (String, Option<String>) {
    if image.starts_with("sha256:") {
        return (image.to_string(), None);
    }
    let after_slash = image.rfind('/').map(|i| i + 1).unwrap_or(0);
    match image[after_slash..].rfind(':') {
        Some(i) => (image[..after_slash + i].to_string(), Some(image[after_slash + i + 1..].to_string())),
        None => (image.to_string(), None),
    }
}

pub fn parse_health(status: &str) -> Option<Health> {
    if status.contains("(unhealthy)") {
        Some(Health::Unhealthy)
    } else if status.contains("(healthy)") {
        Some(Health::Healthy)
    } else if status.contains("(health: starting)") {
        Some(Health::Starting)
    } else {
        None
    }
}

/// The exit code in `Exited (22) 9 seconds ago`.
pub fn exit_code(status: &str) -> Option<i32> {
    let rest = status.strip_prefix("Exited (")?;
    rest[..rest.find(')')?].parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_docker_dates_and_inspect() {
        assert_eq!(parse_rfc3339("1970-01-02T00:00:00Z"), Some(86_400));
        assert_eq!(parse_rfc3339("2025-12-11T09:52:03.123456789Z"), Some(1_765_446_723));
        assert_eq!(parse_rfc3339("0001-01-01T00:00:00Z"), None);
        let i = parse_inspect(&json!({"RestartCount": 3, "State": {"OOMKilled": true, "StartedAt": "1970-01-01T00:01:00Z"}}));
        assert_eq!(i, Inspect { restart_count: 3, oom_killed: true, started_at: Some(60) });
        assert_eq!(parse_inspect(&json!({})), Inspect { restart_count: 0, oom_killed: false, started_at: None });
    }

    #[test]
    fn splits_image_names() {
        assert_eq!(split_image("shop-cms:50c667b0baf5"), ("shop-cms".into(), Some("50c667b0baf5".into())));
        assert_eq!(split_image("localhost:5000/app"), ("localhost:5000/app".into(), None));
        assert_eq!(split_image("localhost:5000/app:2"), ("localhost:5000/app".into(), Some("2".into())));
        assert_eq!(split_image("sha256:abc"), ("sha256:abc".into(), None));
    }

    #[test]
    fn reads_health_and_exit_codes_from_status() {
        assert_eq!(parse_health("Up 3 hours (healthy)"), Some(Health::Healthy));
        assert_eq!(parse_health("Up 5 seconds (health: starting)"), Some(Health::Starting));
        assert_eq!(parse_health("Up 1 minute (unhealthy)"), Some(Health::Unhealthy));
        assert_eq!(parse_health("Up 3 hours"), None);
        assert_eq!(exit_code("Exited (22) 9 seconds ago"), Some(22));
        assert_eq!(exit_code("Up 3 hours"), None);
    }

    #[test]
    fn maps_docker_json() {
        let containers: Vec<RawContainer> = serde_json::from_value(json!([
            {"Id": "aaaaaaaaaaaaaaaaaaaa", "Names": ["/shop-cms-1"], "Image": "shop-cms:abc123", "ImageID": "sha256:1111111111111111",
             "State": "running", "Status": "Up 2 hours (healthy)", "Created": 100,
             "Labels": {"com.docker.compose.service": "cms"}},
            {"Id": "bbbbbbbbbbbbbbbbbbbb", "Names": ["/shop-migrate-1"], "Image": "shop-identity:abc123", "ImageID": "sha256:2222222222222222",
             "State": "exited", "Status": "Exited (0) 1 hour ago", "Created": 50}
        ])).unwrap();
        let images: Vec<RawImage> = serde_json::from_value(json!([
            {"Id": "sha256:1111111111111111", "RepoTags": ["shop-cms:abc123"], "Size": 1000, "Created": 1},
            {"Id": "sha256:3333333333333333", "RepoTags": null, "Size": 500, "Created": 2}
        ])).unwrap();
        let out = build(containers, images, None, 999);
        assert_eq!(out.containers[0].name, "shop-cms-1");
        assert_eq!(out.containers[0].service.as_deref(), Some("cms"));
        assert_eq!(out.containers[0].tag.as_deref(), Some("abc123"));
        assert_eq!(out.containers[0].health, Some(Health::Healthy));
        assert_eq!(out.containers[1].service, None);
        assert!(out.images.iter().find(|i| i.id == "111111111111").unwrap().in_use);
        assert!(!out.images.iter().find(|i| i.id == "333333333333").unwrap().in_use);
    }
}
