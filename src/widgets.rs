//! The building blocks of the interface.

mod button;
mod controls;
mod fade;
mod form;
mod menu_rows;
mod panel;
mod qr_code;
mod scroll_bar;
mod shapes;
pub mod sheet;
mod slider;
mod tooltip;

pub use button::{button, icon, icon_button};
pub use controls::{segments, swatches, switch};
pub use fade::Fade;
pub use form::{badge, progress_bar, push_button};
pub use menu_rows::{
    action_row, back_row, choice_row, hint_choice_row, icon_slider_row, link_row, marked_link_row, note_row, separator,
    slider_row, stepper_row, toggle_row, value_row,
};
pub use panel::{Blurs, panel};
pub use qr_code::qr_code;
pub use scroll_bar::scroll_bar;
pub use shapes::{arrows, play_pause, round_arrow};
pub use slider::{Drag, GainSlider, Slider, drag_area};
pub use tooltip::{Pointer, explained};

/// Whether the pointer is over the window. GPUI keeps the last hovered element after the pointer has left, so hover styles have to ask this too.
///
/// Debug builds started with `KARFUNKEL_HOVER` always say yes: tests that post mouse messages leave the real pointer where it is.
pub fn pointer_inside(window: &gpui::Window) -> bool {
    window.is_window_hovered() || (cfg!(debug_assertions) && std::env::var_os("KARFUNKEL_HOVER").is_some())
}
