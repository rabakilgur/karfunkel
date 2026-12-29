//! The player window: the interface over the video, and what the window has to do with mpv.

use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, Entity, ExternalPaths, FocusHandle, MouseMoveEvent, Pixels, Point, Render, StyleRefinement,
    Task, TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowOptions, black, canvas, div,
    linear_color_stop, linear_gradient, prelude::*, px, size,
};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{SW_HIDE, SW_RESTORE},
};

use crate::{
    menus::{Anchor, Menu, Page, share, transcode},
    player::{Player, PlayerEvent},
    startup, theme,
    video_layer::VideoLayer,
    widgets::{Blurs, Fade, pointer_inside, sheet::Sheet},
};

mod controls;
mod input;
mod keys;
mod native;
mod screens;
mod seek_bar;
mod sync;
mod title_bar;
pub mod toast;

use seek_bar::SeekBar;
use sync::Wanted;
use toast::Toast;

/// How long mpv may take to shut down once the window is closed.
const PATIENCE: Duration = Duration::from_secs(3);

pub fn open(player: Player, cx: &mut App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1120.), px(630.)), cx))),
        window_min_size: Some(size(px(400.), px(240.))),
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
    seek_bar: Entity<SeekBar>,
    toast: Entity<Toast>,
    menu: Option<Entity<Menu>>,
    sheet: Entity<Sheet>,

    /// Made when mpv has a picture for the first time.
    layer: Option<VideoLayer>,
    swap_chain: Option<i64>,
    /// The size mpv draws at, in physical pixels, and the scale factor of its text.
    size: (u32, u32),
    scale: f32,
    /// What mpv has asked for last, and what the window is.
    wanted: Wanted,
    maximized: bool,
    minimized: bool,
    /// Whether the layer shows.
    visible: bool,
    title: String,
    playing: bool,
    awake: (bool, bool),
    /// How far mpv lifts the subtitles.
    lift: i64,

    /// How visible the controls and the title bar are.
    controls: Fade,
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
        cx.subscribe_in(player.entity(), window, |this, _, event, _, cx| match event {
            PlayerEvent::Failed(message) => toast::show(message.clone(), cx),
            PlayerEvent::Closing => native::show(this.handle, SW_HIDE),
        })
        .detach();
        let convert = transcode::Convert::init(cx);
        cx.observe(&convert, |this, _, cx| this.stay_awake(cx)).detach();
        cx.subscribe_in(&convert, window, |this, _, _: &transcode::CloseApp, window, cx| this.close(window, cx))
            .detach();
        let sharing = share::Sharing::init(player.clone(), cx);
        cx.observe(&sharing, |this, _, cx| this.stay_awake(cx)).detach();
        cx.on_focus_lost(window, Self::restore_focus).detach();
        let sheet = Sheet::new(player.clone(), cx);
        cx.observe_in(&sheet, window, |this, sheet, window, cx| {
            if !sheet.read(cx).is_open() && sheet.read(cx).focus().contains_focused(window, cx) {
                this.restore_focus(window, cx);
                this.show_controls(theme::HIDE_AFTER, window, cx);
            }
        })
        .detach();
        cx.observe_window_bounds(window, Self::window_changed).detach();
        cx.observe_window_visibility(window, |this, _, window, cx| this.window_changed(window, cx)).detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.release_key();
            }
            this.window_changed(window, cx);
        })
        .detach();
        cx.observe_window_display(window, |this, window, cx| this.send_refresh_rate(window, cx)).detach();
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = this.update(cx, |this, cx| this.close(window, cx));
            // mpv saves its state first; the app ends when it is done.
            false
        });

        let mut this = Self {
            seek_bar: cx.new(|cx| SeekBar::new(player.clone(), window, cx)),
            toast: Toast::new(player.clone(), cx),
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
            maximized: false,
            minimized: false,
            visible: false,
            title: String::new(),
            playing: false,
            awake: (false, false),
            lift: 0,
            controls: Fade::new(1.),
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
        native::show(self.handle, SW_HIDE);
        self.player.quit(cx);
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
        page: fn(&mut Menu, &mut Window, &mut Context<Menu>) -> Page,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let player = self.player.clone();
        let menu = cx.new(|cx| Menu::new(player, anchor, page, window, cx));
        cx.observe_in(&menu, window, |this, menu, window, cx| {
            // What the menu has opened may have the focus already.
            if menu.read(cx).closing() && menu.read(cx).focus().contains_focused(window, cx) {
                this.restore_focus(window, cx);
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
        self.player.show_time(shown.then_some(duration / pixels), cx);

        self.lift_subtitles(window, cx);

        let state = self.player.state(cx);
        let (idle, video, started, buffering) = (state.idle, state.shows_video(), state.started, state.buffering);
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
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, _| {
                this.player.open(files.paths().iter().map(|file| file.to_string_lossy().into_owned()).collect());
            }))
            // Everything painted after this collects its blurred areas, and the canvas at the end passes them on.
            .child(canvas(|_, _, _| {}, |_, (), _, cx| cx.default_global::<Blurs>().0.clear()).absolute())
            .when(!idle && !video && !started, |root| root.bg(black()))
            .when(!idle && !video && started, |root| root.child(self.audio_screen(cx)))
            .when(idle, |root| root.child(self.idle_screen(cx)))
            .when(buffering, |root| root.child(self.buffering(video)))
            .when(shown && !idle && uncovered > 0., |root| {
                root.child(div().absolute().inset_0().opacity(opacity * uncovered).child(self.controls(window, cx)))
            })
            .when(shown, |root| {
                root.child(div().absolute().inset_0().opacity(opacity).child(self.title_bar(window, cx)))
            })
            .child(self.sheet.clone())
            .child(self.toast.clone())
            .children(self.menu.clone())
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, (), window, cx| {
                        // Movements count everywhere, also on what covers the video.
                        let moved = this.clone();
                        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                            if phase.capture() {
                                let _ = moved.update(cx, |this, cx| {
                                    this.hovered = true;
                                    this.show_controls(theme::HIDE_AFTER, window, cx);
                                });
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
