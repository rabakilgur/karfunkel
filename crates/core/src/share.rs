//! Serves the current file to browsers on the local network.

pub(crate) mod hdr;
mod http;
pub(crate) mod live;
mod subtitles;
mod tracks;

use std::{
    collections::hash_map::RandomState,
    env,
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    hash::BuildHasher,
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, SocketAddrV4, TcpListener, ToSocketAddrs, UdpSocket},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread::{self, JoinHandle},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, anyhow};
use serde_json::json;

use crate::cast::{Hdr, Source, Text};

use self::{
    http::Server,
    live::{Live, Variant},
    subtitles::Texts,
    tracks::Patch,
};
pub use self::{
    http::{Answer, Request, encode},
    subtitles::Subtitle,
};

/// The qualities to choose from besides the video's own size, as heights of a 16:9 picture.
pub const QUALITIES: [u32; 6] = [2160, 1440, 1080, 720, 480, 360];

/// To be wanted as a quality: the video's own size, even if a computer has to be fast to convert it.
pub const SOURCE: u32 = u32::MAX;

/// The best quality that most computers can convert to while somebody watches.
const EASY: u32 = 1080;

/// Tells DLNA devices that a file is streamed, and that the connection may stand still while it is paused.
pub const DLNA_FLAGS: &str = "DLNA.ORG_FLAGS=01700000000000000000000000000000";

/// Stands in addresses for the subtitles of the offer, whichever those are at the moment.
const CHOSEN: &str = "chosen";

const DIRECTORY_PREFIX: &str = "karfunkel-share-";

/// Whether sharing and casting have to stay on this computer. Debug builds do when they are started with `KARFUNKEL_SHARE_LOCAL`, which also never makes the Windows firewall ask.
pub fn is_local() -> bool {
    cfg!(debug_assertions) && env::var_os("KARFUNKEL_SHARE_LOCAL").is_some()
}

/// The file being shared, as mpv describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Media {
    pub path: PathBuf,
    /// In seconds.
    pub duration: f64,
    /// mpv's `file-format`, for example `mov,mp4,m4a,3gp,3g2,mj2` or `mkv`.
    pub container: String,
    /// ffmpeg's codec names from mpv's `track-list`, for example `h264` and `aac`. `None` without such a track.
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    /// mpv's `video-params/pixelformat`, for example `yuv420p10` or `nv12`, or `video-params/hw-pixelformat` with hardware decoding.
    pub pixel_format: String,
    /// mpv's `video-params/gamma`, for example `bt.1886`, `pq` or `hlg`.
    pub transfer: String,
    /// The selected audio track's index within the file (`ff-index`).
    pub audio_stream: Option<i64>,
    /// The size to show the picture at, upright and with square pixels. 0 if there is none.
    pub width: u32,
    pub height: u32,
}

/// What viewers can choose from, and what they get without choosing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offer {
    /// `None` for the best one that does not take a fast computer. If the video does not have this one, it is the best one of all.
    pub quality: Option<u32>,
    pub subtitles: Vec<Subtitle>,
    /// The index of those that are on at first.
    pub subtitle: Option<usize>,
    /// A time in seconds from which on it is this one instead.
    pub then: Option<(f64, Option<usize>)>,
}

/// A running server. Dropping it stops it, ends every ffmpeg process and deletes the temporary files.
pub struct Share {
    server: Arc<Server>,
    thread: Option<JoinHandle<()>>,
    address: SocketAddrV4,
    directory: PathBuf,
    /// Keeps other instances from deleting the directory as a leftover.
    lock: Option<File>,
}

/// A file with everything that is served for it.
struct Shared {
    /// Part of every address, so that a page never gets data of a file that was shared before or afterwards.
    ///
    /// It is a random number because other websites may read everything below it, which TVs need. They cannot read the page that says it.
    generation: u64,
    name: String,
    media: Media,
    offer: Mutex<Offer>,
    live: Arc<Live>,
    texts: Texts,
    /// Puts the chosen sound track first, if it is not and that is possible.
    sound: Option<Patch>,
}

