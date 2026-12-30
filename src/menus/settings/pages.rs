//! The options of each category.

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, Hsla, Role, SharedString, Stateful, Toggled, Window, div,
    prelude::*, px, rgb,
};
use karfunkel_core::{mpv::Node, paths};

use super::{SettingsPanel, Wish};
use crate::{
    icons,
    language::{self, Language, Text, number, tr},
    menus::tracks::{LANGUAGES, language as language_name},
    recent,
    settings::{self, Intros, Quality},
    theme,
    update::updates,
    widgets::{Slider, back_row, choice_row, explained, icon, segments, separator, swatches, switch},
};

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const SPEEDS: [(f64, &str); 5] = [(0.75, "0.75×"), (1., "1×"), (1.25, "1.25×"), (1.5, "1.5×"), (2., "2×")];
const SEEK_STEPS: [(u32, &str); 5] = [(3, "3 s"), (5, "5 s"), (10, "10 s"), (15, "15 s"), (30, "30 s")];
const PORTS: [(u16, &str); 3] = [(80, "80"), (8000, "8000"), (8080, "8080")];
/// mpv's name for a colour, ours, and the colour itself.
const COLORS: [(&str, Text, u32); 5] = [
    ("#FFFFFFFF", tr("White"), 0xffffff),
    ("#FFD0D0D0", tr("Grey"), 0xd0d0d0),
    ("#FFFFE45C", tr("Yellow"), 0xffe45c),
    ("#FF7FE3F0", tr("Cyan"), 0x7fe3f0),
    ("#FF9BE89B", tr("Green"), 0x9be89b),
];
/// The formats a receiver decodes by itself.
const PASSTHROUGH: &str = "ac3,eac3,dts-hd,truehd";

/// One option: its name, a tooltip about what it does and when one wants it, what has to be known at a glance, and a control at the end, or below if there is no room.
fn option(label: Text, tip: Text, hint: impl Into<SharedString>, control: impl IntoElement) -> Stateful<Div> {
    let hint = hint.into();
    explained(div().id(label), tip)
        .flex_none()
        .min_h(px(48.))
        .px(px(14.))
        .py(px(8.))
        .rounded(px(6.))
        .bg(theme::pressed())
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(16.))
        .gap_y(px(6.))
        .child(div().flex_1().min_w(px(150.)).child(label).when(!hint.is_empty(), |text| {
            text.child(div().text_size(px(12.)).line_height(px(16.)).text_color(theme::muted()).child(hint))
        }))
        .child(control)
}

/// An option that a click anywhere on it switches.
fn toggle(
    label: Text,
    tip: Text,
    hint: impl Into<SharedString>,
    on: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    option(label, tip, hint, switch(ElementId::from("switch"), on, cx))
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(Toggled::from(on))
        .focusable()
        .tab_stop(true)
        .hover(|style| style.bg(theme::hover()))
        .focus_visible(|style| style.bg(theme::hover()))
        .on_click(on_click)
        .into_any_element()
}

/// A slider for the end of an option.
fn short_slider(value: impl Into<SharedString>, slider: Slider) -> impl IntoElement {
    div()
        .flex_none()
        .w(px(210.))
        .flex()
        .items_center()
        .gap(px(10.))
        .child(div().flex_1().child(slider.with_keyboard()))
        .child(div().w(px(34.)).text_right().text_color(theme::muted()).child(value.into()))
}

/// An option that leads somewhere else.
fn link(
    label: Text,
    tip: Text,
    value: impl Into<SharedString>,
    glyph: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let end =
        div().flex().items_center().gap(px(10.)).text_color(theme::muted()).child(value.into()).child(icon(glyph, 12.));
    option(label, tip, "", end)
        .role(Role::Button)
        .aria_label(label)
        .focusable()
        .tab_stop(true)
        .hover(|style| style.bg(theme::hover()))
        .focus_visible(|style| style.bg(theme::hover()))
        .on_click(on_click)
        .into_any_element()
}

