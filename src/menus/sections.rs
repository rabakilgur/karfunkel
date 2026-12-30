//! Pages of the gear menu about the parts of a file: chapters, loops, video tracks and editions.

use gpui::{Context, Window};

use super::{Menu, Page, tracks::describe};
use crate::{
    icons,
    language::{Text, tr},
    player::state::{State, TrackKind},
    widgets::{choice_row, hint_choice_row, separator, value_row},
    window::time_text,
};

pub fn chapters(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let state = menu.player.state(cx);
    let current = current_chapter(state);
    let chapters = state.chapters.clone().into_iter().enumerate();
    Page::new(tr("Chapters")).rows(chapters.map(|(index, chapter)| {
        let name = chapter.title.unwrap_or_else(|| tr("Chapter {}").with(&[&(index + 1)]));
        let on_click = cx.listener(move |menu: &mut Menu, _, _, _| menu.player.set("chapter", index as i64));
        hint_choice_row(("chapter", index), name, time_text(chapter.time), current == Some(index), on_click)
    }))
}

pub fn current_chapter(state: &State) -> Option<usize> {
    state.chapters.iter().rposition(|chapter| chapter.time <= state.time)
}

/// The ends of the A-B loop, as far as they are set.
fn section(state: &State) -> (Option<f64>, Option<f64>) {
    (state.value("ab-loop-a").as_f64(), state.value("ab-loop-b").as_f64())
}

pub fn repeat_name(state: &State) -> Text {
    match (section(state), state.repeat) {
        ((Some(_), Some(_)), _) => tr("Section"),
        (_, true) => tr("File"),
        _ => tr("Off"),
    }
}

pub fn repeat(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let state = menu.player.state(cx);
    let (current, (start, end)) = (repeat_name(state), section(state));
    let time = |time: Option<f64>| time.map_or(tr("Not set").into(), time_text);
    fn choose(menu: &Menu, file: bool) {
        menu.player.set("ab-loop-a", "no");
        menu.player.set("ab-loop-b", "no");
        menu.player.set("loop-file", if file { "inf" } else { "no" });
    }
    Page::new(tr("Repeat"))
        .row(choice_row(tr("Off"), "", current == tr("Off"), cx.listener(|menu, _, _, _| choose(menu, false))))
        .row(choice_row(
            tr("The whole file"),
            "",
            current == tr("File"),
            cx.listener(|menu, _, _, _| choose(menu, true)),
        ))
        .row(separator())
        .row(value_row(
            icons::START,
            tr("Section starts here"),
            tr("Repeats only a part of the file. A click takes the current position as its start."),
            time(start),
            cx.listener(|menu, _, _, _| {
                menu.player.command(&["expand-properties", "set", "ab-loop-a", "${=time-pos}"])
            }),
        ))
        .row(value_row(
            icons::END,
            tr("Section ends here"),
            tr("A click takes the current position as the end of the part to repeat."),
            time(end),
            cx.listener(|menu, _, _, _| {
                menu.player.command(&["expand-properties", "set", "ab-loop-b", "${=time-pos}"])
            }),
        ))
}

pub fn video_tracks(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let tracks = menu.player.state(cx).tracks.clone().into_iter().filter(|track| track.kind == TrackKind::Video);
    Page::new(tr("Video track")).rows(tracks.map(|track| {
        let (name, details) = describe(&track);
        let on_click = cx.listener(move |menu: &mut Menu, _, _, _| menu.player.set("vid", track.id));
        hint_choice_row(("video", track.id as u64), name, details, track.selected, on_click)
    }))
}

pub fn editions(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let state = menu.player.state(cx);
    let current = state.value("current-edition").as_i64();
    let names = edition_names(state).into_iter().enumerate();
    Page::new(tr("Edition")).rows(names.map(|(index, name)| {
        let index = index as i64;
        let on_click = cx.listener(move |menu: &mut Menu, _, _, _| menu.player.set("edition", index));
        hint_choice_row(("edition", index as u64), name, "", current == Some(index), on_click)
    }))
}

pub fn edition_names(state: &State) -> Vec<String> {
    let editions = state.value("edition-list").items().iter().enumerate();
    editions
        .map(|(index, edition)| match edition.get("title").as_str() {
            Some(title) => title.to_owned(),
            None => tr("Edition {}").with(&[&(index + 1)]),
        })
        .collect()
}
