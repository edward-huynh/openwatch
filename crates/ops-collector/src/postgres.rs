//! Database statistics and migration state, read with the `ow_monitor` login.

use ops_types::{Database, Databases, MigrationState, MigrationStatus, Migrations, SlowQuery};
use serde::Deserialize;
use std::{collections::HashSet, time::Duration};
use tokio_postgres::{Client, Config, NoTls};

async fn connect(config: &Config, timeout: Duration) -> Result<Client, String> {
    let (client, connection) = tokio::time::timeout(timeout, config.connect(NoTls))
        .await
        .map_err(|_| "timeout".to_string())?
        .map_err(|e| e.as_db_error().map(|d| d.message().to_string()).unwrap_or_else(|| "cannot connect".into()))?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    Ok(client)
}

pub async fn databases(config: &Config, timeout: Duration, now: u64) -> Result<Databases, String> {
    let client = connect(config, timeout).await?;
    let err = |e: tokio_postgres::Error| format!("postgres: {}", e.as_db_error().map(|d| d.message().to_string()).unwrap_or_else(|| e.to_string()));

    let rows = client
        .query("select datname, pg_database_size(datname)::bigint, numbackends::int from pg_stat_database where datname not in ('template0','template1') and datname is not null order by datname", &[])
        .await
        .map_err(err)?;
    let databases = rows.iter().map(|r| Database { name: r.get(0), size_bytes: r.get::<_, i64>(1).max(0) as u64, connections: r.get::<_, i32>(2).max(0) as u32 }).collect();

    let total: i32 = client.query_one("select count(*)::int from pg_stat_activity", &[]).await.map_err(err)?.get(0);
    let max: i32 = client.query_one("select setting::int from pg_settings where name = 'max_connections'", &[]).await.map_err(err)?.get(0);

    // The statement text is read only to take its first word; it is never kept or sent.
    let slow = client
        .query(
            "select coalesce(datname, ''), coalesce(usename, ''), coalesce(state, ''), \
                    extract(epoch from (now() - query_start))::float8, split_part(trim(leading from query), ' ', 1) \
             from pg_stat_activity \
             where state <> 'idle' and pid <> pg_backend_pid() and backend_type = 'client backend' \
               and query_start is not null and now() - query_start > interval '5 seconds' \
             order by query_start limit 20",
            &[],
        )
        .await
        .map_err(err)?;
    let slow_queries = slow
        .iter()
        .map(|r| SlowQuery { database: r.get(0), user: r.get(1), state: r.get(2), seconds: (r.get::<_, f64>(3) * 10.0).round() / 10.0, statement_kind: statement_kind(&r.get::<_, String>(4)) })
        .collect();

    Ok(Databases { generated_at: now, max_connections: max.max(0) as u32, total_connections: total.max(0) as u32, databases, slow_queries })
}

/// `select` -> `SELECT`. Anything that is not a plain keyword (a comment, a function call) becomes `OTHER`.
pub fn statement_kind(first_word: &str) -> String {
    let word: String = first_word.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    if !word.is_empty() && word.len() <= 12 && word.len() == first_word.trim().len() {
        word.to_ascii_uppercase()
    } else {
        "OTHER".into()
    }
}

#[derive(Deserialize)]
struct Journal {
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    when: i64,
    tag: String,
}

/// Compares what a database has applied (the `created_at` of each row) with the journal that ships with the code.
pub fn compare(journal: &[(i64, String)], applied: &[i64]) -> (MigrationState, Vec<String>, usize) {
    let have: HashSet<i64> = applied.iter().copied().collect();
    let known: HashSet<i64> = journal.iter().map(|(when, _)| *when).collect();
    let pending: Vec<String> = journal.iter().filter(|(when, _)| !have.contains(when)).map(|(_, tag)| tag.clone()).collect();
    let unknown = applied.iter().filter(|when| !known.contains(when)).count();
    let state = if !pending.is_empty() {
        MigrationState::Pending
    } else if unknown > 0 {
        MigrationState::Ahead
    } else {
        MigrationState::UpToDate
    };
    (state, pending, unknown)
}

pub async fn migrations(config: &Config, databases: &[String], journal_path: &str, timeout: Duration, now: u64) -> Result<Migrations, String> {
    let text = tokio::fs::read_to_string(journal_path).await.map_err(|e| format!("migrations: cannot read {journal_path}: {e}"))?;
    let journal: Journal = serde_json::from_str(&text).map_err(|e| format!("migrations: bad journal: {e}"))?;
    let entries: Vec<(i64, String)> = journal.entries.into_iter().map(|e| (e.when, e.tag)).collect();

    let mut statuses = Vec::new();
    for name in databases {
        let mut cfg = config.clone();
        cfg.dbname(name);
        let result = async {
            let client = connect(&cfg, timeout).await?;
            let rows = client
                .query("select created_at from drizzle.__drizzle_migrations", &[])
                .await
                .map_err(|e| e.as_db_error().map(|d| d.message().to_string()).unwrap_or_else(|| e.to_string()))?;
            Ok::<Vec<i64>, String>(rows.iter().map(|r| r.get::<_, i64>(0)).collect())
        }
        .await;
        statuses.push(match result {
            Ok(applied) => {
                let (state, pending, unknown_count) = compare(&entries, &applied);
                MigrationStatus { database: name.clone(), state, applied_count: applied.len(), pending, unknown_count, error: None }
            }
            Err(error) => MigrationStatus { database: name.clone(), state: MigrationState::Unreachable, applied_count: 0, pending: vec![], unknown_count: 0, error: Some(error) },
        });
    }
    Ok(Migrations { generated_at: now, expected_count: entries.len(), expected_latest: entries.last().map(|(_, tag)| tag.clone()), databases: statuses })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journal() -> Vec<(i64, String)> {
        vec![(100, "0000_init".into()), (200, "0001_next".into()), (300, "0002_last".into())]
    }

    #[test]
    fn up_to_date_pending_and_ahead() {
        assert_eq!(compare(&journal(), &[100, 200, 300]).0, MigrationState::UpToDate);
        let (state, pending, _) = compare(&journal(), &[100]);
        assert_eq!((state, pending), (MigrationState::Pending, vec!["0001_next".to_string(), "0002_last".to_string()]));
        let (state, pending, unknown) = compare(&journal(), &[100, 200, 300, 400]);
        assert_eq!((state, pending.len(), unknown), (MigrationState::Ahead, 0, 1));
    }

    #[test]
    fn statement_kind_never_leaks_text() {
        assert_eq!(statement_kind("select"), "SELECT");
        assert_eq!(statement_kind("UPDATE"), "UPDATE");
        assert_eq!(statement_kind("/*"), "OTHER");
        assert_eq!(statement_kind("pg_sleep(10)"), "OTHER");
        assert_eq!(statement_kind(""), "OTHER");
    }

    #[test]
    fn reads_the_real_journal_shape() {
        let j: Journal = serde_json::from_str(r#"{"version":"7","entries":[{"idx":0,"version":"7","when":1792203798527,"tag":"0000_init","breakpoints":true}]}"#).unwrap();
        assert_eq!(j.entries[0].when, 1792203798527);
    }
}
