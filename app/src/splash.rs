//! The first screen: the app mark and a line of status, shown until the first answer from the collector (or the setup
//! screen when nothing is configured). It never holds the app for long: see `Splash::done`.

use crate::view::Palette;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{div, hsla, px, AnyElement, FontWeight, Hsla};
use std::time::{Duration, Instant};

/// Long enough to be seen, not long enough to be in the way.
const SHOW_AT_LEAST: Duration = Duration::from_millis(900);
/// If the collector has not answered by then, the app opens anyway and shows the error itself.
const SHOW_AT_MOST: Duration = Duration::from_secs(8);

pub struct Splash {
    started: Instant,
    finished: bool,
}

impl Splash {
    pub fn new() -> Self {
        Self { started: Instant::now(), finished: false }
    }

    /// `answered`: the collector replied (data or an error) or nothing is configured, so there is nothing to wait for.
    pub fn done(&mut self, answered: bool) -> bool {
        if !self.finished {
            let age = self.started.elapsed();
            self.finished = (answered && age >= SHOW_AT_LEAST) || age >= SHOW_AT_MOST;
        }
        self.finished
    }
}

/// The brand mark: a dark tile, a light ring and a green status dot (the same shapes as `assets/icon.svg`).
fn mark(size: f32) -> AnyElement {
    let unit = size / 64.0;
    let tile: Hsla = hsla(60.0 / 360.0, 0.14, 0.07, 1.0);
    let ring: Hsla = hsla(45.0 / 360.0, 0.14, 0.92, 1.0);
    let dot: Hsla = hsla(142.0 / 360.0, 0.55, 0.49, 1.0);
    let ring_box = 2.0 * (21.0 + 4.0) * unit;
    let dot_box = 16.0 * unit;
    div()
        .relative()
        .size(px(size))
        .flex_none()
        .rounded(px(14.0 * unit))
        .bg(tile)
        .debug_selector(|| "splash-mark".to_string())
        .child(div().absolute().top(px(32.0 * unit - ring_box / 2.0)).left(px(32.0 * unit - ring_box / 2.0)).size(px(ring_box)).rounded_full().border(px(8.0 * unit)).border_color(ring))
        .child(div().absolute().top(px(17.15 * unit - dot_box / 2.0)).left(px(46.85 * unit - dot_box / 2.0)).size(px(dot_box)).rounded_full().bg(dot))
        .into_any_element()
}

pub fn view(p: Palette, status: &str) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_4()
        .bg(p.page)
        .text_color(p.text)
        .child(mark(88.0))
        .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child("OpenWatch"))
        .child(h_flex().items_center().gap_2().child(div().size(px(6.)).rounded_full().bg(p.accent)).child(div().text_sm().text_color(p.muted).child(status.to_string())))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Harness;

    impl gpui_kit::Render for Harness {
        fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
            div().w(px(900.)).h(px(600.)).child(view(Palette::cms(true), "Đang kết nối với collector…"))
        }
    }

    #[gpui_kit::test]
    fn the_mark_sits_in_the_middle_of_the_window(cx: &mut gpui_kit::TestAppContext) {
        cx.update(gpui_kit::component::init);
        let (_, cx) = cx.add_window_view(|_, _| Harness);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let b = cx.debug_bounds("splash-mark").expect("mark is drawn");
        assert!((b.center().x - px(450.)).abs() < px(1.), "centred horizontally: {b:?}");
        assert!(b.center().y < px(300.) && b.center().y > px(150.), "a little above the middle, with the name under it: {b:?}");
    }

    #[test]
    fn waits_for_an_answer_but_never_forever() {
        let mut s = Splash::new();
        assert!(!s.done(true), "an answer is not enough before the minimum time");
        s.started -= Duration::from_secs(1);
        assert!(!Splash::new().done(false));
        assert!(s.done(true));
        let mut slow = Splash::new();
        slow.started -= Duration::from_secs(9);
        assert!(slow.done(false), "no answer after 8 s: open anyway");
    }
}
