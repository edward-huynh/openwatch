//! The six monitoring pages. Each one opens with a verdict (is everything fine?) and then shows its numbers as
//! shapes: bars, a stacked bar, dots and small trend charts, not as tables.

use crate::{
    client::Data,
    format,
    view::{card, cell, disk_tone, empty, row, tag, Palette, Tone},
};
use gpui_kit::component::{button::{Button, ButtonVariants as _}, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::component::Disableable as _;
use gpui_kit::{div, px, relative, AnyElement, FontWeight, Hsla, SharedString};
use ops_types::{Health, MigrationState};

/// Services the stack needs; everything else that is running is an application container.
const INFRA: [&str; 6] = ["caddy", "gateway", "postgres", "rabbitmq", "rustfs", "ops-docker-proxy"];

// ---------- building blocks ----------

/// A responsive grid: every child is at least `min` pixels wide, shares what is left on its row, and drops to the
/// next row when the window is too narrow for another one.
/// What a click can ask the window to do.
#[derive(Clone)]
pub enum Act {
    /// Open the detail card of this container (empty text closes it).
    Select(String),
    /// Put this text on the clipboard.
    Copy(String),
    /// Open this address in the browser.
    Open(String),
    /// The "clean unused images" flow: ask, confirm, or back out.
    AskPrune,
    ConfirmPrune,
    CancelPrune,
}

/// How pages reach the window's state: `act` builds the click handler for an action, `copied` is the text copied a
/// moment ago (so its link can say so).
pub struct Ui<'a> {
    pub act: &'a dyn Fn(Act) -> ClickHandler,
    pub copied: Option<&'a str>,
    pub prune: &'a PruneView,
}

/// What the "clean images" panel shows.
#[derive(Default, Clone)]
pub struct PruneView {
    /// The user pressed the button and has to confirm.
    pub confirming: bool,
    pub running: bool,
    /// The result of the last run (success, text).
    pub message: Option<(bool, String)>,
    pub has_token: bool,
}

impl Ui<'_> {
    fn act_box(&self, a: Act) -> impl Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
        let handler = (self.act)(a);
        move |e, w, cx| handler(e, w, cx)
    }
}

/// A small link that copies `text`.
pub fn copy_link_for(ui: &Ui, id: &str, label: &str, text: &str, p: Palette) -> AnyElement {
    copy_link(ui, id, label, text, p)
}

fn copy_link(ui: &Ui, id: &str, label: &str, text: &str, p: Palette) -> AnyElement {
    let done = ui.copied == Some(text);
    div()
        .id(SharedString::from(id.to_string()))
        .cursor_pointer()
        .text_xs()
        .text_color(if done { p.good } else { p.accent })
        .on_click((ui.act)(Act::Copy(text.to_string())))
        .child(if done { "Đã sao chép ✓".to_string() } else { label.to_string() })
        .into_any_element()
}

/// A click handler a tile can take (made by the window, which owns the state).
pub type ClickHandler = Box<dyn Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static>;

/// Case-insensitive match of the search text against any of the fields. Empty search matches everything.
pub fn matches(filter: &str, fields: &[&str]) -> bool {
    let needle = filter.trim().to_lowercase();
    needle.is_empty() || fields.iter().any(|f| f.to_lowercase().contains(&needle))
}

fn grid(min: f32, children: Vec<AnyElement>) -> AnyElement {
    h_flex().flex_wrap().items_start().gap_4().children(children.into_iter().map(|c| div().flex_grow(1.0).w(px(min)).min_w(px(min)).child(c))).into_any_element()
}

fn dot(color: Hsla) -> gpui_kit::Div {
    div().flex_none().size_2().rounded_full().bg(color)
}

/// A horizontal meter: `fraction` of the track is filled.
fn meter(fraction: f32, color: Hsla, p: Palette) -> AnyElement {
    div().w_full().h(px(8.)).rounded_full().bg(p.line).overflow_hidden().child(div().h_full().w(relative(fraction.clamp(0.0, 1.0))).rounded_full().bg(color)).into_any_element()
}

/// One bar cut into coloured parts; the parts add up to the whole.
fn stacked(parts: &[(f64, Hsla)], p: Palette) -> AnyElement {
    let total: f64 = parts.iter().map(|(v, _)| v.max(0.0)).sum();
    let bar = h_flex().w_full().h(px(12.)).rounded_full().overflow_hidden().bg(p.line);
    if total <= 0.0 {
        return bar.into_any_element();
    }
    bar.children(parts.iter().filter(|(v, _)| *v > 0.0).map(|(v, c)| div().h_full().w(relative((v / total) as f32)).bg(*c))).into_any_element()
}

fn legend(items: Vec<(String, Hsla)>, p: Palette) -> AnyElement {
    h_flex()
        .flex_wrap()
        .gap_x_4()
        .gap_y_1()
        .children(items.into_iter().map(|(label, color)| h_flex().items_center().gap_1p5().child(dot(color)).child(div().text_xs().text_color(p.muted).child(label))))
        .into_any_element()
}

/// The last readings as thin columns, scaled to the largest one. A small amber tick above a column marks a deploy
/// (a container recreated) that happened in the time that column covers.
fn spark(points: &[(u64, f32)], marks: &[u64], color: Hsla, mark_color: Hsla) -> AnyElement {
    let top = points.iter().map(|x| x.1).fold(1.0_f32, f32::max);
    let shown = &points[points.len().saturating_sub(120)..];
    // The strip is 240 px wide: a few readings get wide columns, a full hour gets thin ones.
    let width = (240.0 / shown.len().max(1) as f32 - 1.0).clamp(2.0, 12.0);
    let end_of = |i: usize| shown.get(i + 1).map(|n| n.0).unwrap_or(u64::MAX);
    h_flex()
        .w(px(240.))
        .h(px(28.))
        .items_end()
        .gap(px(1.))
        .children(shown.iter().enumerate().map(|(i, (at, v))| {
            let marked = marks.iter().any(|m| *m >= *at && *m < end_of(i));
            v_flex()
                .w(px(width))
                .h(px(28.))
                .justify_end()
                .gap(px(1.))
                .child(div().w(px(width)).h(px(3.)).when(marked, |d| d.bg(mark_color)))
                .child(div().w(px(width)).h(px(2. + 22. * (v / top))).rounded_sm().bg(color.opacity(0.85)))
        }))
        .into_any_element()
}

/// When containers of this service were recreated.
fn deploys(data: &Data, service: &str) -> Vec<u64> {
    data.events.as_ref().map(|e| e.events.iter().filter(|x| x.kind == "deploy" && x.subject == service).map(|x| x.at).collect()).unwrap_or_default()
}

/// The answer first: a coloured panel with one sentence and the reasons.
fn verdict(tone: Tone, title: String, lines: Vec<String>, p: Palette) -> AnyElement {
    let color = p.tone(tone);
    h_flex()
        .items_start()
        .gap_3()
        .p_4()
        .rounded_xl()
        .border_1()
        .border_color(color.opacity(0.35))
        .bg(color.opacity(0.1))
        .child(div().mt_1().child(dot(color)))
        .child(v_flex().gap_1().child(div().font_weight(FontWeight::SEMIBOLD).child(title)).children(lines.into_iter().map(|l| div().text_xs().text_color(p.muted).child(l))))
        .into_any_element()
}

fn tile(label: &str, big: String, tone: Tone, visual: AnyElement, caption: String, p: Palette) -> AnyElement {
    v_flex()
        .gap_2()
        .p_4()
        .rounded_xl()
        .bg(p.panel)
        .border_1()
        .border_color(p.line.opacity(0.6))
        .child(div().text_xs().text_color(p.muted).child(label.to_string()))
        .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).text_color(p.tone(tone)).child(big))
        .child(visual)
        .child(div().text_xs().text_color(p.muted).child(caption))
        .into_any_element()
}

