//! The buttons below the seek bar.

use std::time::Duration;

use gpui::{
    AnimationExt as _, AnyElement, Context, IntoElement, Pixels, Role, SharedString, SpringAnimation, Window, canvas,
    div, point, prelude::*, px,
};

use super::{PlayerWindow, shade};
use crate::{
    icons,
    language::{Text, tr},
    menus::{self, Anchor, Menu, Page, share, transcode},
    theme,
    widgets::{Slider, badge, button, icon, icon_button, play_pause, pointer_inside},
};

const PADDING: f32 = 6.;
/// How long the play button takes to change its icon. Most of it happens in the first half.
const MORPH: Duration = Duration::from_millis(180);
const VOLUME_WIDTH: f32 = 84.;
/// Counted from the right.
pub(super) const GEAR: usize = 1;

/// How far a button is from the window's right edge.
pub(super) fn place(index: usize) -> Pixels {
    px(PADDING) + theme::BUTTON * index as f32
}

impl PlayerWindow {
    pub(super) fn controls(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.player.state(cx);
        let (ended, playing) = (state.ended, self.pulse.read(cx).playing());
        let label = match (ended, playing) {
            (true, _) => tr("Play again"),
            (_, true) => tr("Pause"),
            _ => tr("Play"),
        };
        self.morph.animate_to(if playing { 1. } else { 0. }, MORPH);
        let pause = self.morph.value(window, cx);
        let (playlist, fullscreen) = (state.playlist_count > 1, state.fullscreen);
        let total = state.length().map(time_text);
        // The last frame starts a little before the end.
        let now = state.length().filter(|_| state.ended).unwrap_or(state.time);
        let shown = match state.length() {
            Some(duration) if self.show_remaining => format!("-{}", time_text(duration.floor() - now.floor())),
            _ => time_text(now).to_string(),
        };
        let time = total.map_or(shown.clone(), |total| format!("{shown} / {total}"));

        // The time is the first thing to go when there is no room. The buttons fit into the smallest window.
        let buttons = if playlist { 8. } else { 7. };
        let volume = if self.volume_open { VOLUME_WIDTH } else { 0. };
        let taken = px(buttons * f32::from(theme::BUTTON) + volume + 2. * PADDING + time.len() as f32 * 6. + 16.);

        // The keyboard stays in what is open above the controls.
        let free = !self.covered(cx);

        div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .child(shade(px(148.), 0.8, false))
            .child(
                div()
                    .id("controls")
                    // The wheel still changes the volume here.
                    .block_mouse_except_scroll()
                    // After a click, the keys still belong to mpv.
                    .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        window.prevent_default();
                    }))
                    .relative()
                    .child(self.seek_bar.clone())
                    .child(
                        div()
                            .h(theme::CONTROL_ROW)
                            .px(px(PADDING))
                            .flex()
                            .items_start()
                            .child(
                                button("play", label, window)
                                    .tab_stop(free)
                                    .child(if ended {
                                        icon(icons::REPLAY, 17.).into_any_element()
                                    } else {
                                        play_pause_icon(pause).into_any_element()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
                            )
                            .when(playlist, |row| {
                                row.child(
                                    icon_button("next", icons::NEXT, tr("Next"), window)
                                        .tab_stop(free)
                                        .on_click(cx.listener(|this, _, _, _| this.player.command(&["playlist-next"]))),
                                )
                            })
                            .child(self.volume(window, cx))
                            .when(taken < window.viewport_size().width, |row| {
                                row.child(
                                    div()
                                        .id("time")
                                        .role(Role::Button)
                                        .aria_label(tr("Remaining time"))
                                        .aria_toggled(self.show_remaining.into())
                                        .focusable()
                                        .tab_stop(free)
                                        .rounded(px(6.))
                                        .focus_visible(|style| style.border_1().border_color(theme::text()))
                                        .h(theme::BUTTON)
                                        .px(px(8.))
                                        .flex()
                                        .items_center()
                                        .whitespace_nowrap()
                                        .text_size(px(13.))
                                        .child(time)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.show_remaining = !this.show_remaining;
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(div().flex_1())
                            .child(self.menu_button(4, icons::SUBTITLES, tr("Subtitles"), menus::subtitles, window, cx))
                            .child(self.menu_button(3, icons::AUDIO, tr("Audio"), menus::audio, window, cx))
                            .child(self.menu_button(2, icons::PICTURE, tr("Picture"), menus::picture, window, cx))
                            .child(self.main_menu_button(GEAR, window, cx))
                            .child({
                                let (glyph, label) = if fullscreen {
                                    (icons::LEAVE_FULLSCREEN, tr("Leave fullscreen"))
                                } else {
                                    (icons::FULLSCREEN, tr("Fullscreen"))
                                };
                                icon_button("fullscreen", glyph, label, window).tab_stop(free).on_click(
                                    cx.listener(|this, _, _, _| this.player.command(&["cycle", "fullscreen"])),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    /// The gear, which also shows a running conversion and sharing.
    fn main_menu_button(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let progress = transcode::converter(cx).read(cx).progress();
        let sharing = share::sharing(cx).read(cx).on();
        div()
            .relative()
            .child(self.menu_button(index, icons::MENU, tr("Menu"), menus::main, window, cx))
            .child(badge(progress, sharing, cx))
    }

    /// All there is without a file: the gear in the corner.
    pub(super) fn idle_controls(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        div()
            .absolute()
            .bottom_0()
            .right_0()
            .h(theme::CONTROL_ROW)
            .px(px(PADDING))
            .occlude()
            .child(self.main_menu_button(0, window, cx))
            .into_any_element()
    }

    /// A button that opens a popover above itself. `index` counts the buttons from the right.
    fn menu_button(
        &self,
        index: usize,
        glyph: &'static str,
        label: Text,
        page: fn(&mut Menu, &mut Window, &mut Context<Menu>) -> Page,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let right = place(index);
        let open = self.menu.as_ref().is_some_and(|menu| {
            let menu = menu.read(cx);
            menu.button() == Some(right) && !menu.closing()
        });
        icon_button(label, glyph, label, window)
            .tab_stop(!self.covered(cx))
            .when(open, |button| button.bg(theme::hover()))
            .on_click(cx.listener(move |this, _, window, cx| {
                if open {
                    this.close_menu(cx);
                } else {
                    this.open_menu(Anchor::Button { right }, page, window, cx);
                }
            }))
    }

    fn volume(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let state = self.player.state(cx);
        let volume = if state.muted { 0. } else { state.volume };
        let glyph = match volume {
            0. => icons::VOLUME_MUTED,
            ..34. => icons::VOLUME_LOW,
            ..67. => icons::VOLUME_MEDIUM,
            _ => icons::VOLUME_HIGH,
        };
        let player = self.player.clone();
        let loudest = if state.number("volume-max") >= menus::BOOSTED { menus::BOOSTED } else { 100. };
        let slider = Slider::new(tr("Volume"), (0., loudest), volume, 1., move |volume, _, _| {
            player.set("volume", volume);
            player.set("mute", false);
        });
        let open = self.volume_open && pointer_inside(window);
        div()
            .id("volume-group")
            .flex()
            .items_center()
            .on_hover(cx.listener(|this, hovered, _, cx| {
                this.volume_open = *hovered;
                cx.notify();
            }))
            .child(
                icon_button("mute", glyph, if state.muted { tr("Unmute") } else { tr("Mute") }, window)
                    .tab_stop(!self.covered(cx))
                    .on_click(cx.listener(|this, _, _, _| this.player.command(&["cycle", "mute"]))),
            )
            .child(
                div()
                    .h(theme::BUTTON)
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .child(div().flex_none().w(px(VOLUME_WIDTH)).pl(px(4.)).pr(px(6.)).child(slider))
                    .with_spring(
                        "volume-width",
                        SpringAnimation::new(theme::SPRING).to(if open { VOLUME_WIDTH } else { 0. }).with_epsilon(0.5),
                        |slider, width: f32| slider.w(px(width.max(0.))).opacity((width / VOLUME_WIDTH).clamp(0., 1.)),
                    ),
            )
    }

    pub(super) fn seek_bar_width(window: &Window) -> Pixels {
        window.viewport_size().width - theme::MARGIN * 2.
    }
}

/// The size of the glyphs beside it.
fn play_pause_icon(pause: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let place = |x: f32, y: f32| bounds.center() + point(px(x * 19.), px(y * 19.));
            match play_pause(pause, place).build() {
                Ok(path) => window.paint_path(path, theme::text()),
                Err(error) => log::warn!("play button: {error:#}"),
            }
        },
    )
    .size_full()
}

/// A time in seconds as `12:04`, or `1:02:03` from one hour on.
pub fn time_text(seconds: f64) -> SharedString {
    let seconds = seconds.max(0.) as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_short() {
        for (seconds, text) in [(-1., "0:00"), (9.99, "0:09"), (724., "12:04"), (3599.5, "59:59"), (3723., "1:02:03")] {
            assert_eq!(time_text(seconds), text);
        }
    }
}
