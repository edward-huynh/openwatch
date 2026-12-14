//! Turns "this is wrong right now" into messages: one when a problem starts, one when it ends, and a reminder while
//! it lasts. A problem has to be seen on a few polls in a row before it counts, so one slow answer does not page anyone.

use ops_types::ActiveAlert;
use std::collections::{HashMap, HashSet};

struct Entry {
    firing: bool,
    streak: u32,
    since: u64,
    last_sent: u64,
    message: String,
    resolved_text: String,
}

pub struct Alerts {
    entries: HashMap<String, Entry>,
    seen: HashSet<String>,
    repeat_secs: u64,
}

impl Alerts {
    pub fn new(repeat_secs: u64) -> Self {
        Self { entries: HashMap::new(), seen: HashSet::new(), repeat_secs }
    }

    pub fn is_firing(&self, key: &str) -> bool {
        self.entries.get(key).is_some_and(|e| e.firing)
    }

    /// Start of a round of `check` calls.
    pub fn begin(&mut self) {
        self.seen.clear();
    }

    /// `active`: is the problem there now. `need`: how many polls in a row before it counts.
    /// Returns a message to send, if this call changed something.
    pub fn check(&mut self, now: u64, key: &str, active: bool, need: u32, firing_text: String, resolved_text: String) -> Option<String> {
        self.seen.insert(key.to_string());
        let repeat = self.repeat_secs;
        let entry = self.entries.entry(key.to_string()).or_insert(Entry { firing: false, streak: 0, since: 0, last_sent: 0, message: String::new(), resolved_text: String::new() });
        entry.resolved_text = resolved_text;
        if active {
            entry.streak += 1;
            entry.message = firing_text.clone();
            if !entry.firing && entry.streak >= need {
                entry.firing = true;
                entry.since = now;
                entry.last_sent = now;
                return Some(firing_text);
            }
            if entry.firing && now.saturating_sub(entry.last_sent) >= repeat {
                entry.last_sent = now;
                return Some(format!("{firing_text} (vẫn chưa xử lý)"));
            }
        } else {
            entry.streak = 0;
            if entry.firing {
                entry.firing = false;
                return Some(entry.resolved_text.clone());
            }
        }
        None
    }

    /// End of a round. A problem about something that is gone (a removed container) counts as over.
    pub fn end(&mut self) -> Vec<String> {
        let gone: Vec<String> = self.entries.iter().filter(|(k, e)| e.firing && !self.seen.contains(*k)).map(|(k, _)| k.clone()).collect();
        let mut messages = Vec::new();
        for key in gone {
            if let Some(entry) = self.entries.get_mut(&key) {
                entry.firing = false;
                entry.streak = 0;
                messages.push(entry.resolved_text.clone());
            }
        }
        self.entries.retain(|k, e| e.firing || self.seen.contains(k));
        messages
    }

    pub fn active(&self) -> Vec<ActiveAlert> {
        let mut list: Vec<ActiveAlert> =
            self.entries.iter().filter(|(_, e)| e.firing).map(|(k, e)| ActiveAlert { key: k.clone(), message: e.message.clone(), since: e.since }).collect();
        list.sort_by(|a, b| a.key.cmp(&b.key));
        list
    }
}

/// Posts to a Discord webhook. A failure is logged and never stops the poll.
pub async fn send(client: &reqwest::Client, webhook: Option<&str>, text: &str) {
    tracing::warn!(alert = text, "alert");
    let Some(url) = webhook else { return };
    match client.post(url).json(&serde_json::json!({ "content": text, "allowed_mentions": { "parse": [] } })).send().await {
        Ok(r) if r.status().is_success() => {}
        Ok(r) => tracing::error!(status = r.status().as_u16(), "discord rejected the alert"),
        Err(error) => tracing::error!(%error, "could not reach discord"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(a: &mut Alerts, now: u64, active: bool, need: u32) -> Vec<String> {
        a.begin();
        let mut out: Vec<String> = a.check(now, "k", active, need, "bad".into(), "ok".into()).into_iter().collect();
        out.extend(a.end());
        out
    }

    #[test]
    fn needs_several_polls_in_a_row() {
        let mut a = Alerts::new(3600);
        assert!(step(&mut a, 0, true, 2).is_empty());
        assert!(step(&mut a, 10, false, 2).is_empty()); // blip: the streak resets
        assert!(step(&mut a, 20, true, 2).is_empty());
        assert_eq!(step(&mut a, 30, true, 2), vec!["bad"]);
        assert!(a.is_firing("k"));
    }

    #[test]
    fn says_once_then_reminds_then_resolves() {
        let mut a = Alerts::new(100);
        assert_eq!(step(&mut a, 0, true, 1), vec!["bad"]);
        assert!(step(&mut a, 50, true, 1).is_empty());
        assert_eq!(step(&mut a, 120, true, 1), vec!["bad (vẫn chưa xử lý)"]);
        assert_eq!(step(&mut a, 130, false, 1), vec!["ok"]);
        assert!(step(&mut a, 140, false, 1).is_empty());
    }

    #[test]
    fn a_problem_about_something_removed_resolves() {
        let mut a = Alerts::new(100);
        assert_eq!(step(&mut a, 0, true, 1), vec!["bad"]);
        a.begin(); // the next round never mentions "k"
        assert_eq!(a.end(), vec!["ok"]);
        assert!(a.active().is_empty());
    }
}
