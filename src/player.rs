//! The connection to mpv, which decides everything: the interface shows its properties and sends it commands.

use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Once, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow};
use async_channel::{Receiver, Sender, WeakSender};
use gpui::{App, AppContext as _, AsyncApp, Context, Entity, EventEmitter, Task, WeakEntity};
use karfunkel_core::{
    interpolation,
    mpv::{self, EndReason, Event, Mpv, Node},
    paths,
    speech::{self, Subtitles},
};
use windows::Win32::{
    Foundation::MAX_PATH,
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_Pictures, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
};

use crate::{
    language::{message, tr},
    recent,
    remembered::{self, Remembered},
    settings::{self, Defaults, Settings},
    speech::TITLE,
    startup,
    video_layer::SwapChain,
};

pub mod replay;
pub mod state;
use replay::Replay;
use state::{Hold, OBSERVED, State, TrackKind};

/// What the interface depends on, whatever the user's `mpv.conf` says.
const REQUIRED: &[(&str, &str)] = &[
    ("vo", "gpu-next"),
    ("gpu-api", "d3d11"),
    ("gpu-context", "d3d11"),
    ("d3d11-flip", "yes"),
    ("d3d11-output-mode", "composition"),
    ("force-window", "immediate"),
    ("idle", "yes"),
    ("osc", "no"),
    ("osd-bar", "no"),
];

/// Defaults that `mpv.conf` may change.
const DEFAULTS: &[(&str, &str)] = &[
    // mpv makes its output while it starts and refuses to do so without a size. The window sends the real one.
    ("d3d11-composition-size", "1120x630"),
    ("hwdec", "auto"),
    ("keep-open", "yes"),
    // Seeking back from the end plays on.
    ("keep-open-pause", "no"),
    ("input-default-bindings", "yes"),
    // The media keys, and the controls that Windows shows with the volume. libmpv leaves them out by default.
    ("media-controls", "yes"),
    ("osd-font", "Segoe UI"),
    // The window sets the size and the margins in real pixels, so the text stays small in a large window.
    ("osd-scale-by-window", "no"),
    ("osd-duration", "1200"),
    // The default is the bar, which is off.
    ("osd-on-seek", "msg"),
    // Everything else is the same for all files, or starts afresh.
    ("watch-later-options", "start,vid,aid,sid,sub-delay,audio-delay"),
    // What belongs to one file. mpv would take it along to the next one. Not `edition`: mpv loads the file again to change it.
    ("reset-on-next-file", "ab-loop-a,ab-loop-b,loop-file,audio-delay,sub-delay,video-aspect-override,video-rotate"),
    ("screenshot-template", "%F %04n"),
];

/// A handle to the player. Cheap to clone; none of its methods wait for mpv.
#[derive(Clone)]
pub struct Player {
    state: Entity<State>,
    link: Arc<Link>,
}

/// What happens rather than changes. The state entity emits it.
#[derive(Clone, Debug, PartialEq)]
pub enum PlayerEvent {
    /// Something could not be played or loaded. The text is meant for the user.
    Failed(String),
    /// The graphics card or something else keeps new frames from being computed, for the reason given. The video goes on without them.
    NotSmooth(String),
    /// The last file has ended, and the user doesn't want the window to stay.
    Finished,
    /// mpv is shutting down, and the app follows.
    Closing,
}

impl EventEmitter<PlayerEvent> for State {}

impl Player {
    pub fn new(link: Arc<Link>, cx: &mut App) -> Self {
        let mut state = State::default();
        state.idle = !link.opens_files;
        Self { state: cx.new(|_| state), link }
    }

