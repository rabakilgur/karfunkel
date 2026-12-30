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
use karfunkel_core::share::{Media, Offer, Share, Subtitle};

use super::{Menu, Page};
use crate::{
    icons,
    language::{Text, message, tr},
    player::{
        Player,
        state::{State, TrackKind},
    },
    settings, theme,
    widgets::{action_row, choice_row, explained, icon, link_row, note_row, qr_code, toggle_row},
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
fn media(state: &State) -> Option<Media> {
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

/// What viewers of the current file can choose from.
fn offer(state: &State, quality: Option<u32>) -> Offer {
    let mut offer = Offer { quality, ..Offer::default() };
    for track in state.tracks.iter().filter(|track| track.kind == TrackKind::Subtitles) {
        let file = track.file.as_ref().map(PathBuf::from).filter(|file| file.is_absolute());
        let (Some(codec), Some(stream)) = (&track.codec, track.stream) else { continue };
        if track.external && file.is_none() {
            continue;
        }
        if track.selected && offer.subtitle.is_none() {
            offer.subtitle = Some(offer.subtitles.len());
        }
        offer.subtitles.push(Subtitle {
            file: file.filter(|_| track.external),
            stream,
            codec: codec.clone(),
            title: track.title.clone(),
            language: track.language.clone(),
        });
    }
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

/// Debug builds started with `KARFUNKEL_SHARE_LOCAL` only listen on this computer, which never makes the Windows firewall ask.
fn listen(media: Media, offer: Offer, port: u16) -> anyhow::Result<Share> {
    if cfg!(debug_assertions) && std::env::var_os("KARFUNKEL_SHARE_LOCAL").is_some() {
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

    pub fn on(&self) -> bool {
        matches!(self.status, Status::Starting | Status::On { .. })
    }

    fn start(&mut self, port: u16, cx: &mut Context<Self>) {
        let Some(media) = media(self.player.state(cx)) else { return };
        self.port = port;
        self.media = Some(media.clone());
        self.interrupts = false;
        self.offer = offer(self.player.state(cx), settings::get(cx).share_quality);
        let offer = self.offer.clone();
        self.status = Status::Starting;
        let stopping = self.stopping.take();
        self.starting = Some(cx.spawn(async move |this, cx| {
            if let Some(stopping) = stopping {
                stopping.await;
            }
            let started = cx
                .background_spawn(async move {
                    let share = listen(media, offer, port)?;
                    let urls = share.urls();
                    anyhow::Ok((Arc::new(share), urls))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.status = match started {
                    Ok((share, urls)) => Status::On { share, urls },
                    Err(error) => {
                        log::warn!("sharing: {error:#}");
                        Status::Failed(message(&format!("{error:#}")).into())
                    }
                };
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
        let media = media(state);
        let offer = offer(state, settings::get(cx).share_quality);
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
                return share.set_offer(offer);
            }
            // Ends the live conversion of the last file, which takes a moment.
            let replaced = cx.background_spawn(async move { share.set_media(media, offer) });
            self.settling = Some(cx.spawn(async move |this, cx| {
                replaced.await;
                let _ = this.update(cx, |this, _| this.interrupts = false);
            }));
            return;
        }
        if !self.player.state(cx).idle {
            toast::show(tr("Sharing has stopped. Only files on this computer can be shared."), cx);
        }
        drop(share);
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
    let value = if sharing(cx).read(cx).on() { tr("On") } else { tr("Off") };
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
    let on = this.on();
    let toggle = {
        let sharing = sharing.clone();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            let port = wanted_port(cx);
            sharing.update(cx, |this, cx| if on { this.stop(cx) } else { this.start(port, cx) });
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
        Status::Failed(message) => {
            let other = other_port(this.port);
            page.row(problem(message.clone())).row(action_row(
                icons::REPLAY,
                tr("Use port {} instead").with(&[&other]),
                move |_, _, cx| {
                    settings::update(cx, |settings| settings.port = other);
                    sharing.update(cx, |this, cx| this.start(other, cx));
                },
            ))
        }
        Status::On { urls, .. } => {
            let Some((first, others)) = urls.split_first() else {
                return page
                    .row(problem(tr("This computer is not connected to a network.")))
                    .rows(quality_row(&media, cx));
            };
            let url = first.clone();
            let (glyph, label) =
                if this.copied.is_some() { (icons::CHECK, tr("Copied")) } else { (icons::COPY, tr("Copy address")) };
            let code = qr_code(first, px(5.)).map(|code| {
                let tip = tr("Point a phone's camera at this to open the address there.");
                let code =
                    explained(code.id("qr-code"), tip).role(Role::Image).aria_label(tr("QR code of the address"));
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
                        .children(hint(&media).map(small)),
                )
                .row(action_row(glyph, label, move |_, _, cx| {
                    sharing.update(cx, |this, cx| this.copy(url.clone(), cx));
                }))
        }
    };
    page.rows(quality_row(&media, cx))
}

/// Leads to the qualities if the video has more than one.
fn quality_row(media: &Media, cx: &Context<Menu>) -> Option<AnyElement> {
    let current = media.quality(settings::get(cx).share_quality, false);
    (media.qualities(false).len() > 1).then(|| {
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
    let current = media.quality(settings::get(cx).share_quality, false);
    page.rows(media.qualities(false).into_iter().map(|quality| {
        let on_click = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            settings::update(cx, |settings| settings.share_quality = quality);
            sharing(cx).clone().update(cx, Sharing::player_changed);
        };
        choice_row(quality_name(quality), "", quality == current, on_click)
    }))
}

fn quality_name(quality: Option<u32>) -> SharedString {
    quality.map_or_else(|| tr("Original").into(), |height| format!("{height}p").into())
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
        let offer = offer(&state, Some(720));
        let found: Vec<_> = offer.subtitles.iter().map(|subtitle| (subtitle.stream, subtitle.file.clone())).collect();
        assert_eq!(found, [(2, None), (4, Some(r"C:\a.ass".into())), (5, None)]);
        assert_eq!((offer.subtitle, offer.quality), (Some(1), Some(720)));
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
