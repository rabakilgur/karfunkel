//! Shares the current file on the network, and the page that switches it on.

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, FontWeight, Global, Role, SharedString, Task,
    Window, div, prelude::*, px,
};
use karfunkel_core::share::{self, Media, Offer, Share, Subtitle, is_local};

use super::{Menu, Page, cast};
use crate::{
    icons,
    language::{Text, message, tr},
    player::{
        Player,
        state::{State, TrackKind},
    },
    settings, theme,
    widgets::{action_row, choice_row, explained, icon, link_row, note_row, qr_code, separator, toggle_row},
    window::toast,
};

/// mpv describes a new file bit by bit. Each version shared would interrupt whoever is watching.
const SETTLE: Duration = Duration::from_millis(300);
const COPIED_FOR: Duration = Duration::from_secs(2);

struct Current(Entity<Sharing>);

impl Global for Current {}

/// The app's only server, running or not.
pub fn sharing(cx: &App) -> &Entity<Sharing> {
    &cx.global::<Current>().0
}

pub struct Sharing {
    player: Player,
    /// The one tried last.
    port: u16,
    status: Status,
    /// What is shared or about to be.
    media: Option<Media>,
    offer: Offer,
    /// Whether the user shares the file with everybody.
    open: bool,
    /// Whether a TV needs the server.
    for_tv: bool,
    /// Whether viewers have to start anew, because it is another file.
    interrupts: bool,
    settling: Option<Task<()>>,
    starting: Option<Task<()>>,
    /// The port is free again when this is done.
    stopping: Option<Task<()>>,
    copied: Option<Task<()>>,
}

enum Status {
    Off,
    Starting,
    On { share: Arc<Share>, urls: Vec<String> },
    Failed(SharedString),
}

/// What the server needs to know about the current file, or `None` if it isn't one.
pub fn media(state: &State) -> Option<Media> {
    let text = |name| state.value(name).as_str().map(str::to_owned);
    let codec = |kind| state.own_track(kind).and_then(|track| track.codec.clone());
    // A cover is no video to choose a quality for.
    let video = state.own_track(TrackKind::Video).filter(|track| !track.still);
    let (width, height) = video.and_then(|track| track.size).unwrap_or_default();
    Some(Media {
        path: state.file()?.to_owned(),
        duration: state.length().unwrap_or(0.),
        container: text("file-format").unwrap_or_default(),
        video_codec: codec(TrackKind::Video),
        audio_codec: codec(TrackKind::Audio),
        // With hardware decoding, the first one only says on which kind of surface the picture is.
        pixel_format: text("video-params/hw-pixelformat")
            .or_else(|| text("video-params/pixelformat"))
            .unwrap_or_default(),
        transfer: text("video-params/gamma").unwrap_or_default(),
        audio_stream: state.track(TrackKind::Audio).filter(|track| !track.external).and_then(|track| track.stream),
        width,
        height,
    })
}

/// What viewers of the current file can choose from. `passage` is what the player says.
fn offer(state: &State, quality: Option<u32>, passage: Option<(i64, f64, Option<i64>)>) -> Offer {
    let mut offer = Offer { quality, ..Offer::default() };
    let mut ids = Vec::new();
    for track in state.tracks.iter().filter(|track| track.kind == TrackKind::Subtitles) {
        let file = track.file.as_ref().map(PathBuf::from).filter(|file| file.is_absolute());
        let (Some(codec), Some(stream)) = (&track.codec, track.stream) else { continue };
        if track.external && file.is_none() {
            continue;
        }
        if track.selected && offer.subtitle.is_none() {
            offer.subtitle = Some(offer.subtitles.len());
        }
        ids.push(track.id);
        offer.subtitles.push(Subtitle {
            file: file.filter(|_| track.external),
            stream,
            codec: codec.clone(),
            title: track.title.clone(),
            language: track.language.clone(),
        });
    }
    let position = |wanted: i64| ids.iter().position(|id| *id == wanted);
    // The player may not have changed to the subtitles of the passage yet.
    let passage = passage.filter(|(track, ..)| offer.subtitle.is_some() && offer.subtitle == position(*track));
    offer.then = passage.map(|(_, until, shown)| (until, shown.and_then(position)));
    offer
}

