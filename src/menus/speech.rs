//! The page that creates subtitles from what is said.

use gpui::{AnyElement, Context, Window, prelude::*};
use karfunkel_core::speech::{MODEL_SIZE, has_model, supported};

use super::{Menu, Page, tracks::LANGUAGES};
use crate::{
    icons,
    language::tr,
    speech::{Status, speech},
    widgets::{action_row, choice_row, link_row, note_row, toggle_row},
};

/// The row that leads to the page, if the current video has something to listen to.
pub fn row(cx: &mut Context<Menu>) -> Option<AnyElement> {
    let speech = speech(cx).read(cx);
    let value = match speech.status() {
        Status::Idle => String::new(),
        Status::Downloading(fraction) | Status::Working(fraction) => format!("{:.0} %", fraction * 100.),
    };
    let row = link_row(
        icons::SPEECH,
        tr("Create subtitles…"),
        tr(
            "Listens to the video and writes down what is said. Your computer does it by itself, nothing is sent anywhere.",
        ),
        value,
        cx.listener(|menu, _, _, cx| menu.push(page, cx)),
    );
    (supported() && speech.possible(cx)).then(|| row.into_any_element())
}

fn page(_: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let page = Page::new(tr("Create subtitles"));
    let state = speech(cx).read(cx);
    let megabytes = MODEL_SIZE.div_ceil(1_000_000);
    let stop =
        |label| action_row(icons::CLOSE, label, |_, _, cx| speech(cx).clone().update(cx, |speech, cx| speech.stop(cx)));
    match state.status() {
        Status::Downloading(fraction) => {
            let percent = (fraction * 100.).round();
            return page
                .row(note_row(tr("Downloading: {} % of {} MB").with(&[&percent, &megabytes])))
                .row(stop(tr("Cancel")));
        }
        Status::Working(fraction) => {
            let percent = (fraction * 100.).round();
            return page
                .row(note_row(tr("{} % done. You can keep watching, the subtitles grow meanwhile.").with(&[&percent])))
                .row(stop(tr("Stop and keep what is done")));
        }
        Status::Idle => {}
    }
    let (language, translate) = (state.language, state.translate);
    let name = LANGUAGES.iter().find(|(code, ..)| Some(*code) == language).map_or(tr("Automatic"), |(.., name)| *name);
    let page = page
        .row(link_row(
            icons::LANGUAGE,
            tr("Spoken language"),
            tr("Is recognised by itself. Choose it if that goes wrong, for example when the video begins in another language."),
            name,
            cx.listener(|menu, _, _, cx| menu.push(languages, cx)),
        ))
        .row(toggle_row(
            icons::TRANSLATE,
            tr("Translate into English"),
            tr("Writes the subtitles in English, whatever is spoken. Other languages are not possible."),
            translate,
            |_, _, cx| {
                speech(cx).clone().update(cx, |speech, cx| {
                    speech.translate = !speech.translate;
                    cx.notify();
                });
            },
            cx,
        ));
    let start = |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
        speech(cx).clone().update(cx, |speech, cx| speech.start(cx))
    };
    if has_model() {
        page.row(action_row(icons::SPEECH, tr("Start"), start))
    } else {
        page.row(note_row(tr("The first time, this needs a download of {} MB.").with(&[&megabytes]))).row(action_row(
            icons::DOWNLOAD,
            tr("Download and start"),
            start,
        ))
    }
}

fn languages(_: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let current = speech(cx).read(cx).language;
    let mut languages = LANGUAGES.to_vec();
    // The names come in another order in every language.
    languages.sort_by_key(|(.., name)| name.get().replace('ä', "a").replace('ü', "u"));
    let languages = languages.into_iter().map(|(code, _, name)| (Some(code), name));
    Page::new(tr("Spoken language")).rows(std::iter::once((None, tr("Automatic"))).chain(languages).map(
        |(code, name)| {
            let choose = cx.listener(move |menu: &mut Menu, _, _, cx| {
                speech(cx).clone().update(cx, |speech, cx| {
                    speech.language = code;
                    cx.notify();
                });
                menu.back(cx);
            });
            choice_row(name, "", code == current, choose)
        },
    ))
}
