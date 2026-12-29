//! New frames between those of the video. rife.cpp computes them in libmpv's filter `rife`, for as many frames per second as suit the screen.

use std::{env, fs, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    mpv::{Mpv, Node},
    paths::runtime_dir,
};

const LABEL: &str = "@karfunkel-rife";
const LIBRARY: &str = "rife.dll";

/// Whether the library is there. Antivirus programs like to take away what they don't know, and mpv shows no video at all with a filter that it can't make.
pub fn installed() -> bool {
    runtime_dir().join(LIBRARY).exists()
}

/// Tells the filter, if there is one, how fast the video plays. Otherwise it makes as many frames as for normal speed, and mpv throws away what is too much.
pub fn follow_speed(mpv: &Mpv) {
    let label = &LABEL[1..];
    let speed = mpv.get("speed").as_f64().unwrap_or(1.);
    if mpv.get(&format!("vf-metadata/{label}")) != Node::None
        && let Err(error) = mpv.command_async(&["vf-command", label, "speed", &speed.to_string()])
    {
        log::warn!("{error:#}");
    }
}

/// How much work goes into each new frame. The filter takes a faster way by itself while the graphics card is too slow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Interpolation {
    #[default]
    Off,
    Fast,
    Balanced,
    Quality,
}

impl Interpolation {
    /// The mpv command that adds the filter, replaces it or takes it away.
    pub fn command(self) -> Vec<String> {
        let level = match self {
            Self::Off => return ["vf", "remove", LABEL].map(str::to_owned).into(),
            Self::Fast => "smooth",
            Self::Balanced => "balanced",
            Self::Quality => "quality",
        };
        let cache = env::var_os("LOCALAPPDATA").map_or_else(env::temp_dir, PathBuf::from).join(r"Karfunkel\rife");
        if let Err(error) = fs::create_dir_all(&cache) {
            log::warn!("no cache in {}: {error}", cache.display());
        }
        let files = [
            ("library", runtime_dir().join(LIBRARY)),
            ("model", runtime_dir().join("rife-4.25.lite-exits.gguf")),
            ("cache", cache),
        ];
        // With its length in front, a text needs no quotes.
        let options = files.map(|(name, path)| {
            let path = path.to_string_lossy().into_owned();
            format!("{name}=%{}%{path}", path.len())
        });
        vec!["vf".into(), "add".into(), format!("{LABEL}:rife:{}:level={level}", options.join(":"))]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_carry_their_length_in_bytes() {
        let command = Interpolation::Quality.command();
        let options = &command[2];
        let library = runtime_dir().join("rife.dll");
        let library = library.to_str().unwrap();
        assert!(options.starts_with(&format!("@karfunkel-rife:rife:library=%{}%{library}:model=%", library.len())));
        assert!(options.ends_with(":level=quality"));
        assert_eq!(Interpolation::Off.command(), ["vf", "remove", "@karfunkel-rife"]);
    }
}