fn tone_of(state: &str, health: Option<Health>) -> Tone {
    match (state, health) {
        (_, Some(Health::Unhealthy)) => Tone::Bad,
        ("running", Some(Health::Starting)) => Tone::Warn,
        ("running", _) => Tone::Good,
        ("exited", _) => Tone::Muted,
        _ => Tone::Warn,
    }
}

/// One reading per history point, skipping points that lack it.
fn series(data: &Data, read: impl Fn(&ops_types::Point) -> Option<f32>) -> Vec<(u64, f32)> {
    data.history.as_ref().map(|h| h.points.iter().filter_map(|p| read(p).map(|v| (p.at, v))).collect()).unwrap_or_default()
}

fn service_series(data: &Data, name: &str, read: impl Fn(&ops_types::ServicePoint) -> Option<f32>) -> Vec<(u64, f32)> {
    series(data, |p| p.services.iter().find(|s| s.name == name).and_then(&read))
}

fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1_073_741_824.0)
}

// ---------- overview ----------

pub fn overview(data: &Data, p: Palette, ui: &Ui) -> AnyElement {
    let Some(o) = data.overview.as_ref() else { return empty("Chưa có dữ liệu tổng quan.", p) };
    let up = o.services.iter().filter(|s| s.up).count();

    let mut bad: Vec<String> = Vec::new();
    let mut warn: Vec<String> = Vec::new();
    let down: Vec<&str> = o.services.iter().filter(|s| !s.up).map(|s| s.name.as_str()).collect();
    if !down.is_empty() {
        bad.push(format!("Service không phản hồi: {}.", down.join(", ")));
    }
    if !o.containers_needing_attention.is_empty() {
        bad.push(format!("Container cần xem: {}.", o.containers_needing_attention.join(", ")));
    }
    bad.extend(o.alerts.iter().map(|a| a.message.clone()));
    if let Some(d) = o.disk.as_ref() {
        let reclaim = data.containers.as_ref().and_then(|c| c.docker.as_ref()).map(|x| format!(" Có thể dọn khoảng {} image cũ.", format::bytes(x.images_reclaimable_bytes))).unwrap_or_default();
        let reclaim = match d.days_until_full {
            Some(days) if days < 30.0 => format!("{reclaim} Với tốc độ hiện tại, đĩa đầy sau khoảng {days:.0} ngày."),
            _ => reclaim,
        };
        match disk_tone(d.used_percent) {
            Tone::Bad => bad.push(format!("Đĩa đã dùng {:.0}%, còn {}.{reclaim}", d.used_percent, format::bytes(d.free_bytes))),
            Tone::Warn => warn.push(format!("Đĩa đã dùng {:.0}%, còn {}.{reclaim}", d.used_percent, format::bytes(d.free_bytes))),
            _ => {}
        }
    }
    if let Some(m) = o.memory.as_ref() {
        let free = m.available_bytes as f64 * 100.0 / m.total_bytes.max(1) as f64;
        if free < 10.0 {
            bad.push(format!("RAM server chỉ còn {} trống ({free:.0}%).", gb(m.available_bytes)));
        } else if free < 20.0 {
            warn.push(format!("RAM server còn {} trống ({free:.0}%).", gb(m.available_bytes)));
        }
        if m.swap_total_bytes > 0 && m.swap_free_bytes * 2 < m.swap_total_bytes {
            warn.push("Swap đã dùng quá một nửa: server đang thiếu RAM.".to_string());
        }
    }
    if let Some(q) = data.queues.as_ref() {
        let stuck = q.queues.iter().filter(|x| x.dead_letter && x.ready + x.unacknowledged > 0).count();
        if stuck > 0 {
            bad.push(format!("{stuck} hàng đợi lỗi đang có tin kẹt."));
        }
    }
    if let Some(m) = data.migrations.as_ref() {
        let behind = m.databases.iter().filter(|x| matches!(x.state, MigrationState::Pending | MigrationState::Unreachable)).count();
        if behind > 0 {
            bad.push(format!("{behind} database chưa áp đủ migration."));
        }
    }
    if let Some(d) = data.databases.as_ref() {
        if format::percent(d.total_connections as u64, d.max_connections as u64) >= 60.0 {
            warn.push(format!("Kết nối database đang cao: {} / {}.", d.total_connections, d.max_connections));
        }
    }
    let (tone, title, lines) = if !bad.is_empty() {
        let n = bad.len();
        bad.extend(warn);
        (Tone::Bad, format!("{n} vấn đề cần xử lý"), bad)
    } else if !warn.is_empty() {
        (Tone::Warn, format!("Hệ thống ổn, có {} điều cần để ý", warn.len()), warn)
    } else {
        (Tone::Good, "Hệ thống ổn".to_string(), vec!["Mọi service phản hồi, container, hàng đợi, migration và đĩa đều trong ngưỡng.".to_string()])
    };

    let exited = data.containers.as_ref().map(|c| c.containers.iter().filter(|x| x.state == "exited").count()).unwrap_or(0);
    let service_tile = tile(
        "Service",
        format!("{up}/{}", o.services.len()),
        if up == o.services.len() { Tone::Good } else { Tone::Bad },
        h_flex().gap_1().children(o.services.iter().map(|s| dot(if s.up { p.good } else { p.bad }).size_3())).into_any_element(),
        o.services.iter().map(|s| s.name.clone()).collect::<Vec<_>>().join(", "),
        p,
    );
    let attention = o.containers_needing_attention.len();
    let container_tile = tile(
        "Container",
        format!("{}/{}", o.containers_running, o.containers_total),
        if attention == 0 { Tone::Good } else { Tone::Warn },
        stacked(&[(o.containers_running as f64, p.good), (exited as f64, p.muted.opacity(0.5)), (attention as f64, p.bad)], p),
        if exited > 0 { format!("{exited} job chạy một lần đã thoát (bình thường)") } else { "Tất cả đang chạy".into() },
        p,
    );
    let disk_tile = match o.disk.as_ref() {
        Some(d) => {
            let forecast = d.days_until_full.filter(|days| *days < 90.0).map(|days| format!(", đầy sau ~{days:.0} ngày")).unwrap_or_default();
            tile("Đĩa", format!("{:.0}%", d.used_percent), disk_tone(d.used_percent), meter(d.used_percent as f32 / 100.0, p.tone(disk_tone(d.used_percent)), p), format!("còn {}{forecast}", format::bytes(d.free_bytes)), p)
        }
        None => tile("Đĩa", "?".into(), Tone::Muted, meter(0.0, p.muted, p), "Không đọc được".into(), p),
    };
    let ram_tile = match o.memory.as_ref() {
        Some(m) => {
            let used = m.total_bytes.saturating_sub(m.available_bytes);
            let percent = used as f32 * 100.0 / m.total_bytes.max(1) as f32;
            let tone = if percent >= 90.0 { Tone::Bad } else if percent >= 80.0 { Tone::Warn } else { Tone::Good };
            tile("RAM", format!("{percent:.0}%"), tone, meter(percent / 100.0, p.tone(tone), p), format!("còn {} trống trên {}", gb(m.available_bytes), gb(m.total_bytes)), p)
        }
        None => tile("RAM", "-".into(), Tone::Muted, meter(0.0, p.muted, p), "Chưa có dữ liệu (cần bản collector mới)".into(), p),
    };
    let queue_tile = match data.queues.as_ref() {
        Some(q) => {
            let backlog: u64 = q.queues.iter().map(|x| x.ready + x.unacknowledged).sum();
            let main = q.queues.iter().filter(|x| !x.dead_letter).count();
            tile(
                "Hàng đợi",
                if backlog == 0 { "Trống".into() } else { format!("{backlog} tồn") },
                if backlog == 0 { Tone::Good } else { Tone::Warn },
                h_flex().gap_1().children(q.queues.iter().filter(|x| !x.dead_letter).map(|x| dot(if x.consumers > 0 { p.good } else { p.warn }).size_3())).into_any_element(),
                format!("{main} hàng đợi chính, mỗi chấm là một consumer"),
                p,
            )
        }
        None => tile("Hàng đợi", "-".into(), Tone::Muted, meter(0.0, p.muted, p), "Chưa có dữ liệu".into(), p),
    };

    let disk_card = match o.disk.as_ref() {
        Some(d) => {
            let used = (d.total_bytes - d.free_bytes) as f64;
            let docker = data.containers.as_ref().and_then(|c| c.docker.as_ref());
            let mut parts: Vec<(f64, Hsla, String)> = Vec::new();
            if let Some(x) = docker {
                let in_use = x.images_bytes.saturating_sub(x.images_reclaimable_bytes) as f64;
                let other_docker = (x.volumes_bytes + x.build_cache_bytes) as f64;
                let rest = (used - in_use - x.images_reclaimable_bytes as f64 - other_docker).max(0.0);
                parts.push((in_use, p.accent, format!("Image đang dùng {}", format::bytes(in_use as u64))));
                parts.push((x.images_reclaimable_bytes as f64, p.warn, format!("Image dọn được {}", format::bytes(x.images_reclaimable_bytes))));
                parts.push((other_docker, p.accent.opacity(0.45), format!("Volume và cache {}", format::bytes(other_docker as u64))));
                parts.push((rest, p.muted.opacity(0.45), format!("Hệ thống và file khác {}", format::bytes(rest as u64))));
            } else {
                parts.push((used, p.accent, format!("Đã dùng {}", format::bytes(used as u64))));
            }
            parts.push((d.free_bytes as f64, p.line, format!("Còn trống {}", format::bytes(d.free_bytes))));
            card(
                "Đĩa server: cái gì đang chiếm",
                v_flex().gap_3().child(stacked(&parts.iter().map(|(v, c, _)| (*v, *c)).collect::<Vec<_>>(), p)).child(legend(parts.into_iter().map(|(_, c, l)| (l, c)).collect(), p)),
                p,
            )
        }
        None => card("Đĩa server", empty("Không đọc được.", p), p),
    };

    let latency_card = card(
        "Độ trễ service (1 giờ gần nhất, vạch vàng: deploy)",
        v_flex().gap_2().children(o.services.iter().map(|s| {
            let series = service_series(data, &s.name, |x| x.latency_ms.map(|v| v as f32));
            h_flex()
                .items_center()
                .gap_3()
                .child(h_flex().w(px(90.)).items_center().gap_2().child(dot(if s.up { p.good } else { p.bad })).child(div().child(s.name.clone())))
                .child(div().flex_1().min_w_0().child(spark(&series, &deploys(data, &s.name), p.accent, p.warn)))
                .child(div().w(px(60.)).text_color(p.muted).child(s.latency_ms.map(|ms| format!("{ms} ms")).unwrap_or_else(|| "-".into())))
        })),
        p,
    );

    let mut page = v_flex()
        .gap_4()
        .child(verdict(tone, title, lines, p))
        .child(grid(190., vec![service_tile, container_tile, disk_tile, ram_tile, queue_tile]))
        .child(grid(380., vec![disk_card, latency_card]))
        .child(grid(380., vec![outside_card(data, p, ui), release_card(data, p)]))
        .children(folders_card(data, p));
    if let Some(d) = data.databases.as_ref() {
        let pct = format::percent(d.total_connections as u64, d.max_connections as u64);
        let t = if pct >= 80.0 { Tone::Bad } else if pct >= 60.0 { Tone::Warn } else { Tone::Good };
        page = page.child(card(
            "Kết nối database",
            v_flex().gap_2().child(meter(pct / 100.0, p.tone(t), p)).child(div().text_xs().text_color(p.muted).child(format!("{} trên {} kết nối", d.total_connections, d.max_connections))),
            p,
        ));
    }
    page.into_any_element()
}

