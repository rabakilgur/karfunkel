//! What is behind the controls when there is no video.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::PlayerWindow;
use crate::{
    icons,
    language::tr,
    menus, theme,
    widgets::{icon, panel},
};

fn centered() -> gpui::Div {
    div().absolute().inset_0().flex().flex_col().items_center().justify_center()
}

impl PlayerWindow {
    /// Nothing is open.
    pub(super) fn idle_screen(&self, cx: &mut Context<Self>) -> AnyElement {
        let free = !self.covered(cx);
        centered()
            .gap(px(12.))
            .child(icon(icons::VIDEO, 40.).text_color(theme::muted().alpha(0.4)))
            .child(div().text_size(px(15.)).text_color(theme::muted()).child(tr("Drop a video here")))
            .child(
                div()
                    .id("open-file")
                    .role(gpui::Role::Button)
                    .aria_label(tr("Open file"))
                    .focusable()
                    .tab_stop(free)
                    .mt(px(4.))
                    .h(px(32.))
                    .px(px(16.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .bg(theme::pressed())
                    .border_1()
                    .border_color(theme::border())
                    .hover(|style| style.bg(theme::hover()))
                    .active(|style| style.bg(theme::pressed()).text_color(theme::muted()))
                    .focus_visible(|style| style.border_color(theme::text()))
                    // A press on the button must not move the window.
                    .occlude()
                    .on_click(cx.listener(|this, _, _, cx| menus::open_dialog(&this.player, cx)))
                    .child(tr("Open file")),
            )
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

    pub(super) fn buffering(&self, video: bool) -> AnyElement {
        centered().child(panel(8., 1., video).px(px(14.)).py(px(8.)).child(tr("Buffering…"))).into_any_element()
    }
}
