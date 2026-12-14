use crate::{pages, client::Data, config::{self, Appearance}, format, Active};
use gpui_kit::component::{
    alert::Alert,
    breadcrumb::{Breadcrumb, BreadcrumbItem},
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    tag::Tag,
    Theme, ThemeMode,
    v_flex, ActiveTheme as _, Icon, IconName,
};
use gpui_kit::prelude::*;
use gpui_kit::{div, linear_color_stop, linear_gradient, px, WindowControlArea, AnyElement, Context, Entity, FontWeight, Hsla, SharedString, Window};
use ops_types::MigrationState;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// The collector of the production server (OPS_DOMAIN in deploy/.env plus /ops-api); the form starts with it.
const DEFAULT_URL: &str = "https://openwatch.example.com/ops-api";

/// How something should look: it picks a colour and a Tag style.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Good,
    Bad,
    Warn,
    Info,
    Muted,
}

/// The theme's colours, copied out so the helper functions below do not need the app context.
#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub text: Hsla,
    pub muted: Hsla,
    pub line: Hsla,
    /// Cards and the sidebar (the CMS's `--card` / `--sidebar`).
    pub panel: Hsla,
    /// The page surface (`--background`).
    pub page: Hsla,
    /// The one accent colour (`--primary` of the blue space).
    pub accent: Hsla,
    pub good: Hsla,
    pub bad: Hsla,
    pub warn: Hsla,
    pub info: Hsla,
}

/// An OKLCH colour (as written in the CMS's `theme.css`) as an `Hsla`.
pub(crate) fn oklch(l: f32, c: f32, h_deg: f32, alpha: f32) -> Hsla {
    let (a, b) = (c * h_deg.to_radians().cos(), c * h_deg.to_radians().sin());
    let (l_, m_, s_) = ((l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3), (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3), (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3));
    let lin = [4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_93 * s_, -1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_4 * s_, -0.004_196_086 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_];
    let [r, g, bl] = lin.map(|x| {
        let x = x.clamp(0.0, 1.0);
        if x <= 0.003_130_8 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
    });
    let (max, min) = (r.max(g).max(bl), r.min(g).min(bl));
    let lightness = (max + min) / 2.0;
    let delta = max - min;
    if delta == 0.0 {
        return gpui_kit::hsla(0.0, 0.0, lightness, alpha);
    }
    let saturation = delta / (1.0 - (2.0 * lightness - 1.0).abs());
    let hue = if max == r { ((g - bl) / delta).rem_euclid(6.0) } else if max == g { (bl - r) / delta + 2.0 } else { (r - g) / delta + 4.0 };
    gpui_kit::hsla(hue / 6.0, saturation, lightness, alpha)
}

impl Palette {
    /// The CMS tokens (`apps/web/app/theme.css`): neutral greys, one blue accent, green/amber/red only for state.
    pub(crate) fn cms(dark: bool) -> Self {
        if dark {
            Palette {
                text: oklch(0.985, 0.0, 0.0, 1.0),
                muted: oklch(0.708, 0.0, 0.0, 1.0),
                line: oklch(1.0, 0.0, 0.0, 0.10),
                panel: oklch(0.205, 0.0, 0.0, 1.0),
                page: oklch(0.145, 0.0, 0.0, 1.0),
                accent: oklch(0.74, 0.13, 245.0, 1.0),
                good: oklch(0.75, 0.12, 160.0, 1.0),
                bad: oklch(0.74, 0.16, 18.0, 1.0),
                warn: oklch(0.80, 0.14, 70.0, 1.0),
                info: oklch(0.74, 0.13, 245.0, 1.0),
            }
        } else {
            Palette {
                text: oklch(0.145, 0.0, 0.0, 1.0),
                muted: oklch(0.556, 0.0, 0.0, 1.0),
                line: oklch(0.922, 0.0, 0.0, 1.0),
                panel: oklch(0.96, 0.0, 0.0, 1.0),
                page: oklch(1.0, 0.0, 0.0, 1.0),
                accent: oklch(0.56, 0.16, 245.0, 1.0),
                good: oklch(0.56, 0.13, 160.0, 1.0),
                bad: oklch(0.58, 0.19, 18.0, 1.0),
                warn: oklch(0.68, 0.15, 70.0, 1.0),
                info: oklch(0.56, 0.16, 245.0, 1.0),
            }
        }
    }

    pub(crate) fn tone(&self, tone: Tone) -> Hsla {
        match tone {
            Tone::Good => self.good,
            Tone::Bad => self.bad,
            Tone::Warn => self.warn,
            Tone::Info => self.info,
            Tone::Muted => self.muted,
        }
    }
}

/// What the poller thread has so far. The view only reads it.
#[derive(Clone, Default)]
pub struct Shared {
    pub data: Option<Data>,
    pub error: Option<String>,
    /// Unix seconds of the last successful read.
    pub updated_at: Option<u64>,
}

