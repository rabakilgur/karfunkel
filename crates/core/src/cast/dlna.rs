//! DLNA: XML over HTTP. Devices differ a lot in what they can do, so everything here takes the plainest way.

use std::{
    net::Ipv4Addr,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};

use super::{
    Address, Clip, Device, Form, Order, Phase, Receiver, Source, Status, Text,
    network::{Network, PATIENCE, Url},
};
use crate::share;

const POLL: Duration = Duration::from_secs(1);
/// Devices say that they have stopped for a moment before they start, and in between.
const START: Duration = Duration::from_secs(15);
/// Some only answer an order once they have done it, so UPnP gives them this long.
const ORDER_PATIENCE: Duration = Duration::from_secs(30);
/// How long a device may load without playing anything.
const LOAD_PATIENCE: Duration = Duration::from_secs(45);
/// How long a new file may take until the device lets it play.
const PLAY_PATIENCE: Duration = Duration::from_secs(6);
/// How often a device is told where to start and to pause there, and how long that may take each time.
const TRIES: u32 = 4;
const TRY: Duration = Duration::from_millis(2500);
/// How close to the wanted start a device has to be.
const NEAR: f64 = 5.;
/// So many failed questions in a row mean that the device is gone.
const FAILURES: u32 = 3;
/// How close to the end a device has to be to have finished when it stops.
const LAST: f64 = 10.;

/// A service of a device: its type and where it takes orders.
type Service = (String, Url);

/// What a device has told about itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Services {
    pub(super) transport: Service,
    volume: Option<Service>,
    /// Where it says how loud it can get.
    volume_limits: Option<Url>,
    formats: Option<Service>,
    /// Whether it is a TV with Hisense's VIDAA. Those take playlists without saying so, and never ask for subtitles.
    is_vidaa: bool,
}

/// Asks a device for its name, its services and what it plays.
pub(super) fn describe(network: Network, url: &Url) -> Result<Device> {
    let reply = network.request("GET", url, "", "", PATIENCE)?;
    ensure!(reply.status == 200, "status {}", reply.status);
    let (name, services) = read_description(&reply.body, url).context("it plays nothing")?;
    let formats = services.formats(network);
    let is_speaker = !formats.is_empty() && !formats.iter().any(|kind| kind == "*" || kind.starts_with("video/"));
    Ok(Device { name, is_speaker, address: Address::Dlna(Box::new(services)) })
}

impl Services {
    /// The types the device plays, such as `video/mp4`. Empty if it does not say.
    fn formats(&self, network: Network) -> Vec<String> {
        let Some(service) = &self.formats else { return Vec::new() };
        let answer = ask(network, service, "GetProtocolInfo", "").unwrap_or_default();
        read_formats(&element(&answer, "Sink").map(unescape).unwrap_or_default())
    }
}

/// From a list as in `http-get:*:video/mp4:DLNA.ORG_PN=…`. Other protocols do not matter: Sonos speakers take anything through their own.
fn read_formats(sink: &str) -> Vec<String> {
    let formats = sink.split(',').map(|format| format.trim().split(':').collect::<Vec<_>>());
    let types = formats.filter(|parts| parts[0].eq_ignore_ascii_case("http-get"));
    types.filter_map(|parts| parts.get(2).map(|kind| kind.to_ascii_lowercase())).collect()
}

fn ask(network: Network, (kind, url): &Service, action: &str, arguments: &str) -> Result<String> {
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
         <s:Body><u:{action} xmlns:u=\"{kind}\">{arguments}</u:{action}></s:Body></s:Envelope>"
    );
    let headers = format!("Content-Type: text/xml; charset=\"utf-8\"\r\nSOAPAction: \"{kind}#{action}\"\r\n");
    let patience = if action.starts_with("Get") { PATIENCE } else { ORDER_PATIENCE };
    let reply = network.request("POST", url, &headers, &body, patience)?;
    if reply.status != 200 {
        let part = |name| element(&reply.body, name).map(unescape).unwrap_or_default();
        anyhow::bail!(Refused(format!("{action}: {} {}", part("errorCode"), part("errorDescription"))));
    }
    Ok(reply.body)
}

