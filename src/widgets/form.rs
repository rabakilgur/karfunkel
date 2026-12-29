//! Buttons and progress, for sheets and for work in the background.

use gpui::{App, Div, PathBuilder, Role, SharedString, Stateful, canvas, div, point, prelude::*, px, relative};

use crate::theme;

/// A push button. A sheet has at most one `primary` one, which does what the sheet is for.
pub fn push_button(label: impl Into<SharedString>, primary: bool, cx: &App) -> Stateful<Div> {
    let label = label.into();
    let (ground, hover, pressed) = if primary {
        let accent = theme::accent(cx);
        (accent, accent.opacity(0.9), accent.opacity(0.8))
    } else {
        (theme::pressed().into(), theme::hover().into(), theme::pressed().into())
    };
    div()
        .id(label.clone())
        .role(Role::Button)
        .aria_label(label.clone())
        .focusable()
        .tab_stop(true)
        .flex_none()
        .h(px(32.))
        .px(px(16.))
        .rounded(px(5.))
        .flex()
        .items_center()
        .border_1()
        .border_color(theme::border())
        .bg(ground)
        .when(primary, |button| button.text_color(theme::ground()))
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .focus_visible(|style| style.border_color(theme::text()))
        .child(label)
}

/// What the gear button shows about work in the background: a ring for its progress from 0 to 1, and a dot.
pub fn badge(progress: Option<f32>, dot: bool, cx: &App) -> impl IntoElement {
    const RING: f32 = 28.;
    const STROKE: f32 = 2.;
    let accent = theme::accent(cx);
    let edge = (theme::BUTTON - px(RING)) / 2.;
    div()
        .absolute()
        .inset_0()
        .children(progress.map(|progress| {
            let arc = canvas(
                |_, _, _| {},
                move |bounds, (), window, _| {
                    // A little can be seen from the start. A full circle would end where it begins, and vanish.
                    let turn = progress.clamp(0.03, 0.999);
                    let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
                    let (center, radius) = (bounds.center(), px((RING - STROKE) / 2.));
                    let mut arc = PathBuilder::stroke(px(STROKE));
                    arc.move_to(center - point(px(0.), radius));
                    let end = center + point(radius * sin, -radius * cos);
                    arc.arc_to(point(radius, radius), px(0.), turn > 0.5, true, end);
                    if let Ok(arc) = arc.build() {
                        window.paint_path(arc, accent);
                    }
                },
            );
            div()
                .absolute()
                .inset(edge)
                .rounded_full()
                .border(px(STROKE))
                .border_color(theme::track())
                .child(arc.absolute().inset(px(-STROKE)))
        }))
        .when(dot, |badge| {
            // Beside the ring, not on it.
            let corner = px(if progress.is_some() { 1. } else { 5. });
            badge.child(div().absolute().top(corner).right(corner).size(px(7.)).rounded_full().bg(accent))
        })
}

/// `fraction` runs from 0 to 1.
pub fn progress_bar(fraction: f32, cx: &App) -> impl IntoElement {
    div()
        .id("progress")
        .role(Role::ProgressIndicator)
        .aria_numeric_value(f64::from(fraction))
        .aria_min_numeric_value(0.)
        .aria_max_numeric_value(1.)
        .w_full()
        .h(px(4.))
        .rounded_full()
        .bg(theme::hover())
        .child(div().h_full().w(relative(fraction)).rounded_full().bg(theme::accent(cx)))
}
