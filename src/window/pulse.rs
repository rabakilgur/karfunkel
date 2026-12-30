//! The icon that flashes in the middle of the window when playback pauses or goes on.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, App, Context, Entity, PathBuilder, Pixels, Point, Render, Task, Window, black,
    canvas, div, point, prelude::*, px, white,
};

use crate::{
    player::{Player, state::State},
    widgets::play_pause,
};

pub(super) const DURATION: Duration = Duration::from_millis(600);
/// Playback only counts as going on after this time. mpv also plays for a moment to step to the next frame, and the app lets it play right before it opens another file.
const SETTLE: Duration = Duration::from_millis(80);
/// The parts of `DURATION` after which the icon is fully there, and after which it fades.
pub(super) const APPEARED: f32 = 0.2;
pub(super) const FADES: f32 = 0.5;
/// The size of the disc behind the icon at the end.
pub(super) const RADIUS: f32 = 38.;

pub struct Pulse {
    /// What mpv says, and what was shown last.
    paused: bool,
    shown: bool,
    /// Whether the next change comes from the user and needs no time to settle.
    expected: bool,
    /// Whether the key for the next frame is held, and whether its frames still play. That can go on for longer than `SETTLE`.
    step_held: bool,
    stepping: bool,
    /// Whether changes show no icon until playback goes on.
    pub quiet: bool,
    /// Every pulse needs an id of its own to start from the beginning.
    count: usize,
    wait: Option<Task<()>>,
}

impl Pulse {
    pub fn new(player: &Player, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            cx.observe(player.entity(), Self::follow).detach();
            Self {
                paused: false,
                shown: false,
                expected: false,
                step_held: false,
                stepping: false,
                quiet: false,
                count: 0,
                wait: None,
            }
        })
    }

    /// Whether something plays, without the moments that do not count.
    pub fn playing(&self) -> bool {
        !self.shown
    }

    /// Says that the user has just paused playback or let it go on.
    pub fn expect(&mut self) {
        self.expected = true;
        self.stepping = false;
    }

    /// Says that the user holds the key for the next frame, or has let go of it.
    pub fn step(&mut self, held: bool) {
        self.step_held = held;
        self.stepping = held || self.stepping && !self.paused;
    }

    fn follow(&mut self, state: Entity<State>, cx: &mut Context<Self>) {
        let state = state.read(cx);
        let paused = state.paused;
        // Another file starts playing by itself.
        if !state.started || state.idle {
            (self.paused, self.shown, self.wait, self.quiet) = (paused, paused, None, false);
        }
        if paused == self.paused {
            return;
        }
        self.paused = paused;
        if self.stepping && !paused {
            return;
        }
        self.stepping &= self.step_held;
        let at_once = std::mem::take(&mut self.expected) || paused;
        self.wait = Some(cx.spawn(async move |pulse, cx| {
            if !at_once {
                cx.background_executor().timer(SETTLE).await;
            }
            let _ = pulse.update(cx, |pulse, cx| {
                if std::mem::replace(&mut pulse.shown, paused) != paused {
                    pulse.count += usize::from(!pulse.quiet);
                    pulse.quiet &= paused;
                    cx.notify();
                }
            });
        }));
    }
}

impl Render for Pulse {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pause = if self.shown { 1. } else { 0. };
        div().absolute().inset_0().when(self.count > 0, |place| {
            place.child(div().size_full().with_animation(
                ("pulse", self.count),
                Animation::new(DURATION),
                move |place, progress| {
                    place.child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, (), window, _| {
                                flash(bounds.center(), progress, |place| play_pause(pause, place), window);
                            },
                        )
                        .size_full(),
                    )
                },
            ))
        })
    }
}

/// Paints an icon on its disc. It appears quickly, stays for a moment and fades, and grows all the while, slower and slower. Returns its opacity and the radius of the disc. `icon` gets what turns its coordinates into places in the window.
pub(super) fn flash(
    center: Point<Pixels>,
    progress: f32,
    icon: impl FnOnce(&dyn Fn(f32, f32) -> Point<Pixels>) -> PathBuilder,
    window: &mut Window,
) -> (f32, f32) {
    let opacity = (progress / APPEARED).min((1. - progress) / (1. - FADES)).clamp(0., 1.);
    let radius = RADIUS * (1. - 0.4 * (1. - progress).powi(3));
    if opacity == 0. {
        return (opacity, radius);
    }
    let place = |x: f32, y: f32| center + point(px(x * radius), px(y * radius));

    let mut disc = PathBuilder::fill();
    disc.move_to(place(-1., 0.));
    for end in [1., -1.] {
        disc.arc_to(point(px(radius), px(radius)), px(0.), false, true, place(end, 0.));
    }
    for (shape, color) in [(disc, black().opacity(0.6)), (icon(&place), white())] {
        match shape.build() {
            Ok(path) => window.paint_path(path, color.opacity(opacity)),
            Err(error) => log::warn!("pulse: {error:#}"),
        }
    }
    (opacity, radius)
}
