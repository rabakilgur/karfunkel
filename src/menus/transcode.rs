//! Converts the current file, one at a time and also while the sheet is closed.

use std::path::{Path, PathBuf};

use gpui::{App, AppContext as _, Context, Entity, EntityId, Global, SharedString, Task};
use karfunkel_core::transcode::{AudioCodec, Container, Job, Options, Progress, Quality, VideoCodec};

use crate::{
    language::{message, tr},
    player::{
        Player,
        state::{State, TrackKind},
    },
    window::toast,
};

mod view;

pub use view::{CloseApp, menu_row, show};

/// The heights to scale down to.
const HEIGHTS: [u32; 5] = [2160, 1440, 1080, 720, 480];

struct Current(Entity<Convert>);

impl Global for Current {}

/// The app's only converter.
pub fn converter(cx: &App) -> &Entity<Convert> {
    &cx.global::<Current>().0
}

pub struct Convert {
    source: Source,
    choices: Choices,
    /// Folder and name of the output, without its extension.
    folder: PathBuf,
    name: String,
    /// The first free name for them.
    output: PathBuf,
    naming: Option<Task<()>>,
    phase: Phase,
    job: Option<Job>,
    running: Option<Task<()>>,
    /// What shows the converter, while the sheet is open.
    view: Option<EntityId>,
    /// Whether the user wants to close the app and has to decide about the conversion first.
    asking: bool,
}

/// What of the input matters here.
#[derive(Clone, Debug, Default, PartialEq)]
struct Source {
    path: PathBuf,
    duration: f64,
    /// `None` without a video.
    height: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    Choosing,
    Running { fraction: f32, speed: f32, cancelling: bool },
    Done,
    Failed(SharedString),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Choices {
    container: Container,
    video: VideoCodec,
    audio: AudioCodec,
    quality: Quality,
    max_height: Option<u32>,
    hardware: bool,
}

impl Default for Choices {
    fn default() -> Self {
        let container = Container::default();
        Self {
            container,
            video: container.video_codecs()[0],
            audio: container.audio_codecs()[0],
            quality: Quality::default(),
            max_height: None,
            hardware: true,
        }
    }
}

impl Choices {
    /// Keeps the codecs if the new container can hold them.
    fn set_container(&mut self, container: Container) {
        self.container = container;
        let (video, audio) = (container.video_codecs(), container.audio_codecs());
        if !video.contains(&self.video) {
            self.video = video[0];
        }
        if !audio.contains(&self.audio) {
            self.audio = audio[0];
        }
    }

    fn encodes_video(&self) -> bool {
        !matches!(self.video, VideoCodec::Copy | VideoCodec::Remove)
    }

    /// Whether the graphics card can help. There is no encoder for VP9.
    fn takes_hardware(&self) -> bool {
        self.encodes_video() && self.video != VideoCodec::Vp9
    }

    fn takes_quality(&self) -> bool {
        self.encodes_video() || !matches!(self.audio, AudioCodec::Copy | AudioCodec::Remove | AudioCodec::Flac)
    }
}

impl Source {
    fn of(state: &State) -> Option<Self> {
        Some(Self {
            path: state.file()?.to_owned(),
            duration: state.length().unwrap_or(0.),
            height: state
                .own_track(TrackKind::Video)
                .filter(|track| !track.still)
                .map(|track| track.height.and_then(|height| height.try_into().ok()).unwrap_or(0)),
        })
    }

    /// The heights that make this video smaller.
    fn heights(&self) -> impl Iterator<Item = u32> {
        HEIGHTS.into_iter().filter(|height| self.height.is_some_and(|source| *height < source))
    }
}

/// `film.mp4`, or the first of `film (2).mp4`, `film (3).mp4`… that does not exist yet.
fn free_name(folder: &Path, name: &str, extension: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let first = folder.join(format!("{name}.{extension}"));
    if !exists(&first) {
        return first;
    }
    (2..)
        .map(|number| folder.join(format!("{name} ({number}).{extension}")))
        .find(|path| !exists(path))
        .expect("some number is free")
}

/// Splits what the user typed in the save dialog into a name and, if it says so, the container.
fn typed_name(path: &Path) -> (String, Option<Container>) {
    let text = |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    let extension = text(path.extension());
    match Container::ALL.into_iter().find(|container| extension.eq_ignore_ascii_case(container.extension())) {
        Some(container) => (text(path.file_stem()), Some(container)),
        // Whatever follows the dot belongs to the name, as in `film.v2`.
        None => (text(path.file_name()), None),
    }
}

/// `About 3 min left`, once ffmpeg knows how fast it is.
fn time_left(fraction: f32, speed: f32, duration: f64) -> Option<String> {
    if speed <= 0. || duration <= 0. {
        return None;
    }
    let minutes = (duration * f64::from(1. - fraction) / f64::from(speed) / 60.).round() as u64;
    Some(match (minutes / 60, minutes % 60) {
        (0, 0) => tr("Less than a minute left").into(),
        (0, minutes) => tr("About {} min left").with(&[&minutes]),
        (hours, 0) => tr("About {} h left").with(&[&hours]),
        (hours, minutes) => tr("About {} h {} min left").with(&[&hours, &minutes]),
    })
}

fn file_name(path: &Path) -> SharedString {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned().into()
}

impl Convert {
    /// Makes the converter that `converter` returns.
    pub fn init(cx: &mut App) -> Entity<Self> {
        let convert = cx.new(|cx| {
            // Waits until ffmpeg has ended and the partial file is gone.
            cx.on_app_quit(|this: &mut Self, _| {
                this.job = None;
                async {}
            })
            .detach();
            Self {
                source: Source::default(),
                choices: Choices::default(),
                folder: PathBuf::new(),
                name: String::new(),
                output: PathBuf::new(),
                naming: None,
                phase: Phase::Choosing,
                job: None,
                running: None,
                view: None,
                asking: false,
            }
        });
        cx.set_global(Current(convert.clone()));
        convert
    }

