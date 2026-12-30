//! The connection to mpv, which decides everything: the interface shows its properties and sends it commands.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Once, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

use anyhow::{Result, anyhow};
use async_channel::{Receiver, Sender};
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
    settings::{self, Defaults, Settings},
    speech::TITLE,
    startup,
    video_layer::SwapChain,
};

pub mod state;
use state::{OBSERVED, State};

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
        let link = self.link.clone();
        cx.on_app_quit(move |_| {
            let running = !matches!(*link.connection(), Connection::Closed);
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

    /// Runs an mpv command, as in `input.conf`.
    pub fn command(&self, args: &[impl AsRef<str>]) {
        self.link.send(Request::Command(args.iter().map(|arg| arg.as_ref().to_owned()).collect()));
    }

    /// Runs an mpv command and says whether it worked.
    pub fn run(&self, args: &[&str], cx: &App) -> Task<Result<()>> {
        let args: Vec<_> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let mpv = match &*self.link.connection() {
            Connection::Ready(mpv) => mpv.clone(),
            _ => return Task::ready(Err(anyhow!("mpv is not running"))),
        };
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
        let mpv = mpv.clone();
        cx.background_executor().spawn(async move { add_created_subtitles(&mpv, &video, &subtitles, select) }).detach();
    }

    /// Keeps `audio-device-list` in `state()` from the first call on. Asking Windows for it takes a while, so this waits until somebody wants to see it.
    pub fn watch_devices(&self) {
        self.link.watches_devices.call_once(|| self.link.send(Request::Observe("audio-device-list")));
    }

    /// Plays files or URLs in place of the current ones.
    pub fn open(&self, files: Vec<String>, cx: &App) {
        let (link, folder, number) = (self.link.clone(), settings::get(cx).play_folder, self.link.next_opening());
        cx.background_executor().spawn(async move { link.open(files, folder, number) }).detach();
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
    /// These hold the bits of an `f64`.
    time: AtomicU64,
    buffered: AtomicU64,
    seconds_per_pixel: AtomicU64,
    /// Counts how often files were opened.
    openings: AtomicU64,
    /// The one local file the user opened, until it plays or fails.
    opened: Mutex<Option<String>>,
    intro: Mutex<Intro>,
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
    Property(String, Node),
    SwapChain(Option<SwapChain>),
    FileStarted,
    PlaybackStarted,
    Intro(bool),
    Event(PlayerEvent),
}

impl Update {
    fn apply(self, state: &mut State, cx: &mut Context<State>) {
        match self {
            Self::Defaults(defaults) => settings::set_defaults(defaults, cx),
            Self::Property(name, value) => {
                settings::observe(&name, &value, cx);
                state.apply(&name, value);
            }
            Self::SwapChain(swap_chain) => state.swap_chain = swap_chain,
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
    let link = Arc::new(Link::new(updates, !files.is_empty()));
    let spawn = |name: &str, work: Box<dyn FnOnce() + Send>| {
        thread::Builder::new().name(name.into()).spawn(work).expect("Windows can start a thread");
    };
    let (shared, folder) = (link.clone(), settings.play_folder);
    spawn("mpv", Box::new(move || run(&shared, &settings, &sender)));
    if link.opens_files {
        let (shared, number) = (link.clone(), link.next_opening());
        spawn("open", Box::new(move || shared.open(files, folder, number)));
    }
    link
}

impl Link {
    fn new(updates: Receiver<Update>, opens_files: bool) -> Self {
        Self {
            connection: Mutex::new(Connection::Waiting(Vec::new())),
            updates,
            time: AtomicU64::new(0),
            buffered: AtomicU64::new(0),
            seconds_per_pixel: AtomicU64::new(HIDDEN.to_bits()),
            openings: AtomicU64::new(0),
            opened: Mutex::new(None),
            intro: Mutex::default(),
            opens_files,
            watches_devices: Once::new(),
        }
    }

    fn connection(&self) -> MutexGuard<'_, Connection> {
        self.connection.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn opened(&self) -> MutexGuard<'_, Option<String>> {
        self.opened.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn intro(&self) -> MutexGuard<'_, Intro> {
        self.intro.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn send(&self, request: Request) {
        match &mut *self.connection() {
            Connection::Waiting(requests) => requests.push(request),
            Connection::Ready(mpv) => request.run(mpv),
            Connection::Closed => {}
        }
    }

    /// The number for `open`. Whoever gets the last one wins.
    fn next_opening(&self) -> u64 {
        self.openings.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Looking at the files may take minutes when a network drive is gone, so this never runs on the main thread, nor does anything wait for it.
    fn open(&self, files: Vec<String>, folder: bool, number: u64) {
        let files: Vec<_> = files.into_iter().map(absolute).collect();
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
        *opened = single;
        self.send(Request::Set("autocreate-playlist".into(), if siblings { "same" } else { "no" }.into()));
        self.send(Request::Set("directory-mode".into(), if siblings { "ignore" } else { "auto" }.into()));
        self.send(Request::Set("pause".into(), false.into()));
        for (index, file) in files.into_iter().enumerate() {
            let mode = if index == 0 { "replace" } else { "append" };
            self.send(Request::Command(vec!["loadfile".into(), file, mode.into()]));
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
    mpv.request_log(if log::log_enabled!(log::Level::Info) { "info" } else { "error" })?;
    let defaults = apply(settings, &mpv);
    for name in OBSERVED {
        mpv.observe(name)?;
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

/// Adds the subtitles that were made of this file earlier. They come after mpv has chosen its tracks, so it can't find them by itself when they were on the last time.
fn offer_created_subtitles(mpv: &Arc<Mpv>, path: &str) {
    if is_url(path) {
        return;
    }
    let (mpv, video) = (Arc::downgrade(mpv), PathBuf::from(path));
    // A network drive can take its time to answer.
    thread::spawn(move || {
        let kept = speech::kept(&video);
        let Some(mpv) = mpv.upgrade().filter(|_| !kept.is_empty()) else { return };
        let tracks = mpv.get("track-list");
        let has = |id: i64| {
            let is = |track: &Node| track.get("type").as_str() == Some("sub") && track.get("id").as_i64() == Some(id);
            tracks.items().iter().any(is)
        };
        let mut select = mpv.get("options/sid").as_i64().is_some_and(|id| !has(id));
        for subtitles in kept {
            add_created_subtitles(&mpv, &video, &subtitles, std::mem::take(&mut select));
        }
    });
}

/// Adds subtitles that were made of `video`, in the place of an earlier version of them. If that was on, the new one is as well.
fn add_created_subtitles(mpv: &Mpv, video: &Path, subtitles: &Subtitles, select: bool) {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one_at_a_time = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    if mpv.get("path").as_str().map(Path::new) != Some(video) {
        return;
    }
    let file = subtitles.file.to_string_lossy();
    let tracks = mpv.get("track-list");
    let mut old = tracks.items().to_vec();
    old.retain(|track| track.get("external-filename").as_str() == Some(&file));
    let select = select || old.iter().any(|track| track.get("selected").as_bool() == Some(true));
    let mode = if select { "select" } else { "auto" };
    let added = mpv.command(&["sub-add", &file, mode, TITLE.get(), &subtitles.language]);
    let replaced = added.and_then(|()| {
        let mut ids = old.iter().filter_map(|track| track.get("id").as_i64());
        ids.try_for_each(|id| mpv.command(&["sub-remove", &id.to_string()]))
    });
    if let Err(error) = replaced {
        log::warn!("{file}: {error:#}");
    }
}

/// Waits for mpv's events until it shuts down. The channel closes at the end, which quits the app.
fn run(link: &Link, settings: &Settings, updates: &Sender<Update>) {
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
            send(Update::Property("idle-active".into(), true.into()));
            send(Update::Event(PlayerEvent::Failed(
                tr("mpv could not start: {}").with(&[&message(&format!("{error:#}"))]),
            )));
            // The window stays open with the message until the user closes it.
            loop {
                thread::park();
            }
        }
    };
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
    let mut path = String::new();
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
                        send(Update::Property("demuxer-cache-time".into(), buffered.into()));
                        true
                    }
                    _ => true,
                };
                if wanted {
                    send(Update::Property(name, value));
                }
            }
            Event::StartFile => {
                starting = false;
                finished = false;
                path = mpv.get("path").as_str().unwrap_or_default().to_owned();
                first_error.clear();
                link.time.store(0, Ordering::Relaxed);
                link.buffered.store(0, Ordering::Relaxed);
                link.intro().set(None, 0.);
                send(Update::FileStarted);
            }
            Event::FileLoaded => {
                watched = is_over(&mpv.get("start"), &mpv.get("duration"));
                offer_created_subtitles(&mpv, &path);
            }
            Event::PlaybackRestart => {
                startup::trace_once("first video frame");
                link.opened().take();
                // mpv also resumes what was watched to the end, and would only show the last picture.
                if std::mem::take(&mut watched) {
                    Request::Command(["seek", "0", "absolute+exact"].map(str::to_owned).into()).run(&mpv);
                    Request::Set("pause".into(), false.into()).run(&mpv);
                }
                send(Update::PlaybackStarted);
            }
            Event::EndFile(EndReason::Finished) => finished = true,
            Event::EndFile(EndReason::Error(reason)) => {
                log::error!("{path}: {reason}");
                let reason = why(&reason, &first_error);
                // The rest of the folder must not play in place of the file the user asked for.
                if link.opened().take().is_some_and(|opened| Path::new(&opened) == Path::new(&path)) {
                    Request::Command(vec!["stop".into()]).run(&mpv);
                }
                let name = Path::new(&path).file_name().map_or(path.clone().into(), |name| name.to_string_lossy());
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
    use super::*;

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
        let link = Link::new(async_channel::unbounded().1, false);
        let (slow, quick) = (link.next_opening(), link.next_opening());
        link.open(vec![r"C:\b.mkv".into()], false, quick);
        link.open(vec![r"C:\a.mkv".into()], false, slow);
        let Connection::Waiting(requests) = &*link.connection() else { unreachable!() };
        let commands: Vec<_> = requests
            .iter()
            .filter_map(|request| if let Request::Command(args) = request { Some(args) } else { None })
            .collect();
        assert_eq!(commands, [&["loadfile", r"C:\b.mkv", "replace"]]);
        assert_eq!(link.opened().as_deref(), Some(r"C:\b.mkv"));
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
