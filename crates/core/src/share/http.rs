//! A small HTTP/1.1 server with one thread per connection.

use std::{
    collections::HashMap,
    env,
    fs::File,
    io::{self, ErrorKind, Read, Seek, SeekFrom, Write},
    net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use super::{Shared, page};

const MAX_CONNECTIONS: usize = 64;
const MAX_HEADER: usize = 16 * 1024;
/// How long a connection may take for its next request.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a viewer may accept no data. Browsers do that while paused, and ask again if the connection has ended.
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);

pub struct Server {
    current: Mutex<Arc<Shared>>,
    connections: Mutex<HashMap<u64, TcpStream>>,
    stopped: AtomicBool,
}

struct Request {
    is_head: bool,
    /// Asked for under a name that is not this computer's.
    is_foreign: bool,
    path: String,
    wants_page: bool,
    range: Option<String>,
    keep_alive: bool,
}

impl Server {
    pub fn new(shared: Shared) -> Self {
        Self { current: Mutex::new(Arc::new(shared)), connections: Mutex::default(), stopped: AtomicBool::new(false) }
    }

    pub fn current(&self) -> Arc<Shared> {
        lock(&self.current).clone()
    }

    /// Shares something else and ends everything that still belongs to the previous file.
    pub fn replace(&self, shared: Shared) {
        let previous = std::mem::replace(&mut *lock(&self.current), Arc::new(shared));
        previous.live.stop();
        self.disconnect();
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        lock(&self.current).live.stop();
        self.disconnect();
    }

    fn disconnect(&self) {
        for connection in lock(&self.connections).values() {
            let _ = connection.shutdown(Shutdown::Both);
        }
    }

    /// Accepts connections until the server is stopped.
    pub fn run(self: &Arc<Self>, listener: &TcpListener) {
        for id in 0.. {
            let stream = loop {
                if self.stopped.load(Ordering::Relaxed) {
                    return;
                }
                // Nothing in the standard library ends a blocking accept.
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(_) => thread::sleep(Duration::from_millis(50)),
                }
            };
            let mut connections = lock(&self.connections);
            if connections.len() >= MAX_CONNECTIONS || stream.set_nonblocking(false).is_err() {
                continue;
            }
            let Ok(clone) = stream.try_clone() else { continue };
            connections.insert(id, clone);
            drop(connections);
            let server = self.clone();
            let thread = thread::Builder::new().spawn(move || {
                let _ = server.serve(&stream);
                // Closing alone does not end the connection: an ffmpeg started in the meantime has inherited the socket.
                let _ = stream.shutdown(Shutdown::Both);
                lock(&server.connections).remove(&id);
            });
            if thread.is_err() {
                lock(&self.connections).remove(&id);
            }
        }
    }

    fn serve(&self, stream: &TcpStream) -> io::Result<()> {
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
        let mut buffer = Vec::new();
        while !self.stopped.load(Ordering::Relaxed) {
            let Some(request) = read_request(stream, &mut buffer)? else { break };
            let shared = self.current();
            answer(&shared, stream, &request)?;
            if !request.keep_alive {
                break;
            }
        }
        Ok(())
    }
}

/// `None` if the connection ended or sent something else.
fn read_request(mut stream: &TcpStream, buffer: &mut Vec<u8>) -> io::Result<Option<Request>> {
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    let end = loop {
        if let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break end + 4;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if buffer.len() > MAX_HEADER || left.is_zero() {
            return Ok(None);
        }
        stream.set_read_timeout(Some(left))?;
        let mut chunk = [0; 4096];
        let length = stream.read(&mut chunk)?;
        if length == 0 {
            return Ok(None);
        }
        buffer.extend_from_slice(&chunk[..length]);
    };
    let request = parse_request(&String::from_utf8_lossy(&buffer[..end]));
    buffer.drain(..end);
    Ok(request)
}

/// The domains that routers give to home networks. A website cannot have a name in any of them.
const HOME_DOMAINS: [&str; 8] = ["", "local", "lan", "home", "home.arpa", "internal", "localdomain", "fritz.box"];

/// Whether `host` is an address or this computer's name, alone or in a home network's domain.
///
/// A website could otherwise point its own name at this computer and read the file through its visitors' browsers.
fn is_own_name(host: &str) -> bool {
    if host.parse::<IpAddr>().is_ok() || host.parse::<SocketAddr>().is_ok() || host.starts_with('[') {
        return true;
    }
    let host = host.split(':').next().unwrap_or_default().to_ascii_lowercase();
    let (name, domain) = host.split_once('.').unwrap_or((&host, ""));
    let is_computer = env::var("COMPUTERNAME").is_ok_and(|computer| computer.eq_ignore_ascii_case(name));
    host == "localhost" || is_computer && HOME_DOMAINS.contains(&domain)
}

