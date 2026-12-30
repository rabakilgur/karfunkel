//! Controls that are smaller than a row: they stand at the end of one.

use std::rc::Rc;

use gpui::{
    AnimationExt as _, App, ClickEvent, ElementId, Hsla, Role, SharedString, SpringAnimation, Toggled, Window, div,
    prelude::*, px, transparent_black,
};

use super::icon;
use crate::{
    icons,
    language::{Text, tr},
    theme,
};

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
                .px(px(7.))
                .rounded(px(4.))
                .border_1()
                .border_color(transparent_black())
                .flex()
                .items_center()
                .justify_center()
                .whitespace_nowrap()
                .text_size(px(13.))
                .map(|segment| if selected { segment.bg(theme::track()) } else { segment.text_color(theme::muted()) })
                .hover(|style| style.text_color(theme::text()))
                .focus_visible(|style| style.border_color(theme::text()))
                .on_click(move |_, window, cx| on_select(choice, window, cx))
                .child(label)
        }),
    )
}

/// Two buttons around a value, and one to take it back to where it started if that is somewhere else.
pub fn stepper(
    name: Text,
    value: impl Into<SharedString>,
    changed: bool,
    // Gets -1 or 1 for a step, and `None` to start over.
    on_step: impl Fn(Option<f64>, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_step = Rc::new(on_step);
    let button = |glyph, label: Text, step| {
        let on_step = on_step.clone();
        small_button(SharedString::from(format!("{name}: {label}")), glyph, move |_, window, cx| {
            on_step(step, window, cx);
        })
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .when(changed, |stepper| stepper.child(button(icons::UNDO, tr("reset"), None)))
        .child(button(icons::MINUS, tr("less"), Some(-1.)))
        .child(div().min_w(px(52.)).flex().justify_center().text_color(theme::muted()).child(value.into()))
        .child(button(icons::PLUS, tr("more"), Some(1.)))
}

fn small_button(
    label: SharedString,
    glyph: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(label.clone())
        .role(Role::Button)
        .aria_label(label)
        .focusable()
        .tab_stop(true)
        .flex_none()
        .size(px(26.))
        .rounded(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .hover(|style| style.bg(theme::hover()))
        .active(|style| style.bg(theme::pressed()))
        .focus_visible(|style| style.bg(theme::hover()))
        .on_click(on_click)
        .child(icon(glyph, 12.))
}

/// Colours to choose from. Their names are for screen readers.
pub fn swatches<T: Copy + PartialEq + 'static>(
    colors: impl IntoIterator<Item = (T, Text, Hsla)>,
    current: Option<T>,
    on_select: impl Fn(T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_select = Rc::new(on_select);
    div().flex_none().flex().gap(px(6.)).children(colors.into_iter().map(move |(choice, name, color)| {
        let (on_select, selected) = (on_select.clone(), current == Some(choice));
        div()
            .id(name)
            .role(Role::RadioButton)
            .aria_label(name)
            .aria_toggled(Toggled::from(selected))
            .focusable()
            .tab_stop(true)
            .size(px(26.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .border_2()
            .map(
                |ring| {
                    if selected { ring.border_color(theme::text()) } else { ring.border_color(theme::text().alpha(0.)) }
                },
            )
            .focus_visible(|style| style.border_color(theme::muted()))
            .on_click(move |_, window, cx| on_select(choice, window, cx))
            .child(div().size(px(18.)).rounded_full().bg(color))
    }))
}
