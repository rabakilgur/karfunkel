//! The icon that flashes on the left or right when the user jumps back or forwards.

use std::time::{Duration, Instant};

use gpui::{Context, Render, Window, canvas, point, prelude::*, px};

use super::pulse::{APPEARED, DURATION, FADES, RADIUS, flash};
use crate::widgets::arrows;

/// How far the arrows move while they appear.
const SLIDE: f32 = 0.35;

#[derive(Default)]
pub struct Jump {
    forwards: bool,
    /// When the icon started to appear. `None` while there is none.
    start: Option<Instant>,
    /// Whether the key is still down. The icon stays for as long.
    held: bool,
}

impl Jump {
    /// Shows the icon until its time is over, and with `held` at least until `release`.
    pub fn show(&mut self, forwards: bool, held: bool, cx: &mut Context<Self>) {
        if cx.reduce_motion() {
            return;
        }
        // Pressed again, the icon grows anew without disappearing first.
        let progress = self.progress().filter(|_| forwards == self.forwards);
        let opacity = progress.map_or(0., |progress| ((1. - progress) / (1. - FADES)).min(1.));
        *self = Self { forwards, start: started(APPEARED * opacity), held };
        cx.notify();
    }

    /// Says that the key is no longer held.
    pub fn release(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.held) {
            self.start = self.progress().and_then(|progress| started(progress.min(FADES)));
            cx.notify();
        }
    }

    /// How much of `DURATION` is over.
    fn progress(&self) -> Option<f32> {
        self.start.map(|start| start.elapsed().as_secs_f32() / DURATION.as_secs_f32())
    }
}

/// The start of an icon that has got as far as `progress` by now.
fn started(progress: f32) -> Option<Instant> {
    Instant::now().checked_sub(Duration::from_secs_f32(DURATION.as_secs_f32() * progress))
}

impl Render for Jump {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let limit = if self.held { FADES } else { 1. };
        let progress = self.progress().unwrap_or(1.);
        if progress < limit {
            window.request_animation_frame();
        } else if !self.held {
            self.start = None;
        }
        let (forwards, progress) = (self.forwards, progress.min(limit));
        canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                let inset = (bounds.size.width * 0.15).max(px(RADIUS + 20.));
                let x = if forwards { bounds.right() - inset } else { bounds.left() + inset };
                let shift = -SLIDE * (1. - progress).powi(3);
                flash(point(x, bounds.center().y), progress, |place| arrows(forwards, shift, place), window);
            },
        )
        .absolute()
        .inset_0()
    }
}
