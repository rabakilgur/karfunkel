//! The options of each category.

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, Hsla, Role, SharedString, Stateful, Toggled, Window, div,
    prelude::*, px, rgb,
};
use karfunkel_core::{mpv::Node, paths};

use super::SettingsPanel;
use crate::{
    icons,
    menus::tracks::{LANGUAGES, language},
    settings::{self, Quality},
    theme,
    update::updates,
    widgets::{Slider, back_row, choice_row, icon, segments, separator, swatches, switch},
};

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const SPEEDS: [(f64, &str); 5] = [(0.75, "0.75×"), (1., "1×"), (1.25, "1.25×"), (1.5, "1.5×"), (2., "2×")];
const SEEK_STEPS: [(u32, &str); 5] = [(3, "3 s"), (5, "5 s"), (10, "10 s"), (15, "15 s"), (30, "30 s")];
const PORTS: [(u16, &str); 3] = [(80, "80"), (8000, "8000"), (8080, "8080")];
/// mpv's name for a colour, ours, and the colour itself.
const COLORS: [(&str, &str, u32); 5] = [
    ("#FFFFFFFF", "White", 0xffffff),
    ("#FFD0D0D0", "Grey", 0xd0d0d0),
    ("#FFFFE45C", "Yellow", 0xffe45c),
    ("#FF7FE3F0", "Cyan", 0x7fe3f0),
    ("#FF9BE89B", "Green", 0x9be89b),
];
/// The formats a receiver decodes by itself.
const PASSTHROUGH: &str = "ac3,eac3,dts-hd,truehd";

/// One option: its name, what it means, and a control at the end, or below if there is no room.
fn option(label: &'static str, hint: impl Into<SharedString>, control: impl IntoElement) -> Stateful<Div> {
    let hint = hint.into();
    div()
        .id(label)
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
    label: &'static str,
    hint: impl Into<SharedString>,
    on: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    option(label, hint, switch(ElementId::from("switch"), on, cx))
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
    label: &'static str,
    value: impl Into<SharedString>,
    glyph: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let end =
        div().flex().items_center().gap(px(10.)).text_color(theme::muted()).child(value.into()).child(icon(glyph, 12.));
    option(label, "", end)
        .role(Role::Button)
        .aria_label(label)
        .focusable()
        .tab_stop(true)
        .hover(|style| style.bg(theme::hover()))
        .focus_visible(|style| style.bg(theme::hover()))
        .on_click(on_click)
        .into_any_element()
}

