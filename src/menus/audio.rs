//! The popover of the audio button.

use gpui::{Context, Window};

use super::{
    Menu, Page,
    choices::{self, Choice},
    delay, delay_text,
    equalizer::{self, equalizer},
    tracks::describe,
};
use crate::{
    icons,
    player::state::{State, TrackKind},
    settings,
    widgets::{hint_choice_row, link_row, note_row, separator, stepper_row, toggle_row},
};

const CHANNELS: &[Choice] = &[("Automatic", "Whatever the output device takes", "auto-safe"), ("Stereo", "", "stereo")];

/// The volume in percent up to which "Boost volume" goes.
pub const BOOSTED: f64 = 200.;

pub fn audio(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    menu.player.watch_devices();
    let state = menu.player.state(cx);
    let tracks: Vec<_> = state.tracks.iter().filter(|track| track.kind == TrackKind::Audio).cloned().collect();
    let page = Page::new("Audio");
    if tracks.is_empty() {
        return page.row(note_row("This file has no sound"));
    }
    let (audio_delay, boosted) = (state.number("audio-delay"), state.number("volume-max") >= BOOSTED);
    let device =
        devices(state).into_iter().find(|device| device.selected).map_or("Custom".into(), |device| device.name);
    let settings = settings::get(cx);
    let even = settings.even_loudness;
    let channels = if settings.mono { "Mono" } else { choices::label(CHANNELS, &state.text("audio-channels")) };
    page.rows(tracks.into_iter().map(|track| {
        let (name, details) = describe(&track);
        let on_click = cx.listener(move |menu: &mut Menu, _, _, _| menu.player.set("aid", track.id));
        hint_choice_row(("audio", track.id as u64), name, details, track.selected, on_click)
    }))
    .row(separator())
    .row(link_row(icons::DEVICE, "Output", device, cx.listener(|menu, _, _, cx| menu.push(output, cx))))
    .row(link_row(icons::CHANNELS, "Channels", channels, cx.listener(|menu, _, _, cx| menu.push(self::channels, cx))))
    .row(link_row(
        icons::EQUALIZER,
        "Equalizer",
        equalizer::preset_name(&settings.equalizer),
        cx.listener(|menu, _, _, cx| menu.push(equalizer, cx)),
    ))
    .row(stepper_row(
        icons::DELAY,
        "Delay",
        delay_text(audio_delay),
        audio_delay != 0.,
        cx.processor(move |menu, step: Option<f64>, _, _| {
            menu.player.set("audio-delay", delay(audio_delay, step));
        }),
    ))
    .row(toggle_row(
        icons::LOUDNESS,
        "Even out loudness",
        even,
        cx.listener(move |menu, _, _, cx| {
            settings::update(cx, |settings| settings.even_loudness = !even);
            menu.player.command(&settings::get(cx).loudness_filter());
        }),
        cx,
    ))
    .row(toggle_row(
        icons::BOOST,
        "Boost volume",
        boosted,
        cx.listener(move |menu, _, _, cx| {
            if boosted {
                if menu.player.state(cx).volume > 100. {
                    menu.player.set("volume", 100.);
                }
                settings::reset(&menu.player, "volume-max", cx);
            } else {
                settings::set(&menu.player, "volume-max", BOOSTED, cx);
            }
        }),
        cx,
    ))
}

fn channels(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    fn mix(menu: &Menu, mono: bool, cx: &mut Context<Menu>) {
        if settings::get(cx).mono != mono {
            settings::update(cx, |settings| settings.mono = mono);
            menu.player.command(&settings::get(cx).mono_filter());
        }
    }
    let (current, mono) = (menu.player.state(cx).text("audio-channels"), settings::get(cx).mono);
    let rows = CHANNELS.iter().map(|&(label, hint, value)| {
        let on_click = cx.listener(move |menu: &mut Menu, _, _, cx| {
            mix(menu, false, cx);
            settings::set(&menu.player, "audio-channels", value, cx);
        });
        hint_choice_row(label, label, hint, !mono && current == value, on_click)
    });
    let rows: Vec<_> = rows.collect();
    let on_click = cx.listener(|menu: &mut Menu, _, _, cx| mix(menu, true, cx));
    Page::new("Channels").rows(rows).row(hint_choice_row("Mono", "Mono", "The same on both ears", mono, on_click))
}

struct Device {
    id: String,
    name: String,
    /// The sound card it belongs to.
    hint: String,
    selected: bool,
}

/// The outputs mpv knows, as soon as it has told them.
fn devices(state: &State) -> Vec<Device> {
    let current = state.text("audio-device");
    let listed = state.value("audio-device-list").items().iter().filter_map(|device| {
        let (id, description) = (device.get("name").as_str()?, device.get("description").as_str()?);
        // Everything else are other ways to the same devices.
        id.starts_with("wasapi/").then_some(())?;
        let (name, hint) = description.rsplit_once(" (").unwrap_or((description, ""));
        Some((id.to_owned(), name.to_owned(), hint.trim_end_matches(')').to_owned()))
    });
    std::iter::once(("auto".into(), "Default".into(), "Follows Windows".into()))
        .chain(listed)
        .map(|(id, name, hint)| Device { selected: id == current, id, name, hint })
        .collect()
}

fn output(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    Page::new("Output").rows(devices(menu.player.state(cx)).into_iter().enumerate().map(|(index, device)| {
        let on_click =
            cx.listener(move |menu: &mut Menu, _, _, cx| settings::set(&menu.player, "audio-device", &*device.id, cx));
        hint_choice_row(("device", index), device.name, device.hint, device.selected, on_click)
    }))
}
