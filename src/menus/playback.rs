//! The gear button's popover.

use gpui::{Context, Window};

use super::{Menu, Page, open_dialog, settings, share, transcode};
use crate::{
    icons,
    widgets::{Slider, action_row, choice_row, link_row, slider_row, toggle_row},
};

const SPEEDS: [f64; 8] = [0.25, 0.5, 0.75, 1., 1.25, 1.5, 1.75, 2.];

pub fn main(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let state = menu.player.state(cx);
    let (speed, repeat, idle) = (state.speed, state.repeat, state.idle);
    let page = Page::new("Menu").row(action_row(
        icons::OPEN,
        "Open file…",
        cx.listener(|menu, _, _, cx| {
            open_dialog(&menu.player, cx);
            menu.close(cx);
        }),
    ));
    let settings = action_row(
        icons::MENU,
        "Settings",
        cx.listener(|menu, _, window, cx| {
            menu.close(cx);
            settings::open(window, cx);
        }),
    );
    let convert = transcode::menu_row(menu, cx);
    if idle {
        return page.rows(convert).row(settings);
    }
    page.row(link_row(
        icons::SPEED,
        "Playback speed",
        speed_name(speed),
        cx.listener(|menu, _, _, cx| menu.push(self::speed, cx)),
    ))
    .row(toggle_row(
        icons::REPEAT,
        "Repeat",
        repeat,
        cx.listener(move |menu, _, _, _| menu.player.set("loop-file", if repeat { "no" } else { "inf" })),
        cx,
    ))
    .rows(convert)
    .row(share::menu_row(cx))
    .row(settings)
}

pub fn speed(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let speed = menu.player.state(cx).speed;
    let player = menu.player.clone();
    let slider = Slider::new("Speed", (0.25, 4.), speed, 0.05, move |speed, _, _| player.set("speed", speed));
    Page::new("Playback speed").row(slider_row("Custom", format!("{speed:.2}×"), slider)).rows(SPEEDS.map(|choice| {
        choice_row(
            speed_name(choice),
            "",
            (speed - choice).abs() < 0.001,
            cx.listener(move |menu, _, _, cx| {
                menu.player.set("speed", choice);
                menu.back(cx);
            }),
        )
    }))
}

fn speed_name(speed: f64) -> String {
    if speed == 1. { "Normal".into() } else { format!("{}×", (speed * 100.).round() / 100.) }
}