impl Share {
    /// Listens on every network interface. Fails with a readable message if the port is taken.
    pub fn start(media: Media, offer: Offer, port: u16) -> Result<Self> {
        Self::start_at(media, offer, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port))
    }

    /// For tests: listening on 127.0.0.1 only does not make the Windows firewall ask.
    #[doc(hidden)]
    pub fn start_at(media: Media, offer: Offer, address: SocketAddrV4) -> Result<Self> {
        let port = address.port();
        let listener = TcpListener::bind(address).map_err(|error| match error.kind() {
            ErrorKind::AddrInUse | ErrorKind::PermissionDenied => {
                anyhow!("Port {port} is in use by another program or reserved by Windows")
            }
            _ => anyhow::Error::new(error).context(format!("Cannot listen on port {port}")),
        })?;
        listener.set_nonblocking(true)?;
        let address = SocketAddrV4::new(*address.ip(), listener.local_addr()?.port());

        delete_leftovers();
        // Other processes may start in the same millisecond.
        let directory = env::temp_dir().join(format!("{DIRECTORY_PREFIX}{}-{}", process::id(), unique_number()));
        fs::create_dir(&directory).context("Cannot create a directory for temporary files")?;
        let lock = OpenOptions::new().write(true).create_new(true).share_mode(0).open(directory.join("lock"))?;

        let server = Arc::new(Server::new(Shared::new(media, offer, directory.clone())));
        let thread = thread::Builder::new().spawn({
            let server = server.clone();
            move || server.run(&listener)
        })?;
        Ok(Self { server, thread: Some(thread), address, directory, lock: Some(lock) })
    }

    /// Shares another file from now on.
    pub fn set_media(&self, media: Media, offer: Offer) {
        self.server.replace(Shared::new(media, offer, self.directory.clone()));
    }

    /// Changes what new viewers get, without interrupting the others.
    pub fn set_offer(&self, offer: Offer) {
        *self.server.current().offer() = offer;
    }

    /// Where the file itself is, below any of `urls`, and its type.
    pub fn file(&self) -> (String, &'static str) {
        let shared = self.server.current();
        (shared.file_url(false), shared.media.content_type())
    }

    /// Where the HLS version is, below any of `urls`, with subtitles burnt in if there are any. `None` if the duration is not known.
    pub fn stream(&self, quality: Option<u32>, burnt: Option<&Subtitle>) -> Option<String> {
        let shared = self.server.current();
        if shared.live.segments() == 0 {
            return None;
        }
        let burnt = burnt.map(|subtitle| format!("+{}", subtitle.id())).unwrap_or_default();
        Some(format!("{}{}{burnt}/index.m3u8", shared.live_url(), quality_name(quality)))
    }

    /// Where the WebVTT of text subtitles from the offer is, below any of `urls`.
    pub fn subtitles(&self, subtitle: &Subtitle) -> String {
        format!("{}{}.vtt", self.server.current().texts_url(), subtitle.id())
    }

    /// Whether the page for browsers is there. Without it, only those who are told the other addresses get anything.
    pub fn show_page(&self, shown: bool) {
        self.server.show_page(shown);
    }

    /// What a TV needs to play the file from this server. `quality` is one of the file's, or `None` for the best one.
    pub fn source(&self, title: String, quality: Option<u32>) -> Source {
        let shared = self.server.current();
        let (media, offer) = (&shared.media, shared.offer().clone());
        // Unlike browsers, a TV may play a large file as it is, and decides that itself.
        let untouched = media.quality(quality, true).is_none();
        // Not every TV plays a conversion above Full HD, and only a fast computer makes one in time. So it has to be chosen, and there is always a smaller one. That includes a video that is so little larger that the list leaves Full HD out.
        let is_large = media.scale(Some(EASY)) < 1.0;
        let smaller = media.converted_quality(quality.filter(|&quality| quality <= EASY));
        let smaller = smaller.or(is_large.then_some(EASY));
        let converted = if quality.is_some_and(|quality| quality > EASY) { None } else { smaller };
        let address = |quality| format!("{}{}", shared.live_url(), quality_name(quality));
        let known = |subtitle: &&Subtitle| subtitle.is_text() || subtitle.is_picture() && media.width > 0;
        let subtitles: Vec<_> = offer.subtitles.iter().filter(known).collect();
        let position = |index: Option<usize>| {
            let wanted = offer.subtitles.get(index?)?;
            subtitles.iter().position(|subtitle| *subtitle == wanted)
        };
        // TVs play the first sound track, as browsers do. Another one has to come first for that.
        let has_sound = shared.sound.is_some() || media.audio_stream.is_none_or(|index| index <= 1);
        let folder = |burnt| {
            let playlist = self.stream(converted, burnt)?;
            Some(playlist.replace("index.m3u8", ""))
        };
        Source {
            port: self.address.port(),
            title,
            duration: Some(media.duration).filter(|duration| *duration > 0.0),
            is_video: media.width > 0,
            file: (untouched && has_sound).then(|| (shared.file_url(shared.sound.is_some()), media.content_type())),
            is_hdr: media.is_hdr(),
            hdr: Hdr::default(),
            plays_in_browsers: media.plays_in_browsers(),
            stream: folder(None),
            following: folder(None).map(|folder| format!("{}+{CHOSEN}/", folder.trim_end_matches('/'))),
            smaller: (converted != smaller).then(|| [address(converted), address(smaller)]),
            subtitles: subtitles
                .iter()
                .enumerate()
                .map(|(index, subtitle)| Text {
                    path: subtitle.is_text().then(|| format!("{}{}", shared.texts_url(), subtitle.id())),
                    title: subtitle.title.clone().or(subtitle.language.clone()).unwrap_or(format!("{}", index + 1)),
                    language: subtitle.language.clone(),
                    burnt: folder(Some(subtitle)).filter(|_| media.width > 0),
                })
                .collect(),
            shown: position(offer.subtitle),
            then: offer.then.map(|(time, index)| (time, position(index))),
        }
    }

    /// Answers requests for addresses that the server itself does not know, also those that send something. `None` means that there is no such page. The handler runs on the thread of the connection.
    ///
    /// Only requests under one of this computer's names or addresses arrive, but any website can send them. Whatever changes something should insist on a header of its own, because websites cannot add one.
    pub fn set_pages(&self, pages: impl Fn(&Request) -> Option<Answer> + Send + Sync + 'static) {
        self.server.set_pages(Arc::new(pages));
    }

    /// The addresses to open on other devices, the most likely one first. Port 80 is left out.
    pub fn urls(&self) -> Vec<String> {
        let ip = *self.address.ip();
        let addresses = if ip.is_unspecified() { local_addresses() } else { vec![ip] };
        let port = match self.address.port() {
            80 => String::new(),
            port => format!(":{port}"),
        };
        addresses.iter().map(|address| format!("http://{address}{port}/")).collect()
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        self.server.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.lock = None;
        delete(&self.directory);
    }
}

