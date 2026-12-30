//! The search for black bars in real clips, made with the bundled ffmpeg.

use std::{fs, path::PathBuf, process};

use karfunkel_core::{bars, ffmpeg};

const LENGTH: f64 = 12.;

struct Clip(PathBuf);

impl Clip {
    /// A clip `filter` makes its picture from a test pattern of 320 × 136.
    fn new(name: &str, filter: &str) -> Self {
        Self::with(name, filter, 10, LENGTH)
    }

    /// `rate` is in frames per second. Every tenth frame is a keyframe.
    fn with(name: &str, filter: &str, rate: u32, length: f64) -> Self {
        let file = std::env::temp_dir().join(format!("karfunkel-bars-{}-{name}.mkv", process::id()));
        let mut command = ffmpeg::command();
        command
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("testsrc2=s=320x136:r={rate}:d={length}")])
            .args(["-vf", filter, "-c:v", "libx264", "-preset", "ultrafast", "-g", "10", "-bf", "2"])
            .arg(&file);
        assert!(ffmpeg::spawn(&mut command).unwrap().wait().unwrap().success(), "ffmpeg failed for {name}");
        Self(file)
    }

    fn crop(&self) -> Option<String> {
        bars::find(&self.0, 0, LENGTH, || false).map(|crop| crop.to_string())
    }
}

impl Drop for Clip {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[test]
fn bars_are_found_in_every_depth() {
    for depth in ["yuv420p", "yuv420p10le"] {
        let clip = Clip::new(depth, &format!("pad=320:180:0:22:black,format={depth}"));
        assert_eq!(clip.crop().as_deref(), Some("320x136+0+22"), "{depth}");
    }
}

#[test]
fn a_scene_in_another_format_keeps_the_whole_picture() {
    let clip = Clip::new("mixed", "pad=320:180:0:22:black,drawbox=t=fill:c=gray:enable='between(t,7,10)'");
    assert_eq!(clip.crop(), None);
}

/// Of a long video, only keyframes are looked at, and the one before each place counts, up to the end.
#[test]
fn the_last_scene_of_a_long_video_counts_as_well() {
    const LONG: f64 = 300.;
    let bars = "pad=320:180:0:22:black";
    let find = |clip: Clip| bars::find(&clip.0, 0, LONG, || false).map(|crop| crop.to_string());
    let last = format!("{bars},drawbox=t=fill:c=gray:enable='gte(t,290)'");
    assert_eq!(find(Clip::with("last", &last, 1, LONG)), None);
    assert_eq!(find(Clip::with("long", bars, 1, LONG)).as_deref(), Some("320x136+0+22"));
}

#[test]
fn a_logo_on_black_is_no_picture() {
    let logo = "trim=end_frame=1,loop=-1:1,trim=duration=12,setpts=N/10/TB,scale=80:34,pad=320:180:120:73:black";
    assert_eq!(Clip::new("logo", logo).crop(), None);
}

#[test]
fn a_video_without_bars_or_that_cannot_be_read_is_left_alone() {
    assert_eq!(Clip::new("full", "scale=320:180").crop(), None);
    assert_eq!(Clip::new("dark", "pad=320:180:0:22:black,drawbox=t=fill:c=black").crop(), None);
    assert_eq!(bars::find("Z:/missing.mkv".as_ref(), 0, LENGTH, || false), None);
}

#[test]
fn a_cancelled_search_finds_nothing() {
    let clip = Clip::new("cancelled", "pad=320:180:0:22:black");
    assert_eq!(bars::find(&clip.0, 0, LENGTH, || true), None);
}