    /// Starts to keep `state()` up to date. Called once somebody listens to the events, as those are not repeated.
    pub fn follow(&self, cx: &App) {
        let (updates, entity) = (self.link.updates.clone(), self.state.clone());
        cx.spawn(async move |cx| {
            while let Ok(first) = updates.recv().await {
                entity.update(cx, |state, cx| {
                    // Everything that has piled up becomes one redraw.
                    for update in std::iter::once(first).chain(std::iter::from_fn(|| updates.try_recv().ok())) {
                        update.apply(state, cx);
                    }
                    cx.notify();
                });
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
        // Windows also ends the app when it shuts down. mpv then still has to save the position.
        let player = self.clone();
        cx.on_app_quit(move |cx| {
            let link = player.link.clone();
            let running = !matches!(*link.connection(), Connection::Closed);
            player.leave_replay(cx);
            link.send(Request::Command(vec!["quit".into()]));
            let updates = link.updates.clone();
            async move { while running && updates.recv().await.is_ok() {} }
        })
        .detach();
    }

    pub fn state<'a>(&self, cx: &'a App) -> &'a State {
        self.state.read(cx)
    }

    /// For `cx.observe` and `cx.subscribe`.
    pub fn entity(&self) -> &Entity<State> {
        &self.state
    }

    /// Changes an mpv property. The new value arrives in `state()` a moment later.
    pub fn set(&self, name: &str, value: impl Into<Node>) {
        self.link.send(Request::Set(name.to_owned(), value.into()));
    }

    /// Changes the speed now, and for all videos without one of their own.
    pub fn set_general_speed(&self, speed: f64, cx: &App) {
        let link = self.link.clone();
        cx.background_executor()
            .spawn(async move {
                link.remembered().set_general("speed", speed.into());
                link.send(Request::Set("speed".into(), speed.into()));
            })
            .detach();
    }

    /// Goes back to the speed from before a TV played, or to that of another video if videos keep their own.
    pub fn restore_speed(&self, before: f64, same_video: bool, cx: &App) {
        let link = self.link.clone();
        cx.background_executor()
            .spawn(async move {
                let own = if same_video { None } else { link.remembered().first_value("speed") };
                link.send(Request::Set("speed".into(), own.unwrap_or(before.into())));
            })
            .detach();
    }

    /// Whether videos keep their own speed, picture, tracks and delays.
    pub fn remember_videos(&self, on: bool, cx: &App) {
        let link = self.link.clone();
        cx.background_executor()
            .spawn(async move {
                let mpv = link.mpv();
                link.remembered().switch(on, mpv.as_deref());
            })
            .detach();
    }

    /// Runs an mpv command, as in `input.conf`.
    pub fn command(&self, args: &[impl AsRef<str>]) {
        self.link.send(Request::Command(args.iter().map(|arg| arg.as_ref().to_owned()).collect()));
    }

    /// Asks for properties that are not part of `state()`. Those that are unavailable are left out.
    pub fn read(&self, names: &'static [&'static str], cx: &App) -> Task<HashMap<&'static str, Node>> {
        let Some(mpv) = self.link.mpv() else { return Task::ready(HashMap::new()) };
        cx.background_executor().spawn(async move {
            names.iter().map(|name| (*name, mpv.get(name))).filter(|(_, value)| *value != Node::None).collect()
        })
    }

    /// Runs an mpv command and says whether it worked.
    pub fn run(&self, args: &[&str], cx: &App) -> Task<Result<()>> {
        let args: Vec<_> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let Some(mpv) = self.link.mpv() else { return Task::ready(Err(anyhow!("mpv is not running"))) };
        cx.background_executor().spawn(async move { mpv.command(&args.iter().map(String::as_str).collect::<Vec<_>>()) })
    }

    /// Runs commands that change what keys do, and reads the keys again, as mpv does not say when they change.
    pub fn bind(&self, commands: &[Vec<String>], cx: &mut App) {
        let mpv = match &*self.link.connection() {
            Connection::Ready(mpv) => Some(mpv.clone()),
            _ => None,
        };
        let Some(mpv) = mpv else {
            return commands.iter().for_each(|command| self.command(command));
        };
        let commands = commands.to_vec();
        let reading = cx.background_executor().spawn(async move {
            for command in commands {
                if let Err(error) = mpv.command(&command.iter().map(String::as_str).collect::<Vec<_>>()) {
                    log::error!("{error:#}");
                }
            }
            mpv.get("input-bindings")
        });
        self.state.update(cx, |_, cx| {
            let read = async move |state: WeakEntity<State>, cx: &mut AsyncApp| {
                let bindings = reading.await;
                let _ = state.update(cx, |state, cx| {
                    state.apply("input-bindings", bindings);
                    cx.notify();
                });
            };
            cx.spawn(read).detach();
        });
    }

    /// Shows subtitles that were made of `video`, in the place of an earlier version of them.
    pub fn show_created(&self, video: PathBuf, subtitles: Subtitles, select: bool, cx: &App) {
        let Connection::Ready(mpv) = &*self.link.connection() else { return };
        let (mpv, link) = (mpv.clone(), self.link.clone());
        cx.background_executor()
            .spawn(async move { link.add_created_subtitles(&mpv, &video, &subtitles, select) })
            .detach();
    }

    /// Keeps `audio-device-list` in `state()` from the first call on. Asking Windows for it takes a while, so this waits until somebody wants to see it.
    pub fn watch_devices(&self) {
        self.link.watches_devices.call_once(|| self.link.send(Request::Observe("audio-device-list")));
    }

    /// Plays files or URLs in place of the current ones. Subtitles among them join their video, and on their own the one that is open.
    pub fn open(&self, files: Vec<String>, cx: &App) {
        let (link, folder, number) = (self.link.clone(), settings::get(cx).play_folder, self.link.next_opening(&files));
        cx.background_executor().spawn(async move { link.open(files, None, folder, number) }).detach();
    }

    /// Plays a file from this time on, whatever position mpv has saved for it.
    pub fn open_at(&self, file: String, time: f64, cx: &App) {
        let files = vec![file];
        let (link, folder, number) = (self.link.clone(), settings::get(cx).play_folder, self.link.next_opening(&files));
        cx.background_executor().spawn(async move { link.open(files, Some(time), folder, number) }).detach();
    }

    /// Adds files with subtitles to the open video and shows the last of them.
    pub fn add_subtitles(&self, files: Vec<String>, cx: &App) {
        let link = self.link.clone();
        cx.background_executor().spawn(async move { link.add_subtitles(&files) }).detach();
    }

    /// "What did they say?": jumps back, and shows subtitles up to the current position. Again, it jumps back further.
    pub fn replay(&self, cx: &mut App) {
        let state = self.state(cx);
        if state.idle || !state.seekable {
            return;
        }
        let selected = state.track(TrackKind::Subtitles);
        let (shown, visible) = (selected.map(|track| track.id), state.is_on("sub-visibility"));
        let track = replay::track(state).map(|track| track.id);
        // Forced ones only have what is said in another language.
        let enough = visible && selected.is_some_and(|selected| !selected.forced || track == shown);
        let until = self.time();
        let from = (until - replay::BACK).max(0.);
        let mut running = self.link.replay();
        if let Some(replay) = &mut *running {
            (replay.from, replay.arrived) = (from, false);
        } else if let Some(track) = track.filter(|_| !enough) {
            *running = Some(Replay { from, until, track, shown, visible, option: "auto".into(), arrived: false });
            let link = self.link.clone();
            cx.background_executor().spawn(async move { link.show_replay() }).detach();
        }
        drop(running);
        self.seek(from, true);
        if track.is_none() {
            self.state.update(cx, |_, cx| cx.emit(PlayerEvent::Failed(tr("This file has no subtitles").into())));
        }
    }

    /// The passage that is played again with subtitles, if there is one: those, until when, and what is shown after that.
    pub fn passage(&self) -> Option<(i64, f64, Option<i64>)> {
        self.link.replay().as_ref().map(|replay| (replay.track, replay.until, replay.shown))
    }

    /// Undoes what `replay` has changed. Needed before mpv quits, which would remember it.
    pub fn leave_replay(&self, cx: &App) {
        self.link.leave_replay(self.state(cx).track(TrackKind::Subtitles).map(|track| track.id));
    }

    /// Adds files to the end of the playlist, and plays them if nothing else does. Subtitles join the open video instead.
    pub fn add(&self, files: Vec<String>, cx: &App) {
        let (subtitles, files): (Vec<_>, Vec<_>) = files.into_iter().partition(|file| is_subtitles(file));
        if !subtitles.is_empty() {
            self.add_subtitles(subtitles, cx);
        }
        // Only these, not the rest of their folder. Of a folder, everything.
        self.set("autocreate-playlist", "no");
        self.set("directory-mode", "auto");
        for file in &files {
            self.command(&["loadfile", file, "append-play"]);
        }
    }

    /// Whether playback pauses, for what wants more than to change it. `toggle_pause` is for the button.
    pub fn set_paused(&self, paused: bool, cx: &mut App) {
        self.state.update(cx, |state, cx| {
            if state.hold == Hold::No {
                self.set("pause", paused);
            } else {
                state.paused = paused;
                cx.notify();
            }
        });
    }

    /// Lets mpv wait for a TV, or go on as the user wants it.
    pub fn hold(&self, held: bool, cx: &mut App) {
        self.state.update(cx, |state, _| {
            let waits = matches!(state.hold, Hold::Held { .. } | Hold::Toggled);
            if held && (!waits || state.hold == Hold::Toggled) {
                state.hold = Hold::Held { confirmed: false };
                self.set("pause", true);
            } else if !held && waits {
                let confirmed = state.hold == Hold::Held { confirmed: true };
                state.hold = if confirmed && !state.paused { Hold::Released } else { Hold::No };
                self.set("pause", state.paused);
            }
        });
    }

    /// Starts, pauses, or plays again from the beginning after the end.
    pub fn toggle_pause(&self, cx: &App) {
        if self.state(cx).ended {
            self.seek(0., true);
            self.set("pause", false);
        } else {
            self.command(&["cycle", "pause"]);
        }
    }

    /// The exact position. `State::time` is only as precise as what is on screen.
    pub fn time(&self) -> f64 {
        f64::from_bits(self.link.time.load(Ordering::Relaxed))
    }

    /// Jumps to a time in seconds: to the exact frame, or faster to a keyframe nearby.
    pub fn seek(&self, time: f64, exact: bool) {
        let mode = if exact { "absolute+exact" } else { "absolute+keyframes" };
        self.command(&["seek", &format!("{time:.3}"), mode]);
    }

    /// Says where the current file has its intro. From then on, `State::in_intro` follows the position.
    pub fn set_intro(&self, intro: Option<Range<f64>>, cx: &mut App) {
        let now = self.link.intro().set(intro, self.time());
        self.state.update(cx, |state, cx| {
            if std::mem::replace(&mut state.in_intro, now) != now {
                cx.notify();
            }
        });
    }

    /// Says how finely the position is on screen, or `None` while it is hidden. Smaller steps are never reported, so they cost no redraw.
    pub fn show_time(&self, seconds_per_pixel: Option<f64>, cx: &mut App) {
        let step = seconds_per_pixel.map_or(HIDDEN, |step| step.max(f64::MIN_POSITIVE));
        let before = f64::from_bits(self.link.seconds_per_pixel.swap(step.to_bits(), Ordering::Relaxed));
        if before == HIDDEN && step != HIDDEN {
            let time = self.time();
            let buffered = f64::from_bits(self.link.buffered.load(Ordering::Relaxed));
            self.state.update(cx, |state, _| (state.time, state.buffered) = (time, Some(buffered)));
        }
    }

    /// Lets mpv save what it wants to save and shut down. The app quits when it has.
    pub fn quit(&self, cx: &App) {
        if matches!(*self.link.connection(), Connection::Closed) {
            cx.quit();
        } else {
            self.leave_replay(cx);
            self.command(&["quit"]);
        }
    }
}

