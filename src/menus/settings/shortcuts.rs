//! The page with the keyboard shortcuts. It shows what mpv has bound, so a key of `input.conf` appears as well.

use gpui::{AnyElement, Context, Div, FontWeight, SharedString, div, prelude::*, px};

use super::{SettingsPanel, pages::note};
use crate::{
    language::{Text, number, tr},
    player::state::State,
    theme,
    window::keys::key_labels,
};

/// The names of mpv's commands, in the order of the page. `N` stands for an amount, `+N` and `-N` for one above or below 0, and `*` for whatever follows. The name shows the amount as a time in place of `{}`. Commands with the same name share a row.
#[rustfmt::skip]
const ACTIONS: &[(Text, &[(&str, Text)])] = &[
    (tr("Playback"), &[
        ("cycle pause", tr("Play or pause")),
        ("frame-back-step", tr("One frame back")),
        ("frame-step", tr("One frame forward")),
        ("playlist-prev", tr("Previous file")),
        ("playlist-next", tr("Next file")),
        ("set playlist-pos 0", tr("First file")),
        ("set playlist-pos-1 ${playlist-count}", tr("Last file")),
        ("multiply speed 1/1.1", tr("Slower")),
        ("multiply speed 1.1", tr("Faster")),
        ("multiply speed 0.5", tr("Half the speed")),
        ("multiply speed 2.0", tr("Double the speed")),
        ("set speed 1", tr("Normal speed")),
        ("ab-loop", tr("Repeat a section: start, end, off")),
        ("cycle-values loop-file inf no", tr("Repeat the file")),
        ("set file-local-options/start *", tr("Load the file again")),
        ("update-clipboard text; loadfile ${clipboard/text} append-play; *", tr("Add the copied address or file to the playlist")),
    ]),
    (tr("Moving around"), &[
        ("seek -N", tr("{} back")),
        ("seek +N", tr("{} forward")),
        ("seek -N exact", tr("Exactly {} back")),
        ("seek +N exact", tr("Exactly {} forward")),
        ("seek 0 absolute", tr("To the beginning")),
        (SKIP_INTRO, tr("Skip the intro while its button is shown")),
        ("add chapter -1", tr("Previous chapter")),
        ("add chapter 1", tr("Next chapter")),
        ("sub-seek -1", tr("To the previous subtitle")),
        ("sub-seek 1", tr("To the next subtitle")),
        ("revert-seek", tr("Undo the last jump")),
        ("revert-seek mark", tr("Remember where undoing leads")),
    ]),
    (tr("Sound"), &[
        ("add volume -N", tr("Quieter")),
        ("add volume +N", tr("Louder")),
        ("cycle mute", tr("Mute or unmute")),
        ("cycle audio", tr("Next audio track")),
        ("add audio-delay -N", tr("Sound earlier")),
        ("add audio-delay +N", tr("Sound later")),
    ]),
    (tr("Subtitles"), &[
        ("cycle sub-visibility", tr("Show or hide subtitles")),
        ("script-message what-did-they-say", tr("What did they say?")),
        ("cycle sub", tr("Next subtitle track")),
        ("cycle sub down", tr("Previous subtitle track")),
        ("add sub-delay -N", tr("Subtitles earlier")),
        ("add sub-delay +N", tr("Subtitles later")),
        ("sub-step -1", tr("Shift them so that the previous one shows now")),
        ("sub-step 1", tr("Shift them so that the next one shows now")),
        ("add sub-scale -N", tr("Smaller subtitles")),
        ("add sub-scale +N", tr("Larger subtitles")),
        ("add sub-pos -N", tr("Subtitles up")),
        ("add sub-pos +N", tr("Subtitles down")),
        ("cycle-values sub-ass-override *", tr("Keep the file's own style or not")),
        ("cycle sub-ass-use-video-data", tr("Correct distorted subtitles")),
        ("cycle secondary-sub-visibility", tr("Show or hide the second subtitles")),
    ]),
    (tr("Picture"), &[
        ("screenshot", tr("Take a screenshot")),
        ("screenshot video", tr("Screenshot without subtitles")),
        ("screenshot window", tr("Screenshot as shown in the window")),
        ("screenshot each-frame", tr("Start or stop a screenshot of every frame")),
        ("add contrast -N", tr("Less contrast")),
        ("add contrast +N", tr("More contrast")),
        ("add brightness -N", tr("Darker")),
        ("add brightness +N", tr("Brighter")),
        ("add gamma -N", tr("Darker shadows")),
        ("add gamma +N", tr("Brighter shadows")),
        ("add saturation -N", tr("Paler colours")),
        ("add saturation +N", tr("Stronger colours")),
        ("cycle deband", tr("Smooth colour gradients")),
        ("cycle deinterlace", tr("Deinterlace")),
        ("cycle-values video-aspect-override *", tr("Aspect ratio")),
        ("add panscan -N", tr("Less zoom to fill")),
        ("add panscan +N", tr("More zoom to fill")),
        ("add video-zoom -N", tr("Smaller picture")),
        ("add video-zoom +N", tr("Larger picture")),
        ("add video-pan-x -N", tr("Picture to the left")),
        ("add video-pan-x +N", tr("Picture to the right")),
        ("add video-pan-y -N", tr("Picture up")),
        ("add video-pan-y +N", tr("Picture down")),
        ("set video-zoom 0; *", tr("Reset size and position")),
        ("cycle video", tr("Next video track")),
        ("cycle edition", tr("Next edition")),
        ("cycle-values hwdec no auto", tr("Hardware decoding on or off")),
    ]),
    (tr("Window"), &[
        ("cycle fullscreen", tr("Fullscreen")),
        ("set fullscreen no", tr("Leave fullscreen")),
        ("cycle ontop", tr("Keep on top")),
        ("script-binding select/context-menu", tr("Open the menu")),
        (FOCUS, tr("To the next button")),
        (REMOVE_ENTRY, tr("Remove the chosen entry from the playlist or the start screen")),
        (ENTRY_UP, tr("Move the chosen entry of the playlist up")),
        (ENTRY_DOWN, tr("Move the chosen entry of the playlist down")),
        ("show-progress", tr("Show the position")),
        ("show-text ${playlist}", tr("Show the playlist")),
        ("show-text ${track-list}", tr("Show all tracks")),
        ("cycle-values osd-level 3 1", tr("Always show the position or not")),
        ("script-binding stats/display-stats", tr("Show the statistics briefly")),
        ("script-binding stats/display-stats-toggle", tr("Playback statistics")),
        ("script-binding stats/display-page-4-toggle", tr("Show the keys over the video")),
        ("script-binding commands/open", tr("Open mpv's console")),
        ("quit-watch-later", tr("Quit and resume here next time")),
        ("quit", tr("Quit")),
        ("quit N", tr("Quit")),
    ]),
    (tr("mpv's lists"), &[
        ("script-binding select/select-playlist", tr("Choose from the playlist")),
        ("script-binding select/select-track", tr("Choose any track")),
        ("script-binding select/select-vid", tr("Choose a video track")),
        ("script-binding select/select-aid", tr("Choose an audio track")),
        ("script-binding select/select-sid", tr("Choose subtitles")),
        ("script-binding select/select-secondary-sid", tr("Choose second subtitles")),
        ("script-binding select/select-subtitle-line", tr("Jump to a line of the subtitles")),
        ("script-binding select/select-secondary-subtitle-line", tr("Jump to a line of the second subtitles")),
        ("script-binding select/select-chapter", tr("Choose a chapter")),
        ("script-binding select/select-edition", tr("Choose an edition")),
        ("script-binding select/select-audio-device", tr("Choose the output device")),
        ("script-binding select/select-watch-later", tr("Choose a video to resume")),
        ("script-binding select/select-watch-history", tr("Choose from the history")),
        ("script-binding select/select-binding", tr("Search the shortcuts")),
        ("script-binding select/show-properties", tr("Show all of mpv's values")),
        ("script-binding select/menu", tr("Open mpv's menu")),
    ]),
];