fn parse_request(head: &str) -> Option<Request> {
    let mut lines = head.split("\r\n");
    let mut words = lines.next()?.split(' ');
    let (method, target, version) = (words.next()?, words.next()?, words.next()?);
    let is_head = match method {
        "GET" => false,
        "HEAD" => true,
        _ => return None,
    };
    let path = decode(target.split('?').next()?)?;
    let mut request =
        Request { is_head, is_foreign: false, path, wants_page: false, range: None, keep_alive: version == "HTTP/1.1" };
    // The address never stands for other content, so there is nothing a condition could compare.
    let mut is_conditional = false;
    for (name, value) in lines.filter_map(|line| line.split_once(':')) {
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "host" => request.is_foreign |= !is_own_name(value),
            "accept" => request.wants_page = value.contains("text/html"),
            "range" => request.range = Some(value.to_owned()),
            "if-range" => is_conditional = true,
            "connection" => request.keep_alive &= !value.eq_ignore_ascii_case("close"),
            _ => {}
        }
    }
    if is_conditional {
        request.range = None;
    }
    Some(request)
}

fn answer(shared: &Arc<Shared>, stream: &TcpStream, request: &Request) -> io::Result<()> {
    let text = |status, kind, body: &str| send(stream, request, status, kind, "", body.len() as u64, body.as_bytes());
    if request.is_foreign {
        return text("403 Forbidden", "text/plain", "Use the address that Karfunkel shows.");
    }
    if request.path == "/" {
        if request.wants_page {
            return text("200 OK", "text/html; charset=utf-8", &page(shared));
        }
        let location = format!("Location: {}\r\n", shared.file_url());
        return send(stream, request, "302 Found", "text/plain", &location, 0, io::empty());
    }
    if request.path == "/hls.js" {
        return text("200 OK", "text/javascript; charset=utf-8", include_str!("hls.light.min.js"));
    }
    if request.path == format!("/video/{}/{}", shared.generation, shared.name)
        && let Ok(file) = File::open(&shared.media.path)
    {
        return send_file(stream, request, shared.media.content_type(), file);
    }
    if let Some(name) = request.path.strip_prefix(&format!("/live/{}/", shared.generation)) {
        if name == "index.m3u8"
            && let Some(playlist) = shared.live.playlist()
        {
            return text("200 OK", "application/vnd.apple.mpegurl", &playlist);
        }
        if let Some(index) = name.strip_suffix(".ts").and_then(|index| index.parse().ok())
            && let Some(file) = shared.live.segment(index, || has_left(stream))
        {
            return send_file(stream, request, "video/mp2t", file);
        }
    }
    text("404 Not Found", "text/plain", "Not found")
}

fn send_file(stream: &TcpStream, request: &Request, kind: &str, mut file: File) -> io::Result<()> {
    let size = file.metadata()?.len();
    match request.range.as_deref().map_or(Range::Everything, |range| parse_range(range, size)) {
        Range::Everything => send(stream, request, "200 OK", kind, "Accept-Ranges: bytes\r\n", size, file),
        Range::Part(first, last) => {
            file.seek(SeekFrom::Start(first))?;
            let headers = format!("Accept-Ranges: bytes\r\nContent-Range: bytes {first}-{last}/{size}\r\n");
            send(stream, request, "206 Partial Content", kind, &headers, last - first + 1, file)
        }
        Range::Outside => {
            let headers = format!("Content-Range: bytes */{size}\r\n");
            send(stream, request, "416 Range Not Satisfiable", "text/plain", &headers, 0, io::empty())
        }
    }
}

