//! Seek bar thumbnails, made by a second, hidden mpv instance.
//!
//! The method and most options are thumbfast's (<https://github.com/po5/thumbfast>).

use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, bail};

use crate::mpv::{EndReason, Event, Mpv, SoftwareRenderer};

/// What to make a frame of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    /// In seconds.
    pub time: f64,
    /// Exact frames take longer, others may be as far away as the next keyframe.
    pub exact: bool,
    /// Whether it came with `Thumbnailer::request_strip`.
    pub strip: bool,
}

/// A small frame as tightly packed, opaque BGRA.
#[derive(Clone, Debug, PartialEq)]
pub struct Thumbnail {
    pub request: Request,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Costs nothing until the first request.
///
/// URLs (anything with `://`) get no thumbnails: every hover would fetch from the network again.
// shortcut: PQ and HLG video is converted to SDR without tone mapping, so highlights can clip; tone-map when that bothers someone.
pub struct Thumbnailer {
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    path: Option<String>,
    /// Counts the calls of `set_file`, so results for an earlier file are recognised.
    generation: u64,
    wanted: VecDeque<Request>,
    closed: bool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Sleeps for as long as `idle` holds and the thumbnailer is in use.
    fn wait(&self, idle: impl Fn(&State) -> bool) -> MutexGuard<'_, State> {
        self.changed
            .wait_while(self.lock(), |state| !state.closed && idle(state))
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Thumbnailer {
    /// Frames fit into `max_width` × `max_height` and keep the video's aspect ratio. `on_thumbnail` runs on the thumbnailer's own thread.
    pub fn new(max_width: u32, max_height: u32, on_thumbnail: impl Fn(Thumbnail) + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        let worker = Arc::clone(&shared);
        let max = (max_width.max(1), max_height.max(1));
        thread::spawn(move || {
            loop {
                if worker.wait(|state| state.wanted.is_empty() || state.path.is_none()).closed {
                    return;
                }
                // Returns when closed, or when mpv is broken or too slow; the next request then gets a new instance. Ending mpv takes as long as whatever mpv itself waits for, such as a network drive that does not answer.
                if let Err(error) = serve(&worker, max, &on_thumbnail) {
                    log::warn!("thumbnails: {error:#}");
                }
            }
        });
        Self { shared }
    }

    /// Switches to another file or URL, or to none. Pending requests are dropped.
    pub fn set_file(&self, path: Option<&str>) {
        let mut state = self.shared.lock();
        state.path = path.filter(|path| !path.contains("://")).map(str::to_owned);
        state.generation += 1;
        state.wanted.clear();
        self.shared.changed.notify_one();
    }

    /// Asks for the frame near `time` seconds. A newer request replaces what has not started yet.
    pub fn request(&self, time: f64) {
        self.want([Request { time, exact: false, strip: false }].into());
    }

    /// Asks for several frames, one after the other, each with its time and whether it has to be exact. This too replaces what has not started yet.
    pub fn request_strip(&self, frames: impl IntoIterator<Item = (f64, bool)>) {
        self.want(frames.into_iter().map(|(time, exact)| Request { time, exact, strip: true }).collect());
    }

    fn want(&self, mut wanted: VecDeque<Request>) {
        wanted.retain(|request| request.time.is_finite());
        self.shared.lock().wanted = wanted;
        self.shared.changed.notify_one();
    }
}

impl Drop for Thumbnailer {
    fn drop(&mut self) {
        // The thread is not joined: the caller never waits for mpv, and dropping from inside the callback cannot deadlock.
        self.shared.lock().closed = true;
        self.shared.changed.notify_one();
    }
}

const OPTIONS: &[(&str, &str)] = &[
    ("vo", "libmpv"),
    ("config", "no"),
    ("idle", "yes"),
    ("pause", "yes"),
    ("keep-open", "always"),
    ("resume-playback", "no"),
    ("load-scripts", "no"),
    ("load-stats-overlay", "no"),
    ("load-console", "no"),
    ("load-auto-profiles", "no"),
    ("load-select", "no"),
    ("load-commands", "no"),
    ("load-context-menu", "no"),
    ("load-positioning", "no"),
    ("osc", "no"),
    ("ytdl", "no"),
    ("osd-level", "0"),
    ("media-controls", "no"),
    ("ao", "null"),
    ("aid", "no"),
    ("sid", "no"),
    ("sub-auto", "no"),
    ("audio-file-auto", "no"),
    ("audio-display", "no"),
    ("hwdec", "no"),
    ("vd-lavc-threads", "2"),
    ("vd-lavc-fast", "yes"),
    ("vd-lavc-skiploopfilter", "all"),
    ("demuxer-readahead-secs", "0"),
    ("demuxer-max-bytes", "128KiB"),
    ("sws-scaler", "fast-bilinear"),
    // Without this every frame waits for its presentation time.
    ("video-timing-offset", "0"),
    // The frame buffer already has the video's shape; rounding must not leave a black edge.
    ("keepaspect", "no"),
];

/// How long a load or a seek may take before the instance is given up.
const PATIENCE: Duration = Duration::from_secs(5);

/// The hidden instance and where it draws.
struct Hidden<'a> {
    mpv: &'a Mpv,
    renderer: SoftwareRenderer<'a>,
    shared: &'a Shared,
    /// Size and pixels of the newest frame, before rotation.
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

/// What is needed to seek in the loaded file.
struct Video {
    /// Short files are cheap to seek exactly, and often have only one keyframe.
    short: bool,
    /// Degrees clockwise; the software renderer leaves this to us.
    rotation: i64,
}

impl Hidden<'_> {
    /// Draws whatever mpv has ready, which its core waits for, and handles one event.
    fn pump(&mut self, deadline: Instant) -> Result<(bool, Event)> {
        if Instant::now() > deadline {
            bail!("mpv did not answer in time");
        }
        let drawn = self.renderer.has_frame();
        if drawn {
            self.renderer.render(self.width, self.height, &mut self.pixels)?;
        }
        Ok((drawn, self.mpv.wait_event(0.002)))
    }

