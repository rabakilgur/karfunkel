//! New frames between those of the video. rife.cpp computes them in libmpv's filter `rife`, for as many frames per second as suit the screen.

use std::{env, fs, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    mpv::{Mpv, Node},
    paths::runtime_dir,
};

const LABEL: &str = "@karfunkel-rife";

/// The filter's names for what it has to know, and mpv's properties that hold it.
const FOLLOWED: [(&str, &str); 2] = [("speed", "speed"), ("display", "display-fps-override")];

/// Tells the filter, if there is one, how fast the video and the screen are. By itself it makes frames for normal speed and 60 Hz.
pub fn follow(mpv: &Mpv) {
    let label = &LABEL[1..];
    if mpv.get(&format!("vf-metadata/{label}")) == Node::None {
        return;
    }
    for (name, property) in FOLLOWED {
        if let Some(value) = mpv.get(property).as_f64()
            && let Err(error) = mpv.command_async(&["vf-command", label, name, &value.to_string()])
        {
            log::warn!("{error:#}");
        }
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
            ("library", runtime_dir().join("rife.dll")),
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