/// `seconds_per_pixel` while no position is on screen.
const HIDDEN: f64 = 0.;

/// What the interface and mpv's thread share.
pub struct Link {
    connection: Mutex<Connection>,
    updates: Receiver<Update>,
    /// For what goes wrong outside of mpv's thread. The channel still closes with that one.
    reports: WeakSender<Update>,
    /// These hold the bits of an `f64`.
    time: AtomicU64,
    buffered: AtomicU64,
    seconds_per_pixel: AtomicU64,
    /// Counts how often files were opened.
    openings: AtomicU64,
    /// The one local file the user opened, until it plays or fails, and where to start if not where mpv would.
    opened: Mutex<Option<(String, Option<f64>)>>,
    intro: Mutex<Intro>,
    /// Videos that were opened together with subtitles, and those.
    subtitles: Mutex<Vec<(String, String)>>,
    replay: Mutex<Option<Replay>>,
    /// Once a passage is over: the track it has left selected, and mpv's `sid` option from before.
    option_before: Mutex<Option<(Option<i64>, Node)>>,
    remembered: Mutex<Remembered>,
    opens_files: bool,
    watches_devices: Once,
}

/// Notices when the position gets into the intro or out of it.
#[derive(Default)]
struct Intro {
    range: Option<Range<f64>>,
    inside: bool,
}

impl Intro {
    /// Returns whether `time` is inside.
    fn set(&mut self, range: Option<Range<f64>>, time: f64) -> bool {
        // Too close to the end there is nothing left to skip.
        self.range = range.map(|range| range.start..range.end - 1.);
        self.inside = false;
        self.pass(time);
        self.inside
    }

    /// Returns `inside` if it has changed.
    fn pass(&mut self, time: f64) -> Option<bool> {
        let inside = self.range.as_ref().is_some_and(|range| range.contains(&time));
        (std::mem::replace(&mut self.inside, inside) != inside).then_some(inside)
    }
}

enum Connection {
    /// mpv is still loading; it gets these first.
    Waiting(Vec<Request>),
    Ready(Arc<Mpv>),
    Closed,
}

enum Request {
    Set(String, Node),
    Command(Vec<String>),
    Observe(&'static str),
}

enum Update {
    Defaults(Defaults),
    /// `own` says that it only concerns the current video.
    Property {
        name: String,
        value: Node,
        own: bool,
    },
    SwapChain(Option<SwapChain>),
    /// Playback is about to go on, whatever it has waited for.
    Plays,
    FileStarted,
    PlaybackStarted,
    Intro(bool),
    Event(PlayerEvent),
}

impl Update {
    fn apply(self, state: &mut State, cx: &mut Context<State>) {
        match self {
            Self::Defaults(defaults) => settings::set_defaults(defaults, cx),
            Self::Property { name, value, own } => {
                // Those of a TV are none of the user's settings.
                if !own && !(state.on_tv && matches!(&*name, "volume" | "mute")) {
                    settings::observe(&name, &value, cx);
                }
                state.apply(&name, value);
            }
            Self::SwapChain(swap_chain) => state.swap_chain = swap_chain,
            Self::Plays => state.hold = Hold::No,
            Self::FileStarted => state.start_file(),
            Self::PlaybackStarted => state.started = true,
            Self::Intro(inside) => state.in_intro = inside,
            Self::Event(event) => cx.emit(event),
        }
    }
}

/// Starts mpv on a thread of its own and plays `files` as soon as it is ready.
pub fn start(files: Vec<String>, settings: Settings) -> Arc<Link> {
    let (sender, updates) = async_channel::unbounded();
    let opens_files = files.iter().any(|file| !is_subtitles(file));
    let link = Arc::new(Link::new(updates, sender.downgrade(), opens_files));
    let spawn = |name: &str, work: Box<dyn FnOnce() + Send>| {
        thread::Builder::new().name(name.into()).spawn(work).expect("Windows can start a thread");
    };
    link.remembered().on = settings.remember_videos;
    let (shared, folder) = (link.clone(), settings.play_folder);
    spawn("mpv", Box::new(move || run(&shared, &settings, &sender)));
    if !files.is_empty() {
        let (shared, number) = (link.clone(), link.next_opening(&files));
        spawn("open", Box::new(move || shared.open(files, None, folder, number)));
    }
    link
}

impl Link {
    fn new(updates: Receiver<Update>, reports: WeakSender<Update>, opens_files: bool) -> Self {
        Self {
            connection: Mutex::new(Connection::Waiting(Vec::new())),
            updates,
            reports,
            time: AtomicU64::new(0),
            buffered: AtomicU64::new(0),
            seconds_per_pixel: AtomicU64::new(HIDDEN.to_bits()),
            openings: AtomicU64::new(0),
            opened: Mutex::new(None),
            intro: Mutex::default(),
            subtitles: Mutex::new(Vec::new()),
            replay: Mutex::new(None),
            option_before: Mutex::new(None),
            remembered: Mutex::default(),
            opens_files,
            watches_devices: Once::new(),
        }
    }

    fn connection(&self) -> MutexGuard<'_, Connection> {
        self.connection.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn mpv(&self) -> Option<Arc<Mpv>> {
        if let Connection::Ready(mpv) = &*self.connection() { Some(mpv.clone()) } else { None }
    }

