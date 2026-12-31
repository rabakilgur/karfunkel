//! Plays the shared file on a TV: on a Chromecast, or on a device that knows DLNA.
//!
//! The TV fetches the file from the server in `share`. A thread for each connection tells it what to do and reports what it does.

mod chromecast;
mod discovery;
mod dlna;
mod follow;
mod network;

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    sync::mpsc::{self, TryRecvError},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use anyhow::Result;
use serde::{Deserialize, Serialize};

pub use self::{
    discovery::Search,
    dlna::Services,
    follow::{Action, Follower, Here, Order},
    network::Network,
};

use crate::share::hdr::Hidden;

const CANNOT_PLAY: &str = "the TV can't play this file";

/// A device that can show videos.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// As its owner calls it.
    pub name: String,
    /// Whether it says that it plays nothing but sound.
    pub is_speaker: bool,
    address: Address,
}

#[derive(Clone, Debug, PartialEq)]
enum Address {
    Chromecast(SocketAddrV4),
    Dlna(Box<Services>),
}

/// What a TV is to play. The paths are those of the server that shares it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub port: u16,
    pub title: String,
    /// In seconds, if it is known.
    pub duration: Option<f64>,
    /// Whether there is a picture rather than sound with a cover.
    pub is_video: bool,
    /// The untouched file and its type, unless another quality or subtitles made of pictures are wanted.
    pub file: Option<(String, &'static str)>,
    /// Whether that file is in HDR. The converted version never is.
    pub is_hdr: bool,
    /// What the device is to get of that.
    pub hdr: Hdr,
    /// Whether browsers can play that file, and so can Chromecasts.
    pub plays_in_browsers: bool,
    /// The folder of the converted version.
    pub stream: Option<String>,
    /// If that is larger than every TV can play: what its address begins with, and what the same in Full HD begins with.
    pub smaller: Option<[String; 2]>,
    pub subtitles: Vec<Text>,
    /// The index of those to show.
    pub shown: Option<usize>,
}

impl Source {
    /// The file without what the device is not to get of it, if it is to get it at all.
    pub fn allowed_file(&self) -> Option<(String, &'static str)> {
        let Hdr { on, hdr10_plus, dolby_vision } = self.hdr;
        let (path, kind) = self.file.as_ref().filter(|_| on || !self.is_hdr || self.stream.is_none())?;
        let hidden = Hidden { hdr10_plus: !hdr10_plus, dolby_vision: !dolby_vision };
        Some((format!("{}{path}", hidden.prefix()), kind))
    }
}

/// What a device gets of a video in HDR.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hdr {
    /// If not, it gets the converted version.
    pub on: bool,
    /// If not, these are hidden from it. Most videos that have them have HDR10 as well.
    pub hdr10_plus: bool,
    pub dolby_vision: bool,
}

impl Default for Hdr {
    fn default() -> Self {
        Self { on: true, hdr10_plus: true, dolby_vision: true }
    }
}

impl Device {
    /// What it gets of a video in HDR as long as nobody has chosen something else.
    pub fn hdr(&self) -> Hdr {
        // One of these showed a film with either of them in grey, and with HDR10 alone as it should be.
        let is_grey = matches!(&self.address, Address::Dlna(services) if services.is_vidaa);
        Hdr { hdr10_plus: !is_grey, dolby_vision: !is_grey, ..Hdr::default() }
    }

    /// Whether it can get this source in HDR, rather than a converted version because of the quality, the subtitles or the sound. `None` if there is nothing to choose.
    pub fn takes_hdr(&self, source: &Source) -> Option<bool> {
        match &self.address {
            Address::Dlna(services) if source.is_hdr => Some(source.file.is_some() && services.burnt(source).is_none()),
            // Its player is a browser, which gets HDR converted.
            _ => None,
        }
    }
}

/// Subtitles that a TV can load.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    /// Without its extension, `.vtt` or `.srt`.
    pub path: String,
    pub title: String,
    pub language: Option<String>,
    /// The folder of a converted version that has them in the picture, for TVs that show none themselves.
    pub burnt: Option<String>,
}

/// What a TV does.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// It has not started with this source yet.
    Loading,
    Playing,
    Paused,
    /// It waits for more to arrive.
    Buffering,
    /// It has come to the end.
    Finished,
    /// Somebody has ended it at the TV.
    Stopped,
    /// It cannot play this.
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub phase: Phase,
    /// The position in seconds, and when it was there.
    pub time: f64,
    pub at: Instant,
    /// In percent. `None` as long as the device has not said it.
    pub volume: Option<f64>,
    pub muted: Option<bool>,
}

