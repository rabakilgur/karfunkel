//! The language of the interface.
//!
//! The English text in the code is the key of its translation. Every text the user reads goes through `tr`, also in constants, and gets translated where it is shown:
//!
//! ```ignore
//! action_row(icons::OPEN, tr("Open file…"), …);
//! toast::show(tr("Screenshot saved in {}").with(&[&folder]), cx);
//! ```
//!
//! Its German entry goes to `language/german.rs`. The tests below find texts that lack one.

use std::{
    collections::HashMap,
    fmt::{self, Display},
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{ElementId, IntoElement, SharedString};
use serde::{Deserialize, Serialize};
use windows::Win32::Globalization::GetUserDefaultUILanguage;

mod german;
mod messages;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    /// Like Windows, and English where Windows has a language we lack.
    #[default]
    System,
    English,
    German,
}

/// mpv's thread has messages for the user as well, so this is not part of the app's state.
static SPEAKS_GERMAN: AtomicBool = AtomicBool::new(false);

/// Switches the language for everything drawn from now on.
pub fn choose(language: Language) {
    /// The part of a Windows language that all kinds of German share.
    const LANG_GERMAN: u16 = 7;
    let german = match language {
        // SAFETY: no preconditions.
        Language::System => (unsafe { GetUserDefaultUILanguage() }) & 0x3ff == LANG_GERMAN,
        Language::English => false,
        Language::German => true,
    };
    SPEAKS_GERMAN.store(german, Ordering::Relaxed);
}

fn german() -> bool {
    SPEAKS_GERMAN.load(Ordering::Relaxed)
}

/// A text for the user, in English until it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Text(&'static str);

/// Marks a text to be translated.
pub const fn tr(english: &'static str) -> Text {
    Text(english)
}

impl Text {
    /// The text in the current language.
    pub fn get(self) -> &'static str {
        if german() { translate(self.0).unwrap_or(self.0) } else { self.0 }
    }

    /// The text with values in place of each `{}`, in their order.
    pub fn with(self, values: &[&dyn Display]) -> String {
        fill(self.get(), values)
    }

    pub fn is_empty(self) -> bool {
        self.0.is_empty()
    }
}

fn translate(english: &str) -> Option<&'static str> {
    static TABLE: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| german::TEXTS.iter().copied().collect());
    TABLE.get(english).copied()
}

/// A message from the core or from mpv in the current language, or as it is if we don't know it.
pub fn message(english: &str) -> String {
    german().then(|| translate_message(english)).flatten().unwrap_or_else(|| english.to_owned())
}

fn translate_message(english: &str) -> Option<String> {
    messages::CORE.iter().chain(messages::LIBRARIES).find_map(|(pattern, german)| {
        let values = values(pattern, english)?;
        let values: Vec<_> =
            values.into_iter().map(|value| translate_message(value).unwrap_or_else(|| value.to_owned())).collect();
        Some(fill(german, &values.iter().map(|value| value as &dyn Display).collect::<Vec<_>>()))
    })
}

/// What a text has in place of each `{}` of a pattern, if it fits. Looks from the end, as names, which may contain anything, come before reasons.
fn values<'a>(pattern: &str, text: &'a str) -> Option<Vec<&'a str>> {
    let Some((start, others)) = pattern.split_once("{}") else {
        return (pattern == text).then(Vec::new);
    };
    let (between, end) = others.rsplit_once("{}").map_or((None, others), |(between, end)| (Some(between), end));
    let mut rest = text.strip_prefix(start)?.strip_suffix(end)?;
    let mut values = Vec::new();
    for part in between.into_iter().flat_map(|between| between.rsplit("{}")) {
        let (before, value) = rest.rsplit_once(part)?;
        values.insert(0, value);
        rest = before;
    }
    values.insert(0, rest);
    Some(values)
}

fn fill(text: &str, values: &[&dyn Display]) -> String {
    let mut parts = text.split("{}");
    let mut filled = parts.next().unwrap_or_default().to_owned();
    for (index, part) in parts.enumerate() {
        filled += &values.get(index).map(ToString::to_string).unwrap_or_default();
        filled += part;
    }
    filled
}

