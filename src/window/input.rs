//! What the pointer and the keyboard do on the video, and when the controls hide.

use std::time::{Duration, Instant};

use gpui::{
    Context, Div, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NavigationDirection,
    ScrollDelta, ScrollEvent, Stateful, Window, prelude::*,
};

use super::{
    PlayerWindow,
    controls::{GEAR, place},
    keys::mpv_key,
    native,
};
use crate::{
    menus::{self, Anchor},
    player::{replay, state::Step},
    theme,
    widgets::{pointer_inside, sheet},
};

/// How far the pointer may move during a click.
const SLACK: f64 = 4.;
/// How long a click waits for a second one before it pauses. Shorter than the double-click time of Windows: after a slower second click the pause is taken back.
const CLICK_DELAY: Duration = Duration::from_millis(200);

impl PlayerWindow {
    pub(super) fn with_input(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, event: &MouseUpEvent, window, cx| {
                    this.open_menu(Anchor::Pointer(event.position), menus::main, window, cx);
                }),
            )
            .on_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                let name = match event.button {
                    MouseButton::Middle => "MBTN_MID",
                    MouseButton::Navigate(NavigationDirection::Back) => "MBTN_BACK",
                    MouseButton::Navigate(NavigationDirection::Forward) => "MBTN_FORWARD",
                    MouseButton::Left | MouseButton::Right => return,
                };
                this.show_jump(name, 1., false, cx);
                this.player.command(&["keypress", name]);
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let notches = match event.delta {
                    // Windows scrolls three lines for one notch of the wheel.
                    ScrollDelta::Lines(lines) => lines.y / 3.,
                    ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / 60.,
                };
                let name = if notches > 0. { "WHEEL_UP" } else { "WHEEL_DOWN" };
                if notches != 0. {
                    let part = notches.abs().min(1.);
                    this.show_jump(name, part.into(), false, cx);
                    this.player.command(&["keypress", name, &format!("{part:.3}")]);
                }
            }))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(|this, _, _, cx| this.release_key(cx)))
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // A click that closes a popover does nothing else.
        if self.menu.is_some() {
            return;
        }
        self.press = Some(event.position);
        if event.click_count.is_multiple_of(2) && !self.player.state(cx).idle {
            self.press = None;
            self.click = None;
            if std::mem::take(&mut self.click_done) {
                self.toggle_pause(cx);
            }
            self.player.command(&["cycle", "fullscreen"]);
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, _: &mut Context<Self>) {
        if let Some(press) = self.press
            && (event.position - press).magnitude() > SLACK
        {
            self.press = None;
            if !window.is_fullscreen() {
                native::drag(self.handle);
            }
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.press.take().is_none() || self.player.state(cx).idle {
            return;
        }
        self.click_done = false;
        self.click = Some(cx.spawn(async |this, cx| {
            cx.background_executor().timer(CLICK_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                this.toggle_pause(cx);
                this.click_done = true;
            });
        }));
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = mpv_key(&event.keystroke) else {
            return;
        };
        cx.stop_propagation();
        let key = &*event.keystroke.key;
        // What has the focus has already taken the keys it knows.
        if self.covered(cx) {
            match &self.menu {
                _ if key != "escape" => {}
                Some(menu) if !menu.read(cx).closing() => self.close_menu(cx),
                _ => sheet::close(cx),
            }
            return;
        }
        if key == "escape" && self.seek_bar.update(cx, |bar, cx| bar.cancel(cx)) {
            return;
        }
        if name == "ENTER" && self.key.is_none() && self.only_intro(cx) {
            self.skip_intro(cx);
            // While it is held, Enter must not reach mpv, where it plays the next file.
            self.key = Some(name);
            return;
        }
        let binding = self.player.state(cx).binding(&name);
        let opens_menu = binding.is_some_and(|command| command.contains("context-menu"));
        let pauses = binding == Some("cycle pause");
        let steps = binding == Some("frame-step");
        match key {
            _ if opens_menu => {
                let right = place(if self.player.state(cx).idle { 0 } else { GEAR });
                return self.open_menu(Anchor::Button { right }, menus::main, window, cx);
            }
            "tab" if binding.is_none() => {
                if event.keystroke.modifiers.shift {
                    window.focus_prev(cx)
                } else {
                    window.focus_next(cx)
                }
                return self.show_controls(theme::HIDE_AFTER, window, cx);
            }
            // The focused button takes these as a click when they are released.
            "enter" | "space" if !self.focus.is_focused(window) => {
                return self.show_controls(theme::HIDE_AFTER, window, cx);
            }
            _ => {}
        }
        if binding == Some(replay::COMMAND) {
            if !event.is_held {
                self.replay(cx);
            }
            return;
        }
        // A key held down for too long must not count as the answer to the question it has brought up.
        if self.player.state(cx).quits(&name) && (event.is_held || self.ask_first(window, cx)) {
            return;
        }
        if self.player.state(cx).quits(&name) {
            self.player.leave_replay(cx);
        }
        // mpv repeats keys itself, so what Windows repeats is dropped.
        if self.key.as_ref() != Some(&name) {
            self.release_key(cx);
            if self.player.state(cx).replays(&name) {
                self.toggle_pause(cx);
            } else {
                self.pulse.update(cx, |pulse, _| match () {
                    _ if pauses => pulse.expect(),
                    _ if steps => pulse.step(true),
                    _ => {}
                });
                self.show_jump(&name, 1., true, cx);
                self.player.command(&["keydown", &name]);
            }
            self.key = Some(name);
        }
    }

    pub(super) fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        self.pulse.update(cx, |pulse, _| pulse.expect());
        self.player.toggle_pause(cx);
    }

    pub(super) fn release_key(&mut self, cx: &mut Context<Self>) {
        if self.key.take().is_some() {
            self.pulse.update(cx, |pulse, _| pulse.step(false));
            self.jump.update(cx, |jump, cx| jump.release(cx));
            self.player.command(&["keyup"]);
        }
    }

    /// Shows the icon for a key or mouse button that jumps back or forwards. A wheel may only make a `part` of a jump.
    fn show_jump(&self, name: &str, part: f64, held: bool, cx: &mut Context<Self>) {
        let state = self.player.state(cx);
        if let Some(mut step) = state.jump(name) {
            step.amount *= part;
            let room = state.room(step, self.player.time());
            let [delay, rate] =
                ["input-ar-delay", "input-ar-rate"].map(|name| state.value(name).as_f64().unwrap_or(0.));
            let repeat = held.then_some((delay / 1000., rate));
            self.jump.update(cx, |jump, cx| jump.show(step, room, repeat, cx));
        }
    }

    fn replay(&mut self, cx: &mut Context<Self>) {
        let state = self.player.state(cx);
        if state.seekable {
            let step = Step { amount: -replay::BACK, unit: "s" };
            let room = state.room(step, self.player.time());
            self.jump.update(cx, |jump, cx| jump.show(step, room, None, cx));
        }
        self.player.replay(cx);
    }

    /// Shows the controls and hides them again after a while without another call.
    pub(super) fn show_controls(&mut self, hide_after: Duration, window: &mut Window, cx: &mut Context<Self>) {
        if self.controls.target() < 1. {
            self.controls.animate_to(1., theme::FADE_IN);
            cx.notify();
        }
        let hide_at = Instant::now() + hide_after;
        // A running timer notices a later time by itself.
        let running = self.hiding.is_some() && hide_at >= self.hide_at;
        self.hide_at = hide_at;
        if !running {
            self.hiding = Some(cx.spawn_in(window, async |this, cx| {
                while let Ok(Some(left)) = this.update_in(cx, Self::hide_controls) {
                    cx.background_executor().timer(left).await;
                }
            }));
        }
    }

    /// Hides the controls when it is time, else returns how long to wait.
    fn hide_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Duration> {
        let left = self.hide_at.saturating_duration_since(Instant::now());
        if !left.is_zero() {
            return Some(left);
        }
        self.hiding = None;
        // Whatever ends one of these reasons to stay calls `show_controls` again.
        // The window is a TV's remote control, which has nothing to cover.
        let stay = !self.player.state(cx).playing()
            || self.player.state(cx).on_tv
            || self.covered(cx)
            || self.seek_bar.read(cx).dragging()
            || Self::pointer_on_controls(window);
        if !stay {
            self.controls.animate_to(0., theme::FADE_OUT);
            // Space must not press a button that nobody sees.
            window.focus(&self.focus, cx);
            if pointer_inside(window) {
                native::hide_pointer();
            }
            cx.notify();
        }
        None
    }

    fn pointer_on_controls(window: &Window) -> bool {
        let y = window.mouse_position().y;
        let bottom = window.viewport_size().height - theme::CONTROL_ROW - theme::SEEK_BAR;
        pointer_inside(window) && (y < theme::TITLE_BAR || y > bottom)
    }
}
