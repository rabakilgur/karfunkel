//! Converting a file with ffmpeg.

use std::{
    collections::VecDeque,
    fs,
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{self, Child, Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU32, Ordering},
    },
    thread::{self, JoinHandle},
};

use anyhow::{Result, bail, ensure};

use windows::{
    Win32::{
        Foundation::HANDLE,
        System::Threading::{CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
    },
    core::{Owned, PCWSTR, w},
};

use crate::ffmpeg;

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

    pub fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4",
            Self::Mkv => "MKV",
            Self::WebM => "WebM",
            Self::Mov => "MOV",
        }
    }

    /// Without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
            Self::WebM => "webm",
            Self::Mov => "mov",
        }
    }

    /// What the container can hold, the best default first. Every list includes `Copy` and `Remove`.
    pub fn video_codecs(self) -> &'static [VideoCodec] {
        use VideoCodec::*;
        match self {
            Self::Mp4 | Self::Mkv => &[H264, H265, Av1, Vp9, Copy, Remove],
            Self::WebM => &[Vp9, Av1, Copy, Remove],
            Self::Mov => &[H264, H265, Copy, Remove],
        }
    }

    pub fn audio_codecs(self) -> &'static [AudioCodec] {
        use AudioCodec::*;
        match self {
            Self::Mp4 | Self::Mkv => &[Aac, Opus, Mp3, Flac, Copy, Remove],
            Self::WebM => &[Opus, Copy, Remove],
            Self::Mov => &[Aac, Mp3, Copy, Remove],
        }
    }

    /// Whether a stream in this codec, named as ffmpeg names it, can be copied in.
    fn holds_video(self, codec: &str) -> bool {
        match self {
            Self::Mkv => true,
            Self::WebM => ["vp8", "vp9", "av1"].contains(&codec),
            Self::Mp4 => ["h264", "hevc", "av1", "vp9", "mpeg4", "mpeg2video", "mpeg1video", "mjpeg"].contains(&codec),
            Self::Mov => ["h264", "hevc", "mpeg4", "mpeg2video", "mpeg1video", "mjpeg", "prores", "dnxhd", "dvvideo"]
                .contains(&codec),
        }
    }

    fn holds_audio(self, codec: &str) -> bool {
        const BOTH: [&str; 8] = ["aac", "mp3", "mp2", "ac3", "eac3", "dts", "alac", "vorbis"];
        match self {
            Self::Mkv => true,
            Self::WebM => ["opus", "vorbis"].contains(&codec),
            // MP4 takes linear PCM of 16 bits and more, as cameras write it.
            Self::Mp4 => {
                BOTH.contains(&codec)
                    || ["opus", "flac"].contains(&codec)
                    || ["pcm_s16", "pcm_s24", "pcm_s32", "pcm_f32"].iter().any(|pcm| codec.starts_with(pcm))
            }
            Self::Mov => BOTH.contains(&codec) || codec.starts_with("pcm_"),
        }
    }

    /// The codec a subtitle track gets, or `None` if the track has to be left out.
    fn subtitle_codec(self, codec: &str) -> Option<&'static str> {
        let text = ["subrip", "ass", "ssa", "mov_text", "webvtt", "text"].contains(&codec);
        match self {
            Self::Mp4 | Self::Mov => text.then_some("mov_text"),
            Self::WebM => text.then_some("webvtt"),
            // Matroska takes neither of these as it is.
            Self::Mkv if codec == "mov_text" || codec == "text" => Some("srt"),
            Self::Mkv => {
                (text || ["hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle"].contains(&codec)).then_some("copy")
            }
        }
    }
}

impl VideoCodec {
    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => "Copy",
            Self::H264 => "H.264",
            Self::H265 => "H.265",
            Self::Av1 => "AV1",
            Self::Vp9 => "VP9",
            Self::Remove => "Remove",
        }
    }

    fn software_encoder(self) -> Option<&'static str> {
        match self {
            Self::H264 => Some("libx264"),
            Self::H265 => Some("libx265"),
            // The bundled build has no SVT-AV1.
            Self::Av1 => Some("libaom-av1"),
            Self::Vp9 => Some("libvpx-vp9"),
            Self::Copy | Self::Remove => None,
        }
    }

    fn hardware_encoders(self) -> &'static [&'static str] {
        match self {
            Self::H264 => &["h264_nvenc", "h264_qsv", "h264_amf"],
            Self::H265 => &["hevc_nvenc", "hevc_qsv", "hevc_amf"],
            Self::Av1 => &["av1_nvenc", "av1_qsv", "av1_amf"],
            // shortcut: vp9_qsv is left out because its quality scale could not be tried, add it when there is an Intel machine to test on.
            Self::Vp9 | Self::Copy | Self::Remove => &[],
        }
    }
}

