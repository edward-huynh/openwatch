//! CPU and memory per container (Docker's stats endpoint) and for the host (`/proc/meminfo`).

use ops_types::{Containers, Memory};
use serde_json::Value;
use std::{collections::HashMap, time::Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawStats {
    /// CPU time used since the container started, in nanoseconds.
    pub cpu_total_ns: u64,
    /// Memory in use without the page cache.
    pub memory_bytes: u64,
}

/// Remembers the last CPU reading of each container: usage is a running total, so the percentage is the change
/// between two polls divided by the time between them.
#[derive(Default)]
pub struct CpuTracker {
    previous: HashMap<String, (Instant, u64)>,
}

impl CpuTracker {
    pub fn percent(&mut self, id: &str, now: Instant, total_ns: u64) -> Option<f64> {
        let before = self.previous.insert(id.to_string(), (now, total_ns))?;
        let seconds = now.duration_since(before.0).as_secs_f64();
        if seconds <= 0.0 || total_ns < before.1 {
            return None;
        }
        Some((total_ns - before.1) as f64 / 1e9 / seconds * 100.0)
    }

    pub fn forget_except(&mut self, ids: &[&str]) {
        self.previous.retain(|id, _| ids.contains(&id.as_str()));
    }
}

pub fn parse_stats(value: &Value) -> Option<RawStats> {
    let cpu_total_ns = value.pointer("/cpu_stats/cpu_usage/total_usage")?.as_u64()?;
    let usage = value.pointer("/memory_stats/usage").and_then(Value::as_u64).unwrap_or(0);
    // cgroup v2 reports `inactive_file`, v1 `total_inactive_file` or `cache`: reclaimable cache, not real use.
    let cache = ["inactive_file", "total_inactive_file", "cache"].iter().find_map(|k| value.pointer(&format!("/memory_stats/stats/{k}")).and_then(Value::as_u64)).unwrap_or(0);
    Some(RawStats { cpu_total_ns, memory_bytes: usage.saturating_sub(cache) })
}

/// One call per running container, all at once. A container that does not answer is simply left out.
pub async fn fetch(client: &reqwest::Client, base: &str, ids: &[String]) -> HashMap<String, RawStats> {
    let tasks: Vec<_> = ids
        .iter()
        .map(|id| {
            let (client, url, id) = (client.clone(), format!("{base}/containers/{id}/stats?stream=false&one-shot=true"), id.clone());
            tokio::spawn(async move {
                let value = client.get(url).send().await.ok()?.json::<Value>().await.ok()?;
                parse_stats(&value).map(|s| (id, s))
            })
        })
        .collect();
    let mut out = HashMap::new();
    for task in tasks {
        if let Ok(Some((id, stats))) = task.await {
            out.insert(id, stats);
        }
    }
    out
}

pub fn apply(containers: &mut Containers, stats: &HashMap<String, RawStats>, tracker: &mut CpuTracker, now: Instant) {
    let live: Vec<&str> = containers.containers.iter().filter(|c| c.state == "running").map(|c| c.id.as_str()).collect();
    tracker.forget_except(&live);
    for c in containers.containers.iter_mut().filter(|c| c.state == "running") {
        if let Some(s) = stats.get(&c.id) {
            c.memory_bytes = Some(s.memory_bytes);
            c.cpu_percent = tracker.percent(&c.id, now, s.cpu_total_ns);
        }
    }
}

/// `MemTotal`, `MemAvailable`, `SwapTotal` and `SwapFree` of the host (the file is bind-mounted into the container).
pub fn memory(path: &str) -> Option<Memory> {
    parse_meminfo(&std::fs::read_to_string(path).ok()?)
}

pub fn parse_meminfo(text: &str) -> Option<Memory> {
    let kb = |key: &str| -> Option<u64> { text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':')?.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()).map(|n| n * 1024) };
    Some(Memory { total_bytes: kb("MemTotal")?, available_bytes: kb("MemAvailable")?, swap_total_bytes: kb("SwapTotal").unwrap_or(0), swap_free_bytes: kb("SwapFree").unwrap_or(0) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn cpu_is_the_change_between_two_polls() {
        let mut t = CpuTracker::default();
        let start = Instant::now();
        assert_eq!(t.percent("a", start, 1_000_000_000), None);
        // 0.5 s of CPU in 10 s is 5% of one core.
        let p = t.percent("a", start + Duration::from_secs(10), 1_500_000_000).unwrap();
        assert!((p - 5.0).abs() < 0.01, "{p}");
        // A counter that went down (the container restarted) gives nothing instead of a negative number.
        assert_eq!(t.percent("a", start + Duration::from_secs(20), 10), None);
    }

    #[test]
    fn memory_leaves_out_the_page_cache() {
        let v = json!({"cpu_stats": {"cpu_usage": {"total_usage": 42}}, "memory_stats": {"usage": 300, "stats": {"inactive_file": 100}}});
        assert_eq!(parse_stats(&v), Some(RawStats { cpu_total_ns: 42, memory_bytes: 200 }));
        assert_eq!(parse_stats(&json!({})), None);
    }

    #[test]
    fn reads_meminfo() {
        let m = parse_meminfo("MemTotal:        4018000 kB\nMemFree:  100 kB\nMemAvailable:    1000000 kB\nSwapTotal:       2097148 kB\nSwapFree:        2000000 kB\n").unwrap();
        assert_eq!(m.total_bytes, 4_018_000 * 1024);
        assert_eq!(m.available_bytes, 1_000_000 * 1024);
        assert_eq!(m.swap_total_bytes, 2_097_148 * 1024);
        assert!(parse_meminfo("nothing").is_none());
    }
}
