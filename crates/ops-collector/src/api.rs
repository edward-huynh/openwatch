use crate::snapshot::Shared;
use axum::{
    extract::{Query, Request, State},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};

#[derive(Clone)]
pub struct AppState {
    pub token: String,
    pub snapshot: Shared,
    /// (Docker admin proxy URL, admin token). `None`: this collector cannot change anything.
    pub admin: Option<(String, String)>,
    pub client: reqwest::Client,
    /// Held while an action runs, so two clicks do not run it twice.
    pub busy: std::sync::Arc<tokio::sync::Mutex<()>>,
}

pub fn router(state: AppState) -> Router {
    let v1 = Router::new()
        .route("/overview", get(overview))
        .route("/containers", get(containers))
        .route("/queues", get(queues))
        .route("/databases", get(databases))
        .route("/migrations", get(migrations))
        .route("/requests", get(requests))
        .route("/history", get(history))
        .route("/events", get(events))
        .route("/externals", get(externals))
        .route("/jobs", get(jobs))
        .route("/diskscan", get(diskscan))
        .layer(middleware::from_fn_with_state(state.clone(), require_token));
    // Actions answer to the admin token only; the token that reads is not accepted here.
    let actions = Router::new().route("/actions/prune-images", post(prune_images)).layer(middleware::from_fn_with_state(state.clone(), require_admin));
    Router::new().route("/healthz", get(|| async { Json(serde_json::json!({ "status": "ok" })) })).nest("/v1", v1.merge(actions)).with_state(state)
}

