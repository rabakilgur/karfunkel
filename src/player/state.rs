//! What is known about the player, folded from mpv's properties.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use karfunkel_core::mpv::Node;

use crate::video_layer::SwapChain;

/// The properties mpv reports. Those without a field of their own in `State` end up in `State::value`.
pub const OBSERVED: &[&str] = &[
    "idle-active",
    "path",
    "media-title",
    "metadata/by-key/artist",
    "duration",
    "time-pos",
    "demuxer-cache-time",
    "demuxer-via-network",
    "seekable",
    "pause",
    "eof-reached",
    "paused-for-cache",
    "volume",
    "mute",
    "speed",
    "loop-file",
    "chapter-list",
    "track-list",
    "file-format",
    // The parts of `video-params` that stay the same during a file. The whole map would report every HDR frame.
    "video-params/pixelformat",
    "video-params/hw-pixelformat",
    "video-params/gamma",
    "container-fps",
    // The shape of what is on screen after cropping, but before turning.
    "video-out-params/aspect",
    "video-out-params/rotate",
    "video-out-params/crop-w",
    "video-out-params/crop-h",
    "input-bindings",
    "input-ar-delay",
    "input-ar-rate",
    "playlist",
    "playlist-count",
    "playlist-pos",
    "fullscreen",
    "ontop",
    "window-maximized",
    "window-minimized",
    "display-swapchain",
    "display-fps-override",
    // For the menus and the settings.
    "ab-loop-a",
    "ab-loop-b",
    "alang",
    "audio-channels",
    "audio-delay",
    "audio-device",
    "audio-exclusive",
    "audio-pitch-correction",
    "audio-spdif",
    "brightness",
    "contrast",
    "current-edition",
    "deband",
    "deinterlace",
    "edition-list",
    "gamma",
    "hue",
    "hwdec",
    "interpolation",
    "keep-open",
    "mpv-version",
    "panscan",
    "saturation",
    "save-position-on-quit",
    "screenshot-dir",
    "slang",
    "sub-ass-override",
    "sub-auto",
    "sub-border-style",
    "sub-color",
    "sub-delay",
    "sub-font-size",
    "sub-outline-size",
    "sub-pos",
    "sub-scale",
    "sub-shadow-offset",
    "sub-visibility",
    "subs-with-matching-audio",
    "target-colorspace-hint",
    "target-peak",
    "tone-mapping",
    "video-aspect-override",
    "video-pan-x",
    "video-pan-y",
    "video-rotate",
    "video-sync",
    "video-zoom",
    "volume-max",
];

/// Whether mpv pauses only to wait for a TV, which the user does not see. Meanwhile `State::paused` is what they want, and mpv going on by itself means that they have pressed the button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hold {
    #[default]
    No,
    /// mpv was told to pause, and has done so if `confirmed`.
    Held { confirmed: bool },
    /// The user has pressed the button, so mpv has to be told once more.
    Toggled,
    /// mpv was told to go on, but has not yet.
    Released,
}

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// Counts the files since the start.
    pub file_number: u64,
    /// Nothing is open.
    pub idle: bool,
    /// The current file has shown its first frame or played its first sound.
    pub started: bool,
    pub path: Option<String>,
    pub title: String,
    pub artist: Option<String>,
    /// In seconds, like all times. Use `length` for what is shown.
    duration: Option<f64>,
    /// Only kept current while `Player::show_time` asks for it.
    pub time: f64,
    /// How far a network file is loaded.
    pub buffered: Option<f64>,
    pub network: bool,
    pub seekable: bool,
    /// As the user wants it.
    pub paused: bool,
    pub hold: Hold,
    /// A TV shows it, or is about to.
    pub on_tv: bool,
    /// Playback stopped on the last frame.
    pub ended: bool,
    /// The intro plays, as far as one is known.
    pub in_intro: bool,
    /// Playback waits for the network.
    pub buffering: bool,
    /// In percent; mpv allows more than 100.
    pub volume: f64,
    pub muted: bool,
    pub speed: f64,
    pub repeat: bool,
    pub chapters: Vec<Chapter>,
    pub tracks: Vec<Track>,
    pub playlist: Vec<Entry>,
    pub playlist_count: i64,
    pub fullscreen: bool,
    pub pinned: bool,
    pub maximized: bool,
    pub minimized: bool,
    /// Where mpv draws.
    pub swap_chain: Option<SwapChain>,
    values: HashMap<String, Node>,
}

