//! The popover of the subtitle button.

use gpui::{Context, PathPromptOptions, Window};

use super::{Menu, Page, delay, delay_text, tracks::describe};
use crate::{
    icons,
    player::state::TrackKind,
    settings,
    widgets::{
        Slider, action_row, choice_row, hint_choice_row, icon_slider_row, note_row, separator, stepper_row, toggle_row,
    },
    window::toast,
};

pub fn subtitles(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let state = menu.player.state(cx);
    let tracks: Vec<_> = state.tracks.iter().filter(|track| track.kind == TrackKind::Subtitles).cloned().collect();
    let load = action_row(icons::OPEN, "Load file…", cx.listener(|menu, _, _, cx| load(menu, cx)));
    let page = Page::new("Subtitles");
    if tracks.is_empty() {
        return page.row(note_row("This file has no subtitles")).row(load);
    }
    let off = !tracks.iter().any(|track| track.selected);
    let (sub_delay, size, position) =
        (state.number("sub-delay"), state.number("sub-scale"), 100. - state.number("sub-pos"));
    let keeps_styling = !matches!(&*state.text("sub-ass-override"), "force" | "strip");
    let place = match position {
        0. => "Bottom".into(),
        100. => "Top".into(),
        _ => format!("{position:.0} % up"),
    };
    let (scale, lift) = (menu.player.clone(), menu.player.clone());
    page.row(choice_row("Off", "", off, cx.listener(|menu, _, _, _| menu.player.set("sid", "no"))))
        .rows(tracks.into_iter().map(|track| {
            let (name, details) = describe(&track);
            let on_click = cx.listener(move |menu: &mut Menu, _, _, _| menu.player.set("sid", track.id));
            hint_choice_row(("subtitles", track.id as u64), name, details, track.selected, on_click)
        }))
        .row(load)
        .row(separator())
        .row(stepper_row(
            icons::DELAY,
            "Delay",
            delay_text(sub_delay),
            sub_delay != 0.,
            cx.processor(move |menu, step: Option<f64>, _, _| {
                menu.player.set("sub-delay", delay(sub_delay, step));
            }),
        ))
        .row(icon_slider_row(
            icons::TEXT_SIZE,
            "Size",
            format!("{:.0} %", size * 100.),
            Slider::new("Subtitle size", (0.5, 2.), size, 0.05, move |size, _, cx| {
                settings::set(&scale, "sub-scale", size, cx);
            }),
        ))
        .row(icon_slider_row(
            icons::POSITION,
            "Position",
            place,
            Slider::new("Subtitle position", (0., 100.), position, 1., move |position, _, cx| {
                settings::set(&lift, "sub-pos", 100. - position, cx);
            }),
        ))
        .row(toggle_row(
            icons::STYLE,
            "Keep the file's own style",
            keeps_styling,
            cx.listener(move |menu, _, _, cx| {
                settings::set(&menu.player, "sub-ass-override", if keeps_styling { "force" } else { "scale" }, cx);
            }),
            cx,
        ))
}

fn load(menu: &mut Menu, cx: &mut Context<Menu>) {
    menu.close(cx);
    let options = PathPromptOptions { files: true, directories: false, multiple: true, prompt: None };
    let (picked, player) = (cx.prompt_for_paths(options), menu.player.clone());
    cx.spawn(async move |_, cx| {
        let Ok(Ok(Some(files))) = picked.await else { return };
        for file in files {
            let loading = cx.update(|cx| player.run(&["sub-add", &file.to_string_lossy()], cx));
            if let Err(error) = loading.await {
                log::error!("{}: {error:#}", file.display());
                let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                cx.update(|cx| toast::show(format!("There are no subtitles in {name}"), cx));
            }
        }
    })
    .detach();
}
