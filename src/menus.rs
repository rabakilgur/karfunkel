//! Popovers: a panel with pages of rows, in the manner of YouTube's settings menu.
//!
//! A page is a function that returns its title and rows. It runs again for every redraw, so it simply reads what is true now:
//!
//! ```ignore
//! pub fn speed(menu: &mut Menu, _window: &mut Window, cx: &mut Context<Menu>) -> Page {
//!     let speed = menu.player.state(cx).speed;
//!     Page::new(tr("Speed")).row(choice_row(tr("Normal"), "", speed == 1., cx.listener(|menu, _, _, _| menu.player.set("speed", 1.))))
//! }
//! ```
//!
//! `link_row` with `menu.push(speed, cx)` leads to it. A page that needs state of its own can be a closure that holds an entity.

use std::rc::Rc;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Context, FocusHandle, KeyDownEvent, Pixels, Point, Render,
    ScrollHandle, SharedString, Window, canvas, div, ease_out_quint, point, prelude::*, px,
};

use crate::{
    language::number,
    player::Player,
    theme,
    widgets::{Fade, back_row, panel, scroll_bar, separator},
};

mod audio;
pub mod cast;
mod choices;
mod details;
mod equalizer;
mod picture;
mod playback;
mod playlist;
mod recent;
mod sections;
mod settings;
pub mod share;
mod speech;
mod subtitles;
pub mod tracks;
pub mod transcode;

pub use audio::{BOOSTED, audio};
pub use picture::picture;
pub use playback::main;
pub use recent::recent;
pub use subtitles::subtitles;

/// The height of the row that leads back, and the line below it.
const BACK: f32 = 49.;

type PageBuilder = Rc<dyn Fn(&mut Menu, &mut Window, &mut Context<Menu>) -> Page>;

/// What a page shows.
pub struct Page {
    title: SharedString,
    rows: Vec<AnyElement>,
}

impl Page {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), rows: Vec::new() }
    }

    pub fn row(mut self, row: impl IntoElement) -> Self {
        self.rows.push(row.into_any_element());
        self
    }

    pub fn rows(mut self, rows: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.rows.extend(rows.into_iter().map(IntoElement::into_any_element));
        self
    }
}

/// Where a popover opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    /// Above the button whose right edge is this far from the window's right edge.
    Button {
        right: Pixels,
    },
    Pointer(Point<Pixels>),
}

/// An open popover.
pub struct Menu {
    pub player: Player,
    anchor: Anchor,
    /// The way from the first page to the current one.
    pages: Vec<PageBuilder>,
    /// Counts page changes, and which way the last one went.
    turn: (usize, f32),
    fade: Fade,
    /// Unknown until the first page has been laid out.
    height: Option<Fade>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl Menu {
    pub fn new(
        player: Player,
        anchor: Anchor,
        page: impl Fn(&mut Self, &mut Window, &mut Context<Self>) -> Page + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut fade = Fade::new(0.);
        fade.animate_to(1., theme::FADE_IN);
        let scroll = ScrollHandle::new();
        cx.observe(&crate::speech::speech(cx).clone(), |_, _, cx| cx.notify()).detach();
        Self { player, anchor, pages: vec![Rc::new(page)], turn: (0, 0.), fade, height: None, focus, scroll }
    }

    /// Goes on to another page.
    pub fn push(
        &mut self,
        page: impl Fn(&mut Self, &mut Window, &mut Context<Self>) -> Page + 'static,
        cx: &mut Context<Self>,
    ) {
        self.pages.push(Rc::new(page));
        self.turned(1., cx);
    }

    /// Goes back to the page before, if there is one.
    pub fn back(&mut self, cx: &mut Context<Self>) {
        if self.pages.len() > 1 {
            self.pages.pop();
            self.turned(-1., cx);
        }
    }

    /// Scrolls a page of `hint_choice_row`s so that this one can be seen. For right after `push`.
    fn show_row(&self, index: usize) {
        let above = index.saturating_sub(1) as f32;
        self.scroll.set_offset(point(px(0.), -theme::TALL_ROW * above));
    }

    fn turned(&mut self, direction: f32, cx: &mut Context<Self>) {
        self.turn = (self.turn.0 + 1, direction);
        self.scroll.set_offset(Point::default());
        cx.notify();
    }

    /// Fades out. The window removes the popover afterwards.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.fade.animate_to(0., theme::FADE_IN);
        cx.notify();
    }

    pub fn closing(&self) -> bool {
        self.fade.target() == 0.
    }