impl Shared {
    fn new(media: Media, offer: Offer, directory: PathBuf) -> Self {
        let name = media.path.file_name().unwrap_or(OsStr::new("video")).to_string_lossy().into_owned();
        let live = Arc::new(Live::new(media.clone(), directory.clone()));
        let texts = Texts::new(media.path.clone(), directory);
        // A higher index means that there may be others before the selected one.
        let sound = media.audio_stream.filter(|index| *index > 1).and_then(|index| Patch::new(&media.path, index));
        Self { generation: RandomState::new().hash_one(0), name, media, offer: Mutex::new(offer), live, texts, sound }
    }

    fn stop(&self) {
        self.live.stop();
        self.texts.stop();
    }

    fn offer(&self) -> MutexGuard<'_, Offer> {
        self.offer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Finds subtitles by the name they have in addresses.
    fn subtitle(&self, id: &str) -> Option<Subtitle> {
        self.offer().subtitles.iter().find(|subtitle| subtitle.id() == id).cloned()
    }

    /// The stream that `quality_name` and maybe `+` with the subtitles' name stand for, at one of its segments.
    fn variant(&self, name: &str, segment: u32) -> Option<Variant> {
        let (quality, burnt) = name.split_once('+').map_or((name, None), |(quality, id)| (quality, Some(id)));
        let quality = [None].into_iter().chain(QUALITIES.map(Some)).find(|known| quality_name(*known) == quality)?;
        let burnt = match burnt {
            None => None,
            Some(CHOSEN) => {
                let offer = self.offer();
                let then = offer.then.filter(|(time, _)| live::start_of(segment) >= *time);
                let shown = then.map_or(offer.subtitle, |(_, index)| index);
                let known = |subtitle: &&Subtitle| subtitle.is_picture() || subtitle.is_text();
                let shown = shown.and_then(|index| offer.subtitles.get(index)).filter(known);
                shown.filter(|_| self.media.width > 0).cloned()
            }
            Some(id) => Some(
                self.subtitle(id).filter(|known| (known.is_picture() || known.is_text()) && self.media.width > 0)?,
            ),
        };
        Some(Variant { quality, burnt })
    }