fn read_description(xml: &str, url: &Url) -> Option<(String, Services)> {
    // A device can be several in one, each with its own services.
    let player = elements(xml, "serviceList").find(|services| services.contains(":AVTransport:"))?;
    let services = elements(player, "service");
    // Older devices say here what their addresses are relative to.
    let url = &element(xml, "URLBase").and_then(|base| url.join(base.trim())).unwrap_or_else(|| url.clone());
    let find = |kind: &str, link: &str| {
        services.clone().find_map(|service| {
            let name = element(service, "serviceType").filter(|name| name.contains(&format!(":{kind}:")))?;
            Some((unescape(name), url.join(&unescape(element(service, link)?))?))
        })
    };
    let found = Services {
        transport: find("AVTransport", "controlURL")?,
        volume: find("RenderingControl", "controlURL"),
        volume_limits: find("RenderingControl", "SCPDURL").map(|(_, url)| url),
        formats: find("ConnectionManager", "controlURL"),
        is_vidaa: xml.contains("vidaa_support=1"),
    };
    let name = element(xml, "friendlyName").map(unescape).filter(|name| !name.is_empty());
    Some((name.unwrap_or_else(|| url.address.ip().to_string()), found))
}

pub struct Renderer {
    network: Network,
    local: Ipv4Addr,
    services: Services,
    /// The types it plays, such as `video/mp4`. Empty if it does not say.
    formats: Vec<String>,
    loudest: f64,
    status: Status,
    /// What it plays, to load it again elsewhere.
    current: Option<(Source, Clip, String)>,
    /// Where the current clip starts, as devices count from there.
    offset: f64,
    /// Whether it has played anything of the current clip.
    played: bool,
    /// The lowest position it has reported since it was given the current clip.
    lowest: Option<f64>,
    /// Why it did not want to play yet.
    refusal: Option<String>,
    /// Whether it still has to get to where it is to start, or to pause there. Most devices only do that once they play, and some not at once.
    starting: bool,
    seek: Option<f64>,
    /// Whether it is to play, which its status only shows a little later.
    playing: bool,
    /// How often it was told so.
    tries: u32,
    loaded: Instant,
    /// When it was last told something that may make it stop for a moment.
    told: Instant,
    polled: Instant,
    polls: u32,
    failures: u32,
}

impl Renderer {
    pub fn connect(network: Network, services: &Services) -> Result<Self> {
        let address = services.transport.1.address;
        let stream = network.connect(address).context("the TV does not answer")?;
        let std::net::SocketAddr::V4(local) = stream.local_addr()? else {
            anyhow::bail!("the TV has no usable address")
        };
        drop(stream);
        let now = Instant::now();
        let mut device = Self {
            network,
            local: *local.ip(),
            services: services.clone(),
            formats: services.formats(network),
            loudest: 100.,
            status: Status::new(),
            current: None,
            offset: 0.,
            played: false,
            lowest: None,
            refusal: None,
            starting: false,
            seek: None,
            playing: false,
            tries: 0,
            loaded: now,
            told: now,
            polled: now,
            polls: 0,
            failures: 0,
        };
        if let Some(url) = &services.volume_limits
            && let Ok(reply) = network.request("GET", url, "", "", PATIENCE)
        {
            let volume = elements(&reply.body, "stateVariable").find(|xml| element(xml, "name") == Some("Volume"));
            let loudest = volume.and_then(|volume| element(volume, "maximum")?.trim().parse::<f64>().ok());
            device.loudest = loudest.filter(|loudest| *loudest >= 1.).unwrap_or(100.);
        }
        device.ask_volume();
        Ok(device)
    }

    /// Has a service do something. `arguments` are XML.
    fn ask(&self, service: &Service, action: &str, arguments: &str) -> Result<String> {
        ask(self.network, service, action, arguments)
    }

    fn transport(&mut self, action: &str, arguments: &str) -> Result<String> {
        let result = self.ask(&self.services.transport, action, &format!("<InstanceID>0</InstanceID>{arguments}"));
        self.told = Instant::now();
        result
    }

