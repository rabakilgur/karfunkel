//! The last videos on the start screen.

use std::{collections::HashMap, fs, path::Path, thread, time::Duration};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent,
    MouseButton, MouseUpEvent, ObjectFit, Pixels, Point, Render, Role, SharedString, Size, Task, Window, black, div,
    img, prelude::*, px, relative, retain_all,
};
use karfunkel_core::poster;

use crate::{
    icons,
    language::tr,
    player::Player,
    recent::{self, Video},
    settings, theme,
    widgets::{icon, pointer_inside},
    window::time_text,
};

/// How many there are at most, and in how many columns and rows.
const MOST: usize = 12;
const COLUMNS: usize = 6;
const ROWS: usize = 2;
/// The narrowest and the widest card.
const WIDTH: (f32, f32) = (140., 240.);
const GAP: f32 = 16.;
/// The title below the picture.
const TITLE: f32 = 24.;
/// Space beside the cards.
const MARGIN: f32 = 24.;
/// The narrowest and the widest gap between the button to open a file and the cards.
pub const ABOVE: (f32, f32) = (16., 64.);
/// What the start screen needs above and below the cards: the title bar, the button, the gap, the gear.
const REST: f32 = 32. + 32. + ABOVE.0 + 40.;
/// Until then, a drive that does not answer keeps the places of its videos, so that the others don't move.
const PATIENCE: Duration = Duration::from_millis(1500);

/// Somebody wants the menu for the video with this path.
pub struct Menu {
    pub path: String,
    pub position: Point<Pixels>,
}

pub struct RecentVideos {
    player: Player,
    idle: bool,
    /// Whether the settings want them.
    on: bool,
    videos: Vec<Card>,
    /// Whether what has not been found by now is taken for gone.
    settled: bool,
    hovered: Option<String>,
    /// Whether the keyboard may come here, which it may not while something covers the start screen.
    pub free: bool,
    search: Option<Task<()>>,
}

struct Card {
    video: Video,
    /// Whether the file is there. Unknown at first.
    there: Option<bool>,
    /// Whether its picture fills the card, once there is one.
    picture: Option<bool>,
    focus: FocusHandle,
}

enum Found {
    File { path: String, there: bool, picture: Option<bool> },
    Settled,
}

impl EventEmitter<Menu> for RecentVideos {}

