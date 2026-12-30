//! The buttons in the preview that the taskbar shows of the window.

use std::{
    cell::RefCell,
    sync::{
        LazyLock,
        atomic::{AtomicU8, Ordering},
    },
};

use gpui::Context;
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::{
            ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateCompatibleDC, CreateDIBSection,
            CreateFontW, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, SelectObject, SetBkMode, SetTextColor,
            TRANSPARENT, TextOutW,
        },
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance},
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        },
        UI::{
            HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
            Shell::{
                ITaskbarList3, THB_FLAGS, THB_ICON, THB_TOOLTIP, THBF_DISABLED, THBF_ENABLED, THBN_CLICKED,
                THUMBBUTTON, TaskbarList,
            },
            WindowsAndMessaging::{
                CreateIconIndirect, DestroyIcon, HICON, ICONINFO, PostMessageW, RegisterWindowMessageW, SM_CXSMICON,
                WM_COMMAND, WM_DESTROY, WM_SETTINGCHANGE,
            },
        },
    },
    core::{HSTRING, Result, w},
};

use super::{
    PlayerWindow,
    messages::{Signal, send},
};
use crate::{
    icons,
    language::{Language, Text, tr},
    settings,
};

const PLAY_PAUSE: u32 = 1;
const NEXT: u32 = 2;

/// What the buttons show, as bits.
static SHOWN: AtomicU8 = AtomicU8::new(0);
const OPEN: u8 = 1;
const PLAYING: u8 = 2;
const HAS_NEXT: u8 = 4;
/// The labels change with the language.
const GERMAN: u8 = 8;
const ENGLISH: u8 = 16;

/// Explorer sends it when it has a place for the window, also after it has crashed.
static CREATED: LazyLock<u32> = LazyLock::new(|| {
    // SAFETY: the name is a valid text.
    unsafe { RegisterWindowMessageW(w!("TaskbarButtonCreated")) }
});
/// Asks for a change of the buttons. The taskbar lives in another process, and while the call waits for it, other messages may arrive, which GPUI does not expect while it is busy.
static CHANGED: LazyLock<u32> = LazyLock::new(|| {
    // SAFETY: as above.
    unsafe { RegisterWindowMessageW(w!("KarfunkelTaskbarButtons")) }
});

thread_local! {
    static TASKBAR: RefCell<Option<ITaskbarList3>> = const { RefCell::new(None) };
}

pub fn answer(window: HWND, message: u32, wparam: WPARAM) -> Option<LRESULT> {
    match message {
        WM_COMMAND if wparam.0 as u32 >> 16 == THBN_CLICKED => {
            match wparam.0 as u32 & 0xffff {
                PLAY_PAUSE => send(Signal::PlayPause),
                NEXT => send(Signal::Next),
                _ => return None,
            }
            return Some(LRESULT(0));
        }
        // The taskbar may have become light or dark.
        WM_SETTINGCHANGE => refresh(window),
        WM_DESTROY => TASKBAR.set(None),
        _ if message == *CREATED => {
            let taskbar = add(window).inspect_err(|error| log::warn!("no buttons in the taskbar: {error}")).ok();
            TASKBAR.set(taskbar);
        }
        _ if message == *CHANGED => {
            // Nothing may be borrowed during the call.
            let taskbar = TASKBAR.with_borrow(Clone::clone);
            // SAFETY: the buttons were added before.
            let update = |buttons: &[THUMBBUTTON]| unsafe {
                taskbar.as_ref().map(|taskbar| taskbar.ThumbBarUpdateButtons(window, buttons))
            };
            if let Some(Err(error)) = with_buttons(window, update) {
                log::warn!("the buttons in the taskbar stay as they are: {error}");
            }
        }
        _ => {}
    }
    None
}

fn refresh(window: HWND) {
    // SAFETY: the window belongs to this thread.
    if let Err(error) = unsafe { PostMessageW(Some(window), *CHANGED, WPARAM(0), LPARAM(0)) } {
        log::warn!("taskbar: {error}");
    }
}

fn add(window: HWND) -> Result<ITaskbarList3> {
    // SAFETY: GPUI has initialized COM on this thread, and the window belongs to it.
    unsafe {
        let taskbar: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_ALL)?;
        taskbar.HrInit()?;
        with_buttons(window, |buttons| taskbar.ThumbBarAddButtons(window, buttons))?;
        Ok(taskbar)
    }
}