    /// Takes in how an order went. A refused one changes nothing, and the next status shows that. One without an answer counts like a question without one.
    fn done(&mut self, result: Result<String>) -> Result<()> {
        match result {
            Ok(_) => {}
            Err(error) if error.is::<Refused>() => log::info!("the TV refuses: {error}"),
            Err(error) => self.failed(&error)?,
        }
        Ok(())
    }

    fn failed(&mut self, error: &anyhow::Error) -> Result<()> {
        self.failures += 1;
        ensure!(self.failures < FAILURES, "{error:#}");
        log::info!("the TV does not answer: {error:#}");
        Ok(())
    }

    /// Lets it play or pause, as wanted.
    fn resume(&mut self) -> Result<()> {
        let (action, arguments) = if self.playing { ("Play", "<Speed>1</Speed>") } else { ("Pause", "") };
        let result = self.transport(action, arguments);
        self.done(result)
    }

    /// Begins with a new file, also if it is to pause where it starts.
    fn begin(&mut self) -> Result<()> {
        let mut result = self.transport("Play", "<Speed>1</Speed>");
        self.refusal = None;
        if let Err(error) = &mut result
            && let Some(refusal) = error.downcast_mut::<Refused>()
        {
            self.refusal = Some(std::mem::take(&mut refusal.0));
            return Ok(());
        }
        self.done(result)
    }

    fn ask_volume(&mut self) {
        let Some(service) = &self.services.volume else { return };
        let ask = |action, name| {
            let answer = self.ask(service, action, "<InstanceID>0</InstanceID><Channel>Master</Channel>").ok()?;
            element(&answer, name).map(|value| value.trim().to_ascii_lowercase())
        };
        let volume = ask("GetVolume", "CurrentVolume").and_then(|volume| volume.parse::<f64>().ok());
        let muted = ask("GetMute", "CurrentMute").map(|muted| matches!(&*muted, "1" | "true" | "yes"));
        self.status.volume = volume.map(|volume| volume / self.loudest * 100.).or(self.status.volume);
        self.status.muted = muted.or(self.status.muted);
    }

    fn poll(&mut self) -> Result<()> {
        const ID: &str = "<InstanceID>0</InstanceID>";
        let transport = &self.services.transport;
        let state = self.ask(transport, "GetTransportInfo", ID)?;
        let position = self.ask(transport, "GetPositionInfo", ID)?;
        let at = Instant::now();
        let broken = element(&state, "CurrentTransportStatus").is_some_and(|status| status.trim() == "ERROR_OCCURRED");
        let reported = element(&position, "RelTime").and_then(read_time);
        let time = reported.map(|time| self.in_the_file(time, at));
        let since = self.loaded.elapsed();
        let has_begun = self.has_begun(reported);
        let mut phase = match element(&state, "CurrentTransportState").unwrap_or_default().trim() {
            "PLAYING" if has_begun => Phase::Playing,
            "PAUSED_PLAYBACK" if has_begun => Phase::Paused,
            _ if !self.played && (broken || since > LOAD_PATIENCE) => {
                Phase::Failed("the TV can't play this file".into())
            }
            "TRANSITIONING" if self.played => Phase::Buffering,
            "TRANSITIONING" | "PLAYING" | "PAUSED_PLAYBACK" => Phase::Loading,
            _ if !self.played => match self.refusal.clone() {
                Some(refusal) if since > PLAY_PATIENCE => Phase::Failed(refusal),
                None if self.told.elapsed() > START => Phase::Failed("the TV can't play this file".into()),
                Some(_) => {
                    self.begin()?;
                    Phase::Loading
                }
                None => Phase::Loading,
            },
            _ if self.is_at_the_end() => Phase::Finished,
            _ if self.told.elapsed() < START / 2 => Phase::Buffering,
            _ => Phase::Stopped,
        };
        if matches!(phase, Phase::Playing | Phase::Paused) {
            self.played = true;
            let playing = phase == Phase::Playing;
            if self.starting && self.is_on_its_way(playing, time)? {
                phase = Phase::Loading;
            } else {
                // Somebody can have used the TV's own remote.
                if self.told.elapsed() > TRY {
                    self.playing = playing;
                }
                if let Some(time) = time {
                    (self.status.time, self.status.at) = (time, at);
                }
            }
        }
        self.status.phase = phase;
        Ok(())
    }

