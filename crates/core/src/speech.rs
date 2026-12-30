//! Subtitles made from what is said in a video.
//!
//! ffmpeg decodes the sound and `speech.exe`, built from `scripts/speech.cpp`, turns it into text with whisper.cpp: on the graphics card, or on the processor where that does not work. The network it needs is a large file that is downloaded once.
//!
//! What has been understood is kept for each video, along with which parts of it are done, so that the work can stop at any time and go on later.

use std::{
    cmp::Reverse,
    env, fs,
    io::{BufRead, BufReader, Read},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};

use crate::{ffmpeg, paths, update};

/// The network, from a release of our own that `.github/workflows/speech-model.yml` has filled.
const MODEL: &str = "ggml-small-q8_0.bin";
const MODEL_HASH: &str = "49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f";
pub const MODEL_SIZE: u64 = 264_464_607;

/// How many letters fit into two lines.
const LONGEST: usize = 84;
/// Nobody can read a shorter one, in milliseconds.
const SHORTEST: u64 = 1000;
/// Gaps up to this length are not worth starting the programs for, in milliseconds.
const NOTHING: u64 = 1000;
/// How far the work may be behind the player before it starts again at the player's place, in milliseconds.
const NEAR: u64 = 90_000;

fn folder(name: &str) -> PathBuf {
    env::var_os("LOCALAPPDATA").map_or_else(env::temp_dir, PathBuf::from).join("Karfunkel").join(name)
}

fn model() -> PathBuf {
    folder("speech").join(MODEL)
}

fn arriving() -> PathBuf {
    folder("speech").join(format!("{MODEL}.part"))
}

/// Whether this processor has what `speech.exe` was built for. Every one that is quick enough does.
pub fn supported() -> bool {
    is_x86_feature_detected!("avx2")
        && is_x86_feature_detected!("fma")
        && is_x86_feature_detected!("f16c")
        && is_x86_feature_detected!("bmi2")
}

/// Whether the network has been downloaded.
pub fn has_model() -> bool {
    fs::metadata(model()).is_ok_and(|file| file.len() == MODEL_SIZE)
}

/// Downloads the network and returns once it is there, or `cancelled` is set.
pub fn download(cancelled: &AtomicBool) -> Result<()> {
    let url = format!("{}/download/speech-1/{MODEL}", update::RELEASES);
    let partial = arriving();
    fs::create_dir_all(folder("speech"))?;
    let result = update::fetch(&url, &partial, MODEL_SIZE, MODEL_HASH, cancelled)
        .and_then(|()| fs::rename(&partial, model()).context("could not keep the download"));
    if result.is_err() {
        let _ = fs::remove_file(&partial);
    }
    result
}

/// How much of the network has arrived, from 0 to 1.
pub fn downloaded() -> f32 {
    update::arrived(&arriving(), MODEL_SIZE)
}

/// One subtitle. Times are in milliseconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Cue {
    start: u64,
    end: u64,
    text: String,
}

/// What has been understood of one video so far.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Record {
    /// What is spoken, as in `de`.
    language: Option<String>,
    /// The parts that are done, in order and without touching each other.
    done: Vec<(u64, u64)>,
    /// In order.
    cues: Vec<Cue>,
}

impl Record {
    fn read(file: &Path) -> Option<Self> {
        serde_json::from_slice(&fs::read(file).ok()?).ok()
    }

    /// Writes itself and the subtitles beside it.
    fn write(&self, file: &Path) -> Result<()> {
        for (file, content) in
            [(file.with_extension("srt"), self.subtitles()), (file.into(), serde_json::to_string(self)?)]
        {
            // The player may read it at any moment.
            let partial = file.with_extension("part");
            fs::write(&partial, content)?;
            // A virus scanner may be reading it right now.
            let mut tries = 0;
            while let Err(error) = fs::rename(&partial, &file) {
                tries += 1;
                ensure!(tries < 20, error);
                thread::sleep(Duration::from_millis(50));
            }
        }
        Ok(())
    }

    fn add(&mut self, cue: Cue) {
        let at = self.cues.partition_point(|other| other.start <= cue.start);
        self.cues.insert(at, cue);
    }

