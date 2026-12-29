//! The play and pause icon and everything in between. It is drawn as a path because text cannot change its shape, and only grows by whole pixels.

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

/// The icon for a `pause` from 0, which is play, to 1. `place` turns its coordinates, all within half a unit, into places in the window.
pub fn play_pause(pause: f32, place: impl Fn(f32, f32) -> Point<Pixels>) -> PathBuilder {
    let mut path = PathBuilder::fill();
    for half in HALVES {
        let mix = |play: f32, bar: f32| play + (bar - play) * pause;
        let corners = half.map(|[x, y, bar_x, bar_y, radius]| (mix(x, bar_x), mix(y, bar_y), mix(radius, CORNER)));
        // From a corner a little towards another one.
        let near = |(x, y, radius): (f32, f32, f32), (to_x, to_y, _): (f32, f32, f32)| {
            let part = (radius / (to_x - x).hypot(to_y - y)).min(0.5);
            place(x + (to_x - x) * part, y + (to_y - y) * part)
        };
        for (index, &corner) in corners.iter().enumerate() {
            let start = near(corner, corners[(index + 3) % 4]);
            if index == 0 {
                path.move_to(start)
            } else {
                path.line_to(start)
            }
            path.curve_to(near(corner, corners[(index + 1) % 4]), place(corner.0, corner.1));
        }
        path.close();
    }
    path
}
