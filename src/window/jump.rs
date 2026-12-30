//! The icon that flashes on the left or right when the user jumps back or forwards.

use std::time::{Duration, Instant};

use gpui::{Context, FontWeight, Render, SharedString, TextAlign, Window, canvas, point, prelude::*, px, white};

use super::pulse::{APPEARED, DURATION, FADES, RADIUS, flash};
use crate::widgets::{arrows, round_arrow};

/// How far the arrows move while they appear.
const SLIDE: f32 = 0.35;
/// How long the round arrow turns.
const TURN: Duration = Duration::from_millis(400);
/// The size of the label and how wide it may get, as parts of the disc's radius.
const TEXT: f32 = 0.46;
const TEXT_WIDTH: f32 = 1.05;

#[derive(Default)]
pub struct Jump {
    forwards: bool,
    /// How far the jump goes, inside the round arrow. Without it there are the two straight ones.
    label: SharedString,
    /// When the round arrow started to turn, and how many turns it had to go.
    turn: Option<(Instant, f32)>,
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
        let progress = self.progress().filter(|progress| *progress < 1. && forwards == self.forwards);
        let opacity = progress.map_or(0., |progress| ((1. - progress) / (1. - FADES)).min(1.));
        // It goes on from where it is, so that every jump of a quick series gives it another push.
        let turn = Some((Instant::now(), 1. + progress.map_or(0., |_| self.turns_left())));
        *self = Self { forwards, label: label.into(), turn, start: started(APPEARED * opacity), held };
        cx.notify();
    }

    /// Says that the key is no longer held.
    pub fn release(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.held) {
            self.start = self.progress().and_then(|progress| started(progress.min(FADES)));
            cx.notify();
        }
    }

    /// How many turns the round arrow still has to go, slower and slower.
    fn turns_left(&self) -> f32 {
        self.turn.map_or(0., |(start, turns)| {
            turns * (1. - start.elapsed().as_secs_f32() / TURN.as_secs_f32()).max(0.).powi(3)
        })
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
        let turns = self.turns_left();
        if progress < limit || self.held && turns > 0. {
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
                let center = point(x, bounds.center().y);
                if label.is_empty() {
                    let shift = -SLIDE * (1. - progress).powi(3);
                    flash(center, progress, |place| arrows(forwards, shift, place), window);
                    return;
                }
                let (opacity, radius) = flash(center, progress, |place| round_arrow(forwards, turns, place), window);

                let mut run = window.text_style().to_run(label.len());
                run.font.weight = FontWeight::SEMIBOLD;
                run.color = white().opacity(opacity);
                let shape = |size| window.text_system().shape_line(label.clone(), size, &[run.clone()], None);
                let mut size = px(TEXT * radius);
                let mut line = shape(size);
                let widest = px(TEXT_WIDTH * radius);
                if line.width() > widest {
                    size *= widest / line.width();
                    line = shape(size);
                }
                // Digits sit a little below the middle of a line.
                let start = center - point(line.width() / 2., size * 0.56);
                if let Err(error) = line.paint(start, size, TextAlign::Left, None, window, cx) {
                    log::warn!("jump: {error:#}");
                }
            },
        )
        .absolute()
        .inset_0()
    }
}
