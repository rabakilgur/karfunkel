//! The icon that flashes on the left or right when the user jumps back or forwards.

use std::time::{Duration, Instant};

use gpui::{Context, Render, SharedString, TextAlign, Window, canvas, point, prelude::*, px, white};

use super::pulse::{APPEARED, DURATION, FADES, RADIUS, flash};
use crate::widgets::arrows;

/// How far the arrows move while they appear.
const SLIDE: f32 = 0.35;
/// How far the arrows move up for the label, as a part of `RADIUS`.
const RAISED: f32 = 0.22;

#[derive(Default)]
pub struct Jump {
    forwards: bool,
    /// How far the jump goes, below the arrows.
    label: SharedString,
    /// When the icon started to appear. `None` while there is none.
    start: Option<Instant>,
    /// Whether the key is still down. The icon stays for as long.
    held: bool,
}

impl Jump {
    /// Shows the icon until its time is over, and with `held` at least until `release`.
    pub fn show(&mut self, forwards: bool, label: String, held: bool, cx: &mut Context<Self>) {
        if cx.reduce_motion() {
            return;
        }
        // Pressed again, the icon grows anew without disappearing first.
        let progress = self.progress().filter(|_| forwards == self.forwards);
        let opacity = progress.map_or(0., |progress| ((1. - progress) / (1. - FADES)).min(1.));
        *self = Self { forwards, label: label.into(), start: started(APPEARED * opacity), held };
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
        let (forwards, label, progress) = (self.forwards, self.label.clone(), progress.min(limit));
        canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                let inset = (bounds.size.width * 0.15).max(px(RADIUS + 20.));
                let x = if forwards { bounds.right() - inset } else { bounds.left() + inset };
                let shift = -SLIDE * (1. - progress).powi(3);
                let center = point(x, bounds.center().y);
                let raised = if label.is_empty() { 0. } else { RAISED };
                let opacity =
                    flash(center, progress, |place| arrows(forwards, shift, |x, y| place(x, y - raised)), window);

                let mut run = window.text_style().to_run(label.len());
                run.color = white().opacity(opacity);
                let line = window.text_system().shape_line(label, px(14.), &[run], None);
                let start = center + point(line.width() / -2., px(RADIUS * 0.2));
                if let Err(error) = line.paint(start, px(20.), TextAlign::Left, None, window, cx) {
                    log::warn!("jump: {error:#}");
                }
            },
        )
        .absolute()
        .inset_0()
    }
}
