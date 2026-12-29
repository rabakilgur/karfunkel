use std::rc::Rc;

use gpui::{
    AnimationExt as _, App, Bounds, DispatchPhase, ElementId, HitboxBehavior, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, SharedString, SpringAnimation, Window, canvas,
    div, point, prelude::*, px, relative, white,
};

use crate::theme;

type OnDrag = dyn Fn(Point<f32>, Drag, &mut Window, &mut App);
type OnChange = dyn Fn(f64, &mut Window, &mut App);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    Start,
    Move,
    End,
}

/// An invisible layer over its parent that turns presses and drags into a position from 0 to 1 on both axes, also while the pointer is beyond the edges.
///
/// Positions 0 and 1 lie `inset` within the edges. A press without a movement is a drag as well.
pub fn drag_area(
    id: impl Into<ElementId>,
    inset: f32,
    window: &mut Window,
    cx: &mut App,
    on_drag: impl Fn(Point<f32>, Drag, &mut Window, &mut App) + 'static,
) -> gpui::Canvas<gpui::Hitbox> {
    let dragging = window.use_keyed_state(id, cx, |_, _| false);
    let on_drag: Rc<OnDrag> = Rc::new(on_drag);
    let position = move |pointer: Point<Pixels>, bounds: Bounds<Pixels>| {
        let track = bounds.inset(px(inset));
        let place = pointer - track.origin;
        point((place.x / track.size.width).clamp(0., 1.), (place.y / track.size.height).clamp(0., 1.))
    };
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            window.on_mouse_event({
                let (dragging, on_drag) = (dragging.clone(), on_drag.clone());
                move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left && hitbox.is_hovered(window)
                    {
                        dragging.update(cx, |dragging, cx| {
                            *dragging = true;
                            cx.notify();
                        });
                        on_drag(position(event.position, bounds), Drag::Start, window, cx);
                        cx.stop_propagation();
                    }
                }
            });
            window.on_mouse_event({
                let (dragging, on_drag) = (dragging.clone(), on_drag.clone());
                move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && *dragging.read(cx) {
                        on_drag(position(event.position, bounds), Drag::Move, window, cx);
                    }
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                // In the capture phase, so that nothing else can swallow the release.
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left && *dragging.read(cx) {
                    dragging.update(cx, |dragging, cx| {
                        *dragging = false;
                        cx.notify();
                    });
                    on_drag(position(event.position, bounds), Drag::End, window, cx);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

/// A horizontal slider that fills its parent's width.
#[derive(IntoElement)]
pub struct Slider {
    id: SharedString,
    range: (f64, f64),
    value: f64,
    step: f64,
    /// Whether it takes the arrow keys once it is clicked. Outside of popovers and sheets they belong to mpv.
    keyboard: bool,
    on_change: Rc<OnChange>,
}

impl Slider {
    /// `on_change` gets values within `range`, rounded to multiples of `step`, for every movement.
    pub fn new(
        id: impl Into<SharedString>,
        range: (f64, f64),
        value: f64,
        step: f64,
        on_change: impl Fn(f64, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), range, value, step, keyboard: false, on_change: Rc::new(on_change) }
    }

    /// Takes the arrow keys once it is clicked.
    pub fn with_keyboard(mut self) -> Self {
        self.keyboard = true;
        self
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, range: (low, high), value, step, keyboard, on_change } = self;
        let place = |value: f64| ((value - low) / (high - low)).clamp(0., 1.) as f32;
        let (fraction, zero) = (place(value), place(0.));
        let snap = move |value: f64| ((value / step).round() * step).clamp(low, high);
        let hovered = window.use_keyed_state(SharedString::from(format!("{id}-hover")), cx, |_, _| false);
        let thumb = if *hovered.read(cx) { 14. } else { 12_f32 };
        let drag = {
            let on_change = on_change.clone();
            drag_area(SharedString::from(format!("{id}-drag")), 7., window, cx, move |position, _, window, cx| {
                on_change(snap(low + f64::from(position.x) * (high - low)), window, cx);
            })
        };
        div()
            .id(id.clone())
            .role(Role::Slider)
            .aria_label(id.clone())
            .aria_numeric_value(value)
            .aria_min_numeric_value(low)
            .aria_max_numeric_value(high)
            .rounded(px(4.))
            .when(keyboard, |slider| {
                slider.focusable().tab_stop(true).focus_visible(|style| style.bg(theme::hover())).on_key_down(
                    move |event: &KeyDownEvent, window, cx| {
                        let change = match &*event.keystroke.key {
                            "left" => -step,
                            "right" => step,
                            _ => return,
                        };
                        on_change(snap(value + change), window, cx);
                        cx.stop_propagation();
                    },
                )
            })
            .on_hover(move |hover, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *hover;
                    cx.notify();
                });
            })
            .relative()
            .w_full()
            .h(px(20.))
            .flex()
            .items_center()
            .child(
                div().w_full().h(px(3.)).rounded_full().bg(theme::border().alpha(0.22)).child(
                    div()
                        .h_full()
                        .ml(relative(fraction.min(zero)))
                        .w(relative((fraction - zero).abs()))
                        .rounded_full()
                        .bg(theme::accent(cx)),
                ),
            )
            .child(
                // The thumb's track is narrower than the slider by one thumb, so that it never sticks out.
                div().absolute().top_0().bottom_0().left(px(0.)).right(px(14.)).child(
                    div().absolute().top(px(10.)).left(relative(fraction)).with_spring(
                        SharedString::from(format!("{id}-thumb")),
                        SpringAnimation::new(theme::SPRING).to(thumb).with_epsilon(0.05),
                        |holder, size| {
                            holder.child(
                                div()
                                    .absolute()
                                    .top(px(-size / 2.))
                                    .left(px(7. - size / 2.))
                                    .size(px(size))
                                    .rounded_full()
                                    .bg(white()),
                            )
                        },
                    ),
                ),
            )
            .child(drag)
    }
}

