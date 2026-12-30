//! Finds the black bars that are part of a video, by looking at single frames from all over it.

use std::{
    collections::HashSet,
    fmt,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    process::Stdio,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use crate::ffmpeg;

/// Black is 0. Compression leaves some noise in it.
const BLACK: u8 = 10;
/// A line counts as black if at most one in so many of its pixels is brighter.
const SPECKS: usize = 200;
/// Bars smaller than this part of the picture stay.
const SLIVER: f64 = 0.02;
/// About how many seconds are between two of the frames. Scenes in another format that are shorter can be missed.
const APART: f64 = 20.;
const FEWEST: usize = 24;
/// Up to this length in seconds, a video is quick to decode, so the exact frames are looked at. Such videos may have few keyframes, or only one.
const SHORT: f64 = 240.;
/// So many different frames that are not black have to agree.
const PROOF: usize = 5;
const MOST: usize = 400;
const AT_ONCE: usize = 3;

/// The part of a picture that is not black: the first line of each direction, and the one after the last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Content {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

/// What to keep of a video, in its own pixels. It reads as mpv's `video-crop` takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crop {
    pub width: usize,
    pub height: usize,
    x: usize,
    y: usize,
}

impl Crop {
    /// One line larger on the sides that are cut.
    pub fn loosened(self) -> Self {
        let (across, down) = (usize::from(self.x > 0), usize::from(self.y > 0));
        Self { width: self.width + across, height: self.height + down, ..self }
    }
}

impl fmt::Display for Crop {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(formatter, "{}x{}+{}+{}", self.width, self.height, self.x, self.y)
    }
}

/// Whether two bars like this are too small to bother.
fn sliver(bar: usize, length: usize) -> bool {
    ((2 * bar) as f64) < length as f64 * SLIVER
}

/// `None` for a frame that is black all over, which says nothing.
fn content(pixels: &[u8], width: usize) -> Option<Content> {
    let height = pixels.len() / width;
    let shows = |line: &mut dyn Iterator<Item = &u8>, length: usize| {
        line.filter(|pixel| **pixel > BLACK).nth(length / SPECKS).is_some()
    };
    let row = |y: &usize| shows(&mut pixels[y * width..][..width].iter(), width);
    let top = (0..height).find(row)?;
    let bottom = (top..height).rfind(row)? + 1;
    let column = |x: &usize| shows(&mut pixels[top * width..bottom * width].iter().skip(*x).step_by(width), height);
    let left = (0..width).find(column)?;
    let right = (left..width).rfind(column)? + 1;
    Some(Content { left, top, right, bottom })
}

/// Everything any of the frames uses.
#[derive(Default)]
struct Seen {
    size: (usize, usize),
    content: Option<Content>,
    /// How many frames could be read, and how many of them were not black.
    read: usize,
    frames: HashSet<u64>,
    /// The picture changes its size, so its places mean different things.
    mixed: bool,
}

impl Seen {
    fn add(&mut self, pixels: &[u8], width: usize) {
        self.read += 1;
        let Some(new) = content(pixels, width) else { return };
        let size = (width, pixels.len() / width);
        self.mixed |= !self.frames.is_empty() && self.size != size;
        self.size = size;
        let mut hasher = DefaultHasher::new();
        pixels.hash(&mut hasher);
        self.frames.insert(hasher.finish());
        self.content = Some(self.content.map_or(new, |old| Content {
            left: old.left.min(new.left),
            top: old.top.min(new.top),
            right: old.right.max(new.right),
            bottom: old.bottom.max(new.bottom),
        }));
    }

    /// Whether no other frame can lead to a crop any more.
    fn uses_everything(&self) -> bool {
        let used = |start: usize, end: usize, length: usize| sliver(start.min(length - end), length);
        let (width, height) = self.size;
        self.mixed
            || self.content.is_some_and(|content| {
                used(content.left, content.right, width) && used(content.top, content.bottom, height)
            })
    }

