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

use super::{
    DLNA_FLAGS, Shared,
    hdr::OnlyHdr10,
    live::Variant,
    page,
    subtitles::{Reader, to_srt},
    tracks::Patched,
};

const MAX_CONNECTIONS: usize = 64;
const MAX_HEADER: usize = 16 * 1024;
/// Only the pages of others take something, and none of them more than a command.
const MAX_BODY: usize = 64 * 1024;
/// Everything about a file may be read by TVs, whose player is a website of its own.
const FOR_ALL: &str = "Access-Control-Allow-Origin: *\r\n";
/// How long a connection may take for its next request.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a viewer may accept no data. Browsers do that while paused, and ask again if the connection has ended.
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);

type Pages = dyn Fn(&Request) -> Option<Answer> + Send + Sync;

pub struct Server {
    current: Mutex<Arc<Shared>>,
    pages: Mutex<Option<Arc<Pages>>>,
    connections: Mutex<HashMap<u64, TcpStream>>,
    /// Without the page for browsers.
    hidden: AtomicBool,
    stopped: AtomicBool,
}

/// What a browser wants.
pub struct Request {
    /// `GET`, `HEAD` or `POST`. The server answers `OPTIONS` itself.
    pub method: String,
    /// Decoded, without what follows a question mark.
    pub path: String,
    /// Names in lower case and their values.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Asked for under a name that is not this computer's.
    is_foreign: bool,
    is_http_1_1: bool,
}

/// What a page answers.
pub struct Answer {
    /// For example `200 OK`.
    pub status: &'static str,
    /// For example `text/html; charset=utf-8`.
    pub kind: &'static str,
    pub body: Vec<u8>,
}

impl Request {
    /// The value of a header, whose name has to be in lower case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str())
    }

    fn is_head(&self) -> bool {
        self.method == "HEAD"
    }

    fn keep_alive(&self) -> bool {
        self.is_http_1_1 && self.header("connection").is_none_or(|value| !value.eq_ignore_ascii_case("close"))
    }

    fn range(&self) -> Option<&str> {
        // The address never stands for other content, so there is nothing a condition could compare.
        self.header("range").filter(|_| self.header("if-range").is_none())
    }
}

impl Server {
    pub fn new(shared: Shared) -> Self {
        Self {
            current: Mutex::new(Arc::new(shared)),
            pages: Mutex::default(),
            connections: Mutex::default(),
            hidden: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
        }
    }

    pub fn current(&self) -> Arc<Shared> {
        lock(&self.current).clone()
    }

    pub fn set_pages(&self, pages: Arc<Pages>) {
        *lock(&self.pages) = Some(pages);
    }

    pub fn show_page(&self, shown: bool) {
        self.hidden.store(!shown, Ordering::Relaxed);
    }

    /// Shares something else and ends everything that still belongs to the previous file.
    pub fn replace(&self, shared: Shared) {
        let previous = std::mem::replace(&mut *lock(&self.current), Arc::new(shared));
        // Stopping takes a moment, in which viewers of the new file may already come.
        self.disconnect();
        previous.stop();
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        lock(&self.current).stop();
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
            let pages = lock(&self.pages).clone();
            let hidden = request.path == "/" && self.hidden.load(Ordering::Relaxed);
            answer(&shared, hidden, pages.as_deref(), stream, &request)?;
            if !request.keep_alive() {
                break;
            }
        }
        Ok(())
    }
}

/// `None` if the connection ended or sent something else.
fn read_request(stream: &TcpStream, buffer: &mut Vec<u8>) -> io::Result<Option<Request>> {
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    let end = loop {
        if let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break end + 4;
        }
        if buffer.len() > MAX_HEADER || !read_more(stream, buffer, deadline)? {
            return Ok(None);
        }
    };
    let request = parse_request(&String::from_utf8_lossy(&buffer[..end]));
    buffer.drain(..end);
    let Some(mut request) = request else { return Ok(None) };
    let length = request.header("content-length").map_or(Ok(0), str::parse::<usize>);
    let Some(length) =
        length.ok().filter(|&length| length <= MAX_BODY && request.header("transfer-encoding").is_none())
    else {
        return Ok(None);
    };
    while buffer.len() < length {
        if !read_more(stream, buffer, deadline)? {
            return Ok(None);
        }
    }
    request.body = buffer.drain(..length).collect();
    Ok(Some(request))
}

