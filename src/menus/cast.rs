//! Plays the current file on a TV, and the page that chooses one. The window is the remote control then, and so is a page for phones.
//!
//! mpv goes on without picture and sound, as the clock of the TV. That way everything in the window works as always, and `Follower` only has to keep both in step.

use std::{
    collections::HashMap,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, Global, SharedString, Task, Window, div, prelude::*,
    px,
};
use karfunkel_core::{
    cast::{
        Action, Cast, Device, End, Follower, Hdr, Here, Network, Order, Phase, Report, Search, Source, Status, Version,
    },
    mpv::Node,
    share::Media,
};
use serde_json::json;

use self::remote::{Board, Wish};
use super::{
    Menu, Page,
    share::{self, sharing},
};
use crate::{
    icons,
    language::{message, tr},
    player::{
        Player,
        state::{Entry, Hold, TrackKind},
    },
    remembered, settings,
    widgets::{action_row, link_row, note_row, toggle_row, value_row},
    window::toast,
};

mod remote;

/// How often the window and the TV are compared.
const STEP: Duration = Duration::from_millis(250);
/// After this long without a TV, the page says what may be the reason.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long the app waits for the TV to stop before it closes.
const GOODBYE: Duration = Duration::from_secs(2);
/// What changes in mpv while a TV plays, besides what the window shows.
const OPTIONS: &[&str] = &["options/ao", "options/watch-later-options"];

struct Current(Entity<Casting>);

impl Global for Current {}

/// The app's only connection to a TV, if there is one.
pub fn casting(cx: &App) -> &Entity<Casting> {
    &cx.global::<Current>().0
}

pub struct Casting {
    player: Player,
    session: Option<Session>,
    /// Is done when the last TV has stopped.
    ending: Option<Task<()>>,
    /// That TV, and what closes then.
    last: Option<(Device, mpsc::Receiver<()>)>,
}

struct Session {
    device: Device,
    name: SharedString,
    cast: Cast,
    /// What the TV says. `None` until it is connected.
    tv: Option<Status>,
    /// What the TV was told to play last, and which file that is. `None` while the next one is not ready yet.
    source: Option<(Source, Option<String>)>,
    /// Counts the sources, as reports about earlier ones mean nothing any more.
    number: u64,
    /// What the TV gets of it.
    version: Version,
    follower: Follower,
    has_played: bool,
    before: Before,
    /// The video track that is switched off here.
    hidden_track: Option<Node>,
    /// Whether mpv was told to play at the normal speed, but does not yet.
    slowing: bool,
    /// The playlist that the phones have got.
    listed: Option<Vec<Entry>>,
    board: Arc<Board>,
    _tasks: [Task<()>; 3],
}

/// What was set in mpv before.
struct Before {
    /// Those of `OPTIONS`. `None` until mpv has answered, and until then nothing has been changed.
    options: Option<HashMap<&'static str, Node>>,
    volume: f64,
    muted: bool,
    speed: f64,
    /// The number of the file that had this speed.
    video: u64,
}

impl Session {
    fn waits(&self) -> bool {
        self.tv.as_ref().is_none_or(|tv| matches!(tv.phase, Phase::Loading | Phase::Buffering))
    }

    /// For a video that the TV may get in HDR: that, and whether it can right now.
    fn hdr(&self) -> Option<(&Source, bool)> {
        let (source, _) = self.source.as_ref()?;
        Some((source, self.device.takes_hdr(source)?))
    }
}