pub(super) fn note(text: Text) -> AnyElement {
    div()
        .flex_none()
        .px(px(14.))
        .py(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(theme::muted())
        .child(text)
        .into_any_element()
}

/// What the list of languages says when none is chosen.
fn none((_, place): Wish) -> Text {
    if place == 0 { tr("The file's default") } else { tr("None") }
}

/// Puts a language at a place of the list, each only once. Without one, the list ends there.
fn choose_language<'a>(mut languages: Vec<&'a str>, place: usize, code: &'a str) -> Vec<&'a str> {
    if code.is_empty() {
        languages.truncate(place);
        return languages;
    }
    languages.splice(place..(place + 1).min(languages.len()), [code]);
    let mut index = 0;
    languages.retain(|language| {
        index += 1;
        *language != code || index == place + 1
    });
    languages
}

impl SettingsPanel {
    /// A toggle for an mpv property.
    fn property(
        &self,
        label: Text,
        tip: Text,
        hint: Text,
        property: &'static str,
        [on_value, off_value]: [&'static str; 2],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = self.player.state(cx).text(property);
        let on = ![off_value, "no", ""].contains(&&*current);
        let value = if on { off_value } else { on_value };
        toggle(
            label,
            tip,
            hint,
            on,
            cx.listener(move |panel, _, _, cx| settings::set(&panel.player, property, value, cx)),
            cx,
        )
    }

    pub(super) fn general(cx: &mut Context<Self>) -> Vec<AnyElement> {
        let recent = settings::get(cx).show_recent;
        let choose = cx.processor(|_, language: Language, _, cx| {
            language::choose(language);
            settings::update(cx, |settings| settings.language = language);
        });
        let lets_go = settings::get(cx).pin_while_playing;
        // Those who read only one of them have to find it.
        let languages = [
            (Language::System, tr("Like Windows").into()),
            (Language::English, SharedString::from("English")),
            (Language::German, "Deutsch".into()),
        ];
        vec![
            option(
                tr("Language"),
                tr("The language of menus and messages. It changes nothing about videos and their subtitles."),
                "",
                segments(languages, Some(settings::get(cx).language), choose),
            )
            .into_any_element(),
            toggle(
                tr("On top only while playing"),
                tr(
                    "When you pause, other windows can cover the pinned one. When you play again, it comes back, for example with the media keys.",
                ),
                tr("For the pin in the title bar"),
                lets_go,
                cx.listener(move |_, _, _, cx| {
                    settings::update(cx, |settings| settings.pin_while_playing = !lets_go);
                }),
                cx,
            ),
            toggle(
                tr("Show recent videos"),
                tr(
                    "The start screen shows what you watched last, and a click goes on where you stopped. Switched off, Karfunkel also forgets the list and its pictures.",
                ),
                tr("Only on this computer"),
                recent,
                cx.listener(move |_, _, _, cx| {
                    settings::update(cx, |settings| settings.show_recent = !recent);
                    recent::switch(!recent);
                }),
                cx,
            ),
        ]
    }

    pub(super) fn playback(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let settings = settings::get(cx);
        let (folder, speed, step) = (settings.play_folder, settings.speed, settings.seek_step);
        let (intros, remember) = (settings.intros, settings.remember_videos);
        let (unplugged, locked) = (settings.pause_unplugged, settings.pause_locked);
        let mut options = vec![
            self.property(
                tr("Resume where you left off"),
                tr("The next time you open the video, it goes on at the same place, with the same sound and subtitles."),
                tr("Remembers the position when you close a video"),
                "save-position-on-quit",
                ["yes", "no"],
                cx,
            ),
            toggle(
                tr("Remember settings for each video"),
                tr("Speed, picture, sound and subtitle tracks and their delays then belong to the video you change them for, and come back with it. The next video starts with the general settings again."),
                tr("To change the picture for all videos, switch this off first"),
                remember,
                cx.listener(move |panel, _, _, cx| {
                    settings::update(cx, |settings| settings.remember_videos = !remember);
                    panel.player.remember_videos(!remember, cx);
                }),
                cx,
            ),
            toggle(
                tr("Play the next file in the folder"),
                tr("When a video ends, the next one from its folder starts. Good for series."),
                tr("Applies to the next file you open"),
                folder,
                cx.listener(move |_, _, _, cx| settings::update(cx, |settings| settings.play_folder = !folder)),
                cx,
            ),
            option(
                tr("Intros"),
                tr("Karfunkel finds an intro by the sound that the episodes in a folder have in common. Going back to a skipped one plays it."),
                "",
                segments(
                    [(Intros::Button, tr("Show a button")), (Intros::Skip, tr("Skip")), (Intros::Off, tr("Off"))],
                    Some(intros),
                    cx.processor(|_, intros: Intros, _, cx| {
                        settings::update(cx, |settings| settings.intros = intros);
                    }),
                ),
            )
            .into_any_element(),
            self.property(
                tr("Keep the window open at the end"),
                tr("Stays on the last picture when everything has been played. Switched off, Karfunkel closes by itself."),
                tr(""),
                "keep-open",
                ["yes", "no"],
                cx,
            ),
            toggle(
                tr("Pause when headphones disconnect"),
                tr("Keeps the sound from going on through the speakers. Playback stays paused until you start it again."),
                tr("Or when any other device that is playing the sound disappears"),
                unplugged,
                cx.listener(move |_, _, _, cx| {
                    settings::update(cx, |settings| settings.pause_unplugged = !unplugged);
                }),
                cx,
            ),
            toggle(
                tr("Pause when the computer is locked"),
                tr("You don't miss anything while you are away. Playback stays paused until you start it again."),
                tr("Music without a video goes on"),
                locked,
                cx.listener(move |_, _, _, cx| settings::update(cx, |settings| settings.pause_locked = !locked)),
                cx,
            ),
            option(
                tr("Starting speed"),
                tr("The speed Karfunkel starts with. The menu changes it until Karfunkel closes."),
                "",
                segments(
                    SPEEDS.map(|(speed, label)| (speed, number(label))),
                    Some(speed),
                    cx.processor(|panel, speed: f64, _, cx| {
                        settings::update(cx, |settings| settings.speed = speed);
                        panel.player.set_general_speed(speed, cx);
                    }),
                ),
            )
            .into_any_element(),
            option(
                tr("Arrow keys jump"),
                tr("Short jumps help to hear a sentence again, long ones to get past an intro."),
                "",
                segments(
                    SEEK_STEPS,
                    Some(step),
                    cx.processor(|panel, step: u32, _, cx| {
                        settings::update(cx, |settings| settings.seek_step = step);
                        let keys = settings::get(cx).seek_keys();
                        panel.player.bind(&keys, cx);
                    }),
                ),
            )
            .into_any_element(),
            self.language(
                tr("Audio language"),
                tr("The language Karfunkel chooses when a video has several. You can still pick another one while watching."),
                ("alang", 0),
                cx,
            ),
        ];
        // There is no second choice without a first one.
        // Not `is_on`: the code for Norwegian is `no`.
        if !self.wished(("alang", 0), cx).is_empty() {
            options.push(self.language(
                tr("Second audio language"),
                tr("Chosen when a video doesn't have the first language."),
                ("alang", 1),
                cx,
            ));
        }
        options.push(self.language(
            tr("Subtitle language"),
            tr("The subtitles Karfunkel chooses when a video has several. You can still pick others while watching."),
            ("slang", 0),
            cx,
        ));
        let chosen = !self.wished(("slang", 0), cx).is_empty();
        if chosen {
            options.push(self.language(
                tr("Second subtitle language"),
                tr("Chosen when a video has no subtitles in the first language."),
                ("slang", 1),
                cx,
            ));
        }
        // `no` would also leave out those for what is said in another language.
        let foreign = !matches!(&*self.player.state(cx).text("subs-with-matching-audio"), "yes" | "");
        options.push(toggle(
            tr("Only when the sound is in another language"),
            tr("No subtitles while you hear a language you have chosen for them. Only what is said in other languages is still translated."),
            if chosen { tr("Applies to the next file you open") } else { tr("Needs a subtitle language") },
            foreign,
            cx.listener(move |panel, _, _, cx| {
                settings::set(&panel.player, "subs-with-matching-audio", if foreign { "yes" } else { "forced" }, cx);
            }),
            cx,
        ));
        options
    }

    /// Leads to the languages for a place in one of mpv's lists.
    fn language(&self, label: Text, tip: Text, wish: Wish, cx: &mut Context<Self>) -> AnyElement {
        let chosen = self.wished(wish, cx);
        let chosen = language_name(&chosen).unwrap_or_else(|| none(wish).into());
        let choose = cx.listener(move |panel, _, _, cx| {
            panel.choosing = Some((label, wish));
            panel.scroll.set_offset(Default::default());
            cx.notify();
        });
        link(label, tip, chosen, icons::FORWARD, choose)
    }

    fn wished(&self, (property, place): Wish, cx: &App) -> String {
        let languages = self.player.state(cx).value(property).items();
        languages.get(place).and_then(Node::as_str).unwrap_or_default().to_owned()
    }

    pub(super) fn video(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (quality, matches) = (settings::get(cx).quality, settings::get(cx).match_rate);
        let choose = cx.processor(|panel, quality: Quality, _, cx| {
            settings::scale(&panel.player, |settings| settings.quality = quality, cx);
        });
        let qualities = [(Quality::Fast, tr("Fast")), (Quality::Standard, tr("Standard")), (Quality::High, tr("High"))];
        vec![
            self.property(
                tr("Hardware decoding"),
                tr("Switch it off if the picture flickers, stutters or has wrong colours."),
                tr("Leaves the work to the graphics card and saves power"),
                "hwdec",
                ["auto", "no"],
                cx,
            ),
            option(
                tr("Scaling quality"),
                tr("How carefully the picture is fitted to the window. Fast saves battery, High shows a little more detail."),
                tr("High needs a strong graphics card"),
                segments(qualities, Some(quality), choose),
            )
                .into_any_element(),
            self.property(
                tr("HDR output"),
                tr("Shows HDR videos with the brightness and colours of an HDR screen. Switched off, they are converted for normal screens."),
                tr("Used when HDR is switched on in Windows"),
                "target-colorspace-hint",
                ["auto", "no"],
                cx,
            ),
            toggle(
                tr("Match the screen's refresh rate"),
                tr("Movement gets more even, because every frame stays on screen for the same time. A simple alternative to “Smooth motion”. The screen may go black for a moment."),
                tr("In fullscreen, if the current rate doesn't suit the video"),
                matches,
                cx.listener(move |_, _, _, cx| settings::update(cx, |settings| settings.match_rate = !matches)),
                cx,
            ),
            note(
                tr("Everything in the picture menu keeps what you chose last, except for aspect ratio, zoom and rotation."),
            ),
        ]
    }

    pub(super) fn audio(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            self.property(
                tr("Exclusive mode"),
                tr("Windows then changes nothing about the sound. Worth it with good headphones or a hi-fi system."),
                tr("Sound goes straight to the device, and other programs stay silent"),
                "audio-exclusive",
                ["yes", "no"],
                cx,
            ),
            self.property(
                tr("Pass through surround sound"),
                tr("Only for an amplifier or a soundbar that knows these formats. Leave it off for headphones and simple speakers."),
                tr("Your receiver decodes Dolby and DTS. The equalizer and the like have no effect then."),
                "audio-spdif",
                [PASSTHROUGH, ""],
                cx,
            ),
            self.property(
                tr("Keep the pitch at other speeds"),
                tr("Voices don't get higher when you play faster, or lower when you play slower."),
                tr(""),
                "audio-pitch-correction",
                ["yes", "no"],
                cx,
            ),
        ]
    }

    pub(super) fn subtitles(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let state = self.player.state(cx);
        let (size, outline) = (state.number("sub-font-size"), state.number("sub-outline-size"));
        let color = state.text("sub-color");
        let current = COLORS.iter().map(|(name, ..)| *name).find(|name| *name == color);
        let boxed = state.text("sub-border-style") == "background-box";
        let slider = |name: Text, property: &'static str, range, value, step| {
            let player = self.player.clone();
            Slider::new(name, range, value, step, move |value: f64, _, cx| settings::set(&player, property, value, cx))
        };
        let colors = COLORS.map(|(value, name, color)| (value, name, Hsla::from(rgb(color))));
        vec![
            option(
                tr("Text size"),
                tr("How large subtitles are that bring no style of their own."),
                "",
                short_slider(format!("{size:.0}"), slider(tr("Text size"), "sub-font-size", (16., 80.), size, 1.)),
            )
            .into_any_element(),
            option(
                tr("Text colour"),
                tr("White is easy to read. Yellow stands out better from a bright picture."),
                "",
                swatches(
                    colors,
                    current,
                    cx.processor(|panel, color: &'static str, _, cx| {
                        settings::set(&panel.player, "sub-color", color, cx);
                    }),
                ),
            )
            .into_any_element(),
            option(
                tr("Outline"),
                tr("The dark line around the letters. It keeps them readable on a bright picture."),
                "",
                short_slider(number(format!("{outline:.1}")), slider(tr("Outline"), "sub-outline-size", (0., 6.), outline, 0.25)),
            )
            .into_any_element(),
            toggle(
                tr("Dark box behind the text"),
                tr("Easier to read on a restless picture, but it covers more of it."),
                "",
                boxed,
                cx.listener(move |panel, _, _, cx| {
                    // The offset of the shadow is the margin of the box.
                    let look: [(&str, Node); 2] = [
                        ("sub-border-style", if boxed { "outline-and-shadow" } else { "background-box" }.into()),
                        ("sub-shadow-offset", if boxed { 0. } else { 4. }.into()),
                    ];
                    for (property, value) in look {
                        settings::set(&panel.player, property, value, cx);
                    }
                }),
                cx,
            ),
            self.property(
                tr("Load files with similar names"),
                tr("Finds subtitles with the name of the video in theirs, such as “Film corrected.srt” for “Film.mkv”."),
                tr("Not only those named exactly like the video. Applies to the next file you open."),
                "sub-auto",
                ["fuzzy", "exact"],
                cx,
            ),
            note(tr("Subtitles that bring a style of their own keep it, unless you change that in the subtitle menu.")),
        ]
    }

    pub(super) fn sharing(cx: &mut Context<Self>) -> Vec<AnyElement> {
        let choose = cx.processor(|_, port: u16, _, cx| settings::update(cx, |settings| settings.port = port));
        vec![
            option(
                tr("Port"),
                tr("The number of the door through which other devices reach this computer. For those who watch, only the address changes."),
                tr("With 80, the address needs no number. Take another one if a program on this computer already uses it. Applies the next time you share."),
                segments(PORTS, Some(settings::get(cx).port), choose),
            )
            .into_any_element(),
        ]
    }

    pub(super) fn about(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mpv = self.player.state(cx).text("mpv-version");
        let (updates, button) = updates(cx).read(cx).describe(&self.player, cx);
        vec![
            option(
                tr("Karfunkel"),
                tr(""),
                tr("Free software under the GNU General Public License, version 3 or later"),
                div().text_color(theme::muted()).child(env!("CARGO_PKG_VERSION")),
            )
            .into_any_element(),
            option(tr("Updates"), tr(""), updates, button).into_any_element(),
            option(tr("Player"), tr(""), "", div().text_color(theme::muted()).child(mpv)).into_any_element(),
            link(tr("Source code"), tr(""), "GitHub", icons::EXTERNAL, |_, _, cx| cx.open_url(REPOSITORY)),
            link(tr("Third-party notices"), tr(""), "", icons::EXTERNAL, |_, _, cx| {
                cx.open_url(&format!("{REPOSITORY}/blob/main/THIRD-PARTY-NOTICES.md"));
            }),
            link(tr("Configuration folder"), tr(""), "mpv.conf, input.conf", icons::FOLDER, |_, _, cx| {
                let folder = paths::config_dir();
                if let Err(error) = std::fs::create_dir_all(&folder) {
                    log::error!("{}: {error}", folder.display());
                }
                cx.open_with_system(&folder);
            }),
        ]
    }

    pub(super) fn languages(&self, title: Text, wish: Wish, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let current = self.wished(wish, cx);
        let first = if wish.1 > 0 { self.wished((wish.0, 0), cx) } else { String::new() };
        let any = ("", "", none(wish));
        let mut languages: Vec<_> = LANGUAGES.iter().copied().filter(|(code, ..)| *code != first).collect();
        // The names come in another order in every language.
        languages.sort_by_key(|(.., name)| name.get().replace('ä', "a").replace('ü', "u"));
        let choices = std::iter::once(any).chain(languages).map(|(code, _, name)| {
            let choose = cx.listener(move |panel: &mut Self, _, _, cx| {
                let list = panel.player.state(cx).value(wish.0).clone();
                let before = list.items().iter().filter_map(Node::as_str).collect();
                settings::set(&panel.player, wish.0, choose_language(before, wish.1, code), cx);
            });
            choice_row(name, "", code == current, choose).into_any_element()
        });
        let choices: Vec<_> = choices.collect();
        let back = cx.listener(|panel, _, _, cx| {
            panel.choosing = None;
            panel.scroll.set_offset(Default::default());
            cx.notify();
        });
        [back_row(title.into(), back).into_any_element(), separator().into_any_element()]
            .into_iter()
            .chain(choices)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::choose_language;

    #[test]
    fn languages_have_an_order() {
        for (before, place, code, after) in [
            (vec![], 0, "de", vec!["de"]),
            (vec!["de"], 1, "en", vec!["de", "en"]),
            (vec!["de", "en"], 1, "fr", vec!["de", "fr"]),
            (vec!["de", "en"], 0, "en", vec!["en"]),
            (vec!["de", "en", "fr"], 0, "it", vec!["it", "en", "fr"]),
            (vec!["de", "en"], 1, "", vec!["de"]),
            (vec!["de", "en"], 0, "", vec![]),
        ] {
            assert_eq!(choose_language(before.clone(), place, code), after, "{before:?} {place} {code}");
        }
    }
}