/// The biggest folders on the server's disk (the collector measures a few read-only mounts).
fn folders_card(data: &Data, p: Palette) -> Option<AnyElement> {
    let scan = data.disk_scan.as_ref()?;
    let top = scan.folders.first().map(|f| f.bytes).unwrap_or(1).max(1) as f32;
    let now = data.overview.as_ref().map(|o| o.generated_at).unwrap_or(scan.generated_at);
    let mut note = format!("Đo cách đây {}. Chỉ đo /opt và /var/log; Docker nằm ở trang Container.", format::ago(now.saturating_sub(scan.generated_at)));
    if scan.unreadable > 0 {
        note.push_str(&format!(" {} thư mục không đọc được.", scan.unreadable));
    }
    if scan.partial {
        note.push_str(" Quét dừng sớm vì quá nhiều file.");
    }
    Some(card(
        "Thư mục nào đang chiếm đĩa",
        v_flex().children(scan.folders.iter().map(|f| {
            row(
                vec![
                    div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(f.path.clone()).into_any_element(),
                    div().w(px(140.)).flex_none().child(meter(f.bytes as f32 / top, p.accent, p)).into_any_element(),
                    div().w(px(80.)).flex_none().text_color(p.muted).child(format::bytes(f.bytes)).into_any_element(),
                ],
                p,
            )
        })).child(div().pt_2().text_xs().text_color(p.muted).child(note)),
        p,
    ))
}

/// What a visitor sees (status and certificate of each public address) and how old the last backup is.
fn outside_card(data: &Data, p: Palette, ui: &Ui) -> AnyElement {
    let now = data.overview.as_ref().map(|o| o.generated_at).unwrap_or(0);
    let checks = data.externals.as_ref().map(|e| e.checks.clone()).unwrap_or_default();
    let mut body = v_flex().gap_2();
    if checks.is_empty() {
        body = body.child(div().text_color(p.muted).child("Chưa có kết quả (cần collector mới, kiểm tra chạy mỗi phút)."));
    }
    for c in &checks {
        let tls = match c.tls_days_left {
            Some(d) if d < 14 => (format!("TLS còn {d} ngày"), p.bad),
            Some(d) => (format!("TLS còn {d} ngày"), p.muted),
            None => ("TLS không đọc được".to_string(), p.warn),
        };
        body = body.child(
            h_flex()
                .id(SharedString::from(format!("open-{}", c.name)))
                .cursor_pointer()
                .on_click((ui.act)(Act::Open(c.url.clone())))
                .items_center()
                .gap_3()
                .child(h_flex().w(px(70.)).items_center().gap_2().child(dot(if c.up { p.good } else { p.bad })).child(div().child(c.name.clone())))
                .child(div().w(px(110.)).text_color(if c.up { p.muted } else { p.bad }).child(match c.latency_ms { Some(ms) => format!("{} · {ms} ms", c.detail), None => c.detail.clone() }))
                .child(div().text_xs().text_color(tls.1).child(tls.0))
                .child(div().text_xs().text_color(p.accent).child("Mở ↗")),
        );
    }
    let backup = match data.overview.as_ref().and_then(|o| o.backup_at) {
        Some(at) => {
            let hours = now.saturating_sub(at) / 3600;
            let color = if hours >= 26 { p.bad } else { p.good };
            h_flex().items_center().gap_2().child(dot(color)).child(div().child(format!("Backup gần nhất: {}{}", format::ago(now.saturating_sub(at)), data.overview.as_ref().and_then(|o| o.backup_bytes).map(|b| format!(", {}", format::bytes(b))).unwrap_or_default())))
        }
        None => h_flex().items_center().gap_2().child(dot(p.muted)).child(div().text_color(p.muted).child("Backup: server chưa báo lần nào")),
    };
    card("Từ ngoài internet", body.child(div().h(px(1.)).bg(p.line.opacity(0.5))).child(backup), p)
}

