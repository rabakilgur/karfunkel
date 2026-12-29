//! The settings panel.

use gpui::{App, Context, Render, Window, div, prelude::*, px};
use karfunkel_core::paths;

use crate::{
    icons, theme,
    widgets::{action_row, note_row, sheet},
};

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

pub fn open(window: &mut Window, cx: &mut App) {
    let settings = cx.new(|_| Settings);
    sheet::open("Settings", px(640.), Some(px(480.)), settings, window, cx);
}

struct Settings;

impl Render for Settings {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .py(px(4.))
            .border_t_1()
            .border_color(theme::border())
            .child(note_row(format!("Karfunkel {}", env!("CARGO_PKG_VERSION"))))
            .child(action_row(icons::OPEN, "Open configuration folder", |_, _, cx| {
                cx.background_executor().spawn(async { std::fs::create_dir_all(paths::config_dir()) }).detach();
                cx.open_with_system(&paths::config_dir());
            }))
            .child(action_row(icons::MENU, "Source code", |_, _, cx| cx.open_url(REPOSITORY)))
    }
}
