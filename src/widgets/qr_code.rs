//! A code that phones read with their camera.

use gpui::{Bounds, Div, ParentElement as _, Pixels, Styled as _, black, canvas, div, fill, point, px, white};
use qrcodegen::{QrCode, QrCodeEcc};

/// Phones need this much light around the code, in modules, as its squares are called.
const MARGIN: i32 = 4;

/// Dark on light whatever the colours around it are, because not every phone reads it the other way round. `module` is the size of one of its squares. `None` if the text is too long.
pub fn qr_code(text: &str, module: Pixels) -> Option<Div> {
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let runs = dark_runs(&code);
    let size = module * (code.size() + 2 * MARGIN) as f32;
    let paint = move |bounds: Bounds<Pixels>, (): (), window: &mut gpui::Window, _: &mut gpui::App| {
        let scale = window.scale_factor();
        // Whole pixels of the screen, as there would be fine lines between the squares otherwise.
        let edge = |start: Pixels, index: i32| {
            px((f32::from(start + module * (index + MARGIN) as f32) * scale).round() / scale)
        };
        for &(row, first, end) in &runs {
            let from = point(edge(bounds.left(), first), edge(bounds.top(), row));
            let to = point(edge(bounds.left(), end), edge(bounds.top(), row + 1));
            window.paint_quad(fill(Bounds::from_corners(from, to), black()));
        }
    };
    Some(div().flex_none().size(size).rounded(px(6.)).bg(white()).child(canvas(|_, _, _| {}, paint).size_full()))
}

/// Dark modules beside each other: the row, the first column and the one after the last.
fn dark_runs(code: &QrCode) -> Vec<(i32, i32, i32)> {
    let mut runs: Vec<(i32, i32, i32)> = Vec::new();
    for row in 0..code.size() {
        for column in (0..code.size()).filter(|&column| code.get_module(column, row)) {
            match runs.last_mut() {
                Some(run) if run.0 == row && run.2 == column => run.2 += 1,
                _ => runs.push((row, column, column + 1)),
            }
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runs_are_the_code() {
        let code = QrCode::encode_text("http://192.168.178.123:8080", QrCodeEcc::Medium).unwrap();
        let runs = dark_runs(&code);
        // The corner that every code has.
        assert_eq!(runs[0], (0, 0, 7));
        for row in 0..code.size() {
            for column in 0..code.size() {
                let is_dark = runs.iter().any(|&(y, first, end)| y == row && (first..end).contains(&column));
                assert_eq!(is_dark, code.get_module(column, row));
            }
        }
    }
}