/// The commit each app service runs. After a deploy they should all be the same; one that is not did not update.
fn release_card(data: &Data, p: Palette) -> AnyElement {
    let names: Vec<String> = data.overview.as_ref().map(|o| o.services.iter().map(|s| s.name.clone()).collect()).unwrap_or_default();
    let running: Vec<(String, String)> = data
        .containers
        .as_ref()
        .map(|c| c.containers.iter().filter(|x| x.state == "running").filter_map(|x| Some((x.service.clone()?, x.tag.clone()?))).filter(|(s, _)| names.contains(s)).collect())
        .unwrap_or_default();
    let mut tags: Vec<&String> = running.iter().map(|x| &x.1).collect();
    tags.sort();
    tags.dedup();
    let (tone, title) = match tags.len() {
        0 => (Tone::Muted, "Chưa có dữ liệu phiên bản".to_string()),
        1 => (Tone::Good, format!("Tất cả service cùng bản {}", tags[0])),
        n => (Tone::Warn, format!("{n} bản khác nhau đang chạy cùng lúc")),
    };
    let majority = tags.iter().max_by_key(|t| running.iter().filter(|x| &&x.1 == *t).count()).map(|t| (*t).clone());
    card(
        "Phiên bản đang chạy",
        v_flex().gap_2().child(div().text_color(p.tone(tone)).child(title)).children(running.iter().map(|(s, t)| {
            let odd = tags.len() > 1 && Some(t) != majority.as_ref();
            h_flex().gap_3().child(div().w(px(90.)).child(s.clone())).child(div().text_xs().text_color(if odd { p.warn } else { p.muted }).child(t.clone()))
        })),
        p,
    )
}

/// What a click on a container tile opens: everything the collector knows about it.
fn container_detail(x: &ops_types::Container, data: &Data, p: Palette, ui: &Ui) -> AnyElement {
    let now = data.overview.as_ref().map(|o| o.generated_at).unwrap_or(0);
    let line = |label: &str, value: String| h_flex().gap_3().child(div().w(px(120.)).flex_none().text_color(p.muted).child(label.to_string())).child(div().flex_1().min_w_0().child(value));
    let when = |at: u64| format!("{} ({})", format::ago(now.saturating_sub(at)), at);
    let list = |items: &[String]| if items.is_empty() { "không có".to_string() } else { items.join("\n") };
    let mut body = v_flex()
        .gap_1()
        .child(line("Container", format!("{} ({})", x.name, x.id)))
        .child(line("Image", format!("{}:{}", x.image, x.tag.clone().unwrap_or_else(|| "-".into()))))
        .child(line("Image id", x.image_id.clone()))
        .child(line("Trạng thái", format::docker_status(&x.status)))
        .child(line("Sức khoẻ", x.health.map(|h| format!("{h:?}")).unwrap_or_else(|| "không có health check".into())))
        .child(line("Tạo lúc", when(x.created_at)))
        .child(line("Khởi động", x.started_at.map(when).unwrap_or_else(|| "-".into())))
        .child(line("Restart", format!("{} lần{}", x.restart_count, if x.oom_killed { ", từng bị kill vì hết RAM" } else { "" })))
        .child(line("Cổng", list(&x.ports)))
        .child(line("Mount", list(&x.mounts)));
    if let Some(m) = x.memory_bytes {
        body = body.child(line("RAM / CPU", format!("{} / {}", format::bytes(m), x.cpu_percent.map(|c| format!("{c:.1}%")).unwrap_or_else(|| "-".into()))));
    }
    let close = div().id("close-detail").cursor_pointer().text_xs().text_color(p.accent).on_click((ui.act)(Act::Select(String::new()))).child("Đóng");
    let logs = format!("docker logs --tail 200 {}", x.name);
    let actions = h_flex()
        .gap_4()
        .child(copy_link(ui, "copy-name", "Sao chép tên", &x.name, p))
        .children(x.tag.as_ref().map(|t| copy_link(ui, "copy-tag", "Sao chép commit", t, p)))
        .child(copy_link(ui, "copy-logs", "Sao chép lệnh xem log", &logs, p))
        .child(close);
    card(&format!("Chi tiết {}", x.service.clone().unwrap_or_else(|| x.name.clone())), v_flex().gap_3().child(body).child(actions), p)
}

// ---------- containers ----------