fn send(
    mut stream: &TcpStream,
    request: &Request,
    status: &str,
    kind: &str,
    headers: &str,
    length: u64,
    body: impl Read,
) -> io::Result<()> {
    let connection = if request.keep_alive { "keep-alive" } else { "close" };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\n{headers}\
         Cache-Control: no-store\r\nConnection: {connection}\r\n\r\n"
    );
    stream.write_all(head.as_bytes())?;
    if request.is_head {
        return Ok(());
    }
    let mut body = body.take(length);
    let mut buffer = vec![0; 128 * 1024];
    let mut sent = 0;
    while sent < length {
        let read = body.read(&mut buffer)?;
        if read == 0 {
            // The file has become shorter, and only a closed connection can say so now.
            return Err(ErrorKind::UnexpectedEof.into());
        }
        stream.write_all(&buffer[..read])?;
        sent += read as u64;
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
enum Range {
    Everything,
    /// First and last byte.
    Part(u64, u64),
    Outside,
}

/// Anything but a single valid range means the whole file, as the standard allows.
fn parse_range(header: &str, size: u64) -> Range {
    let Some((first, last)) = header.strip_prefix("bytes=").and_then(|range| range.split_once('-')) else {
        return Range::Everything;
    };
    let is_number = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    if !is_number(first) || !is_number(last) {
        return Range::Everything;
    }
    // Numbers too large to parse are past any end.
    let number = |text: &str| text.parse::<u64>().unwrap_or(u64::MAX);
    match (first, last) {
        ("", "") => Range::Everything,
        ("", length) if number(length) == 0 || size == 0 => Range::Outside,
        ("", length) => Range::Part(size.saturating_sub(number(length)), size - 1),
        (first, _) if number(first) >= size => Range::Outside,
        (first, "") => Range::Part(number(first), size - 1),
        (first, last) if number(last) < number(first) => Range::Everything,
        (first, last) => Range::Part(number(first), number(last).min(size - 1)),
    }
}

/// Whether the other side has closed the connection.
fn has_left(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let result = stream.peek(&mut [0]);
    if stream.set_nonblocking(false).is_err() {
        return true;
    }
    match result {
        Ok(length) => length == 0,
        Err(error) => error.kind() != ErrorKind::WouldBlock,
    }
}

/// Percent-encodes a path segment. The result is also safe in HTML, scripts and headers.
pub fn encode(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(byte.into());
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn decode(text: &str) -> Option<String> {
    let mut decoded = Vec::new();
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        decoded.push(if byte == b'%' {
            let digits = [bytes.next()?, bytes.next()?];
            if !digits.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            u8::from_str_radix(str::from_utf8(&digits).ok()?, 16).ok()?
        } else {
            byte
        });
    }
    String::from_utf8(decoded).ok()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn understands_ranges() {
        for (header, expected) in [
            ("bytes=0-99", Range::Part(0, 99)),
            ("bytes=990-", Range::Part(990, 999)),
            ("bytes=990-2000", Range::Part(990, 999)),
            ("bytes=-10", Range::Part(990, 999)),
            ("bytes=-5000", Range::Part(0, 999)),
            ("bytes=1000-", Range::Outside),
            ("bytes=99999999999999999999999-", Range::Outside),
            ("bytes=-0", Range::Outside),
            ("bytes=5-4", Range::Everything),
            ("bytes=-", Range::Everything),
            ("bytes=+1-5", Range::Everything),
            ("bytes=0-1,5-6", Range::Everything),
            ("lines=0-1", Range::Everything),
            ("", Range::Everything),
        ] {
            assert_eq!(parse_range(header, 1000), expected, "{header}");
        }
        assert_eq!(parse_range("bytes=0-", 0), Range::Outside);
        assert_eq!(parse_range("bytes=-1", 0), Range::Outside);
    }

    #[test]
    fn encodes_paths_and_decodes_them_again() {
        let name = "Größe [1] #%20 '\"<😀>.mp4";
        let encoded = encode(name);
        assert!(encoded.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"%-._~".contains(&byte)));
        assert_eq!(decode(&encoded).as_deref(), Some(name));
        for broken in ["%", "%4", "%zz", "%+1", "%ff", "%é1"] {
            assert_eq!(decode(broken), None, "{broken}");
        }
    }

    #[test]
    fn odd_requests_are_refused() {
        for head in ["", " ", "GET", "GET /", "POST / HTTP/1.1", "GET %ff HTTP/1.1", "\u{16}\u{3}\u{1}"] {
            assert!(parse_request(head).is_none(), "{head:?}");
        }
        let request = parse_request("HEAD /a%20b?c HTTP/1.1\r\nACCEPT:text/html,*/*\r\nrange: bytes=0-\r\n:\r\n\r\n");
        let request = request.unwrap();
        assert_eq!((request.path.as_str(), request.is_head, request.wants_page), ("/a b", true, true));
        assert_eq!(request.range.as_deref(), Some("bytes=0-"));
        assert!(request.keep_alive);
    }
}