/// A jump within the file, forwards or back. The unit is `s`, `%`, or empty for chapters and subtitles.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Step {
    pub amount: f64,
    pub unit: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    pub time: f64,
    pub title: Option<String>,
}

/// A file of the playlist.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    file: String,
    title: Option<String>,
    pub current: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackKind {
    Video,
    Audio,
    Subtitles,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// What mpv's `vid`, `aid` and `sid` take.
    pub id: i64,
    pub kind: TrackKind,
    pub title: Option<String>,
    pub language: Option<String>,
    pub selected: bool,
    pub codec: Option<String>,
    /// As mpv names it, for example `stereo` or `5.1(side)`.
    pub channels: Option<String>,
    /// Only for what is said in another language.
    pub forced: bool,
    /// From a file of its own.
    pub external: bool,
    /// That file, or its address.
    pub file: Option<String>,
    /// A cover rather than a video.
    pub still: bool,
    /// The number of the stream within its file.
    pub stream: Option<i64>,
    /// In pixels, for videos.
    pub height: Option<i64>,
    /// How large a video is upright and with square pixels.
    pub size: Option<(u32, u32)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            file_number: 0,
            idle: true,
            started: false,
            path: None,
            title: String::new(),
            artist: None,
            duration: None,
            time: 0.,
            buffered: None,
            network: false,
            seekable: false,
            paused: false,
            hold: Hold::No,
            on_tv: false,
            ended: false,
            in_intro: false,
            buffering: false,
            volume: 100.,
            muted: false,
            speed: 1.,
            repeat: false,
            chapters: Vec::new(),
            tracks: Vec::new(),
            playlist: Vec::new(),
            playlist_count: 0,
            fullscreen: false,
            pinned: false,
            maximized: false,
            minimized: false,
            swap_chain: None,
            values: HashMap::new(),
        }
    }
}

impl State {
    /// Takes in one property as mpv reports it. An unavailable one is `Node::None`.
    pub fn apply(&mut self, name: &str, value: Node) {
        let flag = value.as_bool().unwrap_or(false);
        let text = || value.as_str().filter(|text| !text.is_empty()).map(str::to_owned);
        match name {
            "idle-active" => self.idle = flag,
            "path" => self.path = text(),
            "media-title" => self.title = text().unwrap_or_default(),
            "metadata/by-key/artist" => self.artist = text(),
            "duration" => self.duration = value.as_f64().filter(|duration| *duration > 0.),
            // The position disappears for a moment between files and during some seeks; the last one stays until then.
            "time-pos" => self.time = value.as_f64().unwrap_or(self.time).max(0.),
            "demuxer-cache-time" => self.buffered = value.as_f64(),
            "demuxer-via-network" => self.network = flag,
            "seekable" => self.seekable = flag,
            "pause" => self.pause_changed(flag),
            "eof-reached" => self.ended = flag,
            "paused-for-cache" => self.buffering = flag,
            "volume" => self.volume = value.as_f64().unwrap_or(self.volume),
            "mute" => self.muted = flag,
            "speed" => self.speed = value.as_f64().unwrap_or(1.),
            // `inf`, a number of repeats, or `no`, which mpv may send as a flag.
            "loop-file" => self.repeat = value.as_str().is_some_and(|value| value != "no") || value.as_i64().is_some(),
            "chapter-list" => self.chapters = value.items().iter().filter_map(Chapter::from_node).collect(),
            "track-list" => self.tracks = value.items().iter().filter_map(Track::from_node).collect(),
            "playlist" => self.playlist = value.items().iter().filter_map(Entry::from_node).collect(),
            "playlist-count" => self.playlist_count = value.as_i64().unwrap_or(0),
            "fullscreen" => self.fullscreen = flag,
            "ontop" => self.pinned = flag,
            "window-maximized" => self.maximized = flag,
            "window-minimized" => self.minimized = flag,
            _ => {
                self.values.insert(name.to_owned(), value);
            }
        }
    }