impl RecentVideos {
    pub fn new(player: Player, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            cx.observe(player.entity(), |this: &mut Self, player, cx| {
                let idle = player.read(cx).idle;
                if idle != this.idle {
                    this.idle = idle;
                    this.load(cx);
                    cx.notify();
                }
            })
            .detach();
            cx.observe_global::<settings::Store>(|this, cx| {
                let on = settings::get(cx).show_recent;
                if std::mem::replace(&mut this.on, on) != on {
                    this.load(cx);
                    cx.notify();
                }
            })
            .detach();
            let (idle, on) = (player.state(cx).idle, settings::get(cx).show_recent);
            let mut this =
                Self { player, idle, on, videos: Vec::new(), settled: false, hovered: None, free: true, search: None };
            this.load(cx);
            this
        })
    }

    /// Reads the list and looks for the files. While something plays, there is none.
    fn load(&mut self, cx: &mut Context<Self>) {
        (self.settled, self.hovered, self.search) = (false, None, None);
        let videos = if self.idle && self.on { recent::list() } else { Vec::new() };
        self.videos = videos
            .into_iter()
            .map(|video| Card { video, there: None, picture: None, focus: cx.focus_handle() })
            .collect();
        if self.videos.is_empty() {
            return;
        }
        let found = search(self.videos.iter().map(|card| card.video.clone()));
        self.search = Some(cx.spawn(async move |this, cx| {
            while let Ok(found) = found.recv().await {
                let known = this.update(cx, |this, cx| {
                    match found {
                        Found::File { path, there, picture } => {
                            if let Some(card) = this.videos.iter_mut().find(|card| card.video.path == path) {
                                (card.there, card.picture) = (Some(there), picture);
                            }
                        }
                        Found::Settled => this.settled = true,
                    }
                    cx.notify();
                });
                if known.is_err() {
                    return;
                }
            }
        }));
    }

    pub fn is_empty(&self) -> bool {
        self.shown().next().is_none()
    }

    fn shown(&self) -> impl Iterator<Item = &Card> {
        self.videos.iter().filter(|card| card.there.unwrap_or(!self.settled))
    }

    /// Forgets one video, or all.
    pub fn remove(&mut self, path: Option<&str>, cx: &mut Context<Self>) {
        recent::remove(path);
        self.videos.retain(|card| path.is_some_and(|path| card.video.path != path));
        cx.notify();
    }

    fn open(&self, video: &Video, time: f64, cx: &mut Context<Self>) {
        self.player.open_at(video.path.clone(), time, cx);
    }

    fn card(&self, card: &Card, width: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Card { video, picture, focus, .. } = card;
        let id = SharedString::from(video.path.clone());
        let resume = video.resume();
        let hovered = self.hovered.as_ref() == Some(&video.path) && pointer_inside(window);
        let active = hovered || (focus.contains_focused(window, cx) && window.last_input_was_keyboard());
        let action = match resume {
            Some(_) => tr("Continue at {}").with(&[&time_text(video.position)]),
            None => tr("Play").into(),
        };
        let (path, removed, menu) = (video.path.clone(), video.path.clone(), video.path.clone());
        let (from_start, goes_on) = (video.clone(), video.clone());
        let overlay = active.then(|| {
            div()
                .absolute()
                .inset_0()
                .bg(black().opacity(0.6))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .text_size(px(12.))
                .line_height(px(16.))
                .child(div().max_w_full().truncate().child(action.clone()))
                .children(resume.map(|_| {
                    div()
                        .id("start-over")
                        .role(Role::Button)
                        .aria_label(tr("Start over"))
                        .focusable()
                        .tab_stop(self.free)
                        .h(px(24.))
                        .px(px(10.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::hover())
                        .hover(|style| style.bg(theme::track()))
                        .focus_visible(|style| style.border_color(theme::text()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open(&from_start, 0., cx);
                        }))
                        .child(tr("Start over"))
                }))
        });
        let progress = video.progress();
        div()
            .id(id.clone())
            .role(Role::Button)
            .aria_label(format!("{}, {action}", video.title))
            .track_focus(&focus.clone().tab_stop(self.free))
            // A press on a card must not move the window, nor a right click open the main menu.
            .occlude()
            .flex_none()
            .w(px(width))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.hovered = Some(path.clone());
                } else if this.hovered.as_ref() == Some(&path) {
                    this.hovered = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.open(&goes_on, resume.unwrap_or(0.), cx)))
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(move |_, event: &MouseUpEvent, _, cx| {
                    cx.emit(Menu { path: menu.clone(), position: event.position });
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "delete" {
                    window.focus_next(cx);
                    this.remove(Some(&removed), cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(width * 9. / 16.))
                    .rounded(px(6.))
                    .overflow_hidden()
                    .bg(theme::pressed())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(if let Some(fills) = *picture {
                        img(video.picture())
                            .size_full()
                            .rounded(px(6.))
                            .object_fit(if fills { ObjectFit::Cover } else { ObjectFit::Contain })
                            .into_any_element()
                    } else {
                        icon(icons::VIDEO, 24.).text_color(theme::muted().alpha(0.4)).into_any_element()
                    })
                    .children(overlay)
                    .when(progress > 0., |picture| {
                        let done = div().h_full().w(relative(progress)).bg(theme::accent(cx));
                        picture.child(
                            div().absolute().bottom_0().left_0().right_0().h(px(3.)).bg(theme::track()).child(done),
                        )
                    }),
            )
            .child(div().h(px(TITLE)).pt(px(4.)).truncate().text_size(px(13.)).child(video.title.clone()))
            .with_animation(id, Animation::new(theme::FADE_OUT), |card, progress| card.opacity(progress))
            .into_any_element()
    }
}

