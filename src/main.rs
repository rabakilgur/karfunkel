#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod icons;
mod language;
mod menus;
mod player;
mod recent;
mod remembered;
mod settings;
mod speech;
mod startup;
mod theme;
mod update;
mod video_layer;
mod widgets;
mod window;

use windows::{Win32::System::Threading::CreateMutexW, core::w};

fn main() {
    startup::init_log();
    startup::trace("main");
    // The uninstaller waits until this is gone, which is when the program has ended.
    // SAFETY: the name is a valid string.
    let _ = unsafe { CreateMutexW(None, false, w!(r"Local\Karfunkel is running")) };
    // libmpv takes about as long to load as the window takes to open, so both happen at once.
    let settings = settings::load();
    language::choose(settings.language);
    recent::switch(settings.show_recent);
    let files = std::env::args_os().skip(1).map(|file| file.to_string_lossy().into_owned()).collect();
    let link = player::start(files, settings.clone());
    gpui_platform::application().run(move |cx| {
        settings::init(settings, cx);
        theme::init(cx);
        update::init(cx);
        let player = player::Player::new(link, cx);
        speech::Speech::init(player.clone(), cx);
        window::open(player, cx);
    });
    update::finish();
}