/// Returns whether anything came in time.
fn read_more(mut stream: &TcpStream, buffer: &mut Vec<u8>, deadline: Instant) -> io::Result<bool> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Ok(false);
    }
    stream.set_read_timeout(Some(left))?;
    let mut chunk = [0; 4096];
    let length = stream.read(&mut chunk)?;
    buffer.extend_from_slice(&chunk[..length]);
    Ok(length > 0)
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
    if !["GET", "HEAD", "POST", "OPTIONS"].contains(&method) {
        return None;
    }
    let path = decode(target.split('?').next()?)?;
    let headers = lines.filter_map(|line| line.split_once(':'));
    let headers: Vec<_> = headers.map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned())).collect();
    let is_foreign = headers.iter().any(|(name, value)| name == "host" && !is_own_name(value));
    let (method, is_http_1_1) = (method.to_owned(), version == "HTTP/1.1");
    Some(Request { method, path, headers, body: Vec::new(), is_foreign, is_http_1_1 })
}

fn answer(
    shared: &Shared,
    hidden: bool,
    pages: Option<&Pages>,
    stream: &TcpStream,
    request: &Request,
) -> io::Result<()> {
    let text = |status, kind, body: &str| send(stream, request, status, kind, "", body.len() as u64, body.as_bytes());
    if request.is_foreign {
        return text("403 Forbidden", "text/plain", "Use the address that Karfunkel shows.");
    }
    if request.method == "OPTIONS" {
        // The players of TVs are websites, whose browser asks first whether they may read this. Everything else has to stay closed to websites.
        let is_open = ["/video/", "/live/", "/subtitles/"].iter().any(|folder| request.path.starts_with(folder));
        if !is_open {
            return text("404 Not Found", "text/plain", "Not found");
        }
        let headers = format!(
            "{FOR_ALL}Access-Control-Allow-Methods: GET, HEAD\r\nAccess-Control-Allow-Headers: Accept-Encoding, Content-Type, Range\r\n"
        );
        return send(stream, request, "200 OK", "text/plain", &headers, 0, io::empty());
    }
    if request.method != "POST" && !hidden && answer_viewer(shared, stream, request)? {
        return Ok(());
    }
    match pages.and_then(|pages| pages(request)) {
        Some(Answer { status, kind, body }) => {
            // Another website could show such a page invisibly, and let its visitors press the buttons.
            let headers = "Content-Security-Policy: frame-ancestors 'none'\r\n";
            send(stream, request, status, kind, headers, body.len() as u64, &body[..])
        }
        None => text("404 Not Found", "text/plain", "Not found"),
    }
}