/// Looks for the files, and makes the pictures that are missing. Each drive gets a thread of its own, as one that sleeps or is gone may take minutes to answer. They end when nobody listens any more.
fn search(videos: impl Iterator<Item = Video>) -> async_channel::Receiver<Found> {
    let (sender, found) = async_channel::unbounded();
    let mut drives = HashMap::<_, Vec<_>>::new();
    for video in videos {
        let drive = Path::new(&video.path).components().next().map(|drive| drive.as_os_str().to_ascii_lowercase());
        drives.entry(drive).or_default().push(video);
    }
    for videos in drives.into_values() {
        let sender = sender.clone();
        thread::spawn(move || {
            let mut without_picture = Vec::new();
            let mut shown = 0;
            for video in videos {
                let (there, picture) = (fs::metadata(&video.path).is_ok(), fills(&video.picture()));
                if sender.try_send(Found::File { path: video.path.clone(), there, picture }).is_err() {
                    return;
                }
                shown += usize::from(there);
                if there && picture.is_none() && shown <= MOST {
                    without_picture.push(video);
                }
            }
            for video in without_picture {
                let path = Path::new(&video.path);
                if let Err(error) = poster::make(path, video.picture_time(), &video.gamma, &video.picture()) {
                    log::warn!("{error:#}");
                    continue;
                }
                // Removed from the list while its picture was made.
                if !recent::list().iter().any(|other| other.path == video.path) {
                    let _ = fs::remove_file(video.picture());
                    continue;
                }
                let picture = fills(&video.picture());
                if sender.try_send(Found::File { path: video.path, there: true, picture }).is_err() {
                    return;
                }
            }
        });
    }
    thread::spawn(move || {
        thread::sleep(PATIENCE);
        let _ = sender.try_send(Found::Settled);
    });
    found
}

/// Whether a picture fills its card: if that hides no more than a third of it, as with 21:9 and 4:3. `None` if there is no picture.
fn fills(picture: &Path) -> Option<bool> {
    let (width, height) = image::image_dimensions(picture).ok()?;
    let wider = width as f32 / height as f32 / (16. / 9.);
    Some((1. / 1.5..=1.5).contains(&wider))
}

/// The number of columns and rows that fit, and the width of a card. Without rows there is no room at all.
fn grid(window: Size<Pixels>) -> (usize, usize, f32) {
    let (width, height) = (f32::from(window.width) - 2. * MARGIN, f32::from(window.height) - REST);
    let card = (f32::from(window.width) / 6.).clamp(WIDTH.0, WIDTH.1);
    let fit = |room: f32, length: f32| ((room + GAP) / (length + GAP)).max(0.) as usize;
    (fit(width, card).min(COLUMNS), fit(height, card * 9. / 16. + TITLE).min(ROWS), card)
}

impl Render for RecentVideos {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (columns, rows, width) = grid(window.viewport_size());
        let cards: Vec<_> = self
            .shown()
            .take((columns * rows).min(MOST))
            .map(|card| match card.there {
                Some(_) => self.card(card, width, window, cx),
                None => div().flex_none().w(px(width)).h(px(width * 9. / 16. + TITLE)).into_any_element(),
            })
            .collect();
        let columns = columns.min(cards.len()) as f32;
        div()
            .image_cache(retain_all("recent-pictures"))
            .w(px(columns * (width + GAP) - GAP + 1.))
            .flex()
            .flex_wrap()
            .gap(px(GAP))
            .children(cards)
    }
}

#[cfg(test)]
mod tests {
    use gpui::size;

    use super::*;

    #[test]
    fn cards_fill_the_room() {
        let shape = |width, height| {
            let (columns, rows, _) = grid(size(px(width), px(height)));
            (columns, rows)
        };
        assert_eq!(shape(400., 240.), (2, 1), "the smallest window still has a row");
        assert_eq!(shape(1120., 630.), (5, 2));
        assert_eq!(shape(5120., 1440.), (6, 2));
        for width in (400..5000).step_by(7) {
            let (columns, _, card) = grid(size(px(width as f32), px(600.)));
            assert!(columns as f32 * (card + GAP) - GAP <= width as f32 - 2. * MARGIN, "{width}");
        }
    }
}