impl AudioCodec {
    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => "Copy",
            Self::Aac => "AAC",
            Self::Opus => "Opus",
            Self::Mp3 => "MP3",
            Self::Flac => "FLAC",
            Self::Remove => "Remove",
        }
    }
}

impl Quality {
    pub const ALL: [Self; 3] = [Self::Small, Self::Balanced, Self::High];

    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::Balanced => "Balanced",
            Self::High => "High",
        }
    }

    /// The entry of `[small, balanced, high]` for this quality.
    fn pick(self, values: [u32; 3]) -> u32 {
        values[self as usize]
    }
}

/// Exists while a conversion runs, in whichever window.
const MARK: PCWSTR = w!(r"Local\Karfunkel is converting");

fn mark() -> windows::core::Result<Owned<HANDLE>> {
    // SAFETY: the name is a valid string, and the handle has one owner, which closes it.
    unsafe { CreateMutexW(None, false, MARK).map(|mark| Owned::new(mark)) }
}

/// Whether any window of the app converts something.
pub fn converting() -> bool {
    // SAFETY: as above.
    unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, MARK).map(|mark| Owned::new(mark)) }.is_ok()
}

/// A running conversion. Dropping it cancels.
pub struct Job {
    shared: Arc<Mutex<Shared>>,
    worker: Option<JoinHandle<()>>,
    partial: PathBuf,
}