    /// Opens a file. `None` means there are no pictures to be had from it.
    fn load(&mut self, path: &str, max: (u32, u32)) -> Result<Option<Video>> {
        (self.width, self.height) = max;
        self.mpv.command_async(&["loadfile", path])?;
        let deadline = Instant::now() + PATIENCE;
        // Events before this file's start belong to the one before.
        let mut started = false;
        while !self.shared.lock().closed {
            match self.pump(deadline)?.1 {
                Event::StartFile => started = true,
                Event::PlaybackRestart if started => break,
                Event::EndFile(EndReason::Error(_) | EndReason::Finished) if started => return Ok(None),
                _ => {}
            }
        }
        let size = |name| self.mpv.get(name).as_i64().filter(|size| *size > 0);
        let (Some(width), Some(height)) = (size("video-out-params/dw"), size("video-out-params/dh")) else {
            return Ok(None);
        };
        let rotation = self.mpv.get("video-params/rotate").as_i64().unwrap_or(0);
        let sideways = rotation % 180 == 90;
        let (shown_width, shown_height) = if sideways { (height, width) } else { (width, height) };
        let scale = (f64::from(max.0) / shown_width as f64).min(f64::from(max.1) / shown_height as f64);
        let fit = |size: i64| ((size as f64 * scale).round() as u32).max(1);
        (self.width, self.height) = (fit(width), fit(height));
        let short = self.mpv.get("duration").as_f64().is_some_and(|duration| duration < 30.0);
        Ok(Some(Video { short, rotation }))
    }

    /// Seeks and draws the frame there.
    fn seek(&mut self, video: &Video, Request { time, exact, .. }: Request) -> Result<()> {
        let flags = if exact || video.short { "absolute+exact" } else { "absolute+keyframes" };
        self.mpv.command_async(&["seek", &format!("{:.3}", time.max(0.0)), flags])?;
        let deadline = Instant::now() + PATIENCE;
        // Both are needed: playback also restarts when a seek ends without a new frame, for example past the last one.
        let (mut drawn, mut restarted) = (false, false);
        while !(drawn && restarted) && !self.shared.lock().closed {
            let (frame, event) = self.pump(deadline)?;
            drawn |= frame;
            match event {
                Event::PlaybackRestart => restarted = true,
                Event::EndFile(_) => bail!("the file ended while seeking"),
                _ => {}
            }
        }
        Ok(())
    }

