use gpui::{Div, ElementId, Role, SharedString, Stateful, Window, div, prelude::*, px};

use super::pointer_inside;
use crate::{icons, theme};

/// A glyph from `icons`, centred in a square of its own size.
pub fn icon(glyph: &'static str, size: f32) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .font_family(icons::FONT)
        .text_size(px(size))
        .line_height(px(size))
        .child(glyph)
}

/// A square button in the control row, still without an icon. `label` is for screen readers. The keyboard only reaches it as a `tab_stop`.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, window: &Window) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .focusable()
        .flex_none()
        .size(theme::BUTTON)
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        // Windows does not report where the pointer went when it leaves, so the last button would stay lit.
        .when(pointer_inside(window), |button| button.hover(|style| style.bg(theme::hover())))
        .active(|style| style.bg(theme::pressed()))
        .focus_visible(|style| style.border_1().border_color(theme::text()))
}

/// A `button` with a glyph from `icons`.
pub fn icon_button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: impl Into<SharedString>,
    window: &Window,
) -> Stateful<Div> {
    // The glyphs of the caption buttons fill their square, all others leave some space.
    button(id, label, window).child(icon(glyph, if glyph == icons::CLOSE { 11. } else { 17. }))
}
