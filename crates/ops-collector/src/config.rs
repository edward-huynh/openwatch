use std::{env, time::Duration};

/// Everything comes from the environment. A missing or bad value stops the start with a message that names it.
#[derive(Debug, Clone)]
pub struct RabbitConfig {
    pub url: String,
    pub user: String,
    pub password: String,
    /// Only queues whose name starts with this are shown. Empty: all of them.
    pub prefix: String,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub token: String,
    /// The read-only Docker socket proxy, for example `http://ops-docker-proxy:2375`.
    pub docker_url: String,
    /// `name=url` pairs; each is called on `/api/health`.
    pub services: Vec<(String, String)>,
    /// Any path on the filesystem to report (a bind mount from the host shows the host's disk).
    pub disk_path: String,
    pub poll_interval: Duration,
    pub request_timeout: Duration,
    /// Where alerts go. Without it they are only written to the log.
    pub discord_webhook: Option<String>,
    pub disk_alert_percent: f64,
    pub alert_repeat: Duration,
    pub rabbitmq: Option<RabbitConfig>,
    /// A read-only login (see docs/POSTGRES.md). The database name in it is only where statistics are read.
    pub postgres: Option<tokio_postgres::Config>,
    /// Databases whose `drizzle.__drizzle_migrations` is compared with the journal.
    pub migration_databases: Vec<String>,
    pub migrations_journal: Option<String>,
    /// The host's `/proc/meminfo`, bind-mounted into the container.
    pub meminfo_path: String,
    /// `name=https://url` pairs checked from the outside every minute (status and certificate expiry).
    pub external_checks: Vec<(String, String)>,
    /// The file `backup-db.sh` writes for monitoring (mounted read-only); its age is the age of the last backup.
    pub backup_metric_path: Option<String>,
    /// Where history and events are kept across restarts. Without it they live in memory only.
    pub state_path: Option<String>,
    /// `label=path` pairs: read-only mounts of host folders to measure (label is what the app shows).
    pub scan_paths: Vec<(String, String)>,
    /// The Docker proxy that may change things, and the token that unlocks it. Both or neither: without them the
    /// collector cannot change anything.
    pub admin: Option<(String, String)>,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        Self::from_lookup(|key| env::var(key).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let token = get("OPS_TOKEN").filter(|v| !v.is_empty()).ok_or("OPS_TOKEN is required")?;
        if token.len() < 16 {
            return Err("OPS_TOKEN must be at least 16 characters".into());
        }
        Ok(Self {
            port: number(&get, "PORT", 9200u16, 1, 65535)?,
            token,
            docker_url: get("DOCKER_URL").unwrap_or_else(|| "http://ops-docker-proxy:2375".into()).trim_end_matches('/').to_string(),
            services: parse_services(&get("SERVICES").unwrap_or_default())?,
            disk_path: get("DISK_PATH").unwrap_or_else(|| "/".into()),
            poll_interval: Duration::from_millis(number(&get, "POLL_INTERVAL_MS", 10_000u64, 500, 3_600_000)?),
            request_timeout: Duration::from_millis(number(&get, "REQUEST_TIMEOUT_MS", 3_000u64, 100, 60_000)?),
            discord_webhook: match get("DISCORD_WEBHOOK_URL").filter(|v| !v.is_empty()) {
                Some(url) if url.starts_with("https://discord.com/api/webhooks/") || url.starts_with("https://discordapp.com/api/webhooks/") => Some(url),
                Some(_) => return Err("DISCORD_WEBHOOK_URL must be a https://discord.com/api/webhooks/... URL".into()),
                None => None,
            },
            disk_alert_percent: number(&get, "DISK_ALERT_PERCENT", 80.0f64, 10.0, 99.0)?,
            alert_repeat: Duration::from_secs(60 * number(&get, "ALERT_REPEAT_MINUTES", 360u64, 5, 10_080)?),
            rabbitmq: match get("RABBITMQ_URL").filter(|v| !v.is_empty()) {
                None => None,
                Some(url) => Some(RabbitConfig {
                    url: url.trim_end_matches('/').to_string(),
                    user: get("RABBITMQ_USER").filter(|v| !v.is_empty()).ok_or("RABBITMQ_USER is required with RABBITMQ_URL")?,
                    password: get("RABBITMQ_PASSWORD").filter(|v| !v.is_empty()).ok_or("RABBITMQ_PASSWORD is required with RABBITMQ_URL")?,
                    prefix: get("RABBITMQ_QUEUE_PREFIX").unwrap_or_default(),
                }),
            },
            postgres: match get("POSTGRES_URL").filter(|v| !v.is_empty()) {
                None => None,
                Some(url) => Some(url.parse::<tokio_postgres::Config>().map_err(|_| "POSTGRES_URL is not a valid connection string".to_string())?),
            },
            migration_databases: get("MIGRATION_DATABASES").unwrap_or_default().split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect(),
            migrations_journal: get("MIGRATIONS_JOURNAL").filter(|v| !v.is_empty()),
            external_checks: parse_services(&get("EXTERNAL_CHECKS").unwrap_or_default())?,
            backup_metric_path: get("BACKUP_METRIC_PATH").filter(|v| !v.is_empty()),
            admin: match (get("DOCKER_ADMIN_URL").filter(|v| !v.is_empty()), get("OPS_ADMIN_TOKEN").filter(|v| !v.is_empty())) {
                (Some(url), Some(token)) if token.len() >= 16 => Some((url.trim_end_matches('/').to_string(), token)),
                (Some(_), Some(_)) => return Err("OPS_ADMIN_TOKEN must be at least 16 characters".into()),
                _ => None,
            },
            scan_paths: parse_services(&get("SCAN_PATHS").unwrap_or_default())?,
            state_path: get("STATE_PATH").filter(|v| !v.is_empty()),
            meminfo_path: get("MEMINFO_PATH").filter(|v| !v.is_empty()).unwrap_or_else(|| "/proc/meminfo".into()),
        })
    }
}

