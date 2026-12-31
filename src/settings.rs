//! What the user has chosen in the app, kept in `settings.json`.
//!
//! mpv stays the source of truth: the menus show its properties and change them with `set`, which also remembers them. Only what differs from mpv's own defaults and the user's `mpv.conf` is written down and applied at the next start.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread::{self, JoinHandle},
    time::Duration,
};

use gpui::{App, Bounds, Global, Pixels};
use karfunkel_core::{
    cast::Hdr,
    interpolation::Interpolation,
    mpv::Node,
    paths,
    upscaling::{Upscaler, Upscaling},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{language::Language, player::Player};

/// The mpv properties that are remembered once the user changes them in the app, in the order they are applied.
pub const KEPT: &[&str] = &[
    // The volume can only be above the default limit once that is raised.
    "volume-max",
    "volume",
    "mute",
    "ontop",
    "brightness",
    "contrast",
    "saturation",
    "gamma",
    "hue",
    "deinterlace",
    "deband",
    "interpolation",
    "video-sync",
    "tone-mapping",
    "target-peak",
    "target-colorspace-hint",
    "hwdec",
    "audio-device",
    "audio-channels",
    "audio-exclusive",
    "audio-spdif",
    "audio-pitch-correction",
    "alang",
    "slang",
    "subs-with-matching-audio",
    "sub-auto",
    "sub-ass-override",
    "sub-scale",
    "sub-pos",
    "sub-font-size",
    "sub-color",
    "sub-outline-size",
    "sub-border-style",
    "sub-shadow-offset",
    "save-position-on-quit",
    "keep-open",
];

/// Those that are remembered whoever changes them, as mpv has keys for them.
const FOLLOWED: &[&str] = &["volume", "mute", "ontop", "brightness", "contrast", "saturation", "gamma", "hue"];

/// The centres of the equalizer's bands in hertz.
pub const BANDS: [u32; 10] = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
/// The most a band can be raised or lowered, in decibels.
pub const MAX_GAIN: f64 = 12.;
const EQUALIZER: &str = "@karfunkel-equalizer";
const EVEN_LOUDNESS: &str = "@karfunkel-loudness";
const MONO: &str = "@karfunkel-mono";

/// How far the arrow keys jump in mpv, in seconds.
const SEEK_STEP: u32 = 5;

const SAVE_AFTER: Duration = Duration::from_millis(500);

/// What mpv said before the settings were applied: its own defaults and `mpv.conf`.
pub type Defaults = HashMap<&'static str, Node>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quality {
    Fast,
    #[default]
    Standard,
    High,
}

impl Quality {
    /// What mpv's `fast` and `high-quality` profiles set. A profile can't be taken back, so its properties are set one by one.
    fn properties(self) -> Vec<(&'static str, Node)> {
        match self {
            Self::Fast => vec![
                ("scale", "bilinear".into()),
                ("dscale", "bilinear".into()),
                ("dither", false.into()),
                ("correct-downscaling", false.into()),
                ("linear-downscaling", false.into()),
                ("sigmoid-upscaling", false.into()),
                ("hdr-compute-peak", false.into()),
                ("allow-delayed-peak-detect", true.into()),
            ],
            Self::Standard => Vec::new(),
            Self::High => vec![
                ("scale", "ewa_lanczossharp".into()),
                ("scale-antiring", 0.6.into()),
                ("hdr-peak-percentile", 99.995.into()),
                ("hdr-contrast-recovery", 0.3.into()),
            ],
        }
    }
}

