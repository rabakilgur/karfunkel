//! The icon that flashes on the left or right when the user jumps back or forwards.

use std::time::{Duration, Instant};

use gpui::{Context, FontWeight, Render, TextAlign, Window, canvas, point, prelude::*, px, white};

use super::pulse::{APPEARED, DURATION, FADES, RADIUS, flash};
use crate::{
    language::number,
    player::state::Step,
    widgets::{arrows, round_arrow},
};

/// How far the arrows move while they appear.
const SLIDE: f32 = 0.35;
/// How long the round arrow turns.
const TURN: Duration = Duration::from_millis(400);
/// The size of the label and how wide it may get, as parts of the disc's radius.
const TEXT: f32 = 0.46;
const TEXT_WIDTH: f32 = 1.05;
/// Jumps that follow each other within this time are added up.
const SERIES: Duration = Duration::from_secs(1);

/// Jumps in one direction that follow each other quickly.
#[derive(Default)]
struct Series {
    step: Step,
    /// How far they went before the last key.
    before: f64,
    /// How often that key has jumped, and how often it can until the file starts or ends.
    jumps: f64,
    most: f64,
}

impl Series {
    /// Adds a key, or starts a new series with it.
    fn press(&mut self, step: Step, room: f64, goes_on: bool) {
        let goes_on = goes_on && step.unit == self.step.unit && step.amount * self.step.amount > 0.;
        let (before, least) = if goes_on { (self.distance(), 0.) } else { (0., 1.) };
        *self = Self { step, before, jumps: 1., most: (room / step.amount.abs()).ceil().max(least) };
    }

    fn distance(&self) -> f64 {
        self.before + self.step.amount * self.jumps.min(self.most)
    }

    /// The text inside the round arrow. Without it there are the two straight ones.
    fn label(&self) -> String {
        let unit = self.step.unit;
        let distance = (self.distance() * 100.).round() / 100.;
        if unit.is_empty() { String::new() } else { number(format!("{distance:+}{unit}")).replace('-', "−") }
    }
}

/// How often mpv has repeated a key that is held for some seconds: once after `delay`, and from then on at `rate` per second.
fn repeats(seconds: f64, (delay, rate): (f64, f64)) -> f64 {
    if rate > 0. && seconds >= delay { 1. + ((seconds - delay) * rate).floor() } else { 0. }
}

#[derive(Default)]
pub struct Jump {
    series: Series,
    /// When the last key was pressed or let go.
    last: Option<Instant>,
    /// When the round arrow started to turn, and how many turns it had to go.
    turn: Option<(Instant, f32)>,
    /// When the icon started to appear. `None` while there is none.
    start: Option<Instant>,
    /// The delay and rate at which mpv repeats the key while it is down. The icon stays for as long.
    repeat: Option<(f64, f64)>,
}

impl Jump {
    /// Shows the icon until its time is over, and with `repeat` at least until `release`. `room` is how far such jumps can go.
    pub fn show(&mut self, step: Step, room: f64, repeat: Option<(f64, f64)>, cx: &mut Context<Self>) {
        if cx.reduce_motion() {
            return;
        }
        // Pressed again, the icon grows anew without disappearing first.
        let same_side = step.amount * self.series.step.amount > 0.;
        let progress = self.progress().filter(|progress| *progress < 1. && same_side);
        let opacity = progress.map_or(0., |progress| ((1. - progress) / (1. - FADES)).min(1.));
        // It goes on from where it is, so that every jump of a quick series gives it another push.
        let now = Instant::now();
        self.turn = Some((now, 1. + progress.map_or(0., |_| self.turns_left())));
        self.start = started(APPEARED * opacity);
        self.count();
        self.series.press(step, room, self.last.is_some_and(|last| now - last < SERIES));
        (self.last, self.repeat) = (Some(now), repeat);
        cx.notify();
    }

    /// Says that the key is no longer held.
    pub fn release(&mut self, cx: &mut Context<Self>) {
        self.count();
        if self.repeat.take().is_some() {
            self.start = self.progress().and_then(|progress| started(progress.min(FADES)));
            self.last = Some(Instant::now());
            cx.notify();
        }
    }

    /// Counts what mpv has repeated so far.
    fn count(&mut self) {
        if let (Some(repeat), Some(pressed)) = (self.repeat, self.last) {
            self.series.jumps = 1. + repeats(pressed.elapsed().as_secs_f64(), repeat);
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
        self.count();
        let held = self.repeat.is_some();
        let limit = if held { FADES } else { 1. };
        let progress = self.progress().unwrap_or(1.);
        let turns = self.turns_left();
        if progress < limit || held && (turns > 0. || self.series.jumps < self.series.most) {
            window.request_animation_frame();
        } else if !held {
            self.start = None;
        }
        let (forwards, label, progress) = (self.series.step.amount > 0., self.series.label(), progress.min(limit));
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
                let shape = |size| window.text_system().shape_line(label.clone().into(), size, &[run.clone()], None);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_jumps_add_up() {
        let mut series = Series::default();
        let mut press = |amount, unit, room, goes_on| {
            series.press(Step { amount, unit }, room, goes_on);
            series.label()
        };
        assert_eq!(press(5., "s", 100., false), "+5s");
        assert_eq!(press(5., "s", 95., true), "+10s");
        assert_eq!(press(60., "s", 90., true), "+70s");
        assert_eq!(press(5., "s", 30., false), "+5s", "too late");
        assert_eq!(press(-5., "s", 7., true), "−5s", "the other way");
        assert_eq!(press(-5., "s", 2., true), "−10s");
        assert_eq!(press(-5., "s", -0.1, true), "−10s", "at the start already");
        assert_eq!(press(-10., "%", 50., true), "−10%", "another unit");
        assert_eq!(press(-1., "", 50., true), "");
        assert_eq!(press(0.1, "s", 50., true), "+0.1s");
        assert_eq!(press(0.2, "s", 50., true), "+0.3s");
        assert_eq!(press(5., "s", -0.1, false), "+5s", "the first one always shows");
    }

    #[test]
    fn held_keys_add_up() {
        let repeat = (0.2, 40.);
        assert_eq!([0., 0.19, 0.2, 0.22, 0.23, 1.21].map(|time| repeats(time, repeat)), [0., 0., 1., 1., 2., 41.]);
        assert_eq!(repeats(9., (0.2, 0.)), 0.);
        let mut series = Series::default();
        series.press(Step { amount: -5., unit: "s" }, 12., false);
        series.jumps = 9.;
        assert_eq!(series.label(), "−15s", "no further than to the start");
    }
}
