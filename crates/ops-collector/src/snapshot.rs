use crate::{alerts::{self, Alerts}, config::Config, disk, docker, external, state, health, metrics, postgres, queues, stats, tracker::{self, Tracker}};
use ops_types::{Containers, Event, Externals, Databases, MigrationState, Migrations, Overview, Point, Queues, Requests, ServicePoint};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::RwLock;

/// The latest result of each poll. The API only reads this, so a request never waits on Docker or a service.
#[derive(Default)]
pub struct Snapshot {
    pub overview: Option<Overview>,
    pub containers: Option<Containers>,
    pub queues: Option<Queues>,
    pub databases: Option<Databases>,
    pub migrations: Option<Migrations>,
    pub requests: Option<Requests>,
    pub externals: Option<Externals>,
    pub jobs: Option<ops_types::Jobs>,
    pub disk_scan: Option<ops_types::DiskScan>,
    pub backup_at: Option<u64>,
    pub backup_bytes: Option<u64>,
    /// About a day of readings, oldest first.
    pub history: VecDeque<Point>,
    /// What happened, oldest first. Kept in memory only (a restart of Ops starts a new list).
    pub events: VecDeque<Event>,
}

const EVENT_LIMIT: usize = 300;

fn push_events(list: &mut VecDeque<Event>, new: Vec<Event>) {
    list.extend(new);
    while list.len() > EVENT_LIMIT {
        list.pop_front();
    }
}

/// `🔴 Disk is full.` -> (`alert`, `Disk is full.`); `✅ ...` -> `resolved`.
fn alert_event(at: u64, text: &str) -> Event {
    let resolved = text.starts_with('✅');
    let message = text.trim_start_matches(|c: char| !c.is_alphanumeric()).to_string();
    Event { at, kind: if resolved { "resolved" } else { "alert" }.into(), subject: String::new(), message, tone: if resolved { "good" } else { "bad" }.into() }
}

/// How far the disk grew over the last hour, in percentage points. Needs a reading from at least 30 minutes back.
pub fn disk_growth(history: &VecDeque<Point>, now_percent: f64, at: u64) -> Option<f64> {
    let hour_ago = at.saturating_sub(3600);
    let base = history.iter().find(|p| p.at >= hour_ago && p.disk_percent.is_some())?;
    (at.saturating_sub(base.at) >= 1800).then(|| now_percent - base.disk_percent.unwrap_or(now_percent))
}

pub type Shared = Arc<RwLock<Snapshot>>;

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Containers that are not doing what they should. One-shot containers that finished with code 0 are fine.
pub fn needing_attention(containers: &Containers) -> Vec<String> {
    containers
        .containers
        .iter()
        .filter(|c| match c.state.as_str() {
            "running" => c.health == Some(ops_types::Health::Unhealthy),
            "exited" => docker::exit_code(&c.status) != Some(0),
            _ => true, // created, restarting, paused, dead: something is stuck
        })
        .map(|c| c.name.clone())
        .collect()
}

pub fn overview(services: Vec<ops_types::ServiceHealth>, containers: &Containers, disk: Option<ops_types::Disk>, memory: Option<ops_types::Memory>, backup: (Option<u64>, Option<u64>), at: u64) -> Overview {
    Overview {
        generated_at: at,
        services,
        containers_total: containers.containers.len(),
        containers_running: containers.containers.iter().filter(|c| c.state == "running").count(),
        containers_needing_attention: needing_attention(containers),
        disk,
        alerts: Vec::new(),
        memory,
        backup_at: backup.0,
        backup_bytes: backup.1,
    }
}

/// What the rules look at. A source that is switched off, or has not answered yet, is `None`.
struct Seen<'a> {
    docker_failed: bool,
    rabbit_failed: bool,
    postgres_failed: bool,
    services: &'a [ops_types::ServiceHealth],
    containers: Option<&'a Containers>,
    disk: Option<&'a ops_types::Disk>,
    memory: Option<&'a ops_types::Memory>,
    queues: Option<&'a Queues>,
    databases: Option<&'a Databases>,
    migrations: Option<&'a Migrations>,
    /// Restarts in the last ten minutes, per container name.
    bursts: &'a std::collections::HashMap<String, u64>,
    disk_growth: Option<f64>,
    externals: Option<&'a Externals>,
    jobs: Option<&'a ops_types::Jobs>,
    backup_at: Option<u64>,
    now: u64,
}

