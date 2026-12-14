//! The JSON the collector serves under `/v1`. The GPUI app reads the same types, so the two cannot drift apart.
//! Times are Unix seconds. A field that a source could not provide is `None`, never a made-up value.

use serde::{Deserialize, Serialize};

/// `GET /v1/overview`: what to look at first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Overview {
    pub generated_at: u64,
    pub services: Vec<ServiceHealth>,
    pub containers_total: usize,
    pub containers_running: usize,
    /// Containers that are not running, or whose health check says unhealthy. Containers meant to run once
    /// (restart policy `no`) that exited with code 0 do not count.
    pub containers_needing_attention: Vec<String>,
    pub disk: Option<Disk>,
    /// Problems that are happening now (the same ones sent to Discord).
    #[serde(default)]
    pub alerts: Vec<ActiveAlert>,
    /// The host's memory, from `/proc/meminfo`.
    #[serde(default)]
    pub memory: Option<Memory>,
    /// Unix time of the last backup that was copied off the server and verified, when the server reports it.
    #[serde(default)]
    pub backup_at: Option<u64>,
    /// Size of the encrypted files of that backup.
    #[serde(default)]
    pub backup_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    pub total_bytes: u64,
    /// What a new process could use without swapping (`MemAvailable`), not just the free pages.
    pub available_bytes: u64,
    pub swap_total_bytes: u64,
    pub swap_free_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveAlert {
    /// Stable id such as `disk`, `service:media`, `container:shop-cms-1`.
    pub key: String,
    pub message: String,
    pub since: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceHealth {
    pub name: String,
    pub up: bool,
    /// Round trip of the last `/api/health` call.
    pub latency_ms: Option<u64>,
    /// The HTTP status, or the reason the call failed.
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Disk {
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_percent: f64,
    /// A straight line through the last hours of readings, when the disk is filling. `None` when it is not growing
    /// or there is not enough history yet.
    #[serde(default)]
    pub days_until_full: Option<f64>,
}

/// `GET /v1/containers`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Containers {
    pub generated_at: u64,
    pub containers: Vec<Container>,
    pub images: Vec<Image>,
    pub docker: Option<DockerUsage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Container {
    pub name: String,
    /// The compose service, when the container belongs to one.
    pub service: Option<String>,
    pub image: String,
    /// The tag of the image the container runs. For this stack it is the commit it was built from.
    pub tag: Option<String>,
    pub image_id: String,
    /// `running`, `exited`, `created`, ...
    pub state: String,
    /// Docker's own words, for example `Up 3 hours (healthy)`.
    pub status: String,
    pub health: Option<Health>,
    pub created_at: u64,
    /// Short container id (12 characters).
    #[serde(default)]
    pub id: String,
    /// Share of one CPU core used since the previous poll (100 = one full core). Running containers only.
    #[serde(default)]
    pub cpu_percent: Option<f64>,
    /// Memory in use, without the page cache the kernel can give back.
    #[serde(default)]
    pub memory_bytes: Option<u64>,
    /// How many times Docker restarted it by itself (restart policy), since it was created.
    #[serde(default)]
    pub restart_count: u64,
    /// The kernel killed it for using more memory than allowed (or than the host had).
    #[serde(default)]
    pub oom_killed: bool,
    /// When the current run started.
    #[serde(default)]
    pub started_at: Option<u64>,
    /// `8080/tcp`, or `80→8080/tcp` when published on the host.
    #[serde(default)]
    pub ports: Vec<String>,
    /// `/container/path ← volume or host path`.
    #[serde(default)]
    pub mounts: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Healthy,
    Unhealthy,
    Starting,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Image {
    pub id: String,
    pub tags: Vec<String>,
    pub size_bytes: u64,
    pub created_at: u64,
    /// True when at least one container (running or not) uses it.
    pub in_use: bool,
}

/// What Docker reports as taking space (`/system/df`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DockerUsage {
    pub images_bytes: u64,
    pub images_reclaimable_bytes: u64,
    pub volumes_bytes: u64,
    pub build_cache_bytes: u64,
}

/// `GET /v1/queues`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Queues {
    pub generated_at: u64,
    pub queues: Vec<Queue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Queue {
    pub name: String,
    pub ready: u64,
    pub unacknowledged: u64,
    pub consumers: u64,
    /// A `.dead` queue holds messages that failed for good. Anything in one needs a person.
    pub dead_letter: bool,
}

/// `GET /v1/databases`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Databases {
    pub generated_at: u64,
    pub max_connections: u32,
    pub total_connections: u32,
    pub databases: Vec<Database>,
    /// Statements running for a while. Only the kind (`SELECT`, `UPDATE`...) is given, never the text, which can hold
    /// customers' data.
    pub slow_queries: Vec<SlowQuery>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Database {
    pub name: String,
    pub size_bytes: u64,
    pub connections: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlowQuery {
    pub database: String,
    pub user: String,
    pub state: String,
    pub seconds: f64,
    pub statement_kind: String,
}

/// `GET /v1/migrations`: what each database has applied, against the migrations that ship with the code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Migrations {
    pub generated_at: u64,
    /// How many migrations the code has, and the name of the newest.
    pub expected_count: usize,
    pub expected_latest: Option<String>,
    pub databases: Vec<MigrationStatus>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MigrationStatus {
    pub database: String,
    pub state: MigrationState,
    pub applied_count: usize,
    /// Names of migrations the code has and this database does not.
    pub pending: Vec<String>,
    /// Applied migrations the code does not know (the database is ahead of the code that was read).
    pub unknown_count: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationState {
    UpToDate,
    Pending,
    Ahead,
    Unreachable,
}

/// `GET /v1/requests`: how the services answer real traffic, over the last few minutes (from each service's
/// `/api/metrics` histogram).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Requests {
    pub generated_at: u64,
    /// How long the figures cover, in seconds.
    pub window_seconds: u64,
    pub services: Vec<ServiceRequests>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceRequests {
    pub name: String,
    pub requests: u64,
    pub per_second: f64,
    pub errors_5xx: u64,
    /// 0..1
    pub error_rate: f64,
    pub p50_ms: Option<f64>,
    pub p95_ms: Option<f64>,
    /// The routes with the highest p95 in the window, slowest first.
    pub slow_routes: Vec<RouteTiming>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteTiming {
    pub method: String,
    /// The route template (`/api/admin/events/:id`), never the URL.
    pub route: String,
    pub requests: u64,
    pub p95_ms: f64,
}

/// `GET /v1/history?minutes=60`: readings kept by the collector, oldest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct History {
    pub generated_at: u64,
    pub points: Vec<Point>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub at: u64,
    pub disk_percent: Option<f64>,
    pub memory_percent: Option<f64>,
    pub queue_backlog: Option<u64>,
    pub connections: Option<u32>,
    pub services: Vec<ServicePoint>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServicePoint {
    pub name: String,
    pub latency_ms: Option<u64>,
    pub p95_ms: Option<f64>,
    pub per_second: Option<f64>,
}

/// `GET /v1/events`: what changed, newest first. Kept in the collector's memory (lost when it restarts).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Events {
    pub generated_at: u64,
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub at: u64,
    /// `deploy`, `restart`, `stopped`, `oom`, `service_down`, `service_up`, `alert`, `resolved`, `collector`.
    pub kind: String,
    /// The container, service or alert key it is about.
    pub subject: String,
    pub message: String,
    /// `good`, `warn`, `bad` or `info`, for the colour.
    pub tone: String,
}

/// A check made the way a visitor would: over the public internet, through DNS, Cloudflare and Caddy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct External {
    pub name: String,
    pub url: String,
    /// Answered with anything below 500.
    pub up: bool,
    pub status: Option<u16>,
    pub latency_ms: Option<u64>,
    /// Days until the certificate expires (negative: already expired).
    pub tls_days_left: Option<i64>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Externals {
    pub generated_at: u64,
    pub checks: Vec<External>,
}

/// A scheduled job as one service reports it (counts since that service started).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobStat {
    pub service: String,
    pub job: String,
    pub ok: u64,
    pub failed: u64,
    pub skipped: u64,
    pub consecutive_failures: u64,
}

/// Model tokens a service used for one feature since it started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiTokens {
    pub service: String,
    pub kind: String,
    pub input: u64,
    pub output: u64,
    pub cache: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Jobs {
    pub generated_at: u64,
    pub jobs: Vec<JobStat>,
    pub ai: Vec<AiTokens>,
}

/// A folder and the disk space it takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FolderSize {
    pub path: String,
    pub bytes: u64,
}

/// The biggest folders under the paths the collector may look at (read-only mounts of the host).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiskScan {
    pub generated_at: u64,
    pub folders: Vec<FolderSize>,
    /// Folders the collector was not allowed to open.
    pub unreadable: u64,
    /// True when the scan stopped early because there were too many files.
    pub partial: bool,
}
