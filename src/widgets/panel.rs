use gpui::{BoxShadow, Div, Global, canvas, div, point, prelude::*, px, rgba};

use crate::{theme, video_layer::BlurRegion};

/// The areas to blur, collected anew while a frame is painted. The window hands them to the video layer.
#[derive(Default)]
pub struct Blurs(pub Vec<BlurRegion>);

impl Global for Blurs {}

/// A floating surface that blurs the video behind it. `over_video` is false when there is none.
///
/// `opacity` is for fading: it goes for the blur as well, which GPUI knows nothing about.
pub fn panel(radius: f32, opacity: f32, over_video: bool) -> Div {
    let blur = canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let scale = window.scale_factor();
            cx.default_global::<Blurs>().0.push(BlurRegion {
                x: f32::from(bounds.origin.x) * scale,
                y: f32::from(bounds.origin.y) * scale,
                width: f32::from(bounds.size.width) * scale,
                height: f32::from(bounds.size.height) * scale,
                radius: radius * scale,
                opacity,
            });
        },
    );
    div()
        .rounded(px(radius))
        .opacity(opacity)
        .bg(if over_video { theme::panel() } else { theme::solid_panel() })
        .border_1()
        .border_color(theme::border())
        .shadow(vec![BoxShadow {
            color: rgba(0x00000059).into(),
            offset: point(px(0.), px(6.)),
            blur_radius: px(20.),
            spread_radius: px(0.),
            inset: false,
        }])
        .when(over_video, |panel| panel.child(blur.absolute().inset(px(-1.))))
}
