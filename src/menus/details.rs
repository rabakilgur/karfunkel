//! The page with what there is to know about the open file.

use std::{collections::HashMap, path::Path, time::Duration};

use gpui::{ClipboardItem, Context, Div, FontWeight, Task, Window, div, prelude::*, px, white};
use karfunkel_core::mpv::Node;

use super::{
    Menu, Page,
    tracks::{codec, describe},
};
use crate::{
    icons,
    language::{number, tr},
    player::{
        Player,
        state::{Track, TrackKind},
    },
    theme,
    widgets::{action_row, note_row, separator},
    window::{time_text, toast},
};

/// What the page asks mpv for.
const NEEDED: [&str; 10] = [
    "path",
    "media-title",
    "file-size",
    "duration",
    "file-format",
    "track-list",
    "video-params",
    "video-bitrate",
    "audio-bitrate",
    "sub-bitrate",
];
/// The bitrates of the running tracks change.
const REFRESH: Duration = Duration::from_secs(1);

type Facts = HashMap<&'static str, Node>;

/// Asks mpv again and again while the page is open.
struct Details {
    facts: Facts,
    _refresh: Task<()>,
}

impl Details {
    fn new(player: Player, cx: &mut Context<Self>) -> Self {
        let refresh = cx.spawn(async move |this, cx| {
            loop {
                let facts = cx.update(|cx| player.read(&NEEDED, cx)).await;
                let shown = this.update(cx, |this: &mut Self, cx| {
                    if this.facts != facts {
                        this.facts = facts;
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(REFRESH).await;
            }
        });
        Self { facts: Facts::new(), _refresh: refresh }
    }
}

/// Some lines about the same thing: a label and its value each.
struct Group {
    title: String,
    /// The labels are names of tracks, which need the whole width.
    tracks: bool,
    lines: Vec<(String, String)>,
}

/// Leads to the page.
pub fn open(menu: &mut Menu, cx: &mut Context<Menu>) {
    let player = menu.player.clone();
    let details = cx.new(|cx| Details::new(player, cx));
    cx.observe(&details, |_, _, cx| cx.notify()).detach();
    menu.push(move |_, _: &mut Window, cx| page(&details.read(cx).facts.clone(), cx), cx);
}

fn page(facts: &Facts, cx: &mut Context<Menu>) -> Page {
    let page = Page::new(tr("File details"));
    if facts.is_empty() {
        return page.row(note_row(""));
    }
    let groups = groups(facts);
    let text = as_text(&groups);
    let page = page.rows(groups.into_iter().map(show));
    page.row(separator()).row(action_row(
        icons::COPY,
        tr("Copy as text"),
        cx.listener(move |menu, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            toast::info(tr("The file details are in the clipboard"), cx);
            menu.close(cx);
        }),
    ))
}

fn show(group: Group) -> Div {
    let quiet = || div().text_size(px(12.)).line_height(px(16.)).text_color(theme::muted());
    let lines = group.lines.into_iter().map(|(label, value)| match group.tracks {
        true => div().child(label).child(quiet().child(value)),
        false => div()
            .flex()
            .gap(px(12.))
            .child(div().flex_none().text_color(theme::muted()).child(label))
            .child(div().flex_1().min_w_0().text_right().child(value)),
    });
    div()
        .flex_none()
        .px(px(14.))
        .py(px(6.))
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(div().font_weight(FontWeight::SEMIBOLD).text_color(white()).child(group.title))
        .children(lines)
}

fn as_text(groups: &[Group]) -> String {
    let groups = groups.iter().map(|group| {
        let lines = group.lines.iter().map(|(label, value)| format!("{label}: {value}\r\n"));
        format!("{}\r\n{}", group.title, lines.collect::<String>())
    });
    groups.collect::<Vec<_>>().join("\r\n")
}

fn groups(facts: &Facts) -> Vec<Group> {
    let get = |name| facts.get(name).unwrap_or(&Node::None);
    let nodes = || get("track-list").items().iter().filter_map(|node| Some((Track::from_node(node)?, node)));
    let line = |label: crate::language::Text, value: Option<String>| Some((String::from(label), value?));

    let path = get("path").as_str().unwrap_or_default();
    let is_url = path.contains("://");
    let name = Path::new(path).file_name().filter(|_| !is_url).map(|name| name.to_string_lossy().into_owned());
    // Of streams in many parts, it is only the list.
    let format = get("file-format").as_str();
    let whole = !format.is_some_and(|format| ["hls", "dash"].iter().any(|parts| format.contains(parts)));
    let (size, length) =
        (get("file-size").as_f64().filter(|_| whole), get("duration").as_f64().filter(|length| *length > 0.));
    let mut groups = vec![Group {
        title: name.or_else(|| get("media-title").as_str().map(str::to_owned)).unwrap_or_default(),
        tracks: false,
        lines: [
            line(tr("File size"), size.map(size_text)),
            line(tr("Length"), length.map(|length| time_text(length).into())),
            line(tr("Container"), format.map(|format| container(format, path))),
            line(tr("Total bitrate"), size.zip(length).map(|(size, length)| bitrate_text(size * 8. / length))),
        ]
        .into_iter()
        .flatten()
        .collect(),
    }];

    if let Some((track, node)) =
        nodes().find(|(track, _)| track.kind == TrackKind::Video && track.selected && !track.still)
    {
        let params = get("video-params");
        let size = node.get("demux-w").as_i64().zip(node.get("demux-h").as_i64());
        let profile = node.get("codec-profile").as_str().filter(|profile| !profile.is_empty());
        let codec = track.codec.as_deref().map(codec);
        groups.push(Group {
            title: tr("Picture").into(),
            tracks: false,
            lines: [
                line(
                    tr("Codec"),
                    codec.map(|codec| [&*codec].into_iter().chain(profile).collect::<Vec<_>>().join(" · ")),
                ),
                line(tr("Resolution"), size.map(|(width, height)| format!("{width} × {height}"))),
                line(tr("Frames per second"), node.get("demux-fps").as_f64().map(frames_text)),
                line(tr("HDR"), (*params != Node::None).then(|| hdr(node, params))),
                line(tr("Colour depth"), depth(params).map(|bits| tr("{} bits").with(&[&bits]))),
                line(tr("Bitrate"), bitrate(node, get("video-bitrate"), track.selected).map(bitrate_text)),
            ]
            .into_iter()
            .flatten()
            .collect(),
        });
    }

    for (kind, title, running) in [
        (TrackKind::Audio, tr("Sound"), get("audio-bitrate")),
        (TrackKind::Subtitles, tr("Subtitles"), get("sub-bitrate")),
    ] {
        let tracks = nodes().filter(|(track, _)| track.kind == kind).map(|(mut track, node)| {
            // The names that say more: DTS-HD and Atmos are profiles.
            if let Some(profile) = node
                .get("codec-profile")
                .as_str()
                .filter(|profile| profile.starts_with("DTS") || profile.contains("Atmos"))
            {
                track.codec = Some(profile.to_owned());
            }
            let (name, details) = describe(&track);
            let bitrate = bitrate(node, running, track.selected).map(bitrate_text);
            let details: Vec<_> =
                [Some(details).filter(|details| !details.is_empty()), bitrate].into_iter().flatten().collect();
            (name, details.join(" · "))
        });
        let lines: Vec<_> = tracks.collect();
        if !lines.is_empty() {
            groups.push(Group { title: title.into(), tracks: true, lines });
        }
    }
    groups
}

/// In bits per second: what the file says about the track, or how much of it mpv has just read.
fn bitrate(track: &Node, running: &Node, selected: bool) -> Option<f64> {
    // Written by mkvmerge, sometimes with the language of the note.
    let notes = if let Node::Map(notes) = track.get("metadata") { &notes[..] } else { &[] };
    let noted = notes.iter().find(|(name, _)| name == "BPS" || name.starts_with("BPS-"));
    let noted = noted.and_then(|(_, value)| value.as_str()?.parse().ok());
    track.get("demux-bitrate").as_f64().or(noted).or(running.as_f64().filter(|_| selected))
}

fn hdr(track: &Node, params: &Node) -> String {
    if let Some(profile) = track.get("dolby-vision-profile").as_i64() {
        return tr("Dolby Vision, profile {}").with(&[&profile]);
    }
    match params.get("gamma").as_str() {
        // Only HDR10+ describes the brightness of each scene.
        Some("pq") if *params.get("scene-max-r") != Node::None => "HDR10+".into(),
        Some("pq") => "HDR10".into(),
        Some("hlg") => "HLG".into(),
        _ => tr("No").into(),
    }
}

/// Bits per colour, from names such as `yuv420p10`, `p010` and `nv12`. Unknown ones have none.
fn depth(params: &Node) -> Option<u32> {
    let format = params.get("hw-pixelformat").as_str().or(params.get("pixelformat").as_str())?;
    let format = format.trim_end_matches("le").trim_end_matches("be");
    match format {
        "p010" | "p210" | "p410" | "y210" | "xv30" | "x2rgb10" | "x2bgr10" | "rgb30" => return Some(10),
        "p012" | "p212" | "p412" | "y212" | "xv36" => return Some(12),
        "p016" | "p216" | "p416" | "y216" | "rgb48" | "bgr48" | "rgba64" | "bgra64" => return Some(16),
        _ => {}
    }
    let planar = ["yuv", "yuva", "gbr", "gray"].iter().any(|start| format.starts_with(start));
    let deep = [9, 10, 12, 14, 16]
        .into_iter()
        .find(|bits| ["p", "gray"].iter().any(|before| format.ends_with(&format!("{before}{bits}"))));
    let simple = ["nv", "rgb", "bgr", "argb", "abgr", "0rgb", "0bgr", "uyvy", "yuyv"]
        .iter()
        .any(|start| format.starts_with(start));
    if planar { deep.or((format.ends_with('p') || format == "gray").then_some(8)) } else { simple.then_some(8) }
}

fn container(format: &str, path: &str) -> String {
    let extension = Path::new(path).extension().unwrap_or_default().to_string_lossy().to_uppercase();
    match format {
        "mkv" if extension == "WEBM" => "WebM".into(),
        "mkv" => "Matroska (MKV)".into(),
        _ if format.contains("mp4") => if extension == "MOV" { "QuickTime (MOV)" } else { "MP4" }.into(),
        "mpegts" => "MPEG-TS".into(),
        "hls" => "HLS".into(),
        _ => format.split(',').next().unwrap_or_default().to_uppercase(),
    }
}

fn size_text(bytes: f64) -> String {
    // As Explorer counts.
    let (kilo, mega, giga) = (1024., 1024. * 1024., 1024. * 1024. * 1024.);
    match bytes {
        _ if bytes >= giga => number(format!("{:.2} GB", bytes / giga)),
        _ if bytes >= mega => number(format!("{:.1} MB", bytes / mega)),
        _ => format!("{:.0} KB", (bytes / kilo).ceil()),
    }
}

fn bitrate_text(bits: f64) -> String {
    match bits {
        _ if bits >= 1e6 => number(format!("{:.1} Mbit/s", bits / 1e6)),
        _ if bits >= 1e3 => format!("{:.0} kbit/s", bits / 1e3),
        _ => format!("{bits:.0} bit/s"),
    }
}

/// Up to three decimal places, as in `23.976`.
fn frames_text(rate: f64) -> String {
    number(format!("{}", (rate * 1000.).round() / 1000.))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(entries: &[(&str, Node)]) -> Node {
        Node::Map(entries.iter().map(|(key, value)| ((*key).to_owned(), value.clone())).collect())
    }

    #[test]
    fn everything_reads_as_text() {
        let track = |kind: &str, id: i64, more: &[(&str, Node)]| {
            map(&[&[("type", kind.into()), ("id", id.into()), ("selected", (id == 1).into())], more].concat())
        };
        let video = [
            ("codec", "hevc".into()),
            ("codec-profile", "Main 10".into()),
            ("demux-w", 3840_i64.into()),
            ("demux-h", 1600_i64.into()),
            ("demux-fps", 23.976024.into()),
            ("metadata", map(&[("BPS-eng", "15400000".into())])),
        ];
        let sound = |language: &str, codec: &str, profile: &str| {
            [
                ("lang", language.into()),
                ("codec", codec.into()),
                ("codec-profile", profile.into()),
                ("demux-channels", "7.1".into()),
            ]
        };
        let facts = Facts::from([
            ("path", r"C:\Films\Film.mkv".into()),
            ("file-size", Node::Int(3_000_000_000)),
            ("duration", 3600.0.into()),
            ("file-format", "mkv".into()),
            (
                "video-params",
                map(&[("gamma", "pq".into()), ("pixelformat", "d3d11".into()), ("hw-pixelformat", "p010".into())]),
            ),
            ("audio-bitrate", Node::Int(1_509_000)),
            (
                "track-list",
                Node::Array(vec![
                    track("video", 1, &video),
                    track("audio", 1, &sound("eng", "dts", "DTS-HD MA")),
                    track("audio", 2, &sound("ger", "eac3", "")),
                    track("sub", 2, &[("lang", "ger".into()), ("codec", "subrip".into())]),
                ]),
            ),
        ]);
        let expected = "Film.mkv
File size: 2.79 GB
Length: 1:00:00
Container: Matroska (MKV)
Total bitrate: 6.7 Mbit/s

Picture
Codec: H.265 · Main 10
Resolution: 3840 × 1600
Frames per second: 23.976
HDR: HDR10
Colour depth: 10 bits
Bitrate: 15.4 Mbit/s

Sound
English: 7.1 · DTS-HD MA · 1.5 Mbit/s
German: 7.1 · Dolby Digital Plus

Subtitles
German: SRT
";
        assert_eq!(as_text(&groups(&facts)).replace("\r\n", "\n"), expected);
    }

    #[test]
    fn hdr_has_a_type() {
        let none = map(&[]);
        let gamma = |gamma: &str| map(&[("gamma", gamma.into())]);
        assert_eq!(hdr(&none, &gamma("bt.1886")), "No");
        assert_eq!(hdr(&none, &gamma("hlg")), "HLG");
        assert_eq!(hdr(&none, &map(&[("gamma", "pq".into()), ("scene-max-r", 1.0.into())])), "HDR10+");
        assert_eq!(hdr(&map(&[("dolby-vision-profile", 8_i64.into())]), &gamma("pq")), "Dolby Vision, profile 8");
    }

    #[test]
    fn formats_have_a_depth() {
        for (format, bits) in [
            ("yuv420p", 8),
            ("nv12", 8),
            ("p010", 10),
            ("y210", 10),
            ("yuvj420p", 8),
            ("rgb48le", 16),
            ("yuv420p10", 10),
            ("yuv444p12le", 12),
            ("yuv422p16", 16),
            ("rgb24", 8),
        ] {
            assert_eq!(depth(&map(&[("pixelformat", format.into())])), Some(bits), "{format}");
        }
        assert_eq!(depth(&map(&[("pixelformat", "xyz".into())])), None);
        assert_eq!(depth(&Node::None), None);
    }

    #[test]
    fn numbers_are_short() {
        assert_eq!([500., 5e6, 5e9].map(size_text), ["1 KB", "4.8 MB", "4.66 GB"]);
        assert_eq!([36., 128_000., 5_260_000.].map(bitrate_text), ["36 bit/s", "128 kbit/s", "5.3 Mbit/s"]);
        assert_eq!([25., 23.976024, 59.94006].map(frames_text), ["25", "23.976", "59.94"]);
        assert_eq!(container("mov,mp4,m4a,3gp,3g2,mj2", "a.mov"), "QuickTime (MOV)");
        assert_eq!(container("mkv", "a.webm"), "WebM");
        assert_eq!(container("mp3", "a.mp3"), "MP3");
    }
}