const SIDEBAR_OPEN: f32 = 248.0;
const SIDEBAR_CLOSED: f32 = 56.0;

gpui_kit::actions!(ops_app, [Reload, FocusSearch, OpenSettings, Page1, Page2, Page3, Page4, Page5, Page6, Page7, Page8, Page9, Page10]);

/// ⌘R refresh, ⌘F search, ⌘, settings, ⌘1…⌘9 and ⌘0 the pages in the order of the sidebar.
pub fn bind_keys(cx: &mut gpui_kit::App) {
    use gpui_kit::KeyBinding;
    let ctx = Some("OpsApp");
    cx.bind_keys([
        KeyBinding::new("cmd-r", Reload, ctx),
        KeyBinding::new("cmd-f", FocusSearch, ctx),
        KeyBinding::new("cmd-,", OpenSettings, ctx),
        KeyBinding::new("cmd-1", Page1, ctx),
        KeyBinding::new("cmd-2", Page2, ctx),
        KeyBinding::new("cmd-3", Page3, ctx),
        KeyBinding::new("cmd-4", Page4, ctx),
        KeyBinding::new("cmd-5", Page5, ctx),
        KeyBinding::new("cmd-6", Page6, ctx),
        KeyBinding::new("cmd-7", Page7, ctx),
        KeyBinding::new("cmd-8", Page8, ctx),
        KeyBinding::new("cmd-9", Page9, ctx),
        KeyBinding::new("cmd-0", Page10, ctx),
    ]);
}

/// The pages in sidebar order (⌘1 is the first).
const PAGES: [Tab; 10] = [Tab::Overview, Tab::Containers, Tab::Images, Tab::Queues, Tab::Requests, Tab::Events, Tab::Versions, Tab::Databases, Tab::Jobs, Tab::Migrations];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Settings,
    Overview,
    Containers,
    Images,
    Queues,
    Requests,
    Events,
    Versions,
    Jobs,
    Databases,
    Migrations,
}

impl Tab {
    fn title(self) -> &'static str {
        match self {
            Tab::Settings => "Cấu hình",
            Tab::Overview => "Tổng quan",
            Tab::Containers => "Container",
            Tab::Images => "Image",
            Tab::Queues => "Hàng đợi",
            Tab::Requests => "Thời gian request",
            Tab::Events => "Sự kiện",
            Tab::Versions => "Phiên bản",
            Tab::Jobs => "Job và AI",
            Tab::Databases => "Database",
            Tab::Migrations => "Migration",
        }
    }

    fn section(self) -> &'static str {
        match self {
            Tab::Settings => "Hệ thống",
            Tab::Overview | Tab::Containers | Tab::Images | Tab::Queues | Tab::Requests | Tab::Events | Tab::Versions => "Giám sát",
            Tab::Databases | Tab::Migrations | Tab::Jobs => "Dữ liệu",
        }
    }
}

pub struct OpsApp {
    shared: Arc<Mutex<Shared>>,
    refresh: Arc<AtomicBool>,
    /// The collector being read; the form replaces it.
    active: Active,
    /// Set while the saved configuration is wrong. Cleared by a good save.
    setup_error: Option<String>,
    tab: Tab,
    sidebar_collapsed: bool,
    appearance: Appearance,
    notifications: bool,
    url_input: Entity<InputState>,
    filter_input: Entity<InputState>,
    /// The container whose detail card is open.
    selected: Option<String>,
    /// The text put on the clipboard last, and when (the link says "copied" for two seconds).
    copied: Option<(String, Instant)>,
    /// The clean-images flow: waiting for the confirmation, running on a thread, the last result.
    prune_confirming: bool,
    prune_running: Arc<AtomicBool>,
    prune_message: Arc<Mutex<Option<(bool, String)>>>,
    admin_input: Entity<InputState>,
    splash: crate::splash::Splash,
    /// Width of the sidebar and how far the page has faded in; both glide instead of jumping.
    sidebar_width: crate::motion::Tween,
    page_in: crate::motion::Tween,
    /// Keeps keyboard focus on the window, so shortcuts work before anything was clicked.
    focus: gpui_kit::FocusHandle,
    token_input: Entity<InputState>,
    /// What the last click on the form did.
    form_message: Option<(Tone, SharedString)>,
}

