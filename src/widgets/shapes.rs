//! Icons that move. They are drawn as paths because text cannot change its shape, and only grows by whole pixels.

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
