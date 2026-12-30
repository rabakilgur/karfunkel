//! What the sheet shows.

use std::path::Path;

use gpui::{
    AnyElement, App, Context, Div, Entity, EventEmitter, Render, Role, SharedString, Stateful, Toggled, Window, div,
    prelude::*, px,
};
use karfunkel_core::transcode::{Container, Quality};

use super::{Choices, Convert, Phase, converter, file_name, time_left};
use crate::{
    icons,
    language::{Text, number, tr},
    menus::Menu,
    theme,
    widgets::{action_row, explained, icon, link_row, progress_bar, push_button, segments, sheet, switch},
    window::toast,
};

/// The user would rather close the app than wait for the conversion.
pub struct CloseApp;

impl EventEmitter<CloseApp> for Convert {}

/// The converter while it is on screen.
struct View(Entity<Convert>);

impl Render for View {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0.update(cx, |convert, cx| convert.content(cx))
    }
}

/// Opens the sheet with whatever the converter has to show.
pub fn show(window: &mut Window, cx: &mut App) {
    let convert = converter(cx).clone();
    let view = cx.new(|cx| {
        let id = cx.entity_id();
        cx.on_release(move |this: &mut View, cx| this.0.update(cx, |convert, _| convert.closed(id))).detach();
        View(convert.clone())
    });
    convert.update(cx, |convert, _| convert.view = Some(view.entity_id()));
    sheet::open(tr("Convert"), px(420.), None, view, window, cx);
}

/// The row in the gear menu. Without a file, it is only there while there is something to see.
pub fn menu_row(menu: &Menu, cx: &mut Context<Menu>) -> Option<AnyElement> {
    let value = match &converter(cx).read(cx).phase {
        Phase::Choosing if menu.player.state(cx).idle => return None,
        Phase::Choosing => String::new(),
        Phase::Running { fraction, .. } => percent(*fraction),
        Phase::Done => tr("Done").into(),
        Phase::Failed(_) => tr("Failed").into(),
    };
    let open = cx.listener(|menu, _, window, cx| {
        let (convert, player) = (converter(cx).clone(), menu.player.clone());
        if convert.update(cx, |convert, cx| convert.prepare(&player, cx)) {
            show(window, cx);
        } else {
            toast::show(tr("Only files on this computer can be converted"), cx);
        }
        menu.close(cx);
    });
    Some(if value.is_empty() {
        action_row(icons::CONVERT, tr("Convert…"), open).into_any_element()
    } else {
        link_row(icons::CONVERT, tr("Convert…"), tr(""), value, open).into_any_element()
    })
}

fn percent(fraction: f32) -> String {
    format!("{} %", (fraction * 100.) as u32)
}