    fn pause_changed(&mut self, paused: bool) {
        match (self.hold, paused) {
            (Hold::No, _) => self.paused = paused,
            (Hold::Held { confirmed: true }, false) => (self.hold, self.paused) = (Hold::Toggled, !self.paused),
            (Hold::Toggled, true) => (self.hold, self.paused) = (Hold::Held { confirmed: true }, !self.paused),
            (Hold::Held { .. }, true) => self.hold = Hold::Held { confirmed: true },
            (Hold::Released, false) => self.hold = Hold::No,
            // From before the last change.
            (Hold::Held { .. } | Hold::Toggled, false) | (Hold::Released, true) => {}
        }
    }

    /// Forgets the last file when the next one starts.
    pub fn start_file(&mut self) {
        self.file_number += 1;
        self.started = false;
        self.time = 0.;
        self.in_intro = false;
        self.buffered = None;
    }

    /// The last value of an observed property that has no field of its own.
    pub fn value(&self, name: &str) -> &Node {
        self.values.get(name).unwrap_or(&Node::None)
    }

    /// `value` as a number, 0 if there is none.
    pub fn number(&self, name: &str) -> f64 {
        self.value(name).as_f64().unwrap_or_default()
    }

    /// `value` the way `mpv.conf` writes it. Of a list, only the first item counts.
    pub fn text(&self, name: &str) -> String {
        let value = self.value(name);
        match value.items().first().unwrap_or(value) {
            Node::Flag(true) => "yes".into(),
            Node::Flag(false) => "no".into(),
            Node::Int(number) => number.to_string(),
            Node::Double(number) => number.to_string(),
            Node::String(text) => text.clone(),
            _ => String::new(),
        }
    }

    /// Whether `value` is on, or set to anything but `no`.
    pub fn is_on(&self, name: &str) -> bool {
        !matches!(&*self.text(name), "" | "no")
    }

    /// The selected track of a kind.
    pub fn track(&self, kind: TrackKind) -> Option<&Track> {
        self.tracks.iter().find(|track| track.kind == kind && track.selected)
    }

    /// The current file, if it is one on this computer or a network drive rather than a stream.
    pub fn file(&self) -> Option<&Path> {
        let path = self.path.as_deref().filter(|path| !self.idle && !self.network && !path.contains("://"))?;
        Some(Path::new(path)).filter(|path| path.is_absolute())
    }

    /// What a key does in mpv, both as `input.conf` writes them.
    pub fn binding(&self, key: &str) -> Option<&str> {
        let priority = |binding: &&Node| binding.get("priority").as_i64();
        // Those of mpv's statistics, lists and console only last while they are open.
        let lasting = |binding: &&Node| {
            !matches!(binding.get("section").as_str(), Some("input_forced_stats" | "input_forced_console"))
        };
        let bindings = self.value("input-bindings").items().iter().filter(lasting);
        let bindings = bindings.filter(|binding| binding.get("key").as_str() == Some(key));
        // The one with the highest priority counts, and none below zero.
        let active = bindings.max_by_key(priority).filter(|binding| priority(binding) >= Some(0));
        active.and_then(|binding| binding.get("cmd").as_str())
    }

    /// The keys that do something, each with its command.
    pub fn bindings(&self) -> impl Iterator<Item = (&str, &str)> {
        let mut seen = HashSet::new();
        let keys = self.value("input-bindings").items().iter().filter_map(|binding| binding.get("key").as_str());
        keys.filter(move |key| seen.insert(*key)).filter_map(|key| Some((key, self.binding(key)?)))
    }

    /// Whether a key closes mpv.
    pub fn quits(&self, key: &str) -> bool {
        self.binding(key).is_some_and(|command| command.contains("quit"))
    }

    /// Whether a key would continue playback after the end, which mpv ignores.
    pub fn replays(&self, key: &str) -> bool {
        self.ended && self.binding(key) == Some("cycle pause")
    }

