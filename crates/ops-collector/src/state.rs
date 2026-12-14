//! History and events survive a restart of the collector (every deploy of Ops is one): they are written to one small
//! JSON file now and then and read back at start. A missing or unreadable file just means starting empty.

use ops_types::{Event, Point};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Serialize, Deserialize, Default)]
pub struct Saved {
    #[serde(default)]
    pub history: Vec<Point>,
    #[serde(default)]
    pub events: Vec<Event>,
}

pub fn load(path: &str) -> Saved {
    std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

pub async fn save(path: &str, history: &VecDeque<Point>, events: &VecDeque<Event>) {
    let saved = Saved { history: history.iter().cloned().collect(), events: events.iter().cloned().collect() };
    let Ok(bytes) = serde_json::to_vec(&saved) else { return };
    let tmp = format!("{path}.tmp");
    // Write beside the file and rename, so a crash in the middle never leaves half a file.
    if tokio::fs::write(&tmp, bytes).await.is_ok() {
        if let Err(error) = tokio::fs::rename(&tmp, path).await {
            tracing::warn!(%error, "could not save state");
        }
    } else {
        tracing::warn!(path, "could not write state");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_or_broken_file_is_empty() {
        assert!(load("/nonexistent/state.json").history.is_empty());
        let path = std::env::temp_dir().join("ops-state-broken.json");
        std::fs::write(&path, "{not json").unwrap();
        assert!(load(path.to_str().unwrap()).events.is_empty());
    }

    #[tokio::test]
    async fn saves_and_loads_back() {
        let path = std::env::temp_dir().join("ops-state-roundtrip.json");
        let events: VecDeque<Event> = [Event { at: 5, kind: "deploy".into(), subject: "api".into(), message: "m".into(), tone: "info".into() }].into();
        save(path.to_str().unwrap(), &VecDeque::new(), &events).await;
        let back = load(path.to_str().unwrap());
        assert_eq!(back.events, events.iter().cloned().collect::<Vec<_>>());
    }
}
