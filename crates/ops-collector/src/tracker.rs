//! What the collector remembers between polls: the last few request histograms (for rates and percentiles), the CPU
//! readings, and a day of history for the trend charts and the "disk full in N days" line.

use crate::{metrics::{self, Scrape}, stats::CpuTracker};
use ops_types::{Containers, Event, Point, Requests, ServiceHealth};
use std::collections::{HashMap, VecDeque};

/// Request figures cover about this many seconds.
pub const WINDOW_SECONDS: u64 = 300;
/// A history point is kept at most this often, and for a day.
const POINT_EVERY: u64 = 30;
const POINT_LIMIT: usize = 24 * 3600 / POINT_EVERY as usize;

#[derive(Default)]
pub struct Tracker {
    scrapes: HashMap<String, VecDeque<(u64, Scrape)>>,
    pub cpu: CpuTracker,
    last_point: u64,
    /// What each container looked like on the previous poll: (id, started_at, restart_count, state, oom).
    containers: HashMap<String, (String, Option<u64>, u64, String, bool)>,
    services_up: HashMap<String, bool>,
    /// (time, restart count) over the last ten minutes, per container.
    restarts: HashMap<String, VecDeque<(u64, u64)>>,
    seeded: bool,
    /// Unix time of the last outside check and of the last save of the state file.
    pub last_external: u64,
    pub last_save: u64,
    pub last_scan: u64,
}

/// A container restarting this many times within ten minutes is crash-looping.
pub const RESTART_BURST: u64 = 3;
const BURST_WINDOW: u64 = 600;

/// What `Tracker::observe` found out.
#[derive(Default)]
pub struct Observed {
    pub events: Vec<Event>,
    /// Restarts in the last ten minutes, for containers that restarted at all.
    pub bursts: HashMap<String, u64>,
}

fn event(at: u64, kind: &str, subject: &str, message: String, tone: &str) -> Event {
    Event { at, kind: kind.into(), subject: subject.into(), message, tone: tone.into() }
}

impl Tracker {
    pub fn record_scrape(&mut self, name: &str, at: u64, scrape: Scrape) {
        let samples = self.scrapes.entry(name.to_string()).or_default();
        samples.push_back((at, scrape));
        while samples.len() > 2 && samples.front().is_some_and(|(t, _)| at.saturating_sub(*t) > WINDOW_SECONDS + 30) {
            samples.pop_front();
        }
    }

    /// Figures for each service from its oldest kept sample to its newest. A service that restarted (its counters
    /// went down) starts over from the newest sample.
    pub fn requests(&mut self, at: u64) -> Requests {
        let mut services = Vec::new();
        let mut covered = 0;
        for (name, samples) in self.scrapes.iter_mut() {
            let (Some((t0, first)), Some((t1, last))) = (samples.front(), samples.back()) else { continue };
            let seconds = t1.saturating_sub(*t0);
            if seconds < 5 {
                continue;
            }
            match metrics::between(name, first, last, seconds as f64) {
                Some(r) => {
                    covered = covered.max(seconds);
                    services.push(r);
                }
                None => {
                    let newest = samples.pop_back();
                    samples.clear();
                    samples.extend(newest);
                }
            }
        }
        services.sort_by(|a, b| a.name.cmp(&b.name));
        Requests { generated_at: at, window_seconds: covered, services }
    }

    /// Job and AI figures from the newest scrape of each service.
    pub fn jobs(&self, at: u64) -> ops_types::Jobs {
        let (mut jobs, mut ai) = (Vec::new(), Vec::new());
        let mut names: Vec<&String> = self.scrapes.keys().collect();
        names.sort();
        for name in names {
            if let Some((_, scrape)) = self.scrapes[name].back() {
                metrics::jobs_of(name, scrape, &mut jobs, &mut ai);
            }
        }
        ops_types::Jobs { generated_at: at, jobs, ai }
    }

    /// Compares this poll with the last one: containers that were recreated (a deploy), restarted, stopped or killed for
    /// memory, and services that went down or came back. The first poll only remembers.
    pub fn observe(&mut self, at: u64, containers: Option<&Containers>, services: &[ServiceHealth]) -> Observed {
        let mut out = Observed::default();
        if let Some(c) = containers {
            for x in &c.containers {
                let label = x.service.clone().unwrap_or_else(|| x.name.clone());
                let now = (x.id.clone(), x.started_at, x.restart_count, x.state.clone(), x.oom_killed);
                let trail = self.restarts.entry(x.name.clone()).or_default();
                trail.push_back((at, x.restart_count));
                while trail.front().is_some_and(|(t, _)| at.saturating_sub(*t) > BURST_WINDOW) {
                    trail.pop_front();
                }
                let burst = trail.front().map(|(_, n)| x.restart_count.saturating_sub(*n)).unwrap_or(0);
                if burst > 0 {
                    out.bursts.insert(x.name.clone(), burst);
                }
                if self.seeded {
                    match self.containers.get(&x.name) {
                        None => out.events.push(event(at, "deploy", &label, format!("Container {label} mới xuất hiện (image {}).", x.tag.clone().unwrap_or_else(|| x.image.clone())), "info")),
                        Some(before) if before.0 != now.0 && now.3 == "running" => {
                            out.events.push(event(at, "deploy", &label, format!("Container {label} được tạo lại, đang chạy image {}.", x.tag.clone().unwrap_or_else(|| x.image.clone())), "info"))
                        }
                        Some(before) => {
                            if now.2 > before.2 {
                                out.events.push(event(at, "restart", &label, format!("Container {label} tự khởi động lại (lần thứ {}).", now.2), "warn"));
                            }
                            if now.4 && !before.4 {
                                out.events.push(event(at, "oom", &label, format!("Container {label} bị kernel kill vì hết RAM."), "bad"));
                            }
                            if before.3 == "running" && now.3 != "running" {
                                let tone = if x.status.contains("(0)") { "info" } else { "bad" };
                                out.events.push(event(at, "stopped", &label, format!("Container {label} đã dừng ({}).", x.status), tone));
                            }
                        }
                    }
                }
                self.containers.insert(x.name.clone(), now);
            }
        }
        for s in services {
            if self.seeded {
                if let Some(was_up) = self.services_up.get(&s.name) {
                    if *was_up && !s.up {
                        out.events.push(event(at, "service_down", &s.name, format!("Service {} không trả lời ({}).", s.name, s.detail), "bad"));
                    } else if !*was_up && s.up {
                        out.events.push(event(at, "service_up", &s.name, format!("Service {} đã trả lời lại.", s.name), "good"));
                    }
                }
            }
            self.services_up.insert(s.name.clone(), s.up);
        }
        if !self.seeded {
            out.events.push(event(at, "collector", "ops", "Ops bắt đầu theo dõi (lịch sử trước đó không có).".into(), "info"));
        }
        self.seeded = true;
        out
    }