    fn live_url(&self) -> String {
        format!("/live/{}/", self.generation)
    }

    fn texts_url(&self) -> String {
        format!("/subtitles/{}/", self.generation)
    }

    /// Of the file as it is, or with the chosen sound track first.
    fn file_url(&self, sound_first: bool) -> String {
        let folder = if sound_first { "sound/" } else { "" };
        format!("/video/{}/{folder}{}", self.generation, http::encode(&self.name))
    }
}

fn quality_name(quality: Option<u32>) -> String {
    quality.map_or("original".into(), |height| height.to_string())
}

/// The player for browsers.
fn page(shared: &Shared) -> String {
    let media = &shared.media;
    let offer = shared.offer().clone();
    let has_live = shared.live.playlist().is_some();
    // Safari plays AV1 only on newer devices, and can say so in advance.
    let codec = match media.video_codec.as_deref() {
        Some("av1") => "; codecs=av01.0.08M.08",
        Some("vp9") => "; codecs=vp09.00.40.08",
        _ => "",
    };
    let plays_file = media.plays_in_browsers() || !has_live;
    let can_show = |subtitle: &Subtitle| subtitle.is_text() || subtitle.is_picture() && has_live && media.width > 0;
    let subtitles = offer.subtitles.iter().filter(|subtitle| can_show(subtitle)).map(|subtitle| {
        json!({
            "id": subtitle.id(),
            "title": subtitle.title,
            "language": subtitle.language,
            "isPicture": subtitle.is_picture(),
        })
    });
    let selected = offer.subtitle.and_then(|index| offer.subtitles.get(index)).filter(|subtitle| can_show(subtitle));
    let config = json!({
        "file": plays_file.then(|| [shared.file_url(false), format!("{}{codec}", media.content_type())]),
        "live": has_live.then(|| shared.live_url()),
        "texts": shared.texts_url(),
        "qualities": media.qualities(false).into_iter().map(|it| [quality_name(it), media.size(it)]).collect::<Vec<_>>(),
        "quality": quality_name(media.quality(offer.quality, false)),
        "converted": quality_name(media.converted_quality(offer.quality)),
        "subtitles": subtitles.collect::<Vec<_>>(),
        "subtitle": selected.map(Subtitle::id),
    });
    // Nothing in it can end the script.
    let config = config.to_string().replace('<', "\\u003c");
    // The parts are put together at once, because the title and the names of the subtitles may contain anything.
    let (start, rest) = include_str!("share/page.html").split_once("{{title}}").unwrap();
    let (middle, end) = rest.split_once("{{config}}").unwrap();
    [start, &escape(&shared.name), middle, &config, end].concat()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The number of the segment that has this time in it, and when that starts. The converted version from there on is `from-<number>.ts` in the folder of its playlist.
pub fn segment_at(time: f64) -> (u32, f64) {
    Live::segment_at(time)
}

/// This computer's addresses on local networks, the one with the default route first.
pub fn local_addresses() -> Vec<Ipv4Addr> {
    // Connecting a UDP socket sends nothing, it only selects the route.
    let default = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).and_then(|socket| {
        socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9))?;
        socket.local_addr()
    });
    // Windows resolves an empty name to all addresses of this computer.
    let all = ("", 0).to_socket_addrs().into_iter().flatten();
    let mut addresses = Vec::new();
    for address in default.into_iter().chain(all) {
        if let IpAddr::V4(ip) = address.ip()
            && !ip.is_loopback()
            && !ip.is_link_local()
            && !ip.is_unspecified()
            && !addresses.contains(&ip)
        {
            addresses.push(ip);
        }
    }
    addresses
}