/// Stands for what the window does by itself.
const FOCUS: &str = "focus-next";
const SKIP_INTRO: &str = "skip-intro";
const REMOVE_ENTRY: &str = "remove-entry";
const ENTRY_UP: &str = "entry-up";
const ENTRY_DOWN: &str = "entry-down";
const OWN: [(&str, &str); 8] = [
    ("MBTN_LEFT", "cycle pause"),
    ("MBTN_LEFT_DBL", "cycle fullscreen"),
    ("MBTN_RIGHT", "script-binding select/context-menu"),
    ("ENTER", SKIP_INTRO),
    ("TAB", FOCUS),
    ("DEL", REMOVE_ENTRY),
    ("Alt+UP", ENTRY_UP),
    ("Alt+DOWN", ENTRY_DOWN),
];
/// They change how a command runs and what mpv shows about it, not what it does.
const PREFIXES: [&str; 8] =
    ["no-osd", "osd-auto", "osd-msg", "osd-bar", "osd-msg-bar", "async", "repeatable", "nonscalable"];
/// Do nothing here: mpv's own controls are off, its window belongs to ours, and discs have no menus.
const WITHOUT_EFFECT: [&str; 4] = ["ignore", "script-binding osc/", "set window-scale", "discnav"];

struct Shortcut {
    name: String,
    /// Any of them does it. Each has the keys to hold together, once for each step.
    keys: Vec<Vec<Vec<SharedString>>>,
}

