//! Finding the intro of an episode: the part whose sound its neighbours have as well.
//!
//! The fingerprint follows J. Haitsma and T. Kalker, "A Highly Robust Audio Fingerprinting System" (ISMIR 2002): 32 bits say for a short piece of sound how the differences between neighbouring frequency bands are changing. Another encoder or loudness flips few of them. Our ffmpeg decodes the sound.

use std::{
    cmp::Reverse,
    env,
    f32::consts::PI,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{BufRead, BufReader, Read},
    ops::Range,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

use anyhow::{Context as _, Result, bail, ensure};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};

use crate::ffmpeg;

/// Samples per second.
const RATE: usize = 8000;
/// Samples that one piece of sound covers, and how far apart the pieces are.
const WINDOW: usize = 2048;
const STEP: usize = 256;
/// How many pieces back a piece is compared with.
const LAG: usize = 4;
/// The frequencies in hertz that count. Every encoder keeps them.
const FREQUENCIES: Range<f32> = 300.0..3000.0;
const BANDS: usize = 33;

/// Where intros are looked for: in so many seconds, and in this part of the episode.
const SEARCHED: f64 = 600.;
const SEARCHED_PART: f64 = 0.25;
/// How long an intro is, in seconds.
const LENGTH: Range<f64> = 15.0..120.0;
/// Without the word "episode" or the like, files with more seconds than this are films.
const FILM: f64 = 75. * 60.;

/// How many neighbours are looked at, at most, whether they can be read or not. Two have to agree if there is more than one.
const NEIGHBOURS: usize = 3;
/// How many fingerprints are kept, each up to 75 KB.
const KEPT: usize = 500;

/// Looks for the intro of a file in the background. Dropping it stops that.
pub struct Search(Arc<AtomicBool>);

