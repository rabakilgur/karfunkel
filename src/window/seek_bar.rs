//! The seek bar, the card with the thumbnail above it, and the strip of frames that a drag upwards opens.

use std::{sync::Arc, time::Duration};

use gpui::{
    Anchor, App, Bounds, Context, Div, Entity, FontWeight, Hsla, MouseMoveEvent, Pixels, Render, RenderImage, Role,
    Window, anchored, canvas, div, fill, img, point, prelude::*, px, size,
};
use karfunkel_core::thumbnails::{Thumbnail, Thumbnailer};

use super::{controls::time_text, pulse::Pulse, strip::Strip};
use crate::{
    icons,
    language::tr,
    player::{
        Player,
        state::{State, TrackKind},
    },
    theme,
    widgets::{Drag, Fade, drag_area, icon_button, panel, pointer_inside},
};

/// The largest thumbnail, in logical pixels.
const THUMBNAIL: (f32, f32) = (176., 132.);
const THUMB: f32 = 13.;
const GAP: f32 = 2.;
/// How fast the thumb grows.
const GROW: Duration = Duration::from_millis(80);
/// How far above the bar a drag opens the strip, and how close to it the drag closes the strip again.
const PULL: Pixels = px(40.);
const LET_GO: Pixels = px(12.);
/// How far the pointer may move during a click on the strip.
const SLACK: f32 = 4.;

pub struct SeekBar {
    player: Player,
    pulse: Entity<Pulse>,
    /// Where the pointer is, from 0 to 1.
    hover: Option<f32>,
    /// The time under the thumb while it is dragged.
    dragged: Option<f64>,
    /// Where the pointer was last in a drag that moves in small steps, and how far it has come.
    pulled: Option<(Pixels, f32)>,
    /// The position before the drag.
    before: f64,
    strip: Option<Strip>,
    grow: Fade,
    /// The card stays at the last position while it fades out.
    card: Fade,
    card_at: f32,
    /// Made with the first hover, when libmpv is certainly loaded.
    thumbnailer: Option<Thumbnailer>,
    thumbnails: async_channel::Sender<Thumbnail>,
    path: Option<String>,
    image: Option<Arc<RenderImage>>,
}