    /// Whether a device that says that it plays really does. VIDAA says so while it still loads, at the position where the last file was. Only a position that moves shows that it has begun.
    fn has_begun(&mut self, reported: Option<f64>) -> bool {
        let Some(time) = reported.filter(|_| self.services.is_vidaa && !self.played) else { return true };
        let lowest = self.lowest.map_or(time, |lowest| lowest.min(time));
        self.lowest = Some(lowest);
        time > lowest
    }

    /// The folder of the version with the wanted subtitles in the picture, if this device needs that.
    fn burnt<'a>(&self, source: &'a Source) -> Option<&'a String> {
        let shown = source.shown.and_then(|index| source.subtitles.get(index));
        shown.filter(|_| self.services.is_vidaa)?.burnt.as_ref()
    }

    /// Most devices count from where a converted version starts, but some read its timestamps, which are those of the file.
    fn in_the_file(&self, time: f64, at: Instant) -> f64 {
        let expected = self.status.time_at(at);
        if (time - expected).abs() < (time + self.offset - expected).abs() { time } else { time + self.offset }
    }

    /// Whether a device that has begun is not yet where it is to start, or does not yet play or pause there as wanted. Tells it so if necessary.
    fn is_on_its_way(&mut self, playing: bool, time: Option<f64>) -> Result<bool> {
        let there = |target: f64| time.is_some_and(|time| (target - NEAR..target + 3. * NEAR).contains(&time));
        if self.tries > 0 && self.seek.is_some_and(there) {
            (self.seek, self.tries) = (None, 0);
        }
        let done = self.seek.is_none() && playing == self.playing;
        if done || self.tries >= TRIES && self.told.elapsed() > TRY {
            (self.starting, self.seek, self.tries) = (false, None, 0);
            return Ok(false);
        }
        if self.tries == 0 || self.told.elapsed() > TRY {
            self.tries += 1;
            match self.seek {
                Some(time) => self.jump(time)?,
                None => self.resume()?,
            }
        }
        Ok(true)
    }

    fn is_at_the_end(&self) -> bool {
        let length = self.current.as_ref().and_then(|(source, ..)| source.duration);
        length.is_some_and(|length| self.status.time_at(Instant::now()) > length - LAST)
    }

    /// Jumps within a file whose size the device knows.
    fn jump(&mut self, time: f64) -> Result<()> {
        let arguments = format!("<Unit>REL_TIME</Unit><Target>{}</Target>", write_time(time));
        (self.status.time, self.status.at) = (time, Instant::now());
        let result = self.transport("Seek", &arguments);
        self.done(result)
    }
}

/// A device that says no, rather than one that says nothing.
#[derive(Debug)]
struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

impl Receiver for Renderer {
    fn local(&self) -> Ipv4Addr {
        self.local
    }