impl Search {
    /// `on_found` gets the intro in seconds and runs on a thread of its own, or not at all.
    pub fn start(file: PathBuf, on_found: impl FnOnce(Range<f64>) + Send + 'static) -> Self {
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancelled);
        thread::spawn(move || {
            // SAFETY: the handle always stands for the running thread.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
            match find(&file, &cache_dir(), &flag) {
                Ok(Some(intro)) if !flag.load(Ordering::Relaxed) => on_found(intro),
                Ok(_) => {}
                Err(error) => log::info!("intros: {error:#}"),
            }
        });
        Self(cancelled)
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn cache_dir() -> PathBuf {
    env::var_os("LOCALAPPDATA").map_or_else(env::temp_dir, PathBuf::from).join(r"Karfunkel\intros")
}

/// The intro of `file` in seconds, if its folder has other episodes. Fingerprints are kept in `cache`.
pub fn find(file: &Path, cache: &Path, cancelled: &AtomicBool) -> Result<Option<Range<f64>>> {
    let folder = fs::read_dir(file.parent().context("no folder")?)?;
    let neighbours = neighbours(file, folder.flatten().map(|entry| entry.path()));
    if neighbours.is_empty() {
        return Ok(None);
    }
    let this = Sound::of(file, cache, cancelled)?;
    let only_one = neighbours.len() == 1;
    let mut found: Vec<Range<f64>> = Vec::new();
    for (path, named) in neighbours.into_iter().take(NEIGHBOURS) {
        if !named && this.duration > FILM {
            continue;
        }
        let other = match Sound::of(&path, cache, cancelled) {
            Ok(other) => other,
            Err(_) if cancelled.load(Ordering::Relaxed) => return Ok(None),
            Err(error) => {
                log::info!("intros: {error:#}");
                continue;
            }
        };
        if !named && other.duration > FILM {
            continue;
        }
        if let Some(common) = common(&this.pieces, &other.pieces) {
            let agreed = found.iter().map(|one| one.start.max(common.start)..one.end.min(common.end));
            if let Some(intro) = agreed.into_iter().find(|both| LENGTH.contains(&(both.end - both.start))) {
                return Ok(Some(intro));
            }
            found.push(common);
        }
    }
    Ok(found.pop().filter(|_| only_one))
}

/// Which of `files` are other episodes of the same series, nearest first, and whether their names say so for certain.
fn neighbours(file: &Path, files: impl Iterator<Item = PathBuf>) -> Vec<(PathBuf, bool)> {
    let mut neighbours: Vec<_> = files
        // Leaves out subtitles, pictures and the like.
        .filter(|other| other.extension() == file.extension())
        .filter_map(|other| {
            let (this, number, named) = episodes(&name(file)?, &name(&other)?)?;
            Some((this.abs_diff(number), Reverse(number), other, named))
        })
        .collect();
    neighbours.sort();
    // The same episode twice would agree with itself.
    neighbours.dedup_by_key(|(_, number, ..)| *number);
    neighbours.into_iter().map(|(_, _, path, named)| (path, named)).collect()
}

fn name(path: &Path) -> Option<Vec<char>> {
    Some(path.file_stem()?.to_str()?.to_lowercase().chars().collect())
}

/// The numbers of two episodes if the names first differ in them, and whether a word before says that they are episodes.
fn episodes(a: &[char], b: &[char]) -> Option<(u32, u32, bool)> {
    let same = a.iter().zip(b).take_while(|(a, b)| a == b).count();
    let start = a[..same].iter().rposition(|c| !c.is_ascii_digit()).map_or(0, |last| last + 1);
    let number = |name: &[char]| {
        let digits: String = name[start..].iter().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse::<u32>().ok().filter(|_| digits.len() <= 4)
    };
    let (one, other) = (number(a)?, number(b)?);
    if one == other {
        return None;
    }
    let before = &a[..start];
    let word_end = before.iter().rposition(|c| c.is_alphanumeric()).map_or(0, |last| last + 1);
    let word_start = before[..word_end].iter().rposition(|c| !c.is_alphabetic()).map_or(0, |last| last + 1);
    let word: String = before[word_start..word_end].iter().collect();
    match word.as_str() {
        // "1x02"
        "x" if word_end == start && word_start > 0 && before[word_start - 1].is_ascii_digit() => {
            Some((one, other, true))
        }
        "e" | "ep" | "eps" | "episode" | "folge" => Some((one, other, true)),
        "s" | "season" | "staffel" | "part" | "teil" | "pt" | "cd" | "dvd" | "disc" | "disk" => None,
        // Years belong to films.
        _ if (1900..2100).contains(&one) && (1900..2100).contains(&other) => None,
        _ => Some((one, other, false)),
    }
}

/// The beginning of a file.
struct Sound {
    /// The length of the whole file in seconds.
    duration: f64,
    pieces: Vec<u32>,
}

impl Sound {
    fn of(file: &Path, cache: &Path, cancelled: &AtomicBool) -> Result<Self> {
        let kept = kept_at(file, cache).with_context(|| file.display().to_string())?;
        if let Some(sound) = fs::read(&kept).ok().and_then(|bytes| Self::from_bytes(&bytes)) {
            return Ok(sound);
        }
        let (duration, samples) = decode(file, cancelled).with_context(|| file.display().to_string())?;
        let sound = Self { duration, pieces: fingerprint(&samples) };
        // ffmpeg calls it a success when a network drive goes away in the middle.
        if samples.len() >= searched(duration)
            && let Err(error) = sound.keep(&kept)
        {
            log::warn!("intros: {}: {error}", kept.display());
        }
        Ok(sound)
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (duration, pieces) = bytes.split_first_chunk()?;
        let (pieces, []) = pieces.as_chunks() else { return None };
        Some(Self {
            duration: f64::from_le_bytes(*duration),
            pieces: pieces.iter().map(|piece| u32::from_le_bytes(*piece)).collect(),
        })
    }

