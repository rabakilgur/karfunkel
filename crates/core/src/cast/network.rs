//! The only place from where casting reaches the network, so that tests can keep it to this computer.

use std::{
    io::{self, Error, ErrorKind, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream, UdpSocket},
    os::windows::io::{AsRawSocket, FromRawSocket},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use windows::Win32::Networking::WinSock::{
    AF_INET, IP_MULTICAST_IF, IPPROTO_IP, IPPROTO_UDP, SO_REUSEADDR, SOCK_DGRAM, SOCKADDR, SOCKADDR_IN, SOCKET,
    SOL_SOCKET, WSA_FLAG_NO_HANDLE_INHERIT, WSA_FLAG_OVERLAPPED, WSADATA, WSASocketW, WSAStartup, bind, setsockopt,
};

use crate::share::{is_local, local_addresses};

const MDNS: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(224, 0, 0, 251), 5353);
const SSDP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);
/// How long a device may take to answer.
pub(super) const PATIENCE: Duration = Duration::from_secs(4);
/// No device describes itself in more than this.
const MAX_REPLY: usize = 1024 * 1024;

/// Whom casting may talk to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    /// The networks this computer is in.
    Home,
    /// Only this computer. Devices are looked for at two ports of 127.0.0.1, and may announce themselves at the third.
    Local { mdns: u16, ssdp: u16, announced: u16 },
}

impl Network {
    /// For the app, which stays on this computer if `is_local` says so. The ports are those of `examples/tv.rs`.
    pub fn new() -> Self {
        if is_local() { Self::Local { mdns: 15353, ssdp: 11900, announced: 0 } } else { Self::Home }
    }

    fn check(self, ip: Ipv4Addr) -> io::Result<()> {
        if matches!(self, Self::Local { .. }) && !ip.is_loopback() {
            return Err(Error::new(ErrorKind::PermissionDenied, format!("{ip} is not this computer")));
        }
        Ok(())
    }

    /// Connects to a device.
    pub(super) fn connect(self, address: SocketAddrV4) -> io::Result<TcpStream> {
        self.check(*address.ip())?;
        let stream = TcpStream::connect_timeout(&address.into(), PATIENCE)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        Ok(stream)
    }

    /// Asks every network with the two questions and returns the sockets where the answers arrive. Reading from them never waits.
    pub(super) fn ask(self, mdns_question: &[u8], ssdp_question: &[u8]) -> Vec<UdpSocket> {
        let (addresses, mdns, ssdp) = match self {
            Self::Home => (local_addresses(), MDNS, SSDP),
            Self::Local { mdns, ssdp, .. } => {
                let port = |port| SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
                (vec![Ipv4Addr::LOCALHOST], port(mdns), port(ssdp))
            }
        };
        let ask = |address: Ipv4Addr| {
            let socket = UdpSocket::bind((address, 0))?;
            socket.set_nonblocking(true)?;
            // Otherwise Windows sends to a group through one network only, whatever address the socket has.
            // SAFETY: the socket is open.
            let result = unsafe {
                let socket = SOCKET(socket.as_raw_socket() as usize);
                setsockopt(socket, IPPROTO_IP.0, IP_MULTICAST_IF, Some(&address.octets()))
            };
            if result != 0 {
                return Err(Error::last_os_error());
            }
            socket.send_to(mdns_question, mdns)?;
            socket.send_to(ssdp_question, ssdp)?;
            Ok(socket)
        };
        let sockets = addresses.into_iter().map(|address| (address, ask(address)));
        let log = |(address, socket): (_, io::Result<_>)| {
            socket.inspect_err(|error| log::warn!("cannot look for devices from {address}: {error}")).ok()
        };
        sockets.filter_map(log).collect()
    }

    /// The sockets where devices announce themselves without being asked, which is all that some do. Reading from them never waits.
    pub(super) fn listen(self) -> Vec<UdpSocket> {
        let (addresses, port) = match self {
            Self::Home => (local_addresses(), SSDP.port()),
            Self::Local { announced, .. } => (vec![Ipv4Addr::LOCALHOST], announced),
        };
        let listen = |address: Ipv4Addr| {
            let socket = bind_shared(SocketAddrV4::new(address, port))?;
            socket.set_nonblocking(true)?;
            if self == Self::Home {
                socket.join_multicast_v4(SSDP.ip(), &address)?;
            }
            Ok(socket)
        };
        let sockets = addresses.into_iter().map(|address| (address, listen(address)));
        let log = |(address, socket): (_, io::Result<_>)| {
            socket.inspect_err(|error| log::warn!("cannot listen for devices at {address}: {error}")).ok()
        };
        sockets.filter_map(log).collect()
    }

