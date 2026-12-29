//! Serves the current file to browsers on the local network.

mod http;
mod live;

use std::{
    env,
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, SocketAddrV4, TcpListener, ToSocketAddrs, UdpSocket},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    thread::{self, JoinHandle},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, anyhow};

use self::{http::Server, live::Live};

const DIRECTORY_PREFIX: &str = "karfunkel-share-";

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
    generation: u64,
    name: String,
    media: Media,
    live: Arc<Live>,
}

impl Share {
    /// Listens on every network interface. Fails with a readable message if the port is taken.
    pub fn start(media: Media, port: u16) -> Result<Self> {
        Self::start_at(media, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port))
    }

    /// For tests: listening on 127.0.0.1 only does not make the Windows firewall ask.
    #[doc(hidden)]
    pub fn start_at(media: Media, address: SocketAddrV4) -> Result<Self> {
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
        let directory = env::temp_dir().join(format!("{DIRECTORY_PREFIX}{}", unique_number()));
        fs::create_dir(&directory).context("Cannot create a directory for temporary files")?;
        let lock = OpenOptions::new().write(true).create_new(true).share_mode(0).open(directory.join("lock"))?;

        let server = Arc::new(Server::new(Shared::new(media, directory.clone())));
        let thread = thread::Builder::new().spawn({
            let server = server.clone();
            move || server.run(&listener)
        })?;
        Ok(Self { server, thread: Some(thread), address, directory, lock: Some(lock) })
    }

    /// Shares another file from now on.
    pub fn set_media(&self, media: Media) {
        self.server.replace(Shared::new(media, self.directory.clone()));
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
    fn new(media: Media, directory: PathBuf) -> Self {
        let name = media.path.file_name().unwrap_or(OsStr::new("video")).to_string_lossy().into_owned();
        let live = Arc::new(Live::new(media.clone(), directory));
        Self { generation: unique_number(), name, media, live }
    }

    fn file_url(&self) -> String {
        format!("/video/{}/{}", self.generation, http::encode(&self.name))
    }
}

/// The player for browsers.
fn page(shared: &Shared) -> String {
    let media = &shared.media;
    let has_live = shared.live.playlist().is_some();
    let mut sources = Vec::new();
    if media.plays_in_browsers() || !has_live {
        // Safari plays AV1 only on newer devices, and can say so in advance.
        let codec = match media.video_codec.as_deref() {
            Some("av1") => "; codecs=av01.0.08M.08",
            Some("vp9") => "; codecs=vp09.00.40.08",
            _ => "",
        };
        sources.push(format!(r#"["{}", "{}{codec}"]"#, shared.file_url(), media.content_type()));
    }
    if has_live {
        sources.push(format!(r#"["/live/{}/index.m3u8", "application/vnd.apple.mpegurl"]"#, shared.generation));
    }
    // The title comes last because it may contain anything.
    include_str!("share/page.html")
        .replace("{{sources}}", &format!("[{}]", sources.join(", ")))
        .replace("{{title}}", &escape(&shared.name))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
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
    if others.filter(|entry| fs::remove_dir_all(entry.path()).is_err()).count() == 0 {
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
    /// Whether browsers in general can play the file as it is. When unsure, no.
    pub fn plays_in_browsers(&self) -> bool {
        // Browsers play the first sound track. A higher index means that there may be others before the selected one.
        if self.audio_stream.is_some_and(|index| index > 1) {
            return false;
        }
        let video = self.video_codec.as_deref();
        let audio = self.audio_codec.as_deref();
        let is_common_picture = matches!(self.pixel_format.as_str(), "yuv420p" | "yuvj420p" | "nv12")
            && !matches!(self.transfer.as_str(), "pq" | "hlg");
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
        let leftover = env::temp_dir().join(format!("{DIRECTORY_PREFIX}0"));
        fs::create_dir_all(leftover.join("1")).unwrap();
        fs::write(leftover.join("lock"), "").unwrap();
        // A file that cannot be deleted yet, as while a virus scanner reads it, is left for the next start.
        fs::write(leftover.join("1").join("0.ts"), "").unwrap();
        let busy = OpenOptions::new().read(true).share_mode(0).open(leftover.join("1").join("0.ts")).unwrap();
        delete_leftovers();
        assert!(leftover.join("lock").exists());
        drop(busy);
        let clip = env::temp_dir().join(format!("karfunkel-test-files-{}.mkv", std::process::id()));
        let mut command = crate::ffmpeg::command();
        command.args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=d=20", "-c:v", "mpeg4"]).arg(&clip);
        assert!(command.status().unwrap().success());

        let local = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0);
        let share = Share::start_at(Media { path: clip.clone(), duration: 20.0, ..Media::default() }, local).unwrap();
        assert!(!leftover.exists());
        // Another running share is not a leftover.
        drop(Share::start_at(Media::default(), local).unwrap());
        let directory = share.directory.clone();
        assert!(directory.join("lock").exists());
        let live = share.server.current().live.clone();
        // Viewers may still have a file open.
        let _segment = live.segment(3, || false).unwrap();
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
        drop(share);
        assert!(!directory.exists());
        assert!(live.segment(3, || false).is_none());
        fs::remove_file(clip).unwrap();
    }
}