/// Returns `false` if there is nothing at this address.
fn answer_viewer(shared: &Shared, stream: &TcpStream, request: &Request) -> io::Result<bool> {
    let text = |kind, headers, body: &str| {
        send(stream, request, "200 OK", kind, headers, body.len() as u64, body.as_bytes()).map(|()| true)
    };
    let path = request.path.as_str();
    if path == "/" {
        if request.header("accept").is_some_and(|kinds| kinds.contains("text/html")) {
            return text("text/html; charset=utf-8", "", &page(shared));
        }
        let location = format!("Location: {}\r\n", shared.file_url(""));
        return send(stream, request, "302 Found", "text/plain", &location, 0, io::empty()).map(|()| true);
    }
    if path == "/hls.js" {
        return text("text/javascript; charset=utf-8", "", include_str!("hls.light.min.js"));
    }
    if let Some(path) = path.strip_prefix(&format!("/video/{}/", shared.generation)) {
        let only_hdr10 = path.strip_prefix("hdr10/");
        let path = only_hdr10.unwrap_or(path);
        let name = path.strip_prefix("sound/").filter(|_| shared.sound.is_some());
        let patch = shared.sound.as_ref().filter(|_| name.is_some());
        if name.unwrap_or(path) == shared.name
            && let Ok(file) = File::open(&shared.media.path)
        {
            let headers = dlna_headers(shared, request, true);
            let file = Patched { file, patch };
            let kind = shared.media.content_type();
            return match only_hdr10 {
                Some(_) => send_file(stream, request, kind, &headers, OnlyHdr10(file)),
                None => send_file(stream, request, kind, &headers, file),
            }
            .map(|()| true);
        }
    }
    if let Some(id) = path.strip_prefix(&shared.texts_url()).and_then(|name| name.strip_suffix(".srt"))
        && let Some(subtitle) = shared.subtitle(id).filter(|subtitle| subtitle.is_text())
        && let Ok(mut reader) = shared.texts.read(&subtitle, &shared.offer().subtitles.clone())
    {
        // Devices that want this format read it once and to the end.
        let mut cues = String::new();
        while let Some(more) = reader.next()? {
            if more.is_empty() && has_left(stream) {
                return Err(ErrorKind::ConnectionAborted.into());
            }
            cues.push_str(&more);
        }
        return text("text/srt; charset=utf-8", FOR_ALL, &to_srt(&cues));
    }
    if let Some(id) = path.strip_prefix(&shared.texts_url()).and_then(|name| name.strip_suffix(".vtt"))
        && let Some(subtitle) = shared.subtitle(id).filter(|subtitle| subtitle.is_text())
    {
        let all = shared.offer().subtitles.clone();
        return match shared.texts.read(&subtitle, &all) {
            Ok(reader) => send_text(stream, request, reader).map(|()| true),
            Err(error) => {
                log::warn!("cannot share subtitles: {error:#}");
                Ok(false)
            }
        };
    }
    if let Some((variant, name)) = path.strip_prefix(&shared.live_url()).and_then(|path| path.split_once('/'))
        && let Some(variant) = shared.variant(variant)
    {
        if name == "index.m3u8"
            && let Some(playlist) = shared.live.playlist()
        {
            return text("application/vnd.apple.mpegurl", FOR_ALL, &playlist);
        }
        if let Some(index) = name.strip_suffix(".ts").and_then(|index| index.parse().ok())
            && let Some(file) = shared.live.segment(&variant, index, || has_left(stream))
        {
            return send_file(stream, request, "video/mp2t", "", file).map(|()| true);
        }
        if let Some(first) = name.strip_prefix("from-").and_then(|name| name.strip_suffix(".ts")?.parse::<u32>().ok())
            && let Some(last) = shared.live.segments().checked_sub(1)
        {
            // The file can be a little longer than its segments.
            return send_endless(shared, stream, request, &variant, first.min(last)).map(|()| true);
        }
    }
    Ok(false)
}

/// Sends subtitles as they are converted, because that can take minutes for a large file.
fn send_text(mut stream: &TcpStream, request: &Request, mut reader: Reader) -> io::Result<()> {
    // Without chunks, only the end of the connection says where the text ends.
    let (ending, is_chunked) =
        if request.is_http_1_1 { ("Transfer-Encoding: chunked", true) } else { ("Connection: close", false) };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/vtt; charset=utf-8\r\n{ending}\r\n{FOR_ALL}Cache-Control: no-store\r\n\r\n"
    );
    stream.write_all(head.as_bytes())?;
    if request.is_head() {
        return Ok(());
    }
    while let Some(cues) = reader.next()? {
        if cues.is_empty() {
            if has_left(stream) {
                return Err(ErrorKind::ConnectionAborted.into());
            }
        } else if is_chunked {
            stream.write_all(format!("{:x}\r\n{cues}\r\n", cues.len()).as_bytes())?;
        } else {
            stream.write_all(cues.as_bytes())?;
        }
    }
    if is_chunked { stream.write_all(b"0\r\n\r\n") } else { Ok(()) }
}