pub fn containers(data: &Data, p: Palette, filter: &str, selected: Option<&str>, ui: &Ui) -> AnyElement {
    let Some(c) = data.containers.as_ref() else { return empty("Chưa có dữ liệu container.", p) };
    let attention = data.overview.as_ref().map(|o| o.containers_needing_attention.len()).unwrap_or(0);
    let running = c.containers.iter().filter(|x| x.state == "running").count();
    let (tone, title) = if attention == 0 { (Tone::Good, "Tất cả container cần chạy đều đang chạy".to_string()) } else { (Tone::Warn, format!("{attention} container cần xem")) };
    let lines = vec![format!("{running} đang chạy, {} đã thoát (job chạy một lần như migrate và rustfs-init thoát là bình thường).", c.containers.len() - running)];

    let host_total = data.overview.as_ref().and_then(|o| o.memory.as_ref()).map(|m| m.total_bytes);
    let name_of = |x: &ops_types::Container| x.service.clone().unwrap_or_else(|| x.name.clone());
    let mut apps = Vec::new();
    let mut infra = Vec::new();
    let mut jobs = Vec::new();
    for x in c.containers.iter().filter(|x| matches(filter, &[&x.name, x.service.as_deref().unwrap_or(""), &x.image, x.tag.as_deref().unwrap_or(""), &x.status])) {
        if x.state == "exited" {
            jobs.push(x);
        } else if INFRA.contains(&name_of(x).as_str()) {
            infra.push(x);
        } else {
            apps.push(x);
        }
    }
    let group = |title: &str, items: Vec<&ops_types::Container>| {
        if items.is_empty() {
            return None;
        }
        Some(card(
            &format!("{title} ({})", items.len()),
            h_flex().flex_wrap().gap_3().children(items.into_iter().map(|x| {
                let t = tone_of(&x.state, x.health);
                v_flex()
                    .id(SharedString::from(x.name.clone()))
                    .cursor_pointer()
                    .on_click((ui.act)(Act::Select(x.name.clone())))
                    .w(px(236.))
                    .gap_1()
                    .p_3()
                    .rounded_xl()
                    .border_1()
                    .border_color(p.line.opacity(0.6))
                    .bg(p.page)
                    .child(h_flex().items_center().gap_2().child(dot(p.tone(t))).child(div().font_weight(FontWeight::SEMIBOLD).overflow_hidden().whitespace_nowrap().child(name_of(x))))
                    .child(div().text_xs().text_color(p.muted).overflow_hidden().whitespace_nowrap().child(x.tag.clone().unwrap_or_else(|| "-".into())))
                    .child(div().text_xs().text_color(p.tone(if t == Tone::Good { Tone::Muted } else { t })).child(format::docker_status(&x.status)))
                    .children(x.oom_killed.then(|| div().text_xs().text_color(p.bad).child("Từng bị kill vì hết RAM")))
                    .children((x.restart_count > 0).then(|| div().text_xs().text_color(if x.restart_count >= 3 { p.bad } else { p.warn }).child(format!("Đã tự khởi động lại {} lần", x.restart_count))))
                    .children(x.memory_bytes.map(|m| {
                        let share = host_total.map(|t| m as f32 / t as f32).unwrap_or(0.0);
                        v_flex()
                            .gap_1()
                            .mt_1()
                            .child(meter(share * 4.0, p.accent, p))
                            .child(div().text_xs().text_color(p.muted).child(format!("RAM {} · CPU {}", format::bytes(m), x.cpu_percent.map(|c| format!("{c:.1}%")).unwrap_or_else(|| "-".into()))))
                    }))
            })),
            p,
        ))
    };
    let usage = c.docker.as_ref().map(|d| {
        let parts = [(d.images_bytes as f64, p.accent), (d.volumes_bytes as f64, p.accent.opacity(0.55)), (d.build_cache_bytes as f64, p.warn)];
        card(
            "Docker đang chiếm",
            v_flex().gap_3().child(stacked(&parts, p)).child(legend(
                vec![
                    (format!("Image {} (dọn được khoảng {})", format::bytes(d.images_bytes), format::bytes(d.images_reclaimable_bytes)), p.accent),
                    (format!("Volume {}", format::bytes(d.volumes_bytes)), p.accent.opacity(0.55)),
                    (format!("Build cache {}", format::bytes(d.build_cache_bytes)), p.warn),
                ],
                p,
            )),
            p,
        )
    });
    let mut by_ram: Vec<&ops_types::Container> = c.containers.iter().filter(|x| x.memory_bytes.is_some()).collect();
    by_ram.sort_by_key(|x| std::cmp::Reverse(x.memory_bytes));
    let ram_card = (!by_ram.is_empty()).then(|| {
        let top = by_ram[0].memory_bytes.unwrap_or(1).max(1) as f32;
        card(
            "Ai đang chiếm RAM",
            v_flex().children(by_ram.iter().take(8).map(|x| {
                let m = x.memory_bytes.unwrap_or(0);
                h_flex()
                    .items_center()
                    .gap_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(p.line.opacity(0.5))
                    .child(div().w(px(170.)).flex_none().overflow_hidden().whitespace_nowrap().child(name_of(x)))
                    .child(div().flex_1().min_w_0().child(meter(m as f32 / top, p.accent, p)))
                    .child(div().w(px(80.)).flex_none().text_color(p.muted).child(format::bytes(m)))
                    .child(div().w(px(70.)).flex_none().text_color(p.muted).child(x.cpu_percent.map(|c| format!("{c:.1}% CPU")).unwrap_or_default()))
            })),
            p,
        )
    });
    let detail = selected.and_then(|name| c.containers.iter().find(|x| x.name == name)).map(|x| container_detail(x, data, p, ui));
    v_flex().gap_4().child(verdict(tone, title, lines, p)).children(detail).children(ram_card).children(group("Ứng dụng", apps)).children(group("Hạ tầng", infra)).children(group("Job chạy một lần", jobs)).children(usage).into_any_element()
}

// ---------- images ----------

pub fn images(data: &Data, p: Palette, filter: &str, ui: &Ui) -> AnyElement {
    let Some(c) = data.containers.as_ref() else { return empty("Chưa có dữ liệu image.", p) };
    let unused = c.images.iter().filter(|i| !i.in_use).count();
    let reclaim = c.docker.as_ref().map(|d| d.images_reclaimable_bytes).unwrap_or(0);
    let (tone, title) = if reclaim > 0 { (Tone::Info, format!("Có thể dọn khoảng {}", format::bytes(reclaim))) } else { (Tone::Good, "Không có image thừa".to_string()) };
    let lines = vec![format!("{} image, {unused} cái không container nào dùng. Các tag dùng chung layer nên tổng các thanh lớn hơn dung lượng thật trên đĩa.", c.images.len())];
    let top = c.images.iter().map(|i| i.size_bytes).max().unwrap_or(1).max(1) as f32;
    let rows = v_flex().children(c.images.iter().filter(|i| matches(filter, &[&i.tags.join(" "), &i.id])).take(40).map(|i| {
        let name = if i.tags.is_empty() { format!("<none> {}", i.id) } else { i.tags.join(", ") };
        let color = if i.in_use { p.accent } else { p.muted.opacity(0.5) };
        h_flex()
            .items_center()
            .gap_3()
            .py_1p5()
            .border_b_1()
            .border_color(p.line.opacity(0.5))
            .child(div().w(px(340.)).flex_none().overflow_hidden().whitespace_nowrap().text_color(if i.in_use { p.text } else { p.muted }).child(name))
            .child(div().flex_1().min_w_0().child(meter(i.size_bytes as f32 / top, color, p)))
            .child(div().w(px(80.)).flex_none().text_color(p.muted).child(format::bytes(i.size_bytes)))
    }));
    let unused_list: Vec<&ops_types::Image> = c.images.iter().filter(|i| !i.in_use).collect();
    let prune_card = prune_panel(&unused_list, reclaim, ui, p);
    v_flex()
        .gap_4()
        .child(verdict(tone, title, lines, p))
        .children(prune_card)
        .child(card("Image theo dung lượng", v_flex().gap_3().child(legend(vec![("Đang dùng".into(), p.accent), ("Không dùng".into(), p.muted.opacity(0.5))], p)).child(rows), p))
        .into_any_element()
}

/// The button that cleans unused images, and the confirmation that must come first.
fn prune_panel(unused: &[&ops_types::Image], reclaim: u64, ui: &Ui, p: Palette) -> Option<AnyElement> {
    let button = |id: &'static str, label: &str, act: Act| Button::new(id).label(label.to_string()).on_click(ui.act_box(act));
    if let Some((ok, text)) = ui.prune.message.as_ref().filter(|_| !ui.prune.confirming && !ui.prune.running) {
        let again = (!unused.is_empty()).then(|| h_flex().child(button("prune-ask", "Dọn tiếp", Act::AskPrune).outline()));
        return Some(card("Dọn image", v_flex().gap_3().child(div().text_color(if *ok { p.good } else { p.bad }).child(text.clone())).children(again), p));
    }
    if unused.is_empty() && !ui.prune.running {
        return None;
    }
    if ui.prune.running {
        return Some(card("Dọn image", div().text_color(p.muted).child("Đang dọn trên server… (có thể mất vài chục giây)"), p));
    }
    if !ui.prune.confirming {
        let hint = if ui.prune.has_token { format!("Xoá {} image không container nào dùng, giải phóng khoảng {}.", unused.len(), format::bytes(reclaim)) } else { "Cần token thao tác: nhập ở Cấu hình > Quyền thao tác.".to_string() };
        return Some(card(
            "Dọn image",
            v_flex().gap_3().child(div().text_color(p.muted).child(hint)).child(h_flex().child(button("prune-ask", "Dọn image không dùng", Act::AskPrune).primary().disabled(!ui.prune.has_token))),
            p,
        ));
    }
    let list = v_flex().gap_1().children(unused.iter().take(30).map(|i| {
        let name = if i.tags.is_empty() { format!("<none> {}", i.id) } else { i.tags.join(", ") };
        h_flex().gap_3().child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_xs().child(name)).child(div().w(px(80.)).text_xs().text_color(p.muted).child(format::bytes(i.size_bytes)))
    }));
    Some(card(
        "Xác nhận dọn image",
        v_flex()
            .gap_3()
            .child(div().text_color(p.warn).child("Không hoàn tác được. Sau khi xoá, các bản này không rollback nhanh được nữa (phải build lại). Image đang được container dùng không bị đụng tới."))
            .child(list)
            .child(h_flex().gap_2().child(button("prune-yes", "Xác nhận dọn", Act::ConfirmPrune).danger()).child(button("prune-no", "Huỷ", Act::CancelPrune).outline())),
        p,
    ))
}