impl Casting {
    /// Makes what `casting` returns.
    pub fn init(player: Player, cx: &mut App) {
        let casting = cx.new(|cx| {
            cx.observe(player.entity(), |this: &mut Self, _, cx| this.player_changed(cx)).detach();
            cx.observe(&sharing(cx).clone(), |this, _, cx| this.load(cx)).detach();
            cx.on_app_quit(|this: &mut Self, _| {
                // Else the TV would go on until it notices that nobody sends the file any more. GPUI itself waits too short a time for this.
                if let Some(session) = this.session.take() {
                    let (done, stopped) = mpsc::channel::<()>();
                    thread::spawn(move || {
                        drop(session.cast);
                        drop(done);
                    });
                    let _ = stopped.recv_timeout(GOODBYE);
                }
                let ending = this.ending.take();
                async move {
                    if let Some(ending) = ending {
                        ending.await;
                    }
                }
            })
            .detach();
            Self { player, session: None, ending: None, last: None }
        });
        cx.set_global(Current(casting));
    }

    /// The TV that plays, or is about to.
    pub fn name(&self) -> Option<&SharedString> {
        self.session.as_ref().map(|session| &session.name)
    }

    /// What the TV does, for the user.
    pub fn status(&self) -> Option<SharedString> {
        let session = self.session.as_ref()?;
        let text = if session.has_played { tr("Playing on {}") } else { tr("Connecting to {}…") };
        Some(text.with(&[&session.name]).into())
    }

    /// Whether the TV has to load something before it goes on.
    pub fn waiting(&self) -> bool {
        self.session.as_ref().is_some_and(|session| session.has_played && session.waits())
    }

    fn start(&mut self, device: Device, cx: &mut Context<Self>) {
        let state = self.player.state(cx);
        if self.session.is_some() || state.file().is_none() {
            return;
        }
        let name = device.name.clone().into();
        let before = Before {
            options: None,
            volume: state.volume,
            muted: state.muted,
            speed: state.speed,
            video: state.file_number,
        };
        if state.ended {
            self.player.seek(0., true);
        }
        let (paused, speed, path) = (state.paused, state.speed, state.path.clone().unwrap_or_default());
        let (sender, reports) = async_channel::unbounded();
        // Its last orders must not reach what comes now.
        let last = self.last.take().filter(|(last, _)| *last == device).map(|(_, done)| done);
        let cast = match Cast::start(Network::new(), device.clone(), last, move |report| drop(sender.try_send(report)))
        {
            Ok(cast) => cast,
            Err(error) => return log::error!("cast: {error:#}"),
        };
        let options = self.player.read(OPTIONS, cx);
        let following = cx.spawn(async move |this, cx| {
            let options = options.await;
            let mut open = this.update(cx, |this, cx| this.silence(options, cx)).is_ok();
            while open && let Ok(report) = reports.recv().await {
                open = this.update(cx, |this, cx| this.report(report, cx)).is_ok();
            }
        });
        let stepping = cx.spawn(async |this, cx| {
            loop {
                cx.background_executor().timer(STEP).await;
                if this.update(cx, |this, cx| this.step(cx)).is_err() {
                    break;
                }
            }
        });
        let (board, wishes) = Board::new();
        let listening = cx.spawn(async move |this, cx| {
            while let Ok(wish) = wishes.recv().await {
                if this.update(cx, |this, cx| this.grant(wish, cx)).is_err() {
                    break;
                }
            }
        });
        self.session = Some(Session {
            device,
            name,
            cast,
            tv: None,
            source: None,
            number: 0,
            version: Version::Original,
            follower: Follower::new(paused),
            has_played: false,
            before,
            hidden_track: None,
            slowing: false,
            listed: None,
            board: Arc::new(board),
            _tasks: [following, stepping, listening],
        });
        remembered::on_tv(Some((path, speed)));
        self.player.entity().update(cx, |state, cx| {
            state.on_tv = true;
            cx.notify();
        });
        self.player.hold(true, cx);
        sharing(cx).clone().update(cx, |sharing, cx| sharing.serve_tv(true, cx));
        cx.notify();
    }

