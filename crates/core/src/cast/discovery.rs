//! Finds TVs: Chromecasts by mDNS, DLNA devices by SSDP.

use std::{
    collections::HashSet,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use super::{
    Address, Device,
    dlna::{self, Services},
    network::{Network, Url},
};

const CHROMECASTS: &str = "_googlecast._tcp.local";
/// For DLNA devices that can show something. Newer ones answer to the first version as well.
const SSDP_QUESTION: &str = "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: urn:schemas-upnp-org:device:MediaRenderer:1\r\n\r\n";
/// Questions get lost, and Windows' firewall only lets answers in for three seconds.
const ASK_AGAIN: Duration = Duration::from_secs(3);
const MAX_DEVICES: usize = 100;

/// Looks for devices until it is dropped.
pub struct Search(Arc<AtomicBool>);

impl Search {
    /// `found` gets all devices again whenever there is another one. It runs on the thread of the search.
    pub fn start(network: Network, found: impl Fn(Vec<Device>) + Send + 'static) -> Self {
        let stopped = Arc::new(AtomicBool::new(false));
        let shared = stopped.clone();
        let search = move || search(network, &shared, &found);
        if let Err(error) = thread::Builder::new().name("search".into()).spawn(search) {
            log::error!("cannot look for devices: {error}");
        }
        Self(stopped)
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn search(network: Network, stopped: &AtomicBool, found: &dyn Fn(Vec<Device>)) {
    let (sender, described) = mpsc::channel::<Result<Device, Url>>();
    let mut devices = Vec::new();
    let mut known = HashSet::new();
    let mut packet = [0; 9000];
    let announced = network.listen();
    for round in 0_u32.. {
        // Some only answer the asker if the question says so, and others only if it does not.
        let sockets = network.ask(&question(round % 2 == 1), SSDP_QUESTION.as_bytes());
        let asked = Instant::now();
        while asked.elapsed() < ASK_AGAIN {
            thread::sleep(Duration::from_millis(50));
            if stopped.load(Ordering::Relaxed) {
                return;
            }
            let mut new = Vec::new();
            for (length, ip) in sockets.iter().chain(&announced).flat_map(|socket| answers(socket, &mut packet)) {
                let packet = &length[..];
                if known.len() < MAX_DEVICES
                    && let Some(url) = location(packet).filter(|url| *url.address.ip() == ip)
                    && known.insert(url.clone())
                {
                    // Describing itself takes a device a moment.
                    let sender = sender.clone();
                    let _ = thread::Builder::new().spawn(move || match dlna::describe(network, &url) {
                        Ok(device) => drop(sender.send(Ok(device))),
                        Err(error) => {
                            log::info!("{} is no TV: {error:#}", url.address);
                            drop(sender.send(Err(url)));
                        }
                    });
                }
                new.extend(chromecasts(packet, ip));
            }
            for described in described.try_iter() {
                match described {
                    Ok(device) => new.push(device),
                    // It may only have been slow, and is asked again when it answers the next time.
                    Err(url) => drop(known.remove(&url)),
                }
            }
            let before = devices.len();
            for device in new {
                if devices.len() < MAX_DEVICES && !devices.iter().any(|known: &Device| known.is(&device)) {
                    devices.push(device);
                }
            }
            if devices.len() != before {
                found(sorted(&devices));
            }
        }
    }
}

/// By name. A TV that knows both ways is only there once, as a Chromecast, which can do more.
fn sorted(devices: &[Device]) -> Vec<Device> {
    let chromecasts: Vec<_> = devices.iter().filter(|device| device.is_chromecast()).map(Device::ip).collect();
    let mut sorted: Vec<_> = devices
        .iter()
        .filter(|device| device.is_chromecast() || !chromecasts.contains(&device.ip()))
        .cloned()
        .collect();
    sorted.sort_by_key(|device| device.name.to_lowercase());
    sorted
}

/// What has arrived, and from whom.
fn answers(socket: &UdpSocket, buffer: &mut [u8]) -> Vec<(Vec<u8>, Ipv4Addr)> {
    let mut answers = Vec::new();
    while answers.len() < MAX_DEVICES {
        match socket.recv_from(buffer) {
            Ok((length, SocketAddr::V4(sender))) => answers.push((buffer[..length].to_vec(), *sender.ip())),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    answers
}

/// Where a DLNA device describes itself, from its answer or from an announcement.
fn location(packet: &[u8]) -> Option<Url> {
    let text = str::from_utf8(packet).ok()?;
    let header = |wanted: &str| {
        let mut headers = text.lines().filter_map(|line| line.split_once(':'));
        headers.find(|(name, _)| name.eq_ignore_ascii_case(wanted)).map(|(_, value)| value.trim())
    };
    // Everything on the network announces itself, and says goodbye the same way.
    let is_there =
        || header("nts") == Some("ssdp:alive") && header("nt").is_some_and(|kind| kind.contains(":MediaRenderer:"));
    if !text.starts_with("HTTP/1.1 200") && !(text.starts_with("NOTIFY ") && is_there()) {
        return None;
    }
    Url::parse(header("location")?)
}

fn question(to_asker: bool) -> Vec<u8> {
    let mut question = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in CHROMECASTS.split('.') {
        question.push(label.len() as u8);
        question.extend_from_slice(label.as_bytes());
    }
    // A pointer record of the internet class.
    question.extend_from_slice(&[0, 0, 12, if to_asker { 0x80 } else { 0 }, 1]);
    question
}

/// The Chromecasts in an mDNS answer that have a screen.
fn chromecasts(packet: &[u8], ip: Ipv4Addr) -> Vec<Device> {
    let records = records(packet).unwrap_or_default();
    let devices = records.iter().filter_map(|(name, record)| {
        let Record::Service(port) = record else { return None };
        let instance = name.strip_suffix(CHROMECASTS)?.trim_end_matches('.');
        let texts = records.iter().find_map(|(other, record)| match record {
            Record::Texts(texts) if other == name => Some(texts),
            _ => None,
        });
        let text = |key: &str| {
            let entries = texts.into_iter().flatten().filter_map(|text| text.split_once('='));
            entries.into_iter().find(|(known, _)| *known == key).map(|(_, value)| value)
        };
        // The first bit of its abilities stands for a picture. Speakers and groups of them do not have it.
        if text("ca").and_then(|abilities| abilities.parse::<u64>().ok()).is_some_and(|abilities| abilities & 1 == 0) {
            return None;
        }
        let name = text("fn").filter(|name| !name.is_empty()).unwrap_or(instance).to_owned();
        Some(Device { name, is_speaker: false, address: Address::Chromecast(SocketAddrV4::new(ip, *port)) })
    });
    devices.collect()
}

enum Record {
    Service(u16),
    Texts(Vec<String>),
}

/// The records of a DNS answer that matter here, with their names. `None` if it is broken.
fn records(packet: &[u8]) -> Option<Vec<(String, Record)>> {
    let number = |at: usize| Some(u16::from_be_bytes(packet.get(at..at + 2)?.try_into().ok()?));
    // Without the first bit of the flags it is a question.
    if number(2)? & 0x8000 == 0 {
        return None;
    }
    let mut at = 12;
    for _ in 0..number(4)? {
        name(packet, &mut at)?;
        at += 4;
    }
    let mut records = Vec::new();
    for _ in 0..u32::from(number(6)?) + u32::from(number(8)?) + u32::from(number(10)?) {
        let name = name(packet, &mut at)?;
        let (kind, length) = (number(at)?, usize::from(number(at + 8)?));
        let data = at + 10;
        at = data + length;
        match kind {
            16 => {
                let (mut rest, mut texts) = (packet.get(data..at)?, Vec::new());
                while let Some((length, text)) = rest.split_first() {
                    let (text, others) = text.split_at_checked(usize::from(*length))?;
                    texts.push(String::from_utf8_lossy(text).into_owned());
                    rest = others;
                }
                records.push((name, Record::Texts(texts)));
            }
            33 => records.push((name, Record::Service(number(data + 4)?))),
            _ => {}
        }
    }
    Some(records)
}

/// Reads a name and moves on behind it. Names may end with a pointer to the end of an earlier one.
fn name(packet: &[u8], at: &mut usize) -> Option<String> {
    let (mut name, mut place, mut jumped) = (String::new(), *at, false);
    // Every step takes at least a byte or a pointer, so more would go round in circles.
    for _ in 0..128 {
        let length = usize::from(*packet.get(place)?);
        let end = if length >= 0xC0 { place + 2 } else { place + 1 + length };
        if !jumped {
            *at = end;
        }
        match length {
            0 => return Some(name),
            0xC0.. => {
                place = (length & 0x3F) << 8 | usize::from(*packet.get(place + 1)?);
                jumped = true;
            }
            _ => {
                if !name.is_empty() {
                    name.push('.');
                }
                name.push_str(&String::from_utf8_lossy(packet.get(place + 1..end)?));
                place = end;
            }
        }
    }
    None
}

impl Device {
    fn is(&self, other: &Self) -> bool {
        match (&self.address, &other.address) {
            (Address::Chromecast(a), Address::Chromecast(b)) => a == b,
            (Address::Dlna(Services { transport: a, .. }), Address::Dlna(Services { transport: b, .. })) => a == b,
            _ => false,
        }
    }

    pub fn is_chromecast(&self) -> bool {
        matches!(self.address, Address::Chromecast(_))
    }

    fn ip(&self) -> Ipv4Addr {
        match &self.address {
            Address::Chromecast(address) => *address.ip(),
            Address::Dlna(services) => *services.transport.1.address.ip(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 20);

    /// An answer as Chromecasts give it: a pointer to the instance, then its service and texts, whose names point back.
    fn answer(texts: &[&str]) -> Vec<u8> {
        let mut packet = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 2];
        packet.extend_from_slice(&question(false)[12..question(false).len() - 4]);
        let instance = b"\x04cast\xC0\x0C";
        packet.extend_from_slice(&[0, 12, 0, 1, 0, 0, 0, 120, 0, instance.len() as u8]);
        let at = packet.len() as u8;
        packet.extend_from_slice(instance);
        packet.extend_from_slice(&[0xC0, at, 0, 33, 0x80, 1, 0, 0, 0, 120, 0, 8, 0, 0, 0, 0, 0x1F, 0x49, 0xC0, at]);
        let texts: Vec<_> = texts.iter().flat_map(|text| [&[text.len() as u8], text.as_bytes()].concat()).collect();
        packet.extend_from_slice(&[0xC0, at, 0, 16, 0x80, 1, 0, 0, 0, 120, 0, texts.len() as u8]);
        packet.extend_from_slice(&texts);
        packet
    }

    #[test]
    fn understands_chromecasts() {
        let names = |packet: &[u8]| -> Vec<_> {
            let devices = chromecasts(packet, IP).into_iter();
            devices.map(|device| (device.name.clone(), device.address)).collect()
        };
        let address = || Address::Chromecast(SocketAddrV4::new(IP, 8009));
        let tv = answer(&["id=1", "ca=4101", "fn=Wohnzimmer ä"]);
        assert_eq!(names(&tv), [("Wohnzimmer ä".to_owned(), address())]);
        assert_eq!(names(&answer(&["id=1"])), [("cast".to_owned(), address())]);
        assert_eq!(names(&answer(&["ca=4100", "fn=Speaker"])), []);
        assert_eq!(names(&question(true)), []);
        // Whatever is cut off or changed must not end the search.
        for end in 0..tv.len() {
            names(&tv[..end]);
            for byte in [0, 0xC0, 0xFF] {
                let mut broken = tv.clone();
                broken[end] = byte;
                names(&broken);
            }
        }
    }

    #[test]
    fn announcements_say_the_same_as_answers() {
        let text = |kind: &str, state: &str| {
            format!(
                "NOTIFY * HTTP/1.1\r\nLocation: http://192.168.1.20:9197/dmr\r\nNTS: ssdp:{state}\r\nNT: urn:schemas-upnp-org:{kind}:1\r\n\r\n"
            )
        };
        assert!(location(text("device:MediaRenderer", "alive").as_bytes()).is_some());
        assert_eq!(location(text("device:MediaRenderer", "byebye").as_bytes()), None);
        assert_eq!(location(text("device:MediaServer", "alive").as_bytes()), None, "it plays nothing");
    }

    #[test]
    fn dlna_devices_say_where_they_describe_themselves() {
        let found = location(b"HTTP/1.1 200 OK\r\nST: x\r\nLocation: http://192.168.1.20:9197/dmr\r\n\r\n").unwrap();
        assert_eq!((found.address.port(), found.path.as_str()), (9197, "/dmr"));
        assert_eq!(location(b"NOTIFY * HTTP/1.1\r\nLocation: http://192.168.1.20:9197/dmr\r\n\r\n"), None);
        assert_eq!(location(b"HTTP/1.1 200 OK\r\n\r\n"), None);
    }
}