    /// How far a key jumps within the file, or `None` if it does something else.
    pub fn jump(&self, key: &str) -> Option<Step> {
        self.binding(key)?.split(';').find_map(|command| {
            let words: Vec<_> = command.split_whitespace().collect();
            // Words such as `no-osd` may come first.
            let start = words.iter().position(|word| ["seek", "sub-seek", "add"].contains(word))?;
            let (possible, amount, unit) = match &words[start..] {
                ["seek", amount, flags @ ..] => {
                    let has = |word| flags.iter().any(|flag| flag.contains(word));
                    (self.seekable && !has("absolute"), amount, if has("percent") { "%" } else { "s" })
                }
                ["sub-seek", amount, ..] => (self.track(TrackKind::Subtitles).is_some(), amount, ""),
                ["add", "chapter", amount, ..] => (!self.chapters.is_empty(), amount, ""),
                _ => return None,
            };
            let amount = amount.parse::<f64>().ok().filter(|amount| possible && *amount != 0.)?;
            Some(Step { amount, unit })
        })
    }

    /// How far a step in its direction can get from a time, in its unit.
    pub fn room(&self, step: Step, time: f64) -> f64 {
        let Some(length) = self.length() else { return f64::INFINITY };
        // The first and the last frame are not exactly at the ends.
        let room = if step.amount > 0. { length - time } else { time } - 0.1;
        if step.unit == "%" { room / length * 100. } else { room }
    }

    /// The track of a kind that plays, or would play first, out of those in the file itself.
    pub fn own_track(&self, kind: TrackKind) -> Option<&Track> {
        let own = || self.tracks.iter().filter(move |track| track.kind == kind && !track.external);
        own().find(|track| track.selected).or_else(|| own().next())
    }

    /// How long the file is. Live streams have no length; mpv only says how much of them has arrived.
    pub fn length(&self) -> Option<f64> {
        self.duration.filter(|_| self.seekable || !self.network)
    }

    /// Whether something moves on screen, or makes a sound.
    pub fn playing(&self) -> bool {
        !self.idle && !self.paused && !self.ended
    }

    /// Whether there is a video, rather than only sound with or without a cover.
    pub fn moves(&self) -> bool {
        // The picture is off here while a TV shows it.
        let on_tv = || self.own_track(TrackKind::Video).filter(|_| self.on_tv);
        !self.idle && self.track(TrackKind::Video).or_else(on_tv).is_some_and(|track| !track.still)
    }

    /// The width of what is on screen divided by its height, or `None` without a video.
    pub fn shape(&self) -> Option<f64> {
        let aspect = self.number("video-out-params/aspect");
        let upright = self.number("video-out-params/rotate") % 180. == 0.;
        (self.moves() && aspect > 0.).then_some(if upright { aspect } else { 1. / aspect })
    }

    /// Whether the user waits for the network. mpv may need minutes to give up on an address that does not answer.
    pub fn waiting(&self) -> bool {
        let opens_url = !self.idle && !self.started && self.path.as_deref().is_some_and(|path| path.contains("://"));
        self.buffering || opens_url
    }

    /// Whether mpv has a picture to show in the window: a video or a cover.
    pub fn shows_video(&self) -> bool {
        !self.idle && !self.on_tv && self.started && self.swap_chain.is_some() && self.track(TrackKind::Video).is_some()
    }

    /// The chapter playing at `time`.
    pub fn chapter_at(&self, time: f64) -> Option<&Chapter> {
        self.chapters.iter().rev().find(|chapter| chapter.time <= time)
    }
}

impl Entry {
    fn from_node(node: &Node) -> Option<Self> {
        let title = node.get("title").as_str().filter(|title| !title.is_empty()).map(str::to_owned);
        let current = node.get("current").as_bool().unwrap_or(false);
        Some(Self { file: node.get("filename").as_str()?.to_owned(), title, current })
    }

    /// The title, or the name of the file without its folder. mpv only learns titles from playlist files and by playing.
    pub fn name(&self) -> &str {
        let name = || self.file.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(&self.file);
        self.title.as_deref().unwrap_or_else(name)
    }
}

impl Chapter {
    fn from_node(node: &Node) -> Option<Self> {
        let title = node.get("title").as_str().filter(|title| !title.is_empty()).map(str::to_owned);
        Some(Self { time: node.get("time").as_f64()?, title })
    }
}