    /// Leaves the sound to the TV.
    fn silence(&mut self, options: HashMap<&'static str, Node>, cx: &mut Context<Self>) {
        let Some(session) = &mut self.session else { return };
        self.player.set("ao", "null");
        // The picture is only off for now, and must not stay off the next time. The others can be there because of the user's `mpv.conf`.
        if let Some(remembered) = options.get("options/watch-later-options") {
            let of_tv = |name: &&Node| ["vid", "speed", "volume", "mute"].iter().any(|of| name.as_str() == Some(of));
            let others = remembered.items().iter().filter(|name| !of_tv(name)).cloned().collect();
            self.player.set("watch-later-options", Node::Array(others));
        }
        session.before.options = Some(options);
        self.player_changed(cx);
        self.load(cx);
    }

    fn report(&mut self, report: Report, cx: &mut Context<Self>) {
        let Some(session) = &mut self.session else { return };
        match report {
            Report::Connected(status) => {
                session.tv = Some(status);
                self.load(cx);
            }
            Report::Status(number, status) if number == session.number => {
                session.has_played |= matches!(status.phase, Phase::Playing | Phase::Paused);
                let changed = session.tv.as_ref().is_none_or(|tv| tv.phase != status.phase);
                session.tv = Some(status);
                if changed {
                    cx.notify();
                }
            }
            Report::Version(number, version) if number == session.number => {
                session.version = version;
                cx.notify();
            }
            Report::Status(..) | Report::Version(..) => {}
            Report::Ended(end) => {
                let name = &session.name;
                let text = match end {
                    End::Stopped => tr("{} has stopped playing").with(&[name]),
                    End::Gone => tr("{} does not answer any more").with(&[name]),
                    End::Failed(reason) => tr("Can't play on {}: {}").with(&[name, &message(&reason)]),
                };
                toast::show(text, cx);
                // If it has never played there, nothing has changed for whoever watches here.
                let plays_on = !session.has_played;
                self.end(plays_on, cx);
            }
        }
    }

    /// Goes back to the window, at the position of the TV.
    fn end(&mut self, plays_on: bool, cx: &mut Context<Self>) {
        let Some(session) = self.session.take() else { return };
        let state = self.player.state(cx);
        let same_file = session.source.as_ref().is_some_and(|(_, path)| *path == state.path);
        let there = session.tv.filter(|tv| {
            // While mpv waits, it is where the TV is going to be.
            same_file && state.hold == Hold::No && matches!(tv.phase, Phase::Playing | Phase::Paused)
        });
        if let Some(time) = there.map(|tv| tv.time_at(Instant::now()))
            && (time - self.player.time()).abs() > 0.3
        {
            self.player.seek(time, true);
        }
        let paused = state.paused || !plays_on;
        let track = session.hidden_track.filter(|_| same_file && state.track(TrackKind::Video).is_none());
        let mut before = session.before;
        if let Some(mut options) = before.options.take() {
            self.player.set("volume", before.volume);
            self.player.set("mute", before.muted);
            self.player.restore_speed(before.speed, before.video == state.file_number, cx);
            if let Some(track) = track {
                self.player.set("vid", track);
            }
            // The sound comes last, when it has its own volume again.
            for name in ["options/watch-later-options", "options/ao"] {
                if let Some(value) = options.remove(name) {
                    self.player.set(name, value);
                }
            }
        }
        self.player.set("pause", paused);
        remembered::on_tv(None);
        self.player.entity().update(cx, |state, cx| {
            (state.on_tv, state.hold, state.paused) = (false, Hold::No, paused);
            cx.notify();
        });
        let (done, last) = mpsc::channel();
        self.last = Some((session.device, last));
        self.ending = Some(cx.background_spawn(async move {
            drop(session.cast);
            drop(done);
        }));
        sharing(cx).clone().update(cx, |sharing, cx| sharing.serve_tv(false, cx));
        cx.notify();
    }

