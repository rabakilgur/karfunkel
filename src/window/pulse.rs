//! The icon that flashes in the middle of the window when playback pauses or goes on.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, App, Bounds, Context, Entity, PathBuilder, Pixels, Point, Render, Task, Window,
    black, canvas, div, point, prelude::*, px, white,
};

use crate::player::{Player, state::State};

const DURATION: Duration = Duration::from_millis(600);
/// Playback only counts as going on after this time. mpv also plays for a moment to step to the next frame, and the app lets it play right before it opens another file.
const SETTLE: Duration = Duration::from_millis(80);
/// The size of the disc behind the icon at the end.
const RADIUS: f32 = 38.;

// The icons' corners, counted in radii of the disc from its centre. They are drawn as paths because text and boxes only grow by whole pixels.
const PLAY: &[&[(f32, f32)]] = &[&[(-0.27, -0.43), (0.49, 0.), (-0.27, 0.43)]];
const PAUSE: &[&[(f32, f32)]] = &[
    &[(-0.33, -0.38), (-0.1, -0.38), (-0.1, 0.38), (-0.33, 0.38)],
    &[(0.1, -0.38), (0.33, -0.38), (0.33, 0.38), (0.1, 0.38)],
];
const CORNER: f32 = 0.06;

pub struct Pulse {
    /// What mpv says, and what was shown last.
    paused: bool,
    shown: bool,
    /// Every pulse needs an id of its own to start from the beginning.
    count: usize,
    wait: Option<Task<()>>,
}

impl Pulse {
    pub fn new(player: &Player, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            cx.observe(player.entity(), Self::follow).detach();
            Self { paused: false, shown: false, count: 0, wait: None }
        })
    }

    fn follow(&mut self, state: Entity<State>, cx: &mut Context<Self>) {
        let state = state.read(cx);
        let paused = state.paused;
        // Another file starts playing by itself.
        if !state.started || state.idle {
            (self.paused, self.shown, self.wait) = (paused, paused, None);
        }
        if paused == self.paused {
            return;
        }
        self.paused = paused;
        self.wait = Some(cx.spawn(async move |pulse, cx| {
            if !paused {
                cx.background_executor().timer(SETTLE).await;
            }
            let _ = pulse.update(cx, |pulse, cx| {
                if std::mem::replace(&mut pulse.shown, paused) != paused {
                    pulse.count += 1;
                    cx.notify();
                }
            });
        }));
    }
}

impl Render for Pulse {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let icon = if self.shown { PAUSE } else { PLAY };
        div().absolute().inset_0().when(self.count > 0, |place| {
            place.child(div().size_full().with_animation(
                ("pulse", self.count),
                Animation::new(DURATION),
                move |place, progress| {
                    place.child(
                        canvas(|_, _, _| {}, move |bounds, (), window, _| paint(bounds, icon, progress, window))
                            .size_full(),
                    )
                },
            ))
        })
    }
}

/// Appears quickly, stays for a moment and fades. It grows all the while, slower and slower.
fn paint(bounds: Bounds<Pixels>, icon: &[&[(f32, f32)]], progress: f32, window: &mut Window) {
    let opacity = (progress / 0.2).min((1. - progress) / 0.5).clamp(0., 1.);
    if opacity == 0. {
        return;
    }
    let radius = RADIUS * (1. - 0.4 * (1. - progress).powi(3));
    let place = |x: f32, y: f32| bounds.center() + point(px(x * radius), px(y * radius));

    let mut disc = PathBuilder::fill();
    disc.move_to(place(-1., 0.));
    for end in [1., -1.] {
        disc.arc_to(point(px(radius), px(radius)), px(0.), false, true, place(end, 0.));
    }
    let shapes = icon.iter().map(|corners| (rounded(corners, place), white()));
    for (shape, color) in std::iter::once((disc, black().opacity(0.6))).chain(shapes) {
        match shape.build() {
            Ok(path) => window.paint_path(path, color.opacity(opacity)),
            Err(error) => log::warn!("pulse: {error:#}"),
        }
    }
}

/// A polygon with rounded corners.
fn rounded(corners: &[(f32, f32)], place: impl Fn(f32, f32) -> Point<Pixels>) -> PathBuilder {
    let mut path = PathBuilder::fill();
    // From a corner a little towards another one.
    let near = |(x, y): (f32, f32), (to_x, to_y): (f32, f32)| {
        let part = CORNER / (to_x - x).hypot(to_y - y);
        place(x + (to_x - x) * part, y + (to_y - y) * part)
    };
    for (index, &corner) in corners.iter().enumerate() {
        let before = corners[(index + corners.len() - 1) % corners.len()];
        let start = near(corner, before);
        if index == 0 {
            path.move_to(start)
        } else {
            path.line_to(start)
        }
        path.curve_to(near(corner, corners[(index + 1) % corners.len()]), place(corner.0, corner.1));
    }
    path.close();
    path
}