impl OpsApp {
    pub fn new(shared: Arc<Mutex<Shared>>, refresh: Arc<AtomicBool>, active: Active, setup_error: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let configured = active.lock().map(|a| a.is_some()).unwrap_or(false);
        let saved = Some(config::saved_url()).filter(|u| !u.is_empty()).unwrap_or_default(); // empty: the field shows DEFAULT_URL only as a hint
        let url_input = cx.new(|cx| InputState::new(window, cx).placeholder(DEFAULT_URL).default_value(saved));
        let filter_input = cx.new(|cx| InputState::new(window, cx).placeholder("Tìm (tên, image, nội dung…)  ⌘F"));
        let admin_input = cx.new(|cx| InputState::new(window, cx).placeholder(if config::admin_token().is_some() { "Đã có token thao tác (nhập để thay)" } else { "Dán OPS_ADMIN_TOKEN (tuỳ chọn)" }).masked(true));
        let token_input = cx.new(|cx| InputState::new(window, cx).placeholder(if configured { "Đã có token (nhập để thay)" } else { "Dán OPS_TOKEN vào đây" }).masked(true));
        // Repaint every second so "5 giây trước" counts up and new data shows without a click.
        cx.spawn(async move |this, cx| loop {
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
            cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            focus,
            shared,
            refresh,
            active,
            setup_error,
            tab: if configured { config::last_page().and_then(|i| PAGES.get(i).copied()).unwrap_or(Tab::Overview) } else { Tab::Settings },
            sidebar_collapsed: false,
            appearance: config::appearance(),
            notifications: config::notifications(),
            url_input,
            filter_input,
            selected: None,
            copied: None,
            prune_confirming: false,
            prune_running: Arc::new(AtomicBool::new(false)),
            prune_message: Arc::new(Mutex::new(None)),
            admin_input,
            splash: crate::splash::Splash::new(),
            sidebar_width: crate::motion::Tween::at(SIDEBAR_OPEN),
            page_in: crate::motion::Tween::at(1.0),
            token_input,
            form_message: None,
        }
    }
}

impl OpsApp {
    fn settings(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let note = self.form_message.clone().map(|(tone, text)| div().text_color(p.tone(tone)).child(text));
        v_flex()
            .max_w(px(560.))
            .gap_4()
            .child(card(
                "Kết nối tới collector",
                v_flex()
                    .gap_3()
                    .child(div().text_color(p.muted).child("Địa chỉ gồm cả đường dẫn /ops-api, ví dụ https://ops.example.com/ops-api."))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Địa chỉ"))
                    .child(Input::new(&self.url_input))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Token (OPS_TOKEN trong deploy/.env)"))
                    .child(Input::new(&self.token_input).mask_toggle())
                    .child(div().text_color(p.muted).text_xs().child(config::token_home()))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Button::new("save").label("Lưu và kết nối").primary().on_click(cx.listener(|this, _, window, cx| this.save(window, cx))))
                            .child(Button::new("clear").label("Xoá cấu hình").outline().on_click(cx.listener(|this, _, window, cx| this.clear(window, cx)))),
                    )
                    .children(note),
                p,
            ))
            .child(card(
                "Quyền thao tác",
                v_flex()
                    .gap_3()
                    .child(div().text_color(p.muted).child("Token riêng (OPS_ADMIN_TOKEN) để dọn image trên server. Không có nó, app chỉ đọc. Lưu trong Keychain."))
                    .child(Input::new(&self.admin_input).mask_toggle())
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Button::new("save-admin").label("Lưu token thao tác").outline().on_click(cx.listener(|this, _, window, cx| this.save_admin_token(window, cx))))
                            .child(Button::new("clear-admin").label("Xoá").outline().on_click(cx.listener(|this, _, _, cx| this.clear_admin_token(cx)))),
                    )
                    .child(div().text_xs().text_color(p.muted).child(if config::admin_token().is_some() { "Đang có token thao tác." } else { "Chưa có token thao tác." })),
                p,
            ))
            .child(card(
                "Giao diện",
                v_flex().gap_3().child(div().text_color(p.muted).child("Chọn màu giao diện. Lựa chọn được nhớ cho lần mở sau.")).child(
                    h_flex().gap_2().children([
                        (Appearance::Dark, "Tối"),
                        (Appearance::Light, "Sáng"),
                        (Appearance::System, "Theo hệ thống"),
                    ].map(|(value, label)| {
                        let button = Button::new(label).label(label).on_click(cx.listener(move |this, _, window, cx| this.set_appearance(value, window, cx)));
                        if value == self.appearance { button.primary() } else { button.outline() }
                    })),
                ),
                p,
            ))
            .child(card(
                "Thông báo",
                v_flex().gap_3().child(div().text_color(p.muted).child("Khi có cảnh báo mới, macOS hiện thông báo (kể cả lúc cửa sổ đóng, miễn là app còn chạy).")).child(
                    h_flex().gap_2().children([(true, "Bật"), (false, "Tắt")].map(|(value, label)| {
                        let button = Button::new(format!("notify-{label}")).label(label).on_click(cx.listener(move |this, _, _, cx| this.set_notifications(value, cx)));
                        if value == self.notifications { button.primary() } else { button.outline() }
                    })),
                ),
                p,
            ))
            .into_any_element()
    }

    fn go(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tab != tab {
            // The new page fades and slides in; the same page picked again does nothing.
            self.page_in.restart(0.0, 1.0, 260);
        }
        self.tab = tab;
        if let Some(index) = PAGES.iter().position(|t| *t == tab) {
            config::set_last_page(index);
        }
        cx.notify();
    }

    /// Runs the clean-images request on its own thread (it can take a while) and leaves the answer for the next frame.
    fn start_prune(&mut self) {
        self.prune_confirming = false;
        let (Some(token), Some(url)) = (config::admin_token(), self.active.lock().ok().and_then(|a| a.as_ref().map(|c| c.url.clone()))) else {
            if let Ok(mut m) = self.prune_message.lock() {
                *m = Some((false, "Chưa có token thao tác (Cấu hình > Quyền thao tác).".into()));
            }
            return;
        };
        if self.prune_running.swap(true, Ordering::Relaxed) {
            return;
        }
        let (running, message, refresh) = (self.prune_running.clone(), self.prune_message.clone(), self.refresh.clone());
        std::thread::spawn(move || {
            let result = crate::client::prune_images(&crate::client::client(), &url, &token);
            if let Ok(mut m) = message.lock() {
                *m = Some(match result {
                    Ok(text) => (true, text),
                    Err(text) => (false, text),
                });
            }
            running.store(false, Ordering::Relaxed);
            refresh.store(true, Ordering::Relaxed);
        });
    }

    fn save_admin_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.admin_input.read(cx).value().to_string();
        self.form_message = Some(match config::set_admin_token(&typed) {
            Ok(()) => {
                self.admin_input.update(cx, |input, cx| input.set_value("", window, cx));
                (Tone::Good, "Đã lưu token thao tác trong Keychain.".into())
            }
            Err(message) => (Tone::Bad, message.into()),
        });
        cx.notify();
    }

    fn clear_admin_token(&mut self, cx: &mut Context<Self>) {
        config::clear_admin_token();
        self.form_message = Some((Tone::Warn, "Đã xoá token thao tác. App chỉ còn đọc được.".into()));
        cx.notify();
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        self.sidebar_width.go(if self.sidebar_collapsed { SIDEBAR_CLOSED } else { SIDEBAR_OPEN }, 280);
        cx.notify();
    }

    fn set_notifications(&mut self, on: bool, cx: &mut Context<Self>) {
        self.notifications = on;
        if let Err(message) = config::set_notifications(on) {
            self.form_message = Some((Tone::Bad, message.into()));
        }
        cx.notify();
    }

    fn set_appearance(&mut self, value: Appearance, window: &mut Window, cx: &mut Context<Self>) {
        match value {
            Appearance::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
            Appearance::Light => Theme::change(ThemeMode::Light, Some(window), cx),
            Appearance::System => Theme::sync_system_appearance(Some(window), cx),
        }
        self.appearance = value;
        if let Err(message) = config::set_appearance(value) {
            self.form_message = Some((Tone::Bad, message.into()));
        }
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.url_input.read(cx).value().to_string();
        let typed = self.token_input.read(cx).value().to_string();
        // An empty token box keeps the token already saved (the address alone can change).
        let token = if typed.trim().is_empty() { config::load().ok().flatten().map(|c| c.token).unwrap_or_default() } else { typed };
        match config::save(&url, &token) {
            Ok(saved) => {
                if let Ok(mut active) = self.active.lock() {
                    *active = Some(saved);
                }
                if let Ok(mut shared) = self.shared.lock() {
                    *shared = Shared::default();
                }
                self.token_input.update(cx, |input, cx| input.set_value("", window, cx));
                self.setup_error = None;
                self.refresh.store(true, Ordering::Relaxed);
                self.form_message = Some((Tone::Good, "Đã lưu. Đang kết nối…".into()));
                self.tab = Tab::Overview;
            }
            Err(message) => self.form_message = Some((Tone::Bad, message.into())),
        }
        cx.notify();
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form_message = Some(match config::clear() {
            Ok(()) => {
                if let Ok(mut active) = self.active.lock() {
                    *active = None;
                }
                if let Ok(mut shared) = self.shared.lock() {
                    *shared = Shared::default();
                }
                self.url_input.update(cx, |input, cx| input.set_value("", window, cx));
                self.token_input.update(cx, |input, cx| input.set_value("", window, cx));
                (Tone::Warn, "Đã xoá cấu hình và token trong Keychain.".into())
            }
            Err(message) => (Tone::Bad, message.into()),
        });
        cx.notify();
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Render for OpsApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.sidebar_width.running() || self.page_in.running() {
            window.request_animation_frame();
        }
        let shared = self.shared.lock().map(|s| s.clone()).unwrap_or_default();
        let theme = cx.theme();
        let p = Palette::cms(theme.is_dark());
        let background = p.page;
        let sidebar_background = p.panel;

        let (host, configured) = match self.active.lock() {
            Ok(a) => (a.as_ref().map(|c| host_of(&c.url)), a.is_some()),
            Err(_) => (None, false),
        };
        // Nothing to wait for when no collector is set up; otherwise the first data or error ends the splash.
        if !self.splash.done(!configured || shared.data.is_some() || shared.error.is_some()) {
            let line = if configured { "Đang kết nối với collector…" } else { "Đang mở…" };
            return div().key_context("OpsApp").track_focus(&self.focus).size_full().child(crate::splash::view(p, line)).into_any_element();
        }
        let (status, tone): (SharedString, Tone) = match (configured, &shared.error, shared.updated_at) {
            (false, _, _) => ("Chưa cấu hình".into(), Tone::Warn),
            (true, Some(_), _) => ("Mất kết nối".into(), Tone::Bad),
            (true, None, Some(at)) => (format!("Cập nhật {}", format::ago(now().saturating_sub(at))).into(), Tone::Good),
            _ => ("Đang tải…".into(), Tone::Muted),
        };

        let overview_data = shared.data.as_ref().and_then(|d| d.overview.as_ref());
        let alert_count = overview_data.map(|o| o.alerts.len()).unwrap_or(0);
        let attention = overview_data.map(|o| o.containers_needing_attention.len()).unwrap_or(0);
        let dead_letters = shared.data.as_ref().and_then(|d| d.queues.as_ref()).map(|q| q.queues.iter().filter(|x| x.dead_letter && x.ready + x.unacknowledged > 0).count()).unwrap_or(0);
        let migration_problems = shared
            .data
            .as_ref()
            .and_then(|d| d.migrations.as_ref())
            .map(|m| m.databases.iter().filter(|x| matches!(x.state, MigrationState::Pending | MigrationState::Unreachable)).count())
            .unwrap_or(0);

        let go = |tab: Tab| {
            cx.listener(move |this: &mut OpsApp, _, _, cx| this.go(tab, cx))
        };
        let collapsed = self.sidebar_collapsed;
        let toggle = cx.listener(|this: &mut OpsApp, _, _, cx| this.toggle_sidebar(cx));

        // --- Sidebar (same shape as the CMS): brand row, labelled groups of flat items, the connection as the footer.
        let logo = div().flex().flex_none().items_center().justify_center().size_7().rounded_lg().bg(p.accent).text_color(p.page).child(Icon::new(IconName::LayoutDashboard));
        let brand = if collapsed {
            h_flex().id("brand").h_8().justify_center().cursor_pointer().on_click(toggle).child(logo).into_any_element()
        } else {
            h_flex()
                .h_8()
                .items_center()
                .gap_2()
                .px_1()
                .child(logo)
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).child("OpenWatch"))
                .child(
                    div()
                        .id("collapse")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size_8()
                        .rounded_lg()
                        .cursor_pointer()
                        .text_color(p.muted)
                        .hover(|s| s.bg(p.panel).text_color(p.text))
                        .on_click(toggle)
                        .child(Icon::new(IconName::PanelLeftClose)),
                )
                .into_any_element()
        };

        let nav_item = |tab: Tab, icon: IconName, badge: Option<(usize, Hsla)>| {
            let active = self.tab == tab;
            let mut row = h_flex()
                .id(tab.title())
                .h_8()
                .items_center()
                .gap_2()
                .px_2()
                .rounded_lg()
                .cursor_pointer()
                .text_color(if active { p.text } else { p.muted })
                .hover(|s| s.bg(p.panel).text_color(p.text))
                .on_click(go(tab));
            if active {
                // A soft wash in the accent colour, fading out to the right.
                row = row.font_weight(FontWeight::SEMIBOLD).text_color(p.text).bg(linear_gradient(90., linear_color_stop(p.accent.opacity(0.22), 0.), linear_color_stop(p.accent.opacity(0.), 1.)));
            }
            let row = row.child(Icon::new(icon).flex_none());
            if collapsed {
                return row.justify_center().into_any_element();
            }
            let row = row.child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(tab.title()));
            match badge {
                Some((count, color)) if count > 0 => row.child(div().px_1p5().rounded_lg().bg(color).text_color(gpui_kit::white()).text_xs().font_weight(FontWeight::SEMIBOLD).child(count.to_string())).into_any_element(),
                _ => row.into_any_element(),
            }
        };
        let group = |label: &'static str, items: Vec<AnyElement>| {
            v_flex().gap_1().mt_3().when(!collapsed, |g| g.child(div().px_2().pb_1().text_xs().text_color(p.muted).child(label))).children(items)
        };

        let nav = v_flex()
            .flex_1()
            .min_h_0()
            .child(group(
                "Giám sát",
                vec![
                    nav_item(Tab::Overview, IconName::LayoutDashboard, Some((alert_count, p.bad))),
                    nav_item(Tab::Containers, IconName::SquareTerminal, Some((attention, p.warn))),
                    nav_item(Tab::Images, IconName::Frame, None),
                    nav_item(Tab::Queues, IconName::Inbox, Some((dead_letters, p.bad))),
                    nav_item(Tab::Requests, IconName::ChartPie, None),
                    nav_item(Tab::Events, IconName::Bell, None),
                    nav_item(Tab::Versions, IconName::Frame, None),
                ],
            ))
            .child(group("Dữ liệu", vec![nav_item(Tab::Databases, IconName::HardDrive, None), nav_item(Tab::Jobs, IconName::Inbox, None), nav_item(Tab::Migrations, IconName::FileText, Some((migration_problems, p.warn)))]))
            .child(group("Hệ thống", vec![nav_item(Tab::Settings, IconName::Settings, None)]));

        let footer = h_flex()
            .id("connection")
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_lg()
            .cursor_pointer()
            .hover(|s| s.bg(p.panel))
            .on_click(go(Tab::Settings))
            .child(Icon::new(IconName::CircleUser).flex_none());
        let footer = if collapsed {
            footer.justify_center().into_any_element()
        } else {
            footer
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().overflow_hidden().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(host.clone().unwrap_or_else(|| "Chưa kết nối".into()))))
                        .child(div().text_xs().text_color(p.muted).child("Collector")),
                )
                .into_any_element()
        };

        let sidebar = v_flex().h_full().flex_none().w(px(self.sidebar_width.value())).overflow_hidden().px_2().pb_2().child(brand).child(nav).child(footer);

        // --- The page: one rounded card. Its top bar holds the breadcrumb (the last crumb is the page name) and the actions.
        let header = h_flex()
            .h(px(48.))
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .child(div().flex_1().min_w_0().child(Breadcrumb::new().child(BreadcrumbItem::new("OpenWatch")).child(BreadcrumbItem::new(self.tab.section())).child(BreadcrumbItem::new(self.tab.title()))))
            .child(tag(status.clone(), tone))
            .child(Button::new("refresh").label("Làm mới").outline().on_click(cx.listener(|this, _, _, cx| {
                this.refresh.store(true, Ordering::Relaxed);
                cx.notify();
            })));

        if self.copied.as_ref().is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(2)) {
            self.copied = None;
        }
        let copied = self.copied.as_ref().map(|(t, _)| t.clone());
        let act = |action: pages::Act| -> pages::ClickHandler {
            Box::new(cx.listener(move |this, _, _, cx| {
                match &action {
                    pages::Act::Select(name) => this.selected = if name.is_empty() { None } else { Some(name.clone()) },
                    pages::Act::Copy(text) => {
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text.clone()));
                        this.copied = Some((text.clone(), Instant::now()));
                    }
                    pages::Act::Open(url) if url.starts_with("https://") || url.starts_with("http://") => cx.open_url(url),
                    pages::Act::Open(_) => {}
                    pages::Act::AskPrune => this.prune_confirming = true,
                    pages::Act::CancelPrune => this.prune_confirming = false,
                    pages::Act::ConfirmPrune => this.start_prune(),
                }
                cx.notify();
            }))
        };
        let prune_view = pages::PruneView {
            confirming: self.prune_confirming,
            running: self.prune_running.load(Ordering::Relaxed),
            message: self.prune_message.lock().ok().and_then(|m| m.clone()),
            has_token: config::admin_token().is_some(),
        };
        let ui = pages::Ui { act: &act, copied: copied.as_deref(), prune: &prune_view };

        let mut banners: Vec<AnyElement> = Vec::new();
        if let Some(message) = &self.setup_error {
            banners.push(Alert::warning("setup", message.clone()).banner().into_any_element());
        } else if let (true, Some(message)) = (configured, &shared.error) {
            banners.push(Alert::error("conn", message.clone()).banner().into_any_element());
        }
        if let Some(overview) = overview_data {
            for (i, alert) in overview.alerts.iter().enumerate() {
                let (tab, container) = alert_target(&alert.key);
                let key = alert.key.clone();
                let go_there = cx.listener(move |this, _, _, cx| {
                    this.selected = container.clone();
                    this.go(tab, cx);
                });
                let copy = pages::copy_link_for(&ui, &format!("copy-alert-{key}"), "Sao chép", &alert.message, p);
                banners.push(
                    h_flex()
                        .items_center()
                        .gap_3()
                        .child(div().id(("alert", i)).flex_1().min_w_0().cursor_pointer().on_click(go_there).child(Alert::error(("alert-box", i), alert.message.clone()).banner()))
                        .child(copy)
                        .into_any_element(),
                );
            }
        }

        let searchable = matches!(self.tab, Tab::Containers | Tab::Images | Tab::Events);
        let filter = self.filter_input.read(cx).value().to_string();
        let content = if self.tab == Tab::Settings {
            self.settings(p, cx)
        } else {
            match shared.data.as_ref() {
                Some(data) => match self.tab {
                    Tab::Settings | Tab::Overview => pages::overview(data, p, &ui),
                    Tab::Containers => pages::containers(data, p, &filter, self.selected.as_deref(), &ui),
                    Tab::Images => pages::images(data, p, &filter, &ui),
                    Tab::Queues => pages::queues(data, p),
                    Tab::Requests => pages::requests(data, p),
                    Tab::Events => pages::events(data, p, &filter),
                    Tab::Versions => pages::versions(data, p),
                    Tab::Jobs => pages::jobs(data, p),
                    Tab::Databases => pages::databases(data, p),
                    Tab::Migrations => pages::migrations(data, p),
                },
                None => div()
                    .text_color(p.muted)
                    .child(if configured { "Đang chờ dữ liệu từ collector…" } else { "Chưa cấu hình. Mở mục Cấu hình để nhập địa chỉ và token." })
                    .into_any_element(),
            }
        };

        // The top row stands in for the system title bar: the traffic lights sit on it, and it drags the window.
        let titlebar = div().h(px(40.)).flex_none().w_full().window_control_area(WindowControlArea::Drag);

        v_flex()
            .key_context("OpsApp")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Reload, _, cx| {
                this.refresh.store(true, Ordering::Relaxed);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| this.filter_input.update(cx, |input, cx| input.focus(window, cx))))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| this.go(Tab::Settings, cx)))
            .on_action(cx.listener(|this, _: &Page1, _, cx| this.go(PAGES[0], cx)))
            .on_action(cx.listener(|this, _: &Page2, _, cx| this.go(PAGES[1], cx)))
            .on_action(cx.listener(|this, _: &Page3, _, cx| this.go(PAGES[2], cx)))
            .on_action(cx.listener(|this, _: &Page4, _, cx| this.go(PAGES[3], cx)))
            .on_action(cx.listener(|this, _: &Page5, _, cx| this.go(PAGES[4], cx)))
            .on_action(cx.listener(|this, _: &Page6, _, cx| this.go(PAGES[5], cx)))
            .on_action(cx.listener(|this, _: &Page7, _, cx| this.go(PAGES[6], cx)))
            .on_action(cx.listener(|this, _: &Page8, _, cx| this.go(PAGES[7], cx)))
            .on_action(cx.listener(|this, _: &Page9, _, cx| this.go(PAGES[8], cx)))
            .on_action(cx.listener(|this, _: &Page10, _, cx| this.go(PAGES[9], cx)))
            .size_full().bg(sidebar_background).text_color(p.text).text_sm().child(titlebar).child(
            h_flex().flex_1().min_h_0().child(sidebar).child(
                div().flex_1().min_w_0().h_full().pr_2().pb_2().child(
                    v_flex()
                        .size_full()
                        .overflow_hidden()
                        .rounded_xl()
                        .border_1()
                        .border_color(p.line.opacity(0.6))
                        .bg(background)
                        .child(header)
                        .children(banners)
                        .children(searchable.then(|| {
                            h_flex().px_4().pt_3().gap_2().items_center().child(div().flex_1().min_w_0().child(Input::new(&self.filter_input))).children((!filter.is_empty()).then(|| {
                                Button::new("clear-search").label("Xoá").outline().on_click(cx.listener(|this, _, window, cx| this.filter_input.update(cx, |input, cx| input.set_value("", window, cx))))
                            }))
                        }))
                        .child(div().id("content").flex_1().min_h_0().overflow_y_scroll().p_4().child({
                            let shown = self.page_in.value();
                            div().relative().top(px((1.0 - shown) * 12.0)).opacity(shown).child(content)
                        })),
                ),
            ),
        )
        .into_any_element()
    }
}