// ---------- queues ----------

pub fn queues(data: &Data, p: Palette) -> AnyElement {
    let Some(q) = data.queues.as_ref() else { return empty("Chưa có dữ liệu hàng đợi.", p) };
    let stuck: u64 = q.queues.iter().filter(|x| x.dead_letter).map(|x| x.ready + x.unacknowledged).sum();
    let idle: Vec<&str> = q.queues.iter().filter(|x| !x.dead_letter && x.consumers == 0).map(|x| x.name.as_str()).collect();
    let main: Vec<_> = q.queues.iter().filter(|x| !x.dead_letter).collect();
    let (tone, title, lines) = if stuck > 0 {
        (Tone::Bad, format!("{stuck} tin kẹt trong hàng đợi lỗi"), vec!["Tin vào hàng .dead là tin đã bị từ chối nhiều lần, cần xem log của service xử lý.".to_string()])
    } else if !idle.is_empty() {
        (Tone::Warn, format!("{} hàng đợi chưa có consumer", idle.len()), vec![format!("Không ai xử lý: {}.", idle.join(", "))])
    } else {
        (Tone::Good, "Không có tin tồn đọng".to_string(), vec![format!("{} hàng đợi chính đều có consumer, các hàng đợi lỗi đều trống.", main.len())])
    };
    let rows = v_flex().children(main.iter().map(|x| {
        let dead = q.queues.iter().find(|d| d.dead_letter && d.name == format!("{}.dead", x.name));
        let dead_count = dead.map(|d| d.ready + d.unacknowledged).unwrap_or(0);
        let busy = x.ready + x.unacknowledged;
        h_flex()
            .items_center()
            .gap_3()
            .py_1p5()
            .border_b_1()
            .border_color(p.line.opacity(0.5))
            .child(dot(if x.consumers > 0 { p.good } else { p.warn }))
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(x.name.clone()))
            .child(div().w(px(150.)).flex_none().text_color(if busy > 0 { p.warn } else { p.muted }).child(if busy == 0 { "trống".to_string() } else { format!("{} chờ, {} đang xử lý", x.ready, x.unacknowledged) }))
            .child(div().w(px(90.)).flex_none().text_color(if x.consumers == 0 { p.warn } else { p.muted }).child(format!("{} consumer", x.consumers)))
            .child(div().w(px(110.)).flex_none().child(h_flex().child(tag(format!("lỗi: {dead_count}"), if dead_count > 0 { Tone::Bad } else { Tone::Muted }))))
    }));
    v_flex().gap_4().child(verdict(tone, title, lines, p)).child(card("Hàng đợi RabbitMQ", rows, p)).into_any_element()
}

// ---------- databases ----------

pub fn databases(data: &Data, p: Palette) -> AnyElement {
    let Some(d) = data.databases.as_ref() else { return empty("Chưa có dữ liệu database.", p) };
    let pct = format::percent(d.total_connections as u64, d.max_connections as u64);
    let t = if pct >= 80.0 { Tone::Bad } else if pct >= 60.0 { Tone::Warn } else { Tone::Good };
    let slow = d.slow_queries.len();
    let (tone, title) = if slow > 0 { (Tone::Warn, format!("{slow} truy vấn đang chạy quá 5 giây")) } else if t != Tone::Good { (t, "Kết nối database đang cao".to_string()) } else { (Tone::Good, "Database khoẻ".to_string()) };
    let lines = vec![format!("{} / {} kết nối, {} database.", d.total_connections, d.max_connections, d.databases.len())];
    let top = d.databases.iter().map(|x| x.size_bytes).max().unwrap_or(1).max(1) as f32;

    let connections = card(
        "Kết nối",
        v_flex()
            .gap_2()
            .child(meter(pct / 100.0, p.tone(t), p))
            .child(h_flex().items_center().justify_between().child(div().text_xs().text_color(p.muted).child(format!("{} trên {} kết nối", d.total_connections, d.max_connections))).child(spark(&series(data, |pt| pt.connections.map(|c| c as f32)), &[], p.accent, p.warn))),
        p,
    );
    let sizes = card(
        "Dung lượng từng database",
        v_flex().children(d.databases.iter().map(|x| {
            h_flex()
                .items_center()
                .gap_3()
                .py_1p5()
                .border_b_1()
                .border_color(p.line.opacity(0.5))
                .child(div().w(px(160.)).flex_none().child(x.name.clone()))
                .child(div().flex_1().min_w_0().child(meter(x.size_bytes as f32 / top, p.accent, p)))
                .child(div().w(px(80.)).flex_none().text_color(p.muted).child(format::bytes(x.size_bytes)))
                .child(div().w(px(100.)).flex_none().text_color(p.muted).child(format!("{} kết nối", x.connections)))
        })),
        p,
    );
    let slow_card = card(
        "Truy vấn chạy lâu (trên 5 giây)",
        if d.slow_queries.is_empty() {
            h_flex().items_center().gap_2().child(dot(p.good)).child(div().text_color(p.muted).child("Không có truy vấn nào chạy quá 5 giây.")).into_any_element()
        } else {
            v_flex()
                .children(d.slow_queries.iter().map(|q| {
                    row(vec![cell(q.database.clone(), 150.), cell(q.user.clone(), 130.), cell(q.statement_kind.clone(), 90.), cell(format!("{:.1} s", q.seconds), 80.), cell(q.state.clone(), 0.)], p)
                }))
                .into_any_element()
        },
        p,
    );
    v_flex().gap_4().child(verdict(tone, title, lines, p)).child(connections).child(sizes).child(slow_card).into_any_element()
}

// ---------- migrations ----------

pub fn migrations(data: &Data, p: Palette) -> AnyElement {
    let Some(m) = data.migrations.as_ref() else { return empty("Chưa có dữ liệu migration.", p) };
    let behind = m.databases.iter().filter(|x| matches!(x.state, MigrationState::Pending | MigrationState::Unreachable)).count();
    let latest = m.expected_latest.clone().unwrap_or_else(|| "-".into());
    let (tone, title) = if behind == 0 { (Tone::Good, "Mọi database đã áp đủ migration".to_string()) } else { (Tone::Bad, format!("{behind} database chưa khớp với code")) };
    let lines = vec![format!("Code có {} migration, mới nhất là {latest}.", m.expected_count)];
    let expected = (m.expected_count as f32).max(1.0);
    let rows = v_flex().children(m.databases.iter().map(|x| {
        let (t, label) = match x.state {
            MigrationState::UpToDate => (Tone::Good, "đã áp đủ"),
            MigrationState::Pending => (Tone::Warn, "còn thiếu"),
            MigrationState::Ahead => (Tone::Info, "đi trước code"),
            MigrationState::Unreachable => (Tone::Bad, "không đọc được"),
        };
        let note = match (&x.error, x.pending.is_empty()) {
            (Some(e), _) => Some(e.clone()),
            (None, false) => Some(format!("Thiếu: {}", x.pending.join(", "))),
            (None, true) if x.unknown_count > 0 => Some(format!("{} migration trong database mà code chưa biết", x.unknown_count)),
            _ => None,
        };
        v_flex().py_2().gap_1().border_b_1().border_color(p.line.opacity(0.5)).child(
            h_flex()
                .items_center()
                .gap_3()
                .child(div().w(px(170.)).flex_none().child(x.database.clone()))
                .child(div().flex_1().min_w_0().child(meter(x.applied_count as f32 / expected, p.tone(t), p)))
                .child(div().w(px(70.)).flex_none().text_color(p.muted).child(format!("{}/{}", x.applied_count, m.expected_count)))
                .child(div().w(px(140.)).flex_none().child(h_flex().child(tag(label, t)))),
        ).children(note.map(|n| div().text_xs().text_color(p.muted).child(n)))
    }));
    v_flex().gap_4().child(verdict(tone, title, lines, p)).child(card("Migration đã áp so với code", rows, p)).into_any_element()
}

