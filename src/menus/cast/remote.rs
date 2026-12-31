//! The page that makes a phone the remote control of the TV.

use std::sync::{
    Mutex, MutexGuard,
    atomic::{AtomicU64, Ordering},
};

use async_channel::{Receiver, Sender};
use karfunkel_core::{
    cast::Hdr,
    share::{Answer, Request},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    menus::tracks,
    player::state::{Entry, State, TrackKind},
};

/// What a button on the page wants, for example `{"volume": 40}`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Wish {
    Paused(bool),
    /// In seconds, like the jumps.
    Time(f64),
    Jump(f64),
    /// In percent.
    Volume(f64),
    Muted(bool),
    Next,
    Previous,
    /// The number of a file in the playlist.
    Entry(i64),
    Audio(i64),
    Subtitles(Option<i64>),
    /// "What did they say?"
    Replay,
    Quality(Option<u32>),
    Hdr(Hdr),
    /// The untouched file instead of a converted version that is not needed any more.
    Original,
    Stop,
}

/// Counts the playlists, so that the page only loads new ones. A page can stay open from one TV to the next.
static PLAYLISTS: AtomicU64 = AtomicU64::new(0);

/// What the page shows, for the threads of the server.
pub struct Board {
    state: Mutex<String>,
    playlist: Mutex<String>,
    wishes: Sender<Wish>,
}

fn lock(text: &Mutex<String>) -> MutexGuard<'_, String> {
    text.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Board {
    pub fn new() -> (Self, Receiver<Wish>) {
        let (wishes, received) = async_channel::unbounded();
        let (state, playlist) = (Mutex::new("{}".into()), Mutex::new("[]".into()));
        (Self { state, playlist, wishes }, received)
    }

    /// Takes what `describe` returns.
    pub fn set_state(&self, mut state: Value) {
        state["playlist"] = PLAYLISTS.load(Ordering::Relaxed).into();
        *lock(&self.state) = state.to_string();
    }

    pub fn set_playlist(&self, playlist: &[Entry]) {
        *lock(&self.playlist) = describe_playlist(playlist).to_string();
        PLAYLISTS.fetch_add(1, Ordering::Relaxed);
    }
}

fn describe_playlist(playlist: &[Entry]) -> Value {
    playlist.iter().map(|entry| json!({ "name": entry.name(), "current": entry.current })).collect()
}

/// What the page has to know. `qualities` are those of the file with their sizes, and `quality` is the current one.
pub fn describe(
    state: &State,
    time: f64,
    tv: &str,
    waits: bool,
    qualities: &[(Option<u32>, String)],
    quality: Option<u32>,
) -> Value {
    let tracks = |kind| {
        let tracks = state.tracks.iter().filter(|track| track.kind == kind);
        tracks
            .map(|track| json!({ "id": track.id, "name": tracks::describe(track).0, "selected": track.selected }))
            .collect::<Value>()
    };
    json!({
        "tv": tv,
        "title": state.title,
        "waits": waits,
        "paused": state.paused || state.ended,
        "time": time,
        "duration": state.length(),
        "volume": state.volume.min(100.),
        "muted": state.muted,
        "audio": tracks(TrackKind::Audio),
        "subtitles": tracks(TrackKind::Subtitles),
        "qualities": qualities,
        "quality": quality,
    })
}

/// Answers a request under `/remote`.
pub fn answer(board: &Board, request: &Request) -> Option<Answer> {
    let json = "application/json";
    let answer = |status, kind, body: String| Some(Answer { status, kind, body: body.into_bytes() });
    match (&*request.method, &*request.path) {
        ("GET" | "HEAD", "/remote") => answer("200 OK", "text/html; charset=utf-8", include_str!("remote.html").into()),
        ("GET" | "HEAD", "/remote/state") => answer("200 OK", json, lock(&board.state).clone()),
        ("GET" | "HEAD", "/remote/playlist") => answer("200 OK", json, lock(&board.playlist).clone()),
        ("POST", "/remote/wish") => {
            // Any website can send something here, but none can add a header of its own.
            let wish = request.header("x-karfunkel").and_then(|_| serde_json::from_slice(&request.body).ok());
            let known = wish.map(|wish| board.wishes.try_send(wish)).is_some();
            answer(if known { "200 OK" } else { "403 Forbidden" }, json, "{}".into())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use karfunkel_core::mpv::Node;

    use super::*;

    #[test]
    fn the_page_and_the_app_mean_the_same() {
        let read = |text: &str| serde_json::from_str::<Wish>(text).ok();
        assert_eq!(read(r#"{"volume":40}"#), Some(Wish::Volume(40.)));
        assert_eq!(read(r#"{"jump":-10}"#), Some(Wish::Jump(-10.)));
        assert_eq!(read(r#"{"subtitles":null}"#), Some(Wish::Subtitles(None)));
        assert_eq!(read(r#"{"quality":720}"#), Some(Wish::Quality(Some(720))));
        assert_eq!(read(r#""stop""#), Some(Wish::Stop));
        assert_eq!(read(r#""replay""#), Some(Wish::Replay));
        let hdr = Hdr { on: true, hdr10_plus: false, dolby_vision: true };
        assert_eq!(read(r#"{"hdr":{"on":true,"hdr10_plus":false,"dolby_vision":true}}"#), Some(Wish::Hdr(hdr)));
        for nonsense in [r#"{"volume":"loud"}"#, r#"{"command":"quit"}"#, "", "[]"] {
            assert_eq!(read(nonsense), None, "{nonsense}");
        }
    }

    #[test]
    fn phones_learn_names_but_no_folders() {
        let map = |entries: &[(&str, Node)]| {
            Node::Map(entries.iter().map(|(key, value)| ((*key).to_owned(), value.clone())).collect())
        };
        let playlist = Node::Array(vec![
            map(&[("filename", r"C:\Users\me\Film.mkv".into()), ("current", true.into())]),
            map(&[("filename", "https://example.org/a/b.mp4".into()), ("title", "Another".into())]),
        ]);
        let mut state = State::default();
        state.apply("playlist", playlist);
        let expected = json!([{ "name": "Film.mkv", "current": true }, { "name": "Another", "current": false }]);
        assert_eq!(describe_playlist(&state.playlist), expected);

        state.apply("path", r"C:\Users\me\Film.mkv".into());
        state.apply("volume", 130.0.into());
        let described = describe(&state, 1.5, "TV", false, &[(None, "3840 × 1744".into())], None);
        assert_eq!(described["qualities"], json!([[null, "3840 × 1744"]]));
        assert_eq!((&described["volume"], &described["time"]), (&json!(100.0), &json!(1.5)));
        assert!(!described.to_string().contains("Users"));
    }
}
