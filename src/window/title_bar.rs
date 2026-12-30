//! The title and the caption buttons, drawn over the video.

use gpui::{AnyElement, Context, Div, Stateful, Window, WindowControlArea, div, prelude::*, px};

use super::{PlayerWindow, shade};
use crate::{
    icons,
    language::{Text, tr},
    theme,
    widgets::{icon, pointer_inside},
};

fn caption_button(glyph: &'static str, label: Text, close: bool, window: &Window) -> Stateful<Div> {
    let (hover, pressed) = if close {
        (theme::close_button(), theme::close_button().alpha(0.9))
    } else {
        (theme::hover(), theme::pressed())
    };
    div()
        .id(label)
        .role(gpui::Role::Button)
        .aria_label(label)
        .occlude()
        .flex_none()
        .w(theme::CAPTION_BUTTON)
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .when(pointer_inside(window), |button| button.hover(move |style| style.bg(hover)))
        .active(move |style| style.bg(pressed))
        .child(icon(glyph, 10.))
}

impl PlayerWindow {
    pub(super) fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.player.state(cx);
        let (idle, pinned) = (state.idle, state.pinned);
        let title = if idle { "Karfunkel".into() } else { state.title.clone() };
        let bar = div().absolute().top_0().left_0().right_0().h(theme::TITLE_BAR).flex().items_center().child(
            div()
                .flex_1()
                .min_w_0()
                .pl(px(12.))
                .pr(px(8.))
                .truncate()
                .text_size(px(12.))
                .when(idle, |title| title.text_color(theme::muted()))
                .child(title),
        );
        let maximized = window.is_maximized();
        // Windows has no caption in fullscreen, so its buttons would do nothing there.
        let bar = if window.is_fullscreen() {
            bar.into_any_element()
        } else {
            bar.id("title-bar")
                .occlude()
                .window_control_area(WindowControlArea::Drag)
                .child(
                    caption_button(if pinned { icons::PINNED } else { icons::PIN }, tr("Keep on top"), false, window)
                        .aria_toggled(pinned.into())
                        .when(pinned, |button| button.text_color(theme::accent(cx)))
                        .on_click(cx.listener(move |this, _, _, _| this.player.set("ontop", !pinned))),
                )
                .child(
                    caption_button(icons::MINIMIZE, tr("Minimize"), false, window)
                        .window_control_area(WindowControlArea::Min),
                )
                .child(
                    caption_button(
                        if maximized { icons::RESTORE } else { icons::MAXIMIZE },
                        if maximized { tr("Restore") } else { tr("Maximize") },
                        false,
                        window,
                    )
                    .window_control_area(WindowControlArea::Max),
                )
                .child(
                    caption_button(icons::CLOSE, tr("Close"), true, window)
                        .window_control_area(WindowControlArea::Close),
                )
                .into_any_element()
        };
        div().when(!idle, |bar| bar.child(shade(px(96.), 0.7, true))).child(bar).into_any_element()
    }
}