// ---------- requests ----------

/// The plan's target for the public API: p95 under half a second.
const BUDGET_MS: f64 = 500.0;

pub fn requests(data: &Data, p: Palette) -> AnyElement {
    let Some(r) = data.requests.as_ref().filter(|r| !r.services.is_empty()) else {
        return v_flex()
            .child(verdict(Tone::Muted, "Chưa có số liệu request".into(), vec!["Collector cần chạy bản mới (đọc /api/metrics của các service) và thu thập vài chục giây. Các lần gọi kiểm tra sức khoẻ của chính Ops không được tính.".into()], p))
            .into_any_element();
    };
    let worst = r.services.iter().filter_map(|s| s.p95_ms).fold(0.0_f64, f64::max);
    let worst_errors = r.services.iter().map(|s| s.error_rate).fold(0.0_f64, f64::max);
    let total: u64 = r.services.iter().map(|s| s.requests).sum();
    let (tone, title) = if worst > BUDGET_MS || worst_errors >= 0.01 {
        (Tone::Bad, "Có service chậm hoặc đang trả lỗi".to_string())
    } else if worst > BUDGET_MS / 2.0 || worst_errors > 0.0 {
        (Tone::Warn, "Request ổn, nhưng có chỗ đáng để ý".to_string())
    } else {
        (Tone::Good, "Request nhanh và không có lỗi 5xx".to_string())
    };
    let lines = vec![format!("{} request trong {} phút gần nhất. p95 chậm nhất {:.0} ms, mục tiêu dưới {:.0} ms.", total, (r.window_seconds / 60).max(1), worst, BUDGET_MS)];

    let cards = r.services.iter().map(|s| {
        let p95 = s.p95_ms.unwrap_or(0.0);
        let tone_p95 = if p95 > BUDGET_MS { Tone::Bad } else if p95 > BUDGET_MS / 2.0 { Tone::Warn } else { Tone::Good };
        let errors_tone = if s.error_rate >= 0.01 { Tone::Bad } else if s.errors_5xx > 0 { Tone::Warn } else { Tone::Good };
        let trend = service_series(data, &s.name, |x| x.p95_ms.map(|v| v as f32));
        let body = if s.requests == 0 {
            div().text_color(p.muted).child("Chưa có request nào trong khoảng này.").into_any_element()
        } else {
            v_flex()
                .gap_3()
                .child(
                    v_flex()
                        .gap_1()
                        .child(h_flex().justify_between().child(div().text_xs().text_color(p.muted).child("p50 (một nửa số request nhanh hơn)")).child(div().child(format!("{:.0} ms", s.p50_ms.unwrap_or(0.0)))))
                        .child(meter((s.p50_ms.unwrap_or(0.0) / BUDGET_MS) as f32, p.accent, p)),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(h_flex().justify_between().child(div().text_xs().text_color(p.muted).child("p95 (chậm nhất trong 20 request)")).child(div().text_color(p.tone(tone_p95)).child(format!("{p95:.0} ms"))))
                        .child(meter((p95 / BUDGET_MS) as f32, p.tone(tone_p95), p)),
                )
                .child(
                    h_flex()
                        .justify_between()
                        .child(div().text_color(p.muted).child(format!("{:.2} request/giây", s.per_second)))
                        .child(div().text_color(p.tone(errors_tone)).child(format!("lỗi 5xx: {} ({:.1}%)", s.errors_5xx, s.error_rate * 100.0))),
                )
                .child(h_flex().items_center().gap_3().child(div().text_xs().text_color(p.muted).child("p95 trong 1 giờ (vạch vàng: deploy)")).child(div().flex_1().min_w_0().child(spark(&trend, &deploys(data, &s.name), p.accent, p.warn))))
                .children((!s.slow_routes.is_empty()).then(|| {
                    v_flex().gap_1().child(div().text_xs().text_color(p.muted).child("Route chậm nhất")).children(s.slow_routes.iter().take(3).map(|r| {
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_xs().child(format!("{} {}", r.method, r.route)))
                            .child(div().text_xs().text_color(p.muted).child(format!("{:.0} ms · {} lần", r.p95_ms, r.requests)))
                    }))
                }))
                .into_any_element()
        };
        card(&s.name, body, p)
    });
    v_flex().gap_4().child(verdict(tone, title, lines, p)).child(grid(400., cards.collect())).into_any_element()
}

// ---------- versions ----------

pub fn versions(data: &Data, p: Palette) -> AnyElement {
    let Some(c) = data.containers.as_ref() else { return empty("Chưa có dữ liệu container.", p) };
    let now = data.overview.as_ref().map(|o| o.generated_at).unwrap_or(0);
    let mut rows: Vec<&ops_types::Container> = c.containers.iter().filter(|x| x.state == "running" && x.tag.is_some()).collect();
    rows.sort_by(|a, b| a.service.cmp(&b.service));
    let latest = data.latest_commit.clone();
    let behind = latest.as_ref().map(|l| rows.iter().filter(|x| x.tag.as_ref() != Some(l)).count());
    let (tone, title, line) = match (&latest, behind) {
        (Some(l), Some(0)) => (Tone::Good, "Server đang chạy đúng commit mới nhất trên máy bạn".to_string(), format!("Commit {l}.")),
        (Some(l), Some(n)) => (Tone::Warn, format!("{n} container chưa ở commit {l} (mới nhất trên máy bạn)"), "Có thể do mới sửa trên máy mà chưa deploy, hoặc deploy một phần (chỉ một vài service).".to_string()),
        _ => (Tone::Muted, "Chưa so với commit trên máy bạn".to_string(), "Đặt biến môi trường OPS_REPO là đường dẫn thư mục repo rồi mở lại app để so sánh.".to_string()),
    };
    let list = v_flex().children(rows.iter().map(|x| {
        let odd = latest.as_ref().is_some_and(|l| x.tag.as_ref() != Some(l));
        row(
            vec![
                div().w(px(150.)).flex_none().child(x.service.clone().unwrap_or_else(|| x.name.clone())).into_any_element(),
                div().w(px(120.)).flex_none().text_xs().text_color(if odd { p.warn } else { p.muted }).child(x.tag.clone().unwrap_or_default()).into_any_element(),
                div().flex_1().text_xs().text_color(p.muted).child(match x.started_at { Some(at) => format!("chạy từ {}", format::ago(now.saturating_sub(at))), None => format!("tạo {}", format::ago(now.saturating_sub(x.created_at))) }).into_any_element(),
            ],
            p,
        )
    }));
    v_flex().gap_4().child(verdict(tone, title, vec![line], p)).child(card("Phiên bản từng container", list, p)).into_any_element()
}

// ---------- jobs and AI ----------