/// `enabled` is false for what has no effect with the other choices.
fn row(label: Text, tip: Text, enabled: bool, control: impl IntoElement) -> Stateful<Div> {
    explained(div().id(label), tip)
        .min_h(px(30.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(div().flex_none().when(!enabled, |label| label.text_color(theme::muted())).child(label))
        .child(div().when(!enabled, |control| control.opacity(0.4)).child(control))
}

/// A row that changes one of the choices.
fn choice<T: Copy + PartialEq + 'static>(
    label: Text,
    tip: Text,
    enabled: bool,
    values: impl IntoIterator<Item = (T, impl Into<SharedString>)>,
    current: T,
    change: fn(&mut Choices, T),
    cx: &mut Context<Convert>,
) -> impl IntoElement {
    let this = cx.entity().downgrade();
    let control = segments(values, Some(current), move |value, _, cx| {
        if enabled {
            let _ = this.update(cx, |this, cx| this.choose(|choices| change(choices, value), cx));
        }
    });
    row(label, tip, enabled, control)
}

fn heading(glyph: &'static str, text: impl Into<SharedString>) -> Div {
    div().flex().items_center().gap(px(10.)).child(icon(glyph, 16.)).child(text.into())
}

fn quiet(text: impl Into<SharedString>) -> Div {
    div().min_w_0().truncate().text_size(px(12.)).line_height(px(18.)).text_color(theme::muted()).child(text.into())
}

/// Keeps the end in sight, where the number and the extension are.
fn name(path: &Path) -> Div {
    div().truncate().text_ellipsis_middle().child(file_name(path))
}

fn folder(path: &Path) -> Div {
    quiet(path.display().to_string()).text_ellipsis_start()
}

fn footer() -> Div {
    div().pt(px(4.)).flex().justify_end().gap(px(8.))
}

fn page() -> Div {
    div().px(px(18.)).pt(px(2.)).pb(px(16.)).flex().flex_col().gap(px(8.))
}

impl Convert {
    fn content(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match self.phase.clone() {
            Phase::Running { .. } if self.asking => self.question(cx),
            Phase::Choosing => self.form(cx),
            Phase::Running { fraction, speed, cancelling } => self.running(fraction, speed, cancelling, cx),
            Phase::Done => self.done(cx),
            Phase::Failed(message) => self.failed(message, cx),
        }
    }

    fn form(&self, cx: &mut Context<Self>) -> AnyElement {
        let choices = self.choices;
        let hardware = choices.takes_hardware();
        let containers = Container::ALL.map(|container| (container, container.label()));
        let video = choices.container.video_codecs().iter().map(|codec| (*codec, tr(codec.label())));
        let audio = choices.container.audio_codecs().iter().map(|codec| (*codec, tr(codec.label())));
        let qualities = Quality::ALL.map(|quality| (quality, tr(quality.label())));
        let heights = self.source.heights().map(|height| (Some(height), format!("{height}p")));
        let heights = std::iter::once((None, tr("Original").into())).chain(heights);
        page()
            .child(choice(
                tr("Format"),
                tr("The kind of file. MP4 plays nearly everywhere, MKV can hold everything."),
                true,
                containers,
                choices.container,
                Choices::set_container,
                cx,
            ))
            .when(self.source.height.is_some(), |form| {
                form.child(choice(
                    tr("Video"),
                    tr("How the picture is stored. Copy keeps it as it is, which is fastest. H.265 and AV1 make smaller files than H.264, but old devices can't play them."),
                    true,
                    video,
                    choices.video,
                    |choices, codec| choices.video = codec,
                    cx,
                ))
            })
            .child(choice(
                tr("Audio"),
                tr("How the sound is stored. Copy keeps it as it is."),
                true,
                audio,
                choices.audio,
                |choices, codec| choices.audio = codec,
                cx,
            ))
            .child(choice(
                tr("Quality"),
                tr("Better quality makes a larger file. With Balanced, a difference is hard to see."),
                choices.takes_quality(),
                qualities,
                choices.quality,
                |choices, quality| choices.quality = quality,
                cx,
            ))
            .when(self.source.height.is_some(), |form| {
                form.child(choice(
                    tr("Resolution"),
                    tr("Makes the picture smaller, which saves space."),
                    choices.encodes_video(),
                    heights,
                    choices.max_height,
                    |choices, height| choices.max_height = height,
                    cx,
                ))
                .child(
                    row(
                        tr("Use the graphics card"),
                        tr("Converts much faster. The file gets a little larger for the same quality."),
                        hardware,
                        switch("knob", choices.hardware && hardware, cx),
                    )
                        .role(Role::Switch)
                        .aria_label(tr("Use the graphics card"))
                        .aria_toggled(Toggled::from(choices.hardware && hardware))
                        .when(hardware, |row| {
                            row.focusable()
                                .tab_stop(true)
                                .rounded(px(4.))
                                .focus_visible(|style| style.bg(theme::hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.choose(|choices| choices.hardware = !choices.hardware, cx);
                                }))
                        }),
                )
            })
            .child(self.output_row(cx))
            .child(
                footer().child(push_button(tr("Convert"), true, cx).on_click(cx.listener(|this, _, _, cx| this.start(cx)))),
            )
            .into_any_element()
    }

    fn output_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .pt(px(6.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().flex_1().min_w_0().child(name(&self.output)).child(folder(&self.folder)))
            .child(push_button(tr("Change…"), false, cx).on_click(cx.listener(|this, _, _, cx| this.change_name(cx))))
    }

    fn running(&self, fraction: f32, speed: f32, cancelling: bool, cx: &mut Context<Self>) -> AnyElement {
        let pace = number(format!("{speed:.1}"));
        let details = match time_left(fraction, speed, self.source.duration) {
            _ if cancelling => tr("Cancelling…").into(),
            Some(left) => tr("{}, {}× speed").with(&[&left, &pace]),
            None if speed > 0. => tr("{}× speed").with(&[&pace]),
            None => tr("Starting…").into(),
        };
        page()
            .child(name(&self.output))
            .child(progress_bar(fraction, cx))
            .child(div().flex().justify_between().child(quiet(percent(fraction))).child(quiet(details)))
            .child(
                footer().child(
                    push_button(tr("Cancel"), false, cx).on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                ),
            )
            .into_any_element()
    }

    fn question(&self, cx: &mut Context<Self>) -> AnyElement {
        page()
            .child(div().child(tr("Stop converting and close?")))
            .child(div().text_color(theme::muted()).child(tr("What has been converted so far will be deleted.")))
            .child(
                footer()
                    .child(push_button(tr("Keep converting"), false, cx).on_click(cx.listener(|this, _, _, cx| {
                        this.asking = false;
                        cx.notify();
                    })))
                    .child(
                        push_button(tr("Stop and close"), true, cx)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(CloseApp))),
                    ),
            )
            .into_any_element()
    }

    fn done(&self, cx: &mut Context<Self>) -> AnyElement {
        page()
            .child(heading(icons::CHECK, tr("Converted")))
            .child(div().child(name(&self.output)).child(folder(self.output.parent().unwrap_or(&self.folder))))
            .child(
                footer()
                    .child(push_button(tr("Close"), false, cx).on_click(cx.listener(|_, _, _, cx| {
                        sheet::close(cx);
                    })))
                    .child(push_button(tr("Show in folder"), true, cx).on_click(cx.listener(|this, _, _, cx| {
                        cx.reveal_path(&this.output);
                        sheet::close(cx);
                    }))),
            )
            .into_any_element()
    }

    fn failed(&self, message: SharedString, cx: &mut Context<Self>) -> AnyElement {
        page()
            .child(heading(icons::WARNING, tr("The conversion failed")))
            .child(div().child(message))
            .child(footer().child(push_button(tr("Back"), true, cx).on_click(cx.listener(|this, _, _, cx| {
                this.phase = Phase::Choosing;
                this.find_name(cx);
                cx.notify();
            }))))
            .into_any_element()
    }
}