impl Status {
    fn new() -> Self {
        Self { phase: Phase::Loading, time: 0., at: Instant::now(), volume: None, muted: None }
    }

    /// The position at a moment.
    pub fn time_at(&self, now: Instant) -> f64 {
        let passed = if self.phase == Phase::Playing { now.saturating_duration_since(self.at) } else { Duration::ZERO };
        self.time + passed.as_secs_f64()
    }
}

/// What a connection tells the app.
#[derive(Clone, Debug, PartialEq)]
pub enum Report {
    /// The device is there and waits for a source.
    Connected(Status),
    /// About the source that was loaded with this number.
    Status(u64, Status),
    /// Whether the device gets a converted version of that source. Can change when it refuses the file, or with other subtitles.
    Converted(u64, bool),
    /// The last report.
    Ended(End),
}

#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// Somebody has ended it at the TV.
    Stopped,
    /// The TV does not answer any more.
    Gone,
    /// It did not start, or cannot play this, for the reason given. The log has the details.
    Failed(String),
}

enum Command {
    /// The source with its number, the position to start at, and whether it plays.
    Load(u64, Box<Source>, f64, bool),
    Order(Order),
}

/// How long a new connection waits for the last one to end, which is longer than any device may take for an order.
const LAST_GOODBYE: Duration = Duration::from_secs(35);

/// A connection to a TV. Dropping it ends what the TV plays, which can take a few seconds if it does not answer.
pub struct Cast {
    commands: Option<mpsc::Sender<Command>>,
    thread: Option<JoinHandle<()>>,
}

impl Cast {
    /// Connects in the background, once nobody can send to `last` any more. That is for the end of the last connection to the same device. `report` runs on the thread of the connection.
    pub fn start(
        network: Network,
        device: Device,
        last: Option<mpsc::Receiver<()>>,
        report: impl Fn(Report) + Send + 'static,
    ) -> Result<Self> {
        let (sender, commands) = mpsc::channel();
        let run = move || {
            if let Some(last) = last {
                let _ = last.recv_timeout(LAST_GOODBYE);
            }
            if let Some(end) = run(network, &device, &commands, &report) {
                report(Report::Ended(end));
            }
        };
        let thread = thread::Builder::new().name("cast".into()).spawn(run)?;
        Ok(Self { commands: Some(sender), thread: Some(thread) })
    }

    /// Plays something from a position on. The reports about it have the same `number`. With the number of the last one, only other subtitles may have been chosen, which not every TV has to load anew for.
    pub fn load(&self, number: u64, source: Source, time: f64, playing: bool) {
        self.send(Command::Load(number, Box::new(source), time, playing));
    }

    pub fn order(&self, order: Order) {
        self.send(Command::Order(order));
    }

    fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            // Once the connection has ended, nobody listens.
            let _ = commands.send(command);
        }
    }
}