/// What `cancel` and the job's thread both touch.
#[derive(Default)]
struct Shared {
    cancelled: bool,
    child: Option<Child>,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Job {
    /// `duration` of the input in seconds, for the progress. `on_progress` runs on the job's thread and ends with exactly one `Done`, `Cancelled` or `Failed`.
    ///
    /// Fails at once if the output is the input, exists already, or its container cannot hold the codecs.
    pub fn start(options: Options, duration: f64, on_progress: impl Fn(Progress) + Send + 'static) -> Result<Self> {
        check(&options)?;
        // Beside the target, so renaming never crosses drives. The name is short, so a long target name stays valid.
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let partial = options.output.with_file_name(format!("karfunkel-{}-{number}.part", process::id()));
        let shared = Arc::<Mutex<Shared>>::default();
        let worker = thread::Builder::new().name("transcode".into()).spawn({
            let (shared, partial) = (shared.clone(), partial.clone());
            move || {
                let _mark = mark();
                let result = convert(&options, &partial, duration, &shared, &on_progress);
                // There is only something to remove if the conversion did not succeed. ffmpeg has exited by now.
                let _ = fs::remove_file(&partial);
                on_progress(match result {
                    Ok(()) => Progress::Done,
                    Err(_) if lock(&shared).cancelled => Progress::Cancelled,
                    Err(message) => Progress::Failed(message),
                });
            }
        })?;
        Ok(Self { shared, worker: Some(worker), partial })
    }

    /// Stops ffmpeg and deletes the partial output.
    pub fn cancel(&self) {
        let mut shared = lock(&self.shared);
        shared.cancelled = true;
        if let Some(child) = &mut shared.child {
            let _ = child.kill();
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
        // Waits until ffmpeg has exited and the partial file is gone, so that quitting the app leaves none behind. `on_progress` therefore must not wait for the thread that drops the job.
        // Without either there is nothing to wait for. Looking for a graphics card encoder can take seconds and leaves nothing behind.
        let busy = lock(&self.shared).child.is_some() || self.partial.exists();
        if busy
            && let Some(worker) = self.worker.take()
            && worker.thread().id() != thread::current().id()
        {
            let _ = worker.join();
        }
    }
}

/// What can be refused before ffmpeg has looked at the input.
fn check(options: &Options) -> Result<()> {
    let Options { input, output, container, video, audio, .. } = options;
    ensure!(
        (*video, *audio) != (VideoCodec::Remove, AudioCodec::Remove),
        "Without video and audio there is nothing left to convert."
    );
    ensure!(container.video_codecs().contains(video), "{} cannot hold {} video.", container.label(), video.label());
    ensure!(container.audio_codecs().contains(audio), "{} cannot hold {} audio.", container.label(), audio.label());
    let same = input == output || matches!((input.canonicalize(), output.canonicalize()), (Ok(a), Ok(b)) if a == b);
    ensure!(!same, "The output would overwrite the input. Choose another name.");
    // Windows creates "Film: 2" as a stream inside a file "Film", which stays behind and cannot be renamed to.
    if output.file_name().is_some_and(|name| name.as_encoded_bytes().contains(&b':')) {
        bail!(write_error(output, &io::ErrorKind::InvalidFilename.into()));
    }
    // Creating the file and removing it again shows at once whether it exists, the name is valid and the folder takes it.
    match fs::File::create_new(output) {
        Ok(file) => {
            drop(file);
            fs::remove_file(output)?;
            Ok(())
        }
        Err(error) => bail!(write_error(output, &error)),
    }
}

fn write_error(output: &Path, error: &io::Error) -> String {
    use io::ErrorKind::*;
    let name = output.display();
    let reason = match error.kind() {
        AlreadyExists => "a file with that name exists already",
        PermissionDenied => "you are not allowed to write to that folder",
        NotFound => "the folder does not exist",
        StorageFull => "there is not enough space on the drive",
        InvalidFilename => "Windows does not allow that name",
        _ => return format!("Could not write {name}: {error}"),
    };
    format!("Could not write {name}: {reason}.")
}

/// The job's thread. An error after a cancel carries no message.
fn convert(
    options: &Options,
    partial: &Path,
    duration: f64,
    shared: &Mutex<Shared>,
    on_progress: &impl Fn(Progress),
) -> Result<(), String> {
    let source = probe(&options.input, shared)?;
    source.check(options)?;

    let software = options.video.software_encoder().filter(|_| source.video.is_some());
    let hardware = (options.hardware && software.is_some())
        .then(|| ffmpeg::working_encoder(options.video.hardware_encoders()))
        .flatten();
    let mut encoder = hardware.or(software);
    let mut speed = 0.0;
    loop {
        let mut time = 0;
        let mut command = encoding(options, &source, encoder, partial);
        let (status, errors) = run(shared, &mut command, 20, |line| match line.split_once('=') {
            // Both are "N/A" until ffmpeg knows them. The time goes back when the first picture comes out after some sound, and the progress must not.
            Some(("out_time_us", value)) => time = value.parse().map_or(time, |now| time.max(now)),
            Some(("speed", value)) => speed = value.trim().trim_end_matches('x').parse().unwrap_or(speed),
            Some(("progress", _)) => on_progress(Progress::Running { fraction: fraction(time, duration), speed }),
            _ => {}
        })?;
        if status.success() {
            break;
        }
        if encoder == software || time > 0 {
            return Err(reason(&errors));
        }
        // The check for a working encoder uses one small 8-bit frame, so the graphics card can still refuse this video.
        log::warn!("{encoder:?} failed, encoding in software instead: {}", reason(&errors));
        encoder = software;
    }

    // Held across the rename, so that a cancel either stops the output from appearing or comes too late to matter.
    let guard = lock(shared);
    if guard.cancelled {
        return Err(String::new());
    }
    // Renaming would replace a file that appeared in the meantime, so an empty one takes the name first.
    fs::File::create_new(&options.output).map_err(|error| write_error(&options.output, &error))?;
    fs::rename(partial, &options.output).map_err(|error| {
        let _ = fs::remove_file(&options.output);
        write_error(&options.output, &error)
    })?;
    drop(guard);
    on_progress(Progress::Running { fraction: 1.0, speed });
    Ok(())
}

/// `time` in microseconds of `duration` in seconds. Zero if the duration is unknown.
fn fraction(time: i64, duration: f64) -> f32 {
    if duration.is_finite() && duration > 0.0 { (time as f64 / 1e6 / duration).clamp(0.0, 1.0) as f32 } else { 0.0 }
}

/// Runs ffmpeg to its end, handing each line of its standard output to `on_line`. Returns the exit status and the last `keep` lines of its standard error.
fn run(
    shared: &Mutex<Shared>,
    command: &mut Command,
    keep: usize,
    mut on_line: impl FnMut(&str),
) -> Result<(ExitStatus, Vec<String>), String> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let (stdout, stderr) = {
        let mut shared = lock(shared);
        if shared.cancelled {
            return Err(String::new());
        }
        let mut child = ffmpeg::spawn(command).map_err(|error| format!("Could not start ffmpeg: {error}"))?;
        let pipes = (child.stdout.take(), child.stderr.take());
        shared.child = Some(child);
        pipes
    };
    // Its own thread, so that ffmpeg never blocks on a full pipe.
    let errors = thread::spawn(move || {
        let mut last = VecDeque::new();
        if let Some(stderr) = stderr {
            each_line(stderr, |line| {
                if last.len() == keep {
                    last.pop_front();
                }
                last.push_back(line.to_owned());
            });
        }
        Vec::from(last)
    });
    if let Some(stdout) = stdout {
        each_line(stdout, &mut on_line);
    }
    // Ends when the process does. Until then the child stays where `cancel` can reach it.
    let errors = errors.join().unwrap_or_default();
    let child = lock(shared).child.take();
    let status = child.ok_or_else(String::new)?.wait().map_err(|error| format!("Lost ffmpeg: {error}"))?;
    if lock(shared).cancelled {
        return Err(String::new());
    }
    Ok((status, errors))
}

/// Unlike `BufRead::lines`, goes on after text that is not UTF-8.
fn each_line(stream: impl Read, mut on_line: impl FnMut(&str)) {
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
        on_line(String::from_utf8_lossy(&line).trim_end());
        line.clear();
    }
}