impl Track {
    pub fn from_node(node: &Node) -> Option<Self> {
        let text = |key| node.get(key).as_str().map(str::to_owned);
        let flag = |key| node.get(key).as_bool().unwrap_or(false);
        Some(Self {
            id: node.get("id").as_i64()?,
            kind: match node.get("type").as_str()? {
                "video" => TrackKind::Video,
                "audio" => TrackKind::Audio,
                "sub" => TrackKind::Subtitles,
                _ => return None,
            },
            title: text("title"),
            language: text("lang"),
            selected: flag("selected"),
            codec: text("codec"),
            channels: text("demux-channels"),
            forced: flag("forced"),
            external: flag("external"),
            file: text("external-filename"),
            still: flag("image") || flag("albumart"),
            stream: node.get("ff-index").as_i64(),
            height: node.get("demux-h").as_i64(),
            size: upright_size(node),
        })
    }
}

fn upright_size(track: &Node) -> Option<(u32, u32)> {
    let number = |key| track.get(key).as_f64().filter(|number| *number > 0.);
    let (width, height) = (number("demux-w")?, number("demux-h")?);
    let par = number("demux-par").unwrap_or(1.);
    // The shorter side is stretched, so that no detail is lost.
    let (width, height) = ((width * par.max(1.)).round() as u32, (height / par.min(1.)).round() as u32);
    let is_turned = number("demux-rotation").is_some_and(|angle| angle % 180. == 90.);
    Some(if is_turned { (height, width) } else { (width, height) })
}

