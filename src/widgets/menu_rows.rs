//! The rows a popover page is made of. The label doubles as the element's id, so it has to be unique on its page.

use gpui::{
    AnimationExt as _, App, ClickEvent, Div, FontWeight, Role, SharedString, SpringAnimation, Stateful, Toggled,
    Window, div, prelude::*, px, white,
};

use super::{Slider, icon};
use crate::{icons, theme};

fn row(label: SharedString, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    div()
        .id(label.clone())
        .role(Role::MenuItem)
        .aria_label(label)
        .focusable()
        .tab_stop(true)
        .flex_none()
        .h(theme::ROW)
        .mx(px(4.))
        .px(px(10.))
        .rounded(px(5.))
        .flex()
        .items_center()
        .gap(px(10.))
        .hover(|style| style.bg(theme::hover()))
        .active(|style| style.bg(theme::pressed()))
        .focus_visible(|style| style.bg(theme::hover()))
        .on_click(on_click)
}

/// Leads to another page and shows the current value.
pub fn link_row(
    glyph: &'static str,
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let label = label.into();
    row(label.clone(), on_click)
        .child(icon(glyph, 16.))
        .child(div().flex_none().child(label))
        .child(div().flex_1().min_w_0().truncate().text_right().text_color(theme::muted()).child(value.into()))
        .child(icon(icons::FORWARD, 10.).text_color(theme::muted()))
}

/// One of several choices; the current one has a check mark. `detail` is a quiet addition at the right.
pub fn choice_row(
    label: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let label = label.into();
    row(label.clone(), on_click)
        .role(Role::MenuItemRadio)
        .aria_toggled(Toggled::from(selected))
        .child(icon(if selected { icons::CHECK } else { "" }, 14.))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .child(div().flex_none().text_color(theme::muted()).child(detail.into()))
}

pub fn toggle_row(
    glyph: &'static str,
    label: impl Into<SharedString>,
    on: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let label = label.into();
    let accent = theme::accent(cx);
    row(label.clone(), on_click)
        .role(Role::MenuItemCheckBox)
        .aria_toggled(Toggled::from(on))
        .child(icon(glyph, 16.))
        .child(div().flex_1().min_w_0().truncate().child(label.clone()))
        .child(
            div()
                .flex_none()
                .relative()
                .w(px(34.))
                .h(px(18.))
                .rounded_full()
                .border_1()
                .map(
                    |track| if on { track.bg(accent).border_color(accent) } else { track.border_color(theme::muted()) },
                )
                .with_spring(
                    SharedString::from(format!("{label}-knob")),
                    SpringAnimation::new(theme::SPRING).to(on),
                    move |track, on| {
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
                    },
                ),
        )
}

/// A slider below its label and current value.
pub fn slider_row(
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    mut slider: Slider,
) -> impl IntoElement {
    slider.keyboard = true;
    div()
        .flex_none()
        .px(px(14.))
        .pt(px(4.))
        .pb(px(8.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .justify_between()
                .child(label.into())
                .child(div().text_color(theme::muted()).child(value.into())),
        )
        .child(slider)
}

/// Does something at once.
pub fn action_row(
    glyph: &'static str,
    label: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let label = label.into();
    row(label.clone(), on_click).child(icon(glyph, 16.)).child(div().flex_1().min_w_0().truncate().child(label))
}

/// Quiet text, for example why a page is empty.
pub fn note_row(text: impl Into<SharedString>) -> impl IntoElement {
    div().flex_none().px(px(14.)).py(px(8.)).text_color(theme::muted()).child(text.into())
}

/// The row at the top of a page that leads back.
pub fn back_row(
    title: SharedString,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    row(title.clone(), on_click)
        .child(icon(icons::BACK, 12.))
        .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(white()).child(title))
}
