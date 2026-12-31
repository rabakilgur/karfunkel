//! Keeps the window in the shape of the video.

use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use gpui::Context;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            GWL_STYLE, GetClientRect, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindowArranged, IsWindowVisible,
            IsZoomed, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE, WM_SIZING,
            WMSZ_BOTTOM, WMSZ_BOTTOMLEFT, WMSZ_LEFT, WMSZ_RIGHT, WMSZ_TOP, WMSZ_TOPLEFT, WMSZ_TOPRIGHT, WS_THICKFRAME,
        },
    },
};

use super::{
    PlayerWindow, SMALLEST,
    messages::{Signal, send},
};
use crate::settings;

/// The bits of the ratio to keep, or 0. Windows asks for it in the middle of dragging, when nothing can wait for the app's state.
static RATIO: AtomicU64 = AtomicU64::new(0);
/// Whether the user holds the window by its edge or title bar.
static HELD: AtomicBool = AtomicBool::new(false);
/// Whether the picture fills the window because the window has its shape.
static FILLED: AtomicBool = AtomicBool::new(false);

/// The content's size after the window was last fitted, and the area it was fitted for. A phone video may need a much smaller window, and the next video should get the old one back.
static LAST: Mutex<((i32, i32), f64)> = Mutex::new(((0, 0), 0.));

/// What the content of the window may measure, in physical pixels.
#[derive(Clone, Copy)]
struct Limits {
    least: (f64, f64),
    most: (f64, f64),
}

impl Limits {
    /// The size with this ratio that comes closest to the width. A shape too narrow or too flat for the limits gets bars.
    fn size(self, width: f64, ratio: f64) -> (i32, i32) {
        let Self { least, most } = self;
        let width = width.min(most.0).min(most.1 * ratio).max(least.0).max(least.1 * ratio).min(most.0.max(least.0));
        let height = (width / ratio).min(most.1).max(least.1);
        (width.round() as i32, height.round() as i32)
    }
}

/// The window while the user drags its `edge`. `frame` is how much larger it is than its content.
fn resized(mut window: RECT, edge: u32, frame: (i32, i32), ratio: f64, limits: Limits) -> RECT {
    let width = f64::from(window.right - window.left - frame.0);
    let from_height = f64::from(window.bottom - window.top - frame.1) * ratio;
    let width = match edge {
        WMSZ_LEFT | WMSZ_RIGHT => width,
        WMSZ_TOP | WMSZ_BOTTOM => from_height,
        _ => width.max(from_height),
    };
    let (width, height) = limits.size(width, ratio);
    if [WMSZ_LEFT, WMSZ_TOPLEFT, WMSZ_BOTTOMLEFT].contains(&edge) {
        window.left = window.right - width - frame.0;
    } else {
        window.right = window.left + width + frame.0;
    }
    if [WMSZ_TOP, WMSZ_TOPLEFT, WMSZ_TOPRIGHT].contains(&edge) {
        window.top = window.bottom - height - frame.1;
    } else {
        window.bottom = window.top + height + frame.1;
    }
    window
}

/// The place for content of another ratio: with this area, around the same centre, and within `room`. `None` if it has the ratio already.
fn fitted(content: RECT, area: f64, ratio: f64, limits: Limits, room: RECT) -> Option<RECT> {
    let (width, height) = (content.right - content.left, content.bottom - content.top);
    let (new_width, new_height) = limits.size((area * ratio).sqrt(), ratio);
    if (f64::from(width) / ratio - f64::from(height)).abs() <= 1. || (new_width, new_height) == (width, height) {
        return None;
    }
    let place = |start: i32, before: i32, now: i32, first: i32, last: i32| {
        (start + (before - now) / 2).min(last - now).max(first)
    };
    let left = place(content.left, width, new_width, room.left, room.right);
    let top = place(content.top, height, new_height, room.top, room.bottom);
    Some(RECT { left, top, right: left + new_width, bottom: top + new_height })
}

/// The window, its content, and the part of the screen that windows may cover.
fn measure(window: HWND) -> Option<(RECT, RECT, RECT)> {
    let (mut outer, mut content, mut corner) = (RECT::default(), RECT::default(), POINT::default());
    let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: every pointer is a valid place for what is asked.
    unsafe {
        GetWindowRect(window, &mut outer).ok()?;
        GetClientRect(window, &mut content).ok()?;
        ClientToScreen(window, &mut corner).ok().ok()?;
        GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut monitor).ok().ok()?;
    }
    let content =
        RECT { left: corner.x, top: corner.y, right: corner.x + content.right, bottom: corner.y + content.bottom };
    Some((outer, content, monitor.rcWork))
}

