//! Subtitles for viewers: text as WebVTT, and what the live conversion needs to know about pictures.

use std::{
    collections::hash_map::DefaultHasher,
    fs::{self, File},
    hash::{Hash, Hasher},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

use anyhow::Result;
use windows::Win32::Globalization::{CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};

use super::unique_number;
use crate::ffmpeg;

/// Larger files are no text.
const MAX_TEXT: u64 = 20 * 1024 * 1024;

/// A subtitle track of a shared file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Subtitle {
    /// The file it is in, unless that is the video itself.
    pub file: Option<PathBuf>,
    /// The index within its file (`ff-index`).
    pub stream: i64,
    /// ffmpeg's name from mpv's `track-list`, for example `subrip`.
    pub codec: String,
    pub title: Option<String>,
    pub language: Option<String>,
}

impl Subtitle {
    /// Pictures can only be burnt into the video.
    pub fn is_picture(&self) -> bool {
        matches!(self.codec.as_str(), "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub")
    }

    pub fn is_text(&self) -> bool {
        const TEXT: &str = "subrip srt ass ssa mov_text webvtt webvtt-webm text microdvd sami subviewer subviewer1 mpl2 vplayer jacosub realtext pjs stl";
        TEXT.split(' ').any(|codec| codec == self.codec)
    }

    /// Its name in addresses. It stays the same when other tracks come or go.
    pub(super) fn id(&self) -> String {
        match &self.file {
            None => self.stream.to_string(),
            Some(file) => {
                let mut hasher = DefaultHasher::new();
                (file, self.stream).hash(&mut hasher);
                format!("x{:x}", hasher.finish())
            }
        }
    }
}

/// The WebVTT versions of one video's subtitles.
pub struct Texts {
    video: PathBuf,
    directory: PathBuf,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    stopped: bool,
    /// Writes all tracks of the video at once, as finding one takes reading the whole file.
    all: Option<Arc<Conversion>>,
}

/// An ffmpeg process that writes WebVTT files. They grow while it is running.
struct Conversion {
    process: Mutex<Child>,
    /// Deleted at the end.
    files: Vec<PathBuf>,
}

impl Conversion {
    /// `tracks` are pairs of a stream and the file it goes to.
    fn start(input: &Path, tracks: Vec<(i64, PathBuf)>, copy: Option<PathBuf>, is_video: bool) -> io::Result<Self> {
        let mut command = ffmpeg::command();
        command.args(["-v", "error"]);
        // Times count from the beginning of the video. In a file of their own, that is zero and not the first subtitle.
        if !is_video {
            command.arg("-copyts");
        }
        command.arg("-i").arg(copy.as_deref().unwrap_or(input));
        for (stream, file) in &tracks {
            command.args(["-map", &format!("0:{stream}"), "-flush_packets", "1", "-f", "webvtt"]).arg(file);
        }
        let process = ffmpeg::spawn(command.stdout(Stdio::null()).stderr(Stdio::null()))?;
        let files = tracks.into_iter().map(|(_, file)| file).chain(copy).collect();
        Ok(Self { process: Mutex::new(process), files })
    }

    fn is_done(&self) -> bool {
        !matches!(lock(&self.process).try_wait(), Ok(None))
    }

    fn stop(&self) {
        let mut process = lock(&self.process);
        let _ = process.kill();
        let _ = process.wait();
    }
}

impl Drop for Conversion {
    fn drop(&mut self) {
        self.stop();
        for file in &self.files {
            let _ = fs::remove_file(file);
        }
    }
}

/// WebVTT that is still being written.
pub struct Reader {
    conversion: Arc<Conversion>,
    path: PathBuf,
    file: Option<File>,
    /// What has been read but not handed out.
    rest: Vec<u8>,
}

impl Texts {
    /// `directory` is where the files go.
    pub fn new(video: PathBuf, directory: PathBuf) -> Self {
        Self { video, directory, state: Mutex::default() }
    }

