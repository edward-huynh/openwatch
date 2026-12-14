//! Reads each service's `/api/metrics` (Prometheus text) and turns the request-duration histogram into rates and
//! percentiles over a window. Only the `http_request_duration_seconds_bucket` lines are used.

use ops_types::{RouteTiming, ServiceRequests};
use std::collections::HashMap;

/// Cumulative counts per upper bound (seconds), ascending; the last bound is `f64::INFINITY`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Histogram {
    pub bounds: Vec<f64>,
    pub counts: Vec<f64>,
}

impl Histogram {
    fn add(&mut self, bound: f64, count: f64) {
        match self.bounds.iter().position(|b| *b == bound) {
            Some(i) => self.counts[i] += count,
            None => {
                let at = self.bounds.iter().position(|b| *b > bound).unwrap_or(self.bounds.len());
                self.bounds.insert(at, bound);
                self.counts.insert(at, count);
            }
        }
    }

    pub fn total(&self) -> f64 {
        self.counts.last().copied().unwrap_or(0.0)
    }

    /// This histogram minus an earlier one of the same process. `None` when a counter went down (a restart).
    fn minus(&self, before: &Histogram) -> Option<Histogram> {
        if self.bounds != before.bounds && !before.bounds.is_empty() {
            return None;
        }
        let mut counts = self.counts.clone();
        for (i, c) in counts.iter_mut().enumerate() {
            let earlier = before.counts.get(i).copied().unwrap_or(0.0);
            if *c < earlier {
                return None;
            }
            *c -= earlier;
        }
        Some(Histogram { bounds: self.bounds.clone(), counts })
    }

    /// Prometheus' `histogram_quantile`: linear inside the bucket the rank falls in.
    pub fn quantile(&self, q: f64) -> Option<f64> {
        let total = self.total();
        if total <= 0.0 {
            return None;
        }
        let rank = q * total;
        let i = self.counts.iter().position(|c| *c >= rank)?;
        if self.bounds[i].is_infinite() {
            // Slower than the last finite bound: report that bound (the honest lower limit).
            return self.bounds.iter().rev().find(|b| b.is_finite()).copied();
        }
        let (lower, below) = if i == 0 { (0.0, 0.0) } else { (self.bounds[i - 1], self.counts[i - 1]) };
        let in_bucket = self.counts[i] - below;
        if in_bucket <= 0.0 {
            return Some(self.bounds[i]);
        }
        Some(lower + (self.bounds[i] - lower) * (rank - below) / in_bucket)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scrape {
    pub all: Histogram,
    pub errors_5xx: f64,
    pub routes: HashMap<(String, String), (Histogram, f64)>,
    /// `cron_job_runs_total` by (job, status), `cron_job_consecutive_failures` by job, `ai_tokens_total` by (kind, direction).
    pub job_runs: HashMap<(String, String), f64>,
    pub job_failures: HashMap<String, f64>,
    pub ai_tokens: HashMap<(String, String), f64>,
}

/// Routes the collector itself hits all the time would swamp the figures.
fn ignored(route: &str) -> bool {
    route == "/api/health" || route == "/api/metrics"
}

fn label<'a>(labels: &'a str, key: &str) -> Option<&'a str> {
    let pattern = format!("{key}=\"");
    let start = labels.find(&pattern)? + pattern.len();
    let end = labels[start..].find('"')? + start;
    Some(&labels[start..end])
}

