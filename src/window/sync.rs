//! Keeps the window and mpv in step: size, display, picture and the states that both can change.

use gpui::{App, Context, Pixels, Window, WindowBounds};
use windows::Win32::UI::WindowsAndMessaging::{SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE};

use super::{PlayerWindow, native, rate, strip::HEIGHT};
use crate::{
    menus::{share, transcode},
    player::state::State,
    settings, theme,
    video_layer::{SwapChain, VideoLayer},
};

/// What mpv's properties want the window to be.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wanted {
    fullscreen: bool,
    maximized: bool,
    minimized: bool,
}

impl Wanted {
    fn of(state: &State) -> Self {
        let State { fullscreen, maximized, minimized, .. } = *state;
        Self { fullscreen, maximized, minimized }
    }
}

impl PlayerWindow {
    /// mpv is told about the display, as it has no window of its own to look at.
    pub(super) fn send_refresh_rate(&self, window: &Window, cx: &App) {
        if let Some(interval) = window.refresh_interval(cx) {
            let rate = (1. / interval.as_secs_f64()).round();
            self.player.set("display-fps-override", rate::exact(rate as u32));
        }
    }

    /// Brings mpv up to date with the window.
    pub(super) fn window_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let minimized = native::is_minimized(self.handle);
        if minimized != self.minimized {
            self.minimized = minimized;
            self.player.set("window-minimized", minimized);
        }
        self.follow_fullscreen(window);
        // Neither of these windows knows whether it was maximized before.
        let maximized = if minimized || window.is_fullscreen() { self.maximized } else { window.is_maximized() };
        if maximized != self.maximized {
            self.maximized = maximized;
            self.player.set("window-maximized", maximized);
        }
        if !minimized {
            let (WindowBounds::Windowed(bounds) | WindowBounds::Maximized(bounds) | WindowBounds::Fullscreen(bounds)) =
                window.window_bounds();
            settings::update(cx, |settings| (settings.window, settings.maximized) = (Some(bounds), maximized));
        }