/// Deletes what a crash left behind.
fn delete_leftovers() {
    for entry in fs::read_dir(env::temp_dir()).into_iter().flatten().flatten() {
        // The lock cannot be opened while another instance uses the directory, and is missing for a moment when that starts.
        if entry.file_name().to_string_lossy().starts_with(DIRECTORY_PREFIX)
            && File::open(entry.path().join("lock")).is_ok()
        {
            delete(&entry.path());
        }
    }
}

/// Deletes the directory of a server. The lock stays if something else cannot be deleted yet, because without it the rest would never count as a leftover.
fn delete(directory: &Path) {
    let others = fs::read_dir(directory).into_iter().flatten().flatten().filter(|entry| entry.file_name() != "lock");
    let remove = |path: PathBuf| if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
    if others.filter(|entry| remove(entry.path()).is_err()).count() == 0 {
        let _ = fs::remove_dir_all(directory);
    }
}

/// The time in milliseconds, or the number after the last one. Different from those of earlier sessions, too.
fn unique_number() -> u64 {
    static LAST: Mutex<u64> = Mutex::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    *last = now.max(*last + 1);
    *last
}

impl Media {
    /// The qualities there are for this video, the best one first. `None` stands for the file as it is, or for a conversion in the video's own size.
    pub fn qualities(&self, for_tv: bool) -> Vec<Option<u32>> {
        // The live conversion needs to know where it ends.
        if !(self.duration.is_finite() && self.duration > 0.0) {
            return vec![None];
        }
        // A TV may play a large file as it is, but not every TV plays a conversion above Full HD.
        let most = if for_tv { EASY } else { QUALITIES[0] };
        let lower = QUALITIES.into_iter().filter(|&quality| quality <= most && self.is_larger_than(quality)).map(Some);
        // A conversion in a larger size would not play.
        let has_source = for_tv || self.plays_in_browsers() || self.scale(None) == 1.0;
        has_source.then_some(None).into_iter().chain(lower).collect()
    }

    /// The quality that viewers get if they are to start with `wanted`.
    pub fn quality(&self, wanted: Option<u32>, for_tv: bool) -> Option<u32> {
        if for_tv {
            wanted.filter(|_| self.qualities(true).contains(&wanted))
        } else if wanted.is_none() && self.plays_in_browsers() {
            None
        } else {
            self.converted_quality(wanted)
        }
    }

    /// The same if the video has to be converted, as for a browser that cannot play the file or for picture subtitles.
    fn converted_quality(&self, wanted: Option<u32>) -> Option<u32> {
        let wanted = wanted.or(Some(EASY));
        let qualities = self.qualities(false);
        if qualities.contains(&wanted) { wanted } else { qualities[0] }
    }

    /// The size of the picture in a quality, as people write it. Empty if it is unknown.
    pub fn size(&self, quality: Option<u32>) -> String {
        if self.width == 0 || self.height == 0 {
            return String::new();
        }
        let (width, height) = if quality.is_some() { self.scaled(quality) } else { (self.width, self.height) };
        format!("{width} × {height}")
    }

    /// Whether a quality is worth choosing. One that is hardly smaller than the video is not.
    fn is_larger_than(&self, quality: u32) -> bool {
        self.scale(Some(quality)) <= 0.9
    }