    fn crop(&self) -> Option<Crop> {
        let ((width, height), content) = (self.size, self.content.filter(|_| !self.mixed)?);
        // Real bars are equally wide on both sides. What is black on one side only is a dark place in the picture.
        let kept = |start: usize, end: usize, length: usize| {
            let bar = start.min(length - end);
            if sliver(bar, length) { (0, length) } else { (bar, length - 2 * bar) }
        };
        let (x, kept_width) = kept(content.left, content.right, width);
        let (y, kept_height) = kept(content.top, content.bottom, height);
        let cuts = (kept_width, kept_height) != (width, height);
        // Even a phone video in a wide picture takes more than a quarter of it. Anything smaller is a logo or the like.
        let large = kept_width * kept_height * 4 >= width * height;
        (cuts && large).then_some(Crop { width: kept_width, height: kept_height, x, y })
    }
}

/// The frame at `time`, or the keyframe before it, as brightness: one byte per pixel, and its width.
fn frame(file: &Path, stream: i64, time: f64, exact: bool) -> Option<(Vec<u8>, usize)> {
    let mut command = ffmpeg::command();
    command.args(["-v", "error", "-threads", "1"]);
    if !exact {
        command.args(["-flags", "low_delay", "-skip_frame", "nokey", "-noaccurate_seek"]);
    }
    command
        // mpv counts from the corner of the stored picture, before it is turned or cut.
        .args(["-noautorotate", "-apply_cropping", "codec", "-ss", &format!("{time:.3}"), "-i"])
        .arg(file)
        .args(["-map", &format!("0:{stream}"), "-frames:v", "1", "-vf", "format=gray"])
        // The keyframe is before the time asked for. Without this, ffmpeg would drop it for that and take the next one, or nothing.
        .args(["-fps_mode", "passthrough"])
        .args(["-c:v", "pgm", "-f", "image2pipe", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let image = ffmpeg::spawn(&mut command).and_then(|child| child.wait_with_output()).ok()?.stdout;
    let (width, start) = header(&image)?;
    Some((image[start..].to_vec(), width))
}

/// The width in a PGM image, and where its pixels start. ffmpeg writes `P5\n1920 1080\n255\n`.
fn header(image: &[u8]) -> Option<(usize, usize)> {
    let mut lines = image.splitn(4, |byte| *byte == b'\n');
    let (magic, size, _, pixels) = (lines.next()?, lines.next()?, lines.next()?, lines.next()?);
    let (width, height) = std::str::from_utf8(size).ok()?.split_once(' ')?;
    let (width, height) = (width.parse::<usize>().ok()?, height.parse::<usize>().ok()?);
    (magic == b"P5" && width > 0 && pixels.len() == width * height).then_some((width, image.len() - pixels.len()))
}

/// Looks for bars that no scene uses, in the stream with this number. Takes seconds to minutes, so it runs on a thread of its own, and stops once `cancelled` says so.
pub fn find(file: &Path, stream: i64, duration: f64, cancelled: impl Fn() -> bool + Sync) -> Option<Crop> {
    let count = ((duration / APART) as usize).clamp(FEWEST, MOST);
    let (next, seen) = (AtomicUsize::new(0), Mutex::new(Seen::default()));
    let look = || {
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= count || cancelled() {
                break;
            }
            // Steps of the golden ratio spread evenly, however many follow, so a video without bars is known after the first few.
            let time = (index as f64 * 0.618_034 + 0.1).fract() * duration;
            let Some((pixels, width)) = frame(file, stream, time, duration < SHORT) else { continue };
            let mut seen = seen.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            seen.add(&pixels, width);
            if seen.uses_everything() {
                next.store(count, Ordering::Relaxed);
            }
        }
    };
    thread::scope(|scope| (0..AT_ONCE).for_each(|_| drop(scope.spawn(look))));
    let seen = seen.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner());
    // Nobody knows what is in the parts that can't be read, and a few frames in the dark are not enough to cut anything.
    let enough = seen.read * 10 >= count * 9 && seen.frames.len() >= PROOF;
    seen.crop().filter(|_| enough && !cancelled())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 400;
    const HEIGHT: usize = 200;

    fn picture(content: Content) -> Vec<u8> {
        let mut pixels = vec![2; WIDTH * HEIGHT];
        for y in content.top..content.bottom {
            pixels[y * WIDTH..][content.left..content.right].fill(90);
        }
        pixels
    }

    fn part(left: usize, top: usize, right: usize, bottom: usize) -> Content {
        Content { left, top, right, bottom }
    }

    fn crop(pictures: &[Vec<u8>]) -> Option<String> {
        let mut seen = Seen::default();
        pictures.iter().for_each(|picture| seen.add(picture, WIDTH));
        seen.crop().map(|crop| crop.to_string())
    }

    #[test]
    fn finds_the_edges_of_the_picture() {
        for place in [part(0, 30, 400, 170), part(50, 0, 350, 200), part(50, 30, 351, 171), part(0, 0, 400, 200)] {
            assert_eq!(content(&picture(place), WIDTH), Some(place));
        }
        assert_eq!(content(&picture(part(0, 0, 0, 0)), WIDTH), None, "black");
    }

    #[test]
    fn specks_do_not_count_but_text_does() {
        let mut speck = picture(part(0, 30, 400, 170));
        speck[10 * WIDTH + 7] = 255;
        assert_eq!(crop(&[speck]).as_deref(), Some("400x140+0+30"));
        let mut text = picture(part(0, 30, 400, 170));
        text[180 * WIDTH + 150..][..40].fill(255);
        assert_eq!(crop(&[text]).as_deref(), Some("400x162+0+19"), "the same on both sides");
    }

    #[test]
    fn keeps_what_any_scene_uses() {
        let wide = picture(part(0, 30, 400, 170));
        let dark = picture(part(180, 90, 220, 100));
        let black = picture(part(0, 0, 0, 0));
        assert_eq!(crop(std::slice::from_ref(&dark)), None, "too small for a picture");
        assert_eq!(crop(&[dark.clone(), wide.clone(), black]).as_deref(), Some("400x140+0+30"));
        assert_eq!(crop(&[wide.clone(), picture(part(0, 0, 400, 200))]), None, "a film that changes its format");
        assert_eq!(crop(&[wide, picture(part(0, 20, 400, 180))]).as_deref(), Some("400x160+0+20"));
        assert_eq!(crop(&[picture(part(0, 1, 400, 199))]), None, "too little to bother");
        assert_eq!(crop(&[picture(part(0, 0, 180, 200))]), None, "text on black");
    }

    #[test]
    fn a_picture_that_changes_its_size_is_left_alone() {
        let mut seen = Seen::default();
        seen.add(&picture(part(0, 30, 400, 170)), WIDTH);
        assert!(seen.crop().is_some());
        seen.add(&[90; 100 * 50], 100);
        assert_eq!(seen.crop(), None);
    }

    #[test]
    fn loosens_only_what_is_cut() {
        let loosened = |x, y| Crop { width: 10, height: 10, x, y }.loosened().to_string();
        assert_eq!((loosened(0, 4), loosened(4, 0)), ("10x11+0+4".into(), "11x10+4+0".into()));
    }

    #[test]
    fn reads_only_whole_images() {
        assert_eq!(header(b"P5\n2 2\n255\n\n\n\n\n"), Some((2, 11)));
        for image in [&b""[..], b"P5\n2 2\n255\nabc", b"P6\n2 2\n255\nabcd", b"P5\n0 0\n255\n", b"P5\nx 2\n255\nab"] {
            assert_eq!(header(image), None, "{image:?}");
        }
    }
}