pub fn parse(text: &str) -> Scrape {
    let mut scrape = Scrape::default();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("cron_job_runs_total{").or_else(|| line.strip_prefix("cron_job_consecutive_failures{")).or_else(|| line.strip_prefix("ai_tokens_total{")) {
            if let Some((labels, value)) = rest.rsplit_once("} ") {
                let Ok(n) = value.trim().parse::<f64>() else { continue };
                if line.starts_with("cron_job_runs_total") {
                    if let (Some(job), Some(status)) = (label(labels, "job"), label(labels, "status")) {
                        scrape.job_runs.insert((job.to_string(), status.to_string()), n);
                    }
                } else if line.starts_with("cron_job_consecutive_failures") {
                    if let Some(job) = label(labels, "job") {
                        scrape.job_failures.insert(job.to_string(), n);
                    }
                } else if let (Some(kind), Some(direction)) = (label(labels, "kind"), label(labels, "direction")) {
                    scrape.ai_tokens.insert((kind.to_string(), direction.to_string()), n);
                }
            }
            continue;
        }
        let Some(rest) = line.strip_prefix("http_request_duration_seconds_bucket{") else { continue };
        let Some((labels, value)) = rest.rsplit_once("} ") else { continue };
        let (Some(le), Some(route), Some(method), Ok(count)) = (label(labels, "le"), label(labels, "route"), label(labels, "method"), value.trim().parse::<f64>()) else { continue };
        if ignored(route) {
            continue;
        }
        let bound = if le == "+Inf" { f64::INFINITY } else if let Ok(b) = le.parse::<f64>() { b } else { continue };
        let server_error = label(labels, "status").is_some_and(|s| s.starts_with('5'));
        scrape.all.add(bound, count);
        let entry = scrape.routes.entry((method.to_string(), route.to_string())).or_default();
        entry.0.add(bound, count);
        if bound.is_infinite() && server_error {
            scrape.errors_5xx += count;
            entry.1 += count;
        }
    }
    scrape
}

