//! The live transcode: H.264 and AAC in short segments, made when a viewer asks for them.

use std::{
    collections::HashMap,
    fmt::Write as _,
    fs::{self, File},
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};

use super::{
    Media, Subtitle,
    subtitles::{Burnt, Pictures, Processes},
};
use crate::ffmpeg;

/// The length of a segment in milliseconds. It has to be a multiple of 64 ms, the shortest time with a whole number of AAC frames at 48 kHz: then every ffmpeg process puts the same sound into the same frames.
const SEGMENT: u64 = 1920;
/// Every process starts this much earlier and ends this much later than its segments, in milliseconds. That gives the sound encoder a run-up, so nothing is heard where the segments of two processes meet.
const MARGIN: u64 = 256;
/// Segments per process, about a minute. A process ends by itself after that, so a viewer who leaves costs no more than this.
const CHUNK: u32 = 30;
/// Waiting for a running process is quicker than starting one if it is at most this many segments behind.
const NEAR: u32 = 4;
/// While one viewer waits, the processes of others end if they are more than this many segments ahead. Those viewers have enough buffered to not notice.
const AHEAD: u32 = 3;
const MAX_PROCESSES: usize = 4;
/// How many chunks to keep, with up to 90 MB each in Full HD and 270 MB in 4K.
const MAX_CHUNKS: usize = 16;
/// Subtitles that appeared up to this much before a process starts are found, in milliseconds.
const SUBTITLE_MARGIN: u64 = 10_000;

/// One of the streams that can be made of a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Variant {
    /// The height of a 16:9 picture, or `None` for the video's own size.
    pub quality: Option<u32>,
    /// Subtitles that become part of the video.
    pub burnt: Option<Subtitle>,
}

pub struct Live {
    media: Media,
    directory: PathBuf,
    segments: u32,
    /// Subtitles to burn in, by their names.
    burnt: Mutex<HashMap<String, Arc<Mutex<Option<Burnt>>>>>,
    /// Those that prepare them.
    processes: Processes,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    stopped: bool,
    /// What the graphics card failed to make.
    software: Vec<Variant>,
    /// The segments that requests are waiting for.
    awaited: Vec<(Variant, u32)>,
    chunks: Vec<Chunk>,
}

/// The segments from one ffmpeg process: `first..next` are complete, `next..end` are to come.
struct Chunk {
    id: u64,
    variant: Variant,
    directory: PathBuf,
    first: u32,
    next: u32,
    end: u32,
    process: Option<Child>,
    /// Whether the graphics card makes them.
    hardware: bool,
    /// The segment asked for last, and when.
    viewer: u32,
    used: Instant,
}

impl Chunk {
    /// Ends the process and keeps the complete segments.
    fn finish(&mut self) {
        if let Some(mut process) = self.process.take() {
            let _ = process.kill();
            let _ = process.wait();
        }
        self.end = self.next;
    }

    /// Whether a segment is worth waiting for.
    fn will_have(&self, variant: &Variant, index: u32) -> bool {
        self.variant == *variant && (self.next..self.end.min(self.next + NEAR)).contains(&index)
    }
}

impl Drop for Chunk {
    fn drop(&mut self) {
        self.finish();
        let _ = fs::remove_dir_all(&self.directory);
    }
}

impl State {
    /// Ends some processes. `which` also gets to know whether a request waits for the process.
    fn end(&mut self, which: impl Fn(&Chunk, bool) -> bool) {
        for chunk in self.chunks.iter_mut().filter(|chunk| chunk.process.is_some()) {
            let is_awaited = self.awaited.iter().any(|(variant, index)| chunk.will_have(variant, *index));
            if which(chunk, is_awaited) {
                chunk.finish();
            }
        }
        self.chunks.retain(|chunk| chunk.first < chunk.end);
    }

    fn has_room(&self) -> bool {
        self.chunks.iter().filter(|chunk| chunk.process.is_some()).count() < MAX_PROCESSES
    }
}

