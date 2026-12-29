#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod icons;
mod menus;
mod player;
mod settings;
mod startup;
mod theme;
mod update;
mod video_layer;
mod widgets;
mod window;

fn main() {
    startup::init_log();
    startup::trace("main");
    // libmpv takes about as long to load as the window takes to open, so both happen at once.
    let settings = settings::load();
    let files = std::env::args_os().skip(1).map(|file| file.to_string_lossy().into_owned()).collect();
    let link = player::start(files, settings.clone());
    gpui_platform::application().run(move |cx| {
        settings::init(settings, cx);
        theme::init(cx);
        update::init(cx);
        window::open(player::Player::new(link, cx), cx);
    });
    update::finish();
}