    /// Sends an HTTP request to a device, which may take as long as `patience` to answer. `headers` end with a line break each.
    pub(super) fn request(
        self,
        method: &str,
        url: &Url,
        headers: &str,
        body: &str,
        patience: Duration,
    ) -> Result<Reply> {
        let mut stream = self.connect(url.address)?;
        stream.set_read_timeout(Some(patience))?;
        let (address, path, length) = (url.address, &url.path, body.len());
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Length: {length}\r\n{headers}\r\n{body}"
        );
        stream.write_all(request.as_bytes())?;
        let deadline = Instant::now() + patience;
        let mut received = Vec::new();
        let mut chunk = [0; 8192];
        loop {
            if let Some(reply) = Reply::read(&received, false) {
                return Ok(reply);
            }
            ensure!(received.len() < MAX_REPLY && Instant::now() < deadline, "the answer has no end");
            match stream.read(&mut chunk)? {
                0 => return Reply::read(&received, true).context("the answer is incomplete"),
                length => received.extend_from_slice(&chunk[..length]),
            }
        }
    }
}

/// A socket at a port that others use as well, as Windows itself does with the one for SSDP. That has to be said before the socket gets its port, which the standard library has no way for.
fn bind_shared(address: SocketAddrV4) -> io::Result<UdpSocket> {
    let place = SOCKADDR_IN::from(address);
    let size = size_of::<SOCKADDR_IN>() as i32;
    // SAFETY: all pointers are to values that outlive the calls, and the new socket has no other owner.
    unsafe {
        let error = WSAStartup(0x202, &mut WSADATA::default());
        if error != 0 {
            return Err(Error::from_raw_os_error(error));
        }
        let flags = WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT;
        let socket = WSASocketW(AF_INET.0.into(), SOCK_DGRAM.0, IPPROTO_UDP.0, None, 0, flags)?;
        let owner = UdpSocket::from_raw_socket(socket.0 as _);
        if setsockopt(socket, SOL_SOCKET, SO_REUSEADDR, Some(&1_i32.to_ne_bytes())) != 0
            || bind(socket, (&raw const place).cast::<SOCKADDR>(), size) != 0
        {
            return Err(Error::last_os_error());
        }
        Ok(owner)
    }
}

impl Default for Network {
    fn default() -> Self {
        Self::new()
    }
}

/// An address on a device. Names are not looked up, as devices give their numbers.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Url {
    pub address: SocketAddrV4,
    pub path: String,
}

impl Url {
    pub fn parse(url: &str) -> Option<Self> {
        let rest = url.get(..7).filter(|scheme| scheme.eq_ignore_ascii_case("http://")).map(|_| &url[7..])?;
        let (host, path) = rest.find('/').map_or((rest, "/"), |slash| rest.split_at(slash));
        let address = host.parse().or_else(|_| host.parse().map(|ip| SocketAddrV4::new(ip, 80))).ok()?;
        // What a device sends must not become more than a path.
        let clean = path.bytes().all(|byte| byte.is_ascii_graphic());
        clean.then(|| Self { address, path: path.into() })
    }

