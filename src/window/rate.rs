//! Gives the screen a refresh rate that suits the video, so that every frame stays equally long.

use std::{
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use gpui::Context;
use windows::{
    Win32::Graphics::Gdi::{
        CDS_FULLSCREEN, CDS_TEST, CDS_TYPE, ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL, DM_BITSPERPEL,
        DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE,
        EnumDisplaySettingsW, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
    },
    core::{HSTRING, PCWSTR},
};

use super::PlayerWindow;
use crate::settings;

/// How long a screen may take to come back with another mode, together with its speakers.
const SETTLING: Duration = Duration::from_secs(5);
/// How far a rate may be off. At 120 Hz, a film with 23.976 frames per second shows one of them a little shorter every eight seconds.
const TOLERANCE: f64 = 0.0015;

/// Development builds only ask Windows whether it would take the mode.
const ONLY_TEST: bool = cfg!(debug_assertions);

static SWITCHED: Mutex<Option<Instant>> = Mutex::new(None);

/// Whether the screen has just changed its mode because of us.
pub fn switching() -> bool {
    let switched = SWITCHED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    switched.is_some_and(|switched| switched.elapsed() < SETTLING)
}

/// The rate behind the whole number that Windows calls it by: 59 stands for 59.94, 23 for 23.976, 119 for 119.88.
pub fn exact(rate: u32) -> f64 {
    let whole = rate + 1;
    if whole.is_multiple_of(24) || whole.is_multiple_of(30) { f64::from(whole) / 1.001 } else { f64::from(rate) }
}

/// How far a rate is from a multiple of the video's, or `None` if it is not one.
fn error(rate: u32, fps: f64) -> Option<f64> {
    let times = (exact(rate) / fps).round();
    let error = (exact(rate) / (fps * times) - 1.).abs();
    (times >= 1. && error < TOLERANCE).then_some(error)
}

/// The rate that suits the video: the current one if possible, else the highest, and of 119.88 and 120 the one that fits better.
fn best(current: u32, rates: &[u32], fps: f64) -> Option<u32> {
    if error(current, fps).is_some() {
        return Some(current);
    }
    let suits = rates.iter().filter_map(|rate| Some((exact(*rate).ceil(), -error(*rate, fps)?, *rate)));
    suits.max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))).map(|(.., rate)| rate)
}

/// A screen by Windows' name for it, and the frames per second of the video on it.
#[derive(Clone, Debug, PartialEq)]
struct Target {
    screen: HSTRING,
    fps: f64,
}

fn mode(screen: &HSTRING, number: ENUM_DISPLAY_SETTINGS_MODE) -> Option<DEVMODEW> {
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    // SAFETY: `mode` is a valid place that knows its size.
    unsafe { EnumDisplaySettingsW(screen, number, &mut mode) }.as_bool().then_some(mode)
}

/// The rates the screen can show without changing anything else.
fn rates(screen: &HSTRING, current: &DEVMODEW) -> Vec<u32> {
    let look = |mode: &DEVMODEW| {
        // SAFETY: for screens, these are the members in use.
        let (flags, orientation) =
            unsafe { (mode.Anonymous2.dmDisplayFlags, mode.Anonymous1.Anonymous2.dmDisplayOrientation) };
        (mode.dmPelsWidth, mode.dmPelsHeight, mode.dmBitsPerPel, flags, orientation)
    };
    (0..)
        .map_while(|number| mode(screen, ENUM_DISPLAY_SETTINGS_MODE(number)))
        .filter(|mode| look(mode) == look(current))
        .map(|mode| mode.dmDisplayFrequency)
        .collect()
}

/// Changes the mode until the app ends, or gives back what is set in Windows.
fn change(screen: &HSTRING, mode: Option<&DEVMODEW>) -> bool {
    let flags = if mode.is_some() { CDS_FULLSCREEN } else { CDS_TYPE(0) };
    let flags = if ONLY_TEST { flags | CDS_TEST } else { flags };
    let rate = mode.map(|mode| mode.dmDisplayFrequency);
    if !ONLY_TEST {
        *SWITCHED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Instant::now());
    }
    // SAFETY: the mode comes from Windows itself. `CDS_FULLSCREEN` makes it a temporary one, which Windows takes back when the program ends, however that happens.
    let result = unsafe { ChangeDisplaySettingsExW(screen, mode.map(|mode| &raw const *mode), None, flags, None) };
    log::info!("{screen}: rate {rate:?}, only tested: {ONLY_TEST}, {result:?}");
    result == DISP_CHANGE_SUCCESSFUL
}

