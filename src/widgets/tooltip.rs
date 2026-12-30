//! Explains a setting while the pointer rests on it.

use gpui::{
    Anchor, Animation, AnimationExt as _, Bounds, Context, Div, Global, Pixels, Point, Render, Stateful, Window,
    anchored, canvas, div, point, prelude::*, px,
};

use super::{panel, pointer_inside};
use crate::{language::Text, theme};

/// What tooltips have to know about the pointer. The window keeps the button up to date.
#[derive(Default)]
pub struct Pointer {
    /// Whether the left button is down.
    pub held: bool,
    /// Where it went down last, until it leaves the element. Whoever has clicked a row knows what it does.
    pub pressed: Option<Point<Pixels>>,
    /// The element with a tooltip below the pointer. It may still move, for example while its page opens.
    element: Bounds<Pixels>,
}

impl Global for Pointer {}

impl Pointer {
    pub fn moved(&mut self, position: Point<Pixels>) {
        if !self.element.contains(&position) {
            self.pressed = None;
        }
    }
}

/// Adds a tooltip below the element, or above it where there is no room. It comes after half a second and goes when the pointer leaves or clicks. An empty text adds none.
pub fn explained(element: Stateful<Div>, text: Text) -> Stateful<Div> {
    if text.is_empty() {
        return element;
    }
    let place = canvas(
        |bounds, window, cx| {
            if bounds.intersect(&window.content_mask().bounds).contains(&window.mouse_position()) {
                cx.default_global::<Pointer>().element = bounds;
            }
        },
        |_, (), _, _| {},
    );
    element
        .aria_description(text)
        .child(place.absolute().inset_0())
        .tooltip(move |_, cx| cx.new(|_| Tooltip { text, unwanted: false }).into())
}

struct Tooltip {
    text: Text,
    /// Whether the pointer has clicked here. It then has to leave and come back first.
    unwanted: bool,
}

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pointer = cx.default_global::<Pointer>();
        let element = pointer.element;
        self.unwanted |= pointer.held || pointer.pressed.is_some_and(|pressed| element.contains(&pressed));
        // GPUI doesn't notice when the pointer leaves the window.
        let shown = !self.unwanted && pointer_inside(window);
        // It hangs over the window, not inside of it, so it inherits no text style. What is below it isn't blurred, so it has to be solid.
        div().font_family(theme::FONT).text_size(px(12.)).line_height(px(16.)).text_color(theme::text()).when(
            shown,
            |tooltip| {
                tooltip.child(
                    anchored()
                        .attach(element, Anchor::BottomLeft)
                        .anchor(Anchor::TopLeft)
                        .offset(point(px(0.), px(4.)))
                        .snap_to_window_with_margin(px(8.))
                        .child(
                            panel(6., 1., false)
                                .max_w(theme::POPOVER_WIDTH - px(8.))
                                .px(px(10.))
                                .py(px(7.))
                                .child(self.text)
                                .with_animation("tooltip", Animation::new(theme::FADE_IN), |panel, progress| {
                                    panel.opacity(progress)
                                }),
                        ),
                )
            },
        )
    }
}