impl Drop for Cast {
    fn drop(&mut self) {
        self.commands = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// One version of a source, as a device gets it.
#[derive(Clone, Debug, PartialEq)]
struct Clip {
    form: Form,
    url: String,
    kind: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    File,
    /// HLS.
    Playlist,
    /// Converted without a known size. It starts at the wanted position, so another one needs another address.
    Endless,
}

/// What both kinds of devices can do. Errors mean that the device is gone.
trait Receiver {
    /// This computer, as the device sees it.
    fn local(&self) -> Ipv4Addr;
    /// The versions of a source to try, the best one first. `base` is the server's address without a slash at the end.
    fn clips(&self, source: &Source, base: &str) -> Vec<Clip>;
    fn load(&mut self, source: &Source, clip: &Clip, base: &str, time: f64, playing: bool) -> Result<()>;
    fn order(&mut self, order: Order) -> Result<()>;
    /// Shows other subtitles of the same source. Returns `false` if it has to be loaded again for that.
    fn show(&mut self, shown: Option<usize>) -> Result<bool>;
    /// Hears what is new, and takes about this long.
    fn listen(&mut self, time: Duration) -> Result<()>;
    fn status(&self) -> &Status;
    fn stop(&mut self) -> Result<()>;
}

/// A source with the versions that are left to try.
struct Loaded {
    number: u64,
    source: Source,
    clips: Vec<Clip>,
    base: String,
    /// Whether it is to play, for the next version.
    playing: bool,
}

/// Returns why the connection has ended, unless the app wanted it.
fn run(network: Network, device: &Device, commands: &mpsc::Receiver<Command>, report: &dyn Fn(Report)) -> Option<End> {
    let connected: Result<Box<dyn Receiver>> = match &device.address {
        Address::Chromecast(address) => {
            chromecast::Chromecast::connect(network, *address).map(|device| Box::new(device) as _)
        }
        Address::Dlna(services) => dlna::Renderer::connect(network, services).map(|device| Box::new(device) as _),
    };
    let mut receiver = match connected {
        Ok(receiver) => receiver,
        Err(error) => {
            log::warn!("cast: {error:#}");
            return Some(End::Failed(error.to_string()));
        }
    };
    report(Report::Connected(receiver.status().clone()));
    let result = follow(&mut *receiver, commands, report);
    if let Err(error) = &result {
        log::warn!("cast: {error:#}");
        return Some(End::Gone);
    }
    // Nothing is left to do if this fails.
    let _ = receiver.stop();
    result.unwrap_or(None)
}

/// Lets a device try the first conversion in its large size, unless it has already refused one. All others are in Full HD.
fn add_smaller(clips: &mut Vec<Clip>, [large, small]: &[String; 2], only: bool) {
    let Some(first) = clips.iter().position(|clip| clip.url.contains(large)) else { return };
    let kept = clips[first].clone();
    for clip in &mut *clips {
        clip.url = clip.url.replace(large, small);
    }
    if !only {
        clips.insert(first, kept);
    }
}

fn follow(
    receiver: &mut dyn Receiver,
    commands: &mpsc::Receiver<Command>,
    report: &dyn Fn(Report),
) -> Result<Option<End>> {
    let mut loaded: Option<Loaded> = None;
    let mut reported = None;
    // Whether the device has refused a large conversion. Until it says so can take most of a minute, so once is enough.
    let mut needs_smaller = false;
    loop {
        // Only the last one of several sources or jumps counts.
        let mut waiting: Vec<Command> = Vec::new();
        loop {
            match commands.try_recv() {
                Ok(command) => {
                    match &command {
                        Command::Load(..) => {
                            waiting.retain(|other| matches!(other, Command::Order(Order::Volume(_) | Order::Mute(_))));
                        }
                        Command::Order(Order::Seek(_)) => {
                            waiting.retain(|other| !matches!(other, Command::Order(Order::Seek(_))));
                        }
                        Command::Order(_) => {}
                    }
                    waiting.push(command);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(None),
            }
        }
        for command in waiting {
            match command {
                Command::Load(number, source, time, playing) => {
                    let source = *source;
                    if let Some(loaded) = &mut loaded
                        && loaded.number == number
                        && source == (Source { shown: source.shown, ..loaded.source.clone() })
                        && receiver.show(source.shown)?
                    {
                        loaded.source = source;
                        continue;
                    }
                    let base = format!("http://{}:{}", receiver.local(), source.port);
                    let mut clips = receiver.clips(&source, &base);
                    if let Some(smaller) = &source.smaller {
                        add_smaller(&mut clips, smaller, needs_smaller);
                    }
                    let Some(clip) = clips.first() else {
                        return Ok(Some(End::Failed(CANNOT_PLAY.into())));
                    };
                    log::info!("cast: offers {clips:?}");
                    receiver.load(&source, clip, &base, time, playing)?;
                    report(Report::Converted(number, clip.form != Form::File));
                    loaded = Some(Loaded { number, source, clips, base, playing });
                }
                Command::Order(order) => {
                    if let (Some(loaded), Order::Play | Order::Pause) = (&mut loaded, &order) {
                        loaded.playing = matches!(order, Order::Play);
                    }
                    receiver.order(order)?;
                }
            }
        }

        receiver.listen(Duration::from_millis(100))?;
        let status = receiver.status().clone();
        let Some(loaded) = &mut loaded else { continue };
        if let Phase::Failed(reason) = &status.phase {
            log::warn!("the TV can't play {}: {reason}", loaded.clips[0].kind);
            let refused = loaded.clips.remove(0);
            needs_smaller |= loaded.source.smaller.as_ref().is_some_and(|[large, _]| refused.url.contains(large));
            let Some(clip) = loaded.clips.first() else { return Ok(Some(End::Failed(CANNOT_PLAY.into()))) };
            receiver.load(&loaded.source, clip, &loaded.base, status.time, loaded.playing)?;
            report(Report::Converted(loaded.number, clip.form != Form::File));
            continue;
        }
        if status.phase == Phase::Stopped {
            return Ok(Some(End::Stopped));
        }
        let now = (loaded.number, status);
        if reported.as_ref() != Some(&now) {
            report(Report::Status(now.0, now.1.clone()));
            reported = Some(now);
        }
    }
}