/// A number the way the current language writes it, for example `1,5 s`.
pub fn number(text: impl Into<String>) -> String {
    let text = text.into();
    if german() { text.replace('.', ",") } else { text }
}

impl Display for Text {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str(self.get())
    }
}

impl From<Text> for SharedString {
    fn from(text: Text) -> Self {
        text.get().into()
    }
}

impl From<Text> for String {
    fn from(text: Text) -> Self {
        text.get().into()
    }
}

impl From<Text> for ElementId {
    fn from(text: Text) -> Self {
        // Stays the same in every language, so nothing loses its state with the switch.
        text.0.into()
    }
}

impl IntoElement for Text {
    type Element = <SharedString as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        SharedString::from(self).into_element()
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, fs, path::Path};

    use karfunkel_core::{
        transcode::{AudioCodec, Quality, VideoCodec},
        upscaling::{ChromaUpscaler, Upscaler},
    };

    use super::*;

    /// What looks like a text but is the same in every language.
    const NAMES: &[&str] = &[
        "Full HD",
        "Atmos",
        "Closed captions",
        "Deutsch",
        "Dolby Digital",
        "Dolby Digital Plus",
        "Dolby TrueHD",
        "Dolby Vision",
        "Alt",
        "Esc",
        "Tab",
        "#",
        "←",
        "→",
        "↑",
        "↓",
        "English",
        "GitHub",
        "HDR10+",
        "Karfunkel",
        "KarfunkelTaskbarButtons",
        "Matroska (MKV)",
        "Opus",
        "Progman",
        "QuickTime (MOV)",
        "Segoe Fluent Icons",
        "Segoe UI",
        "Segoe UI Variable Text",
        "SystemUsesLightTheme",
        "TaskbarButtonCreated",
        "Vorbis",
        "WebM",
        "WebVTT",
        "WorkerW",
        // Between mpv and us.
        "loading failed",
        "mpv is not running",
    ];

    /// What the core looks for in ffmpeg's output.
    const FROM_FFMPEG: &[&str] = &[
        "Conversion failed",
        "Could not open encoder before EOF",
        "Error opening input files: ",
        "Input #0",
        "No space left on device",
        "Nothing was written",
        "Permission denied",
        "Stream #0:",
        "Task finished with error",
        "Terminating thread",
    ];

    const MPV_WORDS: &[&str] = &[
        "Ctrl",
        "Shift",
        "add",
        "cycle",
        "cycle-values",
        "multiply",
        "quit",
        "screenshot",
        "script-binding",
        "seek",
        "set",
        "show-text",
        "update-clipboard",
    ];

    /// The literals of a source file without its tests, each with the code before it. Good enough for our own code, not for all of Rust.
    fn literals(source: &str) -> Vec<(String, String)> {
        let source = source.split("#[cfg(test)]\nmod tests").next().unwrap_or_default();
        let code: Vec<_> = source.lines().filter(|line| !line.trim_start().starts_with("//")).collect();
        let code = code.join("\n").replace("'\"'", "' '");
        let (mut found, mut rest, mut before) = (Vec::new(), &*code, String::new());
        while let Some(start) = rest.find('"') {
            before += &rest[..start];
            let raw = before.ends_with('r');
            let (mut text, mut characters) = (String::new(), rest[start + 1..].char_indices());
            let end = loop {
                match characters.next().expect("every literal ends") {
                    (end, '"') => break end,
                    (_, '\\') if !raw => match characters.next().expect("something is escaped").1 {
                        'n' => text.push('\n'),
                        other => text.push(other),
                    },
                    (_, other) => text.push(other),
                }
            };
            found.push((before.clone(), text));
            before.push('_');
            rest = &rest[start + end + 2..];
        }
        found
    }

    fn sources(folder: &Path, found: &mut Vec<(String, String)>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs")
                && !path.ends_with("german.rs")
                && !path.ends_with("messages.rs")
            {
                found.push((path.display().to_string(), fs::read_to_string(&path).unwrap().replace("\r\n", "\n")));
            }
        }
    }

    fn folder(name: &str) -> Vec<(String, String)> {
        let mut found = Vec::new();
        sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join(name), &mut found);
        found
    }

    /// Whether a literal looks like something to read: a capitalized word at the start, or two words in a row.
    fn is_prose(text: &str) -> bool {
        // Keys and names of objects in Windows.
        let for_mpv = text.split(' ').next().is_some_and(|word| MPV_WORDS.contains(&word));
        if for_mpv || text.contains(['+', '\\']) {
            return false;
        }
        let word =
            |word: &str, least: usize| word.len() >= least && word.chars().all(|c| c.is_alphabetic() || c == '\'');
        let mut letters = text.chars();
        let capitalized =
            letters.next().is_some_and(char::is_uppercase) && letters.next().is_some_and(char::is_lowercase);
        // Language codes have three letters.
        let words: Vec<_> = text.split(' ').map(|word| word.trim_end_matches(['.', ',', ':', '!', '?', '…'])).collect();
        capitalized
            || words.windows(2).any(|pair| {
                (word(pair[0], 1) || pair[0].ends_with('}')) && word(pair[1], 4) || word(pair[0], 4) && word(pair[1], 1)
            })
    }

    /// Whether the code right before a literal is a call of `tr`.
    fn translated(before: &str) -> bool {
        let before = before.trim_end().strip_suffix("tr(");
        before.is_some_and(|before| !before.ends_with(|last: char| last.is_alphanumeric() || last == '_'))
    }

    /// Whether the code right before a literal is a call for developers.
    fn internal(before: &str) -> bool {
        let line = before.rsplit(['\n', ';']).next().unwrap_or_default();
        ["log::", ".expect(", "panic!(", "trace(", "trace_once(", "unreachable!(", "eprintln!("]
            .iter()
            .any(|call| line.contains(call))
    }

    #[test]
    fn every_text_is_translated() {
        let mut wrong = Vec::new();
        let mut used = HashSet::new();
        for (file, source) in folder("src") {
            for (before, text) in literals(&source) {
                let prose = is_prose(&text);
                if translated(&before) {
                    if !text.is_empty() && !NAMES.contains(&&*text) && translate(&text).is_none() {
                        wrong.push(format!("{file}: no German entry for {text:?}"));
                    }
                } else if prose && !internal(&before) && !NAMES.contains(&&*text) {
                    wrong.push(format!("{file}: {text:?} does not go through `tr`"));
                }
                used.insert(text);
            }
        }
        // The core knows nothing about languages; the app translates what it says.
        used.extend(folder("crates/core/src").iter().flat_map(|(_, source)| literals(source)).map(|(_, text)| text));
        let core = Upscaler::ALL
            .iter()
            .flat_map(|upscaler| [upscaler.label().0, upscaler.label().1])
            .chain(ChromaUpscaler::ALL.iter().flat_map(|chroma| [chroma.label().0, chroma.label().1]))
            .chain(Quality::ALL.iter().map(|quality| quality.label()))
            .chain([VideoCodec::Copy.label(), VideoCodec::Remove.label()])
            .chain([AudioCodec::Copy.label(), AudioCodec::Remove.label()]);
        wrong.extend(
            core.filter(|text| translate(text).is_none()).map(|text| format!("core: no German entry for {text:?}")),
        );

        let mut entries = HashSet::new();
        for (english, german) in german::TEXTS {
            if !entries.insert(english) {
                wrong.push(format!("german.rs: {english:?} is there twice"));
            }
            if !used.contains(*english) {
                wrong.push(format!("german.rs: nothing uses {english:?}"));
            }
            if german.is_empty() || english.matches("{}").count() != german.matches("{}").count() {
                wrong.push(format!("german.rs: {english:?} lacks its text or one of its values"));
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    #[test]
    fn every_message_of_the_core_has_its_german() {
        // `{name}` and `{}` are the same here.
        let pattern =
            |text: String| text.split('{').map(|part| part.rsplit('}').next().unwrap()).collect::<Vec<_>>().join("{}");
        let said: Vec<_> = folder("crates/core/src")
            .iter()
            .flat_map(|(file, source)| literals(source).into_iter().map(move |found| (file, found)))
            .filter(|(_, (before, _))| !internal(before))
            .map(|(file, (_, text))| (file.clone(), pattern(text)))
            .collect();
        let known = |english: &str, text: &str| {
            // A context has its reason behind it.
            english.strip_prefix(text).is_some_and(|rest| rest.is_empty() || rest.starts_with(": "))
        };
        for (english, german) in messages::CORE.iter().chain(messages::LIBRARIES) {
            assert_eq!(english.matches("{}").count(), german.matches("{}").count(), "{english}");
        }
        for (english, _) in messages::CORE {
            assert!(said.iter().any(|(_, text)| known(english, text)), "nothing says {english:?}");
        }
        // Those of the other files are for the log, or for other devices.
        let shown = |file: &str| ["transcode.rs", "share.rs"].iter().any(|name| file.ends_with(name));
        for (_, text) in said.iter().filter(|(file, text)| shown(file) && text.contains(' ') && is_prose(text)) {
            let found = messages::CORE.iter().any(|(english, _)| known(english, text));
            assert!(found || FROM_FFMPEG.contains(&&**text), "no German for {text:?}");
        }
    }

    #[test]
    fn messages_keep_their_values() {
        let cases = [
            (
                r"Could not write C:\a\Film: 2.mp4: the folder does not exist.",
                r"C:\a\Film: 2.mp4 lässt sich nicht speichern: Der Ordner ist nicht vorhanden.",
            ),
            (
                "MP4 cannot hold the vp9 video as it is. Choose a codec instead of Copy.",
                "MP4 kann vp9-Video nicht unverändert enthalten. Statt „Kopieren“ einen Codec wählen.",
            ),
            ("could not load C:\\a.dll: LoadLibraryExW failed: x", "C:\\a.dll lässt sich nicht laden: x"),
            ("work on the GPU: the driver has stopped", "Der Treiber der Grafikkarte ist abgestürzt (work on the GPU)"),
            ("Could not read the input: Permission denied", "Die Datei lässt sich nicht lesen: Zugriff verweigert"),
            (
                "Port 80 is in use by another program or reserved by Windows",
                "Port 80 wird von einem anderen Programm benutzt oder ist von Windows reserviert",
            ),
        ];
        for (english, german) in cases {
            assert_eq!(translate_message(english).as_deref(), Some(german));
        }
        assert_eq!(translate_message("something else"), None);
        assert_eq!(values("a {} b {} c", "a 1 b 2 b 3 c"), Some(vec!["1 b 2", "3"]));
        assert_eq!(values("{}.", "x"), None);
    }

    #[test]
    fn knows_a_text_when_it_sees_one() {
        for text in ["Off", "A file", "mpv could not start", "{count} channels", "it's late", "200 % louder now"] {
            assert!(is_prose(text), "{text}");
        }
        for text in [
            "cycle",
            "cycle mute",
            "nld dut",
            "seek {step}",
            "Ctrl+",
            "{:.0} %",
            "H.264",
            "Local\\Karfunkel is running",
        ] {
            assert!(!is_prose(text), "{text}");
        }
    }

    #[test]
    fn values_fill_their_places() {
        assert_eq!(fill("{} of {}", &[&3, &"12"]), "3 of 12");
        assert_eq!(fill("In {} gespeichert", &[&"{}"]), "In {} gespeichert");
        assert_eq!(fill("Off", &[]), "Off");
    }

    #[test]
    fn finds_the_texts_in_the_code() {
        let source = "a(tr(\"One \\\"two\\\"\")); // no \"\n    // \"comment\"\nstr(\"three\"); tr(\n    r\"C:\\\",\n)";
        let source = source.replace(" // no \"", "");
        let found: Vec<_> = literals(&source).into_iter().map(|(before, text)| (translated(&before), text)).collect();
        assert_eq!(found, [(true, "One \"two\"".into()), (false, "three".into()), (false, "C:\\".into())]);
    }
}
