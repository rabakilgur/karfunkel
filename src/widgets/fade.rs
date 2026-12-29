use std::time::{Duration, Instant};

use gpui::{App, Window};

/// A value that takes a set time to reach its target and costs nothing once it is there.
pub struct Fade {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
}

impl Fade {
    pub fn new(value: f32) -> Self {
        Self { from: value, to: value, start: Instant::now(), duration: Duration::ZERO }
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    /// Heads for another target from wherever the value is now.
    pub fn animate_to(&mut self, target: f32, duration: Duration) {
        if target != self.to {
            *self = Self { from: self.at(Instant::now()), to: target, start: Instant::now(), duration };
        }
    }

    /// The value to draw with. Keeps the view redrawing until the target is reached.
    pub fn value(&mut self, window: &Window, cx: &App) -> f32 {
        if cx.reduce_motion() {
            self.from = self.to;
        }
        let value = self.at(Instant::now());
        if value != self.to {
            window.request_animation_frame();
        }
        value
    }

    /// Whether the target is reached.
    pub fn settled(&self) -> bool {
        self.at(Instant::now()) == self.to
    }

    fn at(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.start);
        if elapsed >= self.duration || self.from == self.to {
            return self.to;
        }
        let progress = elapsed.as_secs_f32() / self.duration.as_secs_f32();
        // Fast at first, then settling.
        self.from + (self.to - self.from) * (1. - (1. - progress).powi(3))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaches_the_target_and_turns_round_smoothly() {
        let mut fade = Fade::new(0.);
        let second = Duration::from_secs(1);
        fade.animate_to(1., second);
        let start = fade.start;
        assert_eq!(fade.at(start), 0.);
        let half = fade.at(start + second / 2);
        assert!(half > 0.5 && half < 1.);
        assert_eq!(fade.at(start + second), 1.);
        // Setting the same target again must not restart it.
        fade.animate_to(1., second);
        assert_eq!(fade.start, start);
        fade.animate_to(0., second);
        assert!(fade.from < 0.1 && fade.to == 0.);
    }
}