impl SeekBar {
    pub fn new(player: Player, pulse: Entity<Pulse>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (thumbnails, received) = async_channel::unbounded();
        cx.spawn_in(window, async move |bar, cx| {
            while let Ok(thumbnail) = received.recv().await {
                if bar.update_in(cx, |bar, window, cx| bar.show(thumbnail, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.observe_in(player.entity(), window, |bar, state, window, cx| {
            let path = &state.read(cx).path;
            if *path != bar.path {
                bar.path = path.clone();
                if let Some(thumbnailer) = &bar.thumbnailer {
                    thumbnailer.set_file(bar.path.as_deref());
                }
                // A drag ends with its file, or it would run on through the whole folder.
                bar.dragged = None;
                if let Some(mut strip) = bar.strip.take() {
                    if strip.is_open() && strip.resume {
                        bar.player.set_paused(false, cx);
                    }
                    Self::drop_images(strip.take_frames(), window);
                }
                bar.hover = None;
                bar.card = Fade::new(0.);
                bar.replace_image(None, window);
                cx.notify();
            }
        })
        .detach();
        cx.observe(&pulse, |bar, pulse, cx| {
            if pulse.read(cx).playing() && bar.strip().is_some() {
                // If the pointer is still held, it has nothing to move any more.
                bar.dragged = None;
                bar.close_strip(false, cx);
            }
        })
        .detach();
        Self {
            player,
            pulse,
            hover: None,
            dragged: None,
            pulled: None,
            before: 0.,
            strip: None,
            grow: Fade::new(0.),
            card: Fade::new(0.),
            card_at: 0.,
            thumbnailer: None,
            thumbnails,
            path: None,
            image: None,
        }
    }

    pub fn dragging(&self) -> bool {
        self.dragged.is_some()
    }

    /// The open strip.
    fn strip(&self) -> Option<&Strip> {
        self.strip.as_ref().filter(|strip| strip.is_open())
    }

    /// How finely the open strip shows the position.
    pub fn strip_scale(&self) -> Option<f64> {
        self.strip().map(Strip::seconds_per_pixel)
    }

    /// Whether the card with the time and the picture at the pointer is there.
    pub fn shows_card(&self) -> bool {
        self.hover.is_some() && self.strip().is_none()
    }

    fn show(&mut self, thumbnail: Thumbnail, window: &mut Window, cx: &mut Context<Self>) {
        let request = thumbnail.request;
        let wanted = if request.strip { self.strip().is_some() } else { self.hover.is_some() };
        // Late frames, perhaps of the last file, are of no use any more.
        if !wanted {
            return;
        }
        let pixels = image::RgbaImage::from_raw(thumbnail.width, thumbnail.height, thumbnail.pixels);
        let image = pixels.map(|pixels| Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])));
        if !request.strip {
            self.replace_image(image, window);
        } else if let (Some(strip), Some(image)) = (&mut self.strip, image) {
            let old = strip.add(request.time, request.exact, image);
            Self::drop_images(old, window);
        }
        cx.notify();
    }

    fn replace_image(&mut self, image: Option<Arc<RenderImage>>, window: &mut Window) {
        Self::drop_images(std::mem::replace(&mut self.image, image), window);
    }

    /// GPUI keeps every image on the graphics card until it is dropped by hand.
    fn drop_images(images: impl IntoIterator<Item = Arc<RenderImage>>, window: &mut Window) {
        for image in images {
            if let Err(error) = window.drop_image(image) {
                log::warn!("thumbnail: {error:#}");
            }
        }
    }

    fn hover_at(&mut self, position: f32, window: &Window, cx: &mut Context<Self>) {
        if self.hover == Some(position) {
            return;
        }
        self.hover = Some(position);
        cx.notify();
        // The strip takes the place of the card.
        if self.strip().is_some() {
            return;
        }
        self.card_at = position;
        if let (Some(duration), Some(thumbnailer)) = (self.player.state(cx).length(), self.thumbnailer(window, cx)) {
            thumbnailer.request(f64::from(position) * duration);
        }
    }

    /// Makes the frames, if the file has any.
    fn thumbnailer(&mut self, window: &Window, cx: &App) -> Option<&Thumbnailer> {
        self.player.state(cx).track(TrackKind::Video).filter(|track| !track.still)?;
        Some(self.thumbnailer.get_or_insert_with(|| {
            let pixels = |length: f32| (length * window.scale_factor()).round() as u32;
            let sender = self.thumbnails.clone();
            let thumbnailer = Thumbnailer::new(pixels(THUMBNAIL.0), pixels(THUMBNAIL.1), move |thumbnail| {
                let _ = sender.try_send(thumbnail);
            });
            thumbnailer.set_file(self.path.as_deref());
            thumbnailer
        }))
    }

    fn pointer_on_bar(window: &Window) -> bool {
        let bottom = window.viewport_size().height - theme::CONTROL_ROW;
        pointer_inside(window) && (bottom - theme::SEEK_BAR..bottom).contains(&window.mouse_position().y)
    }

    fn drag(&mut self, position: f32, phase: Drag, window: &mut Window, cx: &mut Context<Self>) {
        let Some(duration) = self.player.state(cx).length() else {
            return;
        };
        if phase != Drag::Start && self.dragged.is_none() {
            return;
        }
        let pointer = window.mouse_position();
        let above = window.viewport_size().height - theme::CONTROL_ROW - theme::SEEK_BAR - pointer.y;
        if phase == Drag::Start {
            self.pulled = None;
            self.before = self.player.time();
        } else if self.pulled.is_none() && above > PULL {
            self.pulled = Some((pointer.x, 0.));
            self.open_strip(duration, cx);
        } else if self.pulled.is_some() && above < LET_GO {
            self.pulled = None;
            self.close_strip(true, cx);
        }
        let time = match (self.pulled, self.dragged) {
            (Some(_), Some(from)) => from + self.pull(pointer.x),
            _ => f64::from(position) * duration,
        };
        self.go_to(time.clamp(0., duration), phase == Drag::End, cx);
        if self.pulled.is_some() {
            self.hover = None;
        } else {
            self.hover_at(position, window, cx);
        }
    }

    /// Shows a time, and stays there once the pointer is `released`.
    fn go_to(&mut self, time: f64, released: bool, cx: &mut Context<Self>) {
        if self.dragged != Some(time) || released {
            self.player.seek(time, released || self.pulled.is_some());
        }
        self.dragged = (!released).then_some(time);
        if released {
            // Until mpv has got there, the thumb would jump back to the old position.
            self.player.entity().update(cx, |state, cx| {
                state.time = time;
                cx.notify();
            });
        }
        cx.notify();
    }

    /// Notes where the pointer is and returns how many seconds it has moved to the right on the strip.
    fn pull(&mut self, x: Pixels) -> f64 {
        let (last, way) = self.pulled.unwrap_or((x, 0.));
        let moved = f32::from(x - last);
        self.pulled = Some((x, way + moved.abs()));
        f64::from(moved) * self.strip.as_ref().map_or(0., Strip::seconds_per_pixel)
    }

    /// Playback has to wait while the strip is open.
    fn open_strip(&mut self, duration: f64, cx: &mut Context<Self>) {
        if self.strip().is_some() {
            return;
        }
        let state = self.player.state(cx);
        let (time, resume) = (self.dragged.unwrap_or(state.time), !state.paused);
        // One that is still fading out keeps its frames.
        let old = self.strip.take();
        self.strip = Some(Strip::new(duration, time, self.before, resume).with_frames_of(old));
        self.pulse.update(cx, |pulse, _| pulse.quiet = true);
        self.player.set_paused(true, cx);
        // So far, the drag has only gone to keyframes.
        self.player.seek(time, true);
        cx.notify();
    }

    /// `resume` lets playback go on if it did before.
    fn close_strip(&mut self, resume: bool, cx: &mut Context<Self>) {
        let Some(strip) = self.strip.as_mut().filter(|strip| strip.is_open()) else {
            return;
        };
        strip.close();
        let resume = resume && strip.resume;
        self.pulse.update(cx, |pulse, _| pulse.quiet = resume);
        if resume {
            self.player.set_paused(false, cx);
        }
        if let Some(thumbnailer) = &self.thumbnailer {
            thumbnailer.request_strip([]);
        }
        cx.notify();
    }

    /// Goes back to where everything was before the strip was opened. `false` if it is not open.
    pub fn cancel(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(before) = self.strip().map(|strip| strip.before) else {
            return false;
        };
        self.go_to(before, true, cx);
        self.close_strip(true, cx);
        true
    }

    /// The frames follow the pointer, so time runs against it. A click goes to the time under the pointer.
    fn drag_strip(&mut self, phase: Drag, window: &mut Window, cx: &mut Context<Self>) {
        let x = window.mouse_position().x;
        let Some(strip) = self.strip.as_mut().filter(|strip| strip.is_open()) else {
            return;
        };
        if phase == Drag::Start {
            strip.slide(false);
            self.dragged = Some(strip.time());
            self.pulled = Some((x, 0.));
            return;
        }
        let Some(mut time) = self.dragged else {
            return;
        };
        time -= self.pull(x);
        let clicked = phase == Drag::End && self.pulled.is_some_and(|(_, way)| way < SLACK);
        if let (true, Some(strip)) = (clicked, &mut self.strip) {
            let distance = f32::from(x - window.viewport_size().width / 2.);
            time = strip.time() + f64::from(distance) * strip.seconds_per_pixel();
            strip.slide(true);
        }
        let duration = self.player.state(cx).length().unwrap_or(0.);
        self.go_to(time.clamp(0., duration), phase == Drag::End, cx);
    }

    /// The card that follows the pointer.
    fn card(&self, opacity: f32, duration: f64, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let state = self.player.state(cx);
        let time = f64::from(self.card_at) * duration;
        let chapter = state.chapter_at(time).and_then(|chapter| chapter.title.clone());
        // All widths are known, so that the card can stop at the window's edges.
        let mut width = if chapter.is_some() { THUMBNAIL.0 } else { 56. };
        let image = self.image.as_ref().map(|image| {
            let size = image.size(0).map(|pixels| pixels.0 as f32 / window.scale_factor());
            width = width.max(size.width);
            img(image.clone()).w(px(size.width)).h(px(size.height)).rounded(px(5.))
        });
        // With the border.
        let width = px(width + 2.);
        let bar = window.viewport_size();
        let left = theme::MARGIN + (bar.width - theme::MARGIN * 2.) * self.card_at - width / 2.;
        let left = left.min(bar.width - width - px(8.)).max(px(8.));
        let y = bar.height - theme::CONTROL_ROW - theme::SEEK_BAR - px(4.);
        anchored().anchor(Anchor::BottomLeft).position(point(left, y)).child(
            panel(6., opacity, state.shows_video())
                .w(width)
                .flex()
                .flex_col()
                .items_center()
                .text_size(px(12.))
                .line_height(px(16.))
                .children(image)
                .child(
                    div()
                        .max_w_full()
                        .px(px(8.))
                        .py(px(4.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(time_text(time)))
                        .children(
                            chapter
                                .map(|chapter| div().max_w_full().truncate().text_color(theme::muted()).child(chapter)),
                        ),
                ),
        )
    }
}

impl SeekBar {
    fn render_strip(
        &mut self,
        time: f64,
        over_video: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let mut unused = Vec::new();
        let there = self.strip.as_mut()?.update(time, window, cx, &mut unused);
        Self::drop_images(unused, window);
        if !there {
            self.strip = None;
        }
        let missing = self.strip.as_mut()?.missing(window);
        if let (Some(missing), Some(thumbnailer)) = (missing, self.thumbnailer(window, cx)) {
            thumbnailer.request_strip(missing);
        }
        let this = cx.entity().downgrade();
        let area = drag_area("strip", 0., window, cx, move |_, phase, window, cx| {
            let _ = this.update(cx, |bar, cx| bar.drag_strip(phase, window, cx));
        });
        let cancel = icon_button("cancel", icons::CLOSE, tr("Cancel"), window)
            .absolute()
            .top(px(8.))
            .right(px(8.))
            .occlude()
            .bg(theme::solid_panel())
            .on_click(cx.listener(|bar, _, _, cx| {
                bar.cancel(cx);
            }));
        let children = [area.into_any_element(), cancel.into_any_element()];
        Some(self.strip.as_mut()?.render(over_video, children, window, cx))
    }
}

/// What the bar shows, all from 0 to 1.
struct Positions {
    played: f32,
    buffered: f32,
    hovered: f32,
    /// Where chapters begin, without the first.
    chapters: Vec<f32>,
}

impl Positions {
    fn new(state: &State, time: f64, hover: Option<f32>) -> Self {
        let duration = state.length().unwrap_or(f64::INFINITY);
        let position = |time: f64| (time / duration).clamp(0., 1.) as f32;
        Self {
            played: position(time),
            buffered: state.buffered.filter(|_| state.network).map_or(0., position),
            hovered: hover.unwrap_or(0.),
            chapters: state
                .chapters
                .iter()
                .map(|chapter| position(chapter.time))
                .filter(|x| *x > 0. && *x < 1.)
                .collect(),
        }
    }

    /// The bar's pieces between the chapter gaps, as left and right edges from 0 to `width`.
    fn segments(&self, width: f32) -> Vec<(f32, f32)> {
        let mut segments = Vec::with_capacity(self.chapters.len() + 1);
        let mut left = 0.;
        for chapter in self.chapters.iter().map(|chapter| chapter * width) {
            // Chapters closer than a few pixels would leave nothing but gaps.
            if chapter - left > GAP * 2. && width - chapter > GAP * 2. {
                segments.push((left, chapter - GAP / 2.));
                left = chapter + GAP / 2.;
            }
        }
        segments.push((left, width));
        segments
    }

    fn paint(&self, bounds: Bounds<Pixels>, active: bool, thumb: f32, accent: Hsla, window: &mut Window) {
        // In one step, as boxes only grow by whole pixels: first at one edge, then at the other.
        let height = px(if active { 5. } else { 3. });
        let width = f32::from(bounds.size.width);
        let top = bounds.center().y - height / 2.;
        let layers = [
            (1., theme::track()),
            (self.buffered, theme::track()),
            (self.hovered, theme::track()),
            (self.played, accent.into()),
        ];
        for (left, right) in self.segments(width) {
            for (until, color) in layers {
                let right = right.min(until * width);
                if right > left {
                    let origin = point(bounds.left() + px(left), top);
                    window.paint_quad(
                        fill(Bounds::new(origin, size(px(right - left), height)), color).corner_radii(px(1.5)),
                    );
                }
            }
        }
        if thumb > 0. {
            let diameter = px(THUMB * thumb);
            let center = point(bounds.left() + px(self.played * width), bounds.center().y);
            window.paint_quad(
                fill(Bounds::centered_at(center, size(diameter, diameter)), accent).corner_radii(diameter / 2.),
            );
        }
    }
}

impl Render for SeekBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.player.state(cx);
        let (duration, seekable) = (state.length(), state.seekable && state.length().is_some());
        if !seekable {
            self.dragged = None;
        }
        // Not every way to leave the bar has an event.
        if self.hover.is_some() && self.dragged.is_none() && !Self::pointer_on_bar(window) {
            self.hover = None;
        }
        let shows_card = self.shows_card();
        self.card.animate_to(if shows_card { 1. } else { 0. }, theme::FADE_IN);
        let card = self.card.value(window, cx);
        if card == 0. && !shows_card {
            self.replace_image(None, window);
        }
        let state = self.player.state(cx);
        // The last frame starts a little before the end.
        let end = state.length().filter(|_| state.ended);
        let time = self.dragged.or(end).unwrap_or(state.time);
        let positions = Positions::new(state, time, self.hover);
        let over_video = state.shows_video();
        let accent = theme::accent(cx);
        let active = self.hover.is_some() || self.dragged.is_some();
        self.grow.animate_to(if active && seekable { 1. } else { 0. }, GROW);
        let thumb = self.grow.value(window, cx);

        let bar =
            canvas(|_, _, _| {}, move |bounds, (), window, _| positions.paint(bounds, active, thumb, accent, window));
        let this = cx.entity().downgrade();
        let area = drag_area("seek", theme::MARGIN.into(), window, cx, move |position, phase, window, cx| {
            let _ = this.update(cx, |bar, cx| bar.drag(position.x, phase, window, cx));
        });
        let strip = self.render_strip(time, over_video, window, cx);
        let card = duration.filter(|_| card > 0.).map(|duration| self.card(card, duration, window, cx));
        div()
            .id("seek-bar")
            .role(Role::Slider)
            .aria_label(tr("Position"))
            .aria_numeric_value(time)
            .aria_max_numeric_value(duration.unwrap_or(0.))
            .h(theme::SEEK_BAR)
            // The space beside the bar belongs to its ends, where a pointer pushed to the edge of the screen comes to rest.
            .px(theme::MARGIN)
            .relative()
            .child(bar.size_full())
            .when(seekable, |element| {
                element
                    .on_mouse_move(cx.listener(|bar, event: &MouseMoveEvent, window, cx| {
                        let width = window.viewport_size().width - theme::MARGIN * 2.;
                        bar.hover_at(((event.position.x - theme::MARGIN) / width).clamp(0., 1.), window, cx);
                    }))
                    .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
                    .child(area)
            })
            .children(card)
            .children(strip)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chapters_divide_the_bar() {
        let segments = |chapters: &[f32]| {
            Positions { played: 0., buffered: 0., hovered: 0., chapters: chapters.to_vec() }.segments(100.)
        };
        assert_eq!(segments(&[]), [(0., 100.)]);
        assert_eq!(segments(&[0.25, 0.5]), [(0., 24.), (26., 49.), (51., 100.)]);
        // Too close to each other or to an edge.
        assert_eq!(segments(&[0.01, 0.5, 0.51, 0.99]), [(0., 49.), (51., 100.)]);
    }
}
