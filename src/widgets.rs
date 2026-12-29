//! The building blocks of the interface.

mod button;
mod fade;
mod menu_rows;
mod panel;
mod slider;

pub use button::{icon, icon_button};
pub use fade::Fade;
pub use menu_rows::{action_row, back_row, choice_row, link_row, note_row, slider_row, toggle_row};
pub use panel::{Blurs, panel};
pub use slider::{Drag, Slider, drag_area};

/// Whether the pointer is over the window. GPUI keeps the last hovered element after the pointer has left, so hover styles have to ask this too.
///
/// Debug builds started with `KARFUNKEL_HOVER` always say yes: tests that post mouse messages leave the real pointer where it is.
pub fn pointer_inside(window: &gpui::Window) -> bool {
    window.is_window_hovered() || (cfg!(debug_assertions) && std::env::var_os("KARFUNKEL_HOVER").is_some())
}
