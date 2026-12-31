//! TVs made up for tests: a Chromecast and a DLNA device on 127.0.0.1. They fetch what they are told to play and count the seconds, but show nothing.

#![allow(dead_code)]

use std::{
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use rustls::{ServerConfig, ServerConnection, StreamOwned, pki_types::PrivatePkcs8KeyDer};
use serde_json::{Value, json};

const TICK: Duration = Duration::from_millis(20);

/// What a TV does right now.
#[derive(Clone, Debug)]
pub struct Screen {
    /// Everything it was told and has fetched, as short lines.
    pub log: Vec<String>,
    pub url: Option<String>,
    pub state: &'static str,
    time: f64,
    since: Instant,
    pub length: f64,
    /// From 0 to 100.
    pub volume: f64,
    pub muted: bool,
    /// The addresses of the subtitles it knows, and the number of the one that is on.
    pub subtitles: Vec<String>,
    pub shown: Option<usize>,
    /// Refuses files whose type has this in it.
    pub refuses: String,
    /// As slow and choosy as real DLNA TVs: it takes 5 s for a new file, refuses to play for 2 s more and to jump once, says that it is paused when it begins, and reads the position from the timestamps of a converted file.
    pub fussy: bool,
    /// Starts its player without saying which request that answers.
    pub vague: bool,
    /// As a DLNA TV by Hisense: it plays HLS without saying so and shows no subtitles. While it loads, it says that it plays where it was in the last file, and ignores jumps.
    pub vidaa: bool,
    /// How long it takes to load.
    pub slow: Duration,
    /// Where it was in the last file.
    old: f64,
    ready: Instant,
    jumps: u32,
    media: i64,
    /// A Chromecast says why it is idle.
    reason: Option<&'static str>,
    /// Counts what has to be reported.
    version: u64,
}

impl Screen {
    pub fn time(&self) -> f64 {
        let passed = if self.state == "PLAYING" { self.since.elapsed().as_secs_f64() } else { 0. };
        (self.time + passed).min(self.length)
    }

    pub fn set(&mut self, state: &'static str, time: f64) {
        (self.time, self.since, self.state) = (time, Instant::now(), state);
        self.version += 1;
    }

    /// As somebody with the TV's own remote would.
    pub fn remote(&mut self, state: &'static str) {
        let time = self.time();
        self.reason = (state == "IDLE").then_some("CANCELLED");
        self.set(state, time);
    }

    pub fn set_volume(&mut self, volume: f64) {
        self.volume = volume;
        self.version += 1;
    }

    pub fn has(&self, line: &str) -> usize {
        self.log.iter().filter(|known| known.contains(line)).count()
    }

    fn is_behind(&self) -> bool {
        self.vidaa && self.state == "TRANSITIONING"
    }

    fn note(&mut self, line: impl Into<String>) {
        let line = line.into();
        if std::env::var_os("TV_PRINT").is_some() {
            println!("{line}");
        }
        self.log.push(line);
    }
}

#[derive(Clone)]
pub struct Tv {
    screen: Arc<Mutex<Screen>>,
    /// Pulls the plug.
    gone: Arc<AtomicBool>,
    pub address: SocketAddrV4,
}

impl Drop for Tv {
    fn drop(&mut self) {
        // The threads hold copies without this one's right to end them.
        if Arc::strong_count(&self.gone) <= 2 {
            self.unplug();
        }
    }
}

impl Tv {
    fn new(address: SocketAddrV4) -> Self {
        let screen = Screen {
            log: Vec::new(),
            url: None,
            state: "IDLE",
            time: 0.,
            since: Instant::now(),
            length: f64::MAX,
            volume: 40.,
            muted: false,
            subtitles: Vec::new(),
            shown: None,
            refuses: "nothing".into(),
            fussy: false,
            vague: false,
            vidaa: false,
            slow: Duration::ZERO,
            old: 0.,
            ready: Instant::now(),
            jumps: 0,
            media: 0,
            reason: None,
            version: 0,
        };
        Self { screen: Arc::new(Mutex::new(screen)), gone: Arc::default(), address }
    }

    pub fn screen(&self) -> MutexGuard<'_, Screen> {
        self.screen.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn unplug(&self) {
        self.gone.store(true, Ordering::Relaxed);
    }

    fn is_gone(&self) -> bool {
        self.gone.load(Ordering::Relaxed)
    }

    /// Waits until something is true, and says what the TV did if it never is.
    pub fn wait(&self, what: &str, is_true: impl Fn(&Screen) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !is_true(&self.screen()) {
            assert!(Instant::now() < end, "{what}: {:#?}", self.screen());
            thread::sleep(TICK);
        }
    }

    /// Fetches something and returns its status, headers and the first part of the content.
    fn fetch(&self, url: &str, headers: &str) -> (u16, String, Vec<u8>) {
        let rest = url.strip_prefix("http://").unwrap();
        let (host, path) = rest.split_at(rest.find('/').unwrap());
        assert!(host.starts_with("127.0.0.1:"), "{url}");
        let mut stream = TcpStream::connect(host).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n{headers}\r\n").unwrap();
        let mut received = Vec::new();
        let _ = stream.take(300_000).read_to_end(&mut received);
        let end = received.windows(4).position(|window| window == b"\r\n\r\n").unwrap_or(0);
        let head = String::from_utf8_lossy(&received[..end]).into_owned();
        let status = head.split(' ').nth(1).and_then(|status| status.parse().ok()).unwrap_or(0);
        self.screen().note(format!("fetch {status} {path}"));
        (status, head.to_lowercase(), received.split_off((end + 4).min(received.len())))
    }

    /// Loads something in the background and starts to play it if there is something to play.
    fn play(
        &self,
        url: String,
        kind: &str,
        time: f64,
        playing: bool,
        needs_cors: bool,
        done: impl FnOnce(bool) + Send + 'static,
    ) {
        let refused = [kind, &url].iter().any(|text| text.contains(&self.screen().refuses));
        let tv = self.clone();
        thread::spawn(move || {
            let slow = tv.screen().slow;
            thread::sleep(slow);
            let mut ok = !refused;
            let mut fetch = |url: &str| {
                let (status, head, body) = tv
                    .fetch(url, "Range: bytes=0-200000\r\ngetcontentFeatures.dlna.org: 1\r\ngetCaptionInfo.sec: 1\r\n");
                ok &= (200..300).contains(&status) && (!needs_cors || head.contains("access-control-allow-origin: *"));
                body
            };
            if !refused {
                let body = fetch(&url);
                if url.ends_with(".m3u8") {
                    let list = String::from_utf8(body).unwrap();
                    let segments: Vec<_> = list.lines().filter(|line| line.ends_with(".ts")).collect();
                    let wanted = segments.get((time / 1.92) as usize).or(segments.last());
                    if let Some(wanted) = wanted {
                        let segment = fetch(&url.replace("index.m3u8", wanted));
                        assert_eq!(segment.first(), Some(&0x47), "a transport stream");
                    }
                } else if url.ends_with(".ts") && body != b"Not found" {
                    assert_eq!(body.first(), Some(&0x47), "a transport stream");
                }
                let subtitles = tv.screen().subtitles.clone();
                subtitles.iter().for_each(|url| drop(fetch(url)));
            }
            {
                let mut screen = tv.screen();
                if screen.url.as_ref() == Some(&url) {
                    screen.reason = (!ok).then_some("ERROR");
                    screen.set(
                        if !ok {
                            "IDLE"
                        } else if playing {
                            "PLAYING"
                        } else {
                            "PAUSED"
                        },
                        time,
                    );
                }
            }
            done(ok);
        });
    }

    /// Ends what has come to its end.
    fn tick(&self) {
        let mut screen = self.screen();
        if screen.state == "PLAYING" && screen.time() >= screen.length {
            screen.reason = Some("FINISHED");
            let length = screen.length;
            screen.set("IDLE", length);
            screen.note("finished");
        }
    }
}

// Chromecast

/// Listens at a free port.
pub fn chromecast() -> Tv {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let std::net::SocketAddr::V4(address) = listener.local_addr().unwrap() else { unreachable!() };
    listener.set_nonblocking(true).unwrap();
    let tv = Tv::new(address);
    let shared = tv.clone();
    let key = rcgen::generate_simple_self_signed(["tv".to_owned()]).unwrap();
    let private = PrivatePkcs8KeyDer::from(key.signing_key.serialize_der());
    #[allow(deprecated, reason = "a test needs no protection against quantum computers")]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    // Real ones speak TLS 1.2.
    let config =
        ServerConfig::builder_with_provider(provider).with_protocol_versions(&[&rustls::version::TLS12]).unwrap();
    let config = config.with_no_client_auth().with_single_cert(vec![key.cert.der().clone()], private.into()).unwrap();
    let config = Arc::new(config);
    thread::spawn(move || {
        while !shared.is_gone() {
            shared.tick();
            match listener.accept() {
                Ok((stream, _)) => {
                    let (tv, config) = (shared.clone(), config.clone());
                    thread::spawn(move || {
                        stream.set_nonblocking(false).unwrap();
                        let connection = ServerConnection::new(config).unwrap();
                        let mut sender = Sender { tv, stream: StreamOwned::new(connection, stream), launched: false };
                        if let Err(error) = sender.serve() {
                            println!("the Chromecast's connection broke off: {error}");
                        }
                    });
                }
                Err(_) => thread::sleep(TICK),
            }
        }
    });
    tv
}

/// The app, as the Chromecast sees it.
struct Sender {
    tv: Tv,
    stream: StreamOwned<ServerConnection, TcpStream>,
    launched: bool,
}

const RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const MEDIA: &str = "urn:x-cast:com.google.cast.media";

impl Sender {
    fn serve(&mut self) -> std::io::Result<()> {
        let mut received = Vec::new();
        let answers = Arc::new(Mutex::new(Vec::new()));
        let (mut version, mut pinged) = (0, Instant::now());
        while !self.tv.is_gone() {
            let mut chunk = [0; 4096];
            // A read timeout sometimes ends with error 997 in Windows, and the connection is of no use after it.
            self.stream.sock.set_nonblocking(true)?;
            let read = self.stream.read(&mut chunk);
            self.stream.sock.set_nonblocking(false)?;
            match read {
                Ok(0) => return Ok(()),
                Ok(length) => received.extend_from_slice(&chunk[..length]),
                Err(error) if error.kind() == ErrorKind::WouldBlock => thread::sleep(TICK),
                Err(error) => return Err(error),
            }
            while received.len() >= 4 {
                let length = u32::from_be_bytes(received[..4].try_into().unwrap()) as usize;
                if received.len() < 4 + length {
                    break;
                }
                let message: Vec<_> = received.drain(..4 + length).skip(4).collect();
                self.answer(&message, &answers)?;
            }
            let waiting: Vec<(u64, bool)> = answers.lock().unwrap().drain(..).collect();
            for (request, ok) in waiting {
                if ok {
                    self.media(request)?;
                } else {
                    self.send(
                        "web-1",
                        MEDIA,
                        &json!({ "type": "LOAD_FAILED", "requestId": request, "detailedErrorCode": 104 }),
                    )?;
                }
            }
            let now = self.tv.screen().version;
            if self.launched && now != version {
                version = now;
                self.media(0)?;
                self.device(0)?;
            }
            if pinged.elapsed() > Duration::from_secs(5) {
                pinged = Instant::now();
                self.send("receiver-0", "urn:x-cast:com.google.cast.tp.heartbeat", &json!({ "type": "PING" }))?;
            }
        }
        // Without a goodbye, as when somebody pulls the plug.
        thread::sleep(Duration::from_secs(1));
        Ok(())
    }

    fn answer(&mut self, message: &[u8], answers: &Arc<Mutex<Vec<(u64, bool)>>>) -> std::io::Result<()> {
        let texts = texts(message);
        let [to, namespace, content] = [&texts[&3], &texts[&4], &texts[&6]];
        let content: Value = serde_json::from_str(content).unwrap();
        let request = content["requestId"].as_u64().unwrap_or(0);
        let kind = content["type"].as_str().unwrap().to_owned();
        if !["PING", "PONG", "GET_STATUS"].contains(&&*kind) {
            self.tv.screen().note(format!("{kind} {to}"));
        }
        let number = |name: &str| content[name].as_f64();
        let time = self.tv.screen().time();
        match (&**namespace, &*kind) {
            (_, "PING") => self.send(to, namespace, &json!({ "type": "PONG" }))?,
            (RECEIVER, "LAUNCH") => {
                assert_eq!(content["appId"], "CC1AD845");
                // Until then, a device can still talk about a player that is about to end.
                self.receiver(0, &json!([{ "appId": "CC1AD845", "sessionId": "s0", "transportId": "web-0" }]))?;
                self.launched = true;
                let request = if self.tv.screen().vague { 0 } else { request };
                self.device(request)?;
            }
            (RECEIVER, "STOP") => {
                self.launched = false;
                self.tv.screen().remote("IDLE");
                self.device(request)?;
            }
            (RECEIVER, "SET_VOLUME") => {
                let mut screen = self.tv.screen();
                if let Some(level) = content["volume"]["level"].as_f64() {
                    screen.set_volume((level * 100.).round());
                }
                screen.muted = content["volume"]["muted"].as_bool().unwrap_or(screen.muted);
                drop(screen);
                self.device(request)?;
            }
            (RECEIVER, _) => self.device(request)?,
            (MEDIA, "LOAD") => {
                let media = &content["media"];
                let url = media["contentId"].as_str().unwrap().to_owned();
                let tracks = media["tracks"].as_array().unwrap();
                let mut screen = self.tv.screen();
                screen.media += 1;
                screen.url = Some(url.clone());
                screen.length = media["duration"].as_f64().unwrap_or(f64::MAX);
                screen.subtitles =
                    tracks.iter().map(|track| track["trackContentId"].as_str().unwrap().into()).collect();
                screen.shown = content["activeTrackIds"][0].as_u64().map(|id| id as usize - 1);
                (screen.time, screen.state, screen.reason) = (0., "BUFFERING", None);
                drop(screen);
                let answers = answers.clone();
                let done = move |ok| answers.lock().unwrap().push((request, ok));
                let playing = content["autoplay"].as_bool().unwrap();
                self.tv.play(
                    url,
                    media["contentType"].as_str().unwrap(),
                    number("currentTime").unwrap(),
                    playing,
                    true,
                    done,
                );
            }
            (MEDIA, "EDIT_TRACKS_INFO") => {
                self.tv.screen().shown = content["activeTrackIds"][0].as_u64().map(|id| id as usize - 1);
                self.media(request)?;
            }
            (MEDIA, "PLAY") => self.tv.screen().set("PLAYING", time),
            (MEDIA, "PAUSE") => self.tv.screen().set("PAUSED", time),
            (MEDIA, "SEEK") => {
                let state = self.tv.screen().state;
                self.tv.screen().set(state, number("currentTime").unwrap());
            }
            (MEDIA, _) => self.media(request)?,
            _ => {}
        }
        Ok(())
    }

    fn device(&mut self, request: u64) -> std::io::Result<()> {
        let app = json!({ "appId": "CC1AD845", "sessionId": "s1", "transportId": "web-1" });
        self.receiver(request, &if self.launched { json!([app]) } else { json!([]) })
    }

    fn receiver(&mut self, request: u64, apps: &Value) -> std::io::Result<()> {
        let Screen { volume, muted, .. } = self.tv.screen().clone();
        let status = json!({ "applications": apps, "volume": { "level": volume / 100., "muted": muted } });
        self.send("receiver-0", RECEIVER, &json!({ "type": "RECEIVER_STATUS", "requestId": request, "status": status }))
    }

    fn media(&mut self, request: u64) -> std::io::Result<()> {
        let screen = self.tv.screen().clone();
        let mut status = json!([]);
        if screen.url.is_some() {
            status =
                json!([{ "mediaSessionId": screen.media, "playerState": screen.state, "currentTime": screen.time() }]);
            if let Some(reason) = screen.reason {
                status[0]["idleReason"] = reason.into();
            }
        }
        self.send("web-1", MEDIA, &json!({ "type": "MEDIA_STATUS", "requestId": request, "status": status }))
    }

    fn send(&mut self, from: &str, namespace: &str, content: &Value) -> std::io::Result<()> {
        let mut message = vec![8, 0, 40, 0];
        for (field, text) in [(2, from), (3, "*"), (4, namespace), (6, &content.to_string())] {
            message.push(field << 3 | 2);
            assert!(text.len() < 1 << 14);
            message.extend_from_slice(&[text.len() as u8 | 0x80, (text.len() >> 7) as u8]);
            message.extend_from_slice(text.as_bytes());
        }
        self.stream.write_all(&(message.len() as u32).to_be_bytes())?;
        self.stream.write_all(&message)?;
        self.stream.flush()
    }
}

/// The texts of a protobuf message by their fields.
fn texts(mut message: &[u8]) -> std::collections::HashMap<u8, String> {
    let mut texts = std::collections::HashMap::new();
    let number = |message: &mut &[u8]| {
        let (mut number, mut shift) = (0_usize, 0);
        loop {
            let byte = message[0];
            *message = &message[1..];
            number |= usize::from(byte & 0x7F) << shift;
            shift += 7;
            if byte < 0x80 {
                return number;
            }
        }
    };
    while !message.is_empty() {
        let tag = number(&mut message);
        let length = number(&mut message);
        if tag & 7 == 2 {
            texts.insert((tag >> 3) as u8, String::from_utf8(message[..length].to_vec()).unwrap());
            message = &message[length..];
        }
    }
    texts
}

// DLNA

const DESCRIPTION: &str = r#"<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device><friendlyName>Bedroom &amp; TV</friendlyName><serviceList>
<service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><SCPDURL>/av.xml</SCPDURL><controlURL>/av</controlURL></service>
<service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><SCPDURL>/volume.xml</SCPDURL><controlURL>/volume</controlURL></service>
<service><serviceType>urn:schemas-upnp-org:service:ConnectionManager:1</serviceType><SCPDURL>/cm.xml</SCPDURL><controlURL>/formats</controlURL></service>
</serviceList></device></root>"#;
/// This one counts its volume up to 50.
const VOLUME: &str = "<scpd><serviceStateTable><stateVariable><name>Mute</name></stateVariable><stateVariable><name>Volume</name><allowedValueRange><minimum>0</minimum><maximum>50</maximum></allowedValueRange></stateVariable></serviceStateTable></scpd>";

/// Listens at a free port. `formats` are the types it says it plays.
pub fn dlna(formats: &'static str) -> Tv {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let std::net::SocketAddr::V4(address) = listener.local_addr().unwrap() else { unreachable!() };
    listener.set_nonblocking(true).unwrap();
    let tv = Tv::new(address);
    let shared = tv.clone();
    thread::spawn(move || {
        while !shared.is_gone() {
            shared.tick();
            match listener.accept() {
                Ok((stream, _)) => {
                    let tv = shared.clone();
                    thread::spawn(move || {
                        stream.set_nonblocking(false).unwrap();
                        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                        answer_soap(&tv, stream, formats);
                    });
                }
                Err(_) => thread::sleep(TICK),
            }
        }
    });
    tv
}

fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let start = xml.find(&format!("<{name}>"))? + name.len() + 2;
    Some(&xml[start..start + xml[start..].find(&format!("</{name}>"))?])
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
}

