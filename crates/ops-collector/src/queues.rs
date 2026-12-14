//! RabbitMQ queues through the management API, with the read-only `monitor` login.

use ops_types::{Queue, Queues};
use serde::Deserialize;

#[derive(Deserialize)]
struct Raw {
    name: String,
    #[serde(default)]
    messages_ready: u64,
    #[serde(default)]
    messages_unacknowledged: u64,
    #[serde(default)]
    consumers: u64,
}

pub async fn fetch(client: &reqwest::Client, base: &str, user: &str, password: &str, prefix: &str, now: u64) -> Result<Queues, String> {
    let response = client
        .get(format!("{base}/api/queues"))
        .basic_auth(user, Some(password))
        .send()
        .await
        .map_err(|e| format!("rabbitmq: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("rabbitmq: management API answered {}", response.status()));
    }
    let raw: Vec<Raw> = response.json().await.map_err(|e| format!("rabbitmq: bad JSON: {e}"))?;
    Ok(build(raw, prefix, now))
}

fn build(raw: Vec<Raw>, prefix: &str, now: u64) -> Queues {
    let mut queues: Vec<Queue> = raw
        .into_iter()
        .filter(|q| q.name.starts_with(prefix))
        .map(|q| Queue {
            dead_letter: q.name.ends_with(".dead"),
            name: q.name,
            ready: q.messages_ready,
            unacknowledged: q.messages_unacknowledged,
            consumers: q.consumers,
        })
        .collect();
    queues.sort_by(|a, b| a.name.cmp(&b.name));
    Queues { generated_at: now, queues }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_our_queues_and_marks_dead_letters() {
        let raw: Vec<Raw> = serde_json::from_str(
            r#"[{"name":"jobs.social-publish","messages_ready":2,"messages_unacknowledged":1,"consumers":1},
                {"name":"jobs.social-publish.dead","messages_ready":3},
                {"name":"amq.gen-xyz","messages_ready":9}]"#,
        )
        .unwrap();
        let q = build(raw, "jobs.", 5);
        assert_eq!(q.queues.len(), 2);
        assert_eq!(q.queues[0].ready, 2);
        assert!(!q.queues[0].dead_letter);
        assert!(q.queues[1].dead_letter);
        assert_eq!(q.queues[1].consumers, 0);
    }
}
