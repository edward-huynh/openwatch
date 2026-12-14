use ops_collector::{alerts::Alerts, api, config::Config, snapshot, tracker::Tracker};
use std::{net::SocketAddr, sync::Arc};
use tokio::sync::RwLock;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().json().with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())).init();

    let config = match Config::from_env() {
        Ok(c) => c,
        Err(message) => {
            eprintln!("ops-collector: {message}");
            std::process::exit(1);
        }
    };
    let client = reqwest::Client::builder().timeout(config.request_timeout).build().expect("http client");
    let mut first = snapshot::Snapshot::default();
    if let Some(path) = &config.state_path {
        let saved = ops_collector::state::load(path);
        tracing::info!(points = saved.history.len(), events = saved.events.len(), "state loaded");
        first.history = saved.history.into();
        first.events = saved.events.into();
    }
    let shared: snapshot::Shared = Arc::new(RwLock::new(first));

    let poller = {
        let (config, client, shared) = (config.clone(), client.clone(), shared.clone());
        tokio::spawn(async move {
            let mut alerts = Alerts::new(config.alert_repeat.as_secs());
            let mut tracker = Tracker::default();
            loop {
                snapshot::poll(&config, &client, &shared, &mut alerts, &mut tracker).await;
                tokio::time::sleep(config.poll_interval).await;
            }
        })
    };

    let app = api::router(api::AppState { token: config.token.clone(), snapshot: shared, admin: config.admin.clone(), client: client.clone(), busy: Default::default() });
    let addr = SocketAddr::from(([0, 0, 0, 0], config.port));
    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind");
    tracing::info!(%addr, "ops-collector listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .expect("serve");
    poller.abort();
}