fn refusal(status: &mut u32) -> String {
    *status = 500;
    "<errorCode>701</errorCode><errorDescription>Transition not available</errorDescription>".into()
}

fn answer_soap(tv: &Tv, mut stream: TcpStream, formats: &str) {
    let mut received = String::new();
    let mut chunk = [0; 4096];
    let body = loop {
        let Ok(length @ 1..) = stream.read(&mut chunk) else { return };
        received.push_str(str::from_utf8(&chunk[..length]).unwrap());
        let Some((head, body)) = received.split_once("\r\n\r\n") else { continue };
        let length = head.lines().find_map(|line| line.strip_prefix("Content-Length: ")).unwrap();
        if body.len() == length.parse::<usize>().unwrap() {
            break body.to_owned();
        }
    };
    let path = received.split(' ').nth(1).unwrap();
    let action = body.split("<u:").nth(1).and_then(|rest| rest.split(' ').next()).unwrap_or_default();
    if !action.is_empty() && !action.starts_with("Get") {
        tv.screen().note(action);
    }
    let time = tv.screen().time();
    let clock = |time: f64| format!("{}:{:02}:{:02}", time as u64 / 3600, time as u64 / 60 % 60, time as u64 % 60);
    let mut status = 200;
    let answer = match (path, action) {
        ("/description.xml", _) if tv.screen().vidaa => DESCRIPTION.replace(
            "<serviceList>",
            "<modelDescription>#CAP# region=0 vidaa_support=1</modelDescription><serviceList>",
        ),
        ("/description.xml", _) => DESCRIPTION.into(),
        ("/volume.xml", _) => VOLUME.into(),
        (_, "GetProtocolInfo") => {
            let formats: Vec<_> = formats.split(' ').map(|format| format!("http-get:*:{format}:*")).collect();
            format!("<Sink>{}</Sink>", formats.join(","))
        }
        (_, "GetVolume") => format!("<CurrentVolume>{}</CurrentVolume>", tv.screen().volume / 2.),
        (_, "GetMute") => format!("<CurrentMute>{}</CurrentMute>", u8::from(tv.screen().muted)),
        (_, "SetVolume") => {
            let volume = element(&body, "DesiredVolume").unwrap().parse::<f64>().unwrap() * 2.;
            tv.screen().set_volume(volume);
            String::new()
        }
        (_, "SetMute") => {
            tv.screen().muted = element(&body, "DesiredMute") == Some("1");
            String::new()
        }
        (_, "SetAVTransportURI") => {
            let url = unescape(element(&body, "CurrentURI").unwrap());
            if tv.screen().fussy {
                thread::sleep(Duration::from_secs(5));
                let mut screen = tv.screen();
                (screen.ready, screen.jumps) = (Instant::now() + Duration::from_secs(2), 0);
            }
            let metadata = unescape(element(&body, "CurrentURIMetaData").unwrap());
            let kind = metadata.split("http-get:*:").nth(1).unwrap().split(':').next().unwrap().to_owned();
            let mut screen = tv.screen();
            let line = format!("type {kind}");
            screen.note(line);
            screen.subtitles = metadata
                .split("text/srt:*\">")
                .nth(1)
                .map(|rest| rest.split('<').next().unwrap().to_owned())
                .into_iter()
                .filter(|_| !screen.vidaa)
                .collect();
            screen.url = Some(url);
            screen.reason = None;
            screen.set("STOPPED", 0.);
            String::new()
        }
        (_, "Play") if tv.screen().ready <= Instant::now() => {
            let Screen { state, url, .. } = tv.screen().clone();
            if state == "PAUSED" || state == "PLAYING" {
                tv.screen().set("PLAYING", time);
            } else {
                tv.screen().set("TRANSITIONING", 0.);
                let kind = tv
                    .screen()
                    .log
                    .iter()
                    .rev()
                    .find_map(|line| line.strip_prefix("type ").map(str::to_owned))
                    .unwrap();
                tv.play(url.unwrap(), &kind, 0., true, false, |_| {});
            }
            String::new()
        }
        (_, "Pause") if tv.screen().state == "PLAYING" => {
            tv.screen().set("PAUSED", time);
            String::new()
        }
        (_, "Seek") if tv.screen().fussy && tv.screen().jumps == 0 => {
            tv.screen().jumps = 1;
            refusal(&mut status)
        }
        (_, "Seek") if tv.screen().is_behind() => String::new(),
        (_, "Seek") if ["PLAYING", "PAUSED"].contains(&tv.screen().state) => {
            let target = element(&body, "Target")
                .unwrap()
                .split(':')
                .fold(0., |sum, part| sum * 60. + part.parse::<f64>().unwrap());
            let state = tv.screen().state;
            tv.screen().set(state, target);
            let Screen { url, vidaa, .. } = tv.screen().clone();
            if let Some(url) = url.filter(|url| vidaa && url.ends_with(".m3u8")) {
                let tv = tv.clone();
                thread::spawn(move || {
                    tv.fetch(&url, "");
                    tv.fetch(&url.replace("index.m3u8", &format!("{}.ts", (target / 1.92) as u32)), "");
                });
            }
            String::new()
        }
        (_, "Stop") => {
            tv.screen().old = time;
            tv.screen().set("IDLE", 0.);
            String::new()
        }
        (_, "GetTransportInfo") => {
            let Screen { fussy, jumps, since, state, .. } = tv.screen().clone();
            let state = match state {
                _ if tv.screen().is_behind() => "PLAYING",
                "PLAYING" if fussy && jumps == 0 && since.elapsed() < Duration::from_millis(1500) => "PAUSED_PLAYBACK",
                "PAUSED" => "PAUSED_PLAYBACK",
                "IDLE" => "STOPPED",
                state => state,
            };
            let broken = if tv.screen().reason == Some("ERROR") { "ERROR_OCCURRED" } else { "OK" };
            format!(
                "<CurrentTransportState>{state}</CurrentTransportState><CurrentTransportStatus>{broken}</CurrentTransportStatus>"
            )
        }
        (_, "GetPositionInfo") => {
            let Screen { url, fussy, old, .. } = tv.screen().clone();
            let time = if tv.screen().is_behind() { old } else { time };
            let first =
                url.as_deref().and_then(|url| url.split("/from-").nth(1)?.strip_suffix(".ts")?.parse::<f64>().ok());
            format!("<RelTime>{}</RelTime>", clock(time + first.filter(|_| fussy).unwrap_or_default() * 1.92))
        }
        _ => refusal(&mut status),
    };
    let answer = if path.ends_with(".xml") {
        answer
    } else {
        format!(
            "<s:Envelope xmlns:s=\"x\"><s:Body><u:Response xmlns:u=\"y\">{answer}</u:Response></s:Body></s:Envelope>"
        )
    };
    let _ = write!(stream, "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\n\r\n{answer}", answer.len());
}

