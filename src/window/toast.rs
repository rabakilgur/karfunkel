//! Short messages above the controls.

use std::time::Duration;

use gpui::{App, Context, Entity, Global, Render, SharedString, Task, Window, div, prelude::*, px};

use crate::{
    icons,
    player::Player,
    theme,
    widgets::{Fade, icon, panel},
};

const SHOWN_FOR: Duration = Duration::from_secs(6);

/// Shows a short message for a few seconds. A newer one replaces it.
pub fn show(message: impl Into<SharedString>, cx: &mut App) {
    let toast = cx.global::<Current>().0.clone();
    toast.update(cx, |toast, cx| {
        toast.message = message.into();
        toast.fade.animate_to(1., theme::FADE_IN);
        toast.hide = Some(cx.spawn(async move |toast, cx| {
            cx.background_executor().timer(SHOWN_FOR).await;
            let _ = toast.update(cx, |toast, cx| {
                toast.fade.animate_to(0., theme::FADE_OUT);
                cx.notify();
            });
        }));
        cx.notify();
    });
}

struct Current(Entity<Toast>);

impl Global for Current {}

pub struct Toast {
    player: Player,
    message: SharedString,
    fade: Fade,
    hide: Option<Task<()>>,
}

impl Toast {
    pub fn new(player: Player, cx: &mut App) -> Entity<Self> {
        let toast = cx.new(|_| Self { player, message: SharedString::default(), fade: Fade::new(0.), hide: None });
        cx.set_global(Current(toast.clone()));
        toast
    }
}

impl Render for Toast {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let opacity = self.fade.value(window, cx);
        let (video, idle) = (self.player.state(cx).shows_video(), self.player.state(cx).idle);
        div()
            .absolute()
            .bottom(theme::CONTROL_ROW + theme::SEEK_BAR + px(12.))
            .left(px(16.))
            .right(px(16.))
            .flex()
            // On the left during playback, as popovers open on the right.
            .when(idle, |place| place.justify_center())
            .when(opacity > 0., |place| {
                place.child(
                    panel(8., opacity, video)
                        .max_w(px(520.))
                        .px(px(14.))
                        .py(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(icon(icons::WARNING, 16.))
                        .child(div().min_w_0().line_clamp(3).child(self.message.clone())),
                )
            })
    }
}
