#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod icons;
mod menus;
mod player;
mod startup;
mod theme;
mod video_layer;
mod widgets;
mod window;

fn main() {
    startup::init_log();
    startup::trace("main");
    // libmpv takes about as long to load as the window takes to open, so both happen at once.
    let link = player::start(std::env::args_os().skip(1).map(|file| file.to_string_lossy().into_owned()).collect());
    gpui_platform::application().run(move |cx| {
        theme::init(cx);
        window::open(player::Player::new(link, cx), cx);
    });
}