        let scale = window.scale_factor();
        if scale != self.scale {
            self.scale = scale;
            let pixels = |length: f32| i64::from((length * scale).round() as i32);
            self.player.set("osd-font-size", pixels(18.));
            self.player.set("osd-outline-size", f64::from(scale));
            self.player.set("osd-margin-x", pixels(16.));
            self.player.set("osd-margin-y", pixels(f32::from(theme::TITLE_BAR) + 8.));
        }
        let viewport = window.viewport_size();
        let pixels = |length: Pixels| (f32::from(length) * scale).round() as u32;
        let size = (pixels(viewport.width), pixels(viewport.height));
        if size != self.size && size.0 > 0 && size.1 > 0 {
            self.size = size;
            self.player.set("d3d11-composition-size", format!("{}x{}", size.0, size.1));
            self.update_layer(|layer| layer.resize(size.0 as f32, size.1 as f32));
        }
        self.follow_ratio(cx);
        cx.notify();
    }

    /// Keeps the subtitles above the controls while those are visible.
    pub(super) fn lift_subtitles(&mut self, window: &Window, cx: &App) {
        let strip = self.seek_bar.read(cx).strip_scale().map_or(Pixels::ZERO, |_| HEIGHT);
        let covered = theme::CONTROL_ROW + theme::SEEK_BAR + strip;
        // mpv counts as if the window were 720 pixels high.
        let shown = self.controls.target() > 0. && !self.sheet.read(cx).is_open();
        let lift = if shown { covered / window.viewport_size().height * 720. } else { 0. };
        if lift as i64 != self.lift {
            self.lift = lift as i64;
            self.player.set("sub-margin-y-offset", self.lift);
        }
    }

    pub(super) fn update_layer(&mut self, update: impl FnOnce(&mut VideoLayer) -> anyhow::Result<()>) {
        if let Some(layer) = &mut self.layer
            && let Err(error) = update(layer)
        {
            log::error!("video layer: {error:#}");
        }
    }

    /// Brings the window up to date with mpv.
    pub(super) fn player_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.player.state(cx);
        let (idle, playing, visible) = (state.idle, state.playing(), state.shows_video());
        let swap_chain = state.swap_chain.clone();
        let title = if idle || state.title.is_empty() { "Karfunkel" } else { &state.title };
        if self.title != title {
            self.title = title.to_owned();
            window.set_window_title(title);
        }

        // Only what changes at mpv's end counts: until it has heard of a change of the window, it reports the old state.
        let wanted = Wanted::of(state);
        let before = std::mem::replace(&mut self.wanted, wanted);
        self.follow_fullscreen(window);
        if wanted.maximized != before.maximized && wanted.maximized != self.maximized {
            self.maximized = wanted.maximized;
            native::show(self.handle, if wanted.maximized { SW_MAXIMIZE } else { SW_RESTORE });
        }
        if wanted.minimized != before.minimized && wanted.minimized != self.minimized {
            self.minimized = wanted.minimized;
            native::show(self.handle, if wanted.minimized { SW_MINIMIZE } else { SW_RESTORE });
        }

        if swap_chain != self.swap_chain {
            if let Some(swap_chain) = &swap_chain {
                self.show_swap_chain(swap_chain);
            }
            self.swap_chain = swap_chain;
        }
        if visible != self.visible {
            self.visible = visible;
            self.update_layer(|layer| layer.set_visible(visible));
        }

        self.stay_awake(cx);
        self.follow_intro(cx);
        self.follow_settings(cx);
        if playing != self.playing {
            self.playing = playing;
            // Appears when paused, and starts the countdown when playing.
            self.show_controls(theme::HIDE_AFTER, window, cx);
        }
    }

    /// Whether something plays, without the moments that only step to the next frame.
    pub(super) fn plays(&self, cx: &App) -> bool {
        let state = self.player.state(cx);
        !state.idle && !state.ended && self.pulse.read(cx).playing()
    }

    /// Brings everything up to date that depends on both mpv and the settings.
    pub(super) fn follow_settings(&mut self, cx: &mut Context<Self>) {
        let state = self.player.state(cx);
        // mpv's `ontop` stays what the user has chosen.
        let on_top = state.pinned && (self.plays(cx) || !settings::get(cx).pin_while_playing);
        if on_top != self.on_top {
            self.on_top = on_top;
            native::pin(self.handle, on_top);
            if state.pinned && !on_top {
                native::step_back(self.handle);
            }
        }
        self.follow_taskbar(cx);
        self.follow_bars(cx);
        self.follow_ratio(cx);
        self.follow_rate(cx);
    }

    /// Keeps the computer awake while it plays, converts or shares something.
    pub(super) fn stay_awake(&mut self, cx: &App) {
        let state = self.player.state(cx);
        let busy = transcode::converter(cx).read(cx).progress().is_some() || share::sharing(cx).read(cx).on();
        let awake = (state.playing() || busy, state.playing() && state.moves() && !state.on_tv);
        if awake != self.awake {
            self.awake = awake;
            native::stay_awake(awake.0, awake.1);
        }
    }

    /// Has to wait while the window is minimized: GPUI would take the place where Windows keeps such windows for the one to return to.
    fn follow_fullscreen(&mut self, window: &Window) {
        if self.wanted.fullscreen != self.fullscreen && !native::is_minimized(self.handle) {
            self.fullscreen = self.wanted.fullscreen;
            window.toggle_fullscreen();
        }
    }

    fn show_swap_chain(&mut self, swap_chain: &SwapChain) {
        if self.layer.is_none() {
            match VideoLayer::new(self.handle) {
                Ok(layer) => self.layer = Some(layer),
                Err(error) => return log::error!("video layer: {error:#}"),
            }
        }
        let ((width, height), visible) = (self.size, self.visible);
        self.update_layer(|layer| {
            layer.set_visible(visible)?;
            layer.resize(width as f32, height as f32)?;
            layer.set_swap_chain(swap_chain)
        });
    }
}