    fn player_changed(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &mut self.session else { return };
        let state = self.player.state(cx);
        // Between two files there is no path for a moment.
        if state.idle || (state.started && state.path.is_some() && state.file().is_none()) {
            if !state.idle {
                toast::show(tr("Only files on this computer can be shared."), cx);
            }
            return self.end(false, cx);
        }
        let is_silent = session.before.options.is_some();
        if state.speed == 1. {
            session.slowing = false;
        } else if is_silent && !session.slowing {
            if session.has_played {
                toast::show(tr("The TV can only play at the normal speed"), cx);
            }
            session.slowing = true;
            self.player.set("speed", 1.);
        }

        let state = self.player.state(cx);
        let next_file = session.source.as_ref().is_some_and(|(_, path)| !state.started || *path != state.path);
        if next_file {
            (session.source, session.hidden_track) = (None, None);
            if let Some(tv) = &mut session.tv {
                tv.phase = Phase::Loading;
            }
        }
        if session.source.is_some() {
            let video = state.track(TrackKind::Video).filter(|track| !track.still);
            let has_sound = state.track(TrackKind::Audio).is_some();
            // Without both, mpv would be at the end at once.
            match &session.hidden_track {
                None if has_sound && video.is_some() => {
                    // A number would look as if the user had chosen it.
                    let videos = state.tracks.iter().filter(|track| track.kind == TrackKind::Video && !track.still);
                    let only = videos.count() == 1;
                    session.hidden_track = video.map(|track| if only { "auto".into() } else { track.id.into() });
                    self.player.set("file-local-options/vid", "no");
                }
                Some(track) if !has_sound => {
                    self.player.set("vid", track.clone());
                    session.hidden_track = None;
                }
                _ => {}
            }
        }
        // The next file has to wait until the TV has it, and the button's work is done once `State` knows.
        if state.hold == Hold::Toggled || (session.source.is_none() && state.hold == Hold::No) {
            self.player.hold(true, cx);
        }
        if next_file {
            cx.notify();
        }

        let state = self.player.state(cx);
        if session.listed.as_ref() != Some(&state.playlist) {
            session.board.set_playlist(&state.playlist);
            session.listed = Some(state.playlist.clone());
        }
    }

