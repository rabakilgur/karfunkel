//! The popover of the subtitle button.

use gpui::{Context, PathPromptOptions, Window};

use super::{Menu, Page, delay, delay_text, speech, tracks::describe};
use crate::{
    icons,
    language::tr,
    player::{replay, state::TrackKind},
    settings,
    widgets::{
        Slider, action_row, choice_row, hint_choice_row, icon_slider_row, note_row, separator, stepper_row, toggle_row,
        value_row,
    },
};

pub fn subtitles(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let create = speech::row(cx);
    let state = menu.player.state(cx);
    let tracks: Vec<_> = state.tracks.iter().filter(|track| track.kind == TrackKind::Subtitles).cloned().collect();
    let load = action_row(icons::OPEN, tr("Load file…"), cx.listener(|menu, _, _, cx| load(menu, cx)));
    let page = Page::new(tr("Subtitles"));
    if tracks.is_empty() {
        return page.row(note_row(tr("This file has no subtitles"))).row(load).rows(create);
    }
    let off = !tracks.iter().any(|track| track.selected);
    let (sub_delay, size, position) =
        (state.number("sub-delay"), state.number("sub-scale"), 100. - state.number("sub-pos"));
    let keeps_styling = !matches!(&*state.text("sub-ass-override"), "force" | "strip");
    let place = match position {
        0. => tr("Bottom").into(),
        100. => tr("Top").into(),
        _ => tr("{} % up").with(&[&position.round()]),
    };
    let key = if state.binding(replay::KEY) == Some(replay::COMMAND) { replay::KEY } else { "" }.to_uppercase();
    let (scale, lift) = (menu.player.clone(), menu.player.clone());
    page.row(choice_row(tr("Off"), "", off, cx.listener(|menu, _, _, _| menu.player.set("sid", "no"))))
        .rows(tracks.into_iter().map(|track| {
            let (name, details) = describe(&track);
            let on_click = cx.listener(move |menu: &mut Menu, _, _, _| menu.player.set("sid", track.id));
            hint_choice_row(("subtitles", track.id as u64), name, details, track.selected, on_click)
        }))
        .row(load)
        .rows(create)
        .row(separator())
        .row(value_row(
            icons::SPEECH,
            tr("What did they say?"),
            tr("Jumps back a few seconds and shows subtitles up to here. Again, it goes back further."),
            key,
            cx.listener(|menu, _, _, cx| {
                menu.close(cx);
                menu.player.replay(cx);
            }),
        ))
        .row(stepper_row(
            icons::DELAY,
            tr("Delay"),
            tr("Shifts the subtitles when they don't match the speech. Plus shows them later, minus earlier."),
            delay_text(sub_delay),
            sub_delay != 0.,
            cx.processor(move |menu, step: Option<f64>, _, _| {
                menu.player.set("sub-delay", delay(sub_delay, step));
            }),
        ))
        .row(icon_slider_row(
            icons::TEXT_SIZE,
            tr("Size"),
            tr("Makes the subtitles larger or smaller, for example when you sit far from the screen."),
            format!("{:.0} %", size * 100.),
            Slider::new(tr("Subtitle size"), (0.5, 2.), size, 0.05, move |size, _, cx| {
                settings::set(&scale, "sub-scale", size, cx);
            }),
        ))
        .row(icon_slider_row(
            icons::POSITION,
            tr("Position"),
            tr("Moves the subtitles up, for example away from other text in the picture."),
            place,
            Slider::new(tr("Subtitle position"), (0., 100.), position, 1., move |position, _, cx| {
                settings::set(&lift, "sub-pos", 100. - position, cx);
            }),
        ))
        .row(toggle_row(
            icons::STYLE,
            tr("Keep the file's own style"),
            tr("Shows the fonts and colours that come with the subtitles. Switched off, they look as chosen in the settings."),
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
        let files = files.iter().map(|file| file.to_string_lossy().into_owned()).collect();
        cx.update(|cx| player.add_subtitles(files, cx));
    })
    .detach();
}
