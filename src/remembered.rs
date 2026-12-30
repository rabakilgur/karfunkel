//! Settings that belong to one video, if the user wants that: they come back with it, and the next one starts with the general values again.
//!
//! mpv's own resume files can't do this: they are only written when mpv quits, and leave out what equals `mpv.conf` even if the general value is another one.

use std::{
    collections::BTreeMap,
    env, fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use karfunkel_core::mpv::{Mpv, Node};

use crate::settings;

/// Not `video-crop`: only the app sets it, and finds the bars anew each time.
const NAMES: &[&str] = &[
    "speed",
    "brightness",
    "contrast",
    "saturation",
    "gamma",
    "hue",
    "deinterlace",
    "panscan",
    "video-zoom",
    "video-pan-x",
    "video-pan-y",
    "video-aspect-override",
    "video-rotate",
];

/// Unlike the properties, these options say `auto` until the user chooses a track.
const TRACKS: &[&str] = &["options/vid", "options/aid", "options/sid", "audio-delay", "sub-delay"];

/// What mpv stops for, so that nothing of a video gets lost or stays. At `on_load`, tracks would be too early: mpv forgets those chosen by number when the last video had other tracks.
pub const HOOKS: &[&str] = &["on_load", "on_preloaded", "on_unload", "on_after_end_file"];

/// What casting changes here while a TV plays, without the user having chosen it for the video.
const CAST: &[&str] = &["speed", "options/vid"];

/// While a TV plays, the video it began with and the speed that had.
static ON_TV: Mutex<Option<(String, f64)>> = Mutex::new(None);

pub fn on_tv(began_with: Option<(String, f64)>) {
    *ON_TV.lock().unwrap_or_else(PoisonError::into_inner) = began_with;
}

type Values = BTreeMap<String, Node>;

#[derive(Default)]
pub struct Remembered {
    pub on: bool,
    /// For all videos without a value of their own.
    general: Values,
    /// The one mpv is busy with, and whether it could be opened.
    video: Option<(String, bool)>,
}

impl Remembered {
    /// Learns the general values. Called before the first video.
    pub fn start(&mut self, mpv: &Mpv) {
        self.general = NAMES.iter().chain(TRACKS).map(|name| ((*name).to_owned(), mpv.get(name))).collect();
    }

    /// The general value was changed in the settings.
    pub fn set_general(&mut self, name: &str, value: Node) {
        self.general.insert(name.to_owned(), value);
    }

    /// What the current video starts with, if videos keep their own values.
    pub fn first_value(&self, name: &str) -> Option<Node> {
        let (path, _) = self.video.as_ref().filter(|_| self.on)?;
        read(&file(path)).remove(name).or_else(|| self.general.get(name).cloned())
    }

    /// `mpv` is `None` while it still starts.
    pub fn switch(&mut self, on: bool, mpv: Option<&Mpv>) {
        let changed = std::mem::replace(&mut self.on, on) != on;
        let Some(mpv) = mpv.filter(|_| changed) else { return };
        match &self.video {
            Some((path, _)) if on => apply(&read(&file(path)), mpv),
            Some(_) => apply(self.general.iter().filter(|(name, _)| NAMES.contains(&name.as_str())), mpv),
            // The last video may have left some of its own.
            None if on => apply(&self.general, mpv),
            None => {}
        }
    }

    /// Takes in a property that has changed. Returns whether that only concerns the current video, so that it must not get into the settings.
    pub fn observe(&mut self, name: &str, value: &Node) -> bool {
        if !NAMES.contains(&name) {
            return false;
        }
        let own = self.on && self.video.is_some();
        // Without the option, the others also last beyond the video, but only until the app closes.
        if !own && (self.video.is_none() || settings::KEPT.contains(&name)) && *value != Node::None {
            self.set_general(name, value.clone());
        }
        own
    }

    pub fn loaded(&mut self) {
        if let Some((_, loaded)) = &mut self.video {
            *loaded = true;
        }
    }

    /// Does what is to be done at one of `HOOKS`.
    pub fn hook(&mut self, name: &str, mpv: &Mpv) {
        match name {
            "on_load" => {
                let path = mpv.get("path").as_str().unwrap_or_default().to_owned();
                if self.on {
                    apply(&read(&file(&path)), mpv);
                }
                self.video = Some((path, false));
            }
            "on_preloaded" => {
                if let Some((path, _)) = &self.video
                    && self.on
                {
                    apply(read(&file(path)).iter().filter(|(name, _)| TRACKS.contains(&name.as_str())), mpv);
                }
            }
            "on_unload" => {
                if let Some((path, true)) = &self.video
                    && self.on
                {
                    let mut values = self.general.keys().map(|name| (name.clone(), mpv.get(name))).collect();
                    let file = file(path);
                    if let Some((first, speed)) = &*ON_TV.lock().unwrap_or_else(PoisonError::into_inner) {
                        let mut before = read(&file);
                        if first == path {
                            before.insert("speed".into(), (*speed).into());
                        }
                        leave_out_tv(&mut values, before);
                    }
                    if let Err(error) = write(&file, &own(&self.general, values)) {
                        log::error!("{}: {error:#}", file.display());
                    }
                }
            }
            _ => {
                if self.on {
                    apply(&self.general, mpv);
                }
                self.video = None;
            }
        }
    }
}

/// Only what differs, so that a video follows the general values in everything else.
fn own(general: &Values, mut values: Values) -> Values {
    values.retain(|name, value| {
        *value != Node::None && !general.get(name).is_some_and(|other| settings::same(other, value))
    });
    values
}

/// Puts what a TV has changed back to what was remembered before.
fn leave_out_tv(values: &mut Values, mut before: Values) {
    for name in CAST {
        values.insert((*name).to_owned(), before.remove(*name).unwrap_or(Node::None));
    }
}

fn apply<'a>(values: impl IntoIterator<Item = (&'a String, &'a Node)>, mpv: &Mpv) {
    for (name, value) in values {
        if *value != Node::None
            && let Err(error) = mpv.set(name, value.clone())
        {
            log::error!("{error:#}");
        }
    }
}