/// One poll: ask every source, then replace the snapshot. A source that fails keeps its last good data.
pub async fn poll(config: &Config, client: &reqwest::Client, shared: &Shared, alerts: &mut Alerts, tracker: &mut Tracker) {
    let at = now();
    let fetched = docker::fetch(client, &config.docker_url, at).await;
    let docker_failed = fetched.is_err();
    let mut containers = fetched.map_err(|error| tracing::warn!(%error, "docker poll failed")).ok();
    // Stats are nice to have: a container that does not answer only loses its bars.
    if let Some(c) = containers.as_mut() {
        let ids: Vec<String> = c.containers.iter().filter(|x| x.state == "running").map(|x| x.id.clone()).collect();
        let readings = stats::fetch(client, &config.docker_url, &ids).await;
        stats::apply(c, &readings, &mut tracker.cpu, std::time::Instant::now());
        let all: Vec<String> = c.containers.iter().map(|x| x.id.clone()).collect();
        let details = docker::inspect(client, &config.docker_url, &all).await;
        for x in c.containers.iter_mut() {
            if let Some(i) = details.get(&x.id) {
                x.restart_count = i.restart_count;
                x.oom_killed = i.oom_killed;
                x.started_at = i.started_at;
            }
        }
    }
    let memory = stats::memory(&config.meminfo_path);
    scrape_services(config, client, tracker, at).await;

    let (rabbit_queues, rabbit_failed) = match &config.rabbitmq {
        None => (None, false),
        Some(r) => match queues::fetch(client, &r.url, &r.user, &r.password, &r.prefix, at).await {
            Ok(q) => (Some(q), false),
            Err(error) => {
                tracing::warn!(%error, "rabbitmq poll failed");
                (None, true)
            }
        },
    };

    let (mut dbs, mut migrations, mut postgres_failed) = (None, None, false);
    if let Some(pg) = &config.postgres {
        match postgres::databases(pg, config.request_timeout, at).await {
            Ok(d) => dbs = Some(d),
            Err(error) => {
                tracing::warn!(%error, "postgres poll failed");
                postgres_failed = true;
            }
        }
        if let (false, Some(path)) = (config.migration_databases.is_empty(), &config.migrations_journal) {
            match postgres::migrations(pg, &config.migration_databases, path, config.request_timeout, at).await {
                Ok(m) => migrations = Some(m),
                Err(error) => tracing::warn!(%error, "migration check failed"),
            }
        }
    }

    let services = check_services(config, client).await;
    let mut disk = disk::usage(&config.disk_path);
    let requests = tracker.requests(at);
    let externals = if !config.external_checks.is_empty() && at.saturating_sub(tracker.last_external) >= 60 {
        tracker.last_external = at;
        Some(check_externals(config, client, at).await)
    } else {
        None
    };
    let backup_file = match &config.backup_metric_path {
        Some(path) => tokio::fs::read_to_string(path).await.ok(),
        None => None,
    };
    let backup_at = backup_file.as_deref().and_then(external::parse_backup_metric);
    let backup_bytes = backup_file.as_deref().and_then(external::parse_backup_size);
    if !config.scan_paths.is_empty() && at.saturating_sub(tracker.last_scan) >= 600 {
        tracker.last_scan = at;
        let (roots, shared) = (config.scan_paths.clone(), shared.clone());
        tokio::spawn(async move {
            if let Ok(result) = tokio::task::spawn_blocking(move || crate::diskscan::scan(&roots, at)).await {
                shared.write().await.disk_scan = Some(result);
            }
        });
    }
    let observed = tracker.observe(at, containers.as_ref(), &services);

    let mut snapshot = shared.write().await;
    if let Some(d) = disk.as_mut() {
        d.days_until_full = tracker::days_until_full(&snapshot.history, d.used_percent);
    }
    if tracker.due(at) {
        let backlog = queues_backlog(rabbit_queues.as_ref().or(snapshot.queues.as_ref()));
        let connections = dbs.as_ref().or(snapshot.databases.as_ref()).map(|d| d.total_connections);
        let point = Point {
            at,
            disk_percent: disk.as_ref().map(|d| d.used_percent),
            memory_percent: memory.as_ref().map(|m| (m.total_bytes - m.available_bytes.min(m.total_bytes)) as f64 * 100.0 / m.total_bytes.max(1) as f64),
            queue_backlog: backlog,
            connections,
            services: services
                .iter()
                .map(|s| {
                    let r = requests.services.iter().find(|r| r.name == s.name);
                    ServicePoint { name: s.name.clone(), latency_ms: s.latency_ms, p95_ms: r.and_then(|r| r.p95_ms), per_second: r.map(|r| r.per_second) }
                })
                .collect(),
        };
        tracker::push_point(&mut snapshot.history, point);
    }
    snapshot.requests = Some(requests);
    snapshot.jobs = Some(tracker.jobs(at));
    if externals.is_some() {
        snapshot.externals = externals;
    }
    snapshot.backup_at = backup_at;
    snapshot.backup_bytes = backup_bytes;
    if let Some(c) = containers {
        snapshot.containers = Some(c);
    }
    if rabbit_queues.is_some() {
        snapshot.queues = rabbit_queues;
    }
    if dbs.is_some() {
        snapshot.databases = dbs;
    }
    if migrations.is_some() {
        snapshot.migrations = migrations;
    }
    let growth = disk.as_ref().and_then(|d| disk_growth(&snapshot.history, d.used_percent, at));
    let seen = Seen {
        externals: snapshot.externals.as_ref(),
        jobs: snapshot.jobs.as_ref(),
        backup_at: snapshot.backup_at,
        now: at,
        bursts: &observed.bursts,
        disk_growth: growth,
        docker_failed,
        rabbit_failed,
        postgres_failed,
        services: &services,
        containers: snapshot.containers.as_ref(),
        disk: disk.as_ref(),
        memory: memory.as_ref(),
        queues: snapshot.queues.as_ref(),
        databases: snapshot.databases.as_ref(),
        migrations: snapshot.migrations.as_ref(),
    };
    let mut messages = evaluate(config, alerts, at, &seen);
    messages.extend(alerts.end());
    let active = alerts.active();
    push_events(&mut snapshot.events, observed.events);
    push_events(&mut snapshot.events, messages.iter().map(|m| alert_event(at, m)).collect());
    if let Some(c) = snapshot.containers.as_ref() {
        let mut overview = overview(services, c, disk, memory, (snapshot.backup_at, snapshot.backup_bytes), at);
        overview.alerts = active;
        snapshot.overview = Some(overview);
    }
    if let Some(path) = config.state_path.as_deref().filter(|_| at.saturating_sub(tracker.last_save) >= 60) {
        tracker.last_save = at;
        state::save(path, &snapshot.history, &snapshot.events).await;
    }
    drop(snapshot);
    for text in messages {
        alerts::send(client, config.discord_webhook.as_deref(), &text).await;
    }
}

