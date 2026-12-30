//! Icons that move. They are drawn as paths because text cannot change its shape, and only grows by whole pixels.

use std::f32::consts::TAU;

use gpui::{PathBuilder, Pixels, Point};

const CORNER: f32 = 0.06;

/// The icon's two halves, clockwise from the upper left. Each corner has its x and y as play and as pause, counted from the centre, and its radius as play, which is none where the halves of the triangle meet.
const HALVES: [[[f32; 5]; 4]; 2] = [
    [
        [-0.27, -0.43, -0.33, -0.38, CORNER],
        [0.11, -0.215, -0.1, -0.38, 0.],
        [0.11, 0.215, -0.1, 0.38, 0.],
        [-0.27, 0.43, -0.33, 0.38, CORNER],
    ],
    [
        [0.11, -0.215, 0.1, -0.38, 0.],
        [0.465, -0.014, 0.33, -0.38, CORNER],
        [0.465, 0.014, 0.33, 0.38, CORNER],
        [0.11, 0.215, 0.1, 0.38, 0.],
    ],
];

/// Two triangles that point forwards, one behind the other. The corners are clockwise from the upper left.
const ARROWS: [[[f32; 3]; 3]; 2] = [
    [[-0.48, -0.34, CORNER], [0.02, 0., CORNER], [-0.48, 0.34, CORNER]],
    [[0.02, -0.34, CORNER], [0.52, 0., CORNER], [0.02, 0.34, CORNER]],
];

/// The play and pause icon for a `pause` from 0, which is play, to 1. `place` turns its coordinates, all within half a unit, into places in the window.
pub fn play_pause(pause: f32, place: impl Fn(f32, f32) -> Point<Pixels>) -> PathBuilder {
    let mut path = PathBuilder::fill();
    for half in HALVES {
        let mix = |play: f32, bar: f32| play + (bar - play) * pause;
        let corners = half.map(|[x, y, bar_x, bar_y, radius]| [mix(x, bar_x), mix(y, bar_y), mix(radius, CORNER)]);
        rounded(&mut path, &corners, &place);
    }
    path
}

/// The icon for jumping forwards or back, moved by `shift` in its direction. For `place` see `play_pause`.
pub fn arrows(forwards: bool, shift: f32, place: impl Fn(f32, f32) -> Point<Pixels>) -> PathBuilder {
    let mut path = PathBuilder::fill();
    let direction = if forwards { 1. } else { -1. };
    for arrow in ARROWS {
        rounded(&mut path, &arrow, &|x, y| place((x + shift) * direction, y));
    }
    path
}

/// The round arrow for jumping forwards, which is clockwise, or back. `turn` moves it back by that part of a full turn. For `place` see `play_pause`, but this one takes up almost the whole unit.
pub fn round_arrow(forwards: bool, turn: f32, place: impl Fn(f32, f32) -> Point<Pixels>) -> PathBuilder {
    // Angles count clockwise from the top.
    const START: f32 = 0.15 * TAU;
    const NECK: f32 = 0.95 * TAU;
    const TIP: f32 = 1.03 * TAU;
    const RADIUS: f32 = 0.72;
    const HALF_LINE: f32 = 0.045;
    const HALF_HEAD: f32 = 0.17;
    const STEPS: u8 = 48;

    let direction = if forwards { 1. } else { -1. };
    let corner = |angle: f32, radius: f32, rounding: f32| {
        let (sin, cos) = (angle - turn * TAU).sin_cos();
        [sin * radius * direction, -cos * radius, rounding]
    };
    let side = |radius: f32| {
        (0..=STEPS).map(move |step| {
            let part = f32::from(step) / f32::from(STEPS);
            corner(START + (NECK - START) * part, radius, if step == 0 { HALF_LINE } else { 0. })
        })
    };
    let head = [
        corner(NECK, RADIUS + HALF_HEAD, CORNER),
        corner(TIP, RADIUS, CORNER),
        corner(NECK, RADIUS - HALF_HEAD, CORNER),
    ];
    let corners: Vec<_> = side(RADIUS + HALF_LINE).chain(head).chain(side(RADIUS - HALF_LINE).rev()).collect();
    let mut path = PathBuilder::fill();
    rounded(&mut path, &corners, &place);
    path
}

/// Adds a shape with straight sides. Each corner has its x, y and radius.
fn rounded(path: &mut PathBuilder, corners: &[[f32; 3]], place: &impl Fn(f32, f32) -> Point<Pixels>) {
    // From a corner a little towards another one.
    let near = |[x, y, radius]: [f32; 3], [to_x, to_y, _]: [f32; 3]| {
        let part = (radius / (to_x - x).hypot(to_y - y)).min(0.5);
        place(x + (to_x - x) * part, y + (to_y - y) * part)
    };
    let count = corners.len();
    for (index, &corner) in corners.iter().enumerate() {
        let start = near(corner, corners[(index + count - 1) % count]);
        if index == 0 {
            path.move_to(start)
        } else {
            path.line_to(start)
        }
        path.curve_to(near(corner, corners[(index + 1) % count]), place(corner[0], corner[1]));
    }
    path.close();
}