    /// True when enough time has passed to keep another history point.
    pub fn due(&mut self, at: u64) -> bool {
        if at.saturating_sub(self.last_point) >= POINT_EVERY {
            self.last_point = at;
            true
        } else {
            false
        }
    }
}

pub fn push_point(history: &mut VecDeque<Point>, point: Point) {
    history.push_back(point);
    while history.len() > POINT_LIMIT {
        history.pop_front();
    }
}

/// Days until the disk is full if it keeps filling at the pace of the last day. Least squares over the readings;
/// `None` for fewer than an hour of readings, a disk that is not growing, or more than a year away.
pub fn days_until_full(history: &VecDeque<Point>, current_percent: f64) -> Option<f64> {
    let points: Vec<(f64, f64)> = history.iter().filter_map(|p| Some((p.at as f64, p.disk_percent?))).collect();
    let (first, last) = (points.first()?, points.last()?);
    if points.len() < 20 || last.0 - first.0 < 3600.0 {
        return None;
    }
    let n = points.len() as f64;
    let (mx, my) = (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
    let (num, den) = points.iter().fold((0.0, 0.0), |(a, b), (x, y)| (a + (x - mx) * (y - my), b + (x - mx).powi(2)));
    if den <= 0.0 {
        return None;
    }
    let per_second = num / den;
    if per_second <= 0.0 {
        return None;
    }
    let days = (100.0 - current_percent) / per_second / 86_400.0;
    (days.is_finite() && days < 365.0).then_some(days)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(at: u64, disk: f64) -> Point {
        Point { at, disk_percent: Some(disk), memory_percent: None, queue_backlog: None, connections: None, services: vec![] }
    }

    fn box_of(id: &str, restarts: u64, state: &str, oom: bool) -> Containers {
        Containers {
            generated_at: 0,
            images: vec![],
            docker: None,
            containers: vec![ops_types::Container {
                name: "api".into(),
                service: Some("api".into()),
                image: "img".into(),
                tag: Some("abc".into()),
                image_id: "x".into(),
                state: state.into(),
                status: "Exited (1) 2 minutes ago".into(),
                health: None,
                created_at: 0,
                id: id.into(),
                cpu_percent: None,
                memory_bytes: None,
                restart_count: restarts,
                oom_killed: oom,
                started_at: None,
                ports: vec![],
                mounts: vec![],
            }],
        }
    }

    #[test]
    fn reports_deploys_restarts_and_stops_but_not_the_first_poll() {
        let mut t = Tracker::default();
        let first = t.observe(100, Some(&box_of("a", 0, "running", false)), &[]);
        assert_eq!(first.events.len(), 1); // only the collector start
        assert!(t.observe(130, Some(&box_of("a", 0, "running", false)), &[]).events.is_empty());
        let kinds = |o: Observed| o.events.into_iter().map(|e| e.kind).collect::<Vec<_>>();
        assert_eq!(kinds(t.observe(160, Some(&box_of("b", 0, "running", false)), &[])), ["deploy"]);
        let o = t.observe(190, Some(&box_of("b", 1, "running", false)), &[]);
        assert_eq!(o.bursts.get("api"), Some(&1));
        assert_eq!(kinds(o), ["restart"]);
        assert_eq!(kinds(t.observe(220, Some(&box_of("b", 1, "exited", true)), &[])), ["oom", "stopped"]);
    }

    #[test]
    fn forecasts_a_filling_disk() {
        // 1 point of percent every hour for a day: 24 points, 1 %/hour, so 70 % left takes 70 hours.
        let history: VecDeque<Point> = (0..24).map(|h| point(h * 3600, 30.0 + h as f64)).collect();
        let days = days_until_full(&history, 53.0).unwrap();
        assert!((days - 47.0 / 24.0).abs() < 0.05, "{days}");
    }

    #[test]
    fn no_forecast_for_a_flat_disk_or_too_little_data() {
        let flat: VecDeque<Point> = (0..24).map(|h| point(h * 3600, 50.0)).collect();
        assert!(days_until_full(&flat, 50.0).is_none());
        let short: VecDeque<Point> = (0..5).map(|m| point(m * 60, 50.0 + m as f64)).collect();
        assert!(days_until_full(&short, 55.0).is_none());
    }

    #[test]
    fn history_is_capped_to_a_day() {
        let mut h = VecDeque::new();
        for i in 0..(POINT_LIMIT as u64 + 10) {
            push_point(&mut h, point(i, 1.0));
        }
        assert_eq!(h.len(), POINT_LIMIT);
    }
}