/// The most telling line of what ffmpeg wrote.
fn reason(errors: &[String]) -> String {
    let says = |text| errors.iter().any(|line| line.contains(text));
    if says("No space left on device") {
        return "There is not enough space on the drive.".into();
    }
    if says("Permission denied") {
        return "Access to the input or the output was denied.".into();
    }
    const GENERIC: [&str; 5] = [
        "Conversion failed",
        "Nothing was written",
        "Task finished with error",
        "Terminating thread",
        "Could not open encoder before EOF",
    ];
    errors
        .iter()
        .rev()
        .map(|line| {
            let mut line = line.as_str();
            // Drops "[mp4 @ 000001c0d1e42a00] " and the like.
            while line.starts_with('[')
                && let Some(end) = line.find("] ")
            {
                line = &line[end + 2..];
            }
            line.trim_start_matches("Error opening input files: ")
        })
        .find(|line| !line.is_empty() && !GENERIC.iter().any(|generic| line.starts_with(generic)))
        .unwrap_or("ffmpeg stopped without saying why.")
        .to_owned()
}

/// What of the input matters here.
#[derive(Debug, Default, PartialEq)]
struct Source {
    video: Option<Video>,
    /// Codec and number of channels of each track.
    audio: Vec<(String, u32)>,
    /// Stream index and codec of each track.
    subtitles: Vec<(u32, String)>,
}

#[derive(Debug, PartialEq)]
struct Video {
    codec: String,
    /// The transfer function of HDR video, as ffmpeg names it.
    hdr: Option<&'static str>,
}

/// There is no ffprobe in the bundle, so this reads what ffmpeg says about an input.
fn probe(input: &Path, shared: &Mutex<Shared>) -> Result<Source, String> {
    let mut command = ffmpeg::command();
    command.arg("-i").arg(input);
    // ffmpeg fails for lack of an output, after it has listed the streams.
    let (_, lines) = run(shared, &mut command, usize::MAX, |_| {})?;
    Source::parse(&lines).ok_or_else(|| format!("Could not read the input: {}", reason(&lines)))
}

impl Source {
    fn parse(lines: &[String]) -> Option<Self> {
        if !lines.iter().any(|line| line.starts_with("Input #0")) {
            return None;
        }
        let mut source = Self::default();
        // A stream that belongs to two programs of a transport stream is listed twice.
        let mut seen = Vec::new();
        // Metadata lines start with their key, so a title cannot pose as a stream.
        for line in lines.iter().filter_map(|line| line.trim_start().strip_prefix("Stream #0:")) {
            let Some((id, rest)) = line.split_once(": ") else { continue };
            let Some((kind, details)) = rest.split_once(": ") else { continue };
            let index = id.split(|c: char| !c.is_ascii_digit()).next().and_then(|digits| digits.parse().ok());
            let Some(index) = index else { continue };
            if seen.contains(&index) {
                continue;
            }
            seen.push(index);
            let codec = details.split([' ', ',']).next().unwrap_or_default().to_owned();
            match kind {
                // Cover art is a video stream too.
                "Video" if source.video.is_none() && !details.contains("(attached pic)") => {
                    let hdr = ["smpte2084", "arib-std-b67"].into_iter().find(|transfer| details.contains(transfer));
                    source.video = Some(Video { codec, hdr });
                }
                "Audio" => source.audio.push((codec, channels(details))),
                "Subtitle" => source.subtitles.push((index, codec)),
                _ => {}
            }
        }
        Some(source)
    }

