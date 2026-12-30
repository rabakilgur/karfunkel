//! The row of frames above the seek bar for finding an exact moment.

use std::{collections::HashMap, ops::Range, sync::Arc};

use gpui::{
    Div, FontWeight, ObjectFit, Pixels, RenderImage, SharedString, Window, black, div, img, prelude::*, px, white,
};

use super::controls::time_text;
use crate::{
    language::number,
    theme,
    widgets::{Fade, panel},
};

/// A frame, in logical pixels, and the distance from one to the next.
const FRAME: (f32, f32) = (142., 80.);
const PITCH: f32 = FRAME.0 + 2.;
/// How far the strip rises while it appears.
const RISE: f32 = 12.;
/// Between the seek bar and the strip.
const GAP: f32 = 2.;

/// What the strip takes from the picture above the seek bar.
pub const HEIGHT: Pixels = px(FRAME.1 + GAP);

/// How many seconds one frame stands for: so few that a pixel is about one frame of a film, and always far fewer than on the seek bar.
fn step(duration: f64) -> f64 {
    [5., 2., 1.].into_iter().find(|step| step * 90. <= duration).unwrap_or(0.5)
}

/// A time with tenths of a second.
fn precise_text(seconds: f64) -> SharedString {
    number(format!("{}.{}", time_text(seconds), (seconds.fract() * 10.) as u8)).into()
}

pub struct Strip {
    duration: f64,
    step: f64,
    /// The time in the middle, on its way to where it belongs.
    time: f64,
    slide: Fade,
    slide_from: f64,
    /// Where to go back to, and whether playback goes on there.
    pub before: f64,
    pub resume: bool,
    opacity: Fade,
    /// The frames there are, by their number, and whether each is exact.
    frames: HashMap<i64, (Arc<RenderImage>, bool)>,
    asked: Range<i64>,
}

impl Strip {
    pub fn new(duration: f64, time: f64, before: f64, resume: bool) -> Self {
        let mut opacity = Fade::new(0.);
        opacity.animate_to(1., theme::FADE_IN);
        Self {
            duration,
            step: step(duration),
            time,
            slide: Fade::new(0.),
            slide_from: time,
            before,
            resume,
            opacity,
            frames: HashMap::new(),
            asked: 0..0,
        }
    }

    /// Takes over the frames of another strip of the same file.
    pub fn with_frames_of(mut self, other: Option<Self>) -> Self {
        self.frames = other.map(|strip| strip.frames).unwrap_or_default();
        self
    }

    pub fn take_frames(&mut self) -> impl Iterator<Item = Arc<RenderImage>> + use<> {
        std::mem::take(&mut self.frames).into_values().map(|(image, _)| image)
    }

    pub fn is_open(&self) -> bool {
        self.opacity.target() == 1.
    }

    /// It keeps showing the same moment while it fades out.
    pub fn close(&mut self) {
        self.opacity.animate_to(0., theme::FADE_IN);
    }

    pub fn time(&self) -> f64 {
        self.time
    }

    pub fn seconds_per_pixel(&self) -> f64 {
        self.step / f64::from(PITCH)
    }

    /// Slides to the next time instead of jumping there, or stops doing so.
    pub fn slide(&mut self, slide: bool) {
        self.slide = Fade::new(if slide { 1. } else { 0. });
        self.slide_from = self.time;
        self.slide.animate_to(0., theme::FADE_OUT);
    }

    /// The frames that are at least partly on a strip of this width.
    fn visible(&self, width: Pixels) -> Range<i64> {
        let reach = f64::from(f32::from(width)) / 2. * self.seconds_per_pixel();
        let number = |time: f64| (time / self.step).floor() as i64;
        let last = (self.duration / self.step).ceil() as i64;
        number(self.time - reach).max(0)..(number(self.time + reach) + 1).min(last)
    }

    /// The part of the video that a frame stands for.
    fn span(&self, number: i64) -> (f64, f64) {
        let start = number as f64 * self.step;
        (start, (start + self.step).min(self.duration))
    }

    /// The time of the frame to show, which is the one that plays when this part is halfway through.
    fn middle(&self, number: i64) -> f64 {
        let (start, end) = self.span(number);
        (start + end) / 2.
    }

    pub fn add(&mut self, time: f64, exact: bool, image: Arc<RenderImage>) -> Option<Arc<RenderImage>> {
        let number = (time / self.step).floor() as i64;
        match self.frames.get(&number) {
            Some((_, true)) if !exact => Some(image),
            _ => self.frames.insert(number, (image, exact)).map(|(old, _)| old),
        }
    }