    /// Gives the TV what plays now, once the server has it and unless the TV has it already.
    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &mut self.session else { return };
        let state = self.player.state(cx);
        let Some(tv) = session.tv.as_mut().filter(|_| state.started && session.before.options.is_some()) else {
            return;
        };
        let server = sharing(cx).read(cx);
        if let Some(reason) = server.failure().cloned() {
            toast::show(reason, cx);
            return self.end(true, cx);
        }
        let Some((share, _)) = server.ready(cx) else { return };
        let settings = settings::get(cx);
        let mut source = share.source(state.title.clone(), settings.share_quality);
        source.hdr = settings.tv_hdr.get(&session.device.name).copied().unwrap_or_else(|| session.device.hdr());
        let mut only_subtitles = false;
        if let Some((last, _)) = &session.source {
            // It may only be known better by now.
            source.title.clone_from(&last.title);
            if source == *last {
                return;
            }
            only_subtitles = tv.phase != Phase::Finished && source.is_same_but_subtitles(last);
        }
        let board = Arc::downgrade(&session.board);
        share.set_pages(move |request| remote::answer(&*board.upgrade()?, request));
        if !only_subtitles {
            session.number += 1;
            session.version = Version::Original;
            session.follower = Follower::new(state.paused);
            tv.phase = Phase::Loading;
        }
        let time = self.player.time();
        if only_subtitles
            && source.then.is_some()
            && session.source.as_ref().is_some_and(|(last, _)| last.then.is_none())
        {
            session.follower.starts_passage(time, Instant::now());
        }
        session.cast.load(session.number, source.clone(), time, !state.paused);
        session.source = Some((source, state.path.clone()));
        if !only_subtitles {
            self.player.hold(true, cx);
        }
        self.player_changed(cx);
        cx.notify();
    }

    /// Keeps the TV and mpv together, and the phones up to date.
    fn step(&mut self, cx: &mut Context<Self>) {
        // What mpv was told in the last step has arrived.
        self.player.entity().update(cx, |state, _| {
            state.hold = match state.hold {
                Hold::Held { .. } => Hold::Held { confirmed: true },
                Hold::Released => Hold::No,
                other => other,
            }
        });
        let Some(session) = &mut self.session else { return };
        // A video's own speed can arrive right after the last correction.
        if session.slowing {
            self.player.set("speed", 1.);
        }
        let mut again = false;
        if let (Some(tv), Some(_)) = (&session.tv, &session.source) {
            let state = self.player.state(cx);
            let here = Here {
                time: self.player.time(),
                length: state.length(),
                paused: state.paused,
                still: state.paused || state.ended || state.hold != Hold::No,
                ended: state.ended,
                // TVs know no more than this.
                volume: state.volume.min(100.),
                muted: state.muted,
            };
            let is_new_passage = matches!(&session.source, Some((source, _)) if source.then.is_none())
                && sharing(cx).read(cx).has_passage(cx);
            for action in session.follower.step(here, tv, Instant::now()) {
                match action {
                    // `load` takes the TV to a passage, together with its subtitles.
                    Action::Tv(Order::Seek(_)) if is_new_passage => {}
                    Action::Tv(order) => session.cast.order(order),
                    Action::Here(Order::Play) => self.player.set_paused(false, cx),
                    Action::Here(Order::Pause) => self.player.set_paused(true, cx),
                    Action::Here(Order::Seek(time)) => self.player.seek(time, true),
                    Action::Here(Order::Volume(volume)) => self.player.set("volume", volume),
                    Action::Here(Order::Mute(muted)) => self.player.set("mute", muted),
                    Action::Hold(held) => self.player.hold(held, cx),
                    Action::Finish => self.player.command(&["seek", "100", "absolute-percent+exact"]),
                    Action::Again => again = true,
                }
            }
        }
        if again {
            session.source = None;
        }
        if session.source.is_none() {
            self.load(cx);
        }
        self.tell_phones(cx);
    }

    fn tell_phones(&self, cx: &App) {
        let Some(session) = &self.session else { return };
        let state = self.player.state(cx);
        let media = share::media(state);
        let wanted = settings::get(cx).share_quality;
        let sizes = |media: &Media| {
            let qualities = media.qualities(true).into_iter();
            qualities.map(|quality| (quality, media.size(quality))).collect::<Vec<_>>()
        };
        let mut described = remote::describe(
            state,
            self.player.time(),
            &session.name,
            session.waits(),
            &media.as_ref().map(sizes).unwrap_or_default(),
            media.as_ref().and_then(|media| media.quality(wanted, true)),
        );
        described["original"] = (session.version == Version::StillConverted).into();
        if let Some((source, possible)) = session.hdr() {
            let refused = possible && session.version == Version::Converted;
            described["hdr"] = json!({ "possible": possible, "refused": refused, "chosen": source.hdr });
        }
        session.board.set_state(described);
    }

    /// Has the TV start anew with what it can have now, for when it still gets the converted version for no reason but to go on without a break.
    fn load_original(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.session {
            session.source = None;
        }
        self.load(cx);
    }

    /// Remembers what this TV is to get of videos in HDR.
    fn choose_hdr(&mut self, hdr: Hdr, cx: &mut Context<Self>) {
        let Some(session) = &self.session else { return };
        let tv = session.device.name.clone();
        settings::update(cx, |settings| {
            settings.tv_hdr.insert(tv, hdr);
        });
        self.load(cx);
    }

    /// Does what somebody wants who has the page on a phone.
    fn grant(&mut self, wish: Wish, cx: &mut Context<Self>) {
        let player = &self.player;
        match wish {
            Wish::Paused(paused) => {
                let state = player.state(cx);
                if paused != (state.paused || state.ended) {
                    player.toggle_pause(cx);
                }
            }
            Wish::Time(time) => player.seek(time.clamp(0., 1e6), true),
            Wish::Jump(seconds) => player.command(&["seek", &format!("{seconds:.3}"), "relative+exact"]),
            Wish::Volume(volume) => {
                player.set("volume", volume.clamp(0., 100.));
                player.set("mute", false);
            }
            Wish::Muted(muted) => player.set("mute", muted),
            Wish::Next => player.command(&["playlist-next"]),
            Wish::Previous => player.command(&["playlist-prev"]),
            Wish::Entry(index) => player.set("playlist-pos", index),
            Wish::Audio(track) => player.set("aid", track),
            Wish::Subtitles(track) => {
                player.set("sid", track.map_or(Node::from("no"), Node::from));
                player.set("sub-visibility", true);
            }
            Wish::Replay => player.replay(cx),
            Wish::Quality(quality) => share::choose_quality(quality, cx),
            Wish::Hdr(hdr) => self.choose_hdr(hdr, cx),
            Wish::Original => self.load_original(cx),
            Wish::Stop => self.end(false, cx),
        }
    }
}

