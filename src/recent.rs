//! The videos watched last, for the start screen.
//!
//! They are in a file of their own that every window reads anew for each change, as windows are programs of their own. mpv's thread adds a video when it closes.

use std::{
    collections::HashSet,
    env,
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, ErrorKind, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use serde::{Deserialize, Serialize};

/// How many are remembered: more than there is room for, as some may be gone.
const MOST: usize = 30;
/// How far before its last position a video goes on, in seconds, so that nothing is missed.
const BACK: f64 = 5.;

/// Whether videos are remembered. mpv's thread has to know, so this is not part of the app's state.
// shortcut: other open windows go on remembering until they close, just as they keep all settings; read the file again once windows share them.
static ON: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Video {
    pub path: String,
    pub title: String,
    /// In seconds. The duration is 0 when it is unknown.
    pub position: f64,
    pub duration: f64,
    /// mpv's name for the transfer function, which tells HDR apart.
    pub gamma: String,
}

impl Video {
    /// Where to go on. `None` for the start: right after it there is nothing to go back to, and what is over starts anew.
    pub fn resume(&self) -> Option<f64> {
        (self.position > BACK && !self.is_over()).then_some(self.position - BACK)
    }

    fn is_over(&self) -> bool {
        self.duration > 0. && self.position > self.duration - 1.
    }

    /// How much of it has been watched, from 0 to 1.
    pub fn progress(&self) -> f32 {
        if self.duration > 0. { (self.position / self.duration).clamp(0., 1.) as f32 } else { 0. }
    }

    /// The time its picture is from. The end is mostly black.
    pub fn picture_time(&self) -> f64 {
        if self.is_over() { self.duration / 5. } else { self.position }
    }

    /// The file with its picture. The name changes with the position, so an old picture never shows.
    pub fn picture(&self) -> PathBuf {
        folder().join(self.picture_name())
    }

    fn picture_name(&self) -> String {
        let mut hasher = DefaultHasher::new();
        (&self.path, self.picture_time().to_bits()).hash(&mut hasher);
        format!("{:016x}.jpg", hasher.finish())
    }
}

fn folder() -> PathBuf {
    env::var_os("LOCALAPPDATA").map_or_else(env::temp_dir, PathBuf::from).join("Karfunkel").join("recent")
}

/// Switches remembering on or off. Off also deletes what there is.
pub fn switch(on: bool) {
    ON.store(on, Ordering::Relaxed);
    if !on {
        report(delete(&folder()));
    }
}

/// Puts a video first, in place of its older entry.
pub fn add(video: Video) {
    if ON.load(Ordering::Relaxed) {
        report(change(&folder(), |videos| {
            videos.retain(|other| other.path != video.path);
            videos.insert(0, video);
        }));
    }
}

/// Forgets one video, or all.
pub fn remove(path: Option<&str>) {
    report(match path {
        Some(path) => change(&folder(), |videos| videos.retain(|video| video.path != path)),
        None => delete(&folder()),
    });
}

/// All of them, the newest first.
pub fn list() -> Vec<Video> {
    read(&folder()).unwrap_or_else(|error| {
        report(Err(error));
        Vec::new()
    })
}

fn report(result: io::Result<()>) {
    if let Err(error) = result {
        log::error!("recent videos: {error}");
    }
}

fn read(folder: &Path) -> io::Result<Vec<Video>> {
    match File::open(folder.join("list.json")) {
        Ok(file) => {
            file.lock_shared()?;
            parse(&file)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

fn parse(mut file: &File) -> io::Result<Vec<Video>> {
    let mut text = Vec::new();
    file.read_to_end(&mut text)?;
    // Only a list for convenience: a damaged one starts over.
    Ok(serde_json::from_slice(&text).unwrap_or_default())
}

fn change(folder: &Path, edit: impl FnOnce(&mut Vec<Video>)) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let mut file =
        File::options().read(true).write(true).create(true).truncate(false).open(folder.join("list.json"))?;
    file.lock()?;
    let mut videos = parse(&file)?;
    edit(&mut videos);
    videos.truncate(MOST);
    file.set_len(0)?;
    file.rewind()?;
    file.write_all(&serde_json::to_vec_pretty(&videos)?)?;
    // Pictures nobody needs any more.
    let names: HashSet<_> = videos.iter().map(Video::picture_name).collect();
    for entry in fs::read_dir(folder)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".jpg") && !names.contains(&name) {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}

fn delete(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(path: &str, position: f64) -> Video {
        Video { path: path.into(), title: path.into(), position, duration: 100., gamma: String::new() }
    }

    #[test]
    fn the_newest_comes_first_and_only_once() {
        let folder = env::temp_dir().join(format!("karfunkel-recent-{}", std::process::id()));
        assert_eq!(read(&folder).unwrap(), []);
        let add = |video: Video| {
            change(&folder, |videos| {
                videos.retain(|other| other.path != video.path);
                videos.insert(0, video);
            })
            .unwrap();
        };
        add(video("a", 10.));
        add(video("b", 20.));
        let (old, new) = (folder.join(video("a", 10.).picture_name()), folder.join(video("a", 30.).picture_name()));
        fs::write(&old, "").unwrap();
        fs::write(&new, "").unwrap();
        add(video("a", 30.));
        assert_eq!(read(&folder).unwrap(), [video("a", 30.), video("b", 20.)]);
        assert!(!old.exists() && new.exists(), "only the picture of the last position stays");
        (0..40).for_each(|index| add(video(&index.to_string(), 1.)));
        assert_eq!(read(&folder).unwrap().len(), MOST);
        fs::write(folder.join("list.json"), "[{").unwrap();
        assert_eq!(read(&folder).unwrap(), [], "a damaged list starts over");
        delete(&folder).unwrap();
        delete(&folder).unwrap();
        assert!(!folder.exists());
    }

    #[test]
    fn goes_on_a_little_earlier() {
        assert_eq!(video("", 43.).resume(), Some(38.));
        assert_eq!(video("", 4.).resume(), None);
        assert_eq!(video("", 99.96).resume(), None, "over");
        assert_eq!(Video { duration: 0., ..video("", 99.96) }.resume(), Some(94.96), "without a known length");
        assert_eq!(video("", 99.96).picture_time(), 20.);
        assert_eq!((video("", 25.).progress(), Video::default().progress()), (0.25, 0.));
    }
}
