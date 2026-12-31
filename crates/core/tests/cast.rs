//! Casts to TVs made up for these tests, all on 127.0.0.1.

mod tv;

use std::{
    env, fs,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream, UdpSocket},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};

use karfunkel_core::{
    cast::{Cast, Device, End, Hdr, Network, Order, Phase, Report, Search, Source, Status, Version},
    ffmpeg,
    share::{Media, Offer, SOURCE, Share, Subtitle},
};
use tv::Tv;

const LENGTH: f64 = 60.;

/// A video that is deleted at the end of the test.
struct Clip(PathBuf);

impl Clip {
    fn new(name: &str, codecs: &str) -> Self {
        let folder = env::temp_dir().join(format!("karfunkel-cast-{}-{name}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let subtitles = folder.join("a.srt");
        fs::write(&subtitles, "1\n00:00:01,000 --> 00:00:50,000\nHello\n").unwrap();
        let mut command = ffmpeg::command();
        command.args(["-v", "error", "-f", "lavfi", "-i"]).arg(format!("testsrc2=s=320x180:r=10:d={LENGTH}"));
        command.args(["-f", "lavfi", "-i"]).arg(format!("sine=d={LENGTH}"));
        command.args(["-pix_fmt", "yuv420p"]).args(codecs.split(' ')).arg(folder.join(name));
        assert!(command.status().unwrap().success());
        Self(folder.join(name))
    }

    fn subtitles(&self) -> Vec<Subtitle> {
        let text = |language: &str| Subtitle {
            file: Some(self.0.with_file_name("a.srt")),
            codec: "subrip".into(),
            language: Some(language.into()),
            ..Subtitle::default()
        };
        vec![text("de"), text("en")]
    }

    fn share(&self, container: &str, video: &str, audio: &str) -> Share {
        let media = Media {
            path: self.0.clone(),
            duration: LENGTH,
            container: container.into(),
            video_codec: Some(video.into()),
            audio_codec: Some(audio.into()),
            pixel_format: "yuv420p".into(),
            audio_stream: Some(1),
            width: 320,
            height: 180,
            ..Media::default()
        };
        let offer = Offer { subtitles: self.subtitles(), subtitle: Some(1), ..Offer::default() };
        Share::start_at(media, offer, SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap()
    }
}

impl Drop for Clip {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

const H264: &str = "-c:v libx264 -preset ultrafast -c:a aac -movflags +faststart";
const MPEG4: &str = "-c:v mpeg4 -c:a mp3";

/// A connection to a TV that was found.
struct Room {
    device: Device,
    cast: Cast,
    reports: Receiver<Report>,
    /// Which sources the TV got, by their numbers, and which version of them.
    versions: Arc<Mutex<Vec<(u64, Version)>>>,
    tv: Tv,
}

fn find(chromecast: Option<&Tv>, dlna: Option<&Tv>) -> (Network, Vec<Device>) {
    let (mdns, ssdp) = tv::announce(chromecast, dlna, (0, 0));
    let network = Network::Local { mdns, ssdp, announced: 0 };
    let (sender, found) = mpsc::channel();
    let _search = Search::start(network, move |devices| drop(sender.send(devices)));
    let devices = found.recv_timeout(Duration::from_secs(10)).expect("the TV is found");
    (network, devices)
}

impl Room {
    fn new(tv: Tv, is_chromecast: bool) -> Self {
        let (network, devices) = if is_chromecast { find(Some(&tv), None) } else { find(None, Some(&tv)) };
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].is_chromecast(), is_chromecast);
        assert_eq!(devices[0].name, if is_chromecast { "Living room" } else { "Bedroom & TV" });
        let (sender, reports) = mpsc::channel();
        let versions = Arc::<Mutex<Vec<(u64, Version)>>>::default();
        let numbers = versions.clone();
        let report = move |report| match report {
            Report::Version(number, version) => numbers.lock().unwrap().push((number, version)),
            report => drop(sender.send(report)),
        };
        let cast = Cast::start(network, devices[0].clone(), None, report).unwrap();
        let first = reports.recv_timeout(Duration::from_secs(10)).unwrap();
        let Report::Connected(status) = first else { panic!("{first:?}") };
        assert_eq!((status.volume, status.muted), (Some(40.), Some(false)));
        Self { device: devices[0].clone(), cast, reports, versions, tv }
    }

    /// Waits for a report that is as wanted.
    fn wait(&self, what: &str, wanted: impl Fn(&Report) -> bool) -> Report {
        let end = Instant::now() + Duration::from_secs(25);
        let mut last = None;
        while Instant::now() < end {
            if let Ok(report) = self.reports.recv_timeout(Duration::from_millis(100)) {
                if wanted(&report) {
                    return report;
                }
                last = Some(report);
            }
        }
        panic!("{what}: {last:?}, {:#?}", self.tv.screen());
    }

    fn wait_for(&self, number: u64, phase: Phase, time: f64) -> Status {
        let close = |status: &Status| (status.time_at(Instant::now()) - time).abs() < 5.;
        let report = self.wait(&format!("{phase:?} at {time}"), |report| {
            matches!(report, Report::Status(n, status) if *n == number && status.phase == phase && close(status))
        });
        let Report::Status(_, status) = report else { unreachable!() };
        status
    }

    fn end(&self) -> End {
        let Report::Ended(end) = self.wait("the end", |report| matches!(report, Report::Ended(_))) else {
            unreachable!()
        };
        end
    }
}

/// Everything the window can do, for either kind of TV.
fn plays_and_obeys(room: &Room, start: f64) {
    room.wait_for(1, Phase::Playing, start);
    room.cast.order(Order::Pause);
    room.wait_for(1, Phase::Paused, start);
    room.cast.order(Order::Play);
    room.wait_for(1, Phase::Playing, start);
    room.cast.order(Order::Seek(45.));
    room.wait_for(1, Phase::Playing, 45.);
    room.cast.order(Order::Volume(70.));
    room.cast.order(Order::Mute(true));
    room.tv.wait("volume", |screen| screen.volume == 70. && screen.muted);
    room.tv.screen().set_volume(20.);
    room.wait("the TV's own volume", |report| {
        matches!(report, Report::Status(1, status) if status.volume == Some(20.) && status.muted == Some(true))
    });
    room.tv.screen().remote("PAUSED");
    room.wait(
        "the TV's own pause",
        |report| matches!(report, Report::Status(1, status) if status.phase == Phase::Paused),
    );
}

#[test]
fn a_chromecast_plays_a_file_as_it_is() {
    let clip = Clip::new("a.mp4", H264);
    let share = clip.share("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
    let room = Room::new(tv::chromecast(), true);
    room.cast.load(1, share.source("Film".into(), None), 20., true);
    plays_and_obeys(&room, 20.);
    let screen = room.tv.screen().clone();
    assert!(screen.url.as_ref().unwrap().contains("/video/"), "{screen:#?}");
    assert_eq!((screen.subtitles.len(), screen.shown), (2, Some(1)));
    // Other subtitles do not interrupt it.
    let mut source = share.source("Film".into(), None);
    for shown in [Some(0), None] {
        source.shown = shown;
        room.cast.load(1, source.clone(), 45., true);
        room.tv.wait("subtitles", |screen| screen.shown == shown);
    }
    assert_eq!(room.tv.screen().has("LOAD"), 1);
    let tv = room.tv.clone();
    drop(room);
    tv.wait("the goodbye", |screen| screen.has("STOP receiver-0") == 1);
}

#[test]
fn a_chromecast_gets_what_it_cannot_play_converted() {
    let clip = Clip::new("a.mkv", MPEG4);
    let share = clip.share("mkv", "mpeg4", "mp3");
    let room = Room::new(tv::chromecast(), true);
    room.cast.load(1, share.source("Film".into(), None), 30., false);
    room.wait_for(1, Phase::Paused, 30.);
    let url = room.tv.screen().url.clone().unwrap();
    assert!(url.contains("/live/") && url.ends_with("/original/index.m3u8"), "{url}");
    assert_eq!(room.tv.screen().has(".ts"), 1, "it starts right there");
}

#[test]
fn what_a_chromecast_refuses_is_converted() {
    let clip = Clip::new("b.mp4", H264);
    let share = clip.share("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
    let tv = tv::chromecast();
    tv.screen().refuses = "video/mp4".into();
    let room = Room::new(tv, true);
    room.cast.load(1, share.source("Film".into(), None), 10., true);
    room.wait_for(1, Phase::Playing, 10.);
    assert!(room.tv.screen().url.as_ref().unwrap().ends_with("index.m3u8"));
    room.tv.screen().refuses = "".into();
    room.cast.load(2, share.source("Another".into(), None), 0., true);
    assert!(matches!(room.end(), End::Failed(reason) if reason.contains("can't play")));
}

#[test]
fn a_chromecast_says_how_it_ends() {
    let clip = Clip::new("c.mp4", H264);
    let share = clip.share("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
    let room = Room::new(tv::chromecast(), true);
    room.cast.load(1, share.source("Film".into(), None), 58., true);
    room.wait_for(1, Phase::Finished, 60.);
    // Then the next one comes, and somebody ends that with the TV's remote.
    room.cast.load(2, share.source("Next".into(), None), 5., true);
    room.wait_for(2, Phase::Playing, 5.);
    room.tv.screen().remote("IDLE");
    assert_eq!(room.end(), End::Stopped);

    let room = Room::new(tv::chromecast(), true);
    room.cast.load(1, share.source("Film".into(), None), 5., true);
    room.wait_for(1, Phase::Playing, 5.);
    room.tv.unplug();
    assert_eq!(room.end(), End::Gone);
}

#[test]
fn a_dlna_tv_plays_a_file_as_it_is() {
    let clip = Clip::new("d.mp4", H264);
    let share = clip.share("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
    let room = Room::new(tv::dlna("video/mp4 video/mpeg"), false);
    room.cast.load(1, share.source("Film & \"more\" <1>".into(), None), 20., true);
    plays_and_obeys(&room, 20.);
    let screen = room.tv.screen().clone();
    assert!(screen.url.as_ref().unwrap().contains("/video/"), "{screen:#?}");
    assert!(screen.subtitles.len() == 1 && screen.has("fetch 200 /subtitles/") == 1, "{screen:#?}");
    let tv = room.tv.clone();
    drop(room);
    tv.wait("the goodbye", |screen| screen.log.last().is_some_and(|line| line == "Stop"));
}

#[test]
fn a_dlna_tv_gets_one_long_stream() {
    let clip = Clip::new("e.mkv", MPEG4);
    let share = clip.share("mkv", "mpeg4", "mp3");
    // It does not know the file's own type.
    let room = Room::new(tv::dlna("video/mp4 video/mpeg"), false);
    room.cast.load(1, share.source("Film".into(), None), 20., true);
    plays_and_obeys(&room, 20.);
    let screen = room.tv.screen().clone();
    assert_eq!(screen.has("type video/mpeg"), 2, "a jump starts another stream: {screen:#?}");
    assert!(screen.url.as_ref().unwrap().ends_with("/from-23.ts"), "{screen:#?}");
}

#[test]
fn a_tv_by_hisense_jumps_and_shows_subtitles() {
    let clip = Clip::new("l.mkv", H264);
    let share = clip.share("mkv", "h264", "aac");
    let tv = tv::dlna("video/x-matroska video/mpeg");
    (tv.screen().vidaa, tv.screen().slow) = (true, Duration::from_secs(2));
    let room = Room::new(tv, false);
    let mut source = share.source("Film".into(), None);
    source.hdr = room.device.hdr();
    let subtitles = clip.subtitles();
    // It only shows subtitles that are in the picture.
    room.cast.load(1, source.clone(), 20., true);
    plays_and_obeys(&room, 20.);
    let screen = room.tv.screen().clone();
    let url = screen.url.as_ref().unwrap();
    assert!(url.contains("/live/") && url.contains('+') && url.ends_with("/index.m3u8"), "{screen:#?}");
    assert_eq!(screen.has("SetAVTransportURI"), 1, "a jump does not load it again: {screen:#?}");
    // Without them it gets the file, and goes on where it was.
    source.shown = None;
    room.cast.load(2, source.clone(), 45., true);
    let end = Instant::now() + Duration::from_secs(8);
    let mut last = None;
    while Instant::now() < end {
        if let Ok(Report::Status(2, status)) = room.reports.recv_timeout(Duration::from_millis(100)) {
            if status.phase == Phase::Playing {
                assert!((44.0..60.).contains(&status.time), "{status:?}, {:#?}", room.tv.screen());
            }
            last = Some(status);
        }
    }
    assert_eq!(last.unwrap().phase, Phase::Playing);
    let screen = room.tv.screen().clone();
    assert!(screen.url.as_ref().unwrap().contains("/only-hdr10/video/") && screen.time() > 44., "{screen:#?}");
    // Other subtitles get no new number from the app. The first ones need the converted version, and from then on it stays that one.
    let loads = room.tv.screen().has("SetAVTransportURI");
    let show = |subtitle: Option<usize>, then, time| {
        let offer = Offer { subtitles: subtitles.clone(), subtitle, then, ..Offer::default() };
        share.set_offer(offer);
        room.cast.load(2, Source { hdr: source.hdr, ..share.source("Film".into(), None) }, time, true);
    };
    let (converted, still) = (Version::Converted, Version::StillConverted);
    let versions = |wanted: &[Version]| {
        let deadline = Instant::now() + Duration::from_secs(8);
        let known = || room.versions.lock().unwrap().iter().map(|(_, version)| *version).collect::<Vec<_>>();
        while !known().ends_with(wanted) {
            assert!(Instant::now() < deadline, "{wanted:?}, {:?}", known());
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    show(Some(1), None, 45.);
    room.tv.wait("subtitles", |screen| screen.url.as_ref().unwrap().contains("/live/"));
    // Others while it loads do not start that over.
    show(Some(0), None, 45.);
    versions(&[Version::Original, converted, converted]);
    room.wait_for(2, Phase::Playing, 48.);
    let jumps = room.tv.screen().has("Seek");
    show(None, None, 45.);
    room.tv.wait("no subtitles", |screen| screen.has("Seek") > jumps);
    // A passage with subtitles starts where the app says, and the end of it changes nothing for the TV.
    let end = 13.;
    show(Some(1), Some((end, None)), 5.);
    room.wait_for(2, Phase::Playing, 5.);
    room.tv.wait("the end of the passage", |screen| (end..end + 5.).contains(&screen.time()));
    let jumps = room.tv.screen().has("Seek");
    show(None, None, end);
    versions(&[still, converted, still]);
    let screen = room.tv.screen().clone();
    assert_eq!((screen.has("SetAVTransportURI"), screen.has("Seek")), (loads + 1, jumps), "{screen:#?}");
    // Only a new number brings the file back.
    room.cast.load(3, Source { hdr: source.hdr, ..share.source("Film".into(), None) }, 15., true);
    room.wait_for(3, Phase::Playing, 15.);
    assert!(room.tv.screen().url.as_ref().unwrap().contains("/video/"));
}

#[test]
fn a_tv_gets_the_hdr_that_is_chosen() {
    let hdr = "-vf setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc";
    let clip = Clip::new("hdr.mkv", &format!("{H264} {hdr}"));
    let media = Media {
        path: clip.0.clone(),
        duration: LENGTH,
        container: "mkv".into(),
        video_codec: Some("hevc".into()),
        transfer: "pq".into(),
        width: 3840,
        height: 1744,
        ..Media::default()
    };
    let subtitle =
        Subtitle { file: Some(clip.0.with_file_name("a.srt")), codec: "subrip".into(), ..Subtitle::default() };
    let offer = Offer { subtitles: vec![subtitle], subtitle: Some(0), ..Offer::default() };
    let share = Share::start_at(media, offer, SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
    let (shown, lower) = (share.source("Film".into(), None), share.source("Film".into(), Some(1080)));
    let mut source = Source { shown: None, ..shown.clone() };

    let device = |chromecast, vidaa| {
        let tv = if chromecast { tv::chromecast() } else { tv::dlna("video/x-matroska video/mpeg") };
        tv.screen().vidaa = vidaa;
        let (_, devices) = if chromecast { find(Some(&tv), None) } else { find(None, Some(&tv)) };
        devices[0].clone()
    };
    let (chromecast, usual, hisense) = (device(true, false), device(false, false), device(false, true));
    // Hisense shows both additions in grey, and gets no HDR with subtitles, as they are in the picture there.
    assert_eq!((usual.hdr(), chromecast.hdr()), (Hdr::default(), Hdr::default()));
    assert_eq!(hisense.hdr(), Hdr { on: true, hdr10_plus: false, dolby_vision: false });
    let choices =
        [&source, &shown, &lower].map(|source| [&usual, &hisense, &chromecast].map(|tv| tv.takes_hdr(source)));
    assert_eq!(
        choices,
        [[Some(true), Some(true), None], [Some(true), Some(false), None], [Some(false), Some(false), None]]
    );
    assert_eq!(usual.takes_hdr(&Source { is_hdr: false, ..source.clone() }), None);

    let room = Room::new(tv::dlna("video/x-matroska video/mpeg"), false);
    let address = |number, source: &Source| {
        room.cast.load(number, source.clone(), 10., true);
        room.wait_for(number, Phase::Playing, 10.);
        room.tv.screen().url.clone().unwrap()
    };
    let as_it_is = address(1, &source);
    assert!(as_it_is.contains("/video/") && as_it_is.ends_with(&source.file.as_ref().unwrap().0), "{as_it_is}");
    source.hdr.dolby_vision = false;
    let url = address(2, &source);
    assert!(url.contains("/no-dolby-vision/video/"), "{url}");
    source.hdr.on = false;
    let url = address(3, &source);
    assert!(url.contains("/live/") && url.contains("/1080/"), "{url}");
    let (original, converted) = (Version::Original, Version::Converted);
    assert_eq!(*room.versions.lock().unwrap(), [(1, original), (2, original), (3, converted)]);
    // The app says so if there is no HDR because the TV does not accept the file.
    room.tv.screen().refuses = "matroska".into();
    source.hdr.on = true;
    let url = address(4, &source);
    assert!(
        url.contains("/live/") && room.versions.lock().unwrap().ends_with(&[(4, original), (4, converted)]),
        "{url}"
    );
}

#[test]
fn a_tv_by_hisense_is_not_believed_before_it_has_begun() {
    let clip = Clip::new("m.mkv", H264);
    let share = clip.share("mkv", "h264", "aac");
    let start = |change: &dyn Fn(&mut tv::Screen), source: Source, address: &str| {
        let tv = tv::dlna("video/x-matroska video/mpeg");
        tv.screen().vidaa = true;
        change(&mut tv.screen());
        let room = Room::new(tv, false);
        room.cast.load(1, source, 40., true);
        room.wait_for(1, Phase::Playing, 40.);
        let screen = room.tv.screen().clone();
        assert!(screen.url.as_ref().unwrap().contains(address) && screen.time() > 39., "{screen:#?}");
    };
    let source = share.source("Film".into(), None);
    let mut unreadable = source.clone();
    unreadable.subtitles[source.shown.unwrap()].burnt = Some("/live/1/1080+9/".into());
    unreadable.following = Some("/live/1/1080+9/".into());
    let plain = Source { shown: None, ..source.clone() };
    std::thread::scope(|scope| {
        // The first segment can take long, as all subtitles have to be read before.
        scope.spawn(|| start(&|screen| screen.slow = Duration::from_secs(12), source, "/index.m3u8"));
        let refuses = |screen: &mut tv::Screen| {
            (screen.slow, screen.refuses) = (Duration::from_secs(2), "matroska".into());
        };
        scope.spawn(move || start(&refuses, plain, "/index.m3u8"));
        scope.spawn(|| start(&|_| {}, unreadable, "/video/"));
    });
}

#[test]
fn a_fussy_dlna_tv_starts_where_it_should() {
    let clip = Clip::new("h.mp4", H264);
    let share = clip.share("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
    let tv = tv::dlna("video/mp4 video/mpeg");
    tv.screen().fussy = true;
    let room = Room::new(tv, false);
    let start = |number: u64, time: f64, phase: Phase| {
        let report = room.wait("the start", |report| match report {
            Report::Status(n, status) => *n == number && !matches!(status.phase, Phase::Loading | Phase::Buffering),
            Report::Ended(_) => true,
            _ => false,
        });
        let Report::Status(_, status) = report else { panic!("{report:?}, {:#?}", room.tv.screen()) };
        assert_eq!(status.phase, phase, "{:#?}", room.tv.screen());
        assert!((status.time_at(Instant::now()) - time).abs() < 4., "{} instead of {time}", status.time);
    };
    room.cast.load(1, share.source("Film".into(), None), 20., false);
    start(1, 20., Phase::Paused);
    // What the user wants while it loads counts, not what they wanted before.
    room.cast.load(2, share.source("Film".into(), None), 10., false);
    room.cast.order(Order::Volume(66.));
    std::thread::sleep(Duration::from_millis(500));
    room.cast.order(Order::Seek(40.));
    room.cast.order(Order::Play);
    start(2, 40., Phase::Playing);
    assert_eq!(room.tv.screen().volume, 66.);
}

#[test]
fn a_dlna_tv_goes_on_with_the_converted_version_as_before() {
    let clip = Clip::new("i.mkv", MPEG4);
    let share = clip.share("mkv", "mpeg4", "mp3");
    let tv = tv::dlna("video/x-mkv video/mpeg");
    (tv.screen().refuses, tv.screen().fussy) = ("x-mkv".into(), true);
    let room = Room::new(tv, false);
    room.cast.load(1, share.source("Film".into(), None), 30., false);
    let report = room.wait(
        "the start",
        |report| matches!(report, Report::Status(_, status) if matches!(status.phase, Phase::Playing | Phase::Paused)),
    );
    let Report::Status(_, status) = report else { unreachable!() };
    assert_eq!(status.phase, Phase::Paused);
    assert!((status.time - 30.).abs() < 4., "{status:?}");
    // Also to the very end.
    room.cast.order(Order::Seek(LENGTH + 0.3));
    room.tv.wait("the end", |screen| screen.has("type video/mpeg") == 2);
    room.wait_for(1, Phase::Paused, LENGTH);
}

#[test]
fn a_jump_in_a_converted_file_does_not_undo_an_order_right_before_it() {
    let clip = Clip::new("k.mkv", MPEG4);
    let share = clip.share("mkv", "mpeg4", "mp3");
    let room = Room::new(tv::dlna("video/mpeg"), false);
    let settled = |time: f64| {
        let report = room.wait("the jump", |report| {
            matches!(report, Report::Status(_, status) if matches!(status.phase, Phase::Playing | Phase::Paused) && (status.time - time).abs() < 4.)
        });
        let Report::Status(_, status) = report else { unreachable!() };
        status.phase
    };
    room.cast.load(1, share.source("Film".into(), None), 5., true);
    assert_eq!(settled(5.), Phase::Playing);
    room.cast.order(Order::Pause);
    room.cast.order(Order::Seek(40.));
    assert_eq!(settled(40.), Phase::Paused);
    room.cast.order(Order::Play);
    room.cast.order(Order::Seek(20.));
    assert_eq!(settled(20.), Phase::Playing);
}

#[test]
fn a_chromecast_can_start_its_player_without_saying_so() {
    let clip = Clip::new("l.mp4", H264);
    let share = clip.share("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
    let tv = tv::chromecast();
    tv.screen().vague = true;
    let room = Room::new(tv, true);
    room.cast.load(1, share.source("Film".into(), None), 20., true);
    room.wait_for(1, Phase::Playing, 20.);
}

#[test]
fn tvs_get_large_files_as_they_are() {
    let clip = Clip::new("j.mkv", MPEG4);
    let media = Media {
        path: clip.0.clone(),
        duration: LENGTH,
        container: "mkv".into(),
        video_codec: Some("hevc".into()),
        width: 3840,
        height: 2160,
        ..Media::default()
    };
    let share = Share::start_at(media.clone(), Offer::default(), SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
    let source = |quality| share.source("Film".into(), quality);
    assert!(source(None).file.is_some() && source(None).stream.unwrap().ends_with("/1080/"), "{:?}", source(None));
    // A larger conversion takes a fast computer, so somebody has to choose it.
    let source_resolution = source(Some(SOURCE));
    assert!(source_resolution.file.is_some() && source_resolution.stream.unwrap().ends_with("/original/"));
    assert!(source_resolution.smaller.is_some() && source(None).smaller.is_none());
    assert!(source(Some(1080)).file.is_none() && source(Some(1080)).stream.unwrap().ends_with("/1080/"));
    // Also if it is only a little larger, so that Full HD is not in the list.
    share.set_media(Media { width: 2048, height: 1080, ..media }, Offer::default());
    assert!(source(None).stream.unwrap().ends_with("/1080/"));
    assert!(source(Some(720)).stream.unwrap().ends_with("/720/"));
}

#[test]
fn a_tv_that_refuses_a_large_conversion_gets_full_hd() {
    let clip = Clip::new("large.mkv", MPEG4);
    let media = Media {
        path: clip.0.clone(),
        duration: LENGTH,
        container: "mkv".into(),
        video_codec: Some("hevc".into()),
        width: 3840,
        height: 1744,
        ..Media::default()
    };
    let share = Share::start_at(media, Offer::default(), SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
    let source = || share.source("Film".into(), Some(SOURCE));
    for is_chromecast in [true, false] {
        let new = || if is_chromecast { tv::chromecast() } else { tv::dlna("video/mpeg") };
        let room = Room::new(new(), is_chromecast);
        room.cast.load(1, source(), 10., true);
        room.wait_for(1, Phase::Playing, 10.);
        let url = |room: &Room| room.tv.screen().url.clone().unwrap();
        assert!(url(&room).contains("/original/"), "{}", url(&room));
        drop(room);

        let tv = new();
        tv.screen().refuses = "/original/".into();
        let room = Room::new(tv, is_chromecast);
        room.cast.load(1, source(), 10., true);
        room.wait_for(1, Phase::Playing, 10.);
        assert!(url(&room).contains("/1080/"), "{}", url(&room));
        // It does not have to refuse the next one as well.
        room.tv.screen().refuses = "nothing".into();
        room.cast.load(2, source(), 20., true);
        room.wait_for(2, Phase::Playing, 20.);
        assert!(url(&room).contains("/1080/"), "{}", url(&room));
    }
}

#[test]
fn a_dlna_tv_says_how_it_ends() {
    let clip = Clip::new("f.mkv", MPEG4);
    let share = clip.share("mkv", "mpeg4", "mp3");
    let tv = tv::dlna("video/x-matroska video/mpeg");
    // It says that it knows the type, but does not play it.
    tv.screen().refuses = "matroska".into();
    let room = Room::new(tv, false);
    room.cast.load(1, share.source("Film".into(), None), 5., true);
    room.wait_for(1, Phase::Playing, 5.);
    let screen = room.tv.screen().clone();
    assert_eq!((screen.has("type video/x-matroska"), screen.has("type video/mpeg")), (1, 1));
    room.tv.unplug();
    assert_eq!(room.end(), End::Gone);

    let room = Room::new(tv::dlna("video/mpeg"), false);
    room.cast.load(1, share.source("Film".into(), None), 55., true);
    room.wait_for(1, Phase::Playing, 55.);
    room.tv.screen().length = 3.;
    room.wait_for(1, Phase::Finished, 57.);
}

#[test]
fn a_tv_that_only_announces_itself_is_found() {
    let (tv, speaker) = (tv::dlna("video/mp4"), tv::dlna("audio/mpeg audio/flac"));
    let (mdns, ssdp) = tv::announce(None, None, (0, 0));
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let announced = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
    let (sender, found) = mpsc::channel();
    let network = Network::Local { mdns, ssdp, announced };
    let _search = Search::start(network, move |devices| drop(sender.send(devices)));
    let end = Instant::now() + Duration::from_secs(10);
    let mut devices = Vec::new();
    while devices.len() < 2 {
        assert!(Instant::now() < end, "{devices:?}");
        for port in [&tv, &speaker].map(|tv| tv.address.port()) {
            let text = format!(
                "NOTIFY * HTTP/1.1\r\nLocation: http://127.0.0.1:{port}/description.xml\r\nNTS: ssdp:alive\r\nNT: urn:schemas-upnp-org:device:MediaRenderer:1\r\n\r\n"
            );
            socket.send_to(text.as_bytes(), (Ipv4Addr::LOCALHOST, announced)).unwrap();
        }
        devices = found.recv_timeout(Duration::from_millis(200)).unwrap_or(devices);
    }
    // One of them has no screen.
    assert_eq!(devices.iter().filter(|device| device.is_speaker).count(), 1, "{devices:?}");
}

#[test]
fn nobody_answers_on_a_dead_address() {
    let tv = tv::chromecast();
    let (network, devices) = find(Some(&tv), None);
    tv.unplug();
    std::thread::sleep(Duration::from_millis(300));
    let (sender, reports) = mpsc::channel();
    let _cast = Cast::start(network, devices[0].clone(), None, move |report| drop(sender.send(report))).unwrap();
    let report = reports.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(matches!(&report, Report::Ended(End::Failed(reason)) if reason.contains("TV")), "{report:?}");
}

/// The head of an answer, in lower case.
fn head(share: &Share, method: &str, path: &str) -> String {
    let url = share.urls().remove(0);
    let mut stream = TcpStream::connect(url.trim_start_matches("http://").trim_end_matches('/')).unwrap();
    write!(stream, "{method} {path} HTTP/1.1\r\nHost: localhost\r\nAccept: text/html\r\ngetcontentFeatures.dlna.org: 1\r\ngetCaptionInfo.sec: 1\r\nConnection: close\r\n\r\n").unwrap();
    let mut answer = Vec::new();
    let _ = stream.take(2000).read_to_end(&mut answer);
    String::from_utf8_lossy(&answer).split("\r\n\r\n").next().unwrap().to_lowercase()
}

#[test]
fn only_what_tvs_need_is_open_to_websites() {
    let clip = Clip::new("g.mp4", H264);
    let share = clip.share("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
    share.set_pages(|request| panic!("{} {}", request.method, request.path));
    let source = share.source("Film".into(), None);
    let (file, stream) = (source.file.unwrap().0, source.stream.unwrap());
    for path in [&*file, &format!("{stream}index.m3u8"), &format!("{}.vtt", source.subtitles[0].path.as_ref().unwrap())]
    {
        let answer = head(&share, "OPTIONS", path);
        assert!(answer.starts_with("http/1.1 200") && answer.contains("access-control-allow-headers"), "{answer}");
    }
    for path in ["/", "/remote", "/remote/order"] {
        let answer = head(&share, "OPTIONS", path);
        assert!(answer.starts_with("http/1.1 404") && !answer.contains("access-control"), "{answer}");
    }
    let answer = head(&share, "HEAD", &file);
    assert!(answer.contains("contentfeatures.dlna.org: dlna.org_op=01"), "{answer}");
    assert!(answer.contains("captioninfo.sec: http://localhost/subtitles/"), "{answer}");

    assert!(head(&share, "GET", "/").starts_with("http/1.1 200"));
    share.show_page(false);
    share.set_pages(|_| None);
    assert!(head(&share, "GET", "/").starts_with("http/1.1 404"));
    assert!(head(&share, "HEAD", &file).starts_with("http/1.1 200"));
}

#[test]
fn a_tv_by_hisense_gets_subtitles_in_a_large_picture() {
    let clip = Clip::new("large subtitles.mkv", H264);
    let share = clip.share("mkv", "h264", "aac");
    let media = Media {
        path: clip.0.clone(),
        duration: LENGTH,
        container: "mkv".into(),
        width: 3840,
        height: 1744,
        ..Media::default()
    };
    let subtitle =
        Subtitle { file: Some(clip.0.with_file_name("a.srt")), codec: "subrip".into(), ..Subtitle::default() };
    share.set_media(media, Offer { subtitles: vec![subtitle], subtitle: Some(0), ..Offer::default() });
    for (refuses, expected) in [("nothing", "/original+"), ("/original+", "/1080+")] {
        let tv = tv::dlna("video/x-matroska video/mpeg");
        (tv.screen().vidaa, tv.screen().refuses) = (true, refuses.into());
        let room = Room::new(tv, false);
        room.cast.load(1, share.source("Film".into(), Some(SOURCE)), 10., true);
        room.wait_for(1, Phase::Playing, 10.);
        let url = room.tv.screen().url.clone().unwrap();
        assert!(url.contains(expected) && url.ends_with("/index.m3u8"), "{url}");
    }
}