/// What DLNA devices want to read before they play something. Others don't ask for it.
fn dlna_headers(shared: &Shared, request: &Request, seekable: bool) -> String {
    let mut headers = String::new();
    if request.header("getcontentfeatures.dlna.org").is_some() || request.header("transfermode.dlna.org").is_some() {
        let abilities = if seekable { "DLNA.ORG_OP=01;DLNA.ORG_CI=0" } else { "DLNA.ORG_OP=00;DLNA.ORG_CI=1" };
        headers = format!("transferMode.dlna.org: Streaming\r\ncontentFeatures.dlna.org: {abilities};{DLNA_FLAGS}\r\n");
    }
    // Samsung's way of finding subtitles.
    if request.header("getcaptioninfo.sec").is_some()
        && let Some(host) = request.header("host")
    {
        let offer = shared.offer();
        let shown = offer.subtitle.and_then(|index| offer.subtitles.get(index)).filter(|subtitle| subtitle.is_text());
        if let Some(subtitle) = shown {
            headers.push_str(&format!("CaptionInfo.sec: http://{host}{}{}.srt\r\n", shared.texts_url(), subtitle.id()));
        }
    }
    headers
}

/// Sends the converted version from a segment on as if it were one file, for devices that don't know playlists.
fn send_endless(
    shared: &Shared,
    mut stream: &TcpStream,
    request: &Request,
    variant: &Variant,
    first: u32,
) -> io::Result<()> {
    let headers = dlna_headers(shared, request, false);
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: video/mpeg\r\n{headers}{FOR_ALL}Accept-Ranges: none\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes())?;
    if request.is_head() {
        return Ok(());
    }
    // A paused device takes nothing for as long as the pause lasts, and does not ask again. One that is gone does not answer Windows either.
    stream.set_write_timeout(None)?;
    for index in first..shared.live.segments() {
        let Some(mut file) = shared.live.segment(variant, index, || has_left(stream)) else { break };
        io::copy(&mut file, &mut stream)?;
    }
    // Only the end of the connection says that this was all.
    Err(ErrorKind::ConnectionAborted.into())
}

fn send_file(
    stream: &TcpStream,
    request: &Request,
    kind: &str,
    headers: &str,
    mut file: impl Read + Seek,
) -> io::Result<()> {
    let size = file.seek(SeekFrom::End(0))?;
    file.rewind()?;
    let common = format!("Accept-Ranges: bytes\r\n{FOR_ALL}{headers}");
    match request.range().map_or(Range::Everything, |range| parse_range(range, size)) {
        Range::Everything => send(stream, request, "200 OK", kind, &common, size, file),
        Range::Part(first, last) => {
            file.seek(SeekFrom::Start(first))?;
            let headers = format!("{common}Content-Range: bytes {first}-{last}/{size}\r\n");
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
    let connection = if request.keep_alive() { "keep-alive" } else { "close" };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\n{headers}\
         Cache-Control: no-store\r\nConnection: {connection}\r\n\r\n"
    );
    stream.write_all(head.as_bytes())?;
    if request.is_head() {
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
        for head in ["", " ", "GET", "GET /", "PUT / HTTP/1.1", "GET %ff HTTP/1.1", "\u{16}\u{3}\u{1}"] {
            assert!(parse_request(head).is_none(), "{head:?}");
        }
        let request = parse_request("HEAD /a%20b?c HTTP/1.1\r\nACCEPT:text/html,*/*\r\nrange: bytes=0-\r\n:\r\n\r\n");
        let request = request.unwrap();
        assert_eq!(
            (request.path.as_str(), request.is_head(), request.header("accept")),
            ("/a b", true, Some("text/html,*/*"))
        );
        assert_eq!(request.range(), Some("bytes=0-"));
        assert!(request.keep_alive());
    }
}
