//! The rows a popover page is made of. The label doubles as the element's id, so it has to be unique on its page.
//!
//! Whatever is a setting takes a `tip`: one or two sentences for the tooltip, which say what it does and when one wants it.

use gpui::{
    App, ClickEvent, Div, ElementId, FontWeight, Role, SharedString, Stateful, Toggled, Window, div, prelude::*, px,
    white,
};

use super::{Slider, controls::stepper, explained, icon, switch};
use crate::{
    icons,
    language::{Text, tr},
    theme,
};

fn row(label: SharedString, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    row_with_id(label.clone(), label, on_click)
}

fn row_with_id(
    id: impl Into<ElementId>,
    label: SharedString,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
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

fn check(selected: bool) -> Div {
    icon(if selected { icons::CHECK } else { "" }, 14.).w(px(16.))
}

/// Leads to another page and shows the current value.
pub fn link_row(
    glyph: &'static str,
    label: impl Into<SharedString>,
    tip: Text,
    value: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    marked_link_row(glyph, label, tip, "", value, on_click)
}

/// A `link_row` with a small glyph before its value, or none if `mark` is empty.
pub fn marked_link_row(
    glyph: &'static str,
    label: impl Into<SharedString>,
    tip: Text,
    mark: &'static str,
    value: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let label = label.into();
    explained(row(label.clone(), on_click), tip)
        .child(icon(glyph, 16.))
        .child(div().flex_none().child(label))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(5.))
                .text_color(theme::muted())
                .when(!mark.is_empty(), |end| end.child(icon(mark, 12.)))
                .child(div().min_w_0().truncate().child(value.into())),
        )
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
        .child(check(selected))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .child(div().flex_none().text_color(theme::muted()).child(detail.into()))
}

/// A choice with a quiet second line that explains it. For labels that may not be unique, it has an id of its own.
pub fn hint_choice_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (label, hint) = (label.into(), hint.into());
    row_with_id(id, label.clone(), on_click)
        .role(Role::MenuItemRadio)
        .aria_toggled(Toggled::from(selected))
        .when(!hint.is_empty(), |row| row.h(theme::TALL_ROW))
        .child(check(selected))
        .child(div().flex_1().min_w_0().child(div().truncate().child(label)).when(!hint.is_empty(), |text| {
            text.child(div().truncate().text_size(px(12.)).line_height(px(16.)).text_color(theme::muted()).child(hint))
        }))
}

pub fn toggle_row(
    glyph: &'static str,
    label: impl Into<SharedString>,
    tip: Text,
    on: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let label = label.into();
    explained(row(label.clone(), on_click), tip)
        .role(Role::MenuItemCheckBox)
        .aria_toggled(Toggled::from(on))
        .child(icon(glyph, 16.))
        .child(div().flex_1().min_w_0().truncate().child(label.clone()))
        .child(switch(SharedString::from(format!("{label}-knob")), on, cx))
}

/// A slider below its label and current value.
pub fn slider_row(
    label: impl Into<SharedString>,
    tip: Text,
    value: impl Into<SharedString>,
    slider: Slider,
) -> impl IntoElement {
    let label = label.into();
    explained(div().id(label.clone()), tip)
        .flex_none()
        .px(px(14.))
        .pt(px(4.))
        .pb(px(8.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(div().flex().justify_between().child(label).child(div().text_color(theme::muted()).child(value.into())))
        .child(slider.with_keyboard())
}

/// A `slider_row` for pages whose other rows have icons.
pub fn icon_slider_row(
    glyph: &'static str,
    label: impl Into<SharedString>,
    tip: Text,
    value: impl Into<SharedString>,
    slider: Slider,
) -> impl IntoElement {
    div()
        .flex_none()
        .pl(px(14.))
        .flex()
        .child(icon(glyph, 16.).mt(px(6.)))
        .child(div().flex_1().ml(px(-4.)).child(slider_row(label, tip, value, slider)))
}

/// Changes its value in steps. `on_step` gets -1 or 1, or `None` to start over.
pub fn stepper_row(
    glyph: &'static str,
    label: Text,
    tip: Text,
    value: impl Into<SharedString>,
    changed: bool,
    on_step: impl Fn(Option<f64>, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    explained(div().id(label), tip)
        .flex_none()
        .h(theme::ROW)
        .pl(px(14.))
        .pr(px(9.))
        .flex()
        .items_center()
        .gap(px(10.))
        .child(icon(glyph, 16.))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .child(stepper(label, value, changed, on_step))
}

/// Does something at once.
pub fn action_row(
    glyph: &'static str,
    label: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    value_row(glyph, label, tr(""), "", on_click)
}

/// Does something at once and shows what that led to.
pub fn value_row(
    glyph: &'static str,
    label: impl Into<SharedString>,
    tip: Text,
    value: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let label = label.into();
    explained(row(label.clone(), on_click), tip)
        .child(icon(glyph, 16.))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .child(div().flex_none().text_color(theme::muted()).child(value.into()))
}

/// A thin line between groups of rows.
pub fn separator() -> Div {
    div().flex_none().h(px(1.)).my(px(4.)).bg(theme::border())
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
        .child(icon(icons::BACK, 12.).w(px(16.)))
        .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(white()).child(title))
}
