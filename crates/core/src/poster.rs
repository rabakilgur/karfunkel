//! One small picture of a video, for lists.

use std::path::Path;

use anyhow::{Result, ensure};

use crate::{ffmpeg, share::live::tone_mapping};

/// Large enough to fill a card on a screen with a scale factor of two, also in 21:9 and 4:3.
const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;

/// Writes the picture near `time` seconds as a JPEG. `gamma` is mpv's name for the video's transfer function. Takes as long as the drive with the video needs.
pub fn make(video: &Path, time: f64, gamma: &str, target: &Path) -> Result<()> {
    let tone_mapping = match gamma {
        "pq" => tone_mapping("smpte2084"),
        "hlg" => tone_mapping("arib-std-b67"),
        _ => return take(video, time, "", target),
    };
    // It fails on partly tagged files. Pale colours are better than no picture.
    take(video, time, &tone_mapping, target).or_else(|_| take(video, time, "", target))
}

fn take(video: &Path, time: f64, tone_mapping: &str, target: &Path) -> Result<()> {
    // The quotes keep the commas.
    let filters = format!(
        "scale=w='iw*max(1,sar)':h='ih*max(1,1/sar)',\
         scale={WIDTH}:{HEIGHT}:force_original_aspect_ratio=decrease:force_divisible_by=2:reset_sar=1:out_range=tv,\
         {tone_mapping}format=yuvj420p"
    );
    let mut command = ffmpeg::command();
    // The keyframe before is near enough, and much faster.
    command.args(["-v", "error", "-y", "-noaccurate_seek", "-ss", &format!("{:.3}", time.max(0.)), "-i"]).arg(video);
    // A capital V leaves covers out.
    command.args(["-map", "0:V:0", "-frames:v", "1", "-vf", &filters, "-q:v", "4", "-update", "1", "-f", "image2"]);
    let status = ffmpeg::spawn(command.arg(target))?.wait()?;
    ensure!(status.success() && target.exists(), "no picture of {}: {status}", video.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{fs, process::Stdio};

    use super::*;

    const HDR: &str = "format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc";

    #[test]
    fn pictures_keep_the_shape() {
        let folder = std::env::temp_dir().join(format!("karfunkel-poster-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let picture = folder.join("picture.jpg");
        // Anamorphic, so 1024 × 576 on screen, and HDR.
        let clips = [
            ("untagged.mkv", "pq", "640x360", "null", "mpeg4"),
            ("50 % – ü.mkv", "bt.1886", "720x576", "setsar=64/45", "mpeg4"),
            ("hdr.mkv", "pq", "640x360", HDR, "libx265"),
        ];
        for (name, gamma, size, filter, codec) in clips {
            let video = folder.join(name);
            let source = format!("testsrc2=s={size}:r=25:d=2,{filter}");
            let mut command = ffmpeg::command();
            command.args(["-v", "error", "-y", "-f", "lavfi", "-i", &source, "-c:v", codec]);
            assert!(command.arg(&video).stderr(Stdio::null()).status().unwrap().success());
            make(&video, 1.9, gamma, &picture).unwrap();
            let jpeg = fs::read(&picture).unwrap();
            // The frame header: marker, length, precision, height, width.
            let header = jpeg.windows(2).position(|marker| marker == [0xff, 0xc0]).unwrap();
            let size = |at: usize| u16::from_be_bytes([jpeg[header + at], jpeg[header + at + 1]]);
            assert_eq!((size(7), size(5)), (640, 360), "{name}");
            fs::remove_file(&picture).unwrap();
        }
        assert!(make(&folder.join("missing.mkv"), 0., "", &folder.join("none.jpg")).is_err());
        fs::remove_dir_all(folder).unwrap();
    }
}
