//! The connection to mpv, which decides everything: the interface shows its properties and sends it commands.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

use anyhow::{Context as _, Result};
use async_channel::{Receiver, Sender};
use gpui::{App, AppContext as _, Context, Entity, EventEmitter};
use karfunkel_core::{
    mpv::{self, EndReason, Event, Mpv, Node},
    paths,
};

use crate::startup;

pub mod state;
use state::{OBSERVED, State};

/// What the interface depends on, whatever the user's `mpv.conf` says.
const REQUIRED: &[(&str, &str)] = &[
    ("vo", "gpu-next"),
    ("gpu-api", "d3d11"),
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
    ("input-default-bindings", "yes"),
    ("osd-font", "Segoe UI"),
    // The window sets the size and the margins in real pixels, so the text stays small in a large window.
    ("osd-scale-by-window", "no"),
    ("osd-duration", "1200"),
    // The default is the bar, which is off.
    ("osd-on-seek", "msg"),
    // As mpv does when it is started without a console; the working directory can be anything then.
    ("screenshot-dir", "~~desktop/"),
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
    pub fn command(&self, args: &[&str]) {
        self.link.send(Request::Command(args.iter().map(|arg| (*arg).to_owned()).collect()));
    }

    /// Plays files or URLs in place of the current ones.
    pub fn open(&self, files: Vec<String>) {
        self.link.open(files);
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

    /// Jumps to a time in seconds: to the exact frame, or faster to a keyframe nearby.
    pub fn seek(&self, time: f64, exact: bool) {
        let mode = if exact { "absolute+exact" } else { "absolute+keyframes" };
        self.command(&["seek", &format!("{time:.3}"), mode]);
    }

    /// Says how finely the position is on screen, or `None` while it is hidden. Smaller steps are never reported, so they cost no redraw.
    pub fn show_time(&self, seconds_per_pixel: Option<f64>, cx: &mut App) {
        let step = seconds_per_pixel.map_or(HIDDEN, |step| step.max(f64::MIN_POSITIVE));
        let before = f64::from_bits(self.link.seconds_per_pixel.swap(step.to_bits(), Ordering::Relaxed));
        if before == HIDDEN && step != HIDDEN {
            let time = f64::from_bits(self.link.time.load(Ordering::Relaxed));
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
    /// The one local file the user opened, until it plays or fails.
    opened: Mutex<Option<String>>,
    opens_files: bool,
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
}

enum Update {
    Property(String, Node),
    FileStarted,
    PlaybackStarted,
    Event(PlayerEvent),
}

impl Update {
    fn apply(self, state: &mut State, cx: &mut Context<State>) {
        match self {
            Self::Property(name, value) => state.apply(&name, value),
            Self::FileStarted => state.start_file(),
            Self::PlaybackStarted => state.started = true,
            Self::Event(event) => cx.emit(event),
        }
    }
}

/// Starts mpv on a thread of its own and plays `files` as soon as it is ready.
pub fn start(files: Vec<String>) -> Arc<Link> {
    let (sender, updates) = async_channel::unbounded();
    let link = Arc::new(Link {
        connection: Mutex::new(Connection::Waiting(Vec::new())),
        updates,
        time: AtomicU64::new(0),
        buffered: AtomicU64::new(0),
        seconds_per_pixel: AtomicU64::new(HIDDEN.to_bits()),
        opened: Mutex::new(None),
        opens_files: !files.is_empty(),
    });
    let shared = link.clone();
    let play = move || {
        // Looking at the files may take a while on a network drive, so not even that happens on the main thread.
        if shared.opens_files {
            shared.open(files);
        }
        run(&shared, &sender);
    };
    thread::Builder::new().name("mpv".into()).spawn(play).expect("Windows can start a thread");
    link
}

impl Link {
    fn connection(&self) -> MutexGuard<'_, Connection> {
        self.connection.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn opened(&self) -> MutexGuard<'_, Option<String>> {
        self.opened.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn send(&self, request: Request) {
        match &mut *self.connection() {
            Connection::Waiting(requests) => requests.push(request),
            Connection::Ready(mpv) => request.run(mpv),
            Connection::Closed => {}
        }
    }

    fn open(&self, files: Vec<String>) {
        let files: Vec<_> = files.into_iter().map(absolute).collect();
        let single = match &files[..] {
            [file] if !is_url(file) => Some(file.clone()),
            _ => None,
        };
        // A single file brings the rest of its folder along for the next button, but not the folders in there.
        let siblings = single.as_ref().is_some_and(|file| !Path::new(file).is_dir());
        *self.opened() = single;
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
        };
        if let Err(error) = result {
            log::error!("{error:#}");
        }
    }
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

/// The flag says whether the user's `mpv.conf` had to be left out.
fn connect() -> Result<(Mpv, bool)> {
    mpv::load(&paths::runtime_dir())?;
    let directory = paths::config_dir();
    let directory = directory.to_string_lossy();
    // Without a place for compiled shaders, heavy upscalers take over a second to appear.
    let cache =
        std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from).join(r"Karfunkel\shaders");
    if let Err(error) = std::fs::create_dir_all(&cache) {
        log::warn!("no shader cache in {}: {error}", cache.display());
    }
    let cache = cache.to_string_lossy();
    let create = |config| {
        let config = [("config", config), ("config-dir", &*directory), ("gpu-shader-cache-dir", &*cache)];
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
    for name in OBSERVED {
        mpv.observe(name)?;
    }
    Ok((mpv, ignored))
}

/// The reason to tell the user. mpv only says "loading failed" for most of them and logs the rest, as in `Cannot open file 'x': No such file or directory`.
fn why<'a>(reason: &'a str, first_error: &'a str) -> &'a str {
    if reason != "loading failed" || first_error.is_empty() {
        return reason;
    }
    first_error.rsplit(": ").next().unwrap_or(first_error)
}

/// Waits for mpv's events until it shuts down. The channel closes at the end, which quits the app.
fn run(link: &Link, updates: &Sender<Update>) {
    let send = |update| drop(updates.try_send(update));
    let mpv = match connect().context("mpv could not start") {
        Ok((mpv, ignored)) => {
            if ignored {
                send(Update::Event(PlayerEvent::Failed(
                    "mpv can't start with your mpv.conf, so it was ignored".into(),
                )));
            }
            Arc::new(mpv)
        }
        Err(error) => {
            log::error!("{error:#}");
            *link.connection() = Connection::Closed;
            send(Update::Property("idle-active".into(), true.into()));
            send(Update::Event(PlayerEvent::Failed(format!("{error:#}"))));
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
    let mut path = String::new();
    let mut first_error = String::new();
    let (mut sent_time, mut sent_buffered, mut network) = (0., 0., false);
    loop {
        match mpv.wait_event(-1.) {
            Event::Property { name, value } => {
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
                let wanted = match &*name {
                    "idle-active" => !starting,
                    "time-pos" => shows(&value, &link.time, &mut sent_time),
                    // Local files have nothing to show here, and must not cost a redraw.
                    "demuxer-cache-time" => shows(&value, &link.buffered, &mut sent_buffered) && network,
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
                path = mpv.get("path").as_str().unwrap_or_default().to_owned();
                first_error.clear();
                link.time.store(0, Ordering::Relaxed);
                link.buffered.store(0, Ordering::Relaxed);
                send(Update::FileStarted);
            }
            Event::PlaybackRestart => {
                startup::trace_once("first video frame");
                link.opened().take();
                send(Update::PlaybackStarted);
            }
            Event::EndFile(EndReason::Error(reason)) => {
                log::error!("{path}: {reason}");
                let reason = why(&reason, &first_error);
                // The rest of the folder must not play in place of the file the user asked for.
                if link.opened().take().is_some_and(|opened| Path::new(&opened) == Path::new(&path)) {
                    Request::Command(vec!["stop".into()]).run(&mpv);
                }
                let name = Path::new(&path).file_name().map_or(path.clone().into(), |name| name.to_string_lossy());
                send(Update::Event(PlayerEvent::Failed(format!("Can't play {name}: {reason}"))));
            }
            Event::Log { level, prefix, text } => {
                let text = text.trim();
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
    fn only_paths_are_made_absolute() {
        assert_eq!(absolute("https://example.org/a.m3u8".into()), "https://example.org/a.m3u8");
        assert!(Path::new(&absolute("film.mkv".into())).is_absolute());
    }
}