    /// What can only be refused once the input's codecs are known.
    fn check(&self, options: &Options) -> Result<(), String> {
        let container = options.container;
        let keeps_video = options.video != VideoCodec::Remove && self.video.is_some();
        let keeps_audio = options.audio != AudioCodec::Remove && !self.audio.is_empty();
        if !keeps_video && !keeps_audio {
            return Err("With these choices nothing of the input is left to convert.".into());
        }
        let refuse = |codec: &str, kind: &str| {
            let container = container.label();
            Err(format!("{container} cannot hold the {codec} {kind} as it is. Choose a codec instead of Copy."))
        };
        if options.video == VideoCodec::Copy
            && let Some(video) = &self.video
            && !container.holds_video(&video.codec)
        {
            return refuse(&video.codec, "video");
        }
        if options.audio == AudioCodec::Copy
            && let Some((codec, _)) = self.audio.iter().find(|(codec, _)| !container.holds_audio(codec))
        {
            return refuse(codec, "audio");
        }
        Ok(())
    }
}

/// The number of channels in "ac3, 48000 Hz, 5.1(side), fltp, 448 kb/s".
fn channels(details: &str) -> u32 {
    let layout = details.split(", ").skip_while(|part| !part.ends_with(" Hz")).nth(1).unwrap_or_default();
    if let Some(count) = layout.strip_suffix(" channels") {
        return count.parse().unwrap_or(2);
    }
    match layout.split('(').next().unwrap_or_default() {
        "mono" => 1,
        "quad" => 4,
        "hexagonal" => 6,
        "octagonal" => 8,
        // "5.1" is six, "7.1" eight.
        name if name.contains('.') => name.split('.').filter_map(|part| part.parse::<u32>().ok()).sum(),
        _ => 2,
    }
}

/// The ffmpeg call that converts. `encoder` is `None` when the video is copied or there is none.
fn encoding(options: &Options, source: &Source, encoder: Option<&str>, output: &Path) -> Command {
    let container = options.container;
    let mp4_family = matches!(container, Container::Mp4 | Container::Mov);
    let mut command = ffmpeg::command();
    command.args(["-v", "error", "-nostats", "-progress", "pipe:1", "-y"]);
    // Copied packets without timestamps, as in many AVI files, are refused by newer containers.
    if options.video == VideoCodec::Copy {
        command.args(["-fflags", "+genpts"]);
    }
    command.arg("-i").arg(&options.input);

    if options.video != VideoCodec::Remove
        && let Some(video) = &source.video
    {
        command.args(["-map", "0:V:0"]);
        match encoder {
            Some(encoder) => video_encoding(&mut command, options, video, encoder),
            None => {
                command.args(["-c:v", "copy"]);
            }
        }
        // Apple's players only take HEVC with this tag.
        let hevc = options.video == VideoCodec::H265 || (options.video == VideoCodec::Copy && video.codec == "hevc");
        if mp4_family && hevc {
            command.args(["-tag:v", "hvc1"]);
        }
    }

    if options.audio != AudioCodec::Remove {
        audio_encoding(&mut command, options, source);
    }

    let subtitles =
        source.subtitles.iter().filter_map(|(index, codec)| Some((index, container.subtitle_codec(codec)?)));
    for (number, (index, codec)) in subtitles.enumerate() {
        command.arg("-map").arg(format!("0:{index}")).arg(format!("-c:s:{number}")).arg(codec);
    }
    // The fonts that styled subtitles bring along.
    if container == Container::Mkv {
        command.args(["-map", "0:t?"]);
    }

    if mp4_family {
        command.args(["-movflags", "+faststart"]);
    }
    let muxer = if container == Container::Mkv { "matroska" } else { container.extension() };
    command.args(["-f", muxer]).arg(output);
    command
}