    fn clips(&self, source: &Source, base: &str) -> Vec<Clip> {
        // TVs play more than browsers, but not everything in a file they know. If this one does not start, the converted version follows.
        let known =
            |kind: &str| self.formats.is_empty() || self.formats.iter().any(|format| format == "*" || format == kind);
        let named = |kind: &'static str| {
            let others: &[&'static str] = match kind {
                "video/x-matroska" => &["video/x-mkv"],
                "video/x-msvideo" => &["video/avi", "video/x-avi", "video/divx"],
                "audio/mp4" => &["audio/x-m4a", "audio/m4a"],
                "audio/wav" => &["audio/x-wav"],
                "audio/flac" => &["audio/x-flac"],
                _ => &[],
            };
            [kind].iter().chain(others).copied().find(|kind| known(kind))
        };
        let burnt = self.burnt(source);
        let file = source.file.as_ref().and_then(|(path, kind)| {
            // Without a converted version, it is worth a try.
            let kind = named(kind).or(source.stream.is_none().then_some(*kind))?;
            let path = source.plain.as_ref().filter(|_| self.services.is_vidaa).unwrap_or(path);
            Some(Clip { form: Form::File, url: format!("{base}{path}"), kind })
        });
        let folder = burnt.or(source.stream.as_ref()).map(|path| format!("{base}{path}"));
        // shortcut: only devices that are known to play playlists get one and can jump in the converted version, add others once somebody has tried them.
        let playlist = folder.as_ref().filter(|_| self.services.is_vidaa).map(|folder| Clip {
            form: Form::Playlist,
            url: format!("{folder}index.m3u8"),
            kind: "application/vnd.apple.mpegurl",
        });
        let stream = folder.map(|url| Clip { form: Form::Endless, url, kind: "video/mpeg" });
        let mut clips: Vec<_> = file.into_iter().chain(playlist).chain(stream).collect();
        if burnt.is_some() && clips[0].form == Form::File {
            // Without the subtitles, it is better than nothing.
            clips.rotate_left(1);
        }
        clips
    }

    fn load(&mut self, source: &Source, clip: &Clip, base: &str, time: f64, playing: bool) -> Result<()> {
        let mut url = clip.url.clone();
        (self.offset, self.seek) = (0., (time > 1.).then_some(time));
        if clip.form == Form::Endless {
            let (first, start) = share::segment_at(time);
            url.push_str(&format!("from-{first}.ts"));
            (self.offset, self.seek) = (start, None);
        }
        (self.starting, self.playing, self.played, self.tries, self.refusal) = (true, playing, false, 0, None);
        self.lowest = None;
        (self.status.phase, self.status.time, self.status.at) = (Phase::Loading, time, Instant::now());
        let shown = source.shown.filter(|_| self.burnt(source).is_none());
        let shown = shown.and_then(|index| source.subtitles.get(index));
        let metadata = metadata(source, clip, &url, shown, base);
        self.current = Some((source.clone(), clip.clone(), base.to_owned()));
        // Some take nothing new while they play, others refuse to stop when they don't.
        let stopped = self.transport("Stop", "");
        self.done(stopped)?;
        let arguments = format!(
            "<CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>",
            escape(&url),
            escape(&metadata)
        );
        let result = self.transport("SetAVTransportURI", &arguments);
        self.loaded = Instant::now();
        if let Err(error) = &result
            && let Some(refusal) = error.downcast_ref::<Refused>()
        {
            self.status.phase = Phase::Failed(refusal.0.clone());
            return Ok(());
        }
        self.done(result)?;
        self.begin()?;
        self.polled = Instant::now();
        Ok(())
    }

    fn order(&mut self, order: Order) -> Result<()> {
        let master = |name, value: String| {
            format!("<InstanceID>0</InstanceID><Channel>Master</Channel><{name}>{value}</{name}>")
        };
        match order {
            Order::Play | Order::Pause | Order::Seek(_) if self.current.is_none() => Ok(()),
            Order::Play | Order::Pause => {
                self.playing = matches!(order, Order::Play);
                if !self.starting {
                    return self.resume();
                }
                // It is told as soon as it plays, and has got where it is to start.
                if self.seek.is_none() {
                    self.tries = 0;
                }
                Ok(())
            }
            Order::Seek(time) => match self.current.clone() {
                // Without a size, the device cannot jump.
                Some((source, clip, base)) if clip.form == Form::Endless => {
                    self.load(&source, &clip, &base, time, self.playing)
                }
                _ if self.starting => {
                    (self.seek, self.tries) = (Some(time), 0);
                    (self.status.time, self.status.at) = (time, Instant::now());
                    Ok(())
                }
                _ => self.jump(time),
            },
            Order::Volume(volume) => {
                let volume = (volume.clamp(0., 100.) / 100. * self.loudest).round();
                let Some(service) = &self.services.volume else { return Ok(()) };
                let result = self.ask(service, "SetVolume", &master("DesiredVolume", volume.to_string()));
                self.done(result)
            }
            Order::Mute(muted) => {
                let Some(service) = &self.services.volume else { return Ok(()) };
                let result = self.ask(service, "SetMute", &master("DesiredMute", u8::from(muted).to_string()));
                self.done(result)
            }
        }
    }

    fn show(&mut self, _: Option<usize>) -> Result<bool> {
        Ok(false)
    }

    fn listen(&mut self, time: Duration) -> Result<()> {
        thread::sleep(time);
        if self.polled.elapsed() < POLL {
            return Ok(());
        }
        self.polled = Instant::now();
        self.polls = self.polls.wrapping_add(1);
        if self.current.is_none() {
            return Ok(());
        }
        match self.poll() {
            Ok(()) => self.failures = 0,
            Err(error) => self.failed(&error)?,
        }
        if self.polls.is_multiple_of(2) {
            self.ask_volume();
        }
        Ok(())
    }

    fn status(&self) -> &Status {
        &self.status
    }

    fn stop(&mut self) -> Result<()> {
        if self.current.is_some() && self.status.phase != Phase::Stopped {
            let result = self.transport("Stop", "");
            self.done(result)?;
        }
        Ok(())
    }
}

