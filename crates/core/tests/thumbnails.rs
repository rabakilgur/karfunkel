//! Thumbnails of real clips, made with the bundled ffmpeg and read by the bundled mpv.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, channel},
    thread,
    time::{Duration, Instant},
};

use karfunkel_core::{
    ffmpeg, mpv, paths,
    thumbnails::{Request, Thumbnail, Thumbnailer},
};

/// A temporary directory with the clips of one test.
struct Clips(PathBuf);

impl Clips {
    fn new(test: &str) -> Self {
        mpv::load(&paths::runtime_dir()).unwrap();
        let directory = std::env::temp_dir().join(format!("karfunkel-thumbnails-{}-{test}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        Self(directory)
    }

    fn make(&self, name: &str, arguments: &[&str]) -> String {
        let path = self.0.join(name);
        let mut command = ffmpeg::command();
        command.args(["-v", "error", "-y"]).args(arguments).arg(&path);
        assert!(ffmpeg::spawn(&mut command).unwrap().wait().unwrap().success(), "ffmpeg failed for {name}");
        path.to_str().unwrap().to_owned()
    }

    /// Ten seconds of a moving test picture, 16:9.
    fn video(&self, name: &str) -> String {
        self.make(name, &["-f", "lavfi", "-i", "testsrc2=s=640x360:r=25:d=10", "-pix_fmt", "yuv420p"])
    }
}

impl Drop for Clips {
    fn drop(&mut self) {
        // The hidden instance lets go of its file a moment after it is told to.
        for _ in 0..50 {
            if fs::remove_dir_all(&self.0).is_ok() || !Path::new(&self.0).exists() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

fn thumbnailer() -> (Thumbnailer, Receiver<Thumbnail>) {
    let (sender, receiver) = channel();
    (Thumbnailer::new(240, 135, move |thumbnail| drop(sender.send(thumbnail))), receiver)
}

fn frame(thumbnailer: &Thumbnailer, frames: &Receiver<Thumbnail>, time: f64) -> Thumbnail {
    thumbnailer.request(time);
    let frame = frames.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| panic!("no frame at {time}"));
    assert_eq!(frame.request.time, time);
    assert_eq!(frame.pixels.len(), frame.width as usize * frame.height as usize * 4);
    assert!(frame.pixels.chunks(4).all(|pixel| pixel[3] == 255));
    frame
}

fn assert_nothing(thumbnailer: &Thumbnailer, frames: &Receiver<Thumbnail>) {
    thumbnailer.request(1.0);
    assert!(frames.recv_timeout(Duration::from_millis(1500)).is_err());
}

#[test]
fn delivers_the_requested_frame() {
    let clips = Clips::new("basic");
    let (thumbnailer, frames) = thumbnailer();
    thumbnailer.set_file(Some(&clips.video("clip.mp4")));
    let middle = frame(&thumbnailer, &frames, 5.0);
    assert!(middle.width <= 240 && middle.height <= 135);
    assert!((f64::from(middle.width) * 9.0 / 16.0 - f64::from(middle.height)).abs() <= 1.0);
    // A black or empty buffer would pass the other checks.
    assert!(middle.pixels.chunks(4).any(|pixel| pixel[..3] != middle.pixels[..3]));
    let start = frame(&thumbnailer, &frames, 1.0);
    let end = frame(&thumbnailer, &frames, 8.0);
    assert_ne!(start.pixels, end.pixels);
    // Before the start, the end of the seek bar and beyond still give a picture, and leave the next one right.
    frame(&thumbnailer, &frames, -1.0);
    frame(&thumbnailer, &frames, 10.0);
    assert_ne!(frame(&thumbnailer, &frames, 100.0).pixels, start.pixels);
    assert_eq!(frame(&thumbnailer, &frames, 1.0).pixels, start.pixels);
}

#[test]
fn long_files_seek_to_keyframes() {
    let clips = Clips::new("long");
    let path = clips
        .make("long.mp4", &["-f", "lavfi", "-i", "testsrc2=s=320x180:r=10:d=40", "-pix_fmt", "yuv420p", "-g", "50"]);
    let (thumbnailer, frames) = thumbnailer();
    thumbnailer.set_file(Some(&path));
    let early = frame(&thumbnailer, &frames, 7.0);
    // Keyframes are five seconds apart.
    assert_eq!(frame(&thumbnailer, &frames, 8.0).pixels, early.pixels);
    assert_ne!(frame(&thumbnailer, &frames, 40.0).pixels, early.pixels);
    assert_eq!(frame(&thumbnailer, &frames, 7.0).pixels, early.pixels);
}

#[test]
fn a_strip_comes_in_order() {
    let clips = Clips::new("exact");
    let path = clips
        .make("long.mp4", &["-f", "lavfi", "-i", "testsrc2=s=320x180:r=10:d=40", "-pix_fmt", "yuv420p", "-g", "50"]);
    let (thumbnailer, frames) = thumbnailer();
    thumbnailer.set_file(Some(&path));
    let next = || frames.recv_timeout(Duration::from_secs(10)).expect("no frame");
    // All between two keyframes, and one at the very end.
    let times = [7.0, 6.0, 8.0, 40.0];
    thumbnailer.request_strip(times.map(|time| (time, true)));
    let exact = times.map(|_| next());
    assert_eq!(
        exact.each_ref().map(|frame| frame.request),
        times.map(|time| Request { time, exact: true, strip: true })
    );
    for (index, frame) in exact.iter().enumerate() {
        assert!(exact[..index].iter().all(|other| other.pixels != frame.pixels), "at {}", frame.request.time);
    }
    // Nothing is left of a request that has been replaced, apart from the frame it was working on.
    thumbnailer.request_strip((0..40).map(|time| (f64::from(time), true)));
    thumbnailer.request(20.0);
    let last = std::iter::repeat_with(next).take(2).find(|frame| !frame.request.strip).expect("the strip went on");
    assert_eq!(last.request.time, 20.0);
    assert!(frames.recv_timeout(Duration::from_millis(500)).is_err());
}

#[test]
fn quick_requests_end_with_the_last_one() {
    let clips = Clips::new("quick");
    let (thumbnailer, frames) = thumbnailer();
    thumbnailer.set_file(Some(&clips.video("clip.mp4")));
    for i in 0..50 {
        thumbnailer.request(f64::from(i) / 10.0);
        thread::sleep(Duration::from_millis(2));
    }
    let mut seen = Vec::new();
    while let Ok(frame) = frames.recv_timeout(Duration::from_secs(2)) {
        seen.push(frame);
    }
    assert!(seen.len() < 50, "{} frames", seen.len());
    let last = seen.pop().expect("no frame at all");
    assert_eq!(last.request.time, 4.9);
    // No frame is reported under a newer time.
    assert_eq!(frame(&thumbnailer, &frames, 4.9).pixels, last.pixels);
    for earlier in seen.iter().take(3) {
        assert_eq!(
            frame(&thumbnailer, &frames, earlier.request.time).pixels,
            earlier.pixels,
            "at {}",
            earlier.request.time
        );
    }
}

#[test]
fn files_without_pictures_deliver_nothing() {
    let clips = Clips::new("nothing");
    let audio = clips.make("audio.m4a", &["-f", "lavfi", "-i", "sine=d=10"]);
    let video = clips.video("clip.mp4");
    let broken = clips.0.join("broken.mp4").to_str().unwrap().to_owned();
    fs::write(&broken, b"not a video").unwrap();
    let missing = clips.0.join("missing.mp4").to_str().unwrap().to_owned();
    let (thumbnailer, frames) = thumbnailer();
    assert_nothing(&thumbnailer, &frames);
    for path in [Some(&audio), Some(&broken), Some(&missing), None] {
        thumbnailer.set_file(path.map(String::as_str));
        assert_nothing(&thumbnailer, &frames);
        // Still usable afterwards.
        thumbnailer.set_file(Some(&video));
        frame(&thumbnailer, &frames, 2.0);
    }
    thumbnailer.set_file(Some("https://example.invalid/video.mp4"));
    assert_nothing(&thumbnailer, &frames);
}

#[test]
fn odd_paths_work_and_the_file_is_released() {
    let clips = Clips::new("odd");
    let path = clips.video("Größe [1] #%20 😀.mp4");
    let (thumbnailer, frames) = thumbnailer();
    thumbnailer.set_file(Some(&path));
    frame(&thumbnailer, &frames, 3.0);
    thumbnailer.set_file(None);
    thread::sleep(Duration::from_millis(500));
    fs::remove_file(&path).unwrap();
}

#[test]
fn rotated_video_is_upright() {
    let clips = Clips::new("rotated");
    let flat = clips.make(
        "flat.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=black:s=640x360:d=2,drawbox=w=320:h=180:color=white:t=fill",
            "-pix_fmt",
            "yuv420p",
        ],
    );
    // A quarter turn counterclockwise, which brings the white corner to the bottom left.
    let turned = clips.make("turned.mp4", &["-display_rotation", "90", "-i", &flat, "-c", "copy"]);
    let (thumbnailer, frames) = thumbnailer();
    thumbnailer.set_file(Some(&turned));
    let frame = frame(&thumbnailer, &frames, 1.0);
    assert_eq!((frame.width, frame.height), (76, 135));
    let brightness = |x: u32, y: u32| frame.pixels[((y * frame.width + x) * 4) as usize];
    assert!(brightness(19, 100) > 200);
    for (x, y) in [(19, 33), (57, 33), (57, 100)] {
        assert!(brightness(x, y) < 50, "at {x}, {y}");
    }
}

#[test]
fn dropping_mid_request_is_quick() {
    let clips = Clips::new("drop");
    let path = clips.video("clip.mp4");
    for delay in [0, 30] {
        let (thumbnailer, _frames) = thumbnailer();
        thumbnailer.set_file(Some(&path));
        thumbnailer.request(9.0);
        thread::sleep(Duration::from_millis(delay));
        let start = Instant::now();
        drop(thumbnailer);
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}

#[test]
fn a_new_file_drops_the_old_request() {
    let clips = Clips::new("switch");
    let video = clips.video("clip.mp4");
    let red = clips.make("red.mp4", &["-f", "lavfi", "-i", "color=red:s=640x360:d=10", "-pix_fmt", "yuv420p"]);
    let (thumbnailer, frames) = thumbnailer();
    thumbnailer.set_file(Some(&video));
    thumbnailer.request(3.0);
    thumbnailer.set_file(Some(&red));
    thumbnailer.request(4.0);
    let frame = frames.recv_timeout(Duration::from_secs(10)).expect("no frame");
    assert_eq!(frame.request.time, 4.0);
    // BGRA
    assert!(frame.pixels[0] < 50 && frame.pixels[2] > 200);
}