fn note(text: &'static str) -> AnyElement {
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

impl SettingsPanel {
    /// A toggle for an mpv property.
    fn property(
        &self,
        label: &'static str,
        hint: &'static str,
        property: &'static str,
        on_value: &'static str,
        off_value: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = self.player.state(cx).text(property);
        let on = ![off_value, "no", ""].contains(&&*current);
        let value = if on { off_value } else { on_value };
        toggle(
            label,
            hint,
            on,
            cx.listener(move |panel, _, _, cx| settings::set(&panel.player, property, value, cx)),
            cx,
        )
    }

    pub(super) fn playback(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let settings = settings::get(cx);
        let (folder, speed, step) = (settings.play_folder, settings.speed, settings.seek_step);
        vec![
            self.property(
                "Resume where you left off",
                "Remembers the position when you close a video",
                "save-position-on-quit",
                "yes",
                "no",
                cx,
            ),
            toggle(
                "Play the next file in the folder",
                "Applies to the next file you open",
                folder,
                cx.listener(move |_, _, _, cx| settings::update(cx, |settings| settings.play_folder = !folder)),
                cx,
            ),
            self.property("Keep the window open at the end", "", "keep-open", "yes", "no", cx),
            option(
                "Starting speed",
                "",
                segments(
                    SPEEDS,
                    Some(speed),
                    cx.processor(|panel, speed: f64, _, cx| {
                        settings::update(cx, |settings| settings.speed = speed);
                        panel.player.set("speed", speed);
                    }),
                ),
            )
            .into_any_element(),
            option(
                "Arrow keys jump",
                "",
                segments(
                    SEEK_STEPS,
                    Some(step),
                    cx.processor(|panel, step: u32, _, cx| {
                        settings::update(cx, |settings| settings.seek_step = step);
                        for command in settings::get(cx).seek_keys() {
                            panel.player.command(&command);
                        }
                    }),
                ),
            )
            .into_any_element(),
            self.language("Audio language", "alang", cx),
            self.language("Subtitle language", "slang", cx),
        ]
    }

    fn language(&self, label: &'static str, property: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let chosen = language(&self.player.state(cx).text(property)).unwrap_or_else(|| "The file's default".into());
        let choose = cx.listener(move |panel, _, _, cx| {
            panel.choosing = Some((label, property));
            panel.scroll.set_offset(Default::default());
            cx.notify();
        });
        link(label, chosen, icons::FORWARD, choose)
    }

    pub(super) fn video(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let quality = settings::get(cx).quality;
        let choose = cx.processor(|panel, quality: Quality, _, cx| {
            settings::scale(&panel.player, |settings| settings.quality = quality, cx);
        });
        let qualities = [(Quality::Fast, "Fast"), (Quality::Standard, "Standard"), (Quality::High, "High")];
        vec![
            self.property(
                "Hardware decoding",
                "Leaves the work to the graphics card and saves power",
                "hwdec",
                "auto",
                "no",
                cx,
            ),
            option("Scaling quality", "High needs a strong graphics card", segments(qualities, Some(quality), choose))
                .into_any_element(),
            self.property(
                "HDR output",
                "Used when HDR is switched on in Windows",
                "target-colorspace-hint",
                "auto",
                "no",
                cx,
            ),
            note(
                "Everything in the picture menu keeps what you chose last, except for aspect ratio, zoom and rotation.",
            ),
        ]
    }

    pub(super) fn audio(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            self.property(
                "Exclusive mode",
                "Sound goes straight to the device, and other programs stay silent",
                "audio-exclusive",
                "yes",
                "no",
                cx,
            ),
            self.property(
                "Pass through surround sound",
                "Your receiver decodes Dolby and DTS. The equalizer and the like have no effect then.",
                "audio-spdif",
                PASSTHROUGH,
                "",
                cx,
            ),
            self.property("Keep the pitch at other speeds", "", "audio-pitch-correction", "yes", "no", cx),
        ]
    }

    pub(super) fn subtitles(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let state = self.player.state(cx);
        let (size, outline) = (state.number("sub-font-size"), state.number("sub-outline-size"));
        let color = state.text("sub-color");
        let current = COLORS.iter().map(|(name, ..)| *name).find(|name| *name == color);
        let boxed = state.text("sub-border-style") == "background-box";
        let slider = |name: &'static str, property: &'static str, range, value, step| {
            let player = self.player.clone();
            Slider::new(name, range, value, step, move |value: f64, _, cx| settings::set(&player, property, value, cx))
        };
        let colors = COLORS.map(|(value, name, color)| (value, name, Hsla::from(rgb(color))));
        vec![
            option(
                "Text size",
                "",
                short_slider(format!("{size:.0}"), slider("Text size", "sub-font-size", (16., 80.), size, 1.)),
            )
            .into_any_element(),
            option(
                "Text colour",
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
                "Outline",
                "",
                short_slider(format!("{outline:.1}"), slider("Outline", "sub-outline-size", (0., 6.), outline, 0.25)),
            )
            .into_any_element(),
            toggle(
                "Dark box behind the text",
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
                "Load files with similar names",
                "Not only those named exactly like the video. Applies to the next file you open.",
                "sub-auto",
                "fuzzy",
                "exact",
                cx,
            ),
            note("Subtitles that bring a style of their own keep it, unless you change that in the subtitle menu."),
        ]
    }

    pub(super) fn sharing(cx: &mut Context<Self>) -> Vec<AnyElement> {
        let choose = cx.processor(|_, port: u16, _, cx| settings::update(cx, |settings| settings.port = port));
        vec![
            option(
                "Port",
                "With 80, the address needs no number. Take another one if a program on this computer already uses it. Applies the next time you share.",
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
                "Karfunkel",
                "Free software under the GNU General Public License, version 3 or later",
                div().text_color(theme::muted()).child(env!("CARGO_PKG_VERSION")),
            )
            .into_any_element(),
            option("Updates", updates, button).into_any_element(),
            option("Player", "", div().text_color(theme::muted()).child(mpv)).into_any_element(),
            link("Source code", "GitHub", icons::EXTERNAL, |_, _, cx| cx.open_url(REPOSITORY)),
            link("Third-party notices", "", icons::EXTERNAL, |_, _, cx| {
                cx.open_url(&format!("{REPOSITORY}/blob/main/THIRD-PARTY-NOTICES.md"));
            }),
            link("Configuration folder", "mpv.conf, input.conf", icons::FOLDER, |_, _, cx| {
                let folder = paths::config_dir();
                if let Err(error) = std::fs::create_dir_all(&folder) {
                    log::error!("{}: {error}", folder.display());
                }
                cx.open_with_system(&folder);
            }),
        ]
    }

    pub(super) fn languages(
        &self,
        title: &'static str,
        property: &'static str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let current = self.player.state(cx).text(property);
        let any = ("", "", "The file's default");
        let choices = std::iter::once(&any).chain(LANGUAGES).map(|&(code, _, name)| {
            let choose = cx.listener(move |panel: &mut Self, _, _, cx| {
                let codes = if code.is_empty() { Vec::new() } else { vec![code] };
                settings::set(&panel.player, property, codes, cx);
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