/// The amount in a command if the pattern fits, 0 if it has none.
fn fits(pattern: &str, command: &[&str]) -> Option<f64> {
    let mut amount = 0.;
    let mut words = command.iter();
    for expected in pattern.split(' ') {
        if expected == "*" {
            return Some(amount);
        }
        let word = words.next()?;
        if expected.ends_with('N') {
            amount = word.parse().ok()?;
            if expected == "+N" && amount <= 0. || expected == "-N" && amount >= 0. {
                return None;
            }
        } else if expected != *word {
            return None;
        }
    }
    words.next().is_none().then_some(amount)
}

/// `5 s` or `10 min`.
fn span(seconds: f64) -> String {
    if seconds >= 60. && seconds % 60. == 0. {
        format!("{} min", seconds / 60.)
    } else {
        number(format!("{seconds} s"))
    }
}

/// The shortcuts in their groups. What has no name here comes last, as `input.conf` has it.
fn shortcuts(state: &State) -> Vec<(Text, Vec<Shortcut>)> {
    let mut found = Vec::new();
    let on_mouse = |key: &str| key.starts_with("MBTN") || key.starts_with("WHEEL");
    let own = OWN.iter().copied().filter(|(key, command)| *command != FOCUS || state.binding(key).is_none());
    let bound = state.bindings().filter(|(key, _)| !OWN.iter().any(|(own, _)| own == key && on_mouse(own)));
    // The keyboard comes first.
    let (mouse, keyboard): (Vec<_>, Vec<_>) = bound.partition(|(key, _)| on_mouse(key));
    for (key, command) in keyboard.into_iter().chain(own).chain(mouse) {
        let words: Vec<_> = command.split_whitespace().skip_while(|word| PREFIXES.contains(word)).collect();
        let command = words.join(" ");
        let useless = command.is_empty() || WITHOUT_EFFECT.iter().any(|useless| command.starts_with(useless));
        let Some(keys) = key_labels(key).filter(|_| !useless) else { continue };
        let name = ACTIONS.iter().enumerate().find_map(|(group, (_, actions))| {
            let mut actions = actions.iter().enumerate();
            actions.find_map(|(index, (pattern, name))| Some((group, index, *name, fits(pattern, &words)?)))
        });
        found.push(match name {
            Some((group, index, name, amount)) => (group, index, amount, name.with(&[&span(amount.abs())]), keys),
            None => (ACTIONS.len(), 0, 0., command, keys),
        });
    }
    // Small jumps come before large ones, and among the keys of one row, less comes before more.
    found.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.abs().total_cmp(&b.2.abs())).then(a.2.total_cmp(&b.2)));
    let mut groups: Vec<(Text, Vec<Shortcut>)> = ACTIONS
        .iter()
        .map(|(title, _)| *title)
        .chain([tr("Other commands")])
        .map(|title| (title, Vec::new()))
        .collect();
    for (group, _, _, name, keys) in found {
        let shortcuts = &mut groups[group].1;
        match shortcuts.iter_mut().find(|shortcut| shortcut.name == name) {
            Some(shortcut) => shortcut.keys.push(keys),
            None => shortcuts.push(Shortcut { name, keys: vec![keys] }),
        }
    }
    groups.retain(|(_, shortcuts)| !shortcuts.is_empty());
    groups
}

fn key_cap(label: SharedString) -> Div {
    div()
        .flex_none()
        .min_w(px(24.))
        .h(px(22.))
        .px(px(7.))
        .rounded(px(4.))
        .border_1()
        .border_color(theme::track())
        .bg(theme::hover())
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.))
        .child(label)
}

