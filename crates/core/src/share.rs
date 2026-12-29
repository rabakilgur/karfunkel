//! Serves the current file to browsers on the local network.

use std::{net::Ipv4Addr, path::PathBuf};

use anyhow::Result;

/// The file being shared, as mpv describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Media {
    pub path: PathBuf,
    /// In seconds.
    pub duration: f64,
    /// mpv's `file-format`, for example `mov,mp4,m4a,3gp,3g2,mj2` or `mkv`.
    pub container: String,
    /// ffmpeg's codec names from mpv's `track-list`, for example `h264` and `aac`. `None` without such a track.
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    /// mpv's `video-params/pixelformat`, for example `yuv420p10` or `nv12`, or `video-params/hw-pixelformat` with hardware decoding.
    pub pixel_format: String,
    /// mpv's `video-params/gamma`, for example `bt.1886`, `pq` or `hlg`.
    pub transfer: String,
    /// The selected audio track's index within the file (`ff-index`).
    pub audio_stream: Option<i64>,
}

/// A running server. Dropping it stops it, ends every ffmpeg process and deletes the temporary files.
pub struct Share {}

impl Share {
    /// Listens on every network interface. Fails with a readable message if the port is taken.
    pub fn start(media: Media, port: u16) -> Result<Self> {
        let _ = (media, port);
        todo!("task D")
    }

    /// Shares another file from now on.
    pub fn set_media(&self, media: Media) {
        let _ = media;
        todo!("task D")
    }

    /// The addresses to open on other devices, the most likely one first. Port 80 is left out.
    pub fn urls(&self) -> Vec<String> {
        todo!("task D")
    }
}

/// This computer's addresses on local networks, the one with the default route first.
pub fn local_addresses() -> Vec<Ipv4Addr> {
    todo!("task D")
}

impl Media {
    /// Whether browsers in general can play the file as it is. When unsure, no.
    pub fn plays_in_browsers(&self) -> bool {
        todo!("task D")
    }
}
