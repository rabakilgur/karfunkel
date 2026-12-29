//! Real conversions with the bundled ffmpeg.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process,
    sync::mpsc::{self, Receiver},
    time::Duration,
};

use karfunkel_core::{
    ffmpeg,
    transcode::{AudioCodec, Container, Job, Options, Progress, Quality, VideoCodec, converting},
};

/// A directory of its own per test, removed afterwards.
struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path = env::temp_dir().join(format!("karfunkel-transcode-{}-{name}", process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn entries(&self) -> Vec<String> {
        let mut names: Vec<_> =
            fs::read_dir(&self.0).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    /// Runs ffmpeg with `arguments` to make `name`.
    fn make(&self, name: &str, arguments: &str) -> PathBuf {
        let path = self.path(name);
        let status = ffmpeg::command()
            .args(["-v", "error", "-y"])
            .args(arguments.split_whitespace())
            .arg(&path)
            .current_dir(&self.0)
            .status()
            .unwrap();
        assert!(status.success(), "could not make {name}");
        path
    }

    /// Two seconds of odd-sized video, a 5.1 and a mono track, and text subtitles.
    fn clip(&self) -> PathBuf {
        fs::write(self.path("text.srt"), "1\n00:00:00,100 --> 00:00:01,000\nHello\n").unwrap();
        self.make(
            "clip.mkv",
            "-f lavfi -i testsrc2=s=321x241:r=25:d=2 -f lavfi -i sine=d=2 -f lavfi -i sine=d=2 -i text.srt \
             -map 0 -map 1 -map 2 -map 3 -c:v libx264 -preset ultrafast -c:a:0 ac3 -ac:a:0 6 -c:a:1 aac -c:s srt",
        )
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What ffmpeg says about a file.
fn info(path: &Path) -> String {
    let output = ffmpeg::command().arg("-i").arg(path).output().unwrap();
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn streams(path: &Path) -> Vec<String> {
    info(path).lines().filter_map(|line| line.trim_start().strip_prefix("Stream #0:")).map(str::to_owned).collect()
}

fn duration(path: &Path) -> f64 {
    let info = info(path);
    let time = info.split("Duration: ").nth(1).and_then(|rest| rest.split(',').next()).unwrap();
    time.split(':').fold(0.0, |seconds, part| seconds * 60.0 + part.parse::<f64>().unwrap())
}

fn options(input: &Path, output: PathBuf, container: Container) -> Options {
    Options {
        input: input.into(),
        output,
        container,
        video: container.video_codecs()[0],
        audio: container.audio_codecs()[0],
        quality: Quality::Balanced,
        max_height: None,
        hardware: false,
    }
}

fn start(options: Options, duration: f64) -> (Job, Receiver<Progress>) {
    let (sender, receiver) = mpsc::channel();
    let job = Job::start(options, duration, move |progress| {
        let _ = sender.send(progress);
    })
    .unwrap();
    (job, receiver)
}

/// Every report up to the end of the job.
fn reports(receiver: &Receiver<Progress>) -> Vec<Progress> {
    let mut reports = Vec::new();
    loop {
        match receiver.recv_timeout(Duration::from_secs(60)) {
            Ok(progress) => reports.push(progress),
            Err(mpsc::RecvTimeoutError::Disconnected) => return reports,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("the job hangs after {reports:?}"),
        }
    }
}

fn convert(options: Options, duration: f64) -> Vec<Progress> {
    let (_job, receiver) = start(options, duration);
    reports(&receiver)
}

#[track_caller]
fn succeeds(options: Options) {
    let reports = convert(options, 2.0);
    let [.., Progress::Running { fraction, .. }, Progress::Done] = reports[..] else { panic!("{reports:?}") };
    assert_eq!(fraction, 1.0);
    let fractions: Vec<f32> = reports
        .iter()
        .filter_map(|report| match report {
            Progress::Running { fraction, .. } => Some(*fraction),
            _ => None,
        })
        .collect();
    assert_eq!(fractions.len(), reports.len() - 1, "{reports:?}");
    assert!(fractions.is_sorted() && fractions.iter().all(|fraction| (0.0..=1.0).contains(fraction)), "{reports:?}");
}

#[track_caller]
fn fails(options: Options) -> String {
    let reports = convert(options, 2.0);
    let [.., Progress::Failed(message)] = &reports[..] else { panic!("{reports:?}") };
    message.clone()
}

#[test]
fn every_container_with_its_default_codecs() {
    let directory = Directory::new("containers");
    let clip = directory.clip();
    for (container, video, audio, subtitles) in [
        (Container::Mp4, "h264", "aac", "mov_text"),
        (Container::Mkv, "h264", "aac", "subrip"),
        (Container::WebM, "vp9", "opus", "webvtt"),
        (Container::Mov, "h264", "aac", "mov_text"),
    ] {
        let output = directory.path(&format!("out.{}", container.extension()));
        succeeds(options(&clip, output.clone(), container));
        let streams = streams(&output);
        assert!(streams[0].contains(&format!("Video: {video}")), "{streams:?}");
        assert!(streams[0].contains("yuv420p") && streams[0].contains("320x240"), "{streams:?}");
        // Both tracks, the first still with its six channels.
        assert!(streams[1].contains(&format!("Audio: {audio}")) && streams[1].contains("5.1"), "{streams:?}");
        assert!(streams[2].contains(&format!("Audio: {audio}")) && streams[2].contains("mono"), "{streams:?}");
        assert!(streams[3].contains(&format!("Subtitle: {subtitles}")), "{streams:?}");
        assert!((duration(&output) - 2.0).abs() <= 0.2, "{container:?} lasts {}", duration(&output));
    }
    assert!(!directory.entries().iter().any(|name| name.ends_with(".part")));
}

#[test]
fn every_other_codec() {
    let directory = Directory::new("codecs");
    let clip = directory.clip();
    for (video, audio, video_name, audio_name) in [
        (VideoCodec::H265, AudioCodec::Mp3, "hevc", "mp3"),
        (VideoCodec::Av1, AudioCodec::Flac, "av1", "flac"),
        (VideoCodec::Vp9, AudioCodec::Opus, "vp9", "opus"),
        (VideoCodec::Remove, AudioCodec::Copy, "", "ac3"),
        (VideoCodec::Copy, AudioCodec::Remove, "h264", ""),
    ] {
        let output = directory.path(&format!("{video:?}.mp4"));
        let options =
            Options { video, audio, quality: Quality::Small, ..options(&clip, output.clone(), Container::Mp4) };
        succeeds(options);
        let streams = streams(&output).join("\n");
        for (kind, name) in [("Video", video_name), ("Audio", audio_name)] {
            if name.is_empty() {
                assert!(!streams.contains(&format!("{kind}: ")), "{streams}");
            } else {
                assert!(streams.contains(&format!("{kind}: {name}")), "{streams}");
            }
        }
    }
}

#[test]
fn scales_down_but_never_up() {
    let directory = Directory::new("height");
    let clip = directory.clip();
    for (max_height, size) in [(120, "160x120"), (1080, "320x240")] {
        let output = directory.path(&format!("{max_height}.mp4"));
        succeeds(Options { max_height: Some(max_height), ..options(&clip, output.clone(), Container::Mp4) });
        assert!(info(&output).contains(size), "{}", info(&output));
    }
}

#[test]
fn odd_paths() {
    let directory = Directory::new("odd");
    let clip = directory.clip();
    let input = directory.path("Größe [1] #%20 %d 'a' 😀.mkv");
    fs::rename(clip, &input).unwrap();
    let output = directory.path("Ausgabe [2] #%03d & {x} 😀.mp4");
    succeeds(options(&input, output.clone(), Container::Mp4));
    assert!(output.is_file());
}

#[test]
fn audio_only_files_and_nothing_to_convert() {
    let directory = Directory::new("audio");
    let music = directory.make(
        "music.mp3",
        "-f lavfi -i sine=d=2 -f lavfi -i color=s=64x64:d=1 -map 0 -map 1 -frames:v 1 -c:v mjpeg -disposition:v attached_pic",
    );
    // The cover art is not taken for a video.
    let output = directory.path("music.mp4");
    succeeds(options(&music, output.clone(), Container::Mp4));
    assert!(!info(&output).contains("Video: "), "{}", info(&output));

    let removed = Options { audio: AudioCodec::Remove, ..options(&music, directory.path("none.mp4"), Container::Mp4) };
    assert!(fails(removed).contains("nothing"));
    assert_eq!(directory.entries(), ["music.mp3", "music.mp4"]);
}

#[test]
fn copy_refuses_what_the_container_cannot_hold() {
    let directory = Directory::new("copy");
    let clip = directory.clip();
    let copy = |container: Container, name: &str| Options {
        video: VideoCodec::Copy,
        audio: AudioCodec::Copy,
        ..options(&clip, directory.path(name), container)
    };
    let message = fails(copy(Container::WebM, "no.webm"));
    assert!(message.contains("WebM cannot hold the h264 video"), "{message}");
    assert_eq!(directory.entries(), ["clip.mkv", "text.srt"]);

    succeeds(copy(Container::Mp4, "yes.mp4"));
    let camera = directory.make("camera.mov", "-f lavfi -i sine=d=2 -c:a pcm_s16le");
    succeeds(Options { input: camera, ..copy(Container::Mp4, "camera.mp4") });
    // MP4's own subtitle format has to be converted for Matroska.
    let back = directory.path("back.mkv");
    succeeds(Options { input: directory.path("yes.mp4"), ..copy(Container::Mkv, "back.mkv") });
    assert!(info(&back).contains("Subtitle: subrip"), "{}", info(&back));
}

#[test]
fn matroska_keeps_web_subtitles_and_fonts() {
    let directory = Directory::new("matroska");
    fs::write(directory.path("text.vtt"), "WEBVTT\n\n00:00.100 --> 00:01.000\nHello\n").unwrap();
    // The muxer takes any bytes for a font. Newer files call it "font/ttf", which this ffmpeg does not know.
    fs::write(directory.path("font.ttf"), "not really a font").unwrap();
    let web =
        directory.make("web.webm", "-f lavfi -i testsrc2=s=160x120:d=2 -i text.vtt -map 0 -map 1 -c:v libvpx-vp9");
    let styled = directory.make(
        "styled.mkv",
        "-f lavfi -i testsrc2=s=160x120:d=2 -i text.vtt -map 0 -map 1 -c:v libx264 -c:s ass \
         -attach font.ttf -metadata:s:t mimetype=font/ttf",
    );
    for (input, expected) in [(web, vec!["Subtitle: webvtt"]), (styled, vec!["Subtitle: ass", "Attachment: "])] {
        let output = input.with_extension("out.mkv");
        succeeds(options(&input, output.clone(), Container::Mkv));
        let listing = info(&output);
        assert!(expected.iter().all(|stream| listing.contains(stream)), "{listing}");
    }
}

#[test]
fn copies_from_avi_without_timestamps() {
    let directory = Directory::new("avi");
    let input = directory.make("old.avi", "-f lavfi -i testsrc2=s=160x120:d=2 -c:v libx264 -bf 2");
    let output = directory.path("new.mkv");
    succeeds(Options { video: VideoCodec::Copy, ..options(&input, output, Container::Mkv) });
}

#[test]
fn bitmap_subtitles_do_not_stop_a_conversion() {
    let directory = Directory::new("bitmap");
    // The smallest PGS stream: one display set that shows nothing.
    let segment = |kind: u8, body: &[u8]| {
        let mut segment = b"PG\0\0\0\0\0\0\0\0".to_vec();
        segment.push(kind);
        segment.extend((body.len() as u16).to_be_bytes());
        segment.extend(body);
        segment
    };
    let presentation = segment(0x16, &[1, 64, 0, 240, 0x10, 0, 0, 0x80, 0, 0, 0]);
    fs::write(directory.path("empty.sup"), [presentation, segment(0x80, &[])].concat()).unwrap();
    let input = directory
        .make("pgs.mkv", "-f lavfi -i testsrc2=s=160x120:d=2 -i empty.sup -map 0 -map 1 -c:v libx264 -c:s copy");
    assert!(info(&input).contains("Subtitle: hdmv_pgs_subtitle"), "{}", info(&input));

    let mp4 = directory.path("out.mp4");
    succeeds(options(&input, mp4.clone(), Container::Mp4));
    assert!(!info(&mp4).contains("Subtitle: "));
    let mkv = directory.path("out.mkv");
    succeeds(options(&input, mkv.clone(), Container::Mkv));
    assert!(info(&mkv).contains("Subtitle: hdmv_pgs_subtitle"), "{}", info(&mkv));
}

#[test]
fn hdr_is_tone_mapped_for_h264_and_kept_otherwise() {
    let directory = Directory::new("hdr");
    for (transfer, name) in [("smpte2084", "pq.mkv"), ("arib-std-b67", "hlg.mkv")] {
        let input = directory.make(
            name,
            &format!(
                "-f lavfi -i testsrc2=s=320x240:d=1 -pix_fmt yuv420p10le -c:v libx265 -preset ultrafast -x265-params \
                 log-level=none:colorprim=bt2020:transfer={transfer}:colormatrix=bt2020nc:master-display=\
                 G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1):max-cll=1000,400"
            ),
        );
        let h264 = directory.path(&format!("{name}.h264.mp4"));
        succeeds(options(&input, h264.clone(), Container::Mp4));
        let listing = info(&h264);
        assert!(listing.contains("yuv420p(") && listing.contains("bt709"), "{listing}");
        assert!(!listing.contains(transfer) && !listing.contains("bt2020"), "{listing}");
        assert!(!listing.contains("Mastering") && !listing.contains("Content light"), "{listing}");

        let h265 = directory.path(&format!("{name}.h265.mp4"));
        succeeds(Options { video: VideoCodec::H265, ..options(&input, h265.clone(), Container::Mp4) });
        let listing = info(&h265);
        assert!(listing.contains("yuv420p10le") && listing.contains(transfer), "{listing}");
    }
}

#[test]
fn unknown_duration() {
    let directory = Directory::new("duration");
    let clip = directory.clip();
    for duration in [0.0, f64::NAN] {
        let output = directory.path(&format!("{duration}.mp4"));
        let reports = convert(options(&clip, output, Container::Mp4), duration);
        assert_eq!(reports.last(), Some(&Progress::Done), "{reports:?}");
        let (end, before) = reports[..reports.len() - 1].split_last().unwrap();
        assert!(matches!(end, Progress::Running { fraction: 1.0, .. }), "{reports:?}");
        assert!(before.iter().all(|report| matches!(report, Progress::Running { fraction: 0.0, .. })), "{reports:?}");
    }
}

#[test]
fn cancelling_and_dropping_leave_nothing() {
    let directory = Directory::new("cancel");
    // Long enough that AV1 is nowhere near done when it is cancelled.
    let input = directory.make("long.mkv", "-f lavfi -i testsrc2=s=640x360:d=60 -c:v libx264 -preset ultrafast");
    let options =
        |name: &str| Options { video: VideoCodec::Av1, ..options(&input, directory.path(name), Container::Mkv) };
    let running = |receiver: &Receiver<Progress>| {
        let report = receiver.recv_timeout(Duration::from_secs(30)).unwrap();
        assert!(matches!(report, Progress::Running { .. }), "{report:?}");
    };

    let (job, receiver) = start(options("cancelled.mkv"), 60.0);
    running(&receiver);
    assert!(converting());
    job.cancel();
    assert_eq!(reports(&receiver).last(), Some(&Progress::Cancelled));
    assert_eq!(directory.entries(), ["long.mkv"]);

    let (job, receiver) = start(options("immediately.mkv"), 60.0);
    job.cancel();
    assert_eq!(reports(&receiver), [Progress::Cancelled]);
    assert_eq!(directory.entries(), ["long.mkv"]);

    let (job, receiver) = start(options("dropped.mkv"), 60.0);
    running(&receiver);
    assert!(directory.entries().iter().any(|name| name.ends_with(".part")));
    drop(job);
    // By now ffmpeg has exited and the partial file is gone.
    assert_eq!(directory.entries(), ["long.mkv"]);
    assert_eq!(receiver.try_iter().last(), Some(Progress::Cancelled));
}

#[test]
fn what_appears_during_the_conversion_is_kept() {
    let directory = Directory::new("appears");
    let input = directory.make("clip.mkv", "-f lavfi -i testsrc2=s=640x360:d=60 -c:v libx264 -preset ultrafast");
    let (file, link) = (directory.path("file.mp4"), directory.path("link.mp4"));
    for output in [&file, &link] {
        let (_job, receiver) = start(options(&input, output.clone(), Container::Mp4), 60.0);
        assert!(matches!(receiver.recv_timeout(Duration::from_secs(30)), Ok(Progress::Running { .. })));
        if output == &file {
            fs::write(output, "keep me").unwrap();
        } else if std::os::windows::fs::symlink_file(directory.path("missing.mp4"), output).is_err() {
            eprintln!("skipped: Windows only allows links in developer mode");
            break;
        }
        let reports = reports(&receiver);
        let Some(Progress::Failed(message)) = reports.last() else { panic!("{output:?}: {reports:?}") };
        assert!(message.contains("exists already"), "{message}");
    }
    assert_eq!(fs::read(&file).unwrap(), b"keep me");
    assert!(link.is_symlink() || !link.exists());
    assert!(!directory.entries().iter().any(|name| name.ends_with(".part")));
}

#[test]
fn refuses_without_touching_anything() {
    let directory = Directory::new("refuse");
    let clip = directory.clip();
    let original = fs::read(&clip).unwrap();
    let existing = directory.path("existing.mp4");
    fs::write(&existing, "keep me").unwrap();

    let message = |options: Options| Job::start(options, 2.0, |_| {}).err().unwrap().to_string();
    let to = |output: PathBuf| options(&clip, output, Container::Mp4);
    assert!(message(to(existing.clone())).contains("exists already"));
    assert!(message(to(clip.clone())).contains("overwrite the input"));
    // The same file under another spelling.
    assert!(message(to(directory.path("CLIP.MKV"))).contains("overwrite the input"));
    assert!(message(to(directory.path("missing").join("out.mp4"))).contains("folder does not exist"));
    assert!(message(to(directory.path("what?.mp4"))).contains("Could not write"));
    // Windows takes these for a stream inside the files "clip.mkv" and "Film".
    for name in ["clip.mkv:out.mp4", "Film: the return.mp4"] {
        assert!(message(to(directory.path(name))).contains("does not allow that name"), "{name}");
    }
    let wrong = Options { video: VideoCodec::H264, ..options(&clip, directory.path("a.webm"), Container::WebM) };
    assert_eq!(message(wrong), "WebM cannot hold H.264 video.");

    assert_eq!(fs::read(&existing).unwrap(), b"keep me");
    assert_eq!(fs::read(&clip).unwrap(), original);

    let broken = directory.path("broken.mkv");
    fs::write(&broken, "this is no video").unwrap();
    let message = fails(options(&broken, directory.path("out.mp4"), Container::Mp4));
    assert!(message.contains("Invalid data"), "{message}");
    let message = fails(options(&directory.path("gone.mkv"), directory.path("out.mp4"), Container::Mp4));
    assert!(message.contains("No such file"), "{message}");
    assert_eq!(directory.entries(), ["broken.mkv", "clip.mkv", "existing.mp4", "text.srt"]);
}

#[test]
fn graphics_card() {
    let directory = Directory::new("hardware");
    let clip = directory.clip();
    for (video, name, encoders) in [
        (VideoCodec::H264, "h264", ["h264_nvenc", "h264_qsv", "h264_amf"]),
        (VideoCodec::H265, "hevc", ["hevc_nvenc", "hevc_qsv", "hevc_amf"]),
        (VideoCodec::Av1, "av1", ["av1_nvenc", "av1_qsv", "av1_amf"]),
    ] {
        let Some(encoder) = ffmpeg::working_encoder(&encoders) else {
            eprintln!("skipped: no graphics card encoder for {name}");
            continue;
        };
        let output = directory.path(&format!("{name}.mp4"));
        succeeds(Options { video, hardware: true, ..options(&clip, output.clone(), Container::Mp4) });
        let listing = info(&output);
        // Without the name in the file, a silent fall back to software would pass.
        assert!(listing.contains(&format!("Video: {name}")) && listing.contains(encoder), "{listing}");
    }
    if ffmpeg::working_encoder(&["hevc_nvenc", "hevc_qsv", "hevc_amf"]).is_some() {
        let input = directory.make(
            "pq.mkv",
            "-f lavfi -i testsrc2=s=640x360:d=1 -vf setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc \
             -pix_fmt yuv420p10le -c:v ffv1",
        );
        let output = directory.path("pq.mp4");
        succeeds(Options {
            video: VideoCodec::H265,
            hardware: true,
            ..options(&input, output.clone(), Container::Mp4)
        });
        let listing = info(&output);
        assert!(listing.contains("yuv420p10le") && listing.contains("smpte2084"), "{listing}");
    }
}

/// Graphics cards refuse tiny frames, which the check with its one small frame cannot know.
#[test]
fn falls_back_to_software_when_the_card_refuses() {
    let directory = Directory::new("fallback");
    let input = directory.make("tiny.mkv", "-f lavfi -i testsrc2=s=48x32:d=2 -c:v libx264");
    let output = directory.path("out.mp4");
    succeeds(Options { hardware: true, ..options(&input, output, Container::Mp4) });
}
