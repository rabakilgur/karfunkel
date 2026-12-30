//! Subtitles for viewers: text as WebVTT, and what the live conversion needs to know about pictures.

use std::{
    collections::hash_map::DefaultHasher,
    fs::{self, File},
    hash::{Hash, Hasher},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

use anyhow::{Context as _, Result};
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
    /// Pictures can only be shown as part of the video.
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

/// ffmpeg processes that end together.
#[derive(Default)]
pub struct Processes(Mutex<Running>);

#[derive(Default)]
struct Running {
    stopped: bool,
    processes: Vec<Process>,
}

type Process = Arc<Mutex<Child>>;

impl Processes {
    fn spawn(&self, command: &mut Command) -> io::Result<Process> {
        let mut running = lock(&self.0);
        if running.stopped {
            return Err(io::Error::other("no longer shared"));
        }
        running.processes.retain(is_running);
        let process = Arc::new(Mutex::new(ffmpeg::spawn(command)?));
        running.processes.push(process.clone());
        Ok(process)
    }

    /// Ends all of them. No more are started afterwards.
    pub fn stop(&self) {
        let mut running = lock(&self.0);
        running.stopped = true;
        running.processes.drain(..).for_each(|process| end(&process));
    }
}

fn is_running(process: &Process) -> bool {
    matches!(lock(process).try_wait(), Ok(None))
}

fn has_failed(process: &Process) -> bool {
    !matches!(lock(process).try_wait(), Ok(None)) && !succeeds(process)
}

/// Waits for the end without keeping others from ending the process.
fn succeeds(process: &Process) -> bool {
    while is_running(process) {
        thread::sleep(Duration::from_millis(20));
    }
    lock(process).try_wait().is_ok_and(|status| status.is_some_and(|status| status.success()))
}

fn end(process: &Process) {
    let mut process = lock(process);
    let _ = process.kill();
    let _ = process.wait();
}

/// The WebVTT versions of one video's subtitles.
pub struct Texts {
    video: PathBuf,
    directory: PathBuf,
    processes: Processes,
    /// Writes all tracks of the video at once, as finding one takes reading the whole file.
    all: Mutex<Option<Arc<Conversion>>>,
}

/// An ffmpeg process that writes WebVTT files. They grow while it is running.
struct Conversion {
    process: Process,
    /// The streams and their files.
    tracks: Vec<(i64, PathBuf)>,
    /// What it reads, if that is not the user's file.
    copy: Option<PathBuf>,
}

impl Conversion {
    fn path(&self, stream: i64) -> Option<PathBuf> {
        self.tracks.iter().find(|track| track.0 == stream).map(|track| track.1.clone())
    }
}

impl Drop for Conversion {
    fn drop(&mut self) {
        end(&self.process);
        for file in self.tracks.iter().map(|track| &track.1).chain(&self.copy) {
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
        Self { video, directory, processes: Processes::default(), all: Mutex::default() }
    }

    /// Starts to convert a track. `all` are the tracks that viewers may choose from.
    pub fn read(&self, subtitle: &Subtitle, all: &[Subtitle]) -> Result<Reader> {
        let conversion = if let Some(file) = &subtitle.file {
            // It may have changed since the last time, and it does not take long.
            let copy = match in_utf8(file)? {
                Some(text) => {
                    let copy = self.new_file("txt");
                    fs::write(&copy, text)?;
                    Some(copy)
                }
                None => None,
            };
            Arc::new(self.convert(file, &[subtitle.stream], copy)?)
        } else {
            let mut shared = lock(&self.all);
            match shared.as_ref().filter(|conversion| !has_failed(&conversion.process)) {
                Some(conversion) => conversion.clone(),
                None => {
                    // shortcut: a video that is not indexed by subtitles is read from its beginning, start at the viewer's position if that takes too long on slow drives.
                    let tracks = all.iter().filter(|track| track.file.is_none() && track.is_text());
                    let streams: Vec<_> = tracks.map(|track| track.stream).collect();
                    shared.insert(Arc::new(self.convert(&self.video, &streams, None)?)).clone()
                }
            }
        };
        let path = conversion.path(subtitle.stream).context("no such track")?;
        Ok(Reader { conversion, path, file: None, rest: Vec::new() })
    }

    /// Never the same name twice, because files of the last video may still be there.
    fn new_file(&self, extension: &str) -> PathBuf {
        self.directory.join(format!("{}.{extension}", unique_number()))
    }

    /// Reads `copy` instead of `input` if there is one.
    fn convert(&self, input: &Path, streams: &[i64], copy: Option<PathBuf>) -> io::Result<Conversion> {
        let mut command = ffmpeg::command();
        command.args(["-v", "error"]);
        // Times count from the beginning of the video. In a file of their own, that is zero and not the first subtitle.
        if input != self.video {
            command.arg("-copyts");
        }
        command.arg("-i").arg(copy.as_deref().unwrap_or(input));
        let tracks: Vec<_> = streams.iter().map(|&stream| (stream, self.new_file("vtt"))).collect();
        for (stream, file) in &tracks {
            command.args(["-map", &format!("0:{stream}"), "-flush_packets", "1", "-f", "webvtt"]).arg(file);
        }
        let process = self.processes.spawn(command.stdout(Stdio::null()).stderr(Stdio::null()))?;
        Ok(Conversion { process, tracks, copy })
    }

    pub fn stop(&self) {
        self.processes.stop();
        *lock(&self.all) = None;
    }
}

impl Reader {
    /// The next complete cues, or `None` at the end. Waits for a moment and may return nothing yet.
    pub fn next(&mut self) -> io::Result<Option<String>> {
        // In this order, as the last cues may come right before the end.
        let is_done = !is_running(&self.conversion.process);
        if self.file.is_none() {
            self.file = File::open(&self.path).ok();
        }
        let read = self.file.as_mut().map_or(Ok(0), |file| file.read_to_end(&mut self.rest))?;
        if read == 0 && is_done {
            let rest = std::mem::take(&mut self.rest);
            return Ok((!rest.is_empty()).then(|| clean(&String::from_utf8_lossy(&rest))));
        }
        if read == 0 {
            thread::sleep(Duration::from_millis(100));
        }
        // Only the beginning of the next cue says that one is complete.
        let arrow = self.rest.windows(5).rposition(|text| text == b" --> ").unwrap_or(0);
        let end = self.rest[..arrow].iter().rposition(|&byte| byte == b'\n').map_or(0, |end| end + 1);
        let cues = self.rest.drain(..end).collect::<Vec<_>>();
        Ok(Some(clean(&String::from_utf8_lossy(&cues))))
    }
}

/// Makes valid WebVTT of what ffmpeg writes: a cue ends at an empty line, so there must be none in its text. Also leaves out cues without a text and the shapes that ASS subtitles draw, whose commands ffmpeg takes for text, for example `m 0 0 l 100 0`.
fn clean(text: &str) -> String {
    let mut cleaned = String::new();
    let mut lines = text.lines().filter(|line| !line.trim().is_empty()).peekable();
    while let Some(first) = lines.next() {
        let mut cue = vec![first];
        while let Some(line) = lines.next_if(|line| !line.contains(" --> ")) {
            cue.push(line);
        }
        if first == "WEBVTT" || cue.len() > 1 && !is_drawing(&cue[1..].join(" ")) {
            cleaned += &cue.join("\n");
            cleaned += "\n\n";
        }
    }
    cleaned
}

fn is_drawing(text: &str) -> bool {
    let mut words = text.split_whitespace();
    let is_command = |word: &str| matches!(word, "m" | "n" | "l" | "b" | "s" | "p" | "c");
    words.next() == Some("m")
        && words.clone().count() > 1
        && words.all(|word| is_command(word) || word.parse::<f64>().is_ok())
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

/// Subtitles, ready to be burnt in.
#[derive(Clone, Debug)]
pub enum Burnt {
    Pictures(Pictures),
    /// A file with nothing but them, with the times of the video.
    Text(PathBuf),
}

impl Burnt {
    /// Takes up to a few seconds, and longer for text in a large file on a slow drive. `directory` is where a copy goes. `None` if they cannot be read.
    pub fn prepare(
        video: &Path,
        duration: f64,
        subtitle: &Subtitle,
        directory: &Path,
        processes: &Processes,
    ) -> Option<Self> {
        if subtitle.is_picture() {
            return Pictures::prepare(video, duration, subtitle, directory, processes).map(Self::Pictures);
        }
        // shortcut: fonts that come with the video are not used, extract them as well if anyone misses them.
        let new_file = |extension| directory.join(format!("{}.{extension}", unique_number()));
        let (copy, text) = (new_file("ass"), new_file("txt"));
        let mut command = ffmpeg::command();
        command.args(["-v", "error"]);
        match &subtitle.file {
            None => command.arg("-i").arg(video),
            Some(file) => {
                // As for WebVTT, times count from zero and not from the first subtitle.
                command.args(["-copyts", "-i"]);
                match in_utf8(file).ok()? {
                    Some(content) => {
                        fs::write(&text, content).ok()?;
                        command.arg(&text)
                    }
                    None => command.arg(file),
                }
            }
        };
        command.args(["-map", &format!("0:{}", subtitle.stream)]).arg(&copy);
        let process = processes.spawn(command.stdout(Stdio::null()).stderr(Stdio::null()));
        let is_done = process.is_ok_and(|process| succeeds(&process));
        let _ = fs::remove_file(text);
        if !is_done {
            log::warn!("cannot copy subtitles for sharing");
            let _ = fs::remove_file(copy);
            return None;
        }
        Some(Self::Text(copy))
    }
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
    /// `directory` is where a copy of subtitles in a file of their own goes.
    fn prepare(
        video: &Path,
        duration: f64,
        subtitle: &Subtitle,
        directory: &Path,
        processes: &Processes,
    ) -> Option<Self> {
        let is_blu_ray = subtitle.codec == "hdmv_pgs_subtitle";
        let canvas = is_blu_ray.then(|| canvas(video, duration, subtitle, processes).unwrap_or((1920, 1080)));
        let Some(file) = &subtitle.file else { return Some(Self { file: None, stream: subtitle.stream, canvas }) };
        // ffmpeg lets a file begin with its first subtitle, however late that is, and cannot jump within it. A tiny video beside the subtitles keeps their times and has an index.
        let copy = directory.join(format!("{}.mkv", unique_number()));
        let picture = format!("color=s=16x16:r=1:d={duration:.3}");
        let mut command = ffmpeg::command();
        command.args(["-v", "error", "-copyts", "-f", "lavfi", "-i", &picture, "-i"]).arg(file);
        command.args(["-map", &format!("1:{}", subtitle.stream), "-map", "0", "-c:s", "copy", "-c:v", "ffv1"]);
        let process = processes.spawn(command.arg(&copy).stdout(Stdio::null()).stderr(Stdio::null()));
        if !process.is_ok_and(|process| succeeds(&process)) {
            log::warn!("cannot copy subtitles for sharing");
            let _ = fs::remove_file(copy);
            return None;
        }
        Some(Self { file: Some(copy), stream: 0, canvas })
    }
}

/// The size of the picture that Blu-ray subtitles are placed on, from a moment in the middle of the film. `None` if there are no subtitles around it.
fn canvas(video: &Path, duration: f64, subtitle: &Subtitle, processes: &Processes) -> Option<(u32, u32)> {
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
    let process = processes.spawn(command.stdout(Stdio::piped()).stderr(Stdio::null())).ok()?;
    let output = lock(&process).stdout.take();
    let size = output.and_then(composition_size);
    end(&process);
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

/// WebVTT as SRT, which is all that many TVs know.
pub fn to_srt(vtt: &str) -> String {
    // `01:02.500` as `00:01:02,500`.
    let time = |time: &str| {
        let hours = if time.matches(':').count() == 1 { "00:" } else { "" };
        format!("{hours}{}", time.replace('.', ","))
    };
    let vtt = vtt.replace("\r\n", "\n");
    let cues = vtt.split("\n\n").filter_map(|block| {
        let (start, rest) = block.split_once(" --> ")?;
        let (end, text) = rest.split_once('\n')?;
        // Settings for the place may follow the time.
        let (start, end) = (start.lines().last()?, end.split(' ').next()?);
        Some(format!("{} --> {}\r\n{}\r\n\r\n", time(start), time(end), text.trim_end().replace('\n', "\r\n")))
    });
    cues.enumerate().map(|(index, cue)| format!("{}\r\n{cue}", index + 1)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webvtt_becomes_srt() {
        let vtt = "WEBVTT\n\n00:01.000 --> 00:20.500 line:0\nHello\nä\n\nname\n01:00:21.000 --> 01:01:50.000\nBye\n\n";
        let srt =
            "1\r\n00:00:01,000 --> 00:00:20,500\r\nHello\r\nä\r\n\r\n2\r\n01:00:21,000 --> 01:01:50,000\r\nBye\r\n\r\n";
        assert_eq!(to_srt(vtt), srt);
        assert_eq!(to_srt("WEBVTT\n"), "");
    }

    #[test]
    fn cues_become_valid() {
        let text = "WEBVTT\n\n00:01.000 --> 00:02.000\nm 5\n\n00:01.000 --> 00:02.000\nm for metres\n\n";
        assert_eq!(clean(text), text);
        let drawing = "00:03.000 --> 00:04.000\nm 0 0 l 100 0 100 -100.5 b 0 0 1 1 2 2\n\n";
        assert_eq!(clean(&format!("{text}{drawing}00:03.000 --> 00:04.000\n\n")), text);
        let gaps = "00:01.000 --> 00:02.000\n\nfirst\n\nsecond\n\n00:03.000 --> 00:04.000\nthird\n";
        let joined = "00:01.000 --> 00:02.000\nfirst\nsecond\n\n00:03.000 --> 00:04.000\nthird\n\n";
        assert_eq!(clean(gaps), joined);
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