fn video_encoding(command: &mut Command, options: &Options, video: &Video, encoder: &str) {
    // 4:2:0 needs even sides. The width follows the height.
    let height = options.max_height.map_or("ih".into(), |height| format!("min({height}\\,ih)"));
    let mut filters = format!("scale=-2:trunc({height}/2)*2");
    // H.264 players rarely do HDR, the newer codecs keep it.
    let tone_map = video.hdr.filter(|_| options.video == VideoCodec::H264);
    if let Some(transfer) = tone_map {
        // The input's properties are given in full because zscale fails on partly tagged files.
        filters += &format!(
            ",zscale=tin={transfer}:min=bt2020nc:pin=bt2020:t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,\
             tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,\
             sidedata=mode=delete:type=MASTERING_DISPLAY_METADATA,sidedata=mode=delete:type=CONTENT_LIGHT_LEVEL"
        );
    }
    let hardware = !encoder.starts_with("lib");
    filters += match (video.hdr.is_some() && tone_map.is_none(), hardware) {
        (false, false) => ",format=yuv420p",
        (false, true) => ",format=nv12",
        (true, false) => ",format=yuv420p10le",
        (true, true) => ",format=p010le",
    };
    command.args(["-vf", &filters, "-c:v", encoder]);

    // Each scale is different, the values aim at roughly the same picture.
    let quality = |values| options.quality.pick(values).to_string();
    match encoder {
        "libx264" => command.args(["-preset", "medium", "-crf", &quality([28, 22, 18])]),
        "libx265" => command.args(["-preset", "medium", "-crf", &quality([30, 25, 20])]),
        "libvpx-vp9" => command.args(["-crf", &quality([42, 33, 24]), "-b:v", "0"]).args([
            "-deadline",
            "good",
            "-cpu-used",
            "4",
            "-row-mt",
            "1",
        ]),
        "libaom-av1" => command.args(["-crf", &quality([42, 32, 24]), "-b:v", "0"]).args([
            "-cpu-used",
            "6",
            "-row-mt",
            "1",
            "-tiles",
            "2x2",
        ]),
        _ if encoder.ends_with("_nvenc") => {
            let values = match options.video {
                VideoCodec::H264 => [29, 23, 19],
                VideoCodec::H265 => [31, 26, 21],
                _ => [40, 33, 26],
            };
            command.args(["-preset", "p5", "-rc", "vbr", "-b:v", "0", "-cq", &quality(values)])
        }
        _ if encoder.ends_with("_qsv") => {
            let values = if options.video == VideoCodec::H264 { [29, 23, 19] } else { [31, 26, 21] };
            command.args(["-preset", "medium", "-global_quality", &quality(values)])
        }
        // AMF.
        _ => {
            let value = quality(match options.video {
                VideoCodec::H264 => [29, 23, 19],
                VideoCodec::H265 => [31, 26, 21],
                // AV1 counts to 255.
                _ => [160, 128, 104],
            });
            command.args(["-quality", "quality", "-rc", "cqp", "-qp_i", &value, "-qp_p", &value]);
            if options.video != VideoCodec::H265 {
                command.args(["-qp_b", &value]);
            }
            command
        }
    };
}

