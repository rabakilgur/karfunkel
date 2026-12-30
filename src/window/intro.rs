//! The button that skips the intro of an episode.

use std::{ops::Range, path::PathBuf, time::Duration};

use gpui::{Context, IntoElement, Role, Task, Window, div, prelude::*, px};
use karfunkel_core::intros::Search;

use super::{PlayerWindow, strip::HEIGHT, toast};
use crate::{
    icons,
    language::tr,
    settings::{self, Intros},
    theme,
    widgets::{Fade, icon, panel, pointer_inside},
};

/// How long the button stays without the controls.
const SHOWN_FOR: Duration = Duration::from_secs(8);

pub struct Intro {
    /// The file whose intro is looked for or known.
    file: Option<PathBuf>,
    /// Ends the search when it is dropped.
    search: Option<Task<()>>,
    /// In seconds.
    range: Option<Range<f64>>,
    /// Whether it plays now.
    playing: bool,
    /// Whether it was skipped without a click. Who goes back to it wants to see it.
    skipped: bool,
    /// Whether the button shows without the controls, and what ends that.
    alone: bool,
    hide: Option<Task<()>>,
    fade: Fade,
}

impl Default for Intro {
    fn default() -> Self {
        Self {
            file: None,
            search: None,
            range: None,
            playing: false,
            skipped: false,
            alone: false,
            hide: None,
            fade: Fade::new(0.),
        }
    }
}

impl PlayerWindow {
    /// Looks for the intro of a new file, and notices when it starts and ends.
    pub(super) fn follow_intro(&mut self, cx: &mut Context<Self>) {
        let mode = settings::get(cx).intros;
        let state = self.player.state(cx);
        let playing = state.in_intro;
        let file = state.file().filter(|_| state.started && state.moves() && mode != Intros::Off);
        if file != self.intro.file.as_deref() {
            let file = file.map(ToOwned::to_owned);
            self.player.set_intro(None, cx);
            self.intro = Intro { file: file.clone(), fade: Fade::new(self.intro.fade.target()), ..Intro::default() };
            self.intro.search = file.map(|file| self.search_intro(file, cx));
            return cx.notify();
        }
        if playing == self.intro.playing {
            return;
        }
        self.intro.playing = playing;
        self.intro.alone = playing;
        self.intro.hide = None;
        // Who looks for a place in the video must not be thrown out of the intro.
        let watching = self.player.state(cx).playing() && !self.seek_bar.read(cx).dragging();
        if playing && mode == Intros::Skip && watching && !self.intro.skipped {
            self.intro.skipped = true;
            self.skip_intro(cx);
            toast::info(tr("Intro skipped"), cx);
        } else if playing {
            self.intro.hide = Some(cx.spawn(async |this, cx| {
                cx.background_executor().timer(SHOWN_FOR).await;
                let _ = this.update(cx, |this, cx| {
                    this.intro.alone = false;
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    fn search_intro(&self, file: PathBuf, cx: &mut Context<Self>) -> Task<()> {
        let (sender, found) = async_channel::bounded(1);
        let search = Search::start(file, move |intro| drop(sender.try_send(intro)));
        cx.spawn(async move |this, cx| {
            let _search = search;
            let Ok(intro) = found.recv().await else { return };
            let _ = this.update(cx, |this, cx| {
                this.player.set_intro(Some(intro.clone()), cx);
                this.intro.range = Some(intro);
            });
        })
    }

    pub(super) fn skip_intro(&mut self, cx: &mut Context<Self>) {
        if let Some(intro) = &self.intro.range {
            self.player.seek(intro.end, true);
            self.intro.alone = false;
            cx.notify();
        }
    }

    /// Whether the button and nothing else is on screen, so that Enter means it.
    pub(super) fn only_intro(&self, cx: &gpui::App) -> bool {
        self.intro.fade.target() > 0. && self.controls.target() == 0. && !self.covered(cx)
    }

    pub(super) fn intro_button(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let wanted = self.intro.alone || self.controls.target() > 0.;
        // The seek bar's card and the popovers need the same place.
        let free = !self.covered(cx) && !self.seek_bar.read(cx).shows_card();
        let shown = self.intro.playing && wanted && free;
        self.intro.fade.animate_to(if shown { 1. } else { 0. }, if shown { theme::FADE_IN } else { theme::FADE_OUT });
        let opacity = self.intro.fade.value(window, cx);
        let video = self.player.state(cx).shows_video();
        let strip = self.seek_bar.read(cx).strip_scale().map_or(px(0.), |_| HEIGHT);
        div().absolute().bottom(theme::CONTROL_ROW + theme::SEEK_BAR + px(12.) + strip).right(px(16.)).when(
            opacity > 0.,
            |place| {
                place.child(
                    panel(8., opacity, video).child(
                        div()
                            .id("skip-intro")
                            .role(Role::Button)
                            .aria_label(tr("Skip intro"))
                            .focusable()
                            .tab_stop(shown)
                            // The wheel still changes the volume here.
                            .block_mouse_except_scroll()
                            // After a click, the keys still belong to mpv.
                            .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                                window.focus(&this.focus, cx);
                                window.prevent_default();
                            }))
                            .h(theme::BUTTON)
                            .px(px(14.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .whitespace_nowrap()
                            .when(pointer_inside(window), |button| button.hover(|style| style.bg(theme::hover())))
                            .active(|style| style.bg(theme::pressed()))
                            .focus_visible(|style| style.bg(theme::hover()))
                            .child(tr("Skip intro"))
                            .child(icon(icons::NEXT, 13.))
                            .on_click(cx.listener(|this, _, _, cx| this.skip_intro(cx))),
                    ),
                )
            },
        )
    }
}
