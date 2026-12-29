//! Sheets: a blurred panel centred over the video, for what is too large for a popover.
//!
//! ```ignore
//! let view = cx.new(|_| Convert::new(player));
//! sheet::open("Convert", px(420.), None, view, window, cx);
//! ```
//!
//! The sheet draws the title and a close button and scrolls the view below them when there is no room. Escape, the button or a click outside closes it and drops the view, so work that has to go on belongs elsewhere.

use gpui::{
    AnyView, App, Context, Entity, FocusHandle, FontWeight, Global, KeyDownEvent, Pixels, Render, ScrollHandle,
    SharedString, Window, black, div, prelude::*, px, white,
};

use super::{Fade, icon_button, panel, scroll_bar};
use crate::{icons, player::Player, theme};

/// Space between a sheet and the window's edges.
const MARGIN: Pixels = px(8.);

/// The window's place for sheets. There is one at a time.
pub struct Sheet {
    player: Player,
    content: Option<Content>,
    fade: Fade,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

struct Content {
    title: SharedString,
    width: Pixels,
    height: Option<Pixels>,
    view: AnyView,
}

struct Current(Entity<Sheet>);

impl Global for Current {}

/// Shows `view` in a sheet, in place of an open one. Without a `height`, the sheet is as high as its content. Both sizes are upper limits.
pub fn open(
    title: impl Into<SharedString>,
    width: Pixels,
    height: Option<Pixels>,
    view: impl Into<AnyView>,
    window: &mut Window,
    cx: &mut App,
) {
    let content = Content { title: title.into(), width, height, view: view.into() };
    let sheet = cx.global::<Current>().0.clone();
    sheet.update(cx, |sheet, cx| {
        sheet.content = Some(content);
        sheet.scroll = ScrollHandle::new();
        sheet.fade.animate_to(1., theme::FADE_IN);
        window.focus(&sheet.focus, cx);
        cx.notify();
    });
}

/// Closes the open sheet, if any.
pub fn close(cx: &mut App) {
    let sheet = cx.global::<Current>().0.clone();
    sheet.update(cx, Sheet::close);
}

impl Sheet {
    pub fn new(player: Player, cx: &mut App) -> Entity<Self> {
        let sheet = cx.new(|cx| Self {
            player,
            content: None,
            fade: Fade::new(0.),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        });
        cx.set_global(Current(sheet.clone()));
        sheet
    }

    pub fn is_open(&self) -> bool {
        self.fade.target() > 0.
    }

    /// How far the sheet has faded in, from 0 to 1.
    pub fn opacity(&mut self, window: &Window, cx: &App) -> f32 {
        self.fade.value(window, cx)
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.fade.animate_to(0., theme::FADE_IN);
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match &*event.keystroke.key {
            "escape" => self.close(cx),
            "tab" if event.keystroke.modifiers.shift => window.focus_prev(cx),
            "tab" | "down" => window.focus_next(cx),
            "up" => window.focus_prev(cx),
            // The focused control takes these as a click when they are released.
            "enter" | "space" if !self.focus.is_focused(window) => {}
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for Sheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let opacity = self.fade.value(window, cx);
        if opacity == 0. && !self.is_open() {
            self.content = None;
        }
        let video = self.player.state(cx).shows_video();
        let place = div().absolute().inset_0();
        let Some(Content { title, width, height, view }) = &self.content else {
            return place.size_0();
        };
        let room = window.viewport_size().height - theme::TITLE_BAR - MARGIN * 2.;
        let header = div()
            .flex_none()
            .h(px(44.))
            .pl(px(18.))
            .pr(px(4.))
            .flex()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(white())
                    .child(title.clone()),
            )
            .child(
                icon_button("close-sheet", icons::CLOSE, "Close", window)
                    // Comes after what the sheet is for.
                    .tab_index(1)
                    .on_click(|_, _, cx| close(cx)),
            );
        let body = div()
            .id("sheet-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .child(view.clone());
        place.child(div().absolute().inset_0().bg(black().opacity(0.35 * opacity))).child(
            // The title bar stays usable.
            div()
                .id("around-sheet")
                .occlude()
                .absolute()
                .top(theme::TITLE_BAR)
                .left_0()
                .right_0()
                .bottom_0()
                .p(MARGIN)
                .flex()
                .items_center()
                .justify_center()
                .on_any_mouse_down(cx.listener(|sheet, _, _, cx| sheet.close(cx)))
                .child(
                    panel(8., opacity, video)
                        .id("sheet")
                        .occlude()
                        .track_focus(&self.focus)
                        .on_key_down(cx.listener(Self::key_down))
                        .relative()
                        .top(px(10. * (1. - opacity)))
                        .w_full()
                        .max_w(*width)
                        .map(|sheet| match height {
                            Some(height) => sheet.h((*height).min(room)),
                            None => sheet.max_h(room),
                        })
                        .flex()
                        .flex_col()
                        .child(header)
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .relative()
                                .flex()
                                .flex_col()
                                .child(body)
                                .child(scroll_bar(&self.scroll)),
                        ),
                ),
        )
    }
}