impl Live {
    /// `directory` is where the segments go.
    pub fn new(media: Media, directory: PathBuf) -> Self {
        // A remainder shorter than half a second belongs to the last segment, as there may be no picture left for it. shortcut: ends after 24 hours, use discontinuities if anyone needs more than the 26 hours that the format's timestamps can count.
        let duration = if media.duration.is_finite() { media.duration.clamp(0.0, 86400.0) } else { 0.0 };
        let segments = if duration > 0.0 { ((duration - 0.5) * 1000.0 / SEGMENT as f64).ceil().max(1.0) } else { 0.0 };
        let media = Media { duration, ..media };
        Self {
            media,
            directory,
            segments: segments as u32,
            burnt: Mutex::default(),
            processes: Processes::default(),
            state: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    /// The number of the segment that has this time in it, and when that starts.
    pub fn segment_at(time: f64) -> (u32, f64) {
        let index = (time.max(0.0) * 1000.0 / SEGMENT as f64) as u32;
        (index, start_of(index))
    }

    pub fn segments(&self) -> u32 {
        self.segments
    }

    /// The list of all segments, or `None` if the duration is not known.
    pub fn playlist(&self) -> Option<String> {
        let last = self.segments.checked_sub(1)?;
        let mut list = String::from(
            "#EXTM3U\n#EXT-X-VERSION:6\n#EXT-X-TARGETDURATION:3\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-INDEPENDENT-SEGMENTS\n",
        );
        for index in 0..=last {
            let length = if index == last { self.media.duration - seconds(start(last)) } else { seconds(SEGMENT) };
            let _ = write!(list, "#EXTINF:{length:.3},\n{index}.ts\n");
        }
        list.push_str("#EXT-X-ENDLIST\n");
        Some(list)
    }

    /// Waits for a segment and starts ffmpeg if necessary. `None` if there is no such segment, if it cannot be made, or once `gone` says that the viewer has left.
    pub fn segment(self: &Arc<Self>, variant: &Variant, index: u32, gone: impl Fn() -> bool) -> Option<File> {
        if index >= self.segments {
            return None;
        }
        // The first calls take a moment, so they have to come before the lock.
        hardware_encoder();
        let burnt = match &variant.burnt {
            Some(subtitle) => Some(self.prepare(subtitle)?),
            None => None,
        };
        let mut state = self.lock();
        state.awaited.push((variant.clone(), index));
        let mut attempts = 0;
        let file = loop {
            if state.stopped {
                break None;
            }
            if let Some(chunk) = state
                .chunks
                .iter_mut()
                .find(|chunk| chunk.variant == *variant && (chunk.first..chunk.next).contains(&index))
            {
                chunk.viewer = index;
                chunk.used = Instant::now();
                break File::open(chunk.directory.join(format!("{index}.ts"))).ok();
            }
            if gone() {
                break None;
            }
            state.end(|chunk, is_awaited| !is_awaited && chunk.next > chunk.viewer + AHEAD);
            if !state.chunks.iter().any(|chunk| chunk.will_have(variant, index)) && state.has_room() {
                // The second attempt is for a graphics card that turned out not to work.
                if attempts == 2 {
                    break None;
                }
                attempts += 1;
                if let Err(error) = self.start(&mut state, variant, burnt.as_ref(), index) {
                    log::warn!("cannot transcode for sharing: {error:#}");
                    break None;
                }
            }
            state =
                self.changed.wait_timeout(state, Duration::from_millis(100)).unwrap_or_else(PoisonError::into_inner).0;
        };
        if let Some(position) = state.awaited.iter().position(|awaited| *awaited == (variant.clone(), index)) {
            state.awaited.swap_remove(position);
        }
        if file.is_none() {
            state.end(|chunk, is_awaited| !is_awaited && chunk.will_have(variant, index));
        }
        file
    }

    /// Ends every process and deletes the segments. No more are made afterwards.
    pub fn stop(&self) {
        self.processes.stop();
        let mut state = self.lock();
        state.stopped = true;
        // All at once, because each one takes a moment to end.
        for process in state.chunks.iter_mut().filter_map(|chunk| chunk.process.as_mut()) {
            let _ = process.kill();
        }
        state.chunks.clear();
        self.changed.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn start(self: &Arc<Self>, state: &mut State, variant: &Variant, burnt: Option<&Burnt>, first: u32) -> Result<()> {
        static CHUNKS: AtomicU64 = AtomicU64::new(0);
        if state.chunks.len() >= MAX_CHUNKS {
            let oldest = state.chunks.iter().filter(|chunk| chunk.process.is_none()).min_by_key(|chunk| chunk.used);
            if let Some(id) = oldest.map(|chunk| chunk.id) {
                state.chunks.retain(|chunk| chunk.id != id);
            }
        }
        let same = state.chunks.iter_mut().filter(|chunk| chunk.variant == *variant);
        let (before, after): (Vec<_>, Vec<_>) = same.partition(|chunk| chunk.first < first);
        let following = after.iter().map(|chunk| chunk.first).filter(|&other| other > first).min();
        let end = following.unwrap_or(u32::MAX).min(first + CHUNK).min(self.segments);
        for chunk in before {
            chunk.end = chunk.end.min(first);
        }

        let id = CHUNKS.fetch_add(1, Ordering::Relaxed);
        let directory = self.directory.join(id.to_string());
        fs::create_dir(&directory).context("no directory for the segments")?;
        let mut command = ffmpeg::command();
        // Subtitles that cannot be read say nothing about the video.
        let fails = state.software.iter().any(|failed| failed.burnt.is_none() || failed == variant);
        let hardware = if fails { None } else { hardware_encoder() };
        self.add_arguments(&mut command, variant.quality, burnt, first, end, hardware);
        command.current_dir(&directory).stdout(Stdio::piped()).stderr(File::create(log_file(&directory))?);
        let mut process = ffmpeg::spawn(&mut command).context("ffmpeg did not start")?;
        let output = process.stdout.take().context("ffmpeg has no output")?;
        state.chunks.push(Chunk {
            id,
            variant: variant.clone(),
            directory,
            first,
            next: first,
            end,
            process: Some(process),
            hardware: hardware.is_some(),
            viewer: first,
            used: Instant::now(),
        });
        let live = self.clone();
        thread::Builder::new().spawn(move || live.follow(id, output))?;
        Ok(())
    }

    /// Notes the segments that a process completes, until it ends.
    fn follow(&self, id: u64, output: ChildStdout) {
        // ffmpeg prints a segment's name once its file is closed.
        for name in BufReader::new(output).lines().map_while(Result::ok) {
            let Some(index) = name.strip_suffix(".ts").and_then(|index| index.parse::<u32>().ok()) else { continue };
            if !self.is_complete(id, index) {
                break;
            }
            let mut state = self.lock();
            let Some(chunk) = state.chunks.iter_mut().find(|chunk| chunk.id == id) else { return };
            // The first file may be the run-up.
            if index >= chunk.first {
                chunk.next = chunk.end.min(index + 1);
            }
            self.changed.notify_all();
            if chunk.next == chunk.end {
                break;
            }
        }
        let mut state = self.lock();
        let Some(chunk) = state.chunks.iter_mut().find(|chunk| chunk.id == id && chunk.process.is_some()) else {
            return;
        };
        if chunk.next < chunk.end {
            let log = fs::read_to_string(log_file(&chunk.directory)).unwrap_or_default();
            let (made, wanted) = (chunk.next - chunk.first, chunk.end - chunk.first);
            log::warn!("ffmpeg made only {made} of {wanted} segments for sharing: {}", log.trim());
        }
        chunk.finish();
        if chunk.next == chunk.first {
            let variant = chunk.variant.clone();
            state.software.push(variant);
            state.chunks.retain(|chunk| chunk.id != id);
        }
        self.changed.notify_all();
    }

    /// Whether a closed segment has its full length. When ffmpeg fails, it closes and lists the one it was at as well. Those from the processor count anyway, because another attempt would end at the same place.
    fn is_complete(&self, id: u64, index: u32) -> bool {
        loop {
            {
                let mut state = self.lock();
                let Some(chunk) = state.chunks.iter_mut().find(|chunk| chunk.id == id) else { return false };
                let Some(process) = chunk.process.as_mut() else { return false };
                // Asked before looking for the file, which could still come otherwise.
                let result = process.try_wait().ok().flatten();
                // The next file is opened right after this one was closed.
                if !chunk.hardware || chunk.directory.join(format!("{}.ts", index + 1)).exists() {
                    return true;
                }
                if let Some(result) = result {
                    return result.success();
                }
            }
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Keeps only those waiting that want the same subtitles.
    fn prepare(&self, subtitle: &Subtitle) -> Option<Burnt> {
        let known = self.burnt.lock().unwrap_or_else(PoisonError::into_inner).entry(subtitle.id()).or_default().clone();
        let mut burnt = known.lock().unwrap_or_else(PoisonError::into_inner);
        if burnt.is_none() {
            let (path, duration) = (&self.media.path, self.media.duration);
            *burnt = Burnt::prepare(path, duration, subtitle, &self.directory, &self.processes);
        }
        burnt.clone()
    }

    fn add_arguments(
        &self,
        command: &mut Command,
        quality: Option<u32>,
        burnt: Option<&Burnt>,
        first: u32,
        end: u32,
        hardware: Option<&str>,
    ) {
        let (pictures, text) = match burnt {
            Some(Burnt::Pictures(pictures)) => (Some(pictures), None),
            Some(Burnt::Text(file)) => (None, file.file_name()),
            None => (None, None),
        };
        let from = start(first).saturating_sub(MARGIN);
        let is_last = end == self.segments;
        let to = if is_last { (self.media.duration * 1000.0) as u64 } else { start(end) + MARGIN };
        // The run-up and the overhang become files of their own, which nobody asks for. After the last segment comes a cut past the end of the file, because ffmpeg refuses an empty list.
        let cuts = (first.max(1)..end).chain([if is_last { end + 1 } else { end }]);
        let list = |offset: u64| cuts.clone().map(|cut| time(start(cut) - offset)).collect::<Vec<_>>().join(",");

        // Transport streams have no index of their keyframes, so ffmpeg has to start looking earlier.
        let run_up = if self.media.container.contains("mpeg") { 5000 } else { 0 };
        let subtitle_margin = if pictures.is_some() { SUBTITLE_MARGIN } else { 0 };
        let seek = time(from.saturating_sub(run_up.max(subtitle_margin)));
        // The input's own timestamps are kept, so that every process sees the same ones.
        command.args(["-v", "error", "-copyts", "-start_at_zero", "-noaccurate_seek"]);
        if hardware.is_some() {
            command.args(["-hwaccel", "d3d11va"]);
        }
        let inputs = [Some(&self.media.path), pictures.and_then(|pictures| pictures.file.as_ref())];
        let inputs: Vec<_> = inputs.into_iter().flatten().collect();
        for (index, input) in inputs.iter().enumerate() {
            // The subtitles are in the last one.
            if let Some((width, height)) =
                pictures.and_then(|pictures| pictures.canvas).filter(|_| index + 1 == inputs.len())
            {
                command.args(["-canvas_size:s", &format!("{width}x{height}")]);
            }
            command.args(["-ss", &seek, "-i"]).arg(input);
        }
        command.args(["-map", if pictures.is_some() { "[video]" } else { "0:V:0?" }, "-map"]);
        command.arg(self.media.audio_stream.map_or("0:a:0?".into(), |index| format!("0:{index}?")));

        // A constant frame rate between 10 and 60 puts the frames at the same times in every process. The last picture stays when the sound goes on.
        let rate = "fps='if(gt(source_fps,0),max(10,source_fps/ceil(source_fps/61)),25)'";
        let tone_mapping = match self.media.transfer.as_str() {
            "pq" => tone_mapping("smpte2084"),
            "hlg" => tone_mapping("arib-std-b67"),
            _ => String::new(),
        };
        let (from_time, to_time, samples) = (time(from), time(to), from * 48);
        // ffmpeg runs in a folder beside the file, whose name is a number. So there is nothing in it to escape.
        let text = text.map(|name| format!(",subtitles=filename=../{}", name.display())).unwrap_or_default();
        let (width, height) = frame(quality);
        let video = format!(
            "{rate},tpad=stop=-1:stop_mode=clone,{rate}:start_time={from_time},trim=end={to_time},\
             scale=w='min(if(gt(dar,1),{width},{height}),iw*max(1,sar))':h='min(if(gt(dar,1),{height},{width}),ih*max(1,1/sar))'\
             :force_original_aspect_ratio=decrease:force_divisible_by=2:reset_sar=1:out_range=tv,\
             {tone_mapping}format=yuv420p{text}"
        );
        // Silence fills gaps and the time after the sound's end.
        let audio = format!(
            "aformat=sample_rates=48000:channel_layouts=stereo,aresample=async=1:first_pts={samples},\
             apad,asetpts=N+{samples},atrim=end={to_time}"
        );
        match pictures {
            None => command.args(["-vf", &video]),
            Some(Pictures { stream, canvas, .. }) => {
                let input = inputs.len() - 1;
                let (width, height) = self.media.scaled(quality);
                // Blu-ray subtitles belong to the full picture with its black bars, which the video may lack. Those of DVDs have the video's own shape.
                let scale = if canvas.is_some() { format!("-1:{height}") } else { format!("{width}:{height}") };
                command.arg("-filter_complex").arg(format!(
                    "[0:V:0]{video}[picture];[{input}:{stream}]scale={scale}[subtitles];\
                     [picture][subtitles]overlay=(W-w)/2:(H-h)/2:eof_action=pass,format=yuv420p[video]"
                ))
            }
        };
        command.args(["-af", &audio, "-fps_mode", "passthrough"]);

        // Only the forced keyframes may exist, because segments are cut at keyframes. Without B-frames, the sound is cut at the same place, too.
        command.args(match hardware {
            Some("h264_nvenc") => &["-c:v", "h264_nvenc", "-forced-idr", "1"][..],
            Some("h264_qsv") => &["-c:v", "h264_qsv", "-forced_idr", "1"],
            Some("h264_amf") => &["-c:v", "h264_amf", "-forced_idr", "1"],
            _ => &["-c:v", "libx264", "-preset", "veryfast", "-forced-idr", "1", "-sc_threshold", "0"],
        });
        command.args(["-force_key_frames", &list(0), "-g", "600", "-bf", "0"]);
        // In kilobits per second.
        let (video, audio) = match quality {
            Some(..=360) => (800, 96),
            Some(..=480) => (1500, 128),
            Some(..=720) => (3000, 128),
            _ if self.media.is_larger_than(1440) && quality.is_none_or(|height| height > 1440) => (25_000, 192),
            _ if self.media.is_larger_than(1080) && quality.is_none_or(|height| height > 1080) => (14_000, 192),
            _ => (8000, 192),
        };
        let rate = |kilobits: u32| format!("{kilobits}k");
        command.args(["-b:v", &rate(video), "-maxrate", &rate(video * 3 / 2), "-bufsize", &rate(video * 2)]);
        command.args(["-c:a", "aac", "-b:a", &rate(audio)]);

        command.args(["-avoid_negative_ts", "disabled", "-f", "stream_segment", "-segment_format", "mpegts"]);
        command.args(["-segment_format_options", "avoid_negative_ts=disabled"]);
        // These times count from the first frame, which is up to half a frame away from `from`.
        command.args(["-segment_times", &list(from), "-segment_time_delta", "0.06"]);
        command.args(["-segment_list", "pipe:1", "-segment_list_type", "flat"]);
        command.args(["-segment_start_number", &first.saturating_sub(1).to_string(), "%d.ts"]);
    }
}

/// When a segment starts, in seconds.
pub fn start_of(index: u32) -> f64 {
    seconds(start(index))
}

/// The largest picture of a quality, lying on its side. Without one, it is the largest that browsers and graphics cards can handle in H.264.
pub fn frame(quality: Option<u32>) -> (u32, u32) {
    quality.map_or((4096, 2304), |height| ((height * 16).div_ceil(9).next_multiple_of(2), height))
}

fn hardware_encoder() -> Option<&'static str> {
    ffmpeg::working_encoder(&["h264_nvenc", "h264_qsv", "h264_amf"])
}

/// Maps HDR to SDR so that SDR white keeps its brightness and highlights are compressed.
pub(crate) fn tone_mapping(transfer: &str) -> String {
    // shortcut: Dolby Vision without an HDR10 layer gets wrong colours, use libplacebo once the bundled ffmpeg has it.
    format!(
        "zscale=tin={transfer}:min=bt2020nc:pin=bt2020:t=linear:npl=203,format=gbrpf32le,zscale=p=bt709,\
         tonemap=mobius:desat=0,zscale=t=bt709:m=bt709:r=tv,"
    )
}

fn log_file(directory: &Path) -> PathBuf {
    directory.join("ffmpeg.log")
}

/// Where a segment starts, in milliseconds.
fn start(index: u32) -> u64 {
    u64::from(index) * SEGMENT
}

fn seconds(milliseconds: u64) -> f64 {
    milliseconds as f64 / 1000.0
}

fn time(milliseconds: u64) -> String {
    format!("{:.3}", seconds(milliseconds))
}

#[cfg(test)]
mod tests {
    use std::{env, ops::Range};

    use super::*;

    /// How many processes are running, and which segments exist.
    fn status(live: &Live) -> (usize, Vec<Range<u32>>) {
        let state = live.lock();
        let running = state.chunks.iter().filter(|chunk| chunk.process.is_some()).count();
        (running, state.chunks.iter().map(|chunk| chunk.first..chunk.next).collect())
    }

    fn wait_for_all(live: &Live) {
        let begin = Instant::now();
        while status(live).0 > 0 {
            assert!(begin.elapsed() < Duration::from_secs(60));
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Follows a process that makes segments of 1.92 s and fails after `seconds`.
    fn fail_after(seconds: u32, hardware: bool) -> (Option<Range<u32>>, usize) {
        static NAMES: AtomicU64 = AtomicU64::new(0);
        let name = format!("karfunkel-test-fail-{}-{}", std::process::id(), NAMES.fetch_add(1, Ordering::Relaxed));
        let directory = env::temp_dir().join(name);
        fs::create_dir_all(&directory).unwrap();
        let live = Live::new(Media { duration: 130.0, ..Media::default() }, directory.clone());
        let mut command = ffmpeg::command();
        command.args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=20"]);
        command.args(["-vf", &format!("scale=w='if(gt(t,{seconds}),0/0,320)':h=180:eval=frame")]);
        command.args(["-c:v", "libx264", "-preset", "veryfast", "-force_key_frames", "1.92,3.84,5.76", "-bf", "0"]);
        command.args(["-f", "stream_segment", "-segment_format", "mpegts", "-segment_times", "1.92,3.84,5.76"]);
        command.args(["-segment_time_delta", "0.06", "-segment_list", "pipe:1", "-segment_list_type", "flat", "%d.ts"]);
        command.current_dir(&directory).stdout(Stdio::piped()).stderr(File::create(log_file(&directory)).unwrap());
        let mut process = ffmpeg::spawn(&mut command).unwrap();
        let output = process.stdout.take().unwrap();
        live.lock().chunks.push(Chunk {
            id: u64::MAX,
            variant: Variant::default(),
            directory,
            first: 0,
            next: 0,
            end: CHUNK,
            process: Some(process),
            hardware,
            viewer: 0,
            used: Instant::now(),
        });
        live.follow(u64::MAX, output);
        let result = (status(&live).1.pop(), live.lock().software.len());
        live.stop();
        result
    }

    #[test]
    fn segments_that_break_off_are_made_again() {
        // ffmpeg lists the third one as well, although it ends too early.
        assert_eq!(fail_after(5, true), (Some(0..2), 0));
        // The first one already: the graphics card is of no use.
        assert_eq!(fail_after(1, true), (None, 1));
        // There is nothing better than what the processor makes.
        assert_eq!(fail_after(5, false), (Some(0..3), 0));
    }

    #[test]
    fn processes_run_only_as_long_as_they_are_needed() {
        let directory = env::temp_dir().join(format!("karfunkel-test-live-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("clip.mkv");
        let mut command = ffmpeg::command();
        command.args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30:d=130"]);
        assert!(command.args(["-c:v", "mpeg4", "-g", "30"]).arg(&path).status().unwrap().success());
        let live = Arc::new(Live::new(Media { path, duration: 130.0, ..Media::default() }, directory.clone()));

        // A viewer who leaves while waiting, before anything is there.
        let begin = Instant::now();
        let variant = &Variant::default();
        assert!(live.segment(variant, 50, || begin.elapsed() > Duration::from_millis(50)).is_none());
        assert_eq!(status(&live), (0, vec![]));

        // Two viewers at different positions at the same time. While one waits, the process of the other one may end early.
        thread::scope(|scope| {
            for (first, count) in [(0, CHUNK), (32, 10)] {
                let live = &live;
                scope.spawn(move || {
                    (first..first + count).for_each(|index| drop(live.segment(variant, index, || false).unwrap()))
                });
            }
        });
        wait_for_all(&live);
        let mut made = status(&live).1;
        made.sort_by_key(|range| range.start);
        let segments: Vec<_> = made.iter().cloned().flatten().collect();
        assert!((0..CHUNK).chain(32..42).all(|index| segments.contains(&index)), "{made:?}");
        assert!(segments.is_sorted_by(|a, b| a < b), "made twice: {made:?}");

        // The next chunk ends where existing segments begin.
        (30..33).for_each(|index| drop(live.segment(variant, index, || false).unwrap()));
        assert!(status(&live).1.contains(&(30..32)));

        // Another quality has segments of its own, and both can go on.
        let small = Variant { quality: Some(360), ..Variant::default() };
        let sizes =
            [variant, &small].map(|variant| live.segment(variant, 5, || false).unwrap().metadata().unwrap().len());
        assert!(sizes[0] > sizes[1] * 2);
        assert!(made.iter().all(|range| status(&live).1.contains(range)));
        // A process ends by itself after its chunk, although nobody asks for more.
        wait_for_all(&live);
        assert!(status(&live).1.contains(&(5..5 + CHUNK)));

        // Another process takes over from one that crashes.
        drop(live.segment(&small, 40, || false).unwrap());
        for process in live.lock().chunks.iter_mut().filter_map(|chunk| chunk.process.as_mut()) {
            process.kill().unwrap();
        }
        (41..60).for_each(|index| drop(live.segment(&small, index, || false).unwrap()));
        assert!(!status(&live).1.contains(&(40..68)) && live.lock().software.is_empty());

        live.stop();
        assert_eq!(status(&live), (0, vec![]));
        fs::remove_dir_all(directory).unwrap();
    }
}