/// What devices want to know about a file before they play it. Subtitles are in it twice, as no two makers agree on where they belong.
fn metadata(source: &Source, clip: &Clip, url: &str, shown: Option<&Text>, base: &str) -> String {
    let class = if source.is_video { "object.item.videoItem" } else { "object.item.audioItem.musicTrack" };
    let seekable = match clip.form {
        Form::File => "DLNA.ORG_OP=01;DLNA.ORG_CI=0",
        Form::Playlist => "DLNA.ORG_OP=01;DLNA.ORG_CI=1",
        Form::Endless => "DLNA.ORG_OP=00;DLNA.ORG_CI=1",
    };
    let duration = source
        .duration
        .filter(|_| clip.form != Form::Endless)
        .map(|duration| format!(" duration=\"{}\"", write_time(duration)));
    let subtitles = shown.map(|text| {
        let url = escape(&format!("{base}{}.srt", text.path));
        format!(
            "<res protocolInfo=\"http-get:*:text/srt:*\">{url}</res>\
             <sec:CaptionInfoEx sec:type=\"srt\">{url}</sec:CaptionInfoEx><sec:CaptionInfo sec:type=\"srt\">{url}</sec:CaptionInfo>"
        )
    });
    format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\" xmlns:sec=\"http://www.sec.co.kr/\">\
         <item id=\"0\" parentID=\"-1\" restricted=\"1\"><dc:title>{}</dc:title><upnp:class>{class}</upnp:class>\
         <res protocolInfo=\"http-get:*:{}:{seekable};{}\"{}>{}</res>{}</item></DIDL-Lite>",
        escape(&source.title),
        clip.kind,
        share::DLNA_FLAGS,
        duration.unwrap_or_default(),
        escape(url),
        subtitles.unwrap_or_default(),
    )
}

