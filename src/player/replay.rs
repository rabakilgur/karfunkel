//! "What did they say?": jumps back a little and shows subtitles up to where the user has asked.

use karfunkel_core::mpv::Node;

use super::state::{State, Track, TrackKind};
use crate::menus::tracks::code;

/// The key for it, unless the user's `input.conf` has another use for that.
pub const KEY: &str = "h";
/// What the key does, as `input.conf` writes it. The window carries it out.
pub const COMMAND: &str = "script-message what-did-they-say";
/// How far each press jumps back, in seconds.
pub const BACK: f64 = 8.;

/// How far before its start the passage still counts as reached: a jump ends on a frame, and some videos have few.
const SLACK: f64 = 1.;

/// A passage that is played again with subtitles.
pub struct Replay {
    pub from: f64,
    pub until: f64,
    /// The subtitles it shows.
    pub track: i64,
    /// Those selected before, and whether they could be seen.
    pub shown: Option<i64>,
    pub visible: bool,
    /// mpv's `sid` option from before, which is also for the next files. Without a choice of the user's it is `auto`.
    pub option: Node,
    /// Whether mpv has jumped back already.
    pub arrived: bool,
}

impl Replay {
    /// Whether the passage has been played, or the user has gone elsewhere.
    pub fn over(&self, time: f64) -> bool {
        self.arrived && !(self.from - SLACK..self.until).contains(&time)
    }
}

/// The subtitles that help best: in the language of the sound, else in a preferred one, else any. Forced ones leave out most of what is said.
pub fn track(state: &State) -> Option<&Track> {
    let sound = state.track(TrackKind::Audio).and_then(|track| track.language.as_deref());
    let preferred = state.value("slang").items().iter().filter_map(Node::as_str);
    let languages: Vec<_> = sound.filter(|sound| *sound != "und").into_iter().chain(preferred).map(code).collect();
    state.tracks.iter().filter(|track| track.kind == TrackKind::Subtitles).min_by_key(|track| {
        let language = track.language.as_deref().map(code);
        let place = languages.iter().position(|wanted| Some(*wanted) == language);
        (track.forced, place.unwrap_or(usize::MAX))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passages_end_where_they_began() {
        let (option, shown) = (Node::None, None);
        let mut replay = Replay { from: 12., until: 20., track: 1, shown, visible: true, option, arrived: false };
        assert!(!replay.over(20.1), "mpv has yet to jump back");
        replay.arrived = true;
        for (time, over) in [(11.5, false), (12., false), (19.9, false), (20., true), (90., true), (5., true)] {
            assert_eq!(replay.over(time), over, "{time}");
        }
    }

    #[test]
    fn the_language_of_the_sound_comes_first() {
        let chosen = |sound: &str, preferred: &[&str], subtitles: &[(&str, bool)]| {
            let node = |kind: &str, id: usize, language: &str, forced: bool| {
                let id = i64::try_from(id).unwrap();
                let entries: [(&str, Node); 5] = [
                    ("type", kind.into()),
                    ("id", id.into()),
                    ("lang", language.into()),
                    ("forced", forced.into()),
                    ("selected", (kind == "audio").into()),
                ];
                Node::Map(entries.map(|(key, value)| (key.to_owned(), value)).into())
            };
            let subtitles = subtitles
                .iter()
                .enumerate()
                .map(|(index, (language, forced))| node("sub", index + 1, language, *forced));
            let mut state = State::default();
            state.apply(
                "track-list",
                Node::Array([node("audio", 1, sound, false)].into_iter().chain(subtitles).collect()),
            );
            state.apply("slang", Node::Array(preferred.iter().map(|language| (*language).into()).collect()));
            track(&state).map(|track| track.id)
        };
        let all = [("ger", false), ("en-US", false), ("fre", false)];
        assert_eq!(chosen("eng", &["de"], &all), Some(2));
        assert_eq!(chosen("jpn", &["fr", "de"], &all), Some(3));
        assert_eq!(chosen("und", &["it"], &all), Some(1));
        assert_eq!(chosen("eng", &[], &[("eng", true), ("ger", false), ("eng", false)]), Some(3));
        assert_eq!(chosen("eng", &[], &[("eng", true)]), Some(1), "better than none");
        assert_eq!(chosen("eng", &["de"], &[]), None);
    }
}