fn queues_backlog(q: Option<&Queues>) -> Option<u64> {
    q.map(|q| q.queues.iter().map(|x| x.ready + x.unacknowledged).sum())
}

/// One `/api/metrics` read per service, all at once. A service that does not answer just has no new sample.
async fn scrape_services(config: &Config, client: &reqwest::Client, tracker: &mut Tracker, at: u64) {
    let tasks: Vec<_> = config
        .services
        .iter()
        .map(|(name, url)| {
            let (client, name, url) = (client.clone(), name.clone(), url.clone());
            tokio::spawn(async move { metrics::fetch(&client, &url).await.map(|s| (name, s)) })
        })
        .collect();
    for task in tasks {
        if let Ok(Ok((name, scrape))) = task.await {
            tracker.record_scrape(&name, at, scrape);
        }
    }
}

/// The rules. Each says "is it wrong right now" and the engine decides when that is worth a message.
fn evaluate(config: &Config, alerts: &mut Alerts, at: u64, seen: &Seen) -> Vec<String> {
    alerts.begin();
    let mut out = Vec::new();
    let mut push = |m: Option<String>| out.extend(m);

    push(alerts.check(at, "docker", seen.docker_failed, 3, "🔴 Ops không đọc được Docker trên server (danh sách container có thể đã cũ).".into(), "✅ Ops đọc lại được Docker.".into()));
    if config.rabbitmq.is_some() {
        push(alerts.check(at, "rabbitmq", seen.rabbit_failed, 3, "🔴 Ops không đọc được RabbitMQ (hàng đợi có thể đang hỏng).".into(), "✅ Ops đọc lại được RabbitMQ.".into()));
    }
    if config.postgres.is_some() {
        push(alerts.check(at, "postgres", seen.postgres_failed, 3, "🔴 Ops không kết nối được Postgres.".into(), "✅ Ops kết nối lại được Postgres.".into()));
    }
    if let Some(m) = seen.memory {
        // Available memory (what a new process can get), not free pages: the kernel keeps the rest as cache.
        let percent = m.available_bytes as f64 * 100.0 / m.total_bytes.max(1) as f64;
        let line = if alerts.is_firing("memory") { 15.0 } else { 10.0 };
        push(alerts.check(
            at,
            "memory",
            percent < line,
            3,
            format!("🔴 RAM của server còn {:.1} GB trống ({:.0}%). Hết RAM thì kernel sẽ tắt container.", m.available_bytes as f64 / 1_073_741_824.0, percent),
            "✅ RAM của server đã thoải mái trở lại.".into(),
        ));
    }
    if let Some(d) = seen.disk {
        // Once raised, it clears only 5 points lower, so a disk hovering at the line does not flap.
        let line = if alerts.is_firing("disk") { config.disk_alert_percent - 5.0 } else { config.disk_alert_percent };
        let free_gb = d.free_bytes as f64 / 1_073_741_824.0;
        push(alerts.check(
            at,
            "disk",
            d.used_percent >= line,
            1,
            format!("🔴 Đĩa server đã dùng {:.1}% (còn {:.1} GB). Đĩa đầy thì RabbitMQ và database sẽ hỏng.", d.used_percent, free_gb),
            format!("✅ Đĩa server đã xuống {:.1}% (còn {:.1} GB).", d.used_percent, free_gb),
        ));
    }
    for s in seen.services {
        push(alerts.check(
            at,
            &format!("service:{}", s.name),
            !s.up,
            2,
            format!("🔴 Service {} không trả lời /api/health ({}).", s.name, s.detail),
            format!("✅ Service {} đã trả lời lại.", s.name),
        ));
    }
    if let Some(e) = seen.externals {
        for c in &e.checks {
            push(alerts.check(
                at,
                &format!("external:{}", c.name),
                !c.up,
                6,
                format!("🔴 {} không vào được từ internet ({}). Khách đang không dùng được, dù service bên trong có thể vẫn ổn.", c.name, c.detail),
                format!("✅ {} vào được từ internet trở lại.", c.name),
            ));
            if let Some(days) = c.tls_days_left {
                let line = if alerts.is_firing(&format!("tls:{}", c.name)) { external::TLS_WARN_DAYS + 7 } else { external::TLS_WARN_DAYS };
                push(alerts.check(
                    at,
                    &format!("tls:{}", c.name),
                    days < line,
                    1,
                    format!("🔴 Chứng chỉ TLS của {} còn {} ngày (Caddy đáng lẽ đã gia hạn).", c.name, days),
                    format!("✅ Chứng chỉ TLS của {} đã được gia hạn.", c.name),
                ));
            }
        }
    }
    if let Some(j) = seen.jobs {
        for job in &j.jobs {
            push(alerts.check(
                at,
                &format!("job:{}:{}", job.service, job.job),
                job.consecutive_failures >= 2,
                1,
                format!("🔴 Job {} của {} đã thất bại {} lần liên tiếp.", job.job, job.service, job.consecutive_failures),
                format!("✅ Job {} của {} chạy được trở lại.", job.job, job.service),
            ));
        }
    }
    if let Some(b) = seen.backup_at {
        let hours = seen.now.saturating_sub(b) / 3600;
        push(alerts.check(
            at,
            "backup",
            hours >= 26,
            1,
            format!("🔴 Bản backup gần nhất đã {hours} giờ trước (lẽ ra mỗi ngày một bản)."),
            "✅ Backup đã chạy lại.".into(),
        ));
    }
    if let Some(g) = seen.disk_growth {
        let line = if alerts.is_firing("disk-growth") { 3.0 } else { 5.0 };
        push(alerts.check(
            at,
            "disk-growth",
            g >= line,
            1,
            format!("🔴 Đĩa tăng {g:.1} điểm % trong 1 giờ qua. Cứ đà này sẽ đầy sớm, nên xem cái gì đang ghi nhiều."),
            "✅ Đĩa không còn tăng nhanh.".into(),
        ));
    }
    if let Some(c) = seen.containers {
        let bad = needing_attention(c);
        for container in &c.containers {
            let burst = seen.bursts.get(&container.name).copied().unwrap_or(0);
            push(alerts.check(
                at,
                &format!("restart:{}", container.name),
                burst >= tracker::RESTART_BURST,
                1,
                format!("🔴 Container {} khởi động lại {} lần trong 10 phút (đang lặp lỗi).", container.name, burst),
                format!("✅ Container {} không còn khởi động lại liên tục.", container.name),
            ));
            push(alerts.check(
                at,
                &format!("oom:{}", container.name),
                container.oom_killed && container.state != "running",
                1,
                format!("🔴 Container {} bị kernel kill vì hết RAM.", container.name),
                format!("✅ Container {} chạy lại sau khi hết RAM.", container.name),
            ));
            push(alerts.check(
                at,
                &format!("container:{}", container.name),
                bad.contains(&container.name),
                2,
                format!("🔴 Container {} đang {} ({}).", container.name, container.state, container.status),
                format!("✅ Container {} đã ổn lại.", container.name),
            ));
        }
    }
    if let Some(q) = seen.queues {
        for queue in q.queues.iter().filter(|q| q.dead_letter) {
            let waiting = queue.ready + queue.unacknowledged;
            push(alerts.check(
                at,
                &format!("queue:{}", queue.name),
                waiting > 0,
                1,
                format!("🔴 Hàng đợi {} có {} tin nhắn lỗi vĩnh viễn, cần người xem.", queue.name, waiting),
                format!("✅ Hàng đợi {} đã trống.", queue.name),
            ));
        }
    }
    if let Some(d) = seen.databases {
        let percent = if d.max_connections > 0 { d.total_connections as f64 * 100.0 / d.max_connections as f64 } else { 0.0 };
        push(alerts.check(
            at,
            "connections",
            percent >= 80.0,
            2,
            format!("🔴 Postgres đang dùng {}/{} kết nối ({:.0}%).", d.total_connections, d.max_connections, percent),
            "✅ Số kết nối Postgres đã giảm.".into(),
        ));
    }
    if let Some(m) = seen.migrations {
        for db in &m.databases {
            // Pending is normal for a few minutes around a deploy (the code is copied before the migration runs),
            // so it must last before it is worth a message.
            push(alerts.check(
                at,
                &format!("migration:{}", db.database),
                db.state == MigrationState::Pending,
                30,
                format!("🔴 Database {} còn {} migration chưa áp ({}).", db.database, db.pending.len(), db.pending.join(", ")),
                format!("✅ Database {} đã áp đủ migration.", db.database),
            ));
            push(alerts.check(
                at,
                &format!("migration-read:{}", db.database),
                db.state == MigrationState::Unreachable,
                3,
                format!("🔴 Ops không đọc được migration của {} ({}).", db.database, db.error.clone().unwrap_or_default()),
                format!("✅ Ops đọc lại được migration của {}.", db.database),
            ));
        }
    }
    out
}

