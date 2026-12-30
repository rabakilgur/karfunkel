//! How tracks are described.

use crate::{
    language::{Text, tr},
    player::state::Track,
};

/// Common languages: what mpv takes, the other codes files use, and the name.
pub const LANGUAGES: &[(&str, &str, Text)] = &[
    ("ar", "ara", tr("Arabic")),
    ("bg", "bul", tr("Bulgarian")),
    ("zh", "zho chi", tr("Chinese")),
    ("hr", "hrv", tr("Croatian")),
    ("cs", "ces cze", tr("Czech")),
    ("da", "dan", tr("Danish")),
    ("nl", "nld dut", tr("Dutch")),
    ("en", "eng", tr("English")),
    ("fi", "fin", tr("Finnish")),
    ("fr", "fra fre", tr("French")),
    ("de", "deu ger", tr("German")),
    ("el", "ell gre", tr("Greek")),
    ("he", "heb", tr("Hebrew")),
    ("hi", "hin", tr("Hindi")),
    ("hu", "hun", tr("Hungarian")),
    ("id", "ind", tr("Indonesian")),
    ("it", "ita", tr("Italian")),
    ("ja", "jpn", tr("Japanese")),
    ("ko", "kor", tr("Korean")),
    ("no", "nor nob", tr("Norwegian")),
    ("fa", "fas per", tr("Persian")),
    ("pl", "pol", tr("Polish")),
    ("pt", "por", tr("Portuguese")),
    ("ro", "ron rum", tr("Romanian")),
    ("ru", "rus", tr("Russian")),
    ("sk", "slk slo", tr("Slovak")),
    ("es", "spa", tr("Spanish")),
    ("sv", "swe", tr("Swedish")),
    ("th", "tha", tr("Thai")),
    ("tr", "tur", tr("Turkish")),
    ("uk", "ukr", tr("Ukrainian")),
    ("vi", "vie", tr("Vietnamese")),
];

/// The shortest code for the language of a tag, so that `ger`, `deu` and `de-AT` are the same.
pub fn code(tag: &str) -> &str {
    let code = tag.split(['-', '_']).next().unwrap_or(tag);
    known(code).map_or(code, |(short, ..)| short)
}

fn known(code: &str) -> Option<&'static (&'static str, &'static str, Text)> {
    LANGUAGES.iter().find(|(short, long, _)| *short == code || long.split(' ').any(|long| long == code))
}

/// The name of a language tag such as `de`, `ger` or `pt-BR`.
pub fn language(tag: &str) -> Option<String> {
    let (code, region) = tag.split_once(['-', '_']).map_or((tag, None), |(code, region)| (code, Some(region)));
    if code.is_empty() || code == "und" {
        return None;
    }
    let name = known(code).map_or_else(|| code.to_uppercase(), |(_, _, name)| (*name).into());
    Some(region.map_or(name.clone(), |region| format!("{name} ({region})")))
}

/// What to call a track, and what else there is to know about it.
pub fn describe(track: &Track) -> (String, String) {
    let language = track.language.as_deref().and_then(language);
    let title = track.title.clone().filter(|title| !title.is_empty());
    let mut details = Vec::new();
    let name = match (title, language) {
        (Some(title), language) => {
            details.extend(language.filter(|language| !title.contains(&**language)));
            title
        }
        (None, Some(language)) => language,
        (None, None) => tr("Track {}").with(&[&track.id]),
    };
    details.extend(track.channels.as_deref().and_then(channels));
    details.extend(track.codec.as_deref().map(codec));
    if track.external {
        details.push(tr("external").into());
    }
    (name, details.join(" · "))
}

fn channels(layout: &str) -> Option<String> {
    match layout.split('(').next()? {
        "mono" | "unknown1" => Some(tr("Mono").into()),
        "stereo" | "unknown2" => Some(tr("Stereo").into()),
        layout => match layout.strip_prefix("unknown") {
            Some(count) => Some(tr("{} channels").with(&[&count])),
            None => (!layout.is_empty()).then(|| layout.to_owned()),
        },
    }
}

pub fn codec(name: &str) -> String {
    let known = match name {
        "ac3" => "Dolby Digital",
        "eac3" => "Dolby Digital Plus",
        "truehd" => "Dolby TrueHD",
        "opus" => "Opus",
        "vorbis" => "Vorbis",
        "subrip" => "SRT",
        "webvtt" => "WebVTT",
        "mov_text" => return tr("MP4 text").into(),
        "hdmv_pgs_subtitle" => "PGS",
        "dvd_subtitle" => "DVD",
        "dvb_subtitle" => "DVB",
        "eia_608" => "Closed captions",
        "hevc" => "H.265",
        "h264" => "H.264",
        "mpeg2video" => "MPEG-2",
        "mpeg4" => "MPEG-4",
        "vc1" => "VC-1",
        _ if name.starts_with("pcm") => "PCM",
        // A name in words.
        _ if name.contains(' ') => name,
        _ => return name.to_uppercase(),
    };
    known.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::state::TrackKind;

    #[test]
    fn languages_have_names() {
        for (tag, name) in [
            ("de", Some("German")),
            ("ger", Some("German")),
            ("pt-BR", Some("Portuguese (BR)")),
            ("tlh", Some("TLH")),
            ("und", None),
            ("", None),
        ] {
            assert_eq!(language(tag).as_deref(), name, "{tag}");
        }
    }

    #[test]
    fn tracks_say_what_sets_them_apart() {
        let describe = |title: &str, language: &str, codec: &str, channels: &str, external| {
            let text = |text: &str| (!text.is_empty()).then(|| text.to_owned());
            let track = Track {
                id: 3,
                kind: TrackKind::Audio,
                title: text(title),
                language: text(language),
                selected: false,
                codec: text(codec),
                channels: text(channels),
                forced: false,
                external,
                still: false,
                stream: None,
                height: None,
                file: None,
                size: None,
            };
            let (name, details) = describe(&track);
            format!("{name}|{details}")
        };
        assert_eq!(describe("", "eng", "eac3", "5.1(side)", false), "English|5.1 · Dolby Digital Plus");
        assert_eq!(describe("Commentary", "de", "aac", "unknown2", false), "Commentary|German · Stereo · AAC");
        assert_eq!(describe("German forced", "de", "subrip", "", true), "German forced|SRT · external");
        assert_eq!(describe("", "", "", "", false), "Track 3|");
    }
}