/// Where an alert is explained: the page, and the container to open when the alert is about one.
fn alert_target(key: &str) -> (Tab, Option<String>) {
    let (kind, rest) = key.split_once(':').map(|(k, r)| (k, Some(r.to_string()))).unwrap_or((key, None));
    match kind {
        "container" | "restart" | "oom" => (Tab::Containers, rest),
        "docker" => (Tab::Containers, None),
        "queue" | "rabbitmq" => (Tab::Queues, None),
        "connections" | "postgres" => (Tab::Databases, None),
        "migration" | "migration-read" => (Tab::Migrations, None),
        "job" => (Tab::Jobs, None),
        "service" => (Tab::Requests, None),
        _ => (Tab::Overview, None), // disk, disk-growth, memory, backup, external, tls
    }
}

fn host_of(url: &str) -> String {
    url.split("://").nth(1).unwrap_or(url).split('/').next().unwrap_or(url).to_string()
}

pub(crate) fn tag(text: impl Into<SharedString>, tone: Tone) -> AnyElement {
    let base = match tone {
        Tone::Good => Tag::success(),
        Tone::Bad => Tag::danger(),
        Tone::Warn => Tag::warning(),
        Tone::Info => Tag::info(),
        Tone::Muted => Tag::secondary(),
    };
    base.outline().child(text.into()).into_any_element()
}