/// What happens during the intro of an episode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Intros {
    #[default]
    Button,
    Skip,
    Off,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The window when it is neither maximized nor in fullscreen.
    pub window: Option<Bounds<Pixels>>,
    pub maximized: bool,
    pub language: Language,
    /// Whether the start screen shows the last videos.
    pub show_recent: bool,
    /// Whether speed, picture, tracks and delays belong to the video they were changed for.
    pub remember_videos: bool,
    pub quality: Quality,
    pub upscaling: Upscaling,
    pub interpolation: Interpolation,
    /// The gain of each band in decibels.
    pub equalizer: [f64; BANDS.len()],
    pub even_loudness: bool,
    pub mono: bool,
    /// The speed to start with.
    pub speed: f64,
    pub seek_step: u32,
    /// Whether a single file brings the rest of its folder along.
    pub play_folder: bool,
    pub intros: Intros,
    pub pause_unplugged: bool,
    pub pause_locked: bool,
    /// Whether a pinned window lets go while nothing plays.
    pub pin_while_playing: bool,
    /// Whether the screen gets a rate that suits the video, in fullscreen.
    pub match_rate: bool,
    pub crop_bars: bool,
    /// Whether the window keeps the shape of the video.
    pub lock_ratio: bool,
    /// Where the current video is shared.
    pub port: u16,
    /// The quality that viewers of a shared video get at first, or `None` for the best one that does not take a fast computer to convert to.
    pub share_quality: Option<u32>,
    /// What TVs get of videos in HDR, by their names, if the user has changed it.
    pub tv_hdr: BTreeMap<String, Hdr>,
    /// The properties from `KEPT` that the user has changed.
    mpv: BTreeMap<String, Node>,
    /// There is a file, but it could not be read. It must not be replaced then.
    #[serde(skip)]
    unread: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            window: None,
            maximized: false,
            language: Language::System,
            show_recent: true,
            remember_videos: false,
            quality: Quality::Standard,
            upscaling: Upscaling::default(),
            interpolation: Interpolation::Off,
            equalizer: [0.; BANDS.len()],
            even_loudness: false,
            mono: false,
            speed: 1.,
            seek_step: SEEK_STEP,
            play_folder: true,
            intros: Intros::Button,
            pause_unplugged: true,
            pause_locked: true,
            pin_while_playing: false,
            match_rate: false,
            crop_bars: false,
            lock_ratio: false,
            port: 80,
            share_quality: None,
            tv_hdr: BTreeMap::new(),
            mpv: BTreeMap::new(),
            unread: false,
        }
    }
}

impl Settings {
    /// The names whose defaults `properties` needs.
    pub fn names() -> impl Iterator<Item = &'static str> {
        KEPT.iter().copied().chain(Self::scaling_names())
    }

    fn scaling_names() -> impl Iterator<Item = &'static str> {
        let qualities = [Quality::Fast, Quality::High].into_iter().flat_map(Quality::properties);
        qualities.map(|(name, _)| name).chain(["glsl-shader-opts", "glsl-shaders"])
    }

    /// The mpv properties to set at the start, in order. Whatever still has its default is left out.
    pub fn properties(&self, defaults: &Defaults) -> Vec<(&'static str, Node)> {
        let mut properties: Vec<_> =
            KEPT.iter().filter_map(|name| Some((*name, self.mpv.get(*name)?.clone()))).collect();
        if self.speed != 1. {
            properties.push(("speed", self.speed.into()));
        }
        if self.quality != Quality::Standard || self.upscaling != Upscaling::default() {
            properties.extend(self.scaling(defaults));
        }
        properties
    }

    /// The mpv properties behind quality and upscaling. They share some, so they are always set together and fully replace those of any earlier choice.
    pub fn scaling(&self, defaults: &Defaults) -> BTreeMap<&'static str, Node> {
        let default = |name| (name, defaults.get(name).cloned().unwrap_or_default());
        let mut properties: BTreeMap<_, _> = Self::scaling_names().map(default).collect();
        properties.extend(self.quality.properties());
        if self.upscaling != Upscaling::default() {
            let keeps_scale = self.upscaling.upscaler == Upscaler::Off;
            properties
                .extend(self.upscaling.properties().into_iter().filter(|(name, _)| !(keeps_scale && *name == "scale")));
        }
        // mpv has not told its defaults if it did not start.
        properties.retain(|_, value| *value != Node::None);
        properties
    }

    /// The mpv commands to run at the start.
    pub fn commands(&self) -> Vec<Vec<String>> {
        let mut commands = Vec::new();
        if self.interpolation != Interpolation::Off {
            commands.push(self.interpolation.command());
        }
        if self.even_loudness {
            commands.push(self.loudness_filter());
        }
        if self.equalizes() {
            commands.push(self.equalizer_filter());
        }
        if self.mono {
            commands.push(self.mono_filter());
        }
        if self.seek_step != SEEK_STEP {
            commands.extend(self.seek_keys());
        }
        commands
    }

    pub fn equalizes(&self) -> bool {
        self.equalizer.iter().any(|gain| *gain != 0.)
    }

    /// The command that adds or removes the equalizer. It has a label, so filters from `mpv.conf` stay as they are.
    pub fn equalizer_filter(&self) -> Vec<String> {
        let bands: Vec<_> = BANDS
            .iter()
            .zip(self.equalizer)
            .enumerate()
            .map(|(band, (frequency, gain))| {
                format!("equalizer@b{band}=f={frequency}:t=o:w=1:g={}", gain.clamp(-MAX_GAIN, MAX_GAIN))
            })
            .collect();
        filter(EQUALIZER, self.equalizes().then(|| bands.join(",")))
    }

    /// The command that changes one band of the running equalizer without a gap. It only lasts until mpv sets its filters up again, for example after a seek.
    pub fn gain_command(&self, band: usize) -> Vec<String> {
        let gain = self.equalizer[band].to_string();
        ["af-command", &EQUALIZER[1..], "gain", &gain, &format!("equalizer@b{band}")].map(str::to_owned).into()
    }

    /// The command that adds or removes the filter against loud and quiet scenes.
    pub fn loudness_filter(&self) -> Vec<String> {
        // Looks about a second ahead. The filter's own default of seven would make seeking slow.
        filter(EVEN_LOUDNESS, self.even_loudness.then(|| "dynaudnorm=f=150:g=15:p=0.9".into()))
    }

    /// The command that adds or removes the mix of all channels into one. mpv's `audio-channels=mono` changes nothing on devices that only take stereo, which are most.
    pub fn mono_filter(&self) -> Vec<String> {
        filter(MONO, self.mono.then(|| "aformat=channel_layouts=mono".into()))
    }

    /// The commands that make the arrow keys jump by `seek_step`.
    pub fn seek_keys(&self) -> [Vec<String>; 2] {
        let step = self.seek_step;
        [("RIGHT", format!("seek {step}")), ("LEFT", format!("seek -{step}"))]
            .map(|(key, seek)| vec!["keybind".into(), key.into(), seek])
    }

    /// Takes in a property mpv reports. Returns whether that changed anything.
    fn record(&mut self, name: &str, value: Node, default: &Node) -> bool {
        if same(self.mpv.get(name).unwrap_or(default), &value) {
            return false;
        }
        if same(default, &value) {
            self.mpv.remove(name);
        } else {
            self.mpv.insert(name.to_owned(), value);
        }
        true
    }
}

