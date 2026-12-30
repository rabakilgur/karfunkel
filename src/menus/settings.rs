//! The settings panel: a list of categories and the options of the chosen one.

use gpui::{
    Animation, AnimationExt as _, App, Context, KeyDownEvent, Render, Role, ScrollHandle, SharedString, Window, div,
    point, prelude::*, px,
};

use crate::{
    icons,
    language::{Text, tr},
    player::Player,
    theme,
    update::{Updates, updates},
    widgets::{icon, scroll_bar, sheet},
};

mod pages;
mod shortcuts;

/// Narrower windows only show the icons of the categories.
const ROOM_FOR_NAMES: f32 = 560.;

pub fn open(player: &Player, window: &mut Window, cx: &mut App) {
    let player = player.clone();
    let panel = cx.new(|cx| {
        // mpv's properties change without this view knowing.
        cx.observe(player.entity(), |_, _, cx| cx.notify()).detach();
        let updates = updates(cx).clone();
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        updates.update(cx, Updates::look);
        SettingsPanel { player, category: Category::General, choosing: None, scroll: ScrollHandle::new() }
    });
    sheet::open(tr("Settings"), px(640.), Some(px(480.)), panel, window, cx);
}

#[derive(Clone, Copy, PartialEq)]
enum Category {
    General,
    Playback,
    Video,
    Audio,
    Subtitles,
    Sharing,
    Shortcuts,
    About,
}

const CATEGORIES: [(Category, &str, Text); 8] = [
    (Category::General, icons::MENU, tr("General")),
    (Category::Playback, icons::PLAY_OUTLINE, tr("Playback")),
    (Category::Video, icons::VIDEO, tr("Video")),
    (Category::Audio, icons::BOOST, tr("Audio")),
    (Category::Subtitles, icons::SUBTITLES, tr("Subtitles")),
    (Category::Sharing, icons::SHARE, tr("Sharing")),
    (Category::Shortcuts, icons::KEYBOARD, tr("Shortcuts")),
    (Category::About, icons::INFO, tr("About")),
];

/// The mpv property with a list of languages, and the place in there.
type Wish = (&'static str, usize);

struct SettingsPanel {
    player: Player,
    category: Category,
    /// The title of the language that is being chosen, and what for.
    choosing: Option<(Text, Wish)>,
    scroll: ScrollHandle,
}

impl SettingsPanel {
    /// Scrolls, as not every page has something for the focus to go to.
    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (offset, page, end) = (self.scroll.offset(), self.scroll.bounds().size.height, -self.scroll.max_offset().y);
        let y = match &*event.keystroke.key {
            "pageup" => offset.y + page,
            "pagedown" => offset.y - page,
            "home" => px(0.),
            "end" => end,
            _ => return,
        };
        self.scroll.set_offset(point(offset.x, y.clamp(end, px(0.))));
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for SettingsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let names = window.viewport_size().width >= px(ROOM_FOR_NAMES);
        let accent = theme::accent(cx);
        let found = updates(cx).read(cx).found();
        let categories = CATEGORIES.map(|(category, glyph, name)| {
            let selected = category == self.category;
            div()
                .id(name)
                .role(Role::Tab)
                .aria_label(name)
                .aria_selected(selected)
                .focusable()
                .tab_stop(true)
                .flex_none()
                .relative()
                .h(px(36.))
                .px(px(12.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .gap(px(12.))
                .when(selected, |tab| {
                    tab.bg(theme::hover())
                        .child(div().absolute().left_0().top(px(10.)).w(px(3.)).h(px(16.)).rounded_full().bg(accent))
                })
                .hover(|style| style.bg(theme::hover()))
                // Brighter than the selected one, which may have the focus itself.
                .focus_visible(|style| style.bg(theme::track()))
                .on_click(cx.listener(move |panel, _, _, cx| {
                    (panel.category, panel.choosing) = (category, None);
                    panel.scroll.set_offset(Default::default());
                    if category == Category::Shortcuts {
                        panel.player.bind(&[], cx);
                    }
                    cx.notify();
                }))
                .child(icon(glyph, 16.))
                .when(names, |tab| tab.child(name))
                .when(found && category == Category::About, |tab| {
                    tab.child(div().absolute().top(px(7.)).left(px(25.)).size(px(7.)).rounded_full().bg(accent))
                })
        });
        let options = match (self.choosing, self.category) {
            (Some((title, wish)), _) => self.languages(title, wish, cx),
            (_, Category::General) => Self::general(cx),
            (_, Category::Playback) => self.playback(cx),
            (_, Category::Video) => self.video(cx),
            (_, Category::Audio) => self.audio(cx),
            (_, Category::Subtitles) => self.subtitles(cx),
            (_, Category::Sharing) => Self::sharing(cx),
            (_, Category::Shortcuts) => self.shortcuts(cx),
            (_, Category::About) => self.about(cx),
        };
        let page = SharedString::from(format!("{}-{:?}", self.category as usize, self.choosing));
        div()
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .flex()
            .child(
                div()
                    .id("categories")
                    .flex_none()
                    .h_full()
                    .overflow_y_scroll()
                    .px(px(8.))
                    .pb(px(8.))
                    .when(names, |categories| categories.w(px(168.)))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(categories),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .relative()
                    .child(
                        div()
                            .id("options")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .pl(px(4.))
                            .pr(px(12.))
                            .pb(px(12.))
                            .flex()
                            .flex_col()
                            .when(self.choosing.is_none(), |list| list.gap(px(4.)))
                            .children(options)
                            .with_animation(page, Animation::new(theme::FADE_IN), |list, progress| {
                                list.opacity(progress)
                            }),
                    )
                    .child(scroll_bar(&self.scroll)),
            )
    }
}
