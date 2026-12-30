//! What GPUI has no function for.
//!
//! Window messages can arrive while GPUI is busy with the window, so everything here only posts them.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, TRUE, WPARAM},
    Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
    System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, EXECUTION_STATE, SetThreadExecutionState},
    UI::{
        Input::KeyboardAndMouse::ReleaseCapture,
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::{
            GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, HTCAPTION, HWND_NOTOPMOST,
            HWND_TOPMOST, IsIconic, PostMessageW, SC_MOVE, SHOW_WINDOW_CMD, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE, SetCursor, SetWindowPos, ShowWindowAsync, WM_SYSCOMMAND, WS_EX_TOPMOST,
        },
    },
};
use windows_core::Result;

pub fn handle(window: &Window) -> HWND {
    match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => HWND(handle.hwnd.get() as _),
        _ => unreachable!("windows on Windows are Win32 windows"),
    }
}

fn log(result: Result<()>) {
    if let Err(error) = result {
        log::warn!("window: {error}");
    }
}

/// Keeps the window above all others, or not.
pub fn pin(window: HWND, pinned: bool) {
    let after = if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST };
    let flags = SWP_ASYNCWINDOWPOS | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    // SAFETY: the window belongs to this thread.
    log(unsafe { SetWindowPos(window, Some(after), 0, 0, 0, 0, flags) });
}

/// Puts the window behind the one in use, as letting go of the pin leaves it above all others that are not pinned.
pub fn step_back(window: HWND) {
    // SAFETY: the window belongs to this thread. Others may be gone at any time, and Windows then refuses.
    unsafe {
        let used = GetForegroundWindow();
        let mut class = [0; 16];
        let length = GetClassNameW(used, &mut class) as usize;
        // Nothing may go behind the desktop, and what is behind a pinned window gets pinned itself.
        let desktop = ["Progman", "WorkerW"].contains(&&*String::from_utf16_lossy(&class[..length]));
        let pinned = GetWindowLongPtrW(used, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        if used.is_invalid() || used == window || desktop || pinned {
            return;
        }
        log(SetWindowPos(window, Some(used), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE));
    }
}

/// Maximizes, minimizes, restores or hides the window.
pub fn show(window: HWND, command: SHOW_WINDOW_CMD) {
    // SAFETY: the window belongs to this thread. The result only says whether it was visible before.
    let _ = unsafe { ShowWindowAsync(window, command) };
}

pub fn is_minimized(window: HWND) -> bool {
    // SAFETY: the window belongs to this thread.
    unsafe { IsIconic(window) }.as_bool()
}

/// Lets the user move the window with the button that is held down right now, as if it were held on the title bar.
pub fn drag(window: HWND) {
    // SAFETY: the window belongs to this thread.
    unsafe {
        log(ReleaseCapture());
        log(PostMessageW(Some(window), WM_SYSCOMMAND, WPARAM((SC_MOVE | HTCAPTION) as usize), LPARAM(0)));
    }
}

/// Gives the frame and Mica the dark look, whatever Windows is set to.
pub fn darken(window: HWND) {
    let dark = TRUE;
    // SAFETY: the attribute is a BOOL.
    log(unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            size_of_val(&dark) as u32,
        )
    });
}

/// Hides the pointer until it moves. Only call this while it is over the window.
pub fn hide_pointer() {
    // SAFETY: no preconditions. GPUI sets the pointer again with the next movement.
    unsafe { SetCursor(None) };
}

/// The `windows` crate lacks it.
const SC_SCREENSAVE: u32 = 0xf140;

/// Whether the screen has to stay on.
static SCREEN_AWAKE: AtomicBool = AtomicBool::new(false);

/// `stay_awake` does not stop the screen saver. Windows asks the active window before it starts one.
pub fn refuse_screen_saver(window: HWND) {
    unsafe extern "system" fn answer(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        // The lowest four bits belong to Windows.
        let asked = message == WM_SYSCOMMAND && wparam.0 as u32 & 0xfff0 == SC_SCREENSAVE;
        if asked && SCREEN_AWAKE.load(Ordering::Relaxed) {
            log::info!("refused the screen saver");
            return LRESULT(0);
        }
        // SAFETY: passes on what Windows has just handed over.
        unsafe { DefSubclassProc(window, message, wparam, lparam) }
    }
    // SAFETY: the window belongs to this thread, and `answer` lives as long as the program.
    if !unsafe { SetWindowSubclass(window, Some(answer), 0, 0) }.as_bool() {
        log::warn!("the screen saver can't be kept away");
    }
}

/// Keeps the computer awake, and with `display` the screen as well.
pub fn stay_awake(system: bool, display: bool) {
    SCREEN_AWAKE.store(display, Ordering::Relaxed);
    let mut state = ES_CONTINUOUS;
    if system {
        state |= ES_SYSTEM_REQUIRED;
    }
    if display {
        state |= ES_DISPLAY_REQUIRED;
    }
    // SAFETY: no preconditions. The state belongs to this thread and ends with it.
    if unsafe { SetThreadExecutionState(state) } == EXECUTION_STATE(0) {
        log::warn!("Windows did not take the request to stay awake");
    }
}