    /// Moves on and says whether the strip is still there. Images in `unused` have to be dropped.
    pub fn update(&mut self, time: f64, window: &Window, cx: &gpui::App, unused: &mut Vec<Arc<RenderImage>>) -> bool {
        let there = self.is_open() || self.opacity.value(window, cx) > 0.;
        if self.is_open() {
            self.time = time + (self.slide_from - time) * f64::from(self.slide.value(window, cx));
        }
        let visible = self.visible(window.viewport_size().width);
        let spare = visible.end - visible.start;
        let keep = if there { visible.start - spare..visible.end + spare } else { 0..0 };
        self.frames.retain(|number, (image, _)| {
            let keep = keep.contains(number);
            if !keep {
                unused.push(image.clone());
            }
            keep
        });
        there
    }

    /// The frames to make, if other ones are needed than before: first something for every place, then the exact frames. Those in the middle are more urgent.
    pub fn missing(&mut self, window: &Window) -> Option<Vec<(f64, bool)>> {
        let visible = self.visible(window.viewport_size().width);
        if !self.is_open() || visible == self.asked {
            return None;
        }
        self.asked = visible.clone();
        let mut numbers: Vec<_> = visible.collect();
        numbers.sort_by(|a, b| {
            let distance = |number: i64| (self.middle(number) - self.time).abs();
            distance(*a).total_cmp(&distance(*b))
        });
        let this = &*self;
        let wanted = |exact: bool| {
            let missing = numbers.iter().filter(move |number| match this.frames.get(number) {
                Some((_, is_exact)) => exact && !is_exact,
                None => true,
            });
            missing.map(move |number| (this.middle(*number), exact))
        };
        Some(wanted(false).chain(wanted(true)).collect())
    }

    /// The strip with the time above it. `children` lie over the frames.
    pub fn render(
        &mut self,
        over_video: bool,
        children: impl IntoIterator<Item = gpui::AnyElement>,
        window: &Window,
        cx: &gpui::App,
    ) -> Div {
        let opacity = self.opacity.value(window, cx);
        let width = window.viewport_size().width;
        let visible = self.visible(width);
        // Rounded once for all frames, or the gaps between them would flicker.
        let start = visible.start as f64 * self.step - self.time;
        let left = (f32::from(width) / 2. + (start / self.seconds_per_pixel()) as f32).round();
        let frames = visible.clone().map(|number| {
            let (start, end) = self.span(number);
            let part = ((end - start) / self.step) as f32;
            let image = self.frames.get(&number).map(|(image, _)| {
                img(image.clone()).w(px(FRAME.0)).h(px(FRAME.1)).object_fit(ObjectFit::Contain).into_any_element()
            });
            let waiting = || {
                div().text_size(px(11.)).text_color(theme::muted()).child(if self.step < 1. {
                    precise_text(start)
                } else {
                    time_text(start)
                })
            };
            div()
                .absolute()
                .top_0()
                .left(px(left + (number - visible.start) as f32 * PITCH))
                .w(px(FRAME.0 * part))
                .h_full()
                .overflow_hidden()
                .bg(black().opacity(0.6))
                .flex()
                .items_center()
                .justify_center()
                .child(image.unwrap_or_else(|| waiting().into_any_element()))
        });
        // White on black, to be seen on any picture.
        let line = div().absolute().top_0().h_full().left(px((f32::from(width) / 2.).round() - 2.)).w(px(4.));
        let bottom = f32::from(theme::SEEK_BAR) + GAP - RISE * (1. - opacity);
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(bottom))
            .h(px(FRAME.1))
            .child(
                div()
                    .id("strip")
                    .size_full()
                    .opacity(opacity)
                    // The wheel still changes the volume here.
                    .block_mouse_except_scroll()
                    .children(frames)
                    .child(line.bg(black().opacity(0.6)).px(px(1.)).child(div().size_full().bg(white())))
                    .children(children),
            )
            .child(
                div().absolute().left_0().right_0().bottom_full().pb(px(6.)).flex().justify_center().child(
                    panel(6., opacity, over_video)
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(precise_text(self.time)),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_videos_have_wider_steps() {
        for (duration, expected) in [(3., 0.5), (89., 0.5), (90., 1.), (200., 2.), (450., 5.), (7200., 5.)] {
            assert_eq!(step(duration), expected, "{duration}");
        }
    }

    #[test]
    fn only_frames_of_the_video_are_visible() {
        let visible = |duration, time| Strip::new(duration, time, 0., false).visible(px(PITCH * 4.));
        assert_eq!(visible(7200., 100.), 18..23);
        assert_eq!(visible(7200., 0.), 0..3);
        // 101 seconds in steps of one, of which the last is cut short by nothing.
        assert_eq!(visible(101., 101.), 99..101);
        assert_eq!(visible(100.4, 100.4), 98..101);
    }

    #[test]
    fn frames_belong_to_the_middle_of_their_part() {
        let strip = Strip::new(7201., 0., 0., false);
        assert_eq!(strip.middle(0), 2.5);
        assert_eq!(strip.span(1440), (7200., 7201.));
        assert_eq!(strip.middle(1440), 7200.5);
        for number in [0, 7, 1439, 1440] {
            assert_eq!((strip.middle(number) / strip.step).floor() as i64, number);
        }
    }
}