async fn require_token(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let given = request.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    match given {
        Some(token) if same(token.as_bytes(), state.token.as_bytes()) => next.run(request).await,
        _ => (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Bearer")], Json(serde_json::json!({ "error": "unauthorized" }))).into_response(),
    }
}

async fn require_admin(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let Some((_, admin_token)) = &state.admin else {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": "actions are not enabled on this collector" }))).into_response();
    };
    let given = request.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    match given {
        Some(token) if same(token.as_bytes(), admin_token.as_bytes()) => next.run(request).await,
        _ => (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Bearer")], Json(serde_json::json!({ "error": "unauthorized" }))).into_response(),
    }
}

async fn prune_images(State(state): State<AppState>) -> Response {
    let Some((url, _)) = &state.admin else { return StatusCode::FORBIDDEN.into_response() };
    let Ok(_running) = state.busy.try_lock() else {
        return (StatusCode::CONFLICT, Json(serde_json::json!({ "error": "already running" }))).into_response();
    };
    match crate::actions::prune_images(&state.client, url).await {
        Ok(done) => {
            tracing::warn!(removed = done.removed, reclaimed = done.reclaimed_bytes, "images pruned on request");
            let at = crate::snapshot::now();
            let message = format!("Dọn image không dùng: xoá {} image, giải phóng {:.2} GB.", done.removed, done.reclaimed_bytes as f64 / 1_073_741_824.0);
            let mut snapshot = state.snapshot.write().await;
            snapshot.events.push_back(ops_types::Event { at, kind: "action".into(), subject: "docker".into(), message, tone: "info".into() });
            Json(serde_json::json!({ "removed": done.removed, "reclaimed_bytes": done.reclaimed_bytes })).into_response()
        }
        Err(error) => {
            tracing::warn!(%error, "image prune failed");
            (StatusCode::BAD_GATEWAY, Json(serde_json::json!({ "error": error }))).into_response()
        }
    }
}

/// Compares without stopping at the first difference, so the time taken does not tell a guess how close it was.
fn same(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() ^ b.len()) as u8;
    for i in 0..a.len().max(b.len()) {
        diff |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    diff == 0
}

async fn overview(State(state): State<AppState>) -> Response {
    reply(state.snapshot.read().await.overview.clone())
}

async fn containers(State(state): State<AppState>) -> Response {
    reply(state.snapshot.read().await.containers.clone())
}

async fn queues(State(state): State<AppState>) -> Response {
    reply(state.snapshot.read().await.queues.clone())
}

async fn databases(State(state): State<AppState>) -> Response {
    reply(state.snapshot.read().await.databases.clone())
}

async fn migrations(State(state): State<AppState>) -> Response {
    reply(state.snapshot.read().await.migrations.clone())
}

async fn requests(State(state): State<AppState>) -> Response {
    reply(state.snapshot.read().await.requests.clone())
}

#[derive(serde::Deserialize)]
struct HistoryQuery {
    minutes: Option<u64>,
}

async fn history(State(state): State<AppState>, Query(query): Query<HistoryQuery>) -> Response {
    let snapshot = state.snapshot.read().await;
    let Some(last) = snapshot.history.back() else { return reply::<ops_types::History>(None) };
    let from = last.at.saturating_sub(query.minutes.unwrap_or(60).clamp(1, 1440) * 60);
    reply(Some(ops_types::History { generated_at: last.at, points: snapshot.history.iter().filter(|p| p.at >= from).cloned().collect() }))
}

fn reply<T: serde::Serialize>(value: Option<T>) -> Response {
    match value {
        Some(v) => Json(v).into_response(),
        None => (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({ "error": "no data: the first poll has not finished, or this source is not configured" }))).into_response(),
    }
}

async fn diskscan(State(state): State<AppState>) -> Response {
    reply(state.snapshot.read().await.disk_scan.clone())
}

async fn jobs(State(state): State<AppState>) -> Response {
    reply(state.snapshot.read().await.jobs.clone())
}

async fn externals(State(state): State<AppState>) -> Response {
    reply(state.snapshot.read().await.externals.clone())
}

async fn events(State(state): State<AppState>) -> Response {
    let snapshot = state.snapshot.read().await;
    let Some(last) = snapshot.events.back() else { return reply::<ops_types::Events>(None) };
    reply(Some(ops_types::Events { generated_at: last.at, events: snapshot.events.iter().rev().cloned().collect() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::Snapshot;
    use axum::body::Body;
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;

    fn app() -> Router {
        router(AppState { token: "0123456789abcdef".into(), snapshot: Arc::new(RwLock::new(Snapshot::default())), admin: Some(("http://127.0.0.1:9".into(), "adminadminadmin00".into())), client: reqwest::Client::new(), busy: Default::default() })
    }

    async fn status(path: &str, token: Option<&str>) -> StatusCode {
        let mut request = Request::builder().uri(path);
        if let Some(t) = token {
            request = request.header("authorization", format!("Bearer {t}"));
        }
        app().oneshot(request.body(Body::empty()).unwrap()).await.unwrap().status()
    }

    #[tokio::test]
    async fn healthz_is_open() {
        assert_eq!(status("/healthz", None).await, StatusCode::OK);
    }

    #[tokio::test]
    async fn v1_needs_the_token() {
        assert_eq!(status("/v1/overview", None).await, StatusCode::UNAUTHORIZED);
        assert_eq!(status("/v1/overview", Some("wrong-wrong-wrong-")).await, StatusCode::UNAUTHORIZED);
        assert_eq!(status("/v1/containers", Some("0123456789abcdef")).await, StatusCode::SERVICE_UNAVAILABLE);
    }

    async fn post(path: &str, token: Option<&str>) -> StatusCode {
        let mut request = Request::builder().method("POST").uri(path);
        if let Some(t) = token {
            request = request.header("authorization", format!("Bearer {t}"));
        }
        app().oneshot(request.body(Body::empty()).unwrap()).await.unwrap().status()
    }

    #[tokio::test]
    async fn actions_need_the_admin_token_and_the_reading_token_is_not_enough() {
        assert_eq!(post("/v1/actions/prune-images", None).await, StatusCode::UNAUTHORIZED);
        assert_eq!(post("/v1/actions/prune-images", Some("0123456789abcdef")).await, StatusCode::UNAUTHORIZED);
        // the admin token is accepted; Docker is not there, so the action itself fails with a bad gateway
        assert_eq!(post("/v1/actions/prune-images", Some("adminadminadmin00")).await, StatusCode::BAD_GATEWAY);
        // and the admin token does not read
        assert_eq!(status("/v1/overview", Some("adminadminadmin00")).await, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn without_admin_configuration_nothing_can_be_changed() {
        let app = router(AppState { token: "0123456789abcdef".into(), snapshot: Arc::new(RwLock::new(Snapshot::default())), admin: None, client: reqwest::Client::new(), busy: Default::default() });
        let request = Request::builder().method("POST").uri("/v1/actions/prune-images").header("authorization", "Bearer 0123456789abcdef").body(Body::empty()).unwrap();
        assert_eq!(app.oneshot(request).await.unwrap().status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn compares_tokens_by_content_and_length() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"abcd"));
    }
}