pub(crate) fn card(title: &str, body: impl IntoElement, p: Palette) -> AnyElement {
    v_flex()
        .gap_3()
        .p_4()
        .rounded_xl()
        .bg(p.panel)
        .border_1()
        .border_color(p.line.opacity(0.6))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
        .child(body)
        .into_any_element()
}

pub(crate) fn row(cells: Vec<AnyElement>, p: Palette) -> AnyElement {
    h_flex().items_center().gap_3().py_1p5().border_b_1().border_color(p.line.opacity(0.5)).children(cells).into_any_element()
}

/// A column is `width` pixels wide, or takes the rest of the row when `width` is 0 (one column per table).
fn column(width: f32) -> gpui_kit::Div {
    if width <= 0.0 {
        div().flex_1().min_w_0()
    } else {
        div().w(px(width)).flex_shrink_0()
    }
}

pub(crate) fn cell(text: impl Into<SharedString>, width: f32) -> AnyElement {
    column(width).overflow_hidden().whitespace_nowrap().child(text.into()).into_any_element()
}

pub(crate) fn empty(text: &str, p: Palette) -> AnyElement {
    div().text_color(p.muted).child(text.to_string()).into_any_element()
}

pub(crate) fn disk_tone(percent: f64) -> Tone {
    if percent >= 80.0 {
        Tone::Bad
    } else if percent >= 65.0 {
        Tone::Warn
    } else {
        Tone::Good
    }
}