    fn opened(&self) -> MutexGuard<'_, Option<(String, Option<f64>)>> {
        self.opened.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Not for the interface's thread: mpv is asked and changed while this is locked.
    fn remembered(&self) -> MutexGuard<'_, Remembered> {
        self.remembered.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn intro(&self) -> MutexGuard<'_, Intro> {
        self.intro.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn subtitles(&self) -> MutexGuard<'_, Vec<(String, String)>> {
        self.subtitles.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Adds subtitles that were made of `video`, in the place of an earlier version of them. If that was on, the new one is as well.
    fn add_created_subtitles(&self, mpv: &Mpv, video: &Path, subtitles: &Subtitles, select: bool) {
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let _one_at_a_time = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        if mpv.get("path").as_str().map(Path::new) != Some(video) {
            return;
        }
        let file = subtitles.file.to_string_lossy();
        // The number and whether it is selected.
        let tracks = || {
            let tracks = mpv.get("track-list");
            let same = tracks.items().iter().filter(|track| track.get("external-filename").as_str() == Some(&file));
            same.filter_map(|track| Some((track.get("id").as_i64()?, track.get("selected").as_bool() == Some(true))))
                .collect::<Vec<_>>()
        };
        let old = tracks();
        let select = select || old.iter().any(|(_, selected)| *selected);
        let mode = if select { "select" } else { "auto" };
        let added = mpv.command(&["sub-add", &file, mode, TITLE.get(), &subtitles.language]);
        // "What did they say?" goes on with the new one, and back to it.
        let is_old = |id: i64| old.iter().any(|(old, _)| *old == id);
        if let Some((new, _)) = tracks().into_iter().find(|(id, _)| !is_old(*id))
            && let Some(replay) = &mut *self.replay()
        {
            replay.track = if is_old(replay.track) { new } else { replay.track };
            replay.shown = replay.shown.map(|shown| if is_old(shown) { new } else { shown });
        }
        let replaced =
            added.and_then(|()| old.iter().try_for_each(|(id, _)| mpv.command(&["sub-remove", &id.to_string()])));
        if let Err(error) = replaced {
            log::warn!("{file}: {error:#}");
        }
    }

    fn replay(&self) -> MutexGuard<'_, Option<Replay>> {
        self.replay.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn option_before(&self) -> MutexGuard<'_, Option<(Option<i64>, Node)>> {
        self.option_before.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Tells the user what went wrong.
    fn report(&self, message: String) {
        if let Some(updates) = self.reports.upgrade() {
            let _ = updates.try_send(Update::Event(PlayerEvent::Failed(message)));
        }
    }

    fn send(&self, request: Request) {
        match &mut *self.connection() {
            Connection::Waiting(requests) => requests.push(request),
            Connection::Ready(mpv) => request.run(mpv),
            Connection::Closed => {}
        }
    }

    /// The number for `open`. Whoever gets the last one wins.
    fn next_opening(&self, files: &[String]) -> u64 {
        // Subtitles replace nothing, so they don't stop a video that is on its way either.
        let replaces = files.iter().any(|file| !is_subtitles(file));
        self.openings.fetch_add(replaces.into(), Ordering::Relaxed) + u64::from(replaces)
    }

    /// Looking at the files may take minutes when a network drive is gone, so this never runs on the main thread, nor does anything wait for it.
    fn open(&self, files: Vec<String>, start: Option<f64>, folder: bool, number: u64) {
        let (subtitles, files): (Vec<_>, Vec<_>) = files.into_iter().map(absolute).partition(|file| is_subtitles(file));
        if files.is_empty() {
            return self.add_subtitles(&subtitles);
        }
        let single = match &files[..] {
            [file] if !is_url(file) => Some(file.clone()),
            _ => None,
        };
        // A single file brings the rest of its folder along for the next button, but not the folders in there.
        let siblings = folder && single.as_deref().is_some_and(has_siblings);
        // Held to the end, so that the requests of two openings never mix.
        let mut opened = self.opened();
        if number != self.openings.load(Ordering::Relaxed) {
            return;
        }
        *opened = single.map(|file| (file, start));
        *self.subtitles() = subtitles.into_iter().map(|file| (video_of(&file, &files).to_owned(), file)).collect();
        self.send(Request::Set("autocreate-playlist".into(), if siblings { "same" } else { "no" }.into()));
        self.send(Request::Set("directory-mode".into(), if siblings { "ignore" } else { "auto" }.into()));
        if let Some(updates) = self.reports.upgrade() {
            let _ = updates.try_send(Update::Plays);
        }
        self.send(Request::Set("pause".into(), false.into()));
        for (index, file) in files.into_iter().enumerate() {
            let mode = if index == 0 { "replace" } else { "append" };
            self.send(Request::Command(vec!["loadfile".into(), file, mode.into()]));
        }
    }

    /// Waits for mpv to read the files.
    fn add_subtitles(&self, files: &[String]) {
        let Some(mpv) = self.mpv().filter(|mpv| mpv.get("idle-active").as_bool() == Some(false)) else {
            return self.report(tr("Open a video first, then its subtitles").into());
        };
        // Reading them can take a while, and the next video must not get them.
        let path = mpv.get("path");
        for file in files {
            if mpv.get("path") != path {
                return;
            }
            // Files with pictures come in pairs, and only the other one says when to show them.
            let index = Path::new(file).with_extension("idx");
            let pair = has_extension(file, &["sub"]) && index.exists();
            let file = if pair { &*index.to_string_lossy() } else { file };
            // A video may have found the file by itself already.
            match mpv.command(&["sub-add", file, "cached"]) {
                Ok(()) => drop(mpv.set_async("sub-visibility", true)),
                Err(_) if mpv.get("path") != path => return,
                Err(error) => {
                    log::error!("{file}: {error:#}");
                    self.report(tr("There are no subtitles in {}").with(&[&file_name(file)]));
                }
            }
        }
    }

    /// Selects the subtitles of the passage.
    fn show_replay(&self) {
        let Some(mpv) = self.mpv() else { return };
        let option = mpv.get("options/sid");
        // Held to the end, so that nothing stays selected if the passage is over already.
        if let Some(replay) = &mut *self.replay() {
            // What an earlier passage has left there is not the user's choice.
            let earlier = self.option_before().take().filter(|(left, _)| *left == replay.shown);
            replay.option = earlier.map_or(option, |(_, option)| option);
            self.send(Request::Set("sid".into(), replay.track.into()));
            self.send(Request::Set("sub-visibility".into(), true.into()));
        }
    }

    /// Ends the passage once it is over. `arrived` says that mpv has just finished a jump.
    fn follow_replay(&self, mpv: &Mpv, arrived: bool) {
        if self.replay().is_none() {
            return;
        }
        // Asked for without the lock, as the interface must not wait for mpv. What events say may be from before the jump.
        let (time, track) = (mpv.get("time-pos").as_f64(), mpv.get("sid").as_i64());
        let over = self.replay().as_mut().is_some_and(|replay| {
            replay.arrived |= arrived;
            time.is_some_and(|time| replay.over(time))
        });
        if over {
            self.end_replay(track);
        }
    }