    /// How far the running conversion is, from 0 to 1.
    pub fn progress(&self) -> Option<f32> {
        match self.phase {
            Phase::Running { fraction, .. } => Some(fraction),
            _ => None,
        }
    }

    /// Before the sheet opens. Gets ready for the current file, unless there is still something to say about the last one. `false` if it can't be converted.
    fn prepare(&mut self, player: &Player, cx: &mut Context<Self>) -> bool {
        let source = Source::of(player.state(cx));
        // A toast has already said so.
        if self.phase == Phase::Done && source.as_ref().is_some_and(|source| source.path != self.source.path) {
            self.phase = Phase::Choosing;
        }
        if self.phase == Phase::Choosing {
            let Some(source) = source else { return false };
            if self.choices.max_height.is_some_and(|height| !source.heights().any(|offered| offered == height)) {
                self.choices.max_height = None;
            }
            self.folder = source.path.parent().unwrap_or(Path::new("")).to_owned();
            self.name = source.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            self.source = source;
            self.find_name(cx);
        }
        true
    }

    /// Before the app closes: whether to wait for the user's answer, for which the sheet has to be open. Asks only once.
    pub fn ask(&mut self, cx: &mut Context<Self>) -> bool {
        let ask = matches!(self.phase, Phase::Running { cancelling: false, .. }) && !self.asking;
        if ask {
            self.asking = true;
            cx.notify();
        }
        ask
    }

    /// The sheet is gone. What it has shown last does not have to be shown again.
    fn closed(&mut self, view: EntityId) {
        // Another one may have taken its place.
        if self.view != Some(view) {
            return;
        }
        (self.view, self.asking) = (None, false);
        if self.progress().is_none() {
            self.phase = Phase::Choosing;
        }
    }

    fn choose(&mut self, change: impl FnOnce(&mut Choices), cx: &mut Context<Self>) {
        let container = self.choices.container;
        change(&mut self.choices);
        if self.choices.container != container {
            self.find_name(cx);
        }
        cx.notify();
    }

    /// Looks at the disk, which may be slow.
    fn find_name(&mut self, cx: &mut Context<Self>) {
        let extension = self.choices.container.extension();
        self.output = self.folder.join(format!("{}.{extension}", self.name));
        let (folder, name) = (self.folder.clone(), self.name.clone());
        let free = cx.background_spawn(async move { free_name(&folder, &name, extension, Path::exists) });
        self.naming = Some(cx.spawn(async move |this, cx| {
            let free = free.await;
            let _ = this.update(cx, |this, cx| {
                this.output = free;
                cx.notify();
            });
        }));
    }

    fn change_name(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_new_path(&self.folder, Some(&file_name(&self.output)));
        cx.spawn(async move |this, cx| match picked.await {
            Ok(Ok(Some(path))) => {
                let _ = this.update(cx, |this, cx| {
                    let (name, container) = typed_name(&path);
                    this.folder = path.parent().unwrap_or(Path::new("")).to_owned();
                    this.name = name;
                    if let Some(container) = container {
                        this.choices.set_container(container);
                    }
                    this.find_name(cx);
                    cx.notify();
                });
            }
            Ok(Err(error)) => log::error!("the file dialog failed: {error:#}"),
            _ => {}
        })
        .detach();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let Choices { container, video, audio, quality, max_height, hardware } = self.choices;
        let (folder, name, duration) = (self.folder.clone(), self.name.clone(), self.source.duration);
        let input = self.source.path.clone();
        let (sender, updates) = async_channel::unbounded();
        let starting = cx.background_spawn(async move {
            // The name may have been taken since it was shown.
            let output = free_name(&folder, &name, container.extension(), Path::exists);
            let options =
                Options { input, output: output.clone(), container, video, audio, quality, max_height, hardware };
            let job = Job::start(options, duration, move |progress| drop(sender.try_send(progress)))?;
            anyhow::Ok((job, output))
        });
        self.phase = Phase::Running { fraction: 0., speed: 0., cancelling: false };
        self.running = Some(cx.spawn(async move |this, cx| {
            let started = starting.await;
            let _ = this.update(cx, |this, cx| match started {
                Ok((job, output)) => {
                    // The button was quicker than the start.
                    if matches!(this.phase, Phase::Running { cancelling: true, .. }) {
                        job.cancel();
                    }
                    (this.job, this.output) = (Some(job), output);
                    cx.notify();
                }
                Err(error) => this.finish(Phase::Failed(message(&format!("{error:#}")).into()), cx),
            });
            while let Ok(progress) = updates.recv().await {
                let _ = this.update(cx, |this, cx| this.progressed(progress, cx));
            }
        }));
        cx.notify();
    }