/// A time in seconds as `1:02:03.500`.
fn write_time(seconds: f64) -> String {
    let milliseconds = (seconds.max(0.) * 1000.).round() as u64;
    let (seconds, rest) = (milliseconds / 1000, milliseconds % 1000);
    format!("{}:{:02}:{:02}.{rest:03}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

fn read_time(text: &str) -> Option<f64> {
    text.trim().split(':').try_fold(0., |sum, part| Some(sum * 60. + part.parse::<f64>().ok()?))
}

/// The contents of all elements with a name, whatever their namespace. Elements of the same name within each other are not expected.
fn elements<'a>(xml: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> + Clone {
    let mut rest = xml;
    std::iter::from_fn(move || {
        loop {
            let start = rest.find('<')? + 1;
            let end = start + rest[start..].find('>')?;
            let tag = &rest[start..end];
            rest = &rest[end + 1..];
            let full = tag.split([' ', '\t', '\r', '\n', '/']).next()?;
            if full.rsplit(':').next() != Some(name) || tag.ends_with('/') || full.is_empty() {
                continue;
            }
            let is_end = |after: &str| after.starts_with(['>', ' ', '\t', '\r', '\n']);
            let ending = format!("</{full}");
            let close = rest.match_indices(&ending).find(|(at, _)| is_end(&rest[at + ending.len()..]))?.0;
            let content = &rest[..close];
            rest = &rest[close..];
            return Some(content);
        }
    })
}

fn element<'a>(xml: &'a str, name: &'a str) -> Option<&'a str> {
    elements(xml, name).next()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn unescape(text: &str) -> String {
    let known = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#39;", "'"), ("&amp;", "&")];
    known.iter().fold(text.trim().to_owned(), |text, (escaped, plain)| text.replace(escaped, plain))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_descriptions() {
        let xml = r#"<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device>
            <friendlyName>TV &amp; more</friendlyName><serviceList>
            <service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>rc</controlURL><SCPDURL>/rc.xml</SCPDURL></service>
            <service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><SCPDURL/><controlURL>/av?a=1&amp;b=2</controlURL></service>
            </serviceList></device></root>"#;
        let url = Url::parse("http://192.168.1.20:9197/dmr/desc.xml").unwrap();
        let (name, services) = read_description(xml, &url).unwrap();
        assert_eq!(name, "TV & more");
        assert_eq!(services.transport.0, "urn:schemas-upnp-org:service:AVTransport:1");
        assert_eq!(services.transport.1.path, "/av?a=1&b=2");
        assert_eq!(services.volume.unwrap().1.path, "/dmr/rc");
        assert_eq!(services.volume_limits.unwrap().path, "/rc.xml");
        assert_eq!(services.formats, None);
        assert!(read_description(&xml.replace("AVTransport", "Other"), &url).is_none());
        // Sonos speakers are a server as well, which comes first and plays nothing.
        let manager = |path| {
            format!(
                "<service><serviceType>urn:schemas-upnp-org:service:ConnectionManager:1</serviceType><controlURL>{path}</controlURL></service>"
            )
        };
        let both = xml.replacen(
            "<serviceList>",
            &format!("<serviceList>{}</serviceList><serviceList>{}", manager("/server"), manager("/player")),
            1,
        );
        assert_eq!(read_description(&both, &url).unwrap().1.formats.unwrap().1.path, "/player");
        assert!(read_description("<service", &url).is_none());
    }

    #[test]
    fn only_formats_that_come_by_http_count() {
        let sink = "http-get:*:audio/FLAC:*, http-get:*:video/mp4:DLNA.ORG_PN=X,x-rincon:*:*:*,rtsp-rtp-udp:*:video/mpeg:*,http-get,";
        assert_eq!(read_formats(sink), ["audio/flac", "video/mp4"]);
        assert!(read_formats("").is_empty());
    }

    #[test]
    fn finds_elements_whatever_their_namespace() {
        let xml = "<a:x id=\"1\">1</a:x><x/><xx>no</xx><x>2</x><x>open";
        assert_eq!(elements(xml, "x").collect::<Vec<_>>(), ["1", "2"]);
        assert_eq!(element("<<<>>", "x"), None);
    }

    #[test]
    fn times_go_both_ways() {
        assert_eq!(write_time(3723.5), "1:02:03.500");
        assert_eq!(write_time(59.9996), "0:01:00.000");
        for (text, time) in
            [("1:02:03.500", Some(3723.5)), ("00:00:07", Some(7.)), ("NOT_IMPLEMENTED", None), ("", None)]
        {
            assert_eq!(read_time(text), time, "{text}");
        }
    }

    #[test]
    fn nothing_in_a_title_ends_its_element() {
        let source = Source { title: "A <b> & \"c\"".into(), is_video: true, duration: Some(60.), ..Source::default() };
        let clip = Clip { form: Form::File, url: "http://1.2.3.4/a".into(), kind: "video/mp4" };
        let text = Text { path: "/s/1".into(), ..Text::default() };
        let metadata = metadata(&source, &clip, &clip.url, Some(&text), "http://1.2.3.4");
        assert_eq!(element(&metadata, "title").map(unescape).as_deref(), Some(&*source.title));
        assert!(metadata.contains("duration=\"0:01:00.000\"") && metadata.contains(">http://1.2.3.4/s/1.srt<"));
        assert_eq!(unescape(&escape("&lt; &amp;amp;")), "&lt; &amp;amp;");
    }
}