    /// Another address on the same device, as it is written in what came from this one.
    pub fn join(&self, link: &str) -> Option<Self> {
        if link.contains("://") {
            return Self::parse(link).filter(|url| url.address.ip() == self.address.ip());
        }
        let folder = &self.path[..=self.path.rfind('/')?];
        let path = if link.starts_with('/') { link.to_owned() } else { format!("{folder}{link}") };
        Self::parse(&format!("http://{}{path}", self.address))
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct Reply {
    pub status: u16,
    pub body: String,
}

impl Reply {
    /// `None` if there has to be more. `ended` says that nothing else will come.
    fn read(received: &[u8], ended: bool) -> Option<Self> {
        let head = received.windows(4).position(|window| window == b"\r\n\r\n")?;
        let (head, body) = (String::from_utf8_lossy(&received[..head]).to_ascii_lowercase(), &received[head + 4..]);
        let status = head.split(' ').nth(1)?.parse().ok()?;
        let header = |name| {
            let lines = head.lines().filter_map(|line| line.split_once(':'));
            lines.filter(|(known, _)| *known == name).map(|(_, value)| value.trim()).next()
        };
        let body = if header("transfer-encoding").is_some_and(|encoding| encoding.contains("chunked")) {
            unchunk(body)?
        } else if let Some(length) = header("content-length").and_then(|length| length.parse::<usize>().ok()) {
            body.get(..length)?.to_vec()
        } else if ended {
            body.to_vec()
        } else {
            return None;
        };
        Some(Self { status, body: String::from_utf8_lossy(&body).into_owned() })
    }
}

/// `None` if the last chunk is not there yet.
fn unchunk(mut chunked: &[u8]) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let end = chunked.windows(2).position(|window| window == b"\r\n")?;
        let length = str::from_utf8(&chunked[..end]).ok()?.split(';').next()?.trim();
        let length = usize::from_str_radix(length, 16).ok().filter(|length| *length <= MAX_REPLY)?;
        if length == 0 {
            return Some(body);
        }
        body.extend_from_slice(chunked.get(end + 2..end + 2 + length)?);
        chunked = chunked.get(end + 4 + length..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCAL: Network = Network::Local { mdns: 1, ssdp: 2, announced: 0 };

    #[test]
    fn local_never_leaves_this_computer() {
        for ip in [[192, 168, 1, 20], [239, 255, 255, 250], [224, 0, 0, 251], [8, 8, 8, 8], [0, 0, 0, 0]] {
            let address = SocketAddrV4::new(ip.into(), 9);
            assert_eq!(LOCAL.connect(address).unwrap_err().kind(), ErrorKind::PermissionDenied, "{address}");
            let url = Url { address, path: "/".into() };
            assert!(
                LOCAL.request("GET", &url, "", "", PATIENCE).unwrap_err().to_string().contains("not this computer")
            );
        }
        let sockets = LOCAL.ask(b"a", b"b");
        assert_eq!(sockets.len(), 1);
        assert!(sockets[0].local_addr().unwrap().ip().is_loopback());
        let sockets = LOCAL.listen();
        assert_eq!(sockets.len(), 1);
        assert!(sockets[0].local_addr().unwrap().ip().is_loopback());
    }

    #[test]
    fn a_port_can_be_shared() {
        let first = bind_shared(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
        let std::net::SocketAddr::V4(address) = first.local_addr().unwrap() else { unreachable!() };
        assert_eq!(bind_shared(address).unwrap().local_addr().unwrap(), address.into());
    }

    #[test]
    fn addresses_stay_on_their_device() {
        let url = Url::parse("http://192.168.1.20:7676/smp/desc.xml").unwrap();
        assert_eq!(url.address, "192.168.1.20:7676".parse().unwrap());
        let path = |link| url.join(link).map(|url| format!("{}{}", url.address, url.path));
        assert_eq!(path("/control").as_deref(), Some("192.168.1.20:7676/control"));
        assert_eq!(path("control?a=1").as_deref(), Some("192.168.1.20:7676/smp/control?a=1"));
        assert_eq!(path("http://192.168.1.20:80/c").as_deref(), Some("192.168.1.20:80/c"));
        assert_eq!(path("http://192.168.1.1/c"), None);
        assert_eq!(path("/a\r\nX: y"), None);
        for broken in ["", "https://1.2.3.4/", "http://tv.local/", "http://1.2.3.4:x/", "http:/", "héllo wörld"] {
            assert_eq!(Url::parse(broken), None, "{broken}");
        }
        assert_eq!(Url::parse("HTTP://1.2.3.4").unwrap().path, "/");
    }

    #[test]
    fn answers_end_in_three_ways() {
        let read = |text: &str, ended| Reply::read(text.as_bytes(), ended).map(|reply| (reply.status, reply.body));
        let full = Some((200, "abc".to_owned()));
        assert_eq!(read("HTTP/1.1 200 OK\r\nContent-LENGTH: 3\r\n\r\nabcd", false), full);
        assert_eq!(read("HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nab", false), None);
        assert_eq!(read("HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nab", true), None);
        let chunked = "HTTP/1.1 200 OK\r\nTransfer-Encoding: Chunked\r\n\r\n1\r\na\r\n2;x\r\nbc\r\n0\r\n\r\n";
        assert_eq!(read(chunked, false), full);
        assert_eq!(read(&chunked[..chunked.len() - 8], true), None);
        assert_eq!(read("HTTP/1.0 200 OK\r\n\r\nabc", false), None);
        assert_eq!(read("HTTP/1.0 200 OK\r\n\r\nabc", true), full);
        assert_eq!(read("nonsense", true), None);
    }
}