// Discovery

/// Answers whoever looks for devices, and returns the two ports to ask at. With 0, they are free ones.
pub fn announce(chromecast: Option<&Tv>, dlna: Option<&Tv>, ports: (u16, u16)) -> (u16, u16) {
    let bind = |port| UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
    let (mdns, ssdp) = (bind(ports.0), bind(ports.1));
    let ports = (mdns.local_addr().unwrap().port(), ssdp.local_addr().unwrap().port());
    let texts = ["id=1", "ca=4101", "fn=Living room"];
    let port = chromecast.map(|tv| tv.address.port());
    thread::spawn(move || {
        let mut packet = [0; 2000];
        while let Ok((length, sender)) = mdns.recv_from(&mut packet) {
            let Some(port) = port else { continue };
            assert!(packet[..length].windows(11).any(|window| window == b"_googlecast"));
            let service = b"\x05tv-01\x0B_googlecast\x04_tcp\x05local\0";
            let mut answer = vec![0, 0, 0x84, 0, 0, 0, 0, 2, 0, 0, 0, 0];
            answer.extend_from_slice(service);
            answer.extend_from_slice(&[0, 33, 0, 1, 0, 0, 0, 120, 0, 8, 0, 0, 0, 0]);
            answer.extend_from_slice(&port.to_be_bytes());
            answer.extend_from_slice(b"\x01a\0".get(..2).unwrap());
            let texts: Vec<_> = texts.iter().flat_map(|text| [&[text.len() as u8], text.as_bytes()].concat()).collect();
            answer.extend_from_slice(service);
            answer.extend_from_slice(&[0, 16, 0, 1, 0, 0, 0, 120, 0, texts.len() as u8]);
            answer.extend_from_slice(&texts);
            mdns.send_to(&answer, sender).unwrap();
        }
    });
    let port = dlna.map(|tv| tv.address.port());
    thread::spawn(move || {
        let mut packet = [0; 2000];
        while let Ok((length, sender)) = ssdp.recv_from(&mut packet) {
            assert!(packet[..length].starts_with(b"M-SEARCH * HTTP/1.1\r\n"));
            let Some(port) = port else { continue };
            let answer =
                format!("HTTP/1.1 200 OK\r\nST: x\r\nLOCATION: http://127.0.0.1:{port}/description.xml\r\n\r\n");
            ssdp.send_to(answer.as_bytes(), sender).unwrap();
        }
    });
    ports
}
