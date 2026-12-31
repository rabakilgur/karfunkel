//! Google's Cast protocol: JSON in small protobuf messages over TLS, for the player that every Chromecast has.

use std::{
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use schannel::{
    schannel_cred::{Direction, SchannelCred},
    tls_stream::{self, TlsStream},
};
use serde_json::{Value, json};

use super::{Clip, Form, Order, Phase, Receiver, Source, Status, network::Network};

/// Google's own player for videos.
const PLAYER: &str = "CC1AD845";
const DEVICE: &str = "receiver-0";
const SENDER: &str = "sender-0";

const CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
const HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const MEDIA: &str = "urn:x-cast:com.google.cast.media";

const START: Duration = Duration::from_secs(20);
/// How long it may take until it says which player it has started.
const LAUNCH: Duration = Duration::from_secs(5);
/// How long it may take until it says whether it can play something.
const LOAD: Duration = Duration::from_secs(45);
const PING: Duration = Duration::from_secs(5);
/// How long the device may say nothing at all.
const SILENCE: Duration = Duration::from_secs(16);
/// The protocol allows no more.
const MAX_MESSAGE: usize = 64 * 1024;

pub struct Chromecast {
    stream: TlsStream<TcpStream>,
    local: Ipv4Addr,
    received: Vec<u8>,
    requests: u64,
    heard: Instant,
    pinged: Instant,
    /// The request to start the player, until it is answered. Before that, the device may still talk about one that is about to end.
    launch: Option<u64>,
    /// The running player: its session, and where to send it messages.
    player: Option<(String, String)>,
    /// What it plays.
    media: Option<i64>,
    /// The request to load the next one, and what played before.
    loading: Option<(u64, Option<i64>)>,
    loaded: Instant,
    status: Status,
}

impl Chromecast {
    pub fn connect(network: Network, address: SocketAddrV4) -> Result<Self> {
        let stream = network.connect(address).context("the TV does not answer")?;
        let local = match stream.local_addr()? {
            std::net::SocketAddr::V4(local) => *local.ip(),
            std::net::SocketAddr::V6(_) => bail!("the TV has no usable address"),
        };
        let credentials = SchannelCred::builder().acquire(Direction::Outbound)?;
        // Every device has made its own certificate, so there is nothing to compare it with.
        let mut builder = tls_stream::Builder::new();
        let connected = builder.verify_callback(|_| Ok(())).connect(credentials, stream);
        let stream =
            connected.map_err(|error| anyhow!("{error:?}").context("the TV answers with something unknown"))?;
        let now = Instant::now();
        let mut device = Self {
            stream,
            local,
            received: Vec::new(),
            requests: 0,
            heard: now,
            pinged: now,
            launch: None,
            player: None,
            media: None,
            loading: None,
            loaded: now,
            status: Status::new(),
        };
        device.send(CONNECTION, DEVICE, &json!({ "type": "CONNECT" })).context("the TV does not answer")?;
        let launch = json!({ "type": "LAUNCH", "appId": PLAYER });
        device.launch = Some(device.request(RECEIVER, DEVICE, launch).context("the TV does not answer")?);
        while device.player.is_none() {
            ensure!(now.elapsed() < START, "the TV does not start its player");
            // Not every device may answer the request itself. Any other player has had the time to end by now.
            if device.launch.is_some() && now.elapsed() > LAUNCH {
                device.launch = None;
                device.request(RECEIVER, DEVICE, json!({ "type": "GET_STATUS" }))?;
            }
            device.listen(Duration::from_millis(100)).context("the TV does not start its player")?;
            if let Phase::Failed(reason) = &device.status.phase {
                return Err(anyhow!(reason.clone()).context("the TV does not start its player"));
            }
        }
        Ok(device)
    }

    fn request(&mut self, namespace: &str, to: &str, mut message: Value) -> Result<u64> {
        self.requests += 1;
        message["requestId"] = self.requests.into();
        self.send(namespace, to, &message)?;
        Ok(self.requests)
    }

    /// Sends something about what plays. Without that there is nothing to say.
    fn control(&mut self, kind: &str, mut message: Value) -> Result<()> {
        let (Some((_, player)), Some(media)) = (self.player.clone(), self.media) else { return Ok(()) };
        message["type"] = kind.into();
        message["mediaSessionId"] = media.into();
        self.request(MEDIA, &player, message).map(drop)
    }

    fn send(&mut self, namespace: &str, to: &str, message: &Value) -> Result<()> {
        let message = Message { from: SENDER, to, namespace, text: &message.to_string() }.encode();
        self.stream.write_all(&(message.len() as u32).to_be_bytes())?;
        self.stream.write_all(&message)?;
        self.stream.flush()?;
        Ok(())
    }

    /// Takes over what has arrived, and says whether that was anything.
    fn read(&mut self) -> Result<bool> {
        let before = self.received.len();
        let mut chunk = [0; 8192];
        while self.received.len() <= MAX_MESSAGE {
            let read = self.stream.read(&mut chunk);
            let any = self.received.len() > before;
            match read {
                Ok(length @ 1..) => self.received.extend_from_slice(&chunk[..length]),
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                // The last messages before the end count as well. It is still there the next time.
                _ if any => break,
                Ok(_) => bail!("the TV has ended the connection"),
                Err(error) => return Err(error.into()),
            }
        }
        Ok(self.received.len() > before)
    }

    /// Takes the next whole message out of what has arrived.
    fn next_message(&mut self) -> Result<Option<Vec<u8>>> {
        let Some((length, rest)) = self.received.split_first_chunk() else { return Ok(None) };
        let length = u32::from_be_bytes(*length) as usize;
        ensure!(length <= MAX_MESSAGE, "the TV sends something else");
        if rest.len() < length {
            return Ok(None);
        }
        let message = rest[..length].to_vec();
        self.received.drain(..4 + length);
        Ok(Some(message))
    }

    fn receive(&mut self, message: &[u8]) -> Result<()> {
        // Binary messages are only for proving that a device is one of Google's.
        let Some(message) = Message::decode(message) else { return Ok(()) };
        let Ok(content) = serde_json::from_str::<Value>(message.text) else { return Ok(()) };
        let from_player = self.player.as_ref().is_some_and(|(_, player)| player == message.from);
        match (message.namespace, content["type"].as_str().unwrap_or_default()) {
            (HEARTBEAT, "PING") => self.send(HEARTBEAT, message.from, &json!({ "type": "PONG" }))?,
            (CONNECTION, "CLOSE") if from_player => self.status.phase = Phase::Stopped,
            (CONNECTION, "CLOSE") if message.from == DEVICE => bail!("the TV has ended the connection"),
            (RECEIVER, "RECEIVER_STATUS") => {
                self.launch = self.launch.filter(|request| content["requestId"].as_u64() != Some(*request));
                self.device_changed(&content["status"])?;
            }
            (RECEIVER, "LAUNCH_ERROR") => {
                self.status.phase = Phase::Failed(content["reason"].as_str().unwrap_or("unknown").to_owned());
            }
            (MEDIA, "MEDIA_STATUS") if from_player => {
                // With the answer to the request, everything about the new one counts.
                self.loading = self.loading.filter(|(request, _)| content["requestId"].as_u64() != Some(*request));
                for media in content["status"].as_array().into_iter().flatten() {
                    self.media_changed(media);
                }
            }
            (MEDIA, "LOAD_FAILED" | "LOAD_CANCELLED" | "INVALID_REQUEST")
                if self.loading.is_some_and(|(request, _)| content["requestId"].as_u64() == Some(request)) =>
            {
                self.fail(&content);
            }
            _ => {}
        }
        Ok(())
    }

    fn fail(&mut self, content: &Value) {
        self.loading = None;
        let code = content["detailedErrorCode"].as_i64().map(|code| format!(" ({code})")).unwrap_or_default();
        self.status.phase = Phase::Failed(format!("the TV can't play this file{code}"));
    }

    fn device_changed(&mut self, status: &Value) -> Result<()> {
        self.status.volume = status["volume"]["level"].as_f64().map(|level| level * 100.).or(self.status.volume);
        self.status.muted = status["volume"]["muted"].as_bool().or(self.status.muted);
        let apps = status["applications"].as_array().map(Vec::as_slice).unwrap_or_default();
        if let Some((session, _)) = &self.player {
            // Somebody else has started something, or switched it off.
            if !apps.iter().any(|app| app["sessionId"].as_str() == Some(session)) {
                self.status.phase = Phase::Stopped;
            }
            return Ok(());
        }
        let player = apps.iter().find(|app| self.launch.is_none() && app["appId"].as_str() == Some(PLAYER));
        if let Some((session, transport)) =
            player.and_then(|app| Some((app["sessionId"].as_str()?, app["transportId"].as_str()?)))
        {
            self.player = Some((session.to_owned(), transport.to_owned()));
            self.send(CONNECTION, transport, &json!({ "type": "CONNECT" }))?;
        }
        Ok(())
    }

    fn media_changed(&mut self, media: &Value) {
        let Some(id) = media["mediaSessionId"].as_i64() else { return };
        // The numbers go up with everything that is loaded, and what played before says goodbye while the next one loads.
        let before = self.loading.and_then(|(_, before)| before);
        if before.is_some_and(|before| id <= before) || self.media.is_some_and(|media| id < media) {
            return;
        }
        let state = media["playerState"].as_str().unwrap_or_default();
        // What could not be played says so again after the next one was sent.
        if self.loading.is_some() && state == "IDLE" {
            return;
        }
        self.media = Some(id);
        let phase = match state {
            "PLAYING" => Phase::Playing,
            "PAUSED" => Phase::Paused,
            "BUFFERING" if self.loading.is_none() => Phase::Buffering,
            "IDLE" => match media["idleReason"].as_str() {
                Some("FINISHED") => Phase::Finished,
                Some("ERROR") => return self.fail(media),
                Some("CANCELLED") => Phase::Stopped,
                // The next one is on its way.
                Some("INTERRUPTED") => return self.status.phase = Phase::Loading,
                _ => return,
            },
            _ => return,
        };
        self.loading = None;
        self.status.phase = phase;
        if let Some(time) = media["currentTime"].as_f64() {
            (self.status.time, self.status.at) = (time, Instant::now());
        }
    }
}

impl Receiver for Chromecast {
    fn local(&self) -> Ipv4Addr {
        self.local
    }

    fn clips(&self, source: &Source, base: &str) -> Vec<Clip> {
        let burnt = source.burnt(true);
        // Its player is a browser.
        let plays_file = burnt.is_none() && source.plays_in_browsers || source.stream.is_none();
        let file = source.allowed_file().filter(|_| plays_file);
        let file = file.map(|(path, kind)| Clip { form: Form::File, url: format!("{base}{path}"), kind });
        let stream = burnt.or(source.stream.as_ref()).map(|path| Clip {
            form: Form::Playlist,
            url: format!("{base}{path}index.m3u8"),
            kind: "application/x-mpegURL",
        });
        file.into_iter().chain(stream).collect()
    }

    fn load(&mut self, source: &Source, clip: &Clip, base: &str, time: f64, playing: bool) -> Result<()> {
        let tracks = source.subtitles.iter().enumerate().filter_map(|(index, text)| {
            let path = text.path.as_ref()?;
            Some(json!({
                "trackId": index + 1,
                "type": "TEXT",
                "subtype": "SUBTITLES",
                "trackContentId": format!("{base}{path}.vtt"),
                "trackContentType": "text/vtt",
                "name": text.title,
                "language": text.language.as_deref().unwrap_or("und"),
            }))
        });
        let mut media = json!({
            "contentId": clip.url,
            "contentUrl": clip.url,
            "contentType": clip.kind,
            "streamType": "BUFFERED",
            "metadata": { "metadataType": 0, "title": source.title },
            "tracks": tracks.collect::<Vec<_>>(),
            // White with an outline, without the box around it.
            "textTrackStyle": {
                "foregroundColor": "#FFFFFFFF",
                "backgroundColor": "#00000000",
                "edgeType": "OUTLINE",
                "edgeColor": "#000000FF",
            },
        });
        if let Some(duration) = source.duration {
            media["duration"] = duration.into();
        }
        if clip.form == Form::Playlist {
            media["hlsSegmentFormat"] = "ts".into();
            media["hlsVideoSegmentFormat"] = "mpeg2_ts".into();
        }
        let (session, player) = self.player.clone().context("the TV has no player")?;
        let message = json!({
            "type": "LOAD",
            "sessionId": session,
            "media": media,
            "autoplay": playing,
            "currentTime": time,
            "activeTrackIds": active(source),
        });
        let request = self.request(MEDIA, &player, message)?;
        let before = self.media.take().or(self.loading.and_then(|(_, before)| before));
        (self.loading, self.loaded) = (Some((request, before)), Instant::now());
        (self.status.phase, self.status.time, self.status.at) = (Phase::Loading, time, Instant::now());
        Ok(())
    }

    fn order(&mut self, order: Order) -> Result<()> {
        match order {
            Order::Play => self.control("PLAY", json!({})),
            Order::Pause => self.control("PAUSE", json!({})),
            Order::Seek(time) => self.control("SEEK", json!({ "currentTime": time })),
            Order::Volume(volume) => {
                let volume = json!({ "level": volume.clamp(0., 100.) / 100. });
                self.request(RECEIVER, DEVICE, json!({ "type": "SET_VOLUME", "volume": volume })).map(drop)
            }
            Order::Mute(muted) => {
                let volume = json!({ "muted": muted });
                self.request(RECEIVER, DEVICE, json!({ "type": "SET_VOLUME", "volume": volume })).map(drop)
            }
        }
    }

    fn show(&mut self, source: &Source) -> Result<bool> {
        // It would be lost before the player knows the tracks.
        if self.media.is_none() || self.loading.is_some() {
            return Ok(false);
        }
        self.control("EDIT_TRACKS_INFO", json!({ "activeTrackIds": active(source) })).map(|()| true)
    }

    fn listen(&mut self, time: Duration) -> Result<()> {
        // No read timeout: what arrives at the moment one ends can get lost in Windows, together with the connection (error 997).
        self.stream.get_ref().set_nonblocking(true)?;
        let read = self.read();
        self.stream.get_ref().set_nonblocking(false)?;
        if read? {
            self.heard = Instant::now();
        } else {
            thread::sleep(time);
        }
        while let Some(message) = self.next_message()? {
            self.receive(&message)?;
        }
        ensure!(self.heard.elapsed() < SILENCE, "the TV does not answer any more");
        if self.loading.is_some() && self.loaded.elapsed() > LOAD {
            self.fail(&Value::Null);
        }
        if self.pinged.elapsed() > PING {
            self.pinged = Instant::now();
            self.send(HEARTBEAT, DEVICE, &json!({ "type": "PING" }))?;
            // It reports changes by itself, but small differences add up.
            self.control("GET_STATUS", json!({}))?;
        }
        Ok(())
    }

    fn status(&self) -> &Status {
        &self.status
    }

    fn stop(&mut self) -> Result<()> {
        if let Some((session, _)) = self.player.take().filter(|_| self.status.phase != Phase::Stopped) {
            self.request(RECEIVER, DEVICE, json!({ "type": "STOP", "sessionId": session }))?;
        }
        self.send(CONNECTION, DEVICE, &json!({ "type": "CLOSE" }))?;
        // Closing before the answers are read would cut the connection, and the TV could lose what was just sent. The app has 200 ms when it quits.
        self.stream.get_ref().set_nonblocking(true)?;
        for _ in 0..10 {
            thread::sleep(Duration::from_millis(10));
            self.received.clear();
            self.read()?;
        }
        self.stream.get_ref().set_nonblocking(false)?;
        self.stream.shutdown()?;
        Ok(())
    }
}

fn active(source: &Source) -> Vec<usize> {
    let is_text = |index: &usize| source.subtitles.get(*index).is_some_and(|text| text.path.is_some());
    source.shown.filter(is_text).map(|index| index + 1).into_iter().collect()
}

/// Google's `CastMessage` with a text in it.
#[derive(Debug, PartialEq)]
struct Message<'a> {
    from: &'a str,
    to: &'a str,
    namespace: &'a str,
    text: &'a str,
}

