//! The player window: the interface over the video, and what the window has to do with mpv.

use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, DisplayId, Entity, ExternalPaths, FocusHandle, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, Size, StyleRefinement, Task, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions, black, canvas, div, linear_color_stop, linear_gradient,
    prelude::*, px, size,
};
use karfunkel_core::interpolation::Interpolation;
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{SW_HIDE, SW_RESTORE},
};

use crate::{
    language::tr,
    menus::{self, Anchor, Menu, Page, cast, share, transcode},
    player::{Player, PlayerEvent},
    settings, startup, theme,
    video_layer::{SwapChain, VideoLayer},
    widgets::{Blurs, Fade, Pointer, pointer_inside, sheet::Sheet},
};

mod bars;
mod controls;
mod devices;
mod input;
mod intro;
mod jump;
pub mod keys;
mod messages;
mod native;
mod pulse;
mod rate;
pub mod ratio;
mod recent_videos;
mod screens;
mod seek_bar;
mod strip;
mod sync;
mod taskbar;
mod title_bar;
pub mod toast;

pub use controls::time_text;
use intro::Intro;
use jump::Jump;
use pulse::Pulse;
pub use recent_videos::RecentVideos as Recent;
use recent_videos::RecentVideos;
use seek_bar::SeekBar;
use sync::Wanted;
use toast::Toast;

/// How long mpv may take to shut down once the window is closed.
const PATIENCE: Duration = Duration::from_secs(3);

/// The smallest window whose controls are still usable.
const SMALLEST: Size<Pixels> = size(px(400.), px(240.));

/// Where the window was when it was closed, unless that place is gone together with its screen.
fn last_place(cx: &App) -> (Option<DisplayId>, WindowBounds) {
    let settings = settings::get(cx);
    let displays: Vec<_> = cx.displays().iter().map(|display| (display.id(), display.visible_bounds())).collect();
    let place = settings.window.and_then(|bounds| {
        let (id, display) = displays.iter().find(|(_, display)| display.contains(&bounds.center()))?;
        Some((Some(*id), reachable(bounds, *display)))
    });
    let (display, bounds) = place.unwrap_or_else(|| {
        let bounds = settings.window.map_or(size(px(1120.), px(630.)), |bounds| bounds.size.max(&SMALLEST));
        let room = cx.primary_display().map_or(bounds, |display| display.visible_bounds().size);
        (None, Bounds::centered(None, bounds.min(&room), cx))
    });
    (display, if settings.maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) })
}

/// Moves and shrinks a window so that its title bar can be grabbed on this display.
fn reachable(mut bounds: Bounds<Pixels>, display: Bounds<Pixels>) -> Bounds<Pixels> {
    bounds.size = bounds.size.max(&SMALLEST).min(&display.size);
    bounds.origin.y = bounds.origin.y.max(display.top());
    bounds
}