    /// How much smaller a converted version is, at most 1.
    fn scale(&self, quality: Option<u32>) -> f64 {
        let (long, short) = live::frame(quality);
        let (width, height) = (f64::from(self.width.max(1)), f64::from(self.height.max(1)));
        (f64::from(long) / width.max(height)).min(f64::from(short) / width.min(height)).min(1.0)
    }

    /// The size of the picture in a converted version.
    fn scaled(&self, quality: Option<u32>) -> (u32, u32) {
        let even = |length: u32| ((f64::from(length) * self.scale(quality) / 2.0) as u32 * 2).max(2);
        (even(self.width), even(self.height))
    }

    fn is_hdr(&self) -> bool {
        matches!(self.transfer.as_str(), "pq" | "hlg")
    }

    /// Whether browsers in general can play the file as it is. When unsure, no.
    pub fn plays_in_browsers(&self) -> bool {
        // Browsers play the first sound track. A higher index means that there may be others before the selected one.
        if self.audio_stream.is_some_and(|index| index > 1) {
            return false;
        }
        let video = self.video_codec.as_deref();
        let audio = self.audio_codec.as_deref();
        let is_common_picture = matches!(self.pixel_format.as_str(), "yuv420p" | "yuvj420p" | "nv12") && !self.is_hdr();
        // Browsers leave out a sound track they cannot play without an error, so those must be certain. The page notices a missing picture.
        match self.content_type() {
            "video/mp4" => {
                matches!(video, Some("h264" | "vp9" | "av1"))
                    && is_common_picture
                    && matches!(audio, None | Some("aac" | "mp3"))
            }
            "video/webm" => {
                matches!(video, Some("vp8" | "vp9" | "av1"))
                    && is_common_picture
                    && matches!(audio, None | Some("opus" | "vorbis"))
            }
            "audio/mp4" => matches!(audio, Some("aac" | "mp3")),
            "audio/webm" | "audio/ogg" => matches!(audio, Some("opus" | "vorbis")),
            "audio/mpeg" => audio == Some("mp3"),
            "audio/aac" => audio == Some("aac"),
            "audio/flac" => audio == Some("flac"),
            "audio/wav" => audio == Some("pcm_s16le"),
            _ => false,
        }
    }