fn audio_encoding(command: &mut Command, options: &Options, source: &Source) {
    let encoder = match options.audio {
        AudioCodec::Copy => "copy",
        AudioCodec::Aac => "aac",
        AudioCodec::Opus => "libopus",
        AudioCodec::Mp3 => "libmp3lame",
        AudioCodec::Flac => "flac",
        AudioCodec::Remove => return,
    };
    command.args(["-map", "0:a?", "-c:a", encoder]);
    // Kilobits per second and channel.
    let rate = match options.audio {
        AudioCodec::Aac => Some([48, 80, 128]),
        AudioCodec::Opus => Some([32, 64, 96]),
        _ => None,
    };
    if let Some(rate) = rate {
        for (number, (_, channels)) in source.audio.iter().enumerate() {
            let bitrate = options.quality.pick(rate) * channels;
            command.arg(format!("-b:a:{number}")).arg(format!("{bitrate}k"));
        }
    }
    match options.audio {
        AudioCodec::Mp3 => {
            command.args(["-q:a", &options.quality.pick([5, 2, 0]).to_string()]);
        }
        // libopus refuses the side layouts that AC-3 and DTS tracks have.
        AudioCodec::Opus => {
            command.args(["-af", "aformat=channel_layouts=7.1|5.1|stereo|mono"]);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(container: Container, video: VideoCodec) -> Options {
        Options {
            input: r#"C:\My Videos\Größe [1] #%20 😀.mkv"#.into(),
            output: r"C:\My Videos\out file".into(),
            container,
            video,
            audio: container.audio_codecs()[0],
            quality: Quality::Balanced,
            max_height: None,
            hardware: false,
        }
    }

    fn source(video: &str, hdr: Option<&'static str>) -> Source {
        Source {
            video: Some(Video { codec: video.into(), hdr }),
            audio: vec![("dts".into(), 6), ("aac".into(), 2)],
            subtitles: vec![(3, "hdmv_pgs_subtitle".into()), (4, "subrip".into()), (5, "mov_text".into())],
        }
    }

    fn arguments(options: &Options, source: &Source) -> Vec<String> {
        let command = encoding(options, source, options.video.software_encoder(), Path::new("out.part"));
        command.get_args().map(|argument| argument.to_string_lossy().into_owned()).collect()
    }

    fn value<'a>(arguments: &'a [String], name: &str) -> Option<&'a str> {
        arguments.iter().position(|argument| argument == name).map(|at| arguments[at + 1].as_str())
    }

    fn mapped(arguments: &[String]) -> Vec<&str> {
        arguments.windows(2).filter(|pair| pair[0] == "-map").map(|pair| pair[1].as_str()).collect()
    }

    #[test]
    fn offers_only_what_a_container_holds() {
        use {AudioCodec as A, VideoCodec as V};
        for container in Container::ALL {
            let (video, audio) = (container.video_codecs(), container.audio_codecs());
            assert!(video.contains(&V::Copy) && video.contains(&V::Remove));
            assert!(audio.contains(&A::Copy) && audio.contains(&A::Remove));
            for (codec, name) in [(V::H264, "h264"), (V::H265, "hevc"), (V::Av1, "av1"), (V::Vp9, "vp9")] {
                assert_eq!(video.contains(&codec), container.holds_video(name), "{container:?} {name}");
            }
            for (codec, name) in [(A::Aac, "aac"), (A::Opus, "opus"), (A::Mp3, "mp3"), (A::Flac, "flac")] {
                assert_eq!(audio.contains(&codec), container.holds_audio(name), "{container:?} {name}");
            }
        }
        assert_eq!(Container::WebM.video_codecs()[0], VideoCodec::Vp9);
    }

    #[test]
    fn scales_down_only_and_keeps_sides_even() {
        let mut options = options(Container::Mp4, VideoCodec::H264);
        let filters = |options: &Options| value(&arguments(options, &source("hevc", None)), "-vf").unwrap().to_owned();
        assert_eq!(filters(&options), "scale=-2:trunc(ih/2)*2,format=yuv420p");
        options.max_height = Some(720);
        assert_eq!(filters(&options), r"scale=-2:trunc(min(720\,ih)/2)*2,format=yuv420p");
    }

    #[test]
    fn prepares_mp4_and_mov_for_players() {
        for container in Container::ALL {
            let video = *container.video_codecs().last().unwrap_or(&VideoCodec::Copy);
            let arguments = arguments(&options(container, video), &source("h264", None));
            let fast_start = matches!(container, Container::Mp4 | Container::Mov);
            assert_eq!(value(&arguments, "-movflags"), fast_start.then_some("+faststart"), "{container:?}");
        }
        let tag = |container, video, codec| {
            value(&arguments(&options(container, video), &source(codec, None)), "-tag:v").map(str::to_owned)
        };
        assert_eq!(tag(Container::Mp4, VideoCodec::H265, "h264").as_deref(), Some("hvc1"));
        assert_eq!(tag(Container::Mov, VideoCodec::Copy, "hevc").as_deref(), Some("hvc1"));
        assert_eq!(tag(Container::Mkv, VideoCodec::H265, "h264"), None);
        assert_eq!(tag(Container::Mp4, VideoCodec::Copy, "h264"), None);
    }

    #[test]
    fn keeps_every_track_the_container_takes() {
        let arguments_for = |container: Container| {
            let video = container.video_codecs()[0];
            arguments(&options(container, video), &source("h264", None))
        };
        let mp4 = arguments_for(Container::Mp4);
        assert_eq!(mapped(&mp4), ["0:V:0", "0:a?", "0:4", "0:5"]);
        assert_eq!((value(&mp4, "-c:s:0"), value(&mp4, "-c:s:1")), (Some("mov_text"), Some("mov_text")));
        assert_eq!((value(&mp4, "-b:a:0"), value(&mp4, "-b:a:1")), (Some("480k"), Some("160k")));
        let mkv = arguments_for(Container::Mkv);
        assert_eq!(mapped(&mkv), ["0:V:0", "0:a?", "0:3", "0:4", "0:5", "0:t?"]);
        assert_eq!(value(&mkv, "-c:s:0"), Some("copy"));
        assert_eq!(value(&mkv, "-c:s:2"), Some("srt"));
        assert_eq!(value(&arguments_for(Container::WebM), "-c:s:0"), Some("webvtt"));
    }

    #[test]
    fn tone_maps_hdr_for_h264_only() {
        for (codec, tone_maps, format) in [
            (VideoCodec::H264, true, ",format=yuv420p"),
            (VideoCodec::H265, false, ",format=yuv420p10le"),
            (VideoCodec::Av1, false, ",format=yuv420p10le"),
        ] {
            let arguments = arguments(&options(Container::Mp4, codec), &source("hevc", Some("smpte2084")));
            let filters = value(&arguments, "-vf").unwrap();
            assert_eq!(filters.contains("tonemap"), tone_maps, "{filters}");
            assert!(filters.ends_with(format), "{filters}");
        }
    }

    #[test]
    fn copies_without_filtering() {
        let mut options = options(Container::Mkv, VideoCodec::Copy);
        options.audio = AudioCodec::Copy;
        options.max_height = Some(480);
        let arguments = arguments(&options, &source("h264", Some("smpte2084")));
        assert_eq!(value(&arguments, "-c:v"), Some("copy"));
        assert_eq!(value(&arguments, "-c:a"), Some("copy"));
        assert_eq!(value(&arguments, "-vf"), None);
    }

    #[test]
    fn paths_are_single_arguments() {
        let options = options(Container::Mp4, VideoCodec::H264);
        let arguments = arguments(&options, &source("h264", None));
        assert_eq!(value(&arguments, "-i"), options.input.to_str());
        assert_eq!(arguments.last().map(String::as_str), Some("out.part"));
    }

    #[test]
    fn reads_the_streams_ffmpeg_lists() {
        let listing = r"Input #0, matroska,webm, from 'a: b.mkv':
  Metadata:
    title           : Stream #0:9: Video: not a stream
  Duration: 00:00:01.01, start: 0.000000, bitrate: 2128 kb/s
  Stream #0:0: Video: mjpeg (Baseline), yuvj444p(pc), 64x64, 90k tbr (attached pic)
  Stream #0:1[0x1](und): Video: hevc (Main 10), yuv420p10le(tv, bt2020nc/bt2020/smpte2084), 320x240, 30 fps
  Stream #0:2(ger): Audio: ac3, 44100 Hz, 5.1(side), fltp, 448 kb/s (default)
  Stream #0:3: Audio: dts (dca) (DTS), 44100 Hz, mono, fltp, 1411 kb/s
  Stream #0:4: Audio: pcm_s16le, 48000 Hz, 3 channels, s16, 2304 kb/s
  Stream #0:5: Subtitle: ass (ssa)
  Stream #0:5: Subtitle: ass (ssa)
  Stream #0:6: Attachment: ttf";
        let lines: Vec<_> = listing.lines().map(str::to_owned).collect();
        let expected = Source {
            video: Some(Video { codec: "hevc".into(), hdr: Some("smpte2084") }),
            audio: vec![("ac3".into(), 6), ("dts".into(), 1), ("pcm_s16le".into(), 3)],
            subtitles: vec![(5, "ass".into())],
        };
        assert_eq!(Source::parse(&lines), Some(expected));
        assert_eq!(Source::parse(&["Error opening input files: Invalid data".to_owned()]), None);
    }

    #[test]
    fn never_reports_more_than_all_of_it() {
        assert_eq!(fraction(5_000_000, 10.0), 0.5);
        assert_eq!(fraction(20_000_000, 10.0), 1.0);
        assert_eq!(fraction(-23_000, 10.0), 0.0);
        for unknown in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(fraction(5_000_000, unknown), 0.0);
        }
    }

    #[test]
    fn says_what_went_wrong() {
        let lines = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
        let full = lines("[out#0/mp4 @ 01] Error writing trailer: No space left on device\nConversion failed!");
        assert_eq!(reason(&full), "There is not enough space on the drive.");
        let encoder = lines("[vost#0:0 @ 01] [enc:x @ 02] Error while opening encoder\nConversion failed!");
        assert_eq!(reason(&encoder), "Error while opening encoder");
        let denied = write_error(Path::new("a.mp4"), &io::ErrorKind::PermissionDenied.into());
        assert_eq!(denied, "Could not write a.mp4: you are not allowed to write to that folder.");
    }
}
