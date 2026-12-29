//! Every choice has to run its shaders in a real gpu-next instance, rendering 640x360 into a 1920x1080 composition swap chain.

use std::{
    fs,
    time::{Duration, Instant},
};

use karfunkel_core::{
    mpv::{self, Event, Mpv, Node},
    paths,
    upscaling::{ChromaUpscaler, Upscaler, Upscaling},
};

/// Parts of the pass names that only the bundled shaders have.
const MARKERS: [&str; 11] = [
    "Restore-CNN-(M)",
    "Restore-CNN-(VL)",
    "Upscale-CNN-x2-(S)",
    "Upscale-CNN-x2-(M)",
    "Upscale-CNN-x2-(VL)",
    "feature map 2",
    "feature map 4",
    "RAVU-Lite",
    "RAVU-Zoom",
    "KrigBilateral",
    "adaptive-sharpen",
];

fn markers(upscaling: Upscaling) -> Vec<&'static str> {
    let mut expected = match upscaling.upscaler {
        Upscaler::Off | Upscaler::Bilinear | Upscaler::Lanczos | Upscaler::EwaLanczosSharp => vec![],
        Upscaler::Anime4kFast => vec!["Restore-CNN-(M)", "Upscale-CNN-x2-(M)", "Upscale-CNN-x2-(S)"],
        Upscaler::Anime4kQuality => vec!["Restore-CNN-(VL)", "Upscale-CNN-x2-(VL)", "Upscale-CNN-x2-(M)"],
        Upscaler::Fsrcnnx8 => vec!["feature map 2"],
        Upscaler::Fsrcnnx16 => vec!["feature map 2", "feature map 4"],
        Upscaler::RavuLite => vec!["RAVU-Lite"],
        Upscaler::RavuZoom => vec!["RAVU-Zoom"],
    };
    if upscaling.chroma == ChromaUpscaler::KrigBilateral {
        expected.push("KrigBilateral");
    }
    if upscaling.sharpen > 0.0 {
        expected.push("adaptive-sharpen");
    }
    expected
}

/// Handles mpv's events for a moment and fails on anything it reports as an error.
fn pump(mpv: &Mpv) {
    if let Event::Log { level, prefix, text } = mpv.wait_event(0.05) {
        eprint!("mpv {level} {prefix}: {text}");
        // A composition swap chain belongs to no monitor, which mpv reports once at start.
        let harmless = text.contains("Failed to query swap chain's output information");
        assert!(level != "error" && level != "fatal" || harmless, "{prefix}: {text}");
    }
}

fn apply(mpv: &Mpv, upscaling: Upscaling) {
    for (name, value) in upscaling.properties() {
        mpv.set(name, value.clone()).unwrap();
        // The built-in scalers add no pass of their own, so reading back is what shows that mpv took them.
        if name == "scale" {
            assert_eq!(mpv.get(name), value);
        }
    }
    let expected = markers(upscaling);
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        pump(mpv);
        let passes = mpv.get("vo-passes").get("fresh").clone();
        let names: Vec<_> = passes.items().iter().filter_map(|pass| pass.get("desc").as_str()).collect();
        let present = |marker: &&str| names.iter().any(|name| name.contains(marker));
        if !names.is_empty() && MARKERS.iter().all(|marker| present(marker) == expected.contains(marker)) {
            break;
        }
        assert!(Instant::now() < deadline, "{upscaling:?} expected {expected:?}, got {names:?}");
    }
    // A shader that fails to compile reports it around the first frame.
    let settled = Instant::now() + Duration::from_millis(200);
    while Instant::now() < settled {
        pump(mpv);
    }
}

#[test]
fn every_choice_runs_its_shaders() {
    mpv::load(&paths::runtime_dir()).unwrap();
    let mpv = Mpv::new(&[
        ("vo", "gpu-next"),
        ("gpu-api", "d3d11"),
        ("d3d11-output-mode", "composition"),
        ("d3d11-composition-size", "1920x1080"),
        ("hwdec", "no"),
        ("audio", "no"),
        ("idle", "yes"),
    ])
    .unwrap();
    mpv.request_log("warn").unwrap();
    assert_eq!(mpv.get("option-info/scale/default-value").as_str(), Some("lanczos"), "what `Off` restores");
    mpv.command(&["loadfile", "av://lavfi:testsrc2=s=640x360:r=30,format=yuv420p"]).unwrap();

    for upscaler in Upscaler::ALL {
        apply(&mpv, Upscaling { upscaler, ..Default::default() });
    }
    apply(&mpv, Upscaling { chroma: ChromaUpscaler::KrigBilateral, ..Default::default() });
    apply(&mpv, Upscaling { sharpen: 1.0, ..Default::default() });
    apply(&mpv, Upscaling { upscaler: Upscaler::Fsrcnnx16, chroma: ChromaUpscaler::KrigBilateral, sharpen: 1.0 });
    apply(&mpv, Upscaling::default());
    assert_eq!(mpv.get("glsl-shaders"), Node::Array(vec![]));

    // The strength has to change the picture, or mpv ignored the option.
    mpv.set("pause", true).unwrap();
    let directory = std::env::temp_dir().join(format!("karfunkel-upscaling-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let picture = |sharpen: f64| {
        apply_paused(&mpv, Upscaling { sharpen, ..Default::default() });
        let file = directory.join("frame.png");
        mpv.command(&["screenshot-to-file", &file.to_string_lossy(), "window"]).unwrap();
        fs::read(&file).unwrap()
    };
    let (weak, strong, weak_again) = (picture(0.3), picture(2.0), picture(0.3));
    fs::remove_dir_all(&directory).unwrap();
    assert!(weak == weak_again, "the same settings have to give the same picture");
    assert!(weak != strong, "the strength did not reach Adaptive Sharpen");
}

/// Sets the properties without waiting for new frames, which a paused video does not produce.
fn apply_paused(mpv: &Mpv, upscaling: Upscaling) {
    for (name, value) in upscaling.properties() {
        mpv.set(name, value).unwrap();
    }
    pump(mpv);
}