fn limits(window: HWND, room: RECT) -> Limits {
    // SAFETY: no preconditions.
    let scale = f64::from(unsafe { GetDpiForWindow(window) }) / 96.;
    Limits {
        least: (f64::from(SMALLEST.width) * scale, f64::from(SMALLEST.height) * scale),
        most: (f64::from(room.right - room.left), f64::from(room.bottom - room.top)),
    }
}

/// Whether the window has a size of its own, instead of one that Windows gives it.
fn free(window: HWND) -> bool {
    // SAFETY: no preconditions.
    unsafe {
        IsWindowVisible(window).as_bool()
            // GPUI takes the frame away in fullscreen.
            && GetWindowLongPtrW(window, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0
            && !(IsIconic(window).as_bool() || IsZoomed(window).as_bool() || IsWindowArranged(window).as_bool())
    }
}

/// Whether the window is locked to the video right now, so that the picture has to fill it.
pub fn filled() -> bool {
    FILLED.load(Ordering::Relaxed)
}

/// Whether content of this size has the ratio, but for the pixel that rounding takes.
fn matches(size: (u32, u32), ratio: f64) -> bool {
    (f64::from(size.0) / ratio - f64::from(size.1)).abs() <= 1. + 1. / ratio
}

fn ratio() -> f64 {
    f64::from_bits(RATIO.load(Ordering::Relaxed))
}

pub fn answer(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    match message {
        WM_ENTERSIZEMOVE => HELD.store(true, Ordering::Relaxed),
        WM_EXITSIZEMOVE => {
            HELD.store(false, Ordering::Relaxed);
            send(Signal::Released);
        }
        WM_SIZING if ratio() > 0. && free(window) => {
            let (outer, content, room) = measure(window)?;
            let frame = (
                (outer.right - outer.left) - (content.right - content.left),
                (outer.bottom - outer.top) - (content.bottom - content.top),
            );
            // SAFETY: with this message, Windows hands over the place it is about to give the window, to be changed.
            let place = unsafe { &mut *(lparam.0 as *mut RECT) };
            *place = resized(*place, wparam.0 as u32, frame, ratio(), limits(window, room));
            return Some(LRESULT(1));
        }
        _ => {}
    }
    None
}

/// Gives the window the shape of the video.
fn fit(window: HWND, ratio: f64) {
    // The user may have maximized or snapped it by now.
    let Some((outer, content, room)) = measure(window).filter(|_| free(window)) else { return };
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (size, area) = ((content.right - content.left, content.bottom - content.top), last.1);
    let area = if size == last.0 { area } else { f64::from(size.0) * f64::from(size.1) };
    let Some(place) = fitted(content, area, ratio, limits(window, room), room) else { return };
    *last = ((place.right - place.left, place.bottom - place.top), area);
    drop(last);
    let (left, top) = (outer.left - content.left, outer.top - content.top);
    let (right, bottom) = (outer.right - content.right, outer.bottom - content.bottom);
    let (x, y) = (place.left + left, place.top + top);
    let (width, height) = (place.right + right - x, place.bottom + bottom - y);
    let flags = SWP_NOZORDER | SWP_NOACTIVATE;
    // SAFETY: the window belongs to this thread.
    if let Err(error) = unsafe { SetWindowPos(window, None, x, y, width, height, flags) } {
        log::warn!("window: {error}");
    }
}

impl PlayerWindow {
    /// Fits the window whenever the video changes its shape, or the window gets its own size back.
    pub(super) fn follow_ratio(&mut self, cx: &Context<Self>) {
        let state = self.player.state(cx);
        // Music may have any window.
        let ratio = state.shape().filter(|_| settings::get(cx).lock_ratio).unwrap_or(0.);
        RATIO.store(ratio.to_bits(), Ordering::Relaxed);
        if ratio == 0. || self.fullscreen || !free(self.handle) {
            self.fitted = 0.;
        } else if ratio != self.fitted && !HELD.load(Ordering::Relaxed) {
            self.fitted = ratio;
            let window = self.handle;
            // Windows calls GPUI back at once, which has to be done with this update by then.
            cx.spawn(async move |_, _| fit(window, ratio)).detach();
        }
        let filled = self.fitted > 0. && matches(self.size, ratio);
        FILLED.store(filled, Ordering::Relaxed);
        // mpv rounds the size of the picture down, which leaves a black line at the edge of most windows with its shape. Without `keepaspect`, it draws into the whole window, but no longer zooms or moves the picture. `panscan` would do as well, but belongs to the user and is remembered.
        let moved = ["video-zoom", "video-pan-x", "video-pan-y"].iter().any(|name| state.number(name) != 0.);
        let stretched = filled && !moved;
        if stretched != self.stretched {
            self.stretched = stretched;
            self.player.set("keepaspect", !stretched);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits { least: (400., 240.), most: (1920., 1040.) };
    const ROOM: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };

    fn rect(left: i32, top: i32, width: i32, height: i32) -> RECT {
        RECT { left, top, right: left + width, bottom: top + height }
    }

    #[test]
    fn dragging_moves_only_the_dragged_side() {
        let resized = |edge| resized(rect(100, 100, 816, 508), edge, (16, 8), 2., LIMITS);
        assert_eq!(resized(WMSZ_RIGHT), rect(100, 100, 816, 408));
        assert_eq!(resized(WMSZ_LEFT), rect(100, 100, 816, 408));
        assert_eq!(resized(WMSZ_BOTTOM), rect(100, 100, 1016, 508));
        assert_eq!(resized(WMSZ_TOP), rect(100, 100, 1016, 508));
        assert_eq!(resized(WMSZ_BOTTOMLEFT), rect(-100, 100, 1016, 508), "the right side stays");
        assert_eq!(resized(WMSZ_TOPRIGHT), rect(100, 100, 1016, 508), "the bottom stays");
    }

    #[test]
    fn only_rounding_counts_as_the_same_shape() {
        for ratio in [16. / 9., 2.4, 4. / 3., 9. / 16., 0.45] {
            for width in 400..1900 {
                let (width, height) = LIMITS.size(f64::from(width), ratio);
                assert!(matches((width as u32, height as u32), ratio), "{width} x {height}, {ratio}");
            }
        }
        assert!(!matches((1920, 1080), 1.85), "bars of 21 pixels");
        assert!(!matches((400, 1040), 0.1), "a strip");
    }

    #[test]
    fn the_window_stays_usable_and_on_the_screen() {
        assert_eq!(LIMITS.size(100., 16. / 9.), (427, 240));
        assert_eq!(LIMITS.size(5000., 16. / 9.), (1849, 1040));
        assert_eq!(LIMITS.size(5000., 2.4), (1920, 800));
        assert_eq!(LIMITS.size(800., 0.1), (400, 1040), "a strip gets bars");
        assert_eq!(LIMITS.size(800., 30.), (1920, 240));
    }

    #[test]
    fn another_video_keeps_the_place_and_the_size() {
        let area = |place: RECT| f64::from(place.right - place.left) * f64::from(place.bottom - place.top);
        let fit = |content, ratio| fitted(content, area(content), ratio, LIMITS, ROOM);
        assert_eq!(fit(rect(100, 100, 1120, 630), 16. / 9.), None);
        assert_eq!(fit(rect(100, 100, 1121, 630), 16. / 9.), None, "not for a single pixel");
        let wide = fit(rect(400, 200, 1120, 630), 2.4).unwrap();
        assert_eq!(wide, rect(310, 244, 1301, 542));
        let back = fit(wide, 16. / 9.).unwrap();
        assert_eq!((back.right - back.left, back.bottom - back.top), (1120, 630), "nothing is lost on the way back");
        assert_eq!(fit(rect(0, 0, 1120, 630), 9. / 16.), Some(rect(267, 0, 585, 1040)), "a phone video");
        let phone = rect(267, 0, 585, 1040);
        let back = fitted(phone, area(rect(0, 0, 1120, 630)), 16. / 9., LIMITS, ROOM).unwrap();
        assert_eq!((back.right - back.left, back.bottom - back.top), (1120, 630), "nor after a phone video");
        let strip = fit(rect(100, 100, 800, 450), 0.1).unwrap();
        assert_eq!(fit(strip, 0.1), None, "it comes to rest");
        assert_eq!(fit(rect(1500, 900, 1120, 630), 2.).map(|place| (place.right, place.bottom)), Some((1920, 1040)));
    }
}