    /// Goes back to the subtitles from before the passage. Whoever has chosen another `track` meanwhile keeps it.
    fn end_replay(&self, track: Option<i64>) {
        let ended = self.replay().take().filter(|replay| track == Some(replay.track));
        if let Some(replay) = ended {
            // Not the option from before: with `auto`, mpv would choose anew, perhaps for other settings than at the start.
            self.send(Request::Set("sid".into(), replay.shown.map_or("no".into(), Node::from)));
            self.send(Request::Set("sub-visibility".into(), replay.visible.into()));
            *self.option_before() = Some((replay.shown, replay.option));
        }
    }

    /// Keeps mpv from taking anything of the passages along to the next file, or from saving it for this one. `track` is the one selected now.
    fn leave_replay(&self, track: Option<i64>) {
        if let Some(option) = self.take_replay(track) {
            self.send(Request::Set("sid".into(), option));
        }
    }

    /// Like `leave_replay`, but returns what `sid` has to be.
    fn take_replay(&self, track: Option<i64>) -> Option<Node> {
        let running = self.replay().take();
        if let Some(replay) = running {
            // The next file may have brought its own track already, but it has no say in this.
            self.send(Request::Set("sub-visibility".into(), replay.visible.into()));
            (track == Some(replay.track)).then_some(replay.option)
        } else {
            self.option_before().take().filter(|(left, _)| *left == track).map(|(_, option)| option)
        }
    }
}

impl Request {
    fn run(self, mpv: &Mpv) {
        let result = match self {
            Self::Set(name, value) => mpv.set_async(&name, value),
            Self::Command(args) => mpv.command_async(&args.iter().map(String::as_str).collect::<Vec<_>>()),
            Self::Observe(name) => mpv.observe(name),
        };
        if let Err(error) = result {
            log::error!("{error:#}");
        }
    }
}

/// Whether mpv can add the rest of this file's folder to the playlist.
fn has_siblings(file: &str) -> bool {
    // When a folder's path is too long for Windows' old functions, mpv lists the working directory instead, and the file is lost.
    file.encode_utf16().count() < MAX_PATH as usize && !Path::new(file).is_dir()
}

/// What mpv takes for subtitles when it looks for them beside a video.
const SUBTITLES: &[&str] = &[
    "ass", "idx", "lrc", "mks", "pgs", "rt", "sbv", "scc", "smi", "srt", "srv3", "ssa", "sub", "sup", "utf", "utf-8",
    "utf8", "vtt", "ytt",
];

/// Whether a file adds subtitles to a video rather than being one.
pub fn is_subtitles(file: &str) -> bool {
    has_extension(file, SUBTITLES)
}

fn has_extension(file: &str, extensions: &[&str]) -> bool {
    let extension = Path::new(file).extension().and_then(|extension| extension.to_str());
    extension.is_some_and(|extension| extensions.iter().any(|other| other.eq_ignore_ascii_case(extension)))
}

/// The video that subtitles belong to: the one with the longest name that theirs starts with, or else the first.
fn video_of<'a>(subtitles: &str, videos: &'a [String]) -> &'a str {
    let stem = |file: &str| Path::new(file).file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    let name = stem(subtitles);
    let named = videos.iter().filter(|video| name.starts_with(&stem(video))).max_by_key(|video| stem(video).len());
    named.unwrap_or(&videos[0])
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map_or(path.into(), |name| name.to_string_lossy().into_owned())
}

fn is_url(file: &str) -> bool {
    file.contains("://")
}

/// File dialogs may change the working directory, so relative paths are resolved at once.
fn absolute(file: String) -> String {
    if is_url(&file) {
        return file;
    }
    std::path::absolute(&file).map_or(file, |path| path.to_string_lossy().into_owned())
}

/// The user's folder for pictures, which may be anywhere.
fn pictures_dir() -> String {
    // SAFETY: Windows allocates the path, and it is freed exactly once after the copy.
    let path = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None).map(|path| {
            let text = path.to_string();
            CoTaskMemFree(Some(path.0.cast()));
            text
        })
    };
    match path {
        Ok(Ok(path)) => path,
        _ => "~~desktop/".into(),
    }
}

/// Applies the user's settings on top of `mpv.conf`, and returns what that said.
fn apply(settings: &Settings, mpv: &Mpv) -> Defaults {
    let defaults = Settings::names().map(|name| (name, mpv.get(name))).collect();
    for (name, value) in settings.properties(&defaults) {
        // Without its device, for example headphones that are switched off, mpv would stay silent.
        let missing = name == "audio-device"
            && !mpv.get("audio-device-list").items().iter().any(|device| *device.get("name") == value);
        if missing {
            log::warn!("the audio device {value:?} is not there");
        } else if let Err(error) = mpv.set(name, value) {
            log::error!("settings: {error:#}");
        }
    }
    for command in settings.commands() {
        if let Err(error) = mpv.command(&command.iter().map(String::as_str).collect::<Vec<_>>()) {
            log::error!("settings: {error:#}");
        }
    }
    defaults
}

/// The flag says whether the user's `mpv.conf` had to be left out.
fn connect(settings: &Settings) -> Result<(Mpv, bool, Defaults)> {
    mpv::load(&paths::runtime_dir())?;
    let directory = paths::config_dir();
    let directory = directory.to_string_lossy();
    let local = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from).join("Karfunkel");
    // Without a place for compiled shaders, heavy upscalers take over a second to appear.
    let cache = local.join("shaders");
    if let Err(error) = std::fs::create_dir_all(&cache) {
        log::warn!("no shader cache in {}: {error}", cache.display());
    }
    // mpv keeps the positions to resume at outside of `config-dir`, in a folder an installed mpv uses as well.
    let positions = local.join("watch_later");
    let (cache, positions, pictures) = (cache.to_string_lossy(), positions.to_string_lossy(), pictures_dir());
    let create = |config| {
        let config = [
            ("config", config),
            ("config-dir", &*directory),
            ("gpu-shader-cache-dir", &*cache),
            ("watch-later-dir", &*positions),
            ("screenshot-dir", &*pictures),
        ];
        Mpv::new(&[&config, REQUIRED, DEFAULTS].concat())
    };
    let (mpv, ignored) = match create("yes") {
        Ok(mpv) => (mpv, false),
        Err(error) => {
            log::error!("starting without mpv.conf: {error:#}");
            (create("no")?, true)
        }
    };
    // `mpv.conf` is read after the options above.
    for (name, value) in REQUIRED {
        mpv.set(name, *value)?;
    }
    // `input.conf` comes first.
    let bindings = mpv.get("input-bindings");
    let taken = |binding: &Node| {
        binding.get("key").as_str() == Some(replay::KEY) && binding.get("priority").as_i64() >= Some(0)
    };
    if !bindings.items().iter().any(taken) {
        mpv.command(&["keybind", replay::KEY, replay::COMMAND])?;
    }
    mpv.request_log(if log::log_enabled!(log::Level::Info) { "info" } else { "error" })?;
    let defaults = apply(settings, &mpv);
    for name in OBSERVED {
        mpv.observe(name)?;
    }
    for name in remembered::HOOKS {
        mpv.add_hook(name)?;
    }
    Ok((mpv, ignored, defaults))
}