fn filter(label: &str, graph: Option<String>) -> Vec<String> {
    let args = match graph {
        Some(graph) => ["add", &format!("{label}:lavfi=[{graph}]")].map(str::to_owned),
        None => ["remove", label].map(str::to_owned),
    };
    [vec!["af".into()], args.into()].concat()
}

/// mpv sends whole numbers as either type.
pub fn same(a: &Node, b: &Node) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

fn file() -> PathBuf {
    paths::config_dir().join("settings.json")
}

/// Reads the settings. Without a usable file there are the defaults.
pub fn load() -> Settings {
    read(&file())
}

fn read(file: &Path) -> Settings {
    let text = match fs::read(file) {
        Ok(text) => text,
        Err(error) => {
            let unread = error.kind() != ErrorKind::NotFound;
            if unread {
                log::error!("nothing will be saved, as the settings could not be read: {}: {error}", file.display());
            }
            return Settings { unread, ..Settings::default() };
        }
    };
    serde_json::from_slice(&text).unwrap_or_else(|error| {
        let backup = file.with_extension("json.bak");
        log::error!("starting with new settings, the old ones are in {}: {error}", backup.display());
        if let Err(error) = fs::rename(file, &backup) {
            log::error!("{}: {error}", backup.display());
        }
        Settings::default()
    })
}

/// Replaces the file in one step, so that a crash or a full disk never leaves half of it.
pub fn write(file: &Path, settings: &impl Serialize) -> anyhow::Result<()> {
    if let Some(directory) = file.parent() {
        fs::create_dir_all(directory)?;
    }
    let temporary = file.with_extension(format!("{}.tmp", std::process::id()));
    let written = File::create(&temporary).and_then(|mut target| {
        target.write_all(&serde_json::to_vec_pretty(settings)?)?;
        target.sync_all()
    });
    if let Err(error) = written.and_then(|()| fs::rename(&temporary, file)) {
        let _ = fs::remove_file(&temporary);
        return Err(error.into());
    }
    Ok(())
}

