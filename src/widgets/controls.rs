//! Controls that are smaller than a row: they stand at the end of one.

use std::rc::Rc;

use gpui::{
    AnimationExt as _, App, ElementId, Role, SharedString, SpringAnimation, Toggled, Window, div, prelude::*, px,
};

use crate::theme;

/// Shows whether something is on. The row around it takes the click.
pub fn switch(id: impl Into<ElementId>, on: bool, cx: &App) -> impl IntoElement {
    let accent = theme::accent(cx);
    div()
        .flex_none()
        .relative()
        .w(px(34.))
        .h(px(18.))
        .rounded_full()
        .border_1()
        .map(|track| if on { track.bg(accent).border_color(accent) } else { track.border_color(theme::muted()) })
        .with_spring(id, SpringAnimation::new(theme::SPRING).to(on), move |track, on| {
            let size = on.interpolate_clamped(px(10.), px(12.));
            track.child(
                div()
                    .absolute()
                    .top(px(8.) - size / 2.)
                    .left(on.interpolate_clamped(px(3.), px(17.)))
                    .size(size)
                    .rounded_full()
                    .bg(on.interpolate_clamped(theme::muted(), theme::ground())),
            )
        })
}

/// A few short choices side by side, on a second line if there is no room. The labels are ids as well, so two groups with the same ones need parents with an id.
pub fn segments<T: Copy + PartialEq + 'static>(
    choices: impl IntoIterator<Item = (T, impl Into<SharedString>)>,
    current: Option<T>,
    on_select: impl Fn(T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_select = Rc::new(on_select);
    div().p(px(2.)).rounded(px(6.)).bg(theme::pressed()).flex().flex_wrap().justify_end().children(
        choices.into_iter().map(move |(choice, label)| {
            let (label, on_select, selected) = (label.into(), on_select.clone(), current == Some(choice));
            div()
                .id(label.clone())
                .role(Role::RadioButton)
                .aria_label(label.clone())
                .aria_toggled(Toggled::from(selected))
                .focusable()
                .tab_stop(true)
                .h(px(26.))
                .px(px(8.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .whitespace_nowrap()
                .text_size(px(13.))
                .map(|segment| if selected { segment.bg(theme::track()) } else { segment.text_color(theme::muted()) })
                .hover(|style| style.text_color(theme::text()))
                .focus_visible(|style| style.bg(theme::hover()))
                .on_click(move |_, window, cx| on_select(choice, window, cx))
                .child(label)
        }),
    )
}