    /// Starts to convert a track. `all` are the tracks that viewers may choose from.
    pub fn read(&self, subtitle: &Subtitle, all: &[Subtitle]) -> Result<Reader> {
        let new_file = |extension: &str| self.directory.join(format!("{}.{extension}", unique_number()));
        let (conversion, path) = if let Some(file) = &subtitle.file {
            // It may have changed since the last time, and it does not take long.
            let copy = match in_utf8(file)? {
                Some(text) => {
                    let copy = new_file("txt");
                    fs::write(&copy, text)?;
                    Some(copy)
                }
                None => None,
            };
            let path = new_file("vtt");
            (Arc::new(Conversion::start(file, vec![(subtitle.stream, path.clone())], copy, false)?), path)
        } else {
            let mut state = lock(&self.state);
            anyhow::ensure!(!state.stopped, "no longer shared");
            let path = |stream: i64| self.directory.join(format!("{stream}.vtt"));
            let conversion = match &state.all {
                Some(conversion) => conversion.clone(),
                None => {
                    // shortcut: a video that is not indexed by subtitles is read from its beginning, start at the viewer's position if that takes too long on slow drives.
                    let tracks = all.iter().filter(|track| track.file.is_none() && track.is_text());
                    let tracks = tracks.map(|track| (track.stream, path(track.stream))).collect();
                    state.all.insert(Arc::new(Conversion::start(&self.video, tracks, None, true)?)).clone()
                }
            };
            (conversion, path(subtitle.stream))
        };
        Ok(Reader { conversion, path, file: None, rest: Vec::new() })
    }

    pub fn stop(&self) {
        let mut state = lock(&self.state);
        state.stopped = true;
        if let Some(conversion) = state.all.take() {
            conversion.stop();
        }
    }
}

impl Reader {
    /// The next complete cues, or `None` at the end. Waits for a moment and may return nothing yet.
    pub fn next(&mut self) -> io::Result<Option<String>> {
        // In this order, as the last cues may come right before the end.
        let is_done = self.conversion.is_done();
        if self.file.is_none() {
            self.file = File::open(&self.path).ok();
        }
        let read = self.file.as_mut().map_or(Ok(0), |file| file.read_to_end(&mut self.rest))?;
        if read == 0 && is_done {
            let rest = std::mem::take(&mut self.rest);
            return Ok((!rest.is_empty()).then(|| without_drawings(&String::from_utf8_lossy(&rest))));
        }
        if read == 0 {
            thread::sleep(Duration::from_millis(100));
        }
        let end = self.rest.windows(2).rposition(|pair| pair == b"\n\n").map_or(0, |start| start + 2);
        let cues = self.rest.drain(..end).collect::<Vec<_>>();
        Ok(Some(without_drawings(&String::from_utf8_lossy(&cues))))
    }
}

/// Leaves out the shapes that ASS subtitles draw. ffmpeg takes their commands for text, for example `m 0 0 l 100 0`.
fn without_drawings(cues: &str) -> String {
    let is_drawing = |cue: &str| {
        let text = cue.lines().skip_while(|line| !line.contains(" --> ")).skip(1).collect::<Vec<_>>().join(" ");
        let mut words = text.split_whitespace();
        let is_command = |word: &str| matches!(word, "m" | "n" | "l" | "b" | "s" | "p" | "c");
        words.next() == Some("m")
            && words.clone().count() > 1
            && words.all(|word| is_command(word) || word.parse::<f64>().is_ok())
    };
    cues.split_inclusive("\n\n").filter(|cue| !is_drawing(cue)).collect()
}

/// The content of a text file in Windows' old encoding, which ffmpeg does not know, as UTF-8. `None` if ffmpeg can read the file itself.
fn in_utf8(file: &Path) -> io::Result<Option<String>> {
    if fs::metadata(file)?.len() > MAX_TEXT {
        return Ok(None);
    }
    let bytes = fs::read(file)?;
    // Zeros are in UTF-16, which ffmpeg knows, and in files that are no text.
    if str::from_utf8(&bytes).is_ok() || bytes.contains(&0) {
        return Ok(None);
    }
    let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    // SAFETY: the buffer is as long as the first call says.
    let text = unsafe {
        let length = MultiByteToWideChar(CP_ACP, flags, &bytes, None);
        let mut text = vec![0; length as usize];
        MultiByteToWideChar(CP_ACP, flags, &bytes, Some(&mut text));
        text
    };
    Ok(Some(String::from_utf16_lossy(&text)))
}

/// Picture subtitles, ready to be burnt in.
#[derive(Clone, Debug)]
pub struct Pictures {
    /// The file they are in, unless that is the video itself, and the index within it.
    pub file: Option<PathBuf>,
    pub stream: i64,
    /// The size of the picture that Blu-ray subtitles are placed on. ffmpeg knows that of all others.
    pub canvas: Option<(u32, u32)>,
}