impl<'a> Message<'a> {
    fn encode(&self) -> Vec<u8> {
        // The version and the kind of content are both 0.
        let mut message = vec![1 << 3, 0, 5 << 3, 0];
        for (field, text) in [(2, self.from), (3, self.to), (4, self.namespace), (6, self.text)] {
            message.push(field << 3 | 2);
            let mut length = text.len();
            while length > 0x7F {
                message.push(length as u8 | 0x80);
                length >>= 7;
            }
            message.push(length as u8);
            message.extend_from_slice(text.as_bytes());
        }
        message
    }

    /// `None` if it is broken or has no text.
    fn decode(mut rest: &'a [u8]) -> Option<Self> {
        fn number(rest: &mut &[u8]) -> Option<u64> {
            let mut number = 0;
            for shift in (0..64).step_by(7) {
                let (byte, others) = rest.split_first()?;
                *rest = others;
                number |= u64::from(byte & 0x7F) << shift;
                if byte & 0x80 == 0 {
                    return Some(number);
                }
            }
            None
        }
        let mut texts = [None; 7];
        while !rest.is_empty() {
            let tag = number(&mut rest)?;
            match tag & 7 {
                0 => drop(number(&mut rest)?),
                2 => {
                    let length = usize::try_from(number(&mut rest)?).ok()?;
                    let (content, others) = rest.split_at_checked(length)?;
                    rest = others;
                    if let Some(text) = texts.get_mut((tag >> 3) as usize) {
                        *text = str::from_utf8(content).ok();
                    }
                }
                _ => return None,
            }
        }
        let [_, _, from, to, namespace, _, text] = texts;
        Some(Self { from: from?, to: to?, namespace: namespace?, text: text? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_survive_the_way() {
        let text = "ä".repeat(300);
        let message = Message { from: SENDER, to: DEVICE, namespace: MEDIA, text: &text };
        let encoded = message.encode();
        assert_eq!(Message::decode(&encoded), Some(message));
        for end in 0..encoded.len() {
            assert_eq!(Message::decode(&encoded[..end]), None);
        }
        assert_eq!(Message::decode(&[0xFF; 20]), None);
        // As Google's documentation has it: a version, then the texts, the kind of content in between.
        let short = Message { from: "a", to: "b", namespace: "c", text: "d" }.encode();
        assert_eq!(short, b"\x08\x00\x28\x00\x12\x01a\x1A\x01b\x22\x01c\x32\x01d");
    }
}