    fn finish(&mut self, start: u64, end: u64) {
        self.done.push((start, end));
        self.done.sort_unstable();
        self.done.dedup_by(|next, last| {
            let touches = next.0 <= last.1;
            if touches {
                last.1 = last.1.max(next.1);
            }
            touches
        });
    }

    /// The part to do next: the first one after `position`, else the first one before it.
    fn missing(&self, position: u64, length: u64) -> Option<(u64, u64)> {
        let starts = std::iter::once(0).chain(self.done.iter().map(|done| done.1));
        let ends = self.done.iter().map(|done| done.0).chain([length]);
        let gaps: Vec<_> = starts.zip(ends).filter(|(start, end)| *end > start + NOTHING).collect();
        match gaps.iter().find(|gap| gap.1 > position + NOTHING) {
            Some(&(start, end)) => Some((start.max(position), end)),
            None => gaps.first().copied(),
        }
    }

    /// As an SRT file.
    fn subtitles(&self) -> String {
        let time = |time: u64| {
            let (seconds, rest) = (time / 1000, time % 1000);
            format!("{:02}:{:02}:{:02},{rest:03}", seconds / 3600, seconds / 60 % 60, seconds % 60)
        };
        let mut text = String::new();
        for (index, cue) in self.cues.iter().enumerate() {
            let next = self.cues.get(index + 1).map_or(u64::MAX, |next| next.start);
            let end = cue.end.max(cue.start + SHORTEST).min(next.max(cue.end));
            text += &format!("{}\n{} --> {}\n{}\n\n", index + 1, time(cue.start), time(end), cue.text);
        }
        text
    }
}

/// How much room a letter takes. Chinese, Japanese and Korean ones are about twice as wide.
fn width(letter: char) -> usize {
    if matches!(letter, '\u{1100}'..='\u{11ff}' | '\u{2e80}'..='\u{d7a3}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ff60}')
    {
        2
    } else {
        1
    }
}

/// Divides what is too long for one subtitle into parts of about the same length, if possible behind a comma or the like. The time is shared out by length.
fn split(cue: Cue) -> Vec<Cue> {
    let text = cue.text.trim();
    let total: usize = text.chars().map(width).sum();
    if total == 0 {
        return Vec::new();
    }
    if total <= LONGEST {
        return vec![Cue { text: text.into(), ..cue }];
    }
    let goal = total / total.div_ceil(LONGEST);
    let mut before = 0;
    let mut places = Vec::new();
    let mut letters = text.char_indices().peekable();
    while let Some((_, letter)) = letters.next() {
        before += width(letter);
        let Some(&(at, next)) = letters.peek() else { break };
        // Between words, and between letters where words have no spaces.
        if next == ' ' || (width(letter) == 2 && next.is_alphanumeric()) {
            let pause = !letter.is_alphanumeric();
            places.push((before.abs_diff(goal) + if pause { 0 } else { 15 }, before, at));
        }
    }
    let Some(&(_, before, at)) = places.iter().filter(|place| place.1 <= LONGEST).min().or(places.iter().min()) else {
        return vec![Cue { text: text.into(), ..cue }];
    };
    let middle = cue.start + (cue.end - cue.start) * before as u64 / total as u64;
    let first = Cue { start: cue.start, end: middle, text: text[..at].trim().into() };
    let rest = split(Cue { start: middle, end: cue.end, text: text[at..].into() });
    std::iter::once(first).chain(rest).collect()
}

/// What to make subtitles of.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub video: PathBuf,
    /// The file with the sound, which is the video or one beside it.
    pub sound: PathBuf,
    /// The number of the sound's stream in that file, as ffmpeg counts.
    pub stream: i64,
    /// In seconds.
    pub duration: f64,
    /// What is spoken, as in `de`. Without it, it is recognised.
    pub language: Option<String>,
    /// Into English.
    pub translate: bool,
}

/// Subtitles made earlier or being made.
#[derive(Clone, Debug, PartialEq)]
pub struct Subtitles {
    pub file: PathBuf,
    /// The language they are in, as in `de`.
    pub language: String,
}