    pub fn closed(&self) -> bool {
        self.closing() && self.fade.settled()
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    /// The button this popover belongs to, by its distance from the right.
    pub fn button(&self) -> Option<Pixels> {
        match self.anchor {
            Anchor::Button { right } => Some(right),
            Anchor::Pointer(_) => None,
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match &*event.keystroke.key {
            "escape" => self.close(cx),
            "backspace" | "left" if self.pages.len() > 1 => self.back(cx),
            "tab" if event.keystroke.modifiers.shift => window.focus_prev(cx),
            "tab" | "down" => window.focus_next(cx),
            "up" => window.focus_prev(cx),
            // The focused row takes these as a click when they are released.
            "enter" | "space" if !self.focus.is_focused(window) => {}
            _ => return,
        }
        cx.stop_propagation();
    }

    /// How high the popover may get.
    fn room(&self, window: &Window, cx: &App) -> Pixels {
        window.viewport_size().height - self.below(cx) - theme::TITLE_BAR - px(4.)
    }

    /// The space below the popover.
    fn below(&self, cx: &App) -> Pixels {
        // The blur only reaches the video, so controls would show through a popover on top of them.
        let seek_bar = if self.player.state(cx).idle { px(0.) } else { theme::SEEK_BAR };
        theme::CONTROL_ROW + seek_bar + px(4.)
    }

    fn on_own_button(&self, position: Point<Pixels>, window: &Window) -> bool {
        let size = window.viewport_size();
        self.button().is_some_and(|right| {
            let from_right = size.width - position.x;
            position.y > size.height - theme::CONTROL_ROW && from_right > right && from_right <= right + theme::BUTTON
        })
    }
}

impl Render for Menu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let opacity = self.fade.value(window, cx);
        let build = self.pages.last().expect("there is always a page").clone();
        let page = build(self, window, cx);
        let depth = self.pages.len();
        let (turns, direction) = self.turn;

        let window_size = window.viewport_size();
        let (below, room) = (self.below(cx), self.room(window, cx));
        let target = self.height.as_ref().map(|height| px(height.target()).min(room));
        let height = self.height.as_mut().map(|height| px(height.value(window, cx)).min(room));

        let this = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, window, cx| {
                let _ = this.update(cx, |menu, _| {
                    // The panel's border and the way back are outside of the content.
                    let needed = f32::from(bounds.size.height) + 2. + if depth > 1 { BACK } else { 0. };
                    match &mut menu.height {
                        Some(height) if height.target() == needed => return,
                        Some(height) => height.animate_to(needed, theme::FADE_IN),
                        None => menu.height = Some(Fade::new(needed)),
                    }
                    // While drawing, `notify` does nothing.
                    window.request_animation_frame();
                });
            },
            |_, (), _, _| {},
        );

        let content = div()
            .relative()
            .flex_none()
            .pb(px(4.))
            .when(depth == 1, |content| content.pt(px(4.)))
            .flex()
            .flex_col()
            .child(measure.absolute().inset_0())
            .children(page.rows)
            .with_animation(
                ("page", turns),
                Animation::new(theme::FADE_IN).with_easing(ease_out_quint()),
                move |content, progress| {
                    let offset = px(direction * 16. * (1. - progress));
                    content.left(offset).when(turns > 0, |content| content.opacity(progress))
                },
            );

        let video = self.player.state(cx).shows_video();
        panel(8., opacity, video)
            .id("popover")
            .occlude()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down_out(cx.listener(|menu, event: &gpui::MouseDownEvent, window, cx| {
                // The button itself closes it as well, and must not open it again.
                if !menu.on_own_button(event.position, window) {
                    menu.close(cx);
                }
            }))
            .absolute()
            .map(|panel| match self.anchor {
                Anchor::Button { right } => {
                    let right = right.min(window_size.width - theme::POPOVER_WIDTH - px(8.)).max(px(8.));
                    panel.right(right).bottom(below)
                }
                Anchor::Pointer(position) => panel
                    .left(position.x.min(window_size.width - theme::POPOVER_WIDTH - px(8.)).max(px(8.)))
                    .top(position.y.min(window_size.height - target.unwrap_or_default() - below).max(theme::TITLE_BAR)),
            })
            .w(theme::POPOVER_WIDTH)
            // Until the height is known, the panel is laid out invisibly.
            .map(|panel| match height {
                Some(height) => panel.h(height),
                None => panel.max_h(room).opacity(0.),
            })
            .flex()
            .flex_col()
            .when(depth > 1, |panel| {
                let back = cx.listener(|menu: &mut Self, _, _, cx| menu.back(cx));
                panel.child(
                    div().flex_none().h(px(BACK)).pt(px(4.)).child(back_row(page.title, back)).child(separator()),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("popover-content")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .flex()
                            .flex_col()
                            .child(content),
                    )
                    .child(scroll_bar(&self.scroll)),
            )
    }
}

/// A delay in seconds after a step of a tenth, or none to start over.
fn delay(delay: f64, step: Option<f64>) -> f64 {
    step.map_or(0., |step| (delay * 10. + step).round() / 10.)
}

fn delay_text(delay: f64) -> String {
    if delay == 0. { "0 s".into() } else { number(format!("{delay:+.1} s")) }
}

/// Lets the user pick files and plays them.
pub fn open_dialog(player: &Player, cx: &mut App) {
    let player = player.clone();
    pick_files(move |files, cx| player.open(files, cx), cx);
}

fn pick_files(then: impl FnOnce(Vec<String>, &mut App) + 'static, cx: &mut App) {
    let options = gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: None };
    let picked = cx.prompt_for_paths(options);
    cx.spawn(async move |cx| match picked.await {
        Ok(Ok(Some(files))) if !files.is_empty() => {
            let files = files.iter().map(|file| file.to_string_lossy().into_owned()).collect();
            cx.update(|cx| then(files, cx));
        }
        Ok(Err(error)) => log::error!("the file dialog failed: {error:#}"),
        _ => {}
    })
    .detach();
}