async fn check_externals(config: &Config, client: &reqwest::Client, at: u64) -> Externals {
    let tasks: Vec<_> = config
        .external_checks
        .iter()
        .map(|(name, url)| {
            let (client, name, url, timeout) = (client.clone(), name.clone(), url.clone(), config.request_timeout);
            tokio::spawn(async move { external::check(&client, &name, &url, timeout).await })
        })
        .collect();
    let mut checks = Vec::new();
    for task in tasks {
        if let Ok(result) = task.await {
            checks.push(result);
        }
    }
    Externals { generated_at: at, checks }
}

async fn check_services(config: &Config, client: &reqwest::Client) -> Vec<ops_types::ServiceHealth> {
    let tasks: Vec<_> = config
        .services
        .iter()
        .map(|(name, url)| {
            let (client, name, url) = (client.clone(), name.clone(), url.clone());
            tokio::spawn(async move { health::check(&client, &name, &url).await })
        })
        .collect();
    let mut out = Vec::new();
    for task in tasks {
        if let Ok(result) = task.await {
            out.push(result);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ops_types::{Container, Health};

    fn container(name: &str, state: &str, status: &str, health: Option<Health>) -> Container {
        Container {
            name: name.into(),
            service: None,
            image: "img".into(),
            tag: None,
            image_id: "x".into(),
            state: state.into(),
            status: status.into(),
            health,
            created_at: 0,
            id: String::new(),
            cpu_percent: None,
            memory_bytes: None,
            restart_count: 0,
            oom_killed: false,
            started_at: None,
            ports: vec![],
            mounts: vec![],
        }
    }

    #[test]
    fn disk_growth_needs_half_an_hour_of_history() {
        let p = |at, d| Point { at, disk_percent: Some(d), memory_percent: None, queue_backlog: None, connections: None, services: vec![] };
        let mut h = VecDeque::new();
        h.push_back(p(9_000, 50.0));
        assert_eq!(disk_growth(&h, 56.0, 9_600), None);
        assert_eq!(disk_growth(&h, 56.0, 11_000), Some(6.0));
    }

    #[test]
    fn flags_what_needs_a_look() {
        let containers = Containers {
            generated_at: 0,
            containers: vec![
                container("ok", "running", "Up 1 hour (healthy)", Some(Health::Healthy)),
                container("sick", "running", "Up 1 hour (unhealthy)", Some(Health::Unhealthy)),
                container("stuck", "created", "Created", None),
                container("init-ok", "exited", "Exited (0) 1 hour ago", None),
                container("init-failed", "exited", "Exited (22) 9 seconds ago", None),
            ],
            images: vec![],
            docker: None,
        };
        assert_eq!(needing_attention(&containers), vec!["sick", "stuck", "init-failed"]);
    }
}