/// Results belong to a file by its name and size, so it can move to another folder.
fn key(video: &Path) -> Result<String> {
    let name = video.file_name().context("no file name")?.to_string_lossy().to_lowercase();
    let hash = update::sha256(&mut format!("{name}\n{}", fs::metadata(video)?.len()).as_bytes())?;
    Ok(update::hex(&hash[..16]))
}

impl Request {
    fn record(&self) -> Result<PathBuf> {
        let which = if self.translate { "-en" } else { "" };
        // A sound file of its own has its own numbers.
        let source = if self.sound == self.video { String::new() } else { format!("-{}", key(&self.sound)?) };
        Ok(folder("subtitles").join(format!("{}{source}-{}{which}.json", key(&self.video)?, self.stream)))
    }
}

/// The subtitles that were made of this video before, the newest first.
pub fn kept(video: &Path) -> Vec<Subtitles> {
    let Ok(key) = key(video) else { return Vec::new() };
    let files = fs::read_dir(folder("subtitles")).into_iter().flatten().flatten().map(|file| file.path());
    let mut kept: Vec<_> = files
        .filter(|file| file.extension().is_some_and(|extension| extension == "json"))
        .filter(|file| file.file_name().is_some_and(|name| name.to_string_lossy().starts_with(&key)))
        .filter_map(|file| {
            let record = Record::read(&file).filter(|record| !record.cues.is_empty())?;
            Some(describe(&file, &record))
        })
        .filter(|subtitles| subtitles.file.exists())
        .collect();
    kept.sort_by_cached_key(|subtitles| Reverse(fs::metadata(&subtitles.file).and_then(|file| file.modified()).ok()));
    kept
}

fn describe(record: &Path, content: &Record) -> Subtitles {
    let translated = record.file_stem().is_some_and(|name| name.to_string_lossy().ends_with("-en"));
    let language = if translated { "en".into() } else { content.language.clone().unwrap_or_default() };
    Subtitles { file: record.with_extension("srt"), language }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    /// How much of the video is done, from 0 to 1.
    Running(f32),
    /// The subtitles have grown. These parts of the video are done, in seconds.
    Text(Subtitles, Vec<(f64, f64)>),
    /// All of it is done. There are no subtitles if nobody speaks.
    Done(Option<Subtitles>),
    Cancelled,
    Failed(String),
}

/// Work on the subtitles of one video. Dropping it ends the work without waiting for it; what is done has been written already.
pub struct Job {
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    /// Where the player is, in milliseconds.
    position: AtomicU64,
    cancelled: AtomicBool,
    programs: Mutex<Vec<Child>>,
}

impl Shared {
    fn programs(&self) -> MutexGuard<'_, Vec<Child>> {
        self.programs.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    fn end_programs(&self) {
        for program in &mut *self.programs() {
            let _ = program.kill();
        }
    }
}

impl Job {
    /// Begins at `position` in seconds, and goes on with what comes before it. `on_progress` runs on the job's thread and ends with exactly one `Done`, `Cancelled` or `Failed`.
    pub fn start(request: Request, position: f64, on_progress: impl Fn(Progress) + Send + 'static) -> Result<Self> {
        ensure!(request.duration.is_finite() && request.duration > 0., "the length is unknown");
        let shared = Arc::<Shared>::default();
        shared.position.store(milliseconds(position), Ordering::Relaxed);
        thread::Builder::new().name("speech".into()).spawn({
            let shared = shared.clone();
            move || {
                let result = work(&request, &shared, &on_progress);
                on_progress(match result {
                    _ if shared.cancelled() => Progress::Cancelled,
                    Ok(subtitles) => Progress::Done(subtitles),
                    Err(error) => Progress::Failed(format!("{error:#}")),
                });
            }
        })?;
        Ok(Self { shared })
    }

    /// Says where the player is, in seconds. Subtitles are needed there first.
    pub fn follow(&self, position: f64) {
        self.shared.position.store(milliseconds(position), Ordering::Relaxed);
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Ordering::Relaxed);
        // While they are being started, this has to wait, and the interface must not.
        let shared = self.shared.clone();
        thread::spawn(move || shared.end_programs());
    }
}