/// Writes what has changed since `before` into the file as it is now. Windows are programs of their own, and none undoes what another has saved.
fn save(file: &Path, before: &Settings, after: &Settings) -> anyhow::Result<()> {
    let fields = |settings| serde_json::from_value::<Map<_, _>>(serde_json::to_value(settings)?);
    let (before, after) = (fields(before)?, fields(after)?);
    let mut now = match fs::read(file) {
        Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|_| after.clone()),
        Err(error) if error.kind() == ErrorKind::NotFound => after.clone(),
        Err(error) => return Err(error.into()),
    };
    merge(&mut now, &before, &after);
    write(file, &now)
}

fn merge(now: &mut Map<String, Value>, before: &Map<String, Value>, after: &Map<String, Value>) {
    for name in before.keys().chain(after.keys()).filter(|name| before.get(*name) != after.get(*name)) {
        match (now.get_mut(name), before.get(name), after.get(name)) {
            // Each mpv property is a choice of its own.
            (Some(Value::Object(now)), Some(Value::Object(before)), Some(Value::Object(after))) if name == "mpv" => {
                merge(now, before, after);
            }
            (.., Some(value)) => drop(now.insert(name.clone(), value.clone())),
            (.., None) => drop(now.remove(name)),
        }
    }
}

/// Writes what arrives once nothing newer has come for a while, and at the end. `saved` is what this window knows of the file.
fn keep_writing(file: &Path, mut saved: Settings, changes: &mpsc::Receiver<Settings>) {
    while let Ok(mut settings) = changes.recv() {
        while let Ok(newer) = changes.recv_timeout(SAVE_AFTER) {
            settings = newer;
        }
        match save(file, &saved, &settings) {
            Ok(()) => saved = settings,
            // What is missing in the file goes there with the next change.
            Err(error) => log::error!("the settings could not be saved: {error:#}"),
        }
    }
}

/// Public so that views can follow its changes.
pub struct Store {
    settings: Settings,
    /// As they were at the start.
    loaded: Settings,
    defaults: Defaults,
    /// The properties changed in the app since the start.
    touched: HashSet<String>,
    /// Started with the first change.
    writer: Option<(mpsc::Sender<Settings>, JoinHandle<()>)>,
}

impl Global for Store {}

impl Store {
    fn save(&mut self) {
        if self.settings.unread {
            return;
        }
        let (changes, _) = self.writer.get_or_insert_with(|| {
            let (sender, receiver) = mpsc::channel();
            let loaded = self.loaded.clone();
            let write = move || keep_writing(&file(), loaded, &receiver);
            (sender, thread::Builder::new().name("settings".into()).spawn(write).expect("Windows can start a thread"))
        });
        let _ = changes.send(self.settings.clone());
    }
}

pub fn init(settings: Settings, cx: &mut App) {
    cx.set_global(Store {
        loaded: settings.clone(),
        settings,
        defaults: Defaults::new(),
        touched: HashSet::new(),
        writer: None,
    });
    cx.on_app_quit(|cx| {
        if let Some((changes, thread)) = cx.global_mut::<Store>().writer.take() {
            // The thread writes what is left and ends.
            drop(changes);
            let _ = thread.join();
        }
        async {}
    })
    .detach();
}

pub fn get(cx: &App) -> &Settings {
    &cx.global::<Store>().settings
}

/// Changes the settings that are not mpv properties, redraws and saves.
pub fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    let store = cx.global_mut::<Store>();
    let before = store.settings.clone();
    change(&mut store.settings);
    if store.settings != before {
        store.save();
        cx.refresh_windows();
    }
}

/// Changes an mpv property. If it is one of those to keep, it is remembered as soon as mpv has taken it.
pub fn set(player: &Player, name: &str, value: impl Into<Node>, cx: &mut App) {
    cx.global_mut::<Store>().touched.insert(name.to_owned());
    player.set(name, value);
}

/// Gives a property back to mpv and `mpv.conf`.
pub fn reset(player: &Player, name: &str, cx: &mut App) {
    if let Some(value) = cx.global::<Store>().defaults.get(name).cloned() {
        set(player, name, value, cx);
    }
}

/// Changes quality or upscaling.
pub fn scale(player: &Player, change: impl FnOnce(&mut Settings), cx: &mut App) {
    update(cx, change);
    let store = cx.global::<Store>();
    for (name, value) in store.settings.scaling(&store.defaults) {
        player.set(name, value);
    }
}