/// The path is not readable from the name, like in mpv's own resume files.
fn file(path: &str) -> PathBuf {
    let folder = env::var_os("LOCALAPPDATA").map_or_else(env::temp_dir, PathBuf::from).join("Karfunkel");
    folder.join("videos").join(format!("{:016x}.json", hash(path)))
}

/// FNV-1a. The hash of the standard library may change with its version, and all would be forgotten.
fn hash(path: &str) -> u64 {
    // Windows doesn't tell upper and lower case apart.
    let path = path.replace('/', "\\").to_lowercase();
    path.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3))
}

fn read(file: &Path) -> Values {
    let mut values: Values = match fs::read(file) {
        Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|error| {
            log::error!("{}: {error}", file.display());
            Values::new()
        }),
        Err(error) => {
            if error.kind() != ErrorKind::NotFound {
                log::error!("{}: {error}", file.display());
            }
            Values::new()
        }
    };
    values.retain(|name, _| NAMES.iter().chain(TRACKS).any(|known| known == name));
    values
}

fn write(file: &Path, values: &Values) -> anyhow::Result<()> {
    if values.is_empty() {
        return match fs::remove_file(file) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        };
    }
    settings::write(file, values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(values: &[(&str, f64)]) -> Values {
        values.iter().map(|(name, value)| ((*name).to_owned(), (*value).into())).collect()
    }

    #[test]
    fn keeps_what_differs_from_the_general_values() {
        let general = values(&[("speed", 1.), ("brightness", 10.), ("hue", 0.)]);
        let mut now = values(&[("speed", 1.), ("brightness", 0.), ("hue", 0.)]);
        now.insert("hue".into(), 0_i64.into());
        assert_eq!(own(&general, now), values(&[("brightness", 0.)]), "a neutral value is a choice as well");
    }

    #[test]
    fn a_tv_changes_nothing_that_is_remembered() {
        let general = values(&[("speed", 1.5), ("options/vid", 1.), ("options/aid", 1.)]);
        let mut now = values(&[("speed", 1.), ("options/aid", 2.)]);
        now.insert("options/vid".into(), "no".into());
        leave_out_tv(&mut now, values(&[("speed", 2.)]));
        assert_eq!(own(&general, now), values(&[("speed", 2.), ("options/aid", 2.)]));
    }

    #[test]
    fn a_video_keeps_its_values_to_itself() {
        let mut remembered = Remembered { on: true, ..Remembered::default() };
        assert!(!remembered.observe("brightness", &5_i64.into()), "without a video, it is for all");
        remembered.video = Some(("a".into(), true));
        assert!(remembered.observe("brightness", &9_i64.into()));
        assert!(!remembered.observe("volume", &50_i64.into()), "never belongs to a video");
        remembered.on = false;
        assert!(!remembered.observe("hue", &7_i64.into()));
        remembered.observe("speed", &2_i64.into());
        let general = [("brightness".to_owned(), 5_i64.into()), ("hue".to_owned(), 7_i64.into())];
        assert_eq!(remembered.general, general.into(), "only colours are kept anyway");
    }

    #[test]
    fn files_are_found_again_and_checked() {
        assert_eq!(hash(r"C:\Videos\Ä.mkv"), hash("c:/videos/ä.MKV"));
        assert_eq!(hash("a"), 0xaf63_dc4c_8601_ec8c, "must never change");
        let folder = env::temp_dir().join(format!("karfunkel-videos-{}", std::process::id()));
        let file = folder.join("a.json");
        write(&file, &values(&[("speed", 1.5), ("volume", 3.)])).unwrap();
        assert_eq!(read(&file), values(&[("speed", 1.5)]), "nothing else can be set this way");
        write(&file, &Values::new()).unwrap();
        assert!(!file.exists());
        write(&file, &Values::new()).unwrap();
        fs::remove_dir_all(folder).unwrap();
    }
}
