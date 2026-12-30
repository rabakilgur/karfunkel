//! Runs real servers on free ports of 127.0.0.1.

use std::{
    collections::HashMap,
    env, fs,
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use karfunkel_core::{
    ffmpeg,
    share::{Media, Share},
};

const LOCAL: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0);
/// Seconds per segment.
const SEGMENT: f64 = 1.92;

/// A directory that is deleted at the end of the test.
struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path = env::temp_dir().join(format!("karfunkel-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// A video made by ffmpeg from a lavfi source and more arguments, separated by spaces.
    fn clip(&self, name: &str, arguments: &str) -> PathBuf {
        let path = self.0.join(name);
        let mut command = ffmpeg::command();
        command.args(["-v", "error", "-f", "lavfi", "-i"]).args(arguments.split_whitespace()).arg(&path);
        assert!(command.status().unwrap().success());
        path
    }

    fn file(&self, name: &str, content: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, content).unwrap();
        path
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Response {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

struct Client(TcpStream);

impl Client {
    fn new(share: &Share) -> Self {
        let url = share.urls().remove(0);
        let stream = TcpStream::connect(url.trim_start_matches("http://").trim_end_matches('/')).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        Self(stream)
    }

    fn send(&mut self, method: &str, path: &str, headers: &str) {
        write!(self.0, "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{headers}\r\n").unwrap();
    }

    fn receive_head(&mut self) -> (u16, HashMap<String, String>) {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            self.0.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        let headers = head.lines().filter_map(|line| line.split_once(": "));
        (status, headers.map(|(name, value)| (name.to_lowercase(), value.to_owned())).collect())
    }

    fn request(&mut self, method: &str, path: &str, headers: &str) -> Response {
        self.send(method, path, headers);
        let (status, headers) = self.receive_head();
        let length = if method == "HEAD" { 0 } else { headers["content-length"].parse().unwrap() };
        let mut body = vec![0; length];
        self.0.read_exact(&mut body).unwrap();
        Response { status, headers, body }
    }
}

fn get(share: &Share, path: &str, headers: &str) -> Response {
    Client::new(share).request("GET", path, headers)
}

fn page(share: &Share) -> String {
    let response = get(share, "/", "Accept: text/html,application/xhtml+xml,*/*;q=0.8\r\n");
    assert_eq!((response.status, response.headers["content-type"].as_str()), (200, "text/html; charset=utf-8"));
    String::from_utf8(response.body).unwrap()
}

fn file_url(share: &Share) -> String {
    let response = get(share, "/", "Accept: */*\r\n");
    assert_eq!(response.status, 302);
    response.headers["location"].clone()
}

/// The address of the live version without `index.m3u8`.
fn live_url(share: &Share) -> String {
    let page = page(share);
    let start = page.find("/live/").unwrap();
    page[start..].split("index.m3u8").next().unwrap().to_owned()
}

fn media(path: &Path, duration: f64) -> Media {
    Media { path: path.into(), duration, ..Media::default() }
}

/// Bytes that differ enough to notice any shift.
fn noise(length: u32) -> Vec<u8> {
    (0..length).map(|index| (index.wrapping_mul(2654435761) >> 24) as u8).collect()
}

/// How many ffmpeg processes work on a file with this name.
fn processes(name: &str) -> usize {
    let script = "(Get-CimInstance Win32_Process -Filter \"Name='ffmpeg.exe'\").CommandLine";
    let output = Command::new("powershell").args(["-NoProfile", "-Command", script]).output().unwrap();
    String::from_utf8_lossy(&output.stdout).lines().filter(|line| line.contains(name)).count()
}

/// The presentation times in seconds of all packets by stream.
fn packet_times(file: &Path) -> HashMap<u32, Vec<f64>> {
    let mut command = ffmpeg::command();
    command.args(["-v", "error", "-copyts", "-i"]).arg(file);
    let output = command.args(["-map", "0", "-c", "copy", "-f", "framecrc", "-"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    let mut times = HashMap::<u32, Vec<f64>>::new();
    for line in String::from_utf8_lossy(&output.stdout).lines().filter(|line| !line.starts_with('#')) {
        let fields: Vec<_> = line.split(',').map(str::trim).collect();
        // Transport streams count 90000 ticks per second, and ffmpeg lets them start at 1.4 seconds.
        let time = fields[2].parse::<f64>().unwrap() / 90000.0 - 1.4;
        times.entry(fields[0].parse().unwrap()).or_default().push(time);
    }
    times
}

/// ffmpeg's description of the streams.
fn describe(file: &Path) -> String {
    let output = ffmpeg::command().arg("-i").arg(file).output().unwrap();
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The decoded first stream of a kind.
fn decode(file: &Path, arguments: &str) -> Vec<u8> {
    let mut command = ffmpeg::command();
    command.args(["-v", "error", "-i"]).arg(file).args(arguments.split(' '));
    let output = command.arg("-").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    output.stdout
}

#[test]
fn serves_the_file_with_ranges() {
    let directory = Directory::new("ranges");
    let content = noise(3_000_000);
    let share = Share::start_at(media(&directory.file("clip.mp4", &content), 10.0), LOCAL).unwrap();
    let url = file_url(&share);
    let size = content.len();

    let mut client = Client::new(&share);
    let whole = client.request("GET", &url, "");
    assert_eq!((whole.status, whole.headers["accept-ranges"].as_str()), (200, "bytes"));
    assert!(whole.body == content);
    // The same connection goes on.
    let head = client.request("HEAD", &url, "");
    assert_eq!((head.status, head.headers["content-length"].clone()), (200, size.to_string()));

    for (range, first, last) in [
        ("bytes=0-99", 0, 99),
        ("bytes=2999000-", size - 1000, size - 1),
        ("bytes=-10", size - 10, size - 1),
        ("bytes=100-9999999", 100, size - 1),
    ] {
        let part = client.request("GET", &url, &format!("Range: {range}\r\n"));
        assert_eq!(part.status, 206, "{range}");
        assert_eq!(part.headers["content-range"], format!("bytes {first}-{last}/{size}"));
        assert!(part.body == content[first..=last], "{range}");
    }
    let outside = client.request("GET", &url, "Range: bytes=3000000-\r\n");
    assert_eq!((outside.status, outside.headers["content-range"].as_str()), (416, "bytes */3000000"));
    for range in ["bytes=9-1", "bytes=x-", "chapters=1-2", "bytes=0-1,4-5"] {
        let whole = client.request("GET", &url, &format!("Range: {range}\r\n"));
        assert_eq!((whole.status, whole.body.len()), (200, size), "{range}");
    }
}

#[test]
fn viewers_do_not_block_each_other() {
    let directory = Directory::new("parallel");
    let content = noise(30_000_000);
    let share = Share::start_at(media(&directory.file("clip.mp4", &content), 10.0), LOCAL).unwrap();
    let url = file_url(&share);

    // The first ones send nothing, and the last one accepts nothing.
    let _silent: Vec<_> = (0..5).map(|_| Client::new(&share)).collect();
    let mut stuck = Client::new(&share);
    stuck.send("GET", &url, "");
    thread::scope(|scope| {
        for start in [0, 15_000_000] {
            let (share, url, content) = (&share, &url, &content);
            scope.spawn(move || {
                let part = get(share, url, &format!("Range: bytes={start}-\r\n"));
                assert!(part.body == content[start..]);
            });
        }
    });
}

#[test]
fn nothing_else_is_reachable() {
    let directory = Directory::new("paths");
    let path = directory.file("clip.mp4", b"clip");
    directory.file("secret.txt", b"secret");
    let share = Share::start_at(media(&path, 10.0), LOCAL).unwrap();
    let file = file_url(&share);
    let (folder, live) = (file.strip_suffix("clip.mp4").unwrap(), live_url(&share));

    let beside_the_file =
        ["", "secret.txt", "../secret.txt", "..%2fsecret.txt", "%2e%2e%5csecret.txt", "clip.mp4/", "CLIP.MP4"];
    let beside_the_segments = ["../0/ffmpeg.log", "ffmpeg.log", "../lock", "-1.ts", "5.ts", "99999999999.ts"];
    let elsewhere = [
        "/video/clip.mp4",
        "/video/1/clip.mp4",
        "/live/1/index.m3u8",
        "/live/index.m3u8",
        "/favicon.ico",
        "//",
        "/../clip.mp4",
        "/C:/Windows/win.ini",
        "/%00",
        "*",
    ];
    let paths = beside_the_file.iter().map(|name| format!("{folder}{name}"));
    let paths = paths.chain(beside_the_segments.iter().map(|name| format!("{live}{name}")));
    for path in paths.chain(elsewhere.map(Into::into)) {
        assert_eq!(get(&share, &path, "").status, 404, "{path}");
    }
    assert_eq!(get(&share, &format!("{live}index.m3u8"), "").status, 200);
    assert_eq!(get(&share, "/hls.js", "").status, 200);
}

/// A website could point its own name at this computer and read the file through the visitor's browser.
#[test]
fn foreign_names_get_nothing() {
    let directory = Directory::new("hosts");
    let share = Share::start_at(media(&directory.file("clip.mp4", b"clip"), 10.0), LOCAL).unwrap();
    let file = file_url(&share);
    let computer = std::env::var("COMPUTERNAME").unwrap();
    let own = ["192.168.1.10".into(), "[fe80::1]:80".into(), "localhost:8080".into(), computer.to_lowercase()];
    for host in own.into_iter().chain([format!("{computer}.fritz.box:8080")]) {
        assert_eq!(get(&share, &file, &format!("Host: {host}\r\n")).status, 200, "{host}");
    }
    let foreign = ["evil.example".into(), "evil.example:80".into(), "192.168.1.10.evil.example".into(), "".into()];
    for host in foreign.into_iter().chain([format!("{computer}.evil.example")]) {
        assert_eq!(get(&share, &file, &format!("Host: {host}\r\n")).status, 403, "{host}");
    }
}

#[test]
fn broken_requests_end_the_connection() {
    let directory = Directory::new("broken");
    let share = Share::start_at(media(&directory.file("clip.mp4", b"clip"), 10.0), LOCAL).unwrap();
    let endless = format!("GET / HTTP/1.1\r\nX: {}", "x".repeat(100_000));
    for request in
        ["\r\n\r\n", "POST / HTTP/1.1\r\n\r\n", "\u{16}\u{3}\u{1}\r\n\r\n", "GET /% HTTP/1.1\r\n\r\n", &endless]
    {
        let mut client = Client::new(&share);
        let _ = client.0.write_all(request.as_bytes());
        assert!(matches!(client.0.read(&mut [0; 100]), Ok(0) | Err(_)));
    }
    page(&share);
}

#[test]
fn connections_end_while_ffmpeg_is_running() {
    let directory = Directory::new("inherited");
    let path = directory.file("clip.mp4", &noise(30_000_000));
    let share = Share::start_at(media(&path, 10.0), LOCAL).unwrap();
    let url = file_url(&share);
    let mut client = Client::new(&share);
    client.send("GET", &url, "");
    assert_eq!(client.receive_head().0, 200);
    // A process that starts now inherits the connection.
    let mut command = ffmpeg::command();
    let mut process =
        ffmpeg::spawn(command.args(["-v", "error", "-re", "-f", "lavfi", "-i", "nullsrc", "-f", "null", "-"])).unwrap();
    // The server cannot keep its promise of the length any more.
    fs::File::options().write(true).open(&path).unwrap().set_len(0).unwrap();
    client.0.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let end = client.0.read_to_end(&mut Vec::new());
    process.kill().unwrap();
    process.wait().unwrap();
    assert!(end.as_ref().map_or_else(|error| error.kind() == ErrorKind::ConnectionReset, |_| true), "{end:?}");
}

#[test]
fn a_taken_port_is_named() {
    // Windows hands out ports from 49152 on, so no other test can get this one in between.
    let (listener, port) =
        (20000..).find_map(|port| Some((TcpListener::bind((Ipv4Addr::LOCALHOST, port)).ok()?, port))).unwrap();
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    let error = Share::start_at(Media::default(), address).err().unwrap().to_string();
    assert!(error.contains(&port.to_string()), "{error}");
    drop(listener);

    let share = Share::start_at(Media::default(), address).unwrap();
    assert_eq!(share.urls(), [format!("http://127.0.0.1:{port}/")]);
    drop(share);
    // The port is free at once.
    Share::start_at(Media::default(), address).unwrap();
}

#[test]
fn copes_with_any_name_and_a_missing_duration() {
    let directory = Directory::new("names");
    let name = "Größe [1] #%20 & {{sources}} 😀.mp4";
    let path = directory.file(name, b"clip");
    let share = Share::start_at(media(&path, 0.0), LOCAL).unwrap();
    let html = page(&share);
    assert!(html.contains("<title>Größe [1] #%20 &amp; {{sources}} 😀.mp4</title>"), "{html}");
    assert!(!html.contains("/live/"));
    let url = file_url(&share);
    assert!(html.contains(&format!("\"{url}\"")));
    assert!(get(&share, &url, "").body == b"clip");
    for duration in [f64::NAN, f64::INFINITY, -1.0, 1e300] {
        share.set_media(media(&path, duration));
        page(&share);
    }
}

#[test]
fn transcodes_live_and_the_segments_fit_together() {
    let directory = Directory::new("live");
    let path = directory.clip(
        "Größe [1] #%20 😀.mkv",
        "testsrc2=s=640x360:r=24000/1001:d=100 -f lavfi -i sine=440:r=48000:d=100
         -c:v libx265 -preset ultrafast -x265-params log-level=error:keyint=250 -pix_fmt yuv420p10le -c:a ac3 -ac 6",
    );
    let media = Media {
        container: "mkv".into(),
        video_codec: Some("hevc".into()),
        audio_codec: Some("ac3".into()),
        audio_stream: Some(1),
        ..media(&path, 100.0)
    };
    let share = Share::start_at(media.clone(), LOCAL).unwrap();
    let live = live_url(&share);
    let playlist = String::from_utf8(get(&share, &format!("{live}index.m3u8"), "").body).unwrap();
    assert_eq!(playlist.matches("#EXTINF").count(), 52);
    assert!(playlist.ends_with("#EXTINF:2.080,\n51.ts\n#EXT-X-ENDLIST\n"));

    let load = |live: &str, index: u32| {
        let segment = get(&share, &format!("{live}{index}.ts"), "");
        assert_eq!((segment.status, segment.headers["content-type"].as_str()), (200, "video/mp2t"), "{index}");
        segment.body
    };
    let begin = Instant::now();
    let first = directory.file("first.ts", &load(&live, 0));
    assert!(begin.elapsed() < Duration::from_secs(5), "{:?}", begin.elapsed());
    let description = describe(&first);
    for expected in ["Video: h264", "yuv420p", "640x360", "Audio: aac (LC)", "48000 Hz, stereo"] {
        assert!(description.contains(expected), "{description}");
    }

    // Backwards, so that every segment comes from a process of its own.
    let last = 46..52;
    let mut separate: Vec<_> = last.clone().rev().map(|index| load(&live, index)).collect();
    separate.reverse();
    let mut times = HashMap::<u32, Vec<f64>>::new();
    for (index, segment) in last.clone().zip(&separate) {
        for (stream, packets) in packet_times(&directory.file("segment.ts", segment)) {
            let start = f64::from(index) * SEGMENT;
            assert!((packets[0] - start).abs() < 0.07, "segment {index}, stream {stream}: {}", packets[0]);
            times.entry(stream).or_default().extend(packets);
        }
    }
    for (stream, duration) in [(0, 1001.0 / 24000.0), (1, 1024.0 / 48000.0)] {
        let packets = &times[&stream];
        for pair in packets.windows(2) {
            assert!((pair[1] - pair[0] - duration).abs() < 0.0001, "stream {stream}: {pair:?}");
        }
        assert!((packets.last().unwrap() + duration - 100.0).abs() < 0.05);
    }

    // The sound is the same as from a single process.
    share.set_media(media);
    let live = live_url(&share);
    let single: Vec<_> = last.map(|index| load(&live, index)).collect();
    let [separate, single] = [separate, single].map(|segments| {
        let sound = decode(&directory.file("joined.ts", &segments.concat()), "-map 0:a -ac 1 -f s16le");
        sound.as_chunks().0.iter().map(|&pair| i16::from_le_bytes(pair)).collect::<Vec<_>>()
    });
    assert_eq!(separate.len(), single.len());
    assert!(single.iter().any(|&sample| sample > 1000));
    let difference = separate.iter().zip(&single).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    assert!(difference < 200, "{difference}");
}

#[test]
fn processes_end_with_their_file() {
    let directory = Directory::new("processes");
    // Counting the processes can take several seconds, and ffmpeg must still be busy then. That is why the film is large, and why the first count, which is the slowest, comes before ffmpeg starts.
    let one_second = directory.clip("one.mkv", "testsrc2=s=3840x2160:r=60:d=1 -c:v mpeg2video -q:v 31");
    let film = |name| {
        let path = directory.0.join(name);
        let mut command = ffmpeg::command();
        command.args(["-v", "error", "-stream_loop", "59", "-i"]).arg(&one_second).args(["-c", "copy"]).arg(&path);
        assert!(command.status().unwrap().success());
        path
    };
    let (first, second) = (film("first-film.mkv"), film("second-film.mkv"));
    assert_eq!(processes("-film"), 0);
    let share = Share::start_at(media(&first, 60.0), LOCAL).unwrap();
    let (old, old_file) = (live_url(&share), file_url(&share));
    assert_eq!(get(&share, &format!("{old}0.ts"), "").status, 200);
    assert_eq!(processes("first-film"), 1);

    // A download and a wait are under way.
    let mut download = Client::new(&share);
    download.send("GET", &old_file, "");
    assert_eq!(download.receive_head().0, 200);
    let mut waiting = Client::new(&share);
    waiting.send("GET", &format!("{old}25.ts"), "");
    share.set_media(media(&second, 60.0));
    assert_eq!(processes("first-film"), 0);
    let mut rest = Vec::new();
    let _ = download.0.read_to_end(&mut rest);
    assert!((rest.len() as u64) < fs::metadata(&first).unwrap().len());
    for path in [format!("{old}0.ts"), format!("{old}index.m3u8"), old_file] {
        assert_eq!(get(&share, &path, "").status, 404, "{path}");
    }

    assert_eq!(get(&share, &format!("{}0.ts", live_url(&share)), "").status, 200);
    assert_eq!(processes("second-film"), 1);
    let begin = Instant::now();
    drop(share);
    assert!(begin.elapsed() < Duration::from_secs(1), "{:?}", begin.elapsed());
    assert_eq!(processes("second-film"), 0);
}

#[test]
fn unusual_files_are_transcoded() {
    let directory = Directory::new("unusual");
    let clips = [
        ("sound.flac", "sine=440:d=6 -c:a flac", "flac", "Audio: aac"),
        ("silent.mkv", "testsrc2=s=640x360:d=6 -c:v ffv1", "mkv", "640x360"),
        // Too small for hardware encoders.
        ("tiny.mkv", "testsrc2=s=64x48:d=6 -c:v ffv1", "mkv", "64x48"),
        ("wide pixels.mkv", "testsrc2=s=721x575:d=6 -vf setsar=64/45 -c:v ffv1", "mkv", "1024x574"),
        ("tall.mkv", "testsrc2=s=2160x3840:d=6:r=10 -c:v mpeg2video", "mkv", "1080x1920"),
        ("late.ts", "testsrc2=s=640x360:d=6 -c:v mpeg2video -g 100 -output_ts_offset 5000", "mpegts", "640x360"),
    ];
    thread::scope(|scope| {
        for (name, arguments, container, expected) in clips {
            let directory = &directory;
            scope.spawn(move || {
                let path = directory.clip(name, arguments);
                let share = Share::start_at(Media { container: container.into(), ..media(&path, 6.0) }, LOCAL).unwrap();
                let live = live_url(&share);
                for index in [2, 0] {
                    let segment = get(&share, &format!("{live}{index}.ts"), "");
                    assert_eq!(segment.status, 200, "{name}");
                    let file = directory.file(&format!("{name}-{index}.ts"), &segment.body);
                    let start = packet_times(&file)[&0][0];
                    assert!((start - f64::from(index) * SEGMENT).abs() < 0.12, "{name}: {start}");
                    let description = describe(&file);
                    assert!(description.contains(expected), "{description}");
                }
            });
        }
    });
}

#[test]
fn files_of_a_single_segment_are_transcoded() {
    let directory = Directory::new("short");
    for (name, arguments) in [
        ("video.mkv", "testsrc2=s=640x360:r=25:d=2.4 -c:v ffv1"),
        ("sound.flac", "sine=440:r=48000:d=2.4 -c:a flac"),
        ("blink.mkv", "testsrc2=s=640x360:r=25:d=0.2 -c:v ffv1"),
    ] {
        let duration = if name == "blink.mkv" { 0.2 } else { 2.4 };
        let share = Share::start_at(media(&directory.clip(name, arguments), duration), LOCAL).unwrap();
        let live = live_url(&share);
        assert_eq!(get(&share, &format!("{live}1.ts"), "").status, 404);
        let segment = get(&share, &format!("{live}0.ts"), "");
        assert_eq!(segment.status, 200, "{name}");
        let times = packet_times(&directory.file("segment.ts", &segment.body));
        assert!((times[&0].last().unwrap() - duration).abs() < 0.07, "{name}: {times:?}");
    }
}

#[test]
fn hdr_becomes_sdr_with_a_similar_white() {
    let directory = Directory::new("hdr");
    // The 10-bit values are a white of 203 nits, as in menus and subtitles.
    for (transfer, name, white) in [("pq", "smpte2084", 573), ("hlg", "arib-std-b67", 721)] {
        let path = directory.clip(
            &format!("{transfer}.mkv"),
            &format!(
                "color=s=640x360:r=10:d=4,format=yuv420p10le,geq=lum={white}:cb=512:cr=512,\
                 setparams=color_primaries=bt2020:color_trc={name}:colorspace=bt2020nc -c:v ffv1"
            ),
        );
        let share = Share::start_at(Media { transfer: transfer.into(), ..media(&path, 4.0) }, LOCAL).unwrap();
        let segment = get(&share, &format!("{}0.ts", live_url(&share)), "").body;
        let file = directory.file(&format!("{transfer}.ts"), &segment);
        assert!(describe(&file).contains("bt709"), "{}", describe(&file));
        let brightness = decode(&file, "-frames:v 1 -f rawvideo")[0];
        assert!((190..=220).contains(&brightness), "{transfer}: {brightness}");
    }
}

#[test]
fn a_damaged_file_leaves_the_server_running() {
    let directory = Directory::new("damaged");
    let share = Share::start_at(media(&directory.file("damaged.mkv", &noise(100_000)), 60.0), LOCAL).unwrap();
    let live = live_url(&share);
    assert_eq!(get(&share, &format!("{live}3.ts"), "").status, 404);
    page(&share);
}