fn milliseconds(seconds: f64) -> u64 {
    (seconds * 1000.) as u64
}

/// The job's thread.
fn work(request: &Request, shared: &Shared, on_progress: &impl Fn(Progress)) -> Result<Option<Subtitles>> {
    // The graphics card's driver has let us down once, so it would again.
    static NO_GRAPHICS: AtomicBool = AtomicBool::new(false);

    let file = request.record()?;
    fs::create_dir_all(folder("subtitles"))?;
    let mut record = Record::read(&file).unwrap_or_default();
    if request.language.is_some() && record.language != request.language {
        // The user knows better than what was recognised before.
        record = Record { language: request.language.clone(), ..Record::default() };
    }
    let length = milliseconds(request.duration);
    let position = || shared.position.load(Ordering::Relaxed);
    let result = |record: &Record| (!record.cues.is_empty()).then(|| describe(&file, record));
    while let Some((start, end)) = record.missing(position(), length) {
        let graphics = !NO_GRAPHICS.load(Ordering::Relaxed);
        let mut reached = start;
        let mut new_text = false;
        let finished = listen(request, (start, end), graphics, shared, |line| {
            match line {
                Line::Language(language) => {
                    record.language = Some(language.into());
                    return None;
                }
                Line::Text(from, to, text) => {
                    let cue = Cue { start: start + from, end: start + to, text: text.into() };
                    split(cue).into_iter().for_each(|cue| record.add(cue));
                    new_text = true;
                    // Its part only counts as done with the next `done`. Stopping here would make it come again.
                    return None;
                }
                Line::Done(time) => {
                    reached = (start + time).min(end);
                    record.finish(start, reached);
                    let written = record.write(&file).context("could not keep the subtitles");
                    if let Err(error) = written {
                        return Some(Err(error));
                    }
                    let done: u64 = record.done.iter().map(|done| done.1 - done.0).sum();
                    on_progress(Progress::Running((done as f32 / length as f32).min(1.)));
                    if std::mem::take(&mut new_text)
                        && let Some(subtitles) = result(&record)
                    {
                        let seconds = |time: u64| time as f64 / 1000.;
                        let done = record.done.iter().map(|done| (seconds(done.0), seconds(done.1))).collect();
                        on_progress(Progress::Text(subtitles, done));
                    }
                }
            }
            // The player has jumped to where there is nothing yet.
            let next = record.missing(position(), length);
            next.is_some_and(|(next, _)| next < start || next > reached + NEAR).then_some(Ok(()))
        });
        if shared.cancelled() {
            break;
        }
        match finished {
            Ok(true) => {
                record.finish(start, end);
                record.write(&file).context("could not keep the subtitles")?;
            }
            Ok(false) => {}
            Err(error) if graphics && error.is::<SpeechFailed>() => {
                log::warn!("speech: going on without the graphics card: {error:#}");
                NO_GRAPHICS.store(true, Ordering::Relaxed);
            }
            Err(error) => {
                // After a power cut it can have the right size and the wrong content. The next start then downloads it again.
                if error.downcast_ref::<SpeechFailed>().is_some_and(|failed| failed.0 == "Could not load the model") {
                    let _ = fs::remove_file(model());
                }
                return Err(error);
            }
        }
    }
    Ok(result(&record))
}

/// `speech.exe` has ended with this as its last message.
#[derive(Debug)]
struct SpeechFailed(String);

impl std::fmt::Display for SpeechFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "speech.exe: {}", self.0)
    }
}

impl std::error::Error for SpeechFailed {}

