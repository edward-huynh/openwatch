//! The one thing the collector can change on the server: remove images no container uses. It goes through its own
//! Docker proxy (the only one that may POST) and needs its own token, so the token that only reads cannot do it.

use serde::Deserialize;

#[derive(Debug, PartialEq)]
pub struct Pruned {
    pub removed: u64,
    pub reclaimed_bytes: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PruneReply {
    #[serde(default)]
    images_deleted: Option<Vec<serde_json::Value>>,
    #[serde(default)]
    space_reclaimed: u64,
}

/// `POST /images/prune` with `dangling=false`: every image that no container (running or stopped) uses, tagged or not.
/// Images a container uses are never touched by Docker.
pub async fn prune_images(client: &reqwest::Client, admin_url: &str) -> Result<Pruned, String> {
    let response = client
        .post(format!("{admin_url}/images/prune"))
        .query(&[("filters", r#"{"dangling":["false"]}"#)])
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await
        .map_err(|e| format!("docker: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("docker answered HTTP {}", response.status()));
    }
    let reply: PruneReply = response.json().await.map_err(|e| format!("docker reply: {e}"))?;
    let removed = reply.images_deleted.unwrap_or_default().iter().filter(|v| v.get("Deleted").is_some()).count() as u64;
    Ok(Pruned { removed, reclaimed_bytes: reply.space_reclaimed })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::post, Json, Router};

    #[tokio::test]
    async fn reads_what_docker_removed() {
        let app = Router::new().route(
            "/images/prune",
            post(|| async { Json(serde_json::json!({ "ImagesDeleted": [{ "Untagged": "a:1" }, { "Deleted": "sha256:x" }, { "Deleted": "sha256:y" }], "SpaceReclaimed": 3_000_000_000u64 })) }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let result = prune_images(&reqwest::Client::new(), &url).await.unwrap();
        assert_eq!(result, Pruned { removed: 2, reclaimed_bytes: 3_000_000_000 });
    }

    #[tokio::test]
    async fn a_refusing_docker_is_an_error() {
        let app = Router::new().route("/images/prune", post(|| async { axum::http::StatusCode::FORBIDDEN }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        assert!(prune_images(&reqwest::Client::new(), &url).await.is_err());
    }
}
