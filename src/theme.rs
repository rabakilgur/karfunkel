//! Colours, sizes and durations. The interface is always dark.

use std::time::Duration;

use gpui::{App, CursorHideMode, Global, Hsla, Pixels, Rgba, SpringConfig, TextRenderingMode, px, rgb, rgba};
use windows::UI::ViewManagement::{UIColorType, UISettings};

pub const FONT: &str = "Segoe UI Variable Text";

pub const TITLE_BAR: Pixels = px(32.);
pub const CAPTION_BUTTON: Pixels = px(46.);
/// Space beside the seek bar and the buttons below it.
pub const MARGIN: Pixels = px(12.);
pub const CONTROL_ROW: Pixels = px(40.);
pub const BUTTON: Pixels = px(36.);
/// The seek bar's height, most of it only there to be hit easily.
pub const SEEK_BAR: Pixels = px(18.);
pub const POPOVER_WIDTH: Pixels = px(280.);
pub const ROW: Pixels = px(36.);
/// A row with a second line.
pub const TALL_ROW: Pixels = px(48.);

pub const FADE_IN: Duration = Duration::from_millis(150);
pub const FADE_OUT: Duration = Duration::from_millis(250);
/// How long the controls stay after the last movement.
pub const HIDE_AFTER: Duration = Duration::from_millis(2500);
/// How long they stay after the pointer left the window.
pub const HIDE_AFTER_LEAVING: Duration = Duration::from_millis(600);

/// For small things that follow the pointer: quick and without overshoot.
pub const SPRING: SpringConfig = SpringConfig::new(900., 60., 1.);

pub fn text() -> Rgba {
    rgba(0xfffffff2)
}

/// Values, hints and everything else that should step back.
pub fn muted() -> Rgba {
    rgba(0xffffffa6)
}

pub fn hover() -> Rgba {
    rgba(0xffffff1a)
}

pub fn pressed() -> Rgba {
    rgba(0xffffff0f)
}

/// The seek bar's ground. Its buffered part and the way to the pointer add another layer of it each.
pub fn track() -> Rgba {
    rgba(0xffffff40)
}

pub fn border() -> Rgba {
    rgba(0xffffff14)
}

/// Panels over blurred video.
pub fn panel() -> Rgba {
    rgba(0x2020249e)
}

/// Panels with nothing behind them that could be blurred.
pub fn solid_panel() -> Rgba {
    rgb(0x2a2a2e)
}

/// Behind audio without a cover.
pub fn ground() -> Rgba {
    rgb(0x141416)
}

pub fn close_button() -> Rgba {
    rgb(0xc42b1c)
}

struct Accent(Hsla);

impl Global for Accent {}

/// The accent colour of Windows, in the shade meant for dark interfaces.
pub fn accent(cx: &App) -> Hsla {
    cx.global::<Accent>().0
}

/// Reads the settings of Windows that the interface follows.
pub fn init(cx: &mut App) {
    let settings = UISettings::new();
    let accent = settings.as_ref().ok().and_then(|settings| settings.GetColorValue(UIColorType::AccentLight2).ok());
    let accent = accent.map_or(rgb(0xe5484d), |color| rgb(u32::from_be_bytes([0, color.R, color.G, color.B])));
    cx.set_global(Accent(accent.into()));
    // Subpixel smoothing needs to know what is behind the text, which only the compositor does.
    cx.set_text_rendering_mode(TextRenderingMode::Grayscale);
    cx.set_cursor_hide_mode(CursorHideMode::Never);
    cx.set_reduce_motion(settings.is_ok_and(|settings| settings.AnimationsEnabled() == Ok(false)));
}