/// Whether moving from one position to another shows on screen: another second in the time, or another pixel on the seek bar.
pub fn time_shows(before: f64, after: f64, seconds_per_pixel: f64) -> bool {
    before.floor() != after.floor() || (before / seconds_per_pixel).floor() != (after / seconds_per_pixel).floor()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_for_a_tv_is_no_pause() {
        let held = |confirmed, paused| State { hold: Hold::Held { confirmed }, paused, ..State::default() };
        let apply = |mut state: State, flags: &[bool]| {
            flags.iter().for_each(|flag| state.apply("pause", (*flag).into()));
            (state.paused, state.hold)
        };
        // The first one is still from before.
        assert_eq!(apply(held(false, false), &[false, true]), (false, Hold::Held { confirmed: true }));
        // A press on the button makes mpv go on, whatever it means.
        assert_eq!(apply(held(true, false), &[false]), (true, Hold::Toggled));
        assert_eq!(apply(held(true, true), &[false]), (false, Hold::Toggled));
        assert_eq!(apply(held(true, false), &[false, true]), (false, Hold::Held { confirmed: true }));
        let released = State { hold: Hold::Released, ..State::default() };
        assert_eq!(apply(released.clone(), &[true, false]), (false, Hold::No));
        assert_eq!(apply(released, &[false, true]), (true, Hold::No));
    }

    #[test]
    fn videos_are_as_large_as_they_look() {
        let size = |entries: &[(&str, f64)]| {
            let entries = entries.iter().map(|(key, value)| ((*key).to_owned(), (*value).into()));
            upright_size(&Node::Map(entries.collect()))
        };
        let dvd = [("demux-w", 720.), ("demux-h", 576.)];
        assert_eq!(size(&dvd), Some((720, 576)));
        assert_eq!(size(&[dvd[0], dvd[1], ("demux-par", 64. / 45.)]), Some((1024, 576)));
        assert_eq!(size(&[dvd[0], dvd[1], ("demux-par", 0.5)]), Some((720, 1152)));
        assert_eq!(size(&[dvd[0], dvd[1], ("demux-rotation", 270.)]), Some((576, 720)));
        assert_eq!(size(&[]), None);
    }

    fn applied(name: &str, value: impl Into<Node>) -> State {
        let mut state = State::default();
        state.apply(name, value.into());
        state
    }

    fn map(entries: &[(&str, Node)]) -> Node {
        Node::Map(entries.iter().map(|(key, value)| ((*key).to_owned(), value.clone())).collect())
    }

    #[test]
    fn playlist_entries_have_short_names() {
        let entry = |file: &str, more: &[(&str, Node)]| map(&[&[("filename", file.into())], more].concat());
        let state = applied(
            "playlist",
            vec![
                entry(r"C:\Filme\Folge 1.mkv", &[("current", true.into()), ("playing", true.into())]),
                entry("https://example.org/live/", &[]),
                entry("b.mkv", &[("title", "Der Film".into())]),
            ],
        );
        let names: Vec<_> = state.playlist.iter().map(|entry| (entry.name(), entry.current)).collect();
        assert_eq!(names, [("Folge 1.mkv", true), ("live", false), ("Der Film", false)]);
    }

    #[test]
    fn flags_follow_mpv_and_fall_back_to_off() {
        type Field = fn(&State) -> bool;
        let fields: [(&str, Field); 12] = [
            ("idle-active", |state| state.idle),
            ("demuxer-via-network", |state| state.network),
            ("seekable", |state| state.seekable),
            ("pause", |state| state.paused),
            ("eof-reached", |state| state.ended),
            ("paused-for-cache", |state| state.buffering),
            ("mute", |state| state.muted),
            ("fullscreen", |state| state.fullscreen),
            ("ontop", |state| state.pinned),
            ("window-maximized", |state| state.maximized),
            ("window-minimized", |state| state.minimized),
            ("loop-file", |state| state.repeat),
        ];
        for (name, field) in fields {
            let on = if name == "loop-file" { Node::from("inf") } else { Node::Flag(true) };
            let mut state = applied(name, on);
            assert!(field(&state), "{name}");
            state.apply(name, Node::None);
            assert!(!field(&state), "{name}");
        }
        assert!(!applied("loop-file", "no").repeat);
        assert!(applied("loop-file", 3_i64).repeat);
    }

    #[test]
    fn numbers_and_texts() {
        assert_eq!(applied("path", "C:/a.mp4").path.as_deref(), Some("C:/a.mp4"));
        assert_eq!(applied("path", Node::None).path, None);
        assert_eq!(applied("media-title", "Größe").title, "Größe");
        assert_eq!(applied("metadata/by-key/artist", "Jemand").artist.as_deref(), Some("Jemand"));
        assert_eq!(applied("duration", 12.5).duration, Some(12.5));
        assert_eq!(applied("duration", 0.).duration, None, "a live stream");
        assert_eq!(applied("demuxer-cache-time", 7_i64).buffered, Some(7.));
        assert_eq!(applied("volume", 130.).volume, 130.);
        assert_eq!(applied("speed", 1.5).speed, 1.5);
        assert_eq!(applied("speed", Node::None).speed, 1.);
        assert_eq!(applied("playlist-count", 3_i64).playlist_count, 3);
        assert_eq!(applied("sub-delay", 0.5).values["sub-delay"], Node::Double(0.5));
    }

    #[test]
    fn values_read_like_mpv_conf() {
        for (value, text, on) in [
            (Node::Flag(false), "no", false),
            (Node::Flag(true), "yes", true),
            ("auto".into(), "auto", true),
            (vec!["no"].into(), "no", false),
            (Node::Array(vec![]), "", false),
            (400_i64.into(), "400", true),
            (Node::Double(400.), "400", true),
            (Node::None, "", false),
        ] {
            let state = applied("target-peak", value.clone());
            assert_eq!((&*state.text("target-peak"), state.is_on("target-peak")), (text, on), "{value:?}");
        }
        assert_eq!(applied("sub-delay", 0.5).number("sub-delay"), 0.5);
        assert_eq!(State::default().number("sub-delay"), 0.);
    }

    #[test]
    fn position_survives_a_gap_but_not_the_next_file() {
        let mut state = applied("time-pos", 61.5);
        state.apply("time-pos", Node::None);
        assert_eq!(state.time, 61.5);
        state.apply("time-pos", Node::Double(-0.04));
        assert_eq!(state.time, 0.);
        state.apply("time-pos", Node::Double(9.));
        state.started = true;
        state.start_file();
        assert_eq!((state.time, state.started), (0., false));
    }

    #[test]
    fn live_streams_have_no_length() {
        let mut state = applied("duration", 6.);
        assert_eq!(state.length(), Some(6.));
        state.apply("demuxer-via-network", true.into());
        assert_eq!(state.length(), None);
        state.apply("seekable", true.into());
        assert_eq!(state.length(), Some(6.));
    }

    #[test]
    fn opening_an_address_is_waiting() {
        let mut state = applied("path", "https://example.org/a.mp4");
        assert!(!state.waiting(), "idle");
        state.idle = false;
        assert!(state.waiting());
        state.started = true;
        assert!(!state.waiting());
        state.apply("paused-for-cache", true.into());
        assert!(state.waiting());
        let mut state = applied("path", r"C:\a.mp4");
        state.idle = false;
        assert!(!state.waiting(), "a file");
    }

    #[test]
    fn chapters() {
        let list = Node::Array(vec![
            map(&[("time", 0_i64.into()), ("title", "Intro".into())]),
            map(&[("time", 30.5.into()), ("title", "".into())]),
            map(&[("title", "no time".into())]),
        ]);
        let state = applied("chapter-list", list);
        assert_eq!(state.chapters.len(), 2);
        assert_eq!(state.chapter_at(30.).unwrap().title.as_deref(), Some("Intro"));
        assert_eq!(state.chapter_at(31.).unwrap().title, None);
        assert!(State::default().chapter_at(5.).is_none());
    }

    #[test]
    fn tracks() {
        let track = |kind: &str, id: i64, selected: bool| {
            map(&[("type", kind.into()), ("id", id.into()), ("selected", selected.into()), ("lang", "de".into())])
        };
        let list = Node::Array(vec![
            track("video", 1, true),
            track("audio", 1, false),
            track("audio", 2, true),
            track("sub", 1, false),
            track("unheard-of", 1, true),
        ]);
        let state = applied("track-list", list);
        assert_eq!(state.tracks.len(), 4);
        assert_eq!(state.track(TrackKind::Audio).unwrap().id, 2);
        assert_eq!(state.track(TrackKind::Audio).unwrap().language.as_deref(), Some("de"));
        assert_eq!(state.track(TrackKind::Subtitles), None);
        assert!(!state.track(TrackKind::Video).unwrap().still);
    }

    #[test]
    fn own_tracks_leave_out_added_files() {
        let track = |id: i64, selected: bool, external: bool| {
            map(&[
                ("type", "audio".into()),
                ("id", id.into()),
                ("selected", selected.into()),
                ("external", external.into()),
                ("codec", "aac".into()),
                ("ff-index", (id + 4).into()),
            ])
        };
        let own = |tracks| applied("track-list", Node::Array(tracks)).own_track(TrackKind::Audio).cloned();
        assert_eq!(own(vec![track(1, false, false), track(2, true, false)]).unwrap().id, 2);
        let first = own(vec![track(1, false, false), track(2, true, true)]).unwrap();
        assert_eq!((first.id, first.stream, first.codec.as_deref()), (1, Some(5), Some("aac")));
        assert_eq!(own(vec![track(1, true, true)]), None);
    }

    #[test]
    fn the_strongest_binding_decides_what_a_key_does() {
        let binding = |key: &str, command: &str, priority: i64| {
            map(&[("key", key.into()), ("cmd", command.into()), ("priority", priority.into())])
        };
        let mut state = applied(
            "input-bindings",
            Node::Array(vec![
                binding("q", "quit", 1),
                binding("Q", "quit-watch-later", 1),
                binding("Q", "show-text no", 3),
                binding("ESC", "quit", -1),
            ]),
        );
        assert!(state.quits("q"));
        assert!(!state.quits("Q"), "the user has changed it");
        assert!(!state.quits("ESC"), "inactive");
        assert!(!state.quits("x"));
        assert_eq!(state.binding("Q"), Some("show-text no"));
        assert_eq!(state.binding("ESC"), None);
        let bindings: Vec<_> = state.bindings().filter(|(key, _)| ["q", "Q", "ESC"].contains(key)).collect();
        assert_eq!(bindings, [("q", "quit"), ("Q", "show-text no")]);

        let forced = map(&[
            ("key", "q".into()),
            ("cmd", "script-binding stats/exit".into()),
            ("priority", 9_i64.into()),
            ("section", "input_forced_stats".into()),
        ]);
        state.apply("input-bindings", Node::Array(vec![forced]));
        assert_eq!(state.binding("q"), None, "only while the statistics are open");
    }

    #[test]
    fn only_the_pause_key_plays_again_after_the_end() {
        let binding =
            |key: &str, command: &str| map(&[("key", key.into()), ("cmd", command.into()), ("priority", 1_i64.into())]);
        let bindings = vec![binding("SPACE", "cycle pause"), binding("RIGHT", "seek 5")];
        let mut state = applied("input-bindings", Node::Array(bindings));
        assert!(!state.replays("SPACE"));
        state.ended = true;
        assert!(state.replays("SPACE"));
        assert!(!state.replays("RIGHT"));
    }

    #[test]
    fn jumps_have_a_direction_and_a_length() {
        let jump = |command: &str, state: &mut State| {
            let binding = map(&[("key", "x".into()), ("cmd", command.into()), ("priority", 1_i64.into())]);
            state.apply("input-bindings", Node::Array(vec![binding]));
            state.jump("x")
        };
        let mut state = State::default();
        for command in ["seek 5", "add chapter 1", "sub-seek 1"] {
            assert_eq!(jump(command, &mut state), None, "{command}: nowhere to go");
        }
        state.seekable = true;
        state.chapters = vec![Chapter { time: 0., title: None }];
        for (command, expected) in [
            ("seek 5", Some((5., "s"))),
            ("no-osd seek  -1.50 exact", Some((-1.5, "s"))),
            ("show-text hi; seek -10 relative-percent", Some((-10., "%"))),
            ("add chapter -1", Some((-1., ""))),
            ("seek 0 absolute", None),
            ("seek 50 absolute-percent+exact", None),
            ("seek", None),
            ("add volume 2", None),
            ("cycle pause", None),
        ] {
            let expected = expected.map(|(amount, unit)| Step { amount, unit });
            assert_eq!(jump(command, &mut state), expected, "{command}");
        }
    }

    #[test]
    fn jumps_have_room_until_the_file_ends() {
        let mut state = State { seekable: true, ..State::default() };
        let room = |state: &State, amount, unit| state.room(Step { amount, unit }, 30.1).round();
        assert_eq!(room(&state, 5., "s"), f64::INFINITY);
        state.duration = Some(200.);
        assert_eq!(room(&state, 5., "s"), 170.);
        assert_eq!(room(&state, -5., "s"), 30.);
        assert_eq!(room(&state, -10., "%"), 15.);
    }

    #[test]
    fn only_files_count_as_files() {
        let file = |path: &str| {
            let mut state = applied("path", path);
            state.idle = false;
            state
        };
        assert_eq!(file(r"C:\Größe [1] #%20.mp4").file(), Some(Path::new(r"C:\Größe [1] #%20.mp4")));
        assert!(file(r"\\nas\films\a.mkv").file().is_some());
        for path in ["https://example.org/a.mp4", "bd://1", "-"] {
            assert_eq!(file(path).file(), None, "{path}");
        }
        let mut state = file(r"C:\live.m3u8");
        state.apply("demuxer-via-network", true.into());
        assert_eq!(state.file(), None);
        assert_eq!(applied("path", r"C:\a.mp4").file(), None, "idle");
    }

    #[test]
    fn a_turned_video_is_as_wide_as_it_was_high() {
        let track = map(&[("type", "video".into()), ("id", 1_i64.into()), ("selected", true.into())]);
        let mut state = applied("track-list", Node::Array(vec![track]));
        state.idle = false;
        assert_eq!(state.shape(), None, "not known yet");
        state.apply("video-out-params/aspect", Node::Double(2.));
        for (degrees, shape) in [(0, 2.), (90, 0.5), (180, 2.), (270, 0.5)] {
            state.apply("video-out-params/rotate", Node::Int(degrees));
            assert_eq!(state.shape(), Some(shape), "{degrees}");
        }
        state.tracks[0].still = true;
        assert_eq!(state.shape(), None, "a cover");
    }

    #[test]
    fn only_visible_steps_count() {
        assert!(!time_shows(10.1, 10.9, 6.));
        assert!(time_shows(10.9, 11.0, 6.));
        assert!(time_shows(10.1, 10.2, 0.05));
        assert!(time_shows(12.9, 3.0, 6.));
        assert!(time_shows(10.1, 10.2, 0.) || !time_shows(10.1, 10.2, 0.), "no pixels yet must not panic");
    }
}