/// The reason to tell the user. mpv only says "loading failed" for most of them and logs the rest, as in `Cannot open file 'x': No such file or directory`.
fn why<'a>(reason: &'a str, first_error: &'a str) -> &'a str {
    if reason != "loading failed" || first_error.is_empty() {
        return reason;
    }
    first_error.rsplit(": ").next().unwrap_or(first_error)
}

/// Whether a file would start at its very end. `start` is a text such as `59.96`, or `none`.
fn is_over(start: &Node, duration: &Node) -> bool {
    let start = start.as_str().and_then(|start| start.parse::<f64>().ok());
    start.zip(duration.as_f64()).is_some_and(|(start, duration)| start > 0. && start > duration - 1.)
}

/// Adds the subtitles that were made of this file earlier. They come after mpv has selected its tracks, so where the track that was `chosen` the last time is missing, it was one of them.
fn offer_created_subtitles(link: &Arc<Link>, mpv: &Arc<Mpv>, path: &str, chosen: Option<i64>) {
    if is_url(path) {
        return;
    }
    let (link, mpv, video) = (link.clone(), Arc::downgrade(mpv), PathBuf::from(path));
    // A network drive can take its time to answer.
    thread::spawn(move || {
        let kept = speech::kept(&video);
        let Some(mpv) = mpv.upgrade().filter(|_| !kept.is_empty()) else { return };
        let tracks = mpv.get("track-list");
        let has = |id: i64| {
            let is = |track: &Node| track.get("type").as_str() == Some("sub") && track.get("id").as_i64() == Some(id);
            tracks.items().iter().any(is)
        };
        let mut select = chosen.is_some_and(|id| !has(id));
        for subtitles in kept {
            link.add_created_subtitles(&mpv, &video, &subtitles, std::mem::take(&mut select));
        }
    });
}

/// A video shown for less than this was only passed on the way to another one, and is not remembered.
const SKIMMED: Duration = Duration::from_secs(3);

/// What the start screen needs to know about the file that plays. Only for videos on a drive, not for music and pictures.
fn recent_video(mpv: &Mpv, path: &str) -> Option<recent::Video> {
    let track = mpv.get("current-tracks/video");
    let moves = !track.get("image").as_bool()? && !track.get("albumart").as_bool()?;
    (moves && Path::new(path).is_absolute()).then(|| recent::Video {
        path: path.to_owned(),
        title: mpv.get("media-title").as_str().unwrap_or(path).to_owned(),
        position: 0.,
        duration: mpv.get("duration").as_f64().unwrap_or(0.),
        gamma: mpv.get("video-params/gamma").as_str().unwrap_or_default().to_owned(),
    })
}

