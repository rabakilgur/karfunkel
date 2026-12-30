//! Notices when headphones and other sound devices disappear.

use std::{
    sync::{Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::PROPERTYKEY,
        Media::Audio::{
            DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
            IMMNotificationClient_Impl, MMDeviceEnumerator, eMultimedia, eRender,
        },
        System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree},
    },
    core::{PCWSTR, Result, implement},
};

use super::{
    messages::{Signal, send},
    rate,
};

/// Windows may name the next default device before it says that the last one has gone.
const SHORTLY: Duration = Duration::from_secs(3);

/// The default device, and the one before with the time it stopped being that.
#[derive(Default)]
struct Standard {
    now: String,
    before: Option<(String, Instant)>,
}

impl Standard {
    fn change(&mut self, id: String, time: Instant) {
        if id != self.now {
            self.before = Some((std::mem::replace(&mut self.now, id), time));
        }
    }

    fn was(&self, id: &str, time: Instant) -> bool {
        self.now == id || self.before.as_ref().is_some_and(|(before, end)| before == id && time - *end < SHORTLY)
    }
}

/// Whether mpv plays on this device. Its `audio-device` is `auto` for the default one, or `wasapi/` and the end of an id.
pub fn plays_on(id: &str, default: bool, chosen: &str) -> bool {
    match chosen.strip_prefix("wasapi/") {
        Some(chosen) => !chosen.is_empty() && id.ends_with(chosen),
        None => default && matches!(chosen, "" | "auto" | "wasapi"),
    }
}

#[implement(IMMNotificationClient)]
struct Watcher {
    default: Mutex<Standard>,
    send: fn(Signal),
}

impl Watcher {
    fn default(&self) -> MutexGuard<'_, Standard> {
        self.default.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn gone(&self, id: &PCWSTR) {
        // SAFETY: Windows hands over a terminated text.
        let id = unsafe { id.to_string() }.unwrap_or_default();
        let default = self.default().was(&id, Instant::now());
        // A screen with speakers disappears for a moment when its mode changes, which is no reason to pause.
        if !rate::switching() {
            (self.send)(Signal::DeviceGone(id, default));
        }
    }
}

// Windows calls these on threads of its own.
impl IMMNotificationClient_Impl for Watcher_Impl {
    fn OnDeviceStateChanged(&self, id: &PCWSTR, state: DEVICE_STATE) -> Result<()> {
        if state != DEVICE_STATE_ACTIVE {
            self.gone(id);
        }
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, id: &PCWSTR) -> Result<()> {
        self.gone(id);
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, id: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eMultimedia {
            // There is none when the last device has gone.
            // SAFETY: Windows hands over a terminated text or null.
            let id = if id.is_null() { String::new() } else { unsafe { id.to_string() }.unwrap_or_default() };
            self.default().change(id, Instant::now());
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// Keeps the connection to Windows' sound service on a thread of its own, as making it takes a while.
pub fn watch() {
    let watch = || {
        let register = || {
            // SAFETY: COM stays initialized as long as the thread, which never ends. The id is freed once after the copy.
            unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
                let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                // Fails without any device.
                let id = devices.GetDefaultAudioEndpoint(eRender, eMultimedia).and_then(|device| device.GetId());
                let now = id.map_or_else(
                    |_| String::new(),
                    |id| {
                        let text = id.to_string().unwrap_or_default();
                        CoTaskMemFree(Some(id.0.cast()));
                        text
                    },
                );
                let default = Mutex::new(Standard { now, before: None });
                let watcher: IMMNotificationClient = Watcher { default, send }.into();
                devices.RegisterEndpointNotificationCallback(&watcher)?;
                Result::Ok((devices, watcher))
            }
        };
        match register() {
            // Both have to live on.
            Ok(_registered) => loop {
                thread::park();
            },
            Err(error) => log::warn!("nobody will tell when headphones disconnect: {error}"),
        }
    };
    if let Err(error) = thread::Builder::new().name("devices".into()).spawn(watch) {
        log::warn!("devices: {error}");
    }
}

#[cfg(test)]
mod tests {
    use windows::{
        Win32::Media::Audio::{DEVICE_STATE_UNPLUGGED, eCapture, eCommunications},
        core::HSTRING,
    };

    use super::*;

    const HEADPHONES: &str = "{0.0.0.00000000}.{aaaa}";
    const SPEAKERS: &str = "{0.0.0.00000000}.{bbbb}";

    #[test]
    fn only_the_device_that_plays_counts() {
        assert!(plays_on(HEADPHONES, true, "auto"));
        assert!(plays_on(HEADPHONES, true, ""));
        assert!(!plays_on(HEADPHONES, false, "auto"));
        assert!(plays_on(HEADPHONES, false, "wasapi/{aaaa}"));
        assert!(!plays_on(SPEAKERS, true, "wasapi/{aaaa}"), "the default device is not in use");
        assert!(!plays_on(HEADPHONES, true, "null"));
    }

    #[test]
    fn the_default_device_counts_for_a_moment_longer() {
        let start = Instant::now();
        let mut default = Standard { now: HEADPHONES.into(), before: None };
        assert!(default.was(HEADPHONES, start));
        default.change(SPEAKERS.into(), start);
        default.change(SPEAKERS.into(), start + Duration::from_secs(1));
        assert!(default.was(HEADPHONES, start + Duration::from_secs(1)), "Windows was quicker with the next one");
        assert!(!default.was(HEADPHONES, start + Duration::from_secs(4)), "switched before");
        assert!(default.was(SPEAKERS, start + Duration::from_secs(4)));
    }

    #[test]
    fn windows_reports_what_has_gone() {
        static SENT: Mutex<Vec<Signal>> = Mutex::new(Vec::new());
        let default = Mutex::new(Standard { now: HEADPHONES.into(), before: None });
        let send = |signal| SENT.lock().unwrap().push(signal);
        let watcher: IMMNotificationClient = Watcher { default, send }.into();
        let (headphones, speakers) = (HSTRING::from(HEADPHONES), HSTRING::from(SPEAKERS));
        // SAFETY: the texts are terminated.
        unsafe {
            watcher.OnDefaultDeviceChanged(eCapture, eMultimedia, &speakers).unwrap();
            watcher.OnDefaultDeviceChanged(eRender, eCommunications, &speakers).unwrap();
            watcher.OnDeviceStateChanged(&speakers, DEVICE_STATE_UNPLUGGED).unwrap();
            watcher.OnDefaultDeviceChanged(eRender, eMultimedia, &speakers).unwrap();
            watcher.OnDeviceStateChanged(&speakers, DEVICE_STATE_ACTIVE).unwrap();
            watcher.OnDeviceStateChanged(&headphones, DEVICE_STATE_UNPLUGGED).unwrap();
            watcher.OnDefaultDeviceChanged(eRender, eMultimedia, PCWSTR::null()).unwrap();
        }
        let expected = [Signal::DeviceGone(SPEAKERS.into(), false), Signal::DeviceGone(HEADPHONES.into(), true)];
        assert_eq!(*SENT.lock().unwrap(), expected);
    }
}