/// An upright slider for one band of the equalizer, with its value above and its name below.
#[derive(IntoElement)]
pub struct GainSlider {
    label: &'static str,
    gain: f64,
    max: f64,
    on_change: Rc<OnChange>,
}

impl GainSlider {
    /// Goes from `-max` to `max` in whole decibels.
    pub fn new(
        label: &'static str,
        gain: f64,
        max: f64,
        on_change: impl Fn(f64, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { label, gain, max, on_change: Rc::new(on_change) }
    }
}

impl RenderOnce for GainSlider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { label, gain, max, on_change } = self;
        // The thumb's way is shorter than the slider by one thumb.
        const THUMB: f32 = 12.;
        let place = |gain: f64| ((max - gain) / (2. * max)).clamp(0., 1.) as f32;
        let (top, bottom) = (place(gain.max(0.)), place(gain.min(0.)));
        let small = || div().text_size(px(11.)).line_height(px(16.)).text_color(theme::muted());
        let drag = {
            let on_change = on_change.clone();
            drag_area(label, THUMB / 2., window, cx, move |position, _, window, cx| {
                on_change((max - f64::from(position.y) * 2. * max).round(), window, cx);
            })
        };
        let track = div().absolute().left_0().right_0().top(px(THUMB / 2.)).bottom(px(THUMB / 2.));
        let line = || div().absolute().left_1_2().ml(px(-1.5)).w(px(3.)).rounded_full();
        div()
            .id(SharedString::from(format!("{label} Hz")))
            .role(Role::Slider)
            .aria_label(format!("{label} Hz"))
            .aria_numeric_value(gain)
            .aria_min_numeric_value(-max)
            .aria_max_numeric_value(max)
            .focusable()
            .tab_stop(true)
            .focus_visible(|style| style.bg(theme::hover()))
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let change = match &*event.keystroke.key {
                    "left" => -1.,
                    "right" => 1.,
                    _ => return,
                };
                on_change((gain + change).clamp(-max, max), window, cx);
                cx.stop_propagation();
            })
            .flex_1()
            .rounded(px(4.))
            .flex()
            .flex_col()
            .items_center()
            .child(small().child(if gain > 0. { format!("+{gain}") } else { gain.to_string() }))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(120.))
                    .child(
                        track
                            .child(line().top_0().bottom_0().bg(theme::border().alpha(0.22)))
                            .child(line().top(relative(top)).bottom(relative(1. - bottom)).bg(theme::accent(cx)))
                            .child(
                                div()
                                    .absolute()
                                    .left_1_2()
                                    .top(relative(place(gain)))
                                    .ml(px(-THUMB / 2.))
                                    .mt(px(-THUMB / 2.))
                                    .size(px(THUMB))
                                    .rounded_full()
                                    .bg(white()),
                            ),
                    )
                    .child(drag),
            )
            .child(small().child(label))
    }
}
