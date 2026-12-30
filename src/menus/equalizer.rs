//! The equalizer page.

use std::time::Duration;

use gpui::{Context, Window, div, prelude::*, px};

use super::{Menu, Page};
use crate::{
    language::{Text, tr},
    settings::{self, BANDS, MAX_GAIN},
    widgets::{GainSlider, segments},
};

type Gains = [f64; BANDS.len()];

const NAMES: [&str; BANDS.len()] = ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];
const PRESETS: [(Text, Gains); 4] = [
    (tr("Flat"), [0.; BANDS.len()]),
    (tr("Bass"), [6., 5., 4., 2., 0., 0., 0., 0., 0., 0.]),
    (tr("Voice"), [-4., -3., -1., 0., 2., 4., 4., 3., 1., 0.]),
    (tr("Treble"), [0., 0., 0., 0., 0., 1., 2., 4., 5., 6.]),
];
/// How long the sliders have to rest before the filter is set up anew.
const SETTLED: Duration = Duration::from_millis(300);

fn preset(gains: &Gains) -> Option<usize> {
    PRESETS.iter().position(|(_, preset)| preset == gains)
}

pub fn preset_name(gains: &Gains) -> Text {
    preset(gains).map_or(tr("Custom"), |preset| PRESETS[preset].0)
}

pub fn equalizer(_: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let gains = settings::get(cx).equalizer;
    let presets = segments(
        PRESETS.iter().enumerate().map(|(index, (name, _))| (index, *name)),
        preset(&gains),
        cx.processor(|menu, index: usize, _, cx| {
            settings::update(cx, |settings| settings.equalizer = PRESETS[index].1);
            menu.player.command(&settings::get(cx).equalizer_filter());
        }),
    );
    let bands = (0..BANDS.len()).map(|band| {
        let menu = cx.entity().downgrade();
        GainSlider::new(NAMES[band], gains[band], MAX_GAIN, move |gain, _, cx| {
            let _ = menu.update(cx, |menu, cx| set_gain(menu, band, gain, cx));
        })
    });
    Page::new(tr("Equalizer"))
        .row(div().flex_none().px(px(10.)).pt(px(4.)).pb(px(8.)).flex().justify_center().child(presets))
        .row(div().flex_none().px(px(8.)).pb(px(6.)).flex().children(bands))
}

fn set_gain(menu: &Menu, band: usize, gain: f64, cx: &mut Context<Menu>) {
    let before = settings::get(cx).clone();
    settings::update(cx, |settings| settings.equalizer[band] = gain);
    let settings = settings::get(cx).clone();
    if settings.equalizer == before.equalizer {
        return;
    }
    if !before.equalizes() {
        return menu.player.command(&settings.equalizer_filter());
    }
    // Follows the slider without a gap, but mpv forgets it with the next seek. Setting up the filter lasts, but clicks.
    menu.player.command(&settings.gain_command(band));
    let player = menu.player.clone();
    cx.spawn(async move |_, cx| {
        cx.background_executor().timer(SETTLED).await;
        cx.update(|cx| {
            if settings::get(cx).equalizer == settings.equalizer {
                player.command(&settings.equalizer_filter());
            }
        });
    })
    .detach();
}