pub fn jobs(data: &Data, p: Palette) -> AnyElement {
    let Some(j) = data.jobs.as_ref() else { return empty("Chưa có dữ liệu (cần collector mới).", p) };
    let broken = j.jobs.iter().filter(|x| x.consecutive_failures >= 2).count();
    let (tone, title) = if broken == 0 { (Tone::Good, "Không job nào đang lỗi liên tiếp".to_string()) } else { (Tone::Bad, format!("{broken} job thất bại từ 2 lần liên tiếp")) };
    let tokens: u64 = j.ai.iter().map(|a| a.input + a.output + a.cache).sum();
    let note = "Số liệu tính từ lúc service khởi động lần cuối (mỗi lần deploy là đếm lại từ 0).".to_string();
    let job_card = card(
        "Job chạy theo lịch",
        if j.jobs.is_empty() {
            empty("Chưa có job nào báo số liệu.", p)
        } else {
            v_flex()
                .children(j.jobs.iter().map(|x| {
                    let total = (x.ok + x.failed).max(1);
                    let color = if x.consecutive_failures >= 2 { p.bad } else if x.consecutive_failures == 1 { p.warn } else { p.good };
                    row(
                        vec![
                            h_flex().w(px(260.)).flex_none().items_center().gap_2().child(dot(color)).child(div().overflow_hidden().whitespace_nowrap().child(format!("{} · {}", x.service, x.job))).into_any_element(),
                            div().flex_1().min_w_0().child(meter(x.ok as f32 / total as f32, p.good, p)).into_any_element(),
                            div().w(px(200.)).flex_none().text_xs().text_color(p.muted).child(format!("{} ok · {} lỗi · {} bỏ qua", x.ok, x.failed, x.skipped)).into_any_element(),
                        ],
                        p,
                    )
                }))
                .into_any_element()
        },
        p,
    );
    let ai_card = card(
        "Token AI đã dùng",
        if j.ai.is_empty() {
            empty("Chưa có lượt gọi AI nào kể từ lần khởi động, hoặc service chưa là bản mới.", p)
        } else {
            v_flex()
                .gap_1()
                .child(div().text_color(p.muted).child(format!("Tổng {} token", format::count(tokens))))
                .children(j.ai.iter().map(|a| {
                    row(
                        vec![
                            div().w(px(220.)).flex_none().child(format!("{} · {}", a.service, a.kind)).into_any_element(),
                            div().flex_1().text_xs().text_color(p.muted).child(format!("vào {} · ra {} · cache {}", format::count(a.input), format::count(a.output), format::count(a.cache))).into_any_element(),
                        ],
                        p,
                    )
                }))
                .child(div().text_xs().text_color(p.muted).child("Tổng theo tháng của từng workspace nằm trong CMS (hạn mức hàng tháng), không ở đây."))
                .into_any_element()
        },
        p,
    );
    v_flex().gap_4().child(verdict(tone, title, vec![note], p)).child(job_card).child(ai_card).into_any_element()
}

// ---------- events ----------

pub fn events(data: &Data, p: Palette, filter: &str) -> AnyElement {
    let Some(list) = data.events.as_ref().filter(|e| !e.events.is_empty()) else {
        return empty("Chưa có sự kiện nào. Danh sách chỉ giữ trong bộ nhớ collector, nên trống sau khi collector khởi động lại.", p);
    };
    let now = data.overview.as_ref().map(|o| o.generated_at).unwrap_or(list.generated_at);
    let color = |tone: &str| match tone {
        "good" => p.good,
        "bad" => p.bad,
        "warn" => p.warn,
        _ => p.accent,
    };
    let label = |kind: &str| match kind {
        "deploy" => "Deploy",
        "restart" => "Khởi động lại",
        "stopped" => "Dừng",
        "oom" => "Hết RAM",
        "service_down" => "Service sập",
        "service_up" => "Service lại",
        "alert" => "Cảnh báo",
        "resolved" => "Hết cảnh báo",
        "action" => "Thao tác",
        _ => "Ops",
    };
    card(
        "Chuyện gì đã xảy ra (mới nhất trước)",
        v_flex().children(list.events.iter().filter(|e| matches(filter, &[&e.message, &e.subject, &e.kind])).take(100).map(|e| {
            row(
                vec![
                    div().w(px(110.)).flex_none().text_xs().text_color(p.muted).child(format::ago(now.saturating_sub(e.at))).into_any_element(),
                    h_flex().w(px(130.)).flex_none().items_center().gap_2().child(dot(color(&e.tone))).child(div().text_xs().child(label(&e.kind))).into_any_element(),
                    div().flex_1().min_w_0().child(e.message.clone()).into_any_element(),
                ],
                p,
            )
        })),
        p,
    )
}

#[cfg(test)]
mod filter_tests {
    use super::matches;

    #[test]
    fn search_ignores_case_and_matches_any_field() {
        assert!(matches("", &["x"]));
        assert!(matches("  API ", &["shop-api-1", "img"]));
        assert!(matches("redis", &["a", "Redis 7"]));
        assert!(!matches("zzz", &["a", "b"]));
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    use gpui_kit::{Context, IntoElement, Render, TestAppContext, Window};

    struct Harness {
        width: f32,
        in_app_shell: bool,
    }

    impl Render for Harness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let tiles = (0..5).map(|i| div().h(px(40.)).debug_selector(move || format!("tile-{i}")).into_any_element()).collect();
            if self.in_app_shell {
                // The same nesting as `OpsApp::render`: sidebar column, page card, scrolling content, page column.
                let page = v_flex().gap_4().child(grid(190., tiles));
                v_flex().w(px(self.width)).h(px(700.)).child(div().h(px(40.)).flex_none()).child(
                    h_flex().flex_1().min_h_0().child(div().w(px(248.)).flex_none().h_full()).child(
                        div().flex_1().min_w_0().h_full().pr_2().pb_2().child(
                            v_flex().size_full().overflow_hidden().rounded_xl().border_1().child(div().h(px(48.)).flex_none()).child(div().id("content").flex_1().min_h_0().overflow_y_scroll().p_4().child(page)),
                        ),
                    ),
                )
                .into_any_element()
            } else {
                div().w(px(self.width)).child(grid(190., tiles)).into_any_element()
            }
        }
    }

    fn bounds_at(cx: &mut TestAppContext, width: f32, in_app_shell: bool) -> Vec<gpui_kit::Bounds<gpui_kit::Pixels>> {
        cx.update(gpui_kit::component::init);
        let (_, cx) = cx.add_window_view(|_, _| Harness { width, in_app_shell });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        ["tile-0", "tile-1", "tile-2", "tile-3", "tile-4"].into_iter().map(|name| cx.debug_bounds(name).expect("tile is drawn")).collect()
    }

    #[gpui_kit::test]
    fn five_tiles_share_one_row_when_there_is_room(cx: &mut TestAppContext) {
        let b = bounds_at(cx, 1300., false);
        assert!(b.iter().all(|t| t.top() == b[0].top()), "one row: {b:?}");
        assert!(b[4].right() <= px(1300.));
    }

    #[gpui_kit::test]
    fn inside_the_app_shell_a_1100_px_window_wraps_the_fifth_tile(cx: &mut TestAppContext) {
        let b = bounds_at(cx, 1100., true);
        // The page area is 1100 - 248 (sidebar) - 8 - 32 (padding) = about 812 px: four tiles of 190 fit, five do not.
        assert!(b.iter().all(|t| t.right() <= px(1100. - 8.)), "nothing past the page card: {b:?}");
        assert!(b[4].top() > b[0].top(), "the fifth tile wrapped: {b:?}");
    }

    #[gpui_kit::test]
    fn tiles_wrap_instead_of_overflowing_a_narrow_window(cx: &mut TestAppContext) {
        let b = bounds_at(cx, 700., false);
        assert!(b.iter().all(|t| t.right() <= px(700.) + px(0.5)), "nothing past the edge: {b:?}");
        assert!(b[4].top() > b[0].top(), "the last tile moved to another row: {b:?}");
        assert!(b.iter().all(|t| t.size.width >= px(190.)), "no tile is squeezed below its minimum: {b:?}");
    }
}