#[cfg(test)]
mod tests {
    use super::oklch;

    #[test]
    fn oklch_matches_the_cms_greys() {
        // `oklch(0.145 0 0)` is the CMS dark background (about #09090b); white stays white.
        assert!((oklch(0.145, 0.0, 0.0, 1.0).l - 0.04).abs() < 0.02);
        assert!((oklch(1.0, 0.0, 0.0, 1.0).l - 1.0).abs() < 0.001);
        // The blue accent is a saturated blue.
        let blue = oklch(0.56, 0.16, 245.0, 1.0);
        assert!(blue.s > 0.5 && (0.5..0.7).contains(&blue.h));
    }
}

#[cfg(test)]
mod alert_target_tests {
    use super::*;

    #[test]
    fn each_alert_opens_the_page_that_explains_it() {
        assert_eq!(alert_target("container:shop-cms-1"), (Tab::Containers, Some("shop-cms-1".to_string())));
        assert_eq!(alert_target("oom:api"), (Tab::Containers, Some("api".to_string())));
        assert_eq!(alert_target("disk"), (Tab::Overview, None));
        assert_eq!(alert_target("disk-growth"), (Tab::Overview, None));
        assert_eq!(alert_target("tls:cms"), (Tab::Overview, None));
        assert_eq!(alert_target("queue:jobs.dead"), (Tab::Queues, None));
        assert_eq!(alert_target("migration:app_events"), (Tab::Migrations, None));
        assert_eq!(alert_target("job:content:digest"), (Tab::Jobs, None));
        assert_eq!(alert_target("service:media"), (Tab::Requests, None));
        assert_eq!(alert_target("something-new"), (Tab::Overview, None));
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;
    use gpui_kit::{Context, IntoElement, ParentElement, Render, TestAppContext, Window};
    use std::{cell::Cell, rc::Rc};

    struct Probe {
        hits: Rc<Cell<u32>>,
        focus: gpui_kit::FocusHandle,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().key_context("OpsApp").track_focus(&self.focus).size_full().on_action(cx.listener(|this, _: &Page2, _, _| this.hits.set(this.hits.get() + 1))).child("probe")
        }
    }

    #[gpui_kit::test]
    fn cmd_2_reaches_the_window_even_with_nothing_focused(cx: &mut TestAppContext) {
        cx.update(bind_keys);
        let hits = Rc::new(Cell::new(0));
        let probe = hits.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Probe { hits: probe, focus }
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_keystrokes("cmd-2");
        assert_eq!(hits.get(), 1);
    }

    #[test]
    fn sidebar_order_matches_the_shortcuts() {
        assert_eq!(PAGES[0], Tab::Overview);
        assert_eq!(PAGES[9], Tab::Migrations);
    }
}
