//! What is behind the controls when there is no video.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::{PlayerWindow, recent_videos::ABOVE};
use crate::{
    icons,
    language::tr,
    menus::{self, cast},
    theme,
    widgets::{icon, panel, push_button},
};

fn centered() -> gpui::Div {
    div().absolute().inset_0().flex().flex_col().items_center().justify_center()
}

impl PlayerWindow {
    /// Nothing is open.
    pub(super) fn idle_screen(&self, cx: &mut Context<Self>) -> AnyElement {
        let free = !self.covered(cx);
        let recent = !self.recent.update(cx, |recent, _| {
            recent.free = free;
            recent.is_empty()
        });
        let open = push_button(tr("Open file"), recent, cx)
            .tab_stop(free)
            // A press on the button must not move the window.
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| menus::open_dialog(&this.player, cx)));
        let hint = |text| div().text_color(theme::muted()).child(text);
        if recent {
            return centered()
                // Stays clear of the title bar and the gear, so that the gap shrinks in a small window.
                .py(px(40.))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(open)
                        .child(hint(tr("or drop a video here"))),
                )
                .child(div().h(px(ABOVE.1)).min_h(px(ABOVE.0)))
                .child(self.recent.clone())
                .into_any_element();
        }
        centered()
            .gap(px(8.))
            .child(icon(icons::VIDEO, 40.).mb(px(4.)).text_color(theme::muted().alpha(0.4)))
            .child(hint(tr("Drop a video here")).text_size(px(15.)))
            .child(hint(tr("or")))
            .child(open)
            .into_any_element()
    }

    /// Audio without a cover.
    pub(super) fn audio_screen(&self, cx: &Context<Self>) -> AnyElement {
        let state = self.player.state(cx);
        centered()
            .bg(theme::ground())
            .gap(px(4.))
            .px(px(32.))
            .child(icon(icons::MUSIC, 48.).mb(px(16.)).text_color(theme::muted().alpha(0.4)))
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .text_size(px(20.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(state.title.clone()),
            )
            .children(
                state
                    .artist
                    .clone()
                    .map(|artist| div().max_w_full().truncate().text_color(theme::muted()).child(artist)),
            )
            .into_any_element()
    }

    /// A TV shows it.
    pub(super) fn tv_screen(&self, cx: &Context<Self>) -> AnyElement {
        let status = cast::casting(cx).read(cx).status();
        centered()
            .bg(theme::ground())
            .gap(px(4.))
            .px(px(32.))
            .child(icon(icons::TV, 48.).mb(px(16.)).text_color(theme::muted().alpha(0.4)))
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .text_size(px(20.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.player.state(cx).title.clone()),
            )
            .children(status.map(|status| div().max_w_full().truncate().text_color(theme::muted()).child(status)))
            .into_any_element()
    }

    pub(super) fn buffering(&self, video: bool) -> AnyElement {
        centered().child(panel(8., 1., video).px(px(14.)).py(px(8.)).child(tr("Buffering…"))).into_any_element()
    }
}