/// The keys of one way to do something, for example `Ctrl` `S`, or `G` then `S`.
fn combination(steps: Vec<Vec<SharedString>>) -> Div {
    let steps = steps.into_iter().enumerate().flat_map(|(index, keys)| {
        let then = (index > 0).then(|| div().text_color(theme::muted()).child(tr("then")));
        then.into_iter().chain(keys.into_iter().map(key_cap))
    });
    div().flex().items_center().gap(px(3.)).children(steps)
}

impl SettingsPanel {
    pub(super) fn shortcuts(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let groups = shortcuts(self.player.state(cx)).into_iter().flat_map(|(title, shortcuts)| {
            let title = div()
                .flex_none()
                .px(px(14.))
                .pt(px(12.))
                .pb(px(2.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title)
                .into_any_element();
            let rows = shortcuts.into_iter().map(|Shortcut { name, keys }| {
                div()
                    .py(px(5.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_x(px(16.))
                    .gap_y(px(4.))
                    .child(div().min_w_0().child(name))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .ml_auto()
                            .gap_x(px(12.))
                            .gap_y(px(4.))
                            .children(keys.into_iter().map(combination)),
                    )
            });
            let card = div().flex_none().px(px(14.)).py(px(5.)).rounded(px(6.)).bg(theme::pressed()).children(rows);
            [title, card.into_any_element()]
        });
        groups
            .chain([note(tr("An input.conf in the configuration folder changes these keys and adds others."))])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use karfunkel_core::mpv::Node;

    use super::*;

    fn page(bindings: &[(&str, &str)]) -> Vec<String> {
        let binding = |(key, command): &(&str, &str)| {
            let entries = [("key", (*key).into()), ("cmd", (*command).into()), ("priority", 1_i64.into())];
            Node::Map(entries.map(|(name, value): (&str, Node)| (name.to_owned(), value)).into())
        };
        let mut state = State::default();
        state.apply("input-bindings", Node::Array(bindings.iter().map(binding).collect()));
        let line = |group: Text, Shortcut { name, keys }: Shortcut| {
            let keys: Vec<_> = keys
                .iter()
                .map(|steps| steps.iter().map(|keys| keys.join("+")).collect::<Vec<_>>().join(" "))
                .collect();
            format!("{}: {name}: {}", group.get(), keys.join(", "))
        };
        let groups = shortcuts(&state);
        groups.into_iter().flat_map(|(group, rows)| rows.into_iter().map(move |row| line(group, row))).collect()
    }

    #[test]
    fn what_the_window_does_itself_is_always_there() {
        let own = [
            "Playback: Play or pause: Click",
            "Moving around: Skip the intro while its button is shown: Enter",
            "Window: Fullscreen: Double-click",
            "Window: Open the menu: Right-click",
            "Window: To the next button: Tab",
            "Window: Remove the chosen entry from the playlist or the start screen: Del",
            "Window: Move the chosen entry of the playlist up: Alt+↑",
            "Window: Move the chosen entry of the playlist down: Alt+↓",
        ];
        assert_eq!(page(&[]), own);
        assert_eq!(page(&[("MBTN_LEFT", "ignore"), ("KP1", "quit"), ("DEL", "script-binding osc/visibility")]), own);
    }

    #[test]
    fn commands_have_names_and_an_order() {
        let page = page(&[
            ("UP", "seek  60"),
            ("RIGHT", "seek 2.5"),
            ("LEFT", "no-osd seek -5"),
            ("2", "add contrast 1"),
            ("1", "add contrast -1"),
            ("3", "repeatable add contrast -2"),
            ("y", "nonscalable script-binding mine/hello"),
            ("k", "cycle pause"),
            ("x", "seek 50 absolute-percent"),
            ("TAB", "show-text ${path}"),
        ]);
        let expected = [
            "Playback: Play or pause: K, Click",
            "Moving around: 5 s back: ←",
            "Moving around: 2.5 s forward: →",
            "Moving around: 1 min forward: ↑",
            "Moving around: Skip the intro while its button is shown: Enter",
            "Picture: Less contrast: 1, 3",
            "Picture: More contrast: 2",
            "Window: Fullscreen: Double-click",
            "Window: Open the menu: Right-click",
            "Window: Remove the chosen entry from the playlist or the start screen: Del",
            "Window: Move the chosen entry of the playlist up: Alt+↑",
            "Window: Move the chosen entry of the playlist down: Alt+↓",
            "Other commands: script-binding mine/hello: Y",
            "Other commands: seek 50 absolute-percent: X",
            "Other commands: show-text ${path}: Tab",
        ];
        assert_eq!(page, expected);
    }
}
