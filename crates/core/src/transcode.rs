//! Converting a file with ffmpeg.

use std::path::PathBuf;

use anyhow::Result;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Container {
    #[default]
    Mp4,
    Mkv,
    WebM,
    Mov,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VideoCodec {
    Copy,
    #[default]
    H264,
    H265,
    Av1,
    Vp9,
    /// No video in the output.
    Remove,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioCodec {
    Copy,
    #[default]
    Aac,
    Opus,
    Mp3,
    Flac,
    /// No audio in the output.
    Remove,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Quality {
    Small,
    #[default]
    Balanced,
    High,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub input: PathBuf,
    pub output: PathBuf,
    pub container: Container,
    pub video: VideoCodec,
    pub audio: AudioCodec,
    pub quality: Quality,
    /// Scales down to this height. Smaller videos keep their size.
    pub max_height: Option<u32>,
    /// Uses the graphics card's encoder where there is a working one.
    pub hardware: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    /// `fraction` runs from 0 to 1. `speed` is a multiple of real time.
    Running {
        fraction: f32,
        speed: f32,
    },
    Done,
    Cancelled,
    /// ffmpeg's own last message.
    Failed(String),
}

impl Container {
    pub const ALL: [Self; 4] = [Self::Mp4, Self::Mkv, Self::WebM, Self::Mov];

    /// Without the dot.
    pub fn extension(self) -> &'static str {
        todo!("task C")
    }

    /// What the container can hold, the best default first. Every list includes `Copy` and `Remove`.
    pub fn video_codecs(self) -> &'static [VideoCodec] {
        todo!("task C")
    }

    pub fn audio_codecs(self) -> &'static [AudioCodec] {
        todo!("task C")
    }
}

/// A running conversion. Dropping it cancels.
pub struct Job {}

impl Job {
    /// `duration` of the input in seconds, for the progress. `on_progress` runs on the job's thread and ends with exactly one `Done`, `Cancelled` or `Failed`.
    ///
    /// Fails at once if the output is the input, exists already, or its container cannot hold the codecs.
    pub fn start(options: Options, duration: f64, on_progress: impl Fn(Progress) + Send + 'static) -> Result<Self> {
        let _ = (options, duration, on_progress);
        todo!("task C")
    }

    /// Stops ffmpeg and deletes the partial output.
    pub fn cancel(&self) {
        todo!("task C")
    }
}
