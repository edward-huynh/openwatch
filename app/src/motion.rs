//! Small animations driven by the clock: a number that glides from one value to another. The window asks for another
//! frame while one is running (see `OpsApp::render`), so nothing moves when nothing changes.

use std::time::{Duration, Instant};

/// Starts fast and settles gently (ease-out quint).
pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(5)
}

#[derive(Clone, Copy)]
pub struct Tween {
    started: Instant,
    from: f32,
    to: f32,
    duration: Duration,
}

impl Tween {
    /// A value that is already where it should be.
    pub fn at(value: f32) -> Self {
        Self { started: Instant::now() - Duration::from_secs(60), from: value, to: value, duration: Duration::from_millis(1) }
    }

    /// Glides from wherever the value is now (also while another glide is half way) to `to`.
    pub fn go(&mut self, to: f32, millis: u64) {
        *self = Self { started: Instant::now(), from: self.value(), to, duration: Duration::from_millis(millis) };
    }

    /// Glides from `from` to `to`, whatever the value was before.
    pub fn restart(&mut self, from: f32, to: f32, millis: u64) {
        *self = Self { started: Instant::now(), from, to, duration: Duration::from_millis(millis) };
    }

    pub fn value(&self) -> f32 {
        let t = self.started.elapsed().as_secs_f32() / self.duration.as_secs_f32().max(0.001);
        self.from + (self.to - self.from) * ease_out(t)
    }

    pub fn running(&self) -> bool {
        self.started.elapsed() < self.duration
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_runs_from_zero_to_one_and_front_loads_the_movement() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        assert!(ease_out(0.25) > 0.5, "most of the way in the first quarter");
        assert_eq!(ease_out(2.0), 1.0);
    }

    #[test]
    fn a_resting_value_stays_and_a_glide_ends_on_target() {
        let mut t = Tween::at(248.0);
        assert!(!t.running());
        assert_eq!(t.value(), 248.0);
        t.go(56.0, 1);
        std::thread::sleep(Duration::from_millis(5));
        assert!(!t.running());
        assert!((t.value() - 56.0).abs() < 0.01);
    }

    #[test]
    fn interrupting_a_glide_continues_from_where_it_is() {
        let mut t = Tween::at(0.0);
        t.restart(0.0, 100.0, 10_000);
        let now = t.value();
        t.go(0.0, 10_000);
        assert!((t.value() - now).abs() < 5.0, "no jump when the direction changes");
    }
}
