//! How tracks are described.

use crate::player::state::Track;

/// Common languages: what mpv takes, the other codes files use, and the name.
pub const LANGUAGES: &[(&str, &str, &str)] = &[
    ("ar", "ara", "Arabic"),
    ("bg", "bul", "Bulgarian"),
    ("zh", "zho chi", "Chinese"),
    ("hr", "hrv", "Croatian"),
    ("cs", "ces cze", "Czech"),
    ("da", "dan", "Danish"),
    ("nl", "nld dut", "Dutch"),
    ("en", "eng", "English"),
    ("fi", "fin", "Finnish"),
    ("fr", "fra fre", "French"),
    ("de", "deu ger", "German"),
    ("el", "ell gre", "Greek"),
    ("he", "heb", "Hebrew"),
    ("hi", "hin", "Hindi"),
    ("hu", "hun", "Hungarian"),
    ("id", "ind", "Indonesian"),
    ("it", "ita", "Italian"),
    ("ja", "jpn", "Japanese"),
    ("ko", "kor", "Korean"),
    ("no", "nor nob", "Norwegian"),
    ("fa", "fas per", "Persian"),
    ("pl", "pol", "Polish"),
    ("pt", "por", "Portuguese"),
    ("ro", "ron rum", "Romanian"),
    ("ru", "rus", "Russian"),
    ("sk", "slk slo", "Slovak"),
    ("es", "spa", "Spanish"),
    ("sv", "swe", "Swedish"),
    ("th", "tha", "Thai"),
    ("tr", "tur", "Turkish"),
    ("uk", "ukr", "Ukrainian"),
    ("vi", "vie", "Vietnamese"),
];

/// The name of a language tag such as `de`, `ger` or `pt-BR`.
pub fn language(tag: &str) -> Option<String> {
    let (code, region) = tag.split_once(['-', '_']).map_or((tag, None), |(code, region)| (code, Some(region)));
    if code.is_empty() || code == "und" {
        return None;
    }
    let known = LANGUAGES.iter().find(|(short, long, _)| *short == code || long.split(' ').any(|long| long == code));
    let name = known.map_or_else(|| code.to_uppercase(), |(_, _, name)| (*name).to_owned());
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
        (None, None) => format!("Track {}", track.id),
    };
    details.extend(track.channels.as_deref().and_then(channels));
    details.extend(track.codec.as_deref().map(codec));
    if track.external {
        details.push("external".into());
    }
    (name, details.join(" · "))
}

fn channels(layout: &str) -> Option<String> {
    match layout.split('(').next()? {
        "mono" | "unknown1" => Some("Mono".into()),
        "stereo" | "unknown2" => Some("Stereo".into()),
        layout => match layout.strip_prefix("unknown") {
            Some(count) => Some(format!("{count} channels")),
            None => (!layout.is_empty()).then(|| layout.to_owned()),
        },
    }
}

fn codec(name: &str) -> String {
    let known = match name {
        "ac3" => "Dolby Digital",
        "eac3" => "Dolby Digital Plus",
        "truehd" => "Dolby TrueHD",
        "opus" => "Opus",
        "vorbis" => "Vorbis",
        "subrip" => "SRT",
        "webvtt" => "WebVTT",
        "mov_text" => "MP4 text",
        "hdmv_pgs_subtitle" => "PGS",
        "dvd_subtitle" => "DVD",
        "dvb_subtitle" => "DVB",
        "eia_608" => "Closed captions",
        "hevc" => "H.265",
        "h264" => "H.264",
        _ if name.starts_with("pcm") => "PCM",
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
                external,
                still: false,
                stream: None,
                height: None,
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