pub fn open(player: Player, cx: &mut App) {
    let (display_id, window_bounds) = last_place(cx);
    let options = WindowOptions {
        display_id,
        window_bounds: Some(window_bounds),
        window_min_size: Some(SMALLEST),
        titlebar: Some(TitlebarOptions {
            title: Some("Karfunkel".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        window_background: WindowBackgroundAppearance::MicaBackdrop,
        // A pinned window should stay smooth while another one is in use.
        inactive_frame_interval: None,
        ..WindowOptions::default()
    };
    let opening = cx.open_window(options, |window, cx| {
        window.on_next_frame(|_, cx| {
            // This runs right before the first frame is drawn and shown, the task right after it.
            cx.spawn(async |_| startup::trace("window visible")).detach();
        });
        cx.new(|cx| PlayerWindow::new(player, window, cx))
    });
    cx.spawn(async move |cx| {
        if let Err(error) = opening.await {
            log::error!("the window did not open: {error:#}");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

pub struct PlayerWindow {
    player: Player,
    handle: HWND,
    focus: FocusHandle,
    pulse: Entity<Pulse>,
    jump: Entity<Jump>,
    intro: Intro,
    seek_bar: Entity<SeekBar>,
    toast: Entity<Toast>,
    recent: Entity<RecentVideos>,
    menu: Option<Entity<Menu>>,
    sheet: Entity<Sheet>,

    /// Made when mpv has a picture for the first time.
    layer: Option<VideoLayer>,
    swap_chain: Option<SwapChain>,
    /// The size mpv draws at, in physical pixels, and the scale factor of its text.
    size: (u32, u32),
    scale: f32,
    /// What mpv has asked for last, and what the window is.
    wanted: Wanted,
    fullscreen: bool,
    maximized: bool,
    minimized: bool,
    /// Whether the layer shows.
    visible: bool,
    title: String,
    playing: bool,
    /// Whether the window is above all others right now.
    on_top: bool,
    bars: bars::Bars,
    rate: rate::Rate,
    /// The ratio the window was last fitted to, or 0.
    fitted: f64,
    /// Whether mpv draws into the whole window without looking at the shape of the video.
    stretched: bool,
    awake: (bool, bool),
    /// How far mpv lifts the subtitles.
    lift: i64,

    /// How visible the controls and the title bar are.
    controls: Fade,
    /// The icon on the play button, from play to pause.
    morph: Fade,
    /// When they may disappear, and the timer that waits for it.
    hide_at: Instant,
    hiding: Option<Task<()>>,
    /// Whether the pointer has moved over the window since it was last seen to leave.
    hovered: bool,
    show_remaining: bool,
    volume_open: bool,

    /// Where the left button went down on the video.
    press: Option<Point<Pixels>>,
    /// A click that waits to become a double click.
    click: Option<Task<()>>,
    /// Whether the last click has already paused or continued playback.
    click_done: bool,
    /// The key mpv repeats until it is released.
    key: Option<String>,
}

impl PlayerWindow {
    fn new(player: Player, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let handle = native::handle(window);
        native::darken(handle);
        native::refuse_screen_saver(handle);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);

        cx.observe_in(player.entity(), window, |this, _, window, cx| this.player_changed(window, cx)).detach();
        cx.subscribe_in(player.entity(), window, |this, _, event, window, cx| match event {
            PlayerEvent::Failed(message) => toast::show(message.clone(), cx),
            // Otherwise it would fail again with every video.
            PlayerEvent::NotSmooth(reason) => {
                settings::smooth(&this.player, false, Interpolation::Off, cx);
                toast::show(tr("Smooth motion is off: {}").with(&[reason]), cx);
            }
            PlayerEvent::Finished => this.close(window, cx),
            PlayerEvent::Closing => this.leave(cx),
        })
        .detach();
        let convert = transcode::Convert::init(cx);
        cx.observe(&convert, |this, _, cx| this.stay_awake(cx)).detach();
        cx.subscribe_in(&convert, window, |this, _, _: &transcode::CloseApp, window, cx| this.close(window, cx))
            .detach();
        let sharing = share::Sharing::init(player.clone(), cx);
        cx.observe(&sharing, |this, _, cx| this.stay_awake(cx)).detach();
        cast::Casting::init(player.clone(), cx);
        cx.on_focus_lost(window, Self::restore_focus).detach();
        let sheet = Sheet::new(player.clone(), cx);
        cx.observe_in(&sheet, window, |this, sheet, window, cx| {
            if !sheet.read(cx).is_open() {
                if sheet.read(cx).focus().contains_focused(window, cx) {
                    this.restore_focus(window, cx);
                }
                this.show_controls(theme::HIDE_AFTER, window, cx);
            }
        })
        .detach();
        cx.observe_window_bounds(window, Self::window_changed).detach();
        cx.observe_window_visibility(window, |this, _, window, cx| this.window_changed(window, cx)).detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.release_key(cx);
            }
            this.window_changed(window, cx);
        })
        .detach();
        cx.observe_window_display(window, |this, window, cx| {
            this.send_refresh_rate(window, cx);
            this.follow_rate(cx);
        })
        .detach();
        cx.observe_global_in::<settings::Store>(window, |this, _, cx| this.follow_settings(cx)).detach();
        Self::follow_windows(handle, window, cx);
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = this.update(cx, |this, cx| this.close(window, cx));
            // mpv saves its state first; the app ends when it is done.
            false
        });

        let recent = RecentVideos::new(player.clone(), cx);
        cx.subscribe_in(&recent, window, |this, recent, menu: &recent_videos::Menu, window, cx| {
            let page = menus::recent(recent.clone(), menu.path.clone());
            this.open_menu(Anchor::Pointer(menu.position), page, window, cx);
        })
        .detach();

        let pulse = Pulse::new(&player, cx);
        cx.observe(&pulse, |this, _, cx| this.follow_settings(cx)).detach();
        let mut this = Self {
            seek_bar: cx.new(|cx| SeekBar::new(player.clone(), pulse.clone(), window, cx)),
            pulse,
            jump: cx.new(|_| Jump::default()),
            intro: Intro::default(),
            toast: Toast::new(player.clone(), cx),
            recent,
            player,
            handle,
            focus,
            menu: None,
            sheet,
            layer: None,
            swap_chain: None,
            size: (0, 0),
            scale: 0.,
            wanted: Wanted::default(),
            fullscreen: false,
            maximized: false,
            minimized: false,
            visible: false,
            title: String::new(),
            playing: false,
            on_top: false,
            bars: Default::default(),
            rate: Default::default(),
            fitted: 0.,
            stretched: false,
            awake: (false, false),
            lift: 0,
            controls: Fade::new(1.),
            morph: Fade::new(1.),
            hide_at: Instant::now(),
            hiding: None,
            hovered: false,
            show_remaining: false,
            volume_open: false,
            press: None,
            click: None,
            click_done: false,
            key: None,
        };
        this.window_changed(window, cx);
        this.send_refresh_rate(window, cx);
        this.player.follow(cx);
        this
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ask_first(window, cx) {
            return;
        }
        self.leave(cx);
        self.player.quit(cx);
    }

    /// Hides the window. The app ends once mpv has shut down, or when that takes too long, for example because of a script.
    fn leave(&mut self, cx: &mut Context<Self>) {
        self.rate.close();
        native::show(self.handle, SW_HIDE);
        cx.spawn(async |_, cx| {
            cx.background_executor().timer(PATIENCE).await;
            log::warn!("mpv does not shut down");
            cx.update(|cx| cx.quit());
        })
        .detach();
    }

    /// Closing would end a running conversion, so the user decides. `true` if the window has to stay for the answer.
    fn ask_first(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let ask = transcode::converter(cx).clone().update(cx, transcode::Convert::ask);
        if ask {
            if native::is_minimized(self.handle) {
                native::show(self.handle, SW_RESTORE);
            }
            self.close_menu(cx);
            transcode::show(window, cx);
        }
        ask
    }

    fn open_menu(
        &mut self,
        anchor: Anchor,
        page: impl Fn(&mut Menu, &mut Window, &mut Context<Menu>) -> Page + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let player = self.player.clone();
        let menu = cx.new(|cx| Menu::new(player, anchor, page, window, cx));
        cx.observe_in(&menu, window, |this, menu, window, cx| {
            if menu.read(cx).closing() {
                // What the menu has opened may have the focus already.
                if menu.read(cx).focus().contains_focused(window, cx) {
                    this.restore_focus(window, cx);
                }
                this.show_controls(theme::HIDE_AFTER, window, cx);
            }
        })
        .detach();
        self.menu = Some(menu);
        self.show_controls(theme::HIDE_AFTER, window, cx);
    }

    /// The focused row disappears with its page. Without a new focus, all keys would be lost.
    fn restore_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let menu = self.menu.as_ref().map(|menu| menu.read(cx)).filter(|menu| !menu.closing());
        let sheet = Some(self.sheet.read(cx)).filter(|sheet| sheet.is_open());
        let focus = sheet.map(Sheet::focus).or(menu.map(Menu::focus)).unwrap_or(&self.focus).clone();
        window.focus(&focus, cx);
    }

    /// Whether a popover or a sheet is open, which then gets all keys.
    fn covered(&self, cx: &App) -> bool {
        self.menu.as_ref().is_some_and(|menu| !menu.read(cx).closing()) || self.sheet.read(cx).is_open()
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = &self.menu {
            menu.update(cx, |menu, cx| menu.close(cx));
        }
    }
}