/// Follows the wishes on a thread of its own, as a screen needs seconds for another mode.
fn work(wishes: &mpsc::Receiver<Option<Target>>) {
    let mut changed: Option<HSTRING> = None;
    while let Ok(mut target) = wishes.recv() {
        while let Ok(newer) = wishes.try_recv() {
            target = newer;
        }
        if let Some(screen) = changed.take_if(|screen| target.as_ref().is_none_or(|target| target.screen != *screen)) {
            change(&screen, None);
        }
        let Some(Target { screen, fps }) = target else { continue };
        let Some(current) = mode(&screen, ENUM_CURRENT_SETTINGS) else { continue };
        match best(current.dmDisplayFrequency, &rates(&screen, &current), fps) {
            Some(rate) if rate == current.dmDisplayFrequency => {}
            Some(rate) => {
                let fields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_BITSPERPEL | DM_DISPLAYFREQUENCY;
                if change(&screen, Some(&DEVMODEW { dmDisplayFrequency: rate, dmFields: fields, ..current })) {
                    changed = Some(screen);
                }
            }
            // Nothing suits this video, so it gets the user's own rate.
            None => {
                if let Some(screen) = changed.take() {
                    change(&screen, None);
                }
            }
        }
    }
}

/// What the screen should be like for the video, and the thread that sees to it.
#[derive(Default)]
pub struct Rate {
    target: Option<Target>,
    /// The window closes, so nothing changes the screen any more.
    closed: bool,
    /// Started with the first wish.
    worker: Option<mpsc::Sender<Option<Target>>>,
}

impl Rate {
    fn want(&mut self, target: Option<Target>) {
        if self.closed || self.target == target {
            return;
        }
        self.target.clone_from(&target);
        let worker = self.worker.get_or_insert_with(|| {
            let (sender, wishes) = mpsc::channel();
            if let Err(error) = thread::Builder::new().name("screen".into()).spawn(move || work(&wishes)) {
                log::warn!("screen: {error}");
            }
            sender
        });
        let _ = worker.send(target);
    }

    /// Gives back the user's own rate for good.
    pub fn close(&mut self) {
        self.want(None);
        self.closed = true;
    }
}

impl PlayerWindow {
    pub(super) fn follow_rate(&mut self, cx: &Context<Self>) {
        let state = self.player.state(cx);
        if !settings::get(cx).match_rate || !self.fullscreen || self.minimized || state.idle || state.on_tv {
            return self.rate.want(None);
        }
        let fps = state.number("container-fps");
        // Between two files and during music, the screen stays as it is.
        if fps <= 0. || !state.moves() {
            return;
        }
        let mut monitor = MONITORINFOEXW::default();
        monitor.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `monitor` says how large it is, so Windows fills in the name as well.
        let found = unsafe {
            GetMonitorInfoW(MonitorFromWindow(self.handle, MONITOR_DEFAULTTONEAREST), (&raw mut monitor).cast())
        };
        if found.as_bool() {
            // SAFETY: Windows terminates the name.
            let screen = unsafe { PCWSTR(monitor.szDevice.as_ptr()).to_hstring() };
            self.rate.want(Some(Target { screen, fps }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILM: f64 = 24000. / 1001.;

    #[test]
    fn whole_numbers_stand_for_broken_ones() {
        for (rate, hertz) in [(23, FILM), (24, 24.), (59, 59.94), (60, 60.), (119, 119.88), (144, 144.), (165, 165.)] {
            assert!((exact(rate) - hertz).abs() < 0.001, "{rate}");
        }
    }

    #[test]
    fn takes_the_highest_multiple() {
        let rates = [23, 24, 25, 30, 50, 59, 60, 100, 119, 120, 144, 165];
        assert_eq!(best(60, &rates, 24.), Some(144));
        assert_eq!(best(60, &rates, 25.), Some(100));
        assert_eq!(best(60, &rates, 50.), Some(100));
        assert_eq!(best(165, &rates, 60.), Some(120));
        assert_eq!(best(60, &[59, 60], 24.), None, "nothing suits");
        assert_eq!(best(60, &[], 24.), None);
    }

    #[test]
    fn stays_where_it_is_when_that_suits() {
        for fps in [FILM, 24., 29.97, 30., 60., 48.] {
            assert_eq!(best(240, &[60, 120, 144, 240], fps), Some(240), "{fps}");
        }
        assert_eq!(best(240, &[60, 200, 240], 25.), Some(200));
    }

    #[test]
    fn takes_the_closer_one_of_two() {
        assert_eq!(best(60, &[60, 119, 120], FILM), Some(119));
        assert_eq!(best(60, &[60, 120, 119], 24.), Some(120));
        assert_eq!(best(60, &[23, 24, 60], FILM), Some(23));
        assert_eq!(best(60, &[60, 120], FILM), Some(120));
    }

    /// Only reads the list and asks whether Windows would take a mode.
    #[test]
    fn windows_would_take_its_own_modes() {
        let screen = HSTRING::from(r"\\.\DISPLAY1");
        // There is no screen where releases are built.
        let Some(current) = mode(&screen, ENUM_CURRENT_SETTINGS) else { return };
        let rates = rates(&screen, &current);
        assert!(rates.contains(&current.dmDisplayFrequency), "{rates:?}");
        const { assert!(ONLY_TEST) };
        for rate in rates {
            assert!(change(&screen, Some(&DEVMODEW { dmDisplayFrequency: rate, ..current })), "{rate}");
        }
    }
}