/// What `speech.exe` says. Times are in milliseconds from where the sound starts.
#[derive(Debug, PartialEq)]
enum Line<'a> {
    Language(&'a str),
    Text(u64, u64, &'a str),
    Done(u64),
}

impl<'a> Line<'a> {
    fn read(line: &'a str) -> Option<Self> {
        let mut parts = line.trim_end_matches(['\r', '\n']).splitn(4, '\t');
        let kind = parts.next()?;
        let first = parts.next()?;
        match kind {
            "language" => Some(Self::Language(first)),
            "text" => Some(Self::Text(first.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?)),
            "done" => Some(Self::Done(first.parse().ok()?)),
            _ => None,
        }
    }
}

/// Turns the sound between two times in milliseconds into text. `on_line` ends it by returning something. The result says whether it has come to the end.
fn listen(
    request: &Request,
    (start, end): (u64, u64),
    graphics: bool,
    shared: &Shared,
    mut on_line: impl FnMut(Line) -> Option<Result<()>>,
) -> Result<bool> {
    let seconds = |time: u64| format!("{}.{:03}", time / 1000, time % 1000);
    let mut decoder = ffmpeg::command();
    decoder
        .args(["-v", "error", "-ss", &seconds(start), "-t", &seconds(end - start), "-i"])
        .arg(&request.sound)
        .args(["-map", &format!("0:{}", request.stream), "-vn", "-sn", "-dn"])
        // Silence where the sound has gaps, so that the times stay right.
        .args(["-af", "aresample=16000:async=1:first_pts=0", "-ac", "1", "-f", "f32le", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let model = model();
    let mut speech = Command::new(paths::runtime_dir().join("speech.exe"));
    speech
        // The program only understands simple names, while the user's folder can have any.
        .current_dir(model.parent().context("no folder")?)
        .args([
            MODEL,
            request.language.as_deref().unwrap_or("auto"),
            if request.translate { "translate" } else { "transcribe" },
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW.0 | BELOW_NORMAL_PRIORITY_CLASS.0);
    if !graphics {
        speech.env("GGML_DISABLE_VULKAN", "1");
    }

    let (stdout, decoder_errors, speech_errors) = {
        let mut programs = shared.programs();
        if shared.cancelled() {
            return Ok(false);
        }
        let mut decoder = ffmpeg::spawn(&mut decoder).context("could not start ffmpeg")?;
        let sound = decoder.stdout.take().context("no pipe")?;
        let decoder_errors = last_line(decoder.stderr.take());
        programs.push(decoder);
        let mut speech = ffmpeg::spawn(speech.stdin(sound)).context("could not start speech.exe")?;
        let pipes = (speech.stdout.take().context("no pipe")?, decoder_errors, last_line(speech.stderr.take()));
        programs.push(speech);
        pipes
    };
    // Our end of the pipe between the two. While it is open, neither notices that the other has ended.
    drop(speech);

    let mut stopped = None;
    let mut lines = BufReader::new(stdout);
    let mut line = Vec::new();
    while stopped.is_none() && lines.read_until(b'\n', &mut line).unwrap_or(0) > 0 {
        if let Some(line) = Line::read(&String::from_utf8_lossy(&line)) {
            stopped = on_line(line);
        }
        line.clear();
    }
    if stopped.is_some() {
        shared.end_programs();
    }
    drop(lines);
    // They have closed their pipes, so they are ending.
    let (decoder_error, speech_error) =
        (decoder_errors.join().unwrap_or_default(), speech_errors.join().unwrap_or_default());
    let mut programs = std::mem::take(&mut *shared.programs());
    let mut succeeded = programs.iter_mut().map(|program| program.wait().is_ok_and(|status| status.success()));
    let (decoded, understood) = (succeeded.next() == Some(true), succeeded.next() == Some(true));
    if let Some(stopped) = stopped {
        return stopped.map(|()| false);
    }
    if shared.cancelled() {
        return Ok(false);
    }
    if !understood {
        bail!(SpeechFailed(speech_error));
    }
    // ffmpeg calls it a success when a network drive goes away in the middle.
    ensure!(decoded && !decoder_error.contains("Error during demuxing"), "ffmpeg: {decoder_error}");
    Ok(true)
}

/// Reads to the end, so that the program never waits for us, and keeps the last line.
fn last_line(pipe: Option<impl Read + Send + 'static>) -> JoinHandle<String> {
    thread::spawn(move || {
        let mut last = String::new();
        let mut pipe = pipe.map(BufReader::new);
        let mut line = Vec::new();
        while pipe.as_mut().is_some_and(|pipe| pipe.read_until(b'\n', &mut line).is_ok_and(|length| length > 0)) {
            let text = String::from_utf8_lossy(&line);
            if !text.trim().is_empty() {
                last = text.trim().into();
            }
            line.clear();
        }
        last
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(start: u64, end: u64, text: &str) -> Cue {
        Cue { start, end, text: text.into() }
    }

    #[test]
    fn begins_at_the_player_and_does_the_rest_later() {
        let mut record = Record::default();
        assert_eq!(record.missing(60_000, 100_000), Some((60_000, 100_000)));
        record.finish(60_000, 80_000);
        assert_eq!(record.missing(65_000, 100_000), Some((80_000, 100_000)));
        assert_eq!(record.missing(20_000, 100_000), Some((20_000, 60_000)), "the player went back");
        record.finish(80_000, 100_000);
        assert_eq!(record.done, [(60_000, 100_000)]);
        assert_eq!(record.missing(65_000, 100_000), Some((0, 60_000)));
        record.finish(0, 59_500);
        assert_eq!(record.missing(65_000, 100_000), None, "half a second is not worth it");
        assert_eq!(Record::default().missing(99_900, 100_000), Some((0, 100_000)));
        assert_eq!(Record::default().missing(500_000, 100_000), Some((0, 100_000)));
    }

    #[test]
    fn long_sentences_become_several_subtitles() {
        let long = "Als er am nächsten Morgen aufwachte, war das Haus leer, die Fenster standen offen, und niemand im ganzen Dorf konnte ihm sagen, wohin die anderen gegangen waren.";
        let parts = split(cue(1000, 9000, long));
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].text, "Als er am nächsten Morgen aufwachte, war das Haus leer, die Fenster standen offen,");
        assert_eq!((parts[0].start, parts[1].end), (1000, 9000));
        assert!(parts[0].end == parts[1].start && (4000..6000).contains(&parts[0].end), "{parts:?}");
        assert_eq!(parts.iter().map(|part| &*part.text).collect::<Vec<_>>().join(" "), long);

        assert_eq!(split(cue(0, 900, "  Ja. ")), [cue(0, 900, "Ja.")]);
        assert_eq!(split(cue(0, 900, "  ")), []);
        let chinese = "他第二天早上醒来的时候房子里空无一人窗户都开着整个村子里没有人能告诉他其他人都去了哪里所以他决定自己去找他们";
        let parts = split(cue(0, 8000, chinese));
        assert_eq!(parts.len(), 2);
        assert_eq!(parts.iter().map(|part| &*part.text).collect::<String>(), chinese);
        assert_eq!(split(cue(0, 8000, &"a".repeat(200))).len(), 1, "one long word stays");
    }

    #[test]
    fn subtitles_stay_long_enough_and_never_overlap() {
        let mut record = Record::default();
        for cue in [cue(3_661_500, 3_661_700, "Last"), cue(0, 300, "First"), cue(700, 1500, "Second")] {
            record.add(cue);
        }
        let expected = "1\n00:00:00,000 --> 00:00:00,700\nFirst\n\n2\n00:00:00,700 --> 00:00:01,700\nSecond\n\n3\n01:01:01,500 --> 01:01:02,500\nLast\n\n";
        assert_eq!(record.subtitles(), expected);
    }

    #[test]
    fn reads_what_the_program_says() {
        assert_eq!(
            Line::read("text\t1200\t3400\t Größe\tmit Tab\r\n"),
            Some(Line::Text(1200, 3400, " Größe\tmit Tab"))
        );
        assert_eq!(Line::read("language\tde\n"), Some(Line::Language("de")));
        assert_eq!(Line::read("done\t30000\n"), Some(Line::Done(30000)));
        for broken in ["", "text\t1", "text\ta\tb\tc", "done\t-1", "ggml_vulkan: Found 1 device"] {
            assert_eq!(Line::read(broken), None, "{broken}");
        }
    }
}