impl Pictures {
    /// Takes up to a few seconds. `directory` is where a copy of subtitles in a file of their own goes.
    pub fn prepare(video: &Path, duration: f64, subtitle: &Subtitle, directory: &Path) -> Self {
        let is_blu_ray = subtitle.codec == "hdmv_pgs_subtitle";
        let canvas = is_blu_ray.then(|| canvas(video, duration, subtitle).unwrap_or((1920, 1080)));
        let Some(file) = &subtitle.file else { return Self { file: None, stream: subtitle.stream, canvas } };
        // ffmpeg lets a file begin with its first subtitle, however late that is. Silence from the start on keeps the times.
        let copy = directory.join(format!("{}.mkv", unique_number()));
        let mut command = ffmpeg::command();
        command.args(["-v", "error", "-copyts", "-f", "lavfi", "-i", "anullsrc=d=0.1", "-i"]).arg(file);
        command.args(["-map", &format!("1:{}", subtitle.stream), "-map", "0", "-c:s", "copy"]).arg(&copy);
        let process = ffmpeg::spawn(command.stdout(Stdio::null()).stderr(Stdio::null()));
        if !process.and_then(|mut process| process.wait()).is_ok_and(|status| status.success()) {
            log::warn!("cannot copy subtitles for sharing");
        }
        Self { file: Some(copy), stream: 0, canvas }
    }
}

/// The size of the picture that Blu-ray subtitles are placed on, from a moment in the middle of the film. `None` if there are no subtitles around it.
fn canvas(video: &Path, duration: f64, subtitle: &Subtitle) -> Option<(u32, u32)> {
    let mut command = ffmpeg::command();
    command.args(["-v", "error"]);
    if subtitle.file.is_none() {
        command.args(["-ss", &format!("{:.3}", duration / 2.0), "-t", "60"]);
    }
    command.arg("-i").arg(subtitle.file.as_deref().unwrap_or(video));
    let map = format!("0:{}", subtitle.stream);
    command.args(["-map", &map, "-c", "copy", "-flush_packets", "1", "-f", "data", "pipe:1"]);
    // Only the picture says when the minute is over.
    command.args(["-map", "0:V:0?", "-c", "copy", "-f", "null", "-"]);
    let mut process = ffmpeg::spawn(command.stdout(Stdio::piped()).stderr(Stdio::null())).ok()?;
    let size = process.stdout.take().and_then(composition_size);
    let _ = process.kill();
    let _ = process.wait();
    size
}

/// Looks for the first presentation composition segment, which begins with the size.
fn composition_size(mut segments: impl Read) -> Option<(u32, u32)> {
    loop {
        let mut head = [0; 3];
        segments.read_exact(&mut head).ok()?;
        let mut content = vec![0; u16::from_be_bytes([head[1], head[2]]).into()];
        segments.read_exact(&mut content).ok()?;
        if let (0x16, &[a, b, c, d, ..]) = (head[0], &content[..]) {
            return Some((u16::from_be_bytes([a, b]).into(), u16::from_be_bytes([c, d]).into()));
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawings_are_no_text() {
        let text = "WEBVTT\n\n00:01.000 --> 00:02.000\nm 5\n\n00:01.000 --> 00:02.000\nm for metres\n\n";
        let drawing = "00:03.000 --> 00:04.000\nm 0 0 l 100 0 100 -100.5 b 0 0 1 1 2 2\n\n";
        assert_eq!(without_drawings(&format!("{text}{drawing}")), text);
        assert_eq!(without_drawings(&format!("{drawing}{text}")), text);
    }

    #[test]
    fn finds_the_size_of_blu_ray_subtitles() {
        let clear = [0x80, 0, 0];
        let composition = [0x16, 0, 5, 0x07, 0x80, 0x04, 0x38, 0x10];
        assert_eq!(composition_size(&[&clear[..], &composition].concat()[..]), Some((1920, 1080)));
        assert_eq!(composition_size(&clear[..]), None);
    }

    #[test]
    fn tracks_keep_their_names() {
        let own = Subtitle { stream: 3, ..Subtitle::default() };
        let added = Subtitle { file: Some("a.srt".into()), ..Subtitle::default() };
        assert_eq!(own.id(), "3");
        assert_eq!(added.id(), Subtitle { title: Some("New".into()), ..added.clone() }.id());
        assert_ne!(added.id(), Subtitle { file: Some("b.srt".into()), ..added.clone() }.id());
    }
}