pub async fn fetch(client: &reqwest::Client, base: &str) -> Result<Scrape, String> {
    let response = client.get(format!("{base}/api/metrics")).send().await.map_err(|e| format!("metrics: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("metrics: HTTP {}", response.status()));
    }
    Ok(parse(&response.text().await.map_err(|e| format!("metrics: {e}"))?))
}

/// What happened between two scrapes of the same process.
pub fn between(name: &str, before: &Scrape, now: &Scrape, seconds: f64) -> Option<ServiceRequests> {
    let all = now.all.minus(&before.all)?;
    let errors = (now.errors_5xx - before.errors_5xx).max(0.0);
    let requests = all.total();
    let mut routes: Vec<RouteTiming> = now
        .routes
        .iter()
        .filter_map(|(key, (hist, _))| {
            let delta = match before.routes.get(key) {
                Some((earlier, _)) => hist.minus(earlier)?,
                None => hist.clone(),
            };
            let count = delta.total();
            (count >= 1.0).then(|| RouteTiming { method: key.0.clone(), route: key.1.clone(), requests: count as u64, p95_ms: delta.quantile(0.95).unwrap_or(0.0) * 1000.0 })
        })
        .collect();
    routes.sort_by(|a, b| b.p95_ms.total_cmp(&a.p95_ms));
    routes.truncate(5);
    Some(ServiceRequests {
        name: name.to_string(),
        requests: requests as u64,
        per_second: if seconds > 0.0 { requests / seconds } else { 0.0 },
        errors_5xx: errors as u64,
        error_rate: if requests > 0.0 { errors / requests } else { 0.0 },
        p50_ms: all.quantile(0.5).map(|s| s * 1000.0),
        p95_ms: all.quantile(0.95).map(|s| s * 1000.0),
        slow_routes: routes,
    })
}

/// The newest job and AI figures of one service.
pub fn jobs_of(service: &str, scrape: &Scrape, jobs: &mut Vec<ops_types::JobStat>, ai: &mut Vec<ops_types::AiTokens>) {
    let mut names: Vec<&String> = scrape.job_runs.keys().map(|k| &k.0).chain(scrape.job_failures.keys()).collect();
    names.sort();
    names.dedup();
    let runs = |job: &str, status: &str| scrape.job_runs.get(&(job.to_string(), status.to_string())).copied().unwrap_or(0.0) as u64;
    for job in names {
        jobs.push(ops_types::JobStat {
            service: service.to_string(),
            job: job.clone(),
            ok: runs(job, "ok"),
            failed: runs(job, "failed"),
            skipped: runs(job, "skipped"),
            consecutive_failures: scrape.job_failures.get(job).copied().unwrap_or(0.0) as u64,
        });
    }
    let mut kinds: Vec<&String> = scrape.ai_tokens.keys().map(|k| &k.0).collect();
    kinds.sort();
    kinds.dedup();
    let tokens = |kind: &str, dir: &str| scrape.ai_tokens.get(&(kind.to_string(), dir.to_string())).copied().unwrap_or(0.0) as u64;
    for kind in kinds {
        ai.push(ops_types::AiTokens {
            service: service.to_string(),
            kind: kind.clone(),
            input: tokens(kind, "input"),
            output: tokens(kind, "output"),
            cache: tokens(kind, "cache_read") + tokens(kind, "cache_write"),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_job_and_ai_counters() {
        let text = "cron_job_runs_total{job=\"digest\",status=\"ok\"} 4\ncron_job_runs_total{job=\"digest\",status=\"failed\"} 1\ncron_job_consecutive_failures{job=\"digest\"} 1\nai_tokens_total{kind=\"blog\",direction=\"input\"} 1200\nai_tokens_total{kind=\"blog\",direction=\"output\"} 300\n";
        let s = parse(text);
        let (mut jobs, mut ai) = (vec![], vec![]);
        jobs_of("content", &s, &mut jobs, &mut ai);
        assert_eq!((jobs[0].ok, jobs[0].failed, jobs[0].consecutive_failures), (4, 1, 1));
        assert_eq!((ai[0].input, ai[0].output), (1200, 300));
    }

    fn text(fast: u32, slow: u32, errors: u32) -> String {
        // 0.01 s and 0.5 s buckets; `fast` requests under 10 ms, `slow` between 10 ms and 500 ms.
        let total = fast + slow;
        format!(
            "# HELP x\nhttp_request_duration_seconds_bucket{{le=\"0.01\",method=\"GET\",route=\"/api/a\",status=\"200\"}} {fast}\n\
             http_request_duration_seconds_bucket{{le=\"0.5\",method=\"GET\",route=\"/api/a\",status=\"200\"}} {total}\n\
             http_request_duration_seconds_bucket{{le=\"+Inf\",method=\"GET\",route=\"/api/a\",status=\"200\"}} {total}\n\
             http_request_duration_seconds_bucket{{le=\"0.01\",method=\"GET\",route=\"/api/b\",status=\"500\"}} 0\n\
             http_request_duration_seconds_bucket{{le=\"0.5\",method=\"GET\",route=\"/api/b\",status=\"500\"}} {errors}\n\
             http_request_duration_seconds_bucket{{le=\"+Inf\",method=\"GET\",route=\"/api/b\",status=\"500\"}} {errors}\n\
             http_request_duration_seconds_bucket{{le=\"+Inf\",method=\"GET\",route=\"/api/health\",status=\"200\"}} 9999\n"
        )
    }

    #[test]
    fn parses_and_skips_the_health_route() {
        let s = parse(&text(90, 10, 2));
        assert_eq!(s.all.total(), 102.0);
        assert_eq!(s.errors_5xx, 2.0);
        assert!(!s.routes.contains_key(&("GET".into(), "/api/health".into())));
    }

    #[test]
    fn percentiles_and_rates_over_a_window() {
        let before = parse(&text(0, 0, 0));
        let now = parse(&text(90, 10, 0));
        let r = between("events", &before, &now, 10.0).unwrap();
        assert_eq!(r.requests, 100);
        assert_eq!(r.per_second, 10.0);
        // p50 sits inside the first bucket (under 10 ms); p95 inside the second, between 10 and 500 ms.
        assert!(r.p50_ms.unwrap() < 10.0);
        let p95 = r.p95_ms.unwrap();
        assert!(p95 > 10.0 && p95 < 500.0, "p95 {p95}");
        assert_eq!(r.slow_routes[0].route, "/api/a");
    }

    #[test]
    fn counts_server_errors() {
        let r = between("x", &parse(&text(0, 0, 0)), &parse(&text(8, 0, 2)), 10.0).unwrap();
        assert_eq!(r.errors_5xx, 2);
        assert!((r.error_rate - 0.2).abs() < 1e-9);
    }

    #[test]
    fn a_restart_gives_no_figures() {
        assert!(between("x", &parse(&text(100, 0, 0)), &parse(&text(5, 0, 0)), 10.0).is_none());
    }
}
