//! What Windows tells the window apart from what GPUI handles, for the parts that wait for it.
//!
//! Messages can arrive while GPUI is busy with the window, so what they lead to goes through a channel.

use std::sync::OnceLock;

use async_channel::{Receiver, Sender};
use gpui::{Context, Window};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification},
    UI::{
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::{WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK},
    },
};

use super::{PlayerWindow, devices, ratio, taskbar};
use crate::{player::state::TrackKind, settings};

#[derive(Clone, Debug, PartialEq)]
pub enum Signal {
    /// The buttons in the taskbar's preview.
    PlayPause,
    Next,
    /// The user has let go of the window's edge or title bar.
    Released,
    Locked,
    /// A sound device has gone. The flag says whether it was the default one.
    DeviceGone(String, bool),
}

static SIGNALS: OnceLock<Sender<Signal>> = OnceLock::new();

/// May be called from any thread.
pub fn send(signal: Signal) {
    if let Some(signals) = SIGNALS.get() {
        let _ = signals.try_send(signal);
    }
}

unsafe extern "system" fn answer(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if message == WM_WTSSESSION_CHANGE && wparam.0 as u32 == WTS_SESSION_LOCK {
        send(Signal::Locked);
    }
    let answer = ratio::answer(window, message, wparam, lparam).or_else(|| taskbar::answer(window, message, wparam));
    // SAFETY: passes on what Windows has just handed over.
    answer.unwrap_or_else(|| unsafe { DefSubclassProc(window, message, wparam, lparam) })
}

fn listen(window: HWND) -> Receiver<Signal> {
    let (sender, signals) = async_channel::unbounded();
    let _ = SIGNALS.set(sender);
    // SAFETY: the window belongs to this thread, and `answer` lives as long as the program.
    unsafe {
        // The subclass that keeps the screen saver away has the number 0.
        if !SetWindowSubclass(window, Some(answer), 1, 0).as_bool() {
            log::warn!("the window can't listen to Windows");
        }
        if let Err(error) = WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) {
            log::warn!("nobody will tell when the computer is locked: {error}");
        }
    }
    signals
}

impl PlayerWindow {
    pub(super) fn follow_windows(handle: HWND, window: &Window, cx: &mut Context<Self>) {
        let signals = listen(handle);
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(signal) = signals.recv().await {
                if this.update_in(cx, |this, _, cx| this.react(&signal, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        devices::watch();
    }

    fn react(&mut self, signal: &Signal, cx: &mut Context<Self>) {
        log::info!("{signal:?}");
        let (state, settings) = (self.player.state(cx), settings::get(cx));
        let pause = match signal {
            Signal::PlayPause => return self.toggle_pause(cx),
            Signal::Next => return self.player.command(&["playlist-next"]),
            Signal::Released => return self.follow_ratio(cx),
            // Music goes on without a picture.
            Signal::Locked => settings.pause_locked && state.moves(),
            Signal::DeviceGone(id, default) => {
                let hears = !state.muted && state.track(TrackKind::Audio).is_some();
                settings.pause_unplugged && hears && devices::plays_on(id, *default, &state.text("audio-device"))
            }
        };
        // Neither the sound nor the picture is here while a TV plays.
        if pause && state.playing() && !state.on_tv {
            self.player.set("pause", true);
        }
    }
}