fn number<T: std::str::FromStr + PartialOrd + Copy>(
    get: &impl Fn(&str) -> Option<String>,
    key: &str,
    default: T,
    min: T,
    max: T,
) -> Result<T, String> {
    match get(key).filter(|v| !v.is_empty()) {
        None => Ok(default),
        Some(raw) => match raw.parse::<T>() {
            Ok(v) if v >= min && v <= max => Ok(v),
            _ => Err(format!("{key} is out of range or not a number: {raw}")),
        },
    }
}

fn parse_services(raw: &str) -> Result<Vec<(String, String)>, String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((name, url)) if !name.trim().is_empty() && !url.trim().is_empty() => {
                Ok((name.trim().to_string(), url.trim().trim_end_matches('/').to_string()))
            }
            _ => Err(format!("SERVICES entry must look like name=url, got: {pair}")),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn config(pairs: &[(&str, &str)]) -> Result<Config, String> {
        let map: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Config::from_lookup(|k| map.get(k).cloned())
    }

    #[test]
    fn needs_a_long_token() {
        assert!(config(&[]).unwrap_err().contains("OPS_TOKEN"));
        assert!(config(&[("OPS_TOKEN", "short")]).unwrap_err().contains("16"));
    }

    #[test]
    fn parses_services_and_defaults() {
        let c = config(&[("OPS_TOKEN", "0123456789abcdef"), ("SERVICES", "identity=http://identity:8080/, media=http://media:8080")]).unwrap();
        assert_eq!(c.services, vec![("identity".into(), "http://identity:8080".into()), ("media".into(), "http://media:8080".into())]);
        assert_eq!(c.port, 9200);
    }

    #[test]
    fn rejects_a_bad_service_entry_and_bad_numbers() {
        assert!(config(&[("OPS_TOKEN", "0123456789abcdef"), ("SERVICES", "identity")]).is_err());
        assert!(config(&[("OPS_TOKEN", "0123456789abcdef"), ("PORT", "0")]).unwrap_err().contains("PORT"));
    }

    #[test]
    fn reads_the_optional_sources() {
        let base = [("OPS_TOKEN", "0123456789abcdef")];
        let c = config(&base).unwrap();
        assert!(c.rabbitmq.is_none() && c.postgres.is_none() && c.migration_databases.is_empty());
        assert!(config(&[base[0], ("RABBITMQ_URL", "http://rabbitmq:15672")]).unwrap_err().contains("RABBITMQ_USER"));
        let c = config(&[
            base[0],
            ("RABBITMQ_URL", "http://rabbitmq:15672/"),
            ("RABBITMQ_USER", "monitor"),
            ("RABBITMQ_PASSWORD", "x"),
            ("POSTGRES_URL", "postgresql://ow_monitor:pw@postgres:5432/postgres"),
            ("MIGRATION_DATABASES", "app_main, app_events"),
        ])
        .unwrap();
        assert_eq!(c.rabbitmq.unwrap().url, "http://rabbitmq:15672");
        assert_eq!(c.postgres.unwrap().get_user(), Some("ow_monitor"));
        assert_eq!(c.migration_databases, vec!["app_main", "app_events"]);
        assert!(config(&[base[0], ("POSTGRES_URL", "not a url at all ===")]).is_err());
    }

    #[test]
    fn only_accepts_a_discord_webhook() {
        assert!(config(&[("OPS_TOKEN", "0123456789abcdef"), ("DISCORD_WEBHOOK_URL", "https://evil.example/x")]).is_err());
        let c = config(&[("OPS_TOKEN", "0123456789abcdef"), ("DISCORD_WEBHOOK_URL", "https://discord.com/api/webhooks/1/abc")]).unwrap();
        assert!(c.discord_webhook.is_some());
        assert_eq!(c.disk_alert_percent, 80.0);
    }
}
