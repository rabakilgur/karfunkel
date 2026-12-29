use gpui::{ScrollHandle, canvas, fill, point, prelude::*, px, size};

use crate::theme;

/// Shows how far its scrolling sibling is scrolled, and nothing if everything fits. The parent has to be `relative`.
// shortcut: it can't be dragged; make it a slider once somebody misses that.
pub fn scroll_bar(scroll: &ScrollHandle) -> impl IntoElement {
    let scroll = scroll.clone();
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let hidden = scroll.max_offset().y;
            if hidden < px(1.) {
                return;
            }
            let visible = bounds.size.height;
            let length = (visible * (visible / (visible + hidden))).max(px(24.)).min(visible);
            let top = bounds.top() + (visible - length) * (-scroll.offset().y / hidden).clamp(0., 1.);
            let thumb = gpui::Bounds::new(point(bounds.left(), top), size(bounds.size.width, length));
            window.paint_quad(fill(thumb, theme::track()).corner_radii(bounds.size.width / 2.));
        },
    )
    .absolute()
    .top(px(4.))
    .bottom(px(4.))
    .right(px(2.))
    .w(px(3.))
}
