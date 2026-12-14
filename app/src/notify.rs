//! macOS notifications for alerts that appear while the app is running (the window may be closed or hidden).
//!
//! The first reading only remembers what is already firing, so opening the app does not shout about old alerts.

use ops_types::ActiveAlert;
use std::collections::HashSet;

#[derive(Default)]
pub struct Watcher {
    known: Option<HashSet<String>>,
}

impl Watcher {
    /// The alerts that were not there on the previous reading.
    pub fn fresh<'a>(&mut self, alerts: &'a [ActiveAlert]) -> Vec<&'a ActiveAlert> {
        let now: HashSet<String> = alerts.iter().map(|a| a.key.clone()).collect();
        let new = match &self.known {
            None => Vec::new(),
            Some(before) => alerts.iter().filter(|a| !before.contains(&a.key)).collect(),
        };
        self.known = Some(now);
        new
    }
}

/// `🔴 Đĩa đầy.` -> `Đĩa đầy.`
pub fn clean(message: &str) -> String {
    message.trim_start_matches(|c: char| !c.is_alphanumeric()).to_string()
}

/// Shows one notification. The text goes in as an argument, never inside the script, so no message can change it.
#[cfg(target_os = "macos")]
pub fn send(body: &str) {
    let _ = std::process::Command::new("osascript")
        .args(["-e", "on run argv", "-e", "display notification (item 1 of argv) with title \"OpenWatch\"", "-e", "end run", "--", body])
        .output();
}

#[cfg(not(target_os = "macos"))]
pub fn send(_: &str) {}

/// One notification per new alert, or one summary when many arrive together.
pub fn announce(fresh: &[&ActiveAlert]) {
    match fresh {
        [] => {}
        [one] => send(&clean(&one.message)),
        many => send(&format!("{} cảnh báo mới. Mở app để xem.", many.len())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert(key: &str) -> ActiveAlert {
        ActiveAlert { key: key.into(), message: format!("🔴 {key}"), since: 0 }
    }

    #[test]
    fn the_first_reading_is_silent_and_later_ones_report_only_new_alerts() {
        let mut w = Watcher::default();
        assert!(w.fresh(&[alert("disk")]).is_empty());
        assert!(w.fresh(&[alert("disk")]).is_empty());
        let a = [alert("disk"), alert("memory")];
        assert_eq!(w.fresh(&a).iter().map(|x| x.key.as_str()).collect::<Vec<_>>(), ["memory"]);
        // resolved then firing again is new again
        assert!(w.fresh(&[]).is_empty());
        assert_eq!(w.fresh(&[alert("disk")]).len(), 1);
    }

    #[test]
    fn strips_the_emoji() {
        assert_eq!(clean("🔴 Đĩa đầy."), "Đĩa đầy.");
        assert_eq!(clean("✅ Ổn."), "Ổn.");
    }
}