/// Waits for mpv's events until it shuts down. The channel closes at the end, which quits the app.
fn run(link: &Arc<Link>, settings: &Settings, updates: &Sender<Update>) {
    let send = |update| drop(updates.try_send(update));
    let mpv = match connect(settings) {
        Ok((mpv, ignored, defaults)) => {
            send(Update::Defaults(defaults));
            if ignored {
                send(Update::Event(PlayerEvent::Failed(
                    tr("mpv can't start with your mpv.conf, so it was ignored").into(),
                )));
            }
            Arc::new(mpv)
        }
        Err(error) => {
            log::error!("mpv could not start: {error:#}");
            *link.connection() = Connection::Closed;
            send(Update::Property { name: "idle-active".into(), value: true.into(), own: false });
            send(Update::Event(PlayerEvent::Failed(
                tr("mpv could not start: {}").with(&[&message(&format!("{error:#}"))]),
            )));
            // The window stays open with the message until the user closes it.
            loop {
                thread::park();
            }
        }
    };
    link.remembered().start(&mpv);
    startup::trace("mpv ready");
    {
        // Nothing may overtake what has been waiting, so the lock is held until all of it is on its way.
        let mut connection = link.connection();
        if let Connection::Waiting(requests) = std::mem::replace(&mut *connection, Connection::Ready(mpv.clone())) {
            requests.into_iter().for_each(|request| request.run(&mpv));
        }
    }

    // While the first file is on its way, the idle screen must not flash up.
    let mut starting = link.opens_files;
    let (mut finished, mut watched) = (false, false);
    let mut chosen_subtitles = None;
    let mut path = String::new();
    // The video that plays, and since when. mpv forgets the position before it says that the file has ended.
    let mut watching: Option<(recent::Video, Instant)> = None;
    let mut position = 0.;
    let mut first_error = String::new();
    let (mut sent_time, mut sent_buffered, mut network) = (0., 0., false);
    // The address is only good until mpv sets up its output again, which may be before the window gets to it. A reference is good for longer.
    let send_swap_chain = || {
        let address = mpv.get("display-swapchain").as_i64().unwrap_or(0);
        // SAFETY: mpv has just named it, and does not replace its output that quickly.
        send(Update::SwapChain(unsafe { SwapChain::from_address(address) }));
    };
    loop {
        match mpv.wait_event(-1.) {
            Event::Property { name, .. } if name == "display-swapchain" => send_swap_chain(),
            Event::VideoReconfig => {
                // mpv does not report the property when it only sets up its output again.
                send_swap_chain();
                // Filters start anew with every video.
                interpolation::follow(&mpv);
            }
            Event::Property { name, value } => {
                // By itself, mpv would end now unless told otherwise. The window does that, as it may have to ask first.
                if finished && name == "idle-active" && value.as_bool() == Some(true) {
                    finished = false;
                    if mpv.get("keep-open").as_bool() == Some(false) {
                        send(Update::Event(PlayerEvent::Finished));
                    }
                }
                let seconds_per_pixel = f64::from_bits(link.seconds_per_pixel.load(Ordering::Relaxed));
                // While hidden, only the newest value is kept, for the moment the controls come back.
                let shows = |value: &Node, latest: &AtomicU64, sent: &mut f64| {
                    let time = value.as_f64().unwrap_or(*sent).max(0.);
                    latest.store(time.to_bits(), Ordering::Relaxed);
                    let shows = seconds_per_pixel != HIDDEN && state::time_shows(*sent, time, seconds_per_pixel);
                    if shows {
                        *sent = time;
                    }
                    shows
                };
                if name == "time-pos" {
                    position = value.as_f64().unwrap_or(position);
                }
                if name == "time-pos"
                    && let Some(time) = value.as_f64()
                    && let Some(inside) = link.intro().pass(time)
                {
                    send(Update::Intro(inside));
                }
                let wanted = match &*name {
                    "idle-active" => !starting,
                    "time-pos" => shows(&value, &link.time, &mut sent_time),
                    // Local files have nothing to show here, and must not cost a redraw.
                    "demuxer-cache-time" => shows(&value, &link.buffered, &mut sent_buffered) && network,
                    "speed" | "display-fps-override" => {
                        interpolation::follow(&mpv);
                        true
                    }
                    "demuxer-via-network" => {
                        network = value.as_bool() == Some(true);
                        let buffered = f64::from_bits(link.buffered.load(Ordering::Relaxed));
                        let name = "demuxer-cache-time".into();
                        send(Update::Property { name, value: buffered.into(), own: false });
                        true
                    }
                    _ => true,
                };
                if name == "time-pos" {
                    link.follow_replay(&mpv, false);
                }
                let own = link.remembered().observe(&name, &value);
                if wanted {
                    send(Update::Property { name, value, own });
                }
            }
            Event::StartFile => {
                starting = false;
                finished = false;
                path = mpv.get("path").as_str().unwrap_or_default().to_owned();
                chosen_subtitles = mpv.get("options/sid").as_i64();
                position = 0.;
                first_error.clear();
                link.time.store(0, Ordering::Relaxed);
                link.buffered.store(0, Ordering::Relaxed);
                link.intro().set(None, 0.);
                send(Update::FileStarted);
            }
            Event::Hook { name, id } => {
                let path = mpv.get("path");
                // At once, as the subtitles of the passage are not to be remembered.
                if name == "on_unload"
                    && let Some(option) = link.take_replay(mpv.get("options/sid").as_i64())
                    && let Err(error) = mpv.set("options/sid", option)
                {
                    log::error!("{error:#}");
                }
                link.remembered().hook(&name, &mpv);
                let chosen = mpv.get("options/sid");
                if name == "on_preloaded" && chosen.as_str() != Some("auto") {
                    chosen_subtitles = chosen.as_i64();
                }
                // As an option of `loadfile`, it would get lost when mpv adds the rest of the folder.
                if name == "on_load"
                    && let Some((file, Some(start))) = &*link.opened()
                    && path.as_str() == Some(file)
                    && let Err(error) = mpv.set("file-local-options/start", format!("{start:.3}"))
                {
                    log::error!("{error:#}");
                }
                if let Err(error) = mpv.continue_hook(id) {
                    log::error!("{error:#}");
                }
            }
            Event::FileLoaded => {
                link.remembered().loaded();
                watched = is_over(&mpv.get("start"), &mpv.get("duration"));
                let subtitles = link.subtitles();
                let own = subtitles.iter().filter(|(video, _)| Path::new(video) == Path::new(&path));
                let own: Vec<_> = own.map(|(_, file)| file.clone()).collect();
                if !own.is_empty() {
                    // They may be on a slow drive.
                    let link = link.clone();
                    thread::spawn(move || link.add_subtitles(&own));
                }
                offer_created_subtitles(link, &mpv, &path, chosen_subtitles);
            }
            Event::PlaybackRestart => {
                startup::trace_once("first video frame");
                link.follow_replay(&mpv, true);
                link.opened().take();
                if watching.is_none() {
                    watching = recent_video(&mpv, &path).map(|video| (video, Instant::now()));
                }
                // mpv also resumes what was watched to the end, and would only show the last picture.
                if std::mem::take(&mut watched) {
                    Request::Command(["seek", "0", "absolute+exact"].map(str::to_owned).into()).run(&mpv);
                    send(Update::Plays);
                    Request::Set("pause".into(), false.into()).run(&mpv);
                }
                send(Update::PlaybackStarted);
            }
            Event::EndFile(reason) => {
                finished = reason == EndReason::Finished;
                if let Some((video, since)) = watching.take()
                    && (finished || since.elapsed() > SKIMMED)
                {
                    recent::add(recent::Video { position, ..video });
                }
                link.leave_replay(mpv.get("options/sid").as_i64());
                let EndReason::Error(reason) = reason else { continue };
                log::error!("{path}: {reason}");
                let reason = why(&reason, &first_error);
                // The rest of the folder must not play in place of the file the user asked for.
                if link.opened().take().is_some_and(|(opened, _)| Path::new(&opened) == Path::new(&path)) {
                    Request::Command(vec!["stop".into()]).run(&mpv);
                }
                let name = file_name(&path);
                send(Update::Event(PlayerEvent::Failed(tr("Can't play {}: {}").with(&[&name, &message(reason)]))));
            }
            Event::Log { level, prefix, text } => {
                let text = text.trim();
                if level == "error" && prefix == "rife" {
                    send(Update::Event(PlayerEvent::NotSmooth(message(text))));
                }
                match &*level {
                    "fatal" | "error" => {
                        log::error!("mpv/{prefix}: {text}");
                        // What follows are only its consequences.
                        if first_error.is_empty() {
                            first_error = text.to_owned();
                        }
                    }
                    "warn" => log::warn!("mpv/{prefix}: {text}"),
                    _ => log::info!("mpv/{prefix}: {text}"),
                }
            }
            Event::Shutdown => break,
            _ => {}
        }
    }
    send(Update::Event(PlayerEvent::Closing));
    *link.connection() = Connection::Closed;
    // Ends mpv, as nobody else holds it any more.
    drop(mpv);
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// The sender keeps the channel open.
    fn link() -> (Link, Sender<Update>) {
        let (sender, updates) = async_channel::unbounded();
        (Link::new(updates, sender.downgrade(), false), sender)
    }

    #[test]
    fn failures_name_the_reason() {
        let missing = r"Cannot open file 'C:\film.mkv': No such file or directory";
        assert_eq!(why("loading failed", missing), "No such file or directory");
        assert_eq!(why("loading failed", "Failed to open it."), "Failed to open it.");
        assert_eq!(why("loading failed", ""), "loading failed");
        assert_eq!(why("unrecognized file format", "Something else"), "unrecognized file format");
    }

    #[test]
    fn the_last_files_opened_win() {
        let (link, _) = link();
        let (a, b) = (vec![r"C:\a.mkv".to_owned()], vec![r"C:\b.mkv".to_owned()]);
        let (slow, quick) = (link.next_opening(&a), link.next_opening(&b));
        assert_eq!(link.next_opening(&[r"C:\b.srt".into()]), quick, "subtitles leave the video alone");
        link.open(b, Some(38.), false, quick);
        link.open(a, None, false, slow);
        let Connection::Waiting(requests) = &*link.connection() else { unreachable!() };
        let commands: Vec<_> = requests
            .iter()
            .filter_map(|request| if let Request::Command(args) = request { Some(args) } else { None })
            .collect();
        assert_eq!(commands, [&["loadfile", r"C:\b.mkv", "replace"]]);
        assert_eq!(*link.opened(), Some((r"C:\b.mkv".into(), Some(38.))));
    }

    const VIDEO: &str = "av://lavfi:testsrc2=d=60";

    /// A link to an mpv without picture and sound.
    fn silent() -> (Link, Sender<Update>, Arc<Mpv>) {
        mpv::load(&paths::runtime_dir()).unwrap();
        let mpv = Mpv::new(&[("vo", "null"), ("ao", "null"), ("idle", "yes"), ("config", "no")]).unwrap();
        let (mpv, (link, sender)) = (Arc::new(mpv), link());
        *link.connection() = Connection::Ready(mpv.clone());
        (link, sender, mpv)
    }

    /// What the user has been told.
    fn messages(link: &Link) -> Vec<String> {
        let updates = std::iter::from_fn(|| link.updates.try_recv().ok());
        let message =
            |update| if let Update::Event(PlayerEvent::Failed(message)) = update { Some(message) } else { None };
        updates.filter_map(message).collect()
    }

    fn wait_for(mpv: &Mpv, wanted: impl Fn(&Event) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !wanted(&mpv.wait_event(0.1)) {
            assert!(Instant::now() < end, "mpv takes too long");
        }
    }

    #[test]
    fn dropped_subtitles_join_the_video() {
        let file = std::env::temp_dir().join(format!("karfunkel-{}; ä, 100%.srt", std::process::id()));
        std::fs::write(&file, "1\n00:00:00,000 --> 00:01:00,000\nHello\n").unwrap();
        let (link, _sender, mpv) = silent();
        let subtitles = file.to_string_lossy().into_owned();
        link.open(vec![subtitles.clone()], None, false, 0);
        assert_eq!(messages(&link), ["Open a video first, then its subtitles"]);
        link.open(vec![VIDEO.into()], None, false, 0);
        wait_for(&mpv, |event| *event == Event::FileLoaded);
        mpv.set("sub-visibility", false).unwrap();
        link.open(vec![subtitles.clone(), subtitles, "missing.srt".into()], None, false, 0);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(messages(&link), ["There are no subtitles in missing.srt"]);
        assert_eq!(mpv.get("sub-visibility").as_bool(), Some(true));
        assert_eq!(mpv.get("track-list").items().len(), 2, "each file only once");
        assert_eq!(mpv.get("path").as_str(), Some(VIDEO), "the video plays on");
        assert_eq!(mpv.get("sid").as_i64(), Some(1), "and the subtitles are selected");
    }

    #[test]
    fn subtitles_find_their_video() {
        let videos = [r"C:\Series 1.mkv", r"C:\Series 10.mkv", r"C:\Other.mkv"].map(str::to_owned);
        for (subtitles, video) in [("series 1.de.srt", 0), ("Series 10.srt", 1), ("other.ass", 2), ("German.srt", 0)] {
            assert_eq!(video_of(&format!(r"D:\{subtitles}"), &videos), videos[video], "{subtitles}");
        }
        for (file, subtitles) in
            [("a.SRT", true), ("a.srt.mkv", false), ("srt", false), ("a.mks", true), ("a.mkv", false)]
        {
            assert_eq!(is_subtitles(file), subtitles, "{file}");
        }
    }

    #[test]
    fn a_passage_has_subtitles_only_while_it_lasts() {
        let (link, _sender, mpv) = silent();
        // The generated picture can't be sought.
        let folder = std::env::temp_dir().join(format!("karfunkel-{}-replay", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (video, file) = (folder.join("a.mkv").to_string_lossy().into_owned(), folder.join("b.srt"));
        let picture = ["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=64x36:r=5:d=60", "-c:v", "mjpeg", &video];
        assert!(karfunkel_core::ffmpeg::command().args(picture).status().unwrap().success());
        std::fs::write(&file, "1\n00:00:00,000 --> 00:01:00,000\nHello\n").unwrap();
        mpv.command(&["loadfile", &video]).unwrap();
        wait_for(&mpv, |event| *event == Event::FileLoaded);
        mpv.command(&["sub-add", &file.to_string_lossy(), "auto"]).unwrap();
        mpv.set("pause", true).unwrap();
        // Changes wait in mpv's queue for a moment.
        let expect = |track: Option<i64>, visible: bool, why: &str| {
            let end = Instant::now() + Duration::from_secs(10);
            while (mpv.get("sid").as_i64(), mpv.get("sub-visibility").as_bool()) != (track, Some(visible)) {
                assert!(Instant::now() < end, "{why}");
                thread::sleep(Duration::from_millis(5));
            }
        };
        let go = |time: &str| {
            // Older jumps are over.
            while mpv.wait_event(0.05) != Event::None {}
            mpv.command(&["seek", time, "absolute+exact"]).unwrap();
            wait_for(&mpv, |event| *event == Event::PlaybackRestart);
            link.follow_replay(&mpv, true);
        };
        let start = || {
            *link.replay() = Some(Replay {
                from: 12.,
                until: 20.,
                track: 1,
                shown: None,
                visible: false,
                option: Node::None,
                arrived: false,
            });
            link.show_replay();
        };
        for elsewhere in ["20", "50", "3"] {
            start();
            for within in ["12", "19"] {
                go(within);
                expect(Some(1), true, within);
            }
            go(elsewhere);
            expect(None, false, elsewhere);
        }
        let option = || mpv.get("options/sid").as_str().map(str::to_owned);
        link.leave_replay(None);
        while option().as_deref() != Some("auto") {
            thread::sleep(Duration::from_millis(5));
        }
        start();
        go("12");
        mpv.set("sid", "no").unwrap();
        mpv.set("sub-visibility", true).unwrap();
        go("50");
        expect(None, true, "the user has decided");
        mpv.set("sid", "auto").unwrap();
        start();
        go("12");
        mpv.command(&["loadfile", &video]).unwrap();
        wait_for(&mpv, |event| matches!(event, Event::EndFile(_)));
        link.leave_replay(mpv.get("options/sid").as_i64());
        wait_for(&mpv, |event| *event == Event::FileLoaded);
        assert_eq!(option().as_deref(), Some("auto"), "nothing stays for the next file");
        assert!(link.replay().is_none());
        drop((link, mpv));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn notices_the_intro_once() {
        let mut intro = Intro::default();
        assert_eq!(intro.pass(5.), None);
        assert!(!intro.set(Some(10.0..40.), 5.));
        assert_eq!([9., 10., 11., 39., 40.].map(|time| intro.pass(time)), [None, Some(true), None, Some(false), None]);
        assert!(intro.set(Some(10.0..40.), 20.), "found while it plays");
        assert!(!intro.set(None, 20.));
        assert_eq!(intro.pass(21.), None);
    }

    #[test]
    fn only_paths_are_made_absolute() {
        assert_eq!(absolute("https://example.org/a.m3u8".into()), "https://example.org/a.m3u8");
        assert!(Path::new(&absolute("film.mkv".into())).is_absolute());
    }

    #[test]
    fn only_files_in_reach_bring_their_folder() {
        assert!(has_siblings(r"C:\Filme\film.mkv"));
        assert!(!has_siblings(&std::env::temp_dir().to_string_lossy()));
        assert!(!has_siblings(&format!(r"C:\{}\film.mkv", "ü".repeat(260))));
        assert!(has_siblings(&format!(r"C:\{}\film.mkv", "ü".repeat(240))), "characters count, not bytes");
    }

    #[test]
    fn only_the_very_end_counts_as_over() {
        let over = |start: &str, duration: Node| is_over(&start.into(), &duration);
        assert!(over("60.000666", 60.0.into()));
        assert!(over("59.960000", 60.0.into()));
        assert!(!over("58.000000", 60.0.into()));
        assert!(!over("none", 60.0.into()));
        assert!(!over("0.000000", 0.5.into()), "short clips start as usual");
        assert!(!over("60", Node::None), "live streams have no end");
    }
}