/// Chooses how motion between two frames gets smoother: with mpv's `blend` of both, with new ones, or not at all.
pub fn smooth(player: &Player, blend: bool, interpolation: Interpolation, cx: &mut App) {
    update(cx, |settings| settings.interpolation = interpolation);
    player.command(&interpolation.command());
    set(player, "interpolation", blend, cx);
    // Each frame only stays equally long when mpv follows the screen instead of the sound.
    if blend || interpolation != Interpolation::Off {
        set(player, "video-sync", "display-resample", cx);
    } else {
        reset(player, "video-sync", cx);
    }
}

/// Learns what mpv said before the settings were applied.
pub fn set_defaults(defaults: Defaults, cx: &mut App) {
    cx.global_mut::<Store>().defaults = defaults;
}

/// Remembers a property mpv reports, if it is to be kept and the user has changed it.
pub fn observe(name: &str, value: &Node, cx: &mut App) {
    if *value == Node::None || !KEPT.contains(&name) {
        return;
    }
    let store = cx.global_mut::<Store>();
    if !FOLLOWED.contains(&name) && !store.touched.contains(name) {
        return;
    }
    let default = store.defaults.get(name).unwrap_or(&Node::None);
    if store.settings.record(name, value.clone(), default) {
        store.save();
    }
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt;

    use gpui::{point, px, size};
    use karfunkel_core::upscaling::ChromaUpscaler;

    use super::*;

    fn directory(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("karfunkel-settings-{}-{name}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn defaults() -> Defaults {
        let mut defaults: Defaults = Settings::names().map(|name| (name, Node::String("default".into()))).collect();
        defaults.insert("volume", Node::Double(100.));
        defaults
    }

    fn changed() -> Settings {
        let mut settings = Settings {
            window: Some(Bounds::new(point(px(-1200.5), px(40.)), size(px(800.), px(450.25)))),
            maximized: true,
            language: Language::German,
            show_recent: false,
            remember_videos: true,
            quality: Quality::High,
            upscaling: Upscaling { upscaler: Upscaler::Fsrcnnx8, chroma: ChromaUpscaler::KrigBilateral, sharpen: 0.5 },
            even_loudness: true,
            speed: 1.25,
            seek_step: 10,
            play_folder: false,
            pause_locked: false,
            crop_bars: true,
            port: 8080,
            tv_hdr: [("Bedroom".to_owned(), Hdr { dolby_vision: false, ..Hdr::default() })].into(),
            ..Settings::default()
        };
        settings.equalizer[2] = -3.5;
        settings.record("volume", Node::Double(150.), &Node::Double(100.));
        settings.record("volume-max", Node::Double(200.), &Node::Double(130.));
        settings.record("alang", vec!["de"].into(), &Node::Array(vec![]));
        settings.record("mute", true.into(), &false.into());
        settings
    }

    #[test]
    fn survives_a_restart() {
        let directory = directory("restart");
        let file = directory.join("new").join("settings.json");
        write(&file, &changed()).unwrap();
        assert_eq!(read(&file), changed());
        write(&file, &Settings::default()).unwrap();
        assert_eq!(read(&file), Settings::default(), "an existing file is replaced");
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1, "no temporary file stays");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn windows_keep_each_others_changes() {
        let directory = directory("windows");
        let file = directory.join("settings.json");
        let start = changed();
        save(&file, &Settings::default(), &start).unwrap();
        assert_eq!(read(&file), start, "a missing file gets everything");

        // One window changes this, and another one, which has not noticed, that.
        let mut one = start.clone();
        one.remember_videos = false;
        one.record("volume", Node::Double(80.), &Node::Double(100.));
        one.record("mute", false.into(), &false.into());
        save(&file, &start, &one).unwrap();
        let mut other = start.clone();
        other.port = 9000;
        other.record("alang", vec!["en"].into(), &Node::Array(vec![]));
        save(&file, &start, &other).unwrap();

        one.port = 9000;
        one.record("alang", vec!["en"].into(), &Node::Array(vec![]));
        assert_eq!(read(&file), one);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_bad_file_never_stops_the_start() {
        let directory = directory("bad");
        let file = directory.join("settings.json");
        assert_eq!(read(&file), Settings::default(), "missing");
        for damaged in ["", "{\"port\":", "{\"port\": \"eighty\"}", "{\"equalizer\": [1]}", "\u{0}\u{0}"] {
            fs::write(&file, damaged).unwrap();
            assert_eq!(read(&file), Settings::default(), "{damaged:?}");
            assert!(!file.exists());
            assert_eq!(fs::read_to_string(directory.join("settings.json.bak")).unwrap(), damaged);
        }
        fs::write(&file, r#"{"from_the_future": {"a": 1}, "port": 8000, "mpv": {"volume": 40}}"#).unwrap();
        let settings = read(&file);
        assert_eq!(settings.port, 8000);
        assert_eq!(settings.properties(&defaults()), [("volume", Node::Int(40))]);
        assert!(file.exists());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_locked_file_is_not_replaced() {
        let directory = directory("locked");
        let file = directory.join("settings.json");
        assert!(!read(&file).unread, "missing");
        write(&file, &changed()).unwrap();
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
        assert!(read(&file).unread);
        drop(lock);
        assert_eq!(read(&file), changed());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn defaults_leave_mpv_alone() {
        assert_eq!(Settings::default().properties(&defaults()), []);
        assert_eq!(Settings::default().commands(), Vec::<Vec<String>>::new());
    }

    #[test]
    fn choices_become_properties() {
        let settings = changed();
        let properties = settings.properties(&defaults());
        let position = |name| properties.iter().position(|(other, _)| *other == name);
        assert!(position("volume-max") < position("volume"), "{properties:?}");
        let value = |name| &properties[position(name).unwrap()].1;
        assert_eq!(value("volume").as_f64(), Some(150.));
        assert_eq!(value("speed").as_f64(), Some(1.25));
        assert_eq!(value("alang").items(), ["de".into()]);
        assert_eq!(value("glsl-shaders").items().len(), 2 + 1);
        assert_eq!(value("scale").as_str(), Some("lanczos"), "the shader's own scaler wins over the quality");
        assert_eq!(value("scale-antiring").as_f64(), Some(0.6));

        let mut foreign = Settings::default();
        foreign.mpv.insert("input-ipc-server".into(), "x".into());
        assert_eq!(foreign.properties(&defaults()), [], "only known properties are applied");
    }

    #[test]
    fn choices_become_commands() {
        let commands: Vec<_> = changed().commands().into_iter().map(|command| command.join(" ")).collect();
        assert_eq!(commands.len(), 4);
        assert!(commands[0].starts_with("af add @karfunkel-loudness:lavfi=[dynaudnorm="));
        assert!(commands[1].contains("equalizer@b2=f=125:t=o:w=1:g=-3.5,"), "{}", commands[1]);
        assert_eq!(commands[2..], ["keybind RIGHT seek 10", "keybind LEFT seek -10"]);
        assert_eq!(changed().gain_command(2).join(" "), "af-command karfunkel-equalizer gain -3.5 equalizer@b2");
        assert_eq!(Settings::default().equalizer_filter().join(" "), "af remove @karfunkel-equalizer");
        let mut deafening = Settings::default();
        deafening.equalizer[0] = 500.;
        assert!(deafening.equalizer_filter().join(" ").contains("g=12,"));
    }

    #[test]
    fn scaling_replaces_every_earlier_choice() {
        let defaults = defaults();
        let default = Node::String("default".into());
        let names: Vec<_> = Settings::default().scaling(&defaults).into_keys().collect();
        assert!(Settings::default().scaling(&defaults).values().all(|value| *value == default));
        for quality in [Quality::Fast, Quality::Standard, Quality::High] {
            for upscaling in [Upscaling::default(), Upscaling { sharpen: 1., ..Upscaling::default() }] {
                let scaling = Settings { quality, upscaling, ..Settings::default() }.scaling(&defaults);
                assert_eq!(scaling.keys().copied().collect::<Vec<_>>(), names);
                // Sharpening alone does not change the scaler.
                let scale = match quality {
                    Quality::Fast => "bilinear",
                    Quality::Standard => "default",
                    Quality::High => "ewa_lanczossharp",
                };
                assert_eq!(scaling["scale"].as_str(), Some(scale));
            }
        }
    }

    #[test]
    fn only_differences_are_recorded() {
        let mut settings = Settings::default();
        let default = Node::Double(100.);
        assert!(!settings.record("volume", Node::Int(100), &default), "the same number in another type");
        assert!(settings.record("volume", Node::Double(50.), &default));
        assert!(!settings.record("volume", Node::Double(50.), &default));
        assert!(settings.record("volume", Node::Double(100.), &default));
        assert_eq!(settings, Settings::default(), "back at the default, mpv.conf decides again");
    }
}