    fn thumbnail(&self, video: &Video, request: Request) -> Thumbnail {
        let (width, height) = (self.width as usize, self.height as usize);
        let frame = &self.pixels[..width * height * 4];
        let (mut pixels, width, height) = rotate(frame, width, height, video.rotation);
        pixels.iter_mut().skip(3).step_by(4).for_each(|alpha| *alpha = 255);
        Thumbnail { request, width: width as u32, height: height as u32, pixels }
    }
}

/// Turns four-byte pixels clockwise by a multiple of 90 degrees.
fn rotate(pixels: &[u8], width: usize, height: usize, degrees: i64) -> (Vec<u8>, usize, usize) {
    let (new_width, new_height) = if degrees % 180 == 90 { (height, width) } else { (width, height) };
    let mut turned = Vec::with_capacity(pixels.len());
    for y in 0..new_height {
        for x in 0..new_width {
            let (from_x, from_y) = match degrees.rem_euclid(360) {
                90 => (y, height - 1 - x),
                180 => (width - 1 - x, height - 1 - y),
                270 => (width - 1 - y, x),
                _ => (x, y),
            };
            let from = (from_y * width + from_x) * 4;
            turned.extend_from_slice(&pixels[from..from + 4]);
        }
    }
    (turned, new_width, new_height)
}

fn serve(shared: &Shared, max: (u32, u32), on_thumbnail: &dyn Fn(Thumbnail)) -> Result<()> {
    // Without an instance nothing takes the request, and keeping it would retry forever.
    let give_up = |_: &anyhow::Error| shared.lock().wanted.clear();
    let mpv = Mpv::new(OPTIONS).inspect_err(give_up)?;
    let mut hidden = Hidden {
        renderer: SoftwareRenderer::new(&mpv, || {}).inspect_err(give_up)?,
        mpv: &mpv,
        shared,
        width: max.0,
        height: max.1,
        pixels: vec![0; max.0 as usize * max.1 as usize * 4],
    };
    // The file the instance has open, by generation. The inner `None` is a file without pictures, which is not tried again.
    let mut loaded: Option<(u64, Option<Video>)> = None;
    loop {
        let (path, generation, request) = {
            let mut state = shared.wait(|state| {
                state.wanted.is_empty() && loaded.as_ref().is_none_or(|(generation, _)| *generation == state.generation)
            });
            if state.closed {
                return Ok(());
            }
            (state.path.clone(), state.generation, state.wanted.pop_front())
        };
        if loaded.as_ref().is_some_and(|(old, _)| *old != generation) {
            // Lets go of the old file right away, so it can be renamed or deleted.
            mpv.command_async(&["stop"])?;
            loaded = None;
        }
        let (Some(path), Some(request)) = (path, request) else {
            continue;
        };
        if loaded.is_none() {
            loaded = Some((generation, hidden.load(&path, max)?));
        }
        let Some((_, Some(video))) = &loaded else {
            continue;
        };
        hidden.seek(video, request)?;
        let current = {
            let state = shared.lock();
            !state.closed && state.generation == generation
        };
        if current {
            on_thumbnail(hidden.thumbnail(video, request));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_clockwise() {
        // 3 × 2 pixels, numbered by their first byte.
        let pixels: Vec<u8> = (0..6).flat_map(|n| [n, 0, 0, 0]).collect();
        let turned = |degrees| {
            let (pixels, width, height) = rotate(&pixels, 3, 2, degrees);
            (pixels.iter().step_by(4).copied().collect::<Vec<_>>(), width, height)
        };
        assert_eq!(turned(0), (vec![0, 1, 2, 3, 4, 5], 3, 2));
        assert_eq!(turned(90), (vec![3, 0, 4, 1, 5, 2], 2, 3));
        assert_eq!(turned(180), (vec![5, 4, 3, 2, 1, 0], 3, 2));
        assert_eq!(turned(270), (vec![2, 5, 1, 4, 0, 3], 2, 3));
    }
}