/// Looks for TVs while the page is open.
struct Finder {
    _search: Search,
    devices: Vec<Device>,
    /// Whether it has been looking for long enough to find something.
    patient: bool,
}

impl Finder {
    fn new(cx: &mut Context<Self>) -> Self {
        let (sender, found) = async_channel::unbounded();
        let search = Search::start(Network::new(), move |devices| drop(sender.try_send(devices)));
        cx.spawn(async move |this, cx| {
            while let Ok(devices) = found.recv().await {
                let changed = this.update(cx, |this: &mut Self, cx| {
                    this.devices = devices;
                    cx.notify();
                });
                if changed.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            let _ = this.update(cx, |this, cx| {
                this.patient = true;
                cx.notify();
            });
        })
        .detach();
        Self { _search: search, devices: Vec::new(), patient: false }
    }
}

/// The row on the page for sharing.
pub fn menu_row(cx: &mut Context<Menu>) -> AnyElement {
    link_row(
        icons::TV,
        tr("Play on a TV"),
        tr("Plays the video on a Chromecast or on a TV that knows DLNA. This window is the remote control then."),
        casting(cx).read(cx).name().cloned().unwrap_or_default(),
        cx.listener(|menu, _, _, cx| {
            let finder = cx.new(Finder::new);
            menu.push(move |menu, _, cx| page(&finder, menu, cx), cx);
        }),
    )
    .into_any_element()
}

fn page(finder: &Entity<Finder>, menu: &Menu, cx: &mut Context<Menu>) -> Page {
    let page = Page::new(tr("Play on a TV"));
    let Some(status) = casting(cx).read(cx).status() else {
        let is_video = share::media(menu.player.state(cx)).is_some_and(|media| media.width > 0);
        let found = finder.read(cx);
        let mut devices = found.devices.iter().filter(|device| !(is_video && device.is_speaker)).peekable();
        let note = match (devices.peek().is_none(), found.patient) {
            (true, true) => Some(tr("No TV found. It has to be switched on and in the same network as this computer.")),
            (_, false) => Some(tr("Looking for TVs…")),
            (false, true) => None,
        };
        let devices = devices.map(|device| {
            let chosen = device.clone();
            action_row(icons::TV, device.name.clone(), move |_, _, cx| {
                casting(cx).clone().update(cx, |casting, cx| casting.start(chosen.clone(), cx));
            })
        });
        return page.rows(devices).rows(note.map(note_row));
    };
    let media = share::media(menu.player.state(cx));
    page.row(note_row(status))
        .row(value_row(
            icons::STOP,
            tr("Stop"),
            tr("Ends it on the TV. The video goes on in this window."),
            "",
            |_, _, cx| casting(cx).clone().update(cx, |casting, cx| casting.end(true, cx)),
        ))
        .row(link_row(
            icons::PHONE,
            tr("Phone remote"),
            tr("Shows an address where a phone gets buttons for the TV."),
            "",
            cx.listener(|menu, _, _, cx| menu.push(remote_page, cx)),
        ))
        .rows(media.and_then(|media| share::quality_row(&media, cx)))
        .rows(hdr_rows(cx))
        .rows(original_row(cx))
}

/// The way back to the untouched file after subtitles.
fn original_row(cx: &App) -> Option<AnyElement> {
    let session = casting(cx).read(cx).session.as_ref()?;
    (session.version == Version::StillConverted).then(|| {
        let row = value_row(
            icons::REPLAY,
            tr("Back to the original video"),
            tr(
                "The TV still gets the converted video from when it had subtitles, so that they can come and go without a break. This starts it again with the original, in full quality and HDR.",
            ),
            "",
            |_, _, cx| casting(cx).clone().update(cx, |casting, cx| casting.load_original(cx)),
        );
        row.into_any_element()
    })
}

/// What the TV gets of a video in HDR.
fn hdr_rows(cx: &App) -> Vec<AnyElement> {
    let Some(session) = &casting(cx).read(cx).session else { return Vec::new() };
    let Some((source, possible)) = session.hdr() else { return Vec::new() };
    let row = |glyph, label, tip, enabled: bool, part: fn(&mut Hdr) -> &mut bool| {
        let mut changed = source.hdr;
        let on = *part(&mut changed);
        *part(&mut changed) = !on;
        let change = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            if enabled {
                casting(cx).clone().update(cx, |casting, cx| casting.choose_hdr(changed, cx));
            }
        };
        let row = toggle_row(glyph, label, tip, on, change, cx);
        let is_part = glyph.is_empty();
        div().when(is_part, |row| row.pl(px(14.))).when(!enabled, |row| row.opacity(0.4)).child(row).into_any_element()
    };
    let parts = possible && source.hdr.on;
    let mut rows = vec![
        row(
            icons::HDR,
            tr("HDR"),
            tr(
                "Sends videos in HDR as they are. Without it, this computer converts them to normal colours while they play. Each TV remembers its own choice.",
            ),
            possible,
            |hdr| &mut hdr.on,
        ),
        row(
            "",
            tr("HDR10+"),
            tr(
                "Adjusts the brightness to each scene, on TVs that know HDR10+. Turn it off if the picture looks grey. The TV shows the video in HDR10 then.",
            ),
            parts,
            |hdr| &mut hdr.hdr10_plus,
        ),
        row(
            "",
            tr("Dolby Vision"),
            tr(
                "Adjusts the picture to each scene, on TVs that know Dolby Vision. Turn it off if the picture looks grey. Videos that have nothing but Dolby Vision keep it.",
            ),
            parts,
            |hdr| &mut hdr.dolby_vision,
        ),
    ];
    let note = match (possible, source.hdr.on && session.version == Version::Converted) {
        (false, _) => {
            Some(tr("No HDR right now: with this quality, sound track or subtitles, the TV gets a converted video."))
        }
        (true, true) => Some(tr("The TV can't play the original file and gets a converted video without HDR.")),
        (true, false) => None,
    };
    rows.extend(note.map(|note| note_row(note).into_any_element()));
    rows
}

fn remote_page(_: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let page = Page::new(tr("Phone remote"));
    if casting(cx).read(cx).name().is_none() {
        return page.row(note_row(tr("Nothing plays on a TV any more.")));
    }
    let urls: Vec<_> = sharing(cx).read(cx).urls().iter().map(|url| format!("{url}remote")).collect();
    share::address_rows(page, &urls, None, cx)
        .row(note_row(tr("Anyone on your network can use this remote while the TV plays.")))
}