    fn progressed(&mut self, progress: Progress, cx: &mut Context<Self>) {
        match progress {
            Progress::Running { fraction, speed } => {
                if let Phase::Running { fraction: shown, speed: shown_speed, .. } = &mut self.phase {
                    (*shown, *shown_speed) = (fraction, speed);
                    cx.notify();
                }
            }
            Progress::Done => self.finish(Phase::Done, cx),
            Progress::Cancelled => self.finish(Phase::Choosing, cx),
            Progress::Failed(reason) => self.finish(Phase::Failed(message(&reason).into()), cx),
        }
    }

    fn finish(&mut self, phase: Phase, cx: &mut Context<Self>) {
        self.phase = phase;
        self.asking = false;
        // Dropping it looks at the disk.
        let job = self.job.take();
        cx.background_spawn(async move { drop(job) }).detach();
        if self.phase == Phase::Choosing {
            self.find_name(cx);
        }
        if self.view.is_none() {
            match &self.phase {
                Phase::Done => toast::info(tr("Converted to {}").with(&[&file_name(&self.output)]), cx),
                Phase::Failed(message) => toast::show(tr("The conversion failed: {}").with(&[message]), cx),
                _ => {}
            }
        }
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Phase::Running { cancelling, .. } = &mut self.phase {
            *cancelling = true;
            if let Some(job) = &self.job {
                job.cancel();
            }
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codecs_stay_if_the_container_holds_them() {
        let mut choices = Choices { video: VideoCodec::Av1, audio: AudioCodec::Flac, ..Choices::default() };
        choices.set_container(Container::Mkv);
        assert_eq!((choices.video, choices.audio), (VideoCodec::Av1, AudioCodec::Flac));
        choices.set_container(Container::WebM);
        assert_eq!((choices.video, choices.audio), (VideoCodec::Av1, AudioCodec::Opus));
        choices.set_container(Container::Mov);
        assert_eq!((choices.video, choices.audio), (VideoCodec::H264, AudioCodec::Aac));
    }

    #[test]
    fn only_what_has_an_effect_can_be_chosen() {
        let with = |video, audio| Choices { video, audio, ..Choices::default() };
        let copied = with(VideoCodec::Copy, AudioCodec::Copy);
        assert!(!copied.encodes_video() && !copied.takes_hardware() && !copied.takes_quality());
        assert!(with(VideoCodec::Copy, AudioCodec::Aac).takes_quality());
        assert!(!with(VideoCodec::Vp9, AudioCodec::Opus).takes_hardware());
        assert!(with(VideoCodec::H265, AudioCodec::Remove).takes_hardware());
    }

    #[test]
    fn only_smaller_heights_are_offered() {
        let heights = |height| Source { height, ..Source::default() }.heights().collect::<Vec<_>>();
        assert_eq!(heights(Some(1080)), [720, 480]);
        assert_eq!(heights(Some(2160)), [1440, 1080, 720, 480]);
        assert!(heights(Some(360)).is_empty());
        assert!(heights(None).is_empty());
    }

    #[test]
    fn taken_names_get_a_number() {
        let free = |taken: &[&str]| {
            let path = free_name(Path::new(r"C:\a"), "film.v2", "mp4", |path| {
                taken.contains(&path.file_name().unwrap().to_str().unwrap())
            });
            path.to_string_lossy().into_owned()
        };
        assert_eq!(free(&[]), r"C:\a\film.v2.mp4");
        assert_eq!(free(&["film.v2.mp4"]), r"C:\a\film.v2 (2).mp4");
        assert_eq!(free(&["film.v2.mp4", "film.v2 (2).mp4"]), r"C:\a\film.v2 (3).mp4");
    }

    #[test]
    fn typed_names_choose_the_container() {
        let typed = |name: &str| typed_name(&Path::new(r"C:\a").join(name));
        assert_eq!(typed("film.MKV"), ("film".into(), Some(Container::Mkv)));
        assert_eq!(typed("film.v2.webm"), ("film.v2".into(), Some(Container::WebM)));
        assert_eq!(typed("film.v2"), ("film.v2".into(), None));
        assert_eq!(typed("film"), ("film".into(), None));
    }

    #[test]
    fn time_left_is_rough() {
        assert_eq!(time_left(0., 0., 60.), None, "not known yet");
        assert_eq!(time_left(0., 2., 0.), None, "a file without a length");
        assert_eq!(time_left(0.5, 2., 60.).unwrap(), "Less than a minute left");
        assert_eq!(time_left(0.25, 1., 240.).unwrap(), "About 3 min left");
        assert_eq!(time_left(0., 1., 7200.).unwrap(), "About 2 h left");
        assert_eq!(time_left(0., 0.5, 2400.).unwrap(), "About 1 h 20 min left");
    }
}
