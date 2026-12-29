//! Seek bar thumbnails, made by a second, hidden mpv instance.

/// A small frame as tightly packed, opaque BGRA.
#[derive(Clone, Debug, PartialEq)]
pub struct Thumbnail {
    /// The requested time in seconds, not the exact time of the frame.
    pub time: f64,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Costs nothing until the first request.
pub struct Thumbnailer {}

impl Thumbnailer {
    /// Frames fit into `max_width` × `max_height` and keep the video's aspect ratio. `on_thumbnail` runs on the thumbnailer's own thread.
    pub fn new(max_width: u32, max_height: u32, on_thumbnail: impl Fn(Thumbnail) + Send + 'static) -> Self {
        let _ = (max_width, max_height, on_thumbnail);
        todo!("task A")
    }

    /// Switches to another file or URL, or to none. Pending requests are dropped.
    pub fn set_file(&self, path: Option<&str>) {
        let _ = path;
        todo!("task A")
    }

    /// Asks for the frame near `time` seconds. A newer request replaces one that has not started yet.
    pub fn request(&self, time: f64) {
        let _ = time;
        todo!("task A")
    }
}