/// Whether everybody can go on watching. A more exact duration, another decoder or a video that is switched off here are no reason to interrupt them.
fn same(before: &Media, now: &Media) -> bool {
    let picture = now.pixel_format.is_empty()
        || (before.transfer == now.transfer && before.plays_in_browsers() == now.plays_in_browsers());
    let rest =
        |media: &Media| Media { duration: 0., pixel_format: String::new(), transfer: String::new(), ..media.clone() };
    picture && (before.duration > 0.) == (now.duration > 0.) && rest(before) == rest(now)
}

/// A TV is told the port, so any other will do for it.
fn listen_for_tv(media: &Media, offer: &Offer, port: u16) -> anyhow::Result<Share> {
    let listen = |port| listen(media.clone(), offer.clone(), port);
    listen(port).or_else(|_| listen(other_port(port))).or_else(|_| listen(0))
}

fn listen(media: Media, offer: Offer, port: u16) -> anyhow::Result<Share> {
    if is_local() {
        return Share::start_at(media, offer, SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    }
    Share::start(media, offer, port)
}

/// The port to share on.
fn wanted_port(cx: &App) -> u16 {
    settings::get(cx).port
}

fn other_port(port: u16) -> u16 {
    if port == 8080 { 8000 } else { 8080 }
}

impl Sharing {
    /// Makes the server that `sharing` returns.
    pub fn init(player: Player, cx: &mut App) -> Entity<Self> {
        let sharing = cx.new(|cx| {
            cx.observe(player.entity(), |this: &mut Self, _, cx| this.player_changed(cx)).detach();
            // Waits until ffmpeg has ended and the temporary files are gone.
            cx.on_app_quit(|this: &mut Self, _| {
                this.status = Status::Off;
                let stopping = this.stopping.take();
                async move {
                    if let Some(stopping) = stopping {
                        stopping.await;
                    }
                }
            })
            .detach();
            Self {
                player,
                port: 0,
                status: Status::Off,
                media: None,
                offer: Offer::default(),
                open: false,
                for_tv: false,
                interrupts: false,
                settling: None,
                starting: None,
                stopping: None,
                copied: None,
            }
        });
        cx.set_global(Current(sharing.clone()));
        sharing
    }

    /// Whether the server runs, for whomever.
    pub fn on(&self) -> bool {
        matches!(self.status, Status::Starting | Status::On { .. })
    }

    /// The server and its addresses once it has the current file.
    pub fn ready(&self, cx: &App) -> Option<(&Arc<Share>, &[String])> {
        let current = self.media.as_ref().map(|media| &*media.path) == self.player.state(cx).file();
        match &self.status {
            Status::On { share, urls } if current && self.settling.is_none() => Some((share, urls)),
            _ => None,
        }
    }

    /// Whether a passage is played again with subtitles.
    pub fn has_passage(&self, cx: &App) -> bool {
        offer(self.player.state(cx), None, self.player.passage()).then.is_some()
    }

    /// The server's addresses, the most likely one first.
    pub fn urls(&self) -> &[String] {
        if let Status::On { urls, .. } = &self.status { urls } else { &[] }
    }

    /// Why there is no server, if it could not start.
    pub fn failure(&self) -> Option<&SharedString> {
        if let Status::Failed(reason) = &self.status { Some(reason) } else { None }
    }

    /// Starts the server for a TV, or ends it unless the user shares the file as well.
    pub fn serve_tv(&mut self, on: bool, cx: &mut Context<Self>) {
        self.for_tv = on;
        self.run(wanted_port(cx), cx);
    }

    /// Shares the file with everybody, or ends that.
    fn set_open(&mut self, open: bool, port: u16, cx: &mut Context<Self>) {
        self.open = open;
        self.run(port, cx);
    }

    /// Starts or ends the server if necessary.
    fn run(&mut self, port: u16, cx: &mut Context<Self>) {
        match &self.status {
            _ if !self.open && !self.for_tv => self.stop(cx),
            Status::On { share, .. } => share.show_page(self.open),
            Status::Starting => {}
            Status::Off | Status::Failed(_) => self.start(port, cx),
        }
        cx.notify();
    }

    fn start(&mut self, port: u16, cx: &mut Context<Self>) {
        let Some(media) = media(self.player.state(cx)) else { return };
        self.port = port;
        self.media = Some(media.clone());
        self.interrupts = false;
        self.offer = offer(self.player.state(cx), settings::get(cx).share_quality, self.player.passage());
        let offer = self.offer.clone();
        let for_tv = self.for_tv && !self.open;
        self.status = Status::Starting;
        let stopping = self.stopping.take();
        self.starting = Some(cx.spawn(async move |this, cx| {
            if let Some(stopping) = stopping {
                stopping.await;
            }
            let started = cx
                .background_spawn(async move {
                    let share = if for_tv { listen_for_tv(&media, &offer, port) } else { listen(media, offer, port) }?;
                    let urls = share.urls();
                    anyhow::Ok((Arc::new(share), urls))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.status = match started {
                    Ok((share, urls)) => {
                        share.show_page(this.open);
                        Status::On { share, urls }
                    }
                    Err(error) => {
                        log::warn!("sharing: {error:#}");
                        Status::Failed(message(&format!("{error:#}")).into())
                    }
                };
                // Whoever wanted it may have changed their mind.
                if !this.open && !this.for_tv {
                    this.stop(cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        // Starting takes a moment at most, and there is nothing to stop before.
        if matches!(self.status, Status::Starting) {
            return;
        }
        (self.settling, self.media) = (None, None);
        if let Status::On { share, .. } = std::mem::replace(&mut self.status, Status::Off) {
            self.stopping = Some(cx.background_spawn(async move { drop(share) }));
        }
        cx.notify();
    }

    /// Before the page opens. The computer may be on another network by now, and an old failure means nothing any more.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if matches!(self.status, Status::Failed(_)) {
            self.status = Status::Off;
        }
        let Status::On { share, .. } = &self.status else { return };
        let share = share.clone();
        let found = cx.background_spawn(async move { share.urls() });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                if let Status::On { urls, .. } = &mut this.status
                    && *urls != found
                {
                    *urls = found;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Shares what plays now instead of the last file.
    fn player_changed(&mut self, cx: &mut Context<Self>) {
        if !self.on() {
            return;
        }
        let state = self.player.state(cx);
        // The next file is still being opened.
        if !state.idle && (state.path.is_none() || !state.started) {
            return;
        }
        let mut media = media(state);
        // While a TV plays, the picture is off here, and mpv does not describe it.
        if let (Some(before), Some(now)) = (&self.media, &mut media)
            && now.pixel_format.is_empty()
            && before.path == now.path
        {
            (now.pixel_format, now.transfer) = (before.pixel_format.clone(), before.transfer.clone());
        }
        let offer = offer(state, settings::get(cx).share_quality, self.player.passage());
        let same_offer = self.offer == offer;
        self.offer = offer;
        let unchanged = match (&self.media, &media) {
            (Some(before), Some(now)) => same(before, now),
            (before, now) => before.is_none() && now.is_none(),
        };
        if !unchanged {
            self.media = media;
            self.interrupts = true;
        }
        if !unchanged || !same_offer {
            self.settle(cx);
        }
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        self.settling = Some(cx.spawn(async |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let _ = this.update(cx, |this, cx| this.settled(cx));
        }));
    }

    fn settled(&mut self, cx: &mut Context<Self>) {
        let share = match &self.status {
            Status::On { share, .. } => share.clone(),
            // It has started with an older description.
            Status::Starting => return self.settle(cx),
            Status::Off | Status::Failed(_) => return,
        };
        if let Some(media) = self.media.clone() {
            let offer = self.offer.clone();
            if !self.interrupts {
                share.set_offer(offer);
                self.settling = None;
                return cx.notify();
            }
            // Ends the live conversion of the last file, which takes a moment.
            let replaced = cx.background_spawn(async move { share.set_media(media, offer) });
            self.settling = Some(cx.spawn(async move |this, cx| {
                replaced.await;
                let _ = this.update(cx, |this, cx| {
                    (this.interrupts, this.settling) = (false, None);
                    cx.notify();
                });
            }));
            return;
        }
        if !self.player.state(cx).idle {
            toast::show(tr("Sharing has stopped. Only files on this computer can be shared."), cx);
        }
        drop(share);
        (self.open, self.for_tv) = (false, false);
        self.stop(cx);
    }

    fn copy(&mut self, url: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(url));
        self.copied = Some(cx.spawn(async |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

/// The row in the gear menu.
pub fn menu_row(cx: &mut Context<Menu>) -> AnyElement {
    let value = match cast::casting(cx).read(cx).name() {
        Some(name) => name.clone(),
        None if sharing(cx).read(cx).open => tr("On").into(),
        None => tr("Off").into(),
    };
    link_row(
        icons::SHARE,
        tr("Share on the network"),
        tr("Lets phones, TVs and other computers in your network watch this file in their browser."),
        value,
        cx.listener(|menu, _, _, cx| {
            sharing(cx).clone().update(cx, Sharing::refresh);
            menu.push(page, cx);
        }),
    )
    .into_any_element()
}

fn page(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let page = Page::new(tr("Share on the network"));
    let sharing = sharing(cx).clone();
    let Some(media) = media(menu.player.state(cx)) else {
        return page.row(note_row(tr("Only files on this computer can be shared.")));
    };
    let this = sharing.read(cx);
    let on = this.open && this.on();
    let toggle = {
        let sharing = sharing.clone();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            let port = wanted_port(cx);
            sharing.update(cx, |this, cx| this.set_open(!on, port, cx));
        }
    };
    let page = page
        .row(toggle_row(
            icons::SHARE,
            tr("Share this file"),
            tr("Switches the address on or off under which other devices find the file. Sharing ends when Karfunkel closes."),
            on,
            toggle,
            cx,
        ))
        .row(note_row(tr("Anyone on your network can watch this file while sharing is on.")));
    let page = match &this.status {
        Status::Off | Status::Starting => page,
        Status::On { .. } if !on => page,
        Status::Failed(message) => {
            let other = other_port(this.port);
            page.row(problem(message.clone())).row(action_row(
                icons::REPLAY,
                tr("Use port {} instead").with(&[&other]),
                move |_, _, cx| {
                    settings::update(cx, |settings| settings.port = other);
                    sharing.update(cx, |this, cx| this.set_open(true, other, cx));
                },
            ))
        }
        Status::On { urls, .. } => address_rows(page, urls, hint(&media), cx),
    };
    page.rows(quality_row(&media, cx)).row(separator()).row(cast::menu_row(cx))
}

/// An address for other devices, as a code and in words.
pub fn address_rows(page: Page, urls: &[String], hint: Option<Text>, cx: &App) -> Page {
    let Some((first, others)) = urls.split_first() else {
        return page.row(problem(tr("This computer is not connected to a network.")));
    };
    let (sharing, url) = (sharing(cx).clone(), first.clone());
    let copied = sharing.read(cx).copied.is_some();
    let (glyph, label) = if copied { (icons::CHECK, tr("Copied")) } else { (icons::COPY, tr("Copy address")) };
    let code = qr_code(first, px(5.)).map(|code| {
        let tip = tr("Point a phone's camera at this to open the address there.");
        let code = explained(code.id("qr-code"), tip).role(Role::Image).aria_label(tr("QR code of the address"));
        div().flex_none().py(px(6.)).flex().justify_center().child(code)
    });
    page.rows(code)
        .row(
            div()
                .flex_none()
                .px(px(14.))
                .py(px(6.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(17.))
                        .line_height(px(24.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .whitespace_nowrap()
                        .child(shown(first)),
                )
                .children(others.iter().map(|url| small(tr("or {}").with(&[&shown(url)]))))
                .children(hint.map(small)),
        )
        .row(action_row(glyph, label, move |_, _, cx| {
            sharing.update(cx, |this, cx| this.copy(url.clone(), cx));
        }))
}

/// Leads to the qualities if the video has more than one.
pub fn quality_row(media: &Media, cx: &Context<Menu>) -> Option<AnyElement> {
    let for_tv = sharing(cx).read(cx).for_tv;
    let current = media.quality(settings::get(cx).share_quality, for_tv);
    (media.qualities(for_tv).len() > 1).then(|| {
        link_row(
            icons::PICTURE,
            tr("Quality"),
            tr("What everyone gets who opens the address. A lower quality plays without pauses on weak Wi-Fi. Each viewer can choose another one."),
            quality_name(current),
            cx.listener(|menu, _, _, cx| menu.push(qualities, cx)),
        )
        .into_any_element()
    })
}

fn qualities(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let page = Page::new(tr("Quality"));
    let Some(media) = media(menu.player.state(cx)) else { return page };
    let for_tv = sharing(cx).read(cx).for_tv;
    let current = media.quality(settings::get(cx).share_quality, for_tv);
    page.rows(media.qualities(for_tv).into_iter().map(|quality| {
        let on_click = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| choose_quality(quality, cx);
        choice_row(quality_name(quality), media.size(quality), quality == current, on_click)
    }))
}

/// Changes what viewers get at first, and a TV at once.
pub fn choose_quality(quality: Option<u32>, cx: &mut App) {
    settings::update(cx, |settings| settings.share_quality = quality.or(Some(share::SOURCE)));
    sharing(cx).clone().update(cx, Sharing::player_changed);
}

fn quality_name(quality: Option<u32>) -> SharedString {
    match quality {
        None => tr("Source resolution").into(),
        Some(2160..) => "4K".into(),
        Some(1440..) => "QHD".into(),
        Some(1080..) => "Full HD".into(),
        Some(720..) => "HD".into(),
        Some(480..) => "SD".into(),
        Some(_) => tr("Low").into(),
    }
}

/// Browsers add the slash at the end themselves.
fn shown(url: &str) -> SharedString {
    url.trim_end_matches('/').to_owned().into()
}

fn small(text: impl Into<SharedString>) -> impl IntoElement {
    div().text_size(px(12.)).line_height(px(18.)).text_color(theme::muted()).child(text.into())
}

/// What to know about how browsers play it.
fn hint(media: &Media) -> Option<Text> {
    match (media.plays_in_browsers(), media.duration > 0.) {
        (true, _) => None,
        (false, true) => Some(tr("Converted live for browsers")),
        // The live version needs to know where it ends.
        (false, false) => Some(tr("Browsers can't play this file, but players such as VLC can")),
    }
}

fn problem(text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(14.))
        .py(px(8.))
        .flex()
        .gap(px(10.))
        .child(icon(icons::WARNING, 16.).mt(px(2.)))
        .child(div().flex_1().min_w_0().child(text.into()))
}

#[cfg(test)]
mod tests {
    use karfunkel_core::mpv::Node;

    use super::*;

    fn map(entries: &[(&str, Node)]) -> Node {
        Node::Map(entries.iter().map(|(key, value)| ((*key).to_owned(), value.clone())).collect())
    }

    fn playing(path: &str) -> State {
        let track = |kind: &str, codec: &str, stream: i64| {
            map(&[
                ("type", kind.into()),
                ("id", 1_i64.into()),
                ("selected", true.into()),
                ("codec", codec.into()),
                ("ff-index", stream.into()),
            ])
        };
        let mut state = State::default();
        for (name, value) in [
            ("idle-active", Node::Flag(false)),
            ("path", path.into()),
            ("duration", 12.5.into()),
            ("file-format", "mkv".into()),
            ("track-list", Node::Array(vec![track("video", "hevc", 0), track("audio", "ac3", 2)])),
            ("video-params/pixelformat", "d3d11".into()),
            ("video-params/hw-pixelformat", "p010".into()),
            ("video-params/gamma", "pq".into()),
        ] {
            state.apply(name, value);
        }
        state
    }

    #[test]
    fn media_is_what_mpv_says() {
        let mut state = playing(r"C:\Größe [1] #%20.mkv");
        let expected = Media {
            path: r"C:\Größe [1] #%20.mkv".into(),
            duration: 12.5,
            container: "mkv".into(),
            video_codec: Some("hevc".into()),
            audio_codec: Some("ac3".into()),
            pixel_format: "p010".into(),
            transfer: "pq".into(),
            audio_stream: Some(2),
            width: 0,
            height: 0,
        };
        assert_eq!(media(&state), Some(expected));
        // Without hardware decoding.
        state.apply("video-params/hw-pixelformat", Node::None);
        state.apply("video-params/pixelformat", "yuv420p10".into());
        assert_eq!(media(&state).unwrap().pixel_format, "yuv420p10");
        assert_eq!(media(&playing("https://example.org/a.mkv")), None);
    }

    #[test]
    fn silent_and_added_sound() {
        let audio = |codec: &str, stream: i64, selected: bool, external: bool| {
            map(&[
                ("type", "audio".into()),
                ("id", stream.into()),
                ("selected", selected.into()),
                ("external", external.into()),
                ("codec", codec.into()),
                ("ff-index", stream.into()),
            ])
        };
        let mut state = playing(r"C:\a.mp4");
        // Switched off, it still is in the file.
        state.apply("track-list", Node::Array(vec![audio("ac3", 1, false, false)]));
        let silent = media(&state).unwrap();
        assert_eq!((silent.audio_codec.as_deref(), silent.audio_stream), (Some("ac3"), None));
        // The number counts within another file.
        state.apply("track-list", Node::Array(vec![audio("ac3", 1, false, false), audio("aac", 0, true, true)]));
        let added = media(&state).unwrap();
        assert_eq!((added.audio_codec.as_deref(), added.audio_stream), (Some("ac3"), None));
    }

    #[test]
    fn viewers_get_the_subtitles_there_are() {
        let track = |id: i64, codec: &str, file: Option<&str>| {
            let mut entries = vec![
                ("type", "sub".into()),
                ("id", id.into()),
                ("selected", (id >= 3).into()),
                ("codec", codec.into()),
                ("ff-index", (id + 1).into()),
                ("lang", "de".into()),
            ];
            if let Some(file) = file {
                entries.extend([("external", true.into()), ("external-filename", file.into())]);
            }
            map(&entries)
        };
        let mut state = playing(r"C:\a.mkv");
        let tracks = vec![
            track(1, "subrip", None),
            track(2, "subrip", Some("https://example.org/a.srt")),
            track(3, "ass", Some(r"C:\a.ass")),
            // Another one can be on at the same time.
            track(4, "hdmv_pgs_subtitle", None),
        ];
        state.apply("track-list", Node::Array(tracks));
        let make = |passage| super::offer(&state, Some(720), passage);
        let offer = make(None);
        let found: Vec<_> = offer.subtitles.iter().map(|subtitle| (subtitle.stream, subtitle.file.clone())).collect();
        assert_eq!(found, [(2, None), (4, Some(r"C:\a.ass".into())), (5, None)]);
        assert_eq!((offer.subtitle, offer.quality, offer.then), (Some(1), Some(720), None));
        // A passage counts once its subtitles are on.
        assert_eq!(make(Some((3, 20., Some(1)))).then, Some((20., Some(0))));
        assert_eq!(make(Some((3, 20., None))).then, Some((20., None)));
        assert_eq!(make(Some((1, 20., None))).then, None);
    }

    #[test]
    fn only_real_changes_interrupt_viewers() {
        let before = Media {
            path: "a.mp4".into(),
            duration: 12.5,
            container: "mov,mp4".into(),
            video_codec: Some("h264".into()),
            pixel_format: "nv12".into(),
            transfer: "bt.1886".into(),
            ..Media::default()
        };
        let unchanged = [
            Media { duration: 12.8, ..before.clone() },
            Media { pixel_format: "yuv420p".into(), ..before.clone() },
            Media { pixel_format: String::new(), transfer: String::new(), ..before.clone() },
        ];
        for now in unchanged {
            assert!(same(&before, &now), "{now:?}");
        }
        let changed = [
            Media { path: "b.mp4".into(), ..before.clone() },
            Media { duration: 0., ..before.clone() },
            Media { audio_stream: Some(2), ..before.clone() },
            Media { pixel_format: "yuv420p10".into(), ..before.clone() },
            Media { transfer: "pq".into(), ..before.clone() },
        ];
        for now in changed {
            assert!(!same(&before, &now), "{now:?}");
        }
    }

    #[test]
    fn says_what_browsers_do_with_the_file() {
        let media = |container: &str, duration| Media {
            path: "a.mp4".into(),
            container: container.into(),
            video_codec: Some("h264".into()),
            pixel_format: "nv12".into(),
            duration,
            ..Media::default()
        };
        assert_eq!(hint(&media("mov,mp4", 0.)), None);
        assert_eq!(hint(&media("mpegts", 5.)), Some(tr("Converted live for browsers")));
        assert!(hint(&media("mpegts", 0.)).unwrap().get().contains("VLC"));
    }

    #[test]
    fn there_is_always_another_port() {
        assert_eq!(other_port(80), 8080);
        assert_eq!(other_port(8080), 8000);
        assert_eq!(other_port(8000), 8080);
    }
}