    fn content_type(&self) -> &'static str {
        let extension = self.path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        // Music files have their cover as a video track.
        let has_video = match self.video_codec.as_deref() {
            None => false,
            Some("mjpeg" | "png") => !matches!(extension.as_str(), "m4a" | "m4b" | "ogg" | "oga" | "opus"),
            Some(_) => true,
        };
        match self.container.as_str() {
            "mp3" => "audio/mpeg",
            "aac" => "audio/aac",
            "flac" => "audio/flac",
            "wav" => "audio/wav",
            "ogg" if !has_video => "audio/ogg",
            // mpv reports WebM as Matroska, which not every browser plays.
            "mkv" | "webm" | "matroska,webm" if extension == "webm" => {
                if has_video {
                    "video/webm"
                } else {
                    "audio/webm"
                }
            }
            // Browsers play none of these, but TVs do.
            "mkv" | "matroska,webm" if has_video => "video/x-matroska",
            "mpegts" if has_video => "video/mpeg",
            "avi" if has_video => "video/x-msvideo",
            container if container.contains("mp4") => {
                if has_video {
                    "video/mp4"
                } else {
                    "audio/mp4"
                }
            }
            _ => "application/octet-stream",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn media(path: &str, container: &str, video: Option<&str>, audio: Option<&str>) -> Media {
        Media {
            path: path.into(),
            container: container.into(),
            video_codec: video.map(Into::into),
            audio_codec: audio.map(Into::into),
            pixel_format: "yuv420p".into(),
            transfer: "bt.1886".into(),
            ..Media::default()
        }
    }

    const MP4: &str = "mov,mp4,m4a,3gp,3g2,mj2";

    #[test]
    fn knows_what_browsers_play() {
        for (path, container, video, audio) in [
            ("a.mp4", MP4, Some("h264"), Some("aac")),
            ("a.MOV", MP4, Some("h264"), None),
            ("a.mp4", MP4, Some("av1"), Some("mp3")),
            ("a.webm", "mkv", Some("vp9"), Some("opus")),
            ("a.WEBM", "matroska,webm", Some("vp8"), Some("vorbis")),
            ("a.m4a", MP4, Some("mjpeg"), Some("aac")),
            ("a.mp3", "mp3", Some("png"), Some("mp3")),
            ("a.flac", "flac", None, Some("flac")),
            ("a.opus", "ogg", None, Some("opus")),
            ("a.wav", "wav", None, Some("pcm_s16le")),
        ] {
            assert!(media(path, container, video, audio).plays_in_browsers(), "{path} {video:?} {audio:?}");
        }
        for (path, container, video, audio) in [
            ("a.mp4", MP4, Some("hevc"), Some("aac")),
            ("a.mp4", MP4, Some("h264"), Some("ac3")),
            ("a.mp4", MP4, Some("mjpeg"), Some("aac")),
            ("a.m4a", MP4, None, Some("alac")),
            ("a.mkv", "mkv", Some("h264"), Some("aac")),
            ("a.mkv", "mkv", Some("vp9"), Some("opus")),
            ("a.webm", "mkv", Some("h264"), Some("opus")),
            ("a.ogv", "ogg", Some("theora"), Some("vorbis")),
            ("a.wav", "wav", None, Some("dts")),
            ("a.ts", "mpegts", Some("h264"), Some("aac")),
            ("a.mp4", MP4, None, None),
            ("a", "", None, None),
        ] {
            assert!(!media(path, container, video, audio).plays_in_browsers(), "{path} {video:?} {audio:?}");
        }
    }

    #[test]
    fn unusual_pictures_and_other_sound_tracks_are_transcoded() {
        let plain = media("a.mp4", MP4, Some("h264"), Some("aac"));
        assert!(Media { pixel_format: "nv12".into(), audio_stream: Some(1), ..plain.clone() }.plays_in_browsers());
        assert!(!Media { pixel_format: "yuv420p10".into(), ..plain.clone() }.plays_in_browsers());
        assert!(!Media { pixel_format: "yuv444p".into(), ..plain.clone() }.plays_in_browsers());
        assert!(!Media { pixel_format: String::new(), ..plain.clone() }.plays_in_browsers());
        assert!(!Media { transfer: "hlg".into(), ..plain.clone() }.plays_in_browsers());
        assert!(!Media { audio_stream: Some(2), ..plain }.plays_in_browsers());
    }

    #[test]
    fn only_lower_qualities_are_offered() {
        let video = |width, height, video| Media {
            width,
            height,
            duration: 10.0,
            ..media("a.mp4", MP4, Some(video), Some("aac"))
        };
        for (width, height, expected) in [
            (3840, 2160, &[1440, 1080, 720, 480, 360][..]),
            // Without its black bars, this one is still a 4K film.
            (3840, 1744, &[1440, 1080, 720, 480, 360]),
            // Hardly larger than 4K and Full HD, which are left out.
            (4096, 1716, &[1440, 1080, 720, 480, 360]),
            (1998, 1080, &[720, 480, 360]),
            (1920, 800, &[720, 480, 360]),
            (1080, 1920, &[720, 480, 360]),
            (1440, 1080, &[720, 480, 360]),
            (854, 480, &[360]),
            (640, 360, &[]),
            (0, 0, &[]),
        ] {
            let expected = expected.iter().copied().map(Some);
            // The same for a file that has to be converted.
            for codec in ["h264", "hevc"] {
                let qualities = video(width, height, codec).qualities(false);
                assert!(qualities.into_iter().eq([None].into_iter().chain(expected.clone())), "{width}x{height}");
            }
        }
        // Browsers can't play so large a conversion.
        assert_eq!(video(7680, 4320, "h264").qualities(false)[..2], [None, Some(2160)]);
        assert_eq!(video(7680, 4320, "hevc").qualities(false)[..2], [Some(2160), Some(1440)]);

        // Converting in a size above Full HD has to be chosen, as it takes a fast computer.
        let film = video(3840, 1744, "hevc");
        assert_eq!(film.quality(None, false), Some(1080));
        assert_eq!(film.quality(Some(SOURCE), false), None);
        assert_eq!(film.quality(Some(1440), false), Some(1440));
        assert_eq!(video(3840, 1744, "h264").quality(None, false), None);
        assert_eq!(video(3840, 1744, "h264").converted_quality(None), Some(1080));
        assert_eq!(video(3840, 1744, "h264").converted_quality(Some(SOURCE)), None);
        assert_eq!(video(1280, 720, "hevc").quality(Some(1080), false), None);
        assert_eq!(video(7680, 4320, "hevc").quality(Some(SOURCE), false), Some(2160));

        // A TV gets the file as it is, or no more than Full HD.
        assert_eq!(film.qualities(true), [None, Some(1080), Some(720), Some(480), Some(360)]);
        for (wanted, expected) in [(None, None), (Some(SOURCE), None), (Some(1440), None), (Some(720), Some(720))] {
            assert_eq!(film.quality(wanted, true), expected);
        }

        let sizes = film.qualities(false).into_iter().map(|quality| film.size(quality));
        let expected = ["3840 × 1744", "2560 × 1162", "1920 × 872", "1280 × 580", "854 × 386", "640 × 290"];
        assert!(sizes.eq(expected));
        assert_eq!(video(0, 0, "hevc").size(None), "");
        assert_eq!(video(1920, 800, "h264").scaled(Some(720)), (1280, 532));
        assert_eq!(video(1080, 1920, "h264").scaled(Some(480)), (480, 852));
        assert_eq!(video(320, 240, "h264").scaled(None), (320, 240));
        assert_eq!(film.scaled(None), (3840, 1744));
    }

    #[test]
    fn numbers_are_unique() {
        let numbers: Vec<_> = (0..1000).map(|_| unique_number()).collect();
        assert!(numbers.is_sorted_by(|a, b| a < b));
    }

    #[test]
    fn local_addresses_belong_to_networks() {
        assert!(local_addresses().iter().all(|address| !address.is_loopback() && !address.is_unspecified()));
    }

    #[test]
    fn deletes_its_files_and_those_of_a_crash() {
        let leftover = env::temp_dir().join(format!("{DIRECTORY_PREFIX}{}-0", process::id()));
        fs::create_dir_all(leftover.join("1")).unwrap();
        fs::write(leftover.join("lock"), "").unwrap();
        // A file that cannot be deleted yet, as while a virus scanner reads it, is left for the next start.
        fs::write(leftover.join("1").join("0.ts"), "").unwrap();
        fs::write(leftover.join("2.vtt"), "").unwrap();
        let busy = OpenOptions::new().read(true).share_mode(0).open(leftover.join("1").join("0.ts")).unwrap();
        delete_leftovers();
        assert!(leftover.join("lock").exists() && !leftover.join("2.vtt").exists());
        drop(busy);
        let clip = env::temp_dir().join(format!("karfunkel-test-files-{}.mkv", process::id()));
        let mut command = crate::ffmpeg::command();
        command.args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=d=20", "-c:v", "mpeg4"]).arg(&clip);
        assert!(command.status().unwrap().success());

        let local = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0);
        let media = Media { path: clip.clone(), duration: 20.0, ..Media::default() };
        let share = Share::start_at(media, Offer::default(), local).unwrap();
        assert!(!leftover.exists());
        // Another running share is not a leftover.
        drop(Share::start_at(Media::default(), Offer::default(), local).unwrap());
        let directory = share.directory.clone();
        assert!(directory.join("lock").exists());
        let live = share.server.current().live.clone();
        // Viewers may still have a file open.
        let _segment = live.segment(&Variant::default(), 3, || false).unwrap();
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
        drop(share);
        assert!(!directory.exists());
        assert!(live.segment(&Variant::default(), 3, || false).is_none());
        fs::remove_file(clip).unwrap();
    }
}