/// A shadow from the window's upper or lower edge, so that white text can be read on any video.
fn shade(height: Pixels, strength: f32, from_top: bool) -> impl IntoElement {
    let (near, far) = (linear_color_stop(black().opacity(strength), 0.), linear_color_stop(black().opacity(0.), 1.));
    let shade = div().absolute().left_0().right_0().h(height);
    if from_top {
        shade.top_0().bg(linear_gradient(180., near, far))
    } else {
        shade.bottom_0().bg(linear_gradient(0., near, far))
    }
}

impl Render for PlayerWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // There is no event for the pointer leaving the window, only this redraw.
        if self.hovered && !pointer_inside(window) {
            self.hovered = false;
            self.volume_open = false;
            self.show_controls(theme::HIDE_AFTER_LEAVING, window, cx);
        }
        if self.menu.as_ref().is_some_and(|menu| menu.read(cx).closed()) {
            self.menu = None;
        }

        let opacity = self.controls.value(window, cx);
        let uncovered = 1. - self.sheet.update(cx, |sheet, cx| sheet.opacity(window, cx));
        let shown = opacity > 0. || self.controls.target() > 0.;
        let duration = self.player.state(cx).length().unwrap_or(f64::INFINITY);
        let pixels = f64::from(f32::from(Self::seek_bar_width(window)) * self.scale);
        let finest = self.seek_bar.read(cx).strip_scale().map(|scale| scale / f64::from(self.scale));
        self.player.show_time(shown.then_some(finest.unwrap_or(duration / pixels)), cx);

        self.lift_subtitles(window, cx);
        // The settings may have changed as well.
        self.follow_intro(cx);

        let state = self.player.state(cx);
        let (idle, video, started, on_tv) = (state.idle, state.shows_video(), state.started, state.on_tv);
        let waiting = state.waiting() || cast::casting(cx).read(cx).waiting();
        let this = cx.entity().downgrade();
        div()
            .id("player")
            .size_full()
            .relative()
            .overflow_hidden()
            .font_family(theme::FONT)
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(theme::text())
            .track_focus(&self.focus)
            .map(|root| self.with_input(root, cx))
            .drag_over::<ExternalPaths>(|style: StyleRefinement, _, _, _| style.bg(theme::hover()))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| {
                this.player.open(files.paths().iter().map(|file| file.to_string_lossy().into_owned()).collect(), cx);
            }))
            // Everything painted after this collects its blurred areas, and the canvas at the end passes them on.
            .child(canvas(|_, _, _| {}, |_, (), _, cx| cx.default_global::<Blurs>().0.clear()).absolute())
            .when(!idle && !video && !started, |root| root.bg(black()))
            .when(!idle && on_tv, |root| root.child(self.tv_screen(cx)))
            .when(!idle && !video && !on_tv && started, |root| root.child(self.audio_screen(cx)))
            .when(idle, |root| root.child(self.idle_screen(cx)).child(self.idle_controls(window, cx)))
            .when(waiting, |root| root.child(self.buffering(video)))
            .child(self.pulse.clone())
            .child(self.jump.clone())
            .when(shown && !idle && uncovered > 0., |root| {
                root.child(div().absolute().inset_0().opacity(opacity * uncovered).child(self.controls(window, cx)))
            })
            .when(shown, |root| {
                root.child(div().absolute().inset_0().opacity(opacity).child(self.title_bar(window, cx)))
            })
            .child(self.intro_button(window, cx))
            .child(self.sheet.clone())
            .child(self.toast.clone())
            .children(self.menu.clone())
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, (), window, cx| {
                        // Movements count everywhere, also on what covers the video.
                        let moved = this.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase.capture() {
                                cx.default_global::<Pointer>().moved(event.position);
                                let _ = moved.update(cx, |this, cx| {
                                    this.hovered = true;
                                    this.show_controls(theme::HIDE_AFTER, window, cx);
                                });
                            }
                        });
                        window.on_mouse_event(|event: &MouseDownEvent, phase, _, cx| {
                            if phase.capture() && event.button == MouseButton::Left {
                                let pointer = cx.default_global::<Pointer>();
                                (pointer.held, pointer.pressed) = (true, Some(event.position));
                            }
                        });
                        window.on_mouse_event(|event: &MouseUpEvent, phase, _, cx| {
                            if phase.capture() && event.button == MouseButton::Left {
                                cx.default_global::<Pointer>().held = false;
                            }
                        });
                        let blurs = std::mem::take(&mut cx.default_global::<Blurs>().0);
                        let _ = this.update(cx, |this, _| this.update_layer(|layer| layer.set_blurs(&blurs)));
                    },
                )
                .absolute(),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{bounds, point};

    use super::*;

    #[test]
    fn title_bar_stays_on_the_display() {
        let display = bounds(point(px(0.), px(0.)), size(px(1920.), px(1040.)));
        let place = |x, y, width, height| bounds(point(px(x), px(y)), size(px(width), px(height)));
        assert_eq!(reachable(place(100., 50., 800., 450.), display), place(100., 50., 800., 450.));
        assert_eq!(reachable(place(-200., -60., 800., 450.), display), place(-200., 0., 800., 450.));
        assert_eq!(reachable(place(0., 0., 5000., 20.), display), place(0., 0., 1920., 240.));
    }
}
