//! The gear button's popover.

use gpui::{Context, Window};

use super::{Menu, Page, details, open_dialog, playlist, sections, settings, share, transcode};
use crate::{
    icons,
    language::{number, tr},
    player::{
        Player,
        state::{State, TrackKind},
    },
    widgets::{Slider, action_row, choice_row, link_row, separator, slider_row},
    window::toast,
};

const SPEEDS: [f64; 8] = [0.25, 0.5, 0.75, 1., 1.25, 1.5, 1.75, 2.];

pub fn main(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let state = menu.player.state(cx);
    let idle = state.idle;
    let page = Page::new(tr("Menu"))
        .row(action_row(
            icons::OPEN,
            tr("Open file…"),
            cx.listener(|menu, _, _, cx| {
                open_dialog(&menu.player, cx);
                menu.close(cx);
            }),
        ))
        .row(action_row(
            icons::LINK,
            tr("Open link from clipboard"),
            cx.listener(|menu, _, _, cx| {
                open_link(&menu.player, cx);
                menu.close(cx);
            }),
        ));
    let page = if idle {
        page.rows(transcode::menu_row(menu, cx)).row(separator())
    } else {
        let details = link_row(
            icons::INFO,
            tr("File details"),
            tr("What this file consists of: resolution, HDR, codecs, languages and bitrates."),
            "",
            cx.listener(|menu, _, _, cx| details::open(menu, cx)),
        );
        file_rows(menu, page, cx).row(separator()).row(details).row(action_row(
            icons::STATISTICS,
            tr("Playback statistics"),
            cx.listener(|menu, _, _, cx| {
                menu.player.command(&["script-binding", "stats/display-stats-toggle"]);
                menu.close(cx);
            }),
        ))
    };
    page.row(action_row(
        icons::MENU,
        tr("Settings"),
        cx.listener(|menu, _, window, cx| {
            menu.close(cx);
            settings::open(&menu.player, window, cx);
        }),
    ))
}

/// What there is to do with the open file.
fn file_rows(menu: &Menu, page: Page, cx: &mut Context<Menu>) -> Page {
    let state = menu.player.state(cx);
    let (speed, on_tv) = (speed_name(state.speed), state.on_tv);
    let repeat = sections::repeat_name(state);
    let chapter = sections::current_chapter(state);
    let chapters = (!state.chapters.is_empty())
        .then(|| tr("{} of {}").with(&[&chapter.map_or(0, |chapter| chapter + 1), &state.chapters.len()]));
    let videos = state.tracks.iter().filter(|track| track.kind == TrackKind::Video);
    let video = (videos.count() > 1).then(|| video_name(state));
    let editions = sections::edition_names(state);
    let edition = state.value("current-edition").as_i64().and_then(|index| editions.get(index as usize)).cloned();
    let edition = edition.filter(|_| editions.len() > 1);

    page.row(separator())
        .row(playlist::menu_row(menu, cx))
        // TVs only know the normal speed.
        .rows((!on_tv).then(|| {
            link_row(
                icons::SPEED,
                tr("Playback speed"),
                tr("Plays the video slower or faster, for example to get through a lecture."),
                speed,
                cx.listener(|menu, _, _, cx| menu.push(self::speed, cx)),
            )
        }))
        .rows(chapters.map(|value| {
            let on_click = cx.listener(move |menu: &mut Menu, _, _, cx| {
                menu.push(sections::chapters, cx);
                menu.show_row(chapter.unwrap_or(0));
            });
            link_row(
                icons::CHAPTERS,
                tr("Chapters"),
                tr("The parts of this video. Choose one to jump to it."),
                value,
                on_click,
            )
        }))
        .row(link_row(
            icons::REPEAT,
            tr("Repeat"),
            tr("Plays the file or a section of it again and again."),
            repeat,
            cx.listener(|menu, _, _, cx| menu.push(sections::repeat, cx)),
        ))
        .rows(video.map(|value| {
            let on_click = cx.listener(|menu: &mut Menu, _, _, cx| menu.push(sections::video_tracks, cx));
            link_row(
                icons::VIDEO,
                tr("Video track"),
                tr("This file has more than one picture, for example from another camera."),
                value,
                on_click,
            )
        }))
        .rows(edition.map(|value| {
            let on_click = cx.listener(|menu: &mut Menu, _, _, cx| menu.push(sections::editions, cx));
            link_row(
                icons::EDITION,
                tr("Edition"),
                tr("This file has more than one version of the film, for example a longer one."),
                value,
                on_click,
            )
        }))
        .row(separator())
        .rows((!on_tv).then(|| {
            action_row(
                icons::CAMERA,
                tr("Take a screenshot"),
                cx.listener(|menu, _, _, cx| {
                    screenshot(&menu.player, cx);
                    menu.close(cx);
                }),
            )
        }))
        .rows(transcode::menu_row(menu, cx))
        .row(share::menu_row(cx))
}

fn video_name(state: &State) -> String {
    state.track(TrackKind::Video).map_or(tr("Off").into(), |track| super::tracks::describe(track).0)
}

fn open_link(player: &Player, cx: &mut Context<Menu>) {
    let text = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
    match link(&text) {
        Some(link) => player.open(vec![link.to_owned()], cx),
        None => toast::show(tr("There is no link in the clipboard"), cx),
    }
}

/// The link, if the text is one and nothing else.
fn link(text: &str) -> Option<&str> {
    let link = text.trim();
    let (scheme, rest) = link.split_once("://")?;
    let is_link = !rest.is_empty() && !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric());
    (is_link && !link.contains(char::is_whitespace)).then_some(link)
}

fn screenshot(player: &Player, cx: &mut Context<Menu>) {
    let directory = player.state(cx).text("screenshot-dir");
    let folder = directory.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default().to_owned();
    let taken = player.run(&["no-osd", "screenshot"], cx);
    cx.spawn(async move |_, cx| {
        let result = taken.await;
        cx.update(|cx| match result {
            Ok(()) => toast::info(tr("Screenshot saved in {}").with(&[&folder]), cx),
            Err(error) => {
                log::error!("{error:#}");
                toast::show(tr("The screenshot could not be saved in {}").with(&[&folder]), cx);
            }
        });
    })
    .detach();
}

pub fn speed(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let speed = menu.player.state(cx).speed;
    let player = menu.player.clone();
    let slider = Slider::new(tr("Speed"), (0.25, 4.), speed, 0.05, move |speed, _, _| player.set("speed", speed));
    Page::new(tr("Playback speed"))
        .row(slider_row(
            tr("Custom"),
            tr("Any speed from a quarter to four times the normal one."),
            number(format!("{speed:.2}×")),
            slider,
        ))
        .rows(SPEEDS.map(|choice| {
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
    if speed == 1. { tr("Normal").into() } else { number(format!("{}×", (speed * 100.).round() / 100.)) }
}

#[cfg(test)]
mod tests {
    use super::link;

    #[test]
    fn only_links_are_opened() {
        assert_eq!(link(" https://example.org/a.mp4?b=c\r\n"), Some("https://example.org/a.mp4?b=c"));
        assert_eq!(link("rtsp://camera.local/1"), Some("rtsp://camera.local/1"));
        for text in ["", "example.org", "see https://example.org/a.mp4", "https://", "://a", "--script=x://y"] {
            assert_eq!(link(text), None, "{text}");
        }
    }
}