/// Makes the buttons as they should be now. Their icons only live as long as `run`; Windows copies them.
fn with_buttons<R>(window: HWND, run: impl FnOnce(&[THUMBBUTTON]) -> R) -> R {
    let shown = SHOWN.load(Ordering::Relaxed);
    // SAFETY: no preconditions.
    let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(window)) };
    let color = if light() { 0 } else { 255 };
    let button = |id, glyph, label: Text, enabled| {
        let icon = icon(glyph, size, color).inspect_err(|error| log::warn!("icon: {error}")).unwrap_or_default();
        let mut button = THUMBBUTTON {
            dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS,
            iId: id,
            hIcon: icon,
            dwFlags: if enabled { THBF_ENABLED } else { THBF_DISABLED },
            ..Default::default()
        };
        // The last place stays 0.
        let last = button.szTip.len() - 1;
        button.szTip[..last].iter_mut().zip(label.get().encode_utf16()).for_each(|(place, unit)| *place = unit);
        button
    };
    let (glyph, label) =
        if shown & PLAYING != 0 { (icons::PAUSE_SOLID, tr("Pause")) } else { (icons::PLAY_SOLID, tr("Play")) };
    let buttons = [
        button(PLAY_PAUSE, glyph, label, shown & OPEN != 0),
        button(NEXT, icons::NEXT, tr("Next"), shown & HAS_NEXT != 0),
    ];
    let result = run(&buttons);
    for button in buttons {
        if !button.hIcon.is_invalid() {
            // SAFETY: the icon was made above.
            let _ = unsafe { DestroyIcon(button.hIcon) };
        }
    }
    result
}

/// Whether the taskbar is light. It has a setting of its own, apart from that of the apps.
fn light() -> bool {
    let (mut light, mut size) = (0_u32, size_of::<u32>() as u32);
    // SAFETY: both places fit a DWORD.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut size),
        )
    };
    result.is_ok() && light == 1
}

/// Draws a glyph of the icon font in one shade of grey.
fn icon(glyph: &str, size: i32, color: u8) -> Result<HICON> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let glyph: Vec<u16> = glyph.encode_utf16().collect();
    // SAFETY: `pixels` points to `size` × `size` pixels as long as the bitmap lives. Everything made here is deleted here, once it is no longer selected.
    unsafe {
        let mut pixels = std::ptr::null_mut();
        let picture = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut pixels, None, 0)?;
        let device = CreateCompatibleDC(None);
        let font = CreateFontW(
            size,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            Default::default(),
            Default::default(),
            Default::default(),
            ANTIALIASED_QUALITY,
            0,
            &HSTRING::from(icons::FONT),
        );
        let before = (SelectObject(device, picture.into()), SelectObject(device, font.into()));
        SetBkMode(device, TRANSPARENT);
        SetTextColor(device, COLORREF(0xff_ffff));
        let drawn = TextOutW(device, 0, 0, &glyph);
        let _ = GdiFlush();
        SelectObject(device, before.0);
        SelectObject(device, before.1);
        // The brightness of the white glyph on black is how much of each pixel it covers.
        for pixel in std::slice::from_raw_parts_mut(pixels.cast::<[u8; 4]>(), (size * size) as usize) {
            *pixel = [color, color, color, pixel[1]];
        }
        // Old Windows took the transparent parts from this one. A row fills up whole words.
        let nothing = vec![0_u8; (size as usize).div_ceil(16) * 2 * size as usize];
        let mask = CreateBitmap(size, size, 1, 1, Some(nothing.as_ptr().cast()));
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            hbmMask: mask,
            hbmColor: picture,
            ..Default::default()
        });
        for object in [picture.into(), mask.into(), font.into()] {
            let _ = DeleteObject(object);
        }
        let _ = DeleteDC(device);
        drawn.ok().and(icon)
    }
}

impl PlayerWindow {
    /// Shows in the taskbar's preview what the player does.
    pub(super) fn follow_taskbar(&self, cx: &Context<Self>) {
        let state = self.player.state(cx);
        let next = !state.idle && state.number("playlist-pos") as i64 + 1 < state.playlist_count;
        let language = settings::get(cx).language;
        let bits = [
            (!state.idle, OPEN),
            (self.plays(cx), PLAYING),
            (next, HAS_NEXT),
            (language == Language::German, GERMAN),
            (language == Language::English, ENGLISH),
        ];
        let shown = bits.into_iter().filter_map(|(on, bit)| on.then_some(bit)).sum();
        if SHOWN.swap(shown, Ordering::Relaxed) != shown {
            refresh(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::WindowsAndMessaging::GetIconInfo;

    use super::*;

    #[test]
    fn icons_can_be_drawn_in_every_size() {
        for size in [16, 20, 24, 40] {
            let icon = icon(icons::PLAY_SOLID, size, 255).unwrap();
            // SAFETY: the icon is valid, and everything is deleted once.
            unsafe {
                let mut info = ICONINFO::default();
                GetIconInfo(icon, &mut info).unwrap();
                assert!(info.fIcon.as_bool());
                let _ = (DeleteObject(info.hbmMask.into()), DeleteObject(info.hbmColor.into()));
                DestroyIcon(icon).unwrap();
            }
        }
    }
}
