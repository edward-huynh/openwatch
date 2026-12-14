mod client;
mod config;
mod format;
mod motion;
mod notify;
mod pages;
mod splash;
mod view;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::prelude::*;
use gpui_kit::{point, px, size, App, Bounds, TaskExt, TitlebarOptions, WindowBounds, WindowOptions};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use view::{OpsApp, Shared};

const POLL_EVERY: Duration = Duration::from_secs(10);

/// The collector being read right now. The form in the app replaces it; the poller picks the change up at once.
pub type Active = Arc<Mutex<Option<config::Config>>>;

fn main() {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let refresh = Arc::new(AtomicBool::new(false));

    let (initial, setup_error) = match config::load() {
        Ok(found) => (found, None),
        Err(message) => (None, Some(message)),
    };
    let active: Active = Arc::new(Mutex::new(initial));
    start_poller(active.clone(), shared.clone(), refresh.clone());

    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx: &mut App| {
        gpui_kit::init(cx);
        view::bind_keys(cx);
        match config::appearance() {
            config::Appearance::Dark => Theme::change(ThemeMode::Dark, None, cx),
            config::Appearance::Light => Theme::change(ThemeMode::Light, None, cx),
            config::Appearance::System => Theme::sync_system_appearance(None, cx),
        }
        let bounds = Bounds::centered(None, size(px(1100.), px(760.)), cx);
        gpui_kit::open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // The system bar is transparent: the traffic lights sit on our own top row, inside the sidebar.
                titlebar: Some(TitlebarOptions { title: Some("OpenWatch".into()), appears_transparent: true, traffic_light_position: Some(point(px(14.), px(14.))) }),
                ..Default::default()
            }, cx, move |window, cx| {
            cx.new(|cx| OpsApp::new(shared, refresh, active, setup_error, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

/// A plain thread with a blocking HTTP client: it needs nothing from the UI but the shared state, and a failed call
/// only sets the error text (the last good data stays on screen). With nothing configured it just waits.
fn start_poller(active: Active, shared: Arc<Mutex<Shared>>, refresh: Arc<AtomicBool>) {
    thread::spawn(move || {
        let http = client::client();
        let mut watcher = notify::Watcher::default();
        loop {
            let current = active.lock().ok().and_then(|c| c.clone());
            if let Some(cfg) = current {
                match client::fetch(&http, &cfg.url, &cfg.token) {
                    Ok(data) => {
                        if let Some(o) = &data.overview {
                            let fresh = watcher.fresh(&o.alerts);
                            if config::notifications() {
                                notify::announce(&fresh);
                            }
                        }
                        if let Ok(mut s) = shared.lock() {
                            s.data = Some(data);
                            s.error = None;
                            s.updated_at = Some(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0));
                        }
                    }
                    Err(error) => {
                        if let Ok(mut s) = shared.lock() {
                            s.error = Some(error);
                        }
                    }
                }
            }
            let started = Instant::now();
            while started.elapsed() < POLL_EVERY && !refresh.swap(false, Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(200));
            }
        }
    });
}