    fn keep(&self, path: &Path) -> std::io::Result<()> {
        let Some(directory) = path.parent() else { return Ok(()) };
        fs::create_dir_all(directory)?;
        let mut kept: Vec<_> = fs::read_dir(directory)?
            .flatten()
            .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
            .collect();
        kept.sort_by_key(|(written, _)| Reverse(*written));
        for (_, old) in kept.iter().skip(KEPT - 1) {
            let _ = fs::remove_file(old);
        }
        let mut bytes = self.duration.to_le_bytes().to_vec();
        bytes.extend(self.pieces.iter().flat_map(|piece| piece.to_le_bytes()));
        // Another window may be reading or writing the same one.
        let unfinished = path.with_extension(std::process::id().to_string());
        fs::write(&unfinished, bytes)?;
        fs::rename(unfinished, path)
    }
}

/// Where the fingerprint of a file is kept.
fn kept_at(file: &Path, cache: &Path) -> std::io::Result<PathBuf> {
    let metadata = fs::metadata(file)?;
    let mut hasher = DefaultHasher::new();
    // The number changes with the fingerprint's method.
    (1, file, metadata.len(), metadata.modified().ok()).hash(&mut hasher);
    Ok(cache.join(format!("{:016x}", hasher.finish())))
}

/// How many samples to search in a file of so many seconds.
fn searched(duration: f64) -> usize {
    ((duration * SEARCHED_PART).min(SEARCHED) * RATE as f64) as usize
}

/// The file's length in seconds, and the sound of the part to search.
fn decode(file: &Path, cancelled: &AtomicBool) -> Result<(f64, Vec<i16>)> {
    let mut command = ffmpeg::command();
    command
        .args(["-nostats", "-threads", "1", "-i"])
        .arg(file)
        // Sound that starts late is filled up with silence, so that the times are the video's.
        .args(["-map", "0:a:0", "-af", "aresample=async=1:first_pts=0", "-ac", "1", "-ar", &RATE.to_string()])
        .args(["-f", "s16le", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = ffmpeg::spawn(&mut command)?;
    let (mut stdout, stderr) = (child.stdout.take().context("no output")?, child.stderr.take().context("no messages")?);
    let (sender, duration) = mpsc::channel();
    // Read to the end, or ffmpeg would wait once the pipe is full.
    thread::spawn(move || {
        for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
            if let Some(duration) = duration_in(&String::from_utf8_lossy(&line)) {
                let _ = sender.send(duration);
            }
        }
    });
    // Comes before the first sound, or never if the file cannot be read.
    let Ok(Some(duration)) = duration.recv() else {
        let _ = child.kill();
        let _ = child.wait();
        bail!("no length");
    };
    let wanted = searched(duration) * 2;
    let mut bytes = Vec::with_capacity(wanted);
    let mut buffer = [0; 1 << 16];
    let mut ended = false;
    while !ended && bytes.len() < wanted && !cancelled.load(Ordering::Relaxed) {
        let read = stdout.read(&mut buffer)?;
        bytes.extend_from_slice(&buffer[..read]);
        ended = read == 0;
    }
    if !ended {
        let _ = child.kill();
    }
    let status = child.wait()?;
    ensure!(!cancelled.load(Ordering::Relaxed), "cancelled");
    ensure!(!ended || status.success(), "the sound cannot be read");
    Ok((duration, bytes.as_chunks().0.iter().map(|sample| i16::from_le_bytes(*sample)).collect()))
}

/// Reads `  Duration: 00:23:41.09, start: …`. The inner `None` stands for `N/A`, as recordings of live streams have it.
fn duration_in(line: &str) -> Option<Option<f64>> {
    let time = line.trim_start().strip_prefix("Duration: ")?.split(',').next()?;
    Some(time.split(':').try_fold(0., |sum, part| Some(sum * 60. + part.parse::<f64>().ok()?)))
}

/// One number for each piece of sound; 0 where there is nothing to hear or nothing changes.
fn fingerprint(samples: &[i16]) -> Vec<u32> {
    let window: Vec<f32> = (0..WINDOW).map(|n| 0.5 - 0.5 * (2. * PI * n as f32 / WINDOW as f32).cos()).collect();
    let turns: Vec<(f32, f32)> = (0..WINDOW / 2).map(|n| (-2. * PI * n as f32 / WINDOW as f32).sin_cos()).collect();
    let edges: Vec<usize> = (0..=BANDS)
        .map(|band| FREQUENCIES.start * (FREQUENCIES.end / FREQUENCIES.start).powf(band as f32 / BANDS as f32))
        .map(|frequency| (frequency * WINDOW as f32 / RATE as f32).round() as usize)
        .collect();
    let bands: Vec<[f32; BANDS]> = samples
        .windows(WINDOW)
        .step_by(STEP)
        .map(|piece| {
            let mut wave: Vec<_> = piece.iter().zip(&window).map(|(s, w)| (f32::from(*s) * w, 0.)).collect();
            transform(&mut wave, &turns);
            std::array::from_fn(|band| {
                wave[edges[band]..edges[band + 1]].iter().map(|(re, im)| re * re + im * im).sum::<f32>()
            })
        })
        .collect();
    bands
        .iter()
        .zip(bands.iter().skip(LAG))
        .map(|(before, now)| {
            let loudness = now.iter().sum::<f32>();
            let changes = now.iter().zip(before).map(|(now, before)| (now - before).abs()).sum::<f32>();
            if loudness < SILENCE || changes < loudness * 0.01 {
                return 0;
            }
            (0..BANDS - 1)
                .map(|band| u32::from(now[band] - now[band + 1] > before[band] - before[band + 1]) << band)
                .sum()
        })
        .collect()
}

/// The energy of a tone of about -60 dB.
const SILENCE: f32 = 32. * 32. * (WINDOW * WINDOW) as f32 / 16.;

/// The fast Fourier transform in place, for complex numbers whose count is a power of two. `turns` has sine and cosine of each step around half the circle.
fn transform(wave: &mut [(f32, f32)], turns: &[(f32, f32)]) {
    let count = wave.len();
    for n in 1..count {
        let other = n.reverse_bits() >> (usize::BITS - count.ilog2());
        if n < other {
            wave.swap(n, other);
        }
    }
    let mut half = 1;
    while half < count {
        for block in wave.chunks_exact_mut(2 * half) {
            let (low, high) = block.split_at_mut(half);
            for ((a, b), (sin, cos)) in low.iter_mut().zip(high).zip(turns.iter().step_by(count / 2 / half)) {
                let turned = (b.0 * cos - b.1 * sin, b.0 * sin + b.1 * cos);
                *b = (a.0 - turned.0, a.1 - turned.1);
                *a = (a.0 + turned.0, a.1 + turned.1);
            }
        }
        half *= 2;
    }
}

/// An intro ends so many seconds early. Where somebody speaks while the music fades, the end is found late.
const EARLY: f64 = 1.;
/// So many of the 32 bits may differ on average. Between unrelated sounds it is half of them.
const DIFFERENT: i32 = 8;
/// A common part ends where it gets worse by this much, which is about two seconds of unrelated sound.
const LOST: i32 = 500;
/// The same in pieces.
const LOST_PIECES: usize = 63;
/// How many ways to lay one sound over the other are looked at closely.
const SHIFTS: usize = 64;

/// The longest part of `a` that `b` has as well, in seconds. `None` as well if so much is the same that these are not two episodes.
fn common(a: &[u32], b: &[u32]) -> Option<Range<f64>> {
    let seconds = |pieces: usize| (pieces * STEP) as f64 / RATE as f64;
    let mut shared = vec![false; a.len()];
    let mut longest = 0..0;
    for shift in shifts(a, b) {
        let last = a.len().min(b.len().saturating_add_signed(shift));
        for part in parts(a, b, shift.max(0) as usize..last, shift) {
            if seconds(part.len()) < LENGTH.start {
                continue;
            }
            // It goes on where nobody has looked.
            if part.end + LOST_PIECES > last {
                return None;
            }
            shared[part.clone()].fill(true);
            if part.len() > longest.len() {
                longest = part;
            }
        }
    }
    let all = seconds(shared.iter().filter(|shared| **shared).count());
    // A piece is compared with one before it and reaches beyond its own start, so its middle is where both have it.
    (LENGTH.contains(&all)).then(|| {
        let middle = seconds(LAG) / 2. + (WINDOW / 2) as f64 / RATE as f64;
        seconds(longest.start) + middle..seconds(longest.end) + middle - EARLY
    })
}

/// How far `b` may be behind `a`, in pieces and most likely first: where most halves of their numbers are the same.
fn shifts(a: &[u32], b: &[u32]) -> Vec<isize> {
    let mut votes = vec![0u32; a.len() + b.len()];
    for half in [0, 16] {
        let mut places = vec![Vec::new(); 1 << 16];
        for (place, piece) in b.iter().enumerate().filter(|(_, piece)| **piece != 0) {
            places[(piece >> half) as usize & 0xffff].push(place);
        }
        for (place, piece) in a.iter().enumerate().filter(|(_, piece)| **piece != 0) {
            for other in &places[(piece >> half) as usize & 0xffff] {
                votes[place + b.len() - other] += 1;
            }
        }
    }
    let mut shifts: Vec<usize> = (0..votes.len()).collect();
    shifts.sort_by_key(|shift| Reverse(votes[*shift]));
    shifts.iter().take(SHIFTS).map(|shift| *shift as isize - b.len() as isize).collect()
}

/// The parts of `a` within `range` that are the same in `b`, `shift` pieces earlier.
fn parts(a: &[u32], b: &[u32], range: Range<usize>, shift: isize) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let (mut start, mut end, mut sum, mut best) = (range.start, range.start, 0, 0);
    for place in range {
        let (one, other) = (a[place], b[place.wrapping_add_signed(-shift)]);
        // Silence says nothing.
        sum += if one == 0 || other == 0 { -1 } else { DIFFERENT - (one ^ other).count_ones() as i32 };
        if sum > best {
            (best, end) = (sum, place + 1);
        } else if sum <= 0 || sum < best - LOST {
            if best > 0 {
                parts.push(start..end);
            }
            (start, end, sum, best) = (place + 1, place + 1, 0, 0);
        }
    }
    if best > 0 {
        parts.push(start..end);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(a: &str, b: &str) -> Option<(u32, u32, bool)> {
        episodes(&name(Path::new(a))?, &name(Path::new(b))?)
    }

    #[test]
    fn knows_episodes_by_their_names() {
        assert_eq!(numbers("Show.S01E02.The.One.mkv", "show.s01e03.Another.mkv"), Some((2, 3, true)));
        assert_eq!(numbers("Show S01E09.mkv", "Show S01E10.mkv"), Some((9, 10, true)));
        assert_eq!(numbers("Show 1x02.mkv", "Show 1x03.mkv"), Some((2, 3, true)));
        assert_eq!(numbers("Serie - Folge 1.mp4", "Serie - Folge 12.mp4"), Some((1, 12, true)));
        assert_eq!(numbers("[Group] Show 2 - 03 [1A2B].mkv", "[Group] Show 2 - 04 [9F].mkv"), Some((3, 4, false)));
        assert_eq!(numbers("01.mkv", "02.mkv"), Some((1, 2, false)));
        // Another season may have another intro.
        assert_eq!(numbers("Show S01E02.mkv", "Show S02E02.mkv"), None);
        assert_eq!(numbers("Film Part 1.mkv", "Film Part 2.mkv"), None);
        assert_eq!(numbers("Film CD1.avi", "Film CD2.avi"), None);
        assert_eq!(numbers("Film (1999).mkv", "Film (2010).mkv"), None);
        assert_eq!(numbers("Show S01E02.mkv", "Show S01E02 (1).mkv"), None);
        assert_eq!(numbers("Holiday.mp4", "Birthday.mp4"), None);
    }

    #[test]
    fn takes_the_nearest_neighbours_first_and_each_once() {
        let files = [
            "S01E01.mkv",
            "S01E02.mkv",
            "S01E03.mkv",
            "S01E03 (2).mkv",
            "S01E04.mkv",
            "S01E01.srt",
            "S02E02.mkv",
            "Trailer.mkv",
        ];
        let files: Vec<_> = files.iter().map(|file| Path::new(r"C:\Show").join(file)).collect();
        let names: Vec<_> = neighbours(&files[1], files.iter().cloned()).into_iter().map(|(path, _)| path).collect();
        assert_eq!(names, [3, 0, 4].map(|file| files[file].clone()));
    }

    #[test]
    fn reads_the_length() {
        assert_eq!(duration_in("  Duration: 01:23:41.50, start: 0.000000, bitrate: 2 kb/s"), Some(Some(5021.5)));
        assert_eq!(duration_in("  Duration: N/A, bitrate: 2 kb/s"), Some(None));
        assert_eq!(duration_in("    title : Duration: 01:00:00.00"), None);
    }

    #[test]
    fn long_files_need_a_name_that_says_episode() {
        let directory = env::temp_dir().join(format!("karfunkel-intros-{}-long", std::process::id()));
        let intro = |names: [&str; 2], duration| {
            let files = names.map(|name| directory.join(name));
            for (number, file) in files.iter().enumerate() {
                // Numbers that look random, with 1000 pieces in the middle that both have.
                let piece = |n: u32, seed: u32| {
                    let mut hasher = DefaultHasher::new();
                    (n, seed).hash(&mut hasher);
                    hasher.finish() as u32
                };
                let own = |n| piece(n, number as u32);
                let pieces = (0..1000).map(own).chain((0..1000).map(|n| piece(n, 9))).chain((1000..2000).map(own));
                fs::create_dir_all(&directory).unwrap();
                fs::write(file, "").unwrap();
                let sound = Sound { duration, pieces: pieces.collect() };
                sound.keep(&kept_at(file, &directory.join("cache")).unwrap()).unwrap();
            }
            find(&files[0], &directory.join("cache"), &AtomicBool::new(false)).unwrap()
        };
        assert!(intro(["Show 01.mkv", "Show 02.mkv"], 3000.).is_some());
        assert_eq!(intro(["Film 1.mkv", "Film 2.mkv"], 6000.), None);
        assert!(intro(["Show S01E01.mkv", "Show S01E02.mkv"], 6000.).is_some());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn keeps_fingerprints_as_they_are() {
        let directory = env::temp_dir().join(format!("karfunkel-intros-{}-kept", std::process::id()));
        let path = directory.join("one");
        Sound { duration: 1.5, pieces: vec![1, u32::MAX] }.keep(&path).unwrap();
        let sound = Sound::from_bytes(&fs::read(&path).unwrap()).unwrap();
        assert_eq!((sound.duration, sound.pieces), (1.5, vec![1, u32::MAX]));
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        fs::remove_dir_all(directory).unwrap();
        assert!(Sound::from_bytes(&[0; 7]).is_none());
        assert!(Sound::from_bytes(&[0; 9]).is_none());
    }
}
