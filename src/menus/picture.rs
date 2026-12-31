//! The popover of the picture button.

use gpui::{Context, Window, div, prelude::*};
use karfunkel_core::{
    interpolation::Interpolation,
    upscaling::{ChromaUpscaler, Upscaler},
};

use super::{
    Menu, Page,
    choices::{self, Choice},
};
use crate::{
    icons,
    language::{Text, tr},
    player::state::TrackKind,
    settings,
    widgets::{
        Slider, action_row, choice_row, hint_choice_row, icon_slider_row, link_row, marked_link_row, note_row,
        separator, slider_row, toggle_row,
    },
    window::ratio,
};

/// The properties of the "Colours" page, all from -100 to 100.
const COLORS: [(Text, Text, &str); 5] = [
    (tr("Brightness"), tr("Makes the whole picture lighter or darker, even what is black."), "brightness"),
    (tr("Contrast"), tr("Makes light parts lighter and dark ones darker. Good for videos that look flat."), "contrast"),
    (
        tr("Saturation"),
        tr("How strong the colours are. All the way to the left, the picture is black and white."),
        "saturation",
    ),
    (tr("Gamma"), tr("Makes the middle tones lighter or darker. Good for dark scenes, as black stays black."), "gamma"),
    (tr("Hue"), tr("Shifts all colours, for example when faces look green or purple."), "hue"),
];

/// What `video-aspect-override` takes, and the ratio it reports.
const ASPECTS: [(Text, &str, f64); 5] = [
    (tr("Automatic"), "no", -2.),
    (tr("16:9"), "16:9", 16. / 9.),
    (tr("4:3"), "4:3", 4. / 3.),
    (tr("2.39:1"), "2.39:1", 2.39),
    (tr("1:1"), "1:1", 1.),
];

const ROTATIONS: &[Choice] =
    &[(tr("0°"), tr(""), "0"), (tr("90°"), tr(""), "90"), (tr("180°"), tr(""), "180"), (tr("270°"), tr(""), "270")];

const DEINTERLACE: &[Choice] = &[
    (tr("Off"), tr(""), "no"),
    (tr("Automatic"), tr("Where the video says it is interlaced"), "auto"),
    (tr("Always"), tr("If you still see combs on movements"), "yes"),
];

const TONE_MAPPING: &[Choice] = &[
    (tr("Automatic"), tr(""), "auto"),
    (tr("Spline"), tr("Even contrast, a good start"), "spline"),
    (tr("BT.2390"), tr("The standard for HDR on dimmer screens"), "bt.2390"),
    (tr("BT.2446a"), tr("For well mastered films"), "bt.2446a"),
    (tr("ST 2094-40"), tr("Follows HDR10+ scene by scene"), "st2094-40"),
    (tr("Hable"), tr("Keeps detail in lights and shadows"), "hable"),
    (tr("Mobius"), tr("Keeps colours true"), "mobius"),
    (tr("Reinhard"), tr("Simple and bright"), "reinhard"),
    (tr("Clip"), tr("Cuts off what is too bright"), "clip"),
];

const PEAKS: &[Choice] = &[
    (tr("Automatic"), tr(""), "auto"),
    (tr("100 nits"), tr(""), "100"),
    (tr("200 nits"), tr(""), "200"),
    (tr("300 nits"), tr(""), "300"),
    (tr("400 nits"), tr(""), "400"),
    (tr("600 nits"), tr(""), "600"),
    (tr("1000 nits"), tr(""), "1000"),
    (tr("1500 nits"), tr(""), "1500"),
];

/// The ways to smoother motion, and whether mpv blends for them.
const MOTIONS: [(Text, Text, bool, Interpolation); 5] = [
    (tr("Off"), tr("The frames of the video"), false, Interpolation::Off),
    (tr("Blend"), tr("Mixes two frames, easy on the GPU"), true, Interpolation::Off),
    (tr("RIFE fast"), tr("New frames, mid-range GPUs"), false, Interpolation::Fast),
    (tr("RIFE balanced"), tr("Fewer errors around edges"), false, Interpolation::Balanced),
    (tr("RIFE quality"), tr("Finest motion, strong GPUs"), false, Interpolation::Quality),
];

pub fn picture(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let state = menu.player.state(cx);
    let page = Page::new(tr("Picture"));
    if !state.tracks.iter().any(|track| track.kind == TrackKind::Video) {
        return page.row(note_row(tr("This file has no picture")));
    }
    let changed = COLORS.iter().any(|(.., property)| state.number(property) != 0.);
    let (fills, deband) = (state.number("panscan") > 0., state.is_on("deband"));
    let locked = ratio::filled();
    let fill_tip = if locked {
        tr(
            "The window is locked to the shape of the video, so the picture always fills it. To change that, switch off “Lock window to it” under “Aspect ratio”. Then your own choice counts again.",
        )
    } else {
        tr("Enlarges the picture until there are no black bars. This cuts off a little at the edges.")
    };
    let rotation = choices::label(ROTATIONS, &state.text("video-rotate"));
    let deinterlace = choices::label(DEINTERLACE, &state.text("deinterlace"));
    let tone_mapping = choices::label(TONE_MAPPING, &state.text("tone-mapping"));
    let aspect = aspect(state.number("video-aspect-override"));
    let settings = settings::get(cx);
    let (upscaling, crops) = (settings.upscaling, settings.crop_bars);
    let upscaler = match upscaling.upscaler {
        Upscaler::Off if upscaling != Default::default() => tr("On"),
        upscaler => tr(upscaler.label().0),
    };
    page.row(link_row(
        icons::UPSCALING,
        tr("Upscaling"),
        tr("Enlarges small videos with better methods, so that they look sharper on a large screen. This takes a graphics card with some power."),
        upscaler,
        cx.listener(|menu, _, _, cx| menu.push(self::upscaling, cx)),
    ))
    .row(link_row(
        icons::MOTION,
        tr("Smooth motion"),
        tr("Adds frames between those of the video, so that movement looks more fluid."),
        MOTIONS[motion(menu, cx)].0,
        cx.listener(|menu, _, _, cx| menu.push(motions, cx)),
    ))
    .row(link_row(
        icons::COLORS,
        tr("Colours"),
        tr("Brightness, contrast and colours of the picture, for videos that are too dark or too pale."),
        if changed { tr("Changed") } else { tr("Original") },
        cx.listener(|menu, _, _, cx| menu.push(colors, cx)),
    ))
    .row(marked_link_row(
        icons::ASPECT,
        tr("Aspect ratio"),
        tr("The shape of the picture. Change it if people look stretched or squashed."),
        if settings.lock_ratio { icons::LOCK } else { "" },
        aspect,
        cx.listener(|menu, _, _, cx| menu.push(aspects, cx)),
    ))
    .row(link_row(
        icons::ROTATE,
        tr("Rotate"),
        tr("Turns the picture, for example when a phone video lies on its side."),
        rotation,
        cx.listener(|menu, _, _, cx| menu.push(choices::page(tr("Rotate"), "video-rotate", ROTATIONS), cx)),
    ))
    .row(link_row(
        icons::DEINTERLACE,
        tr("Deinterlace"),
        tr("Removes the fine lines that old TV recordings and DVDs show when something moves."),
        deinterlace,
        cx.listener(|menu, _, _, cx| menu.push(choices::page(tr("Deinterlace"), "deinterlace", DEINTERLACE), cx)),
    ))
    .row(link_row(
        icons::HDR,
        tr("HDR"),
        tr("How HDR videos, which are brighter than others, are fitted to your screen."),
        tone_mapping,
        cx.listener(|menu, _, _, cx| menu.push(hdr, cx)),
    ))
    .row(div().when(locked, |row| row.opacity(0.4)).child(toggle_row(
        icons::FILL,
        tr("Zoom to fill"),
        fill_tip,
        fills || locked,
        cx.listener(move |menu, _, _, _| {
            if !locked {
                menu.player.set("panscan", if fills { 0. } else { 1. });
            }
        }),
        cx,
    )))
    .row(toggle_row(
        icons::CROP,
        tr("Crop black bars"),
        tr("Cuts off black bars that are part of the video, so that films fill a wide screen or window. It looks at the whole video first, which takes a moment, and never cuts what a scene uses."),
        crops,
        cx.listener(move |_, _, _, cx| settings::update(cx, |settings| settings.crop_bars = !crops)),
        cx,
    ))
    .row(toggle_row(
        icons::DEBAND,
        tr("Smooth colour gradients"),
        tr("Removes visible steps between similar colours, for example in the sky or in fog. Fine detail may get a little softer."),
        deband,
        cx.listener(move |menu, _, _, cx| settings::set(&menu.player, "deband", !deband, cx)),
        cx,
    ))
}

/// The number of the current one in `MOTIONS`.
fn motion(menu: &Menu, cx: &Context<Menu>) -> usize {
    let state = menu.player.state(cx);
    let blend = state.is_on("interpolation") && state.text("video-sync").starts_with("display-");
    let interpolation = settings::get(cx).interpolation;
    MOTIONS
        .iter()
        .position(|&(_, _, blends, other)| other == interpolation && blends == blend)
        .or_else(|| MOTIONS.iter().position(|&(_, _, _, other)| other == interpolation))
        .unwrap_or(0)
}

fn motions(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let current = motion(menu, cx);
    Page::new(tr("Smooth motion")).rows(MOTIONS.iter().enumerate().map(
        |(index, &(label, hint, blend, interpolation))| {
            let on_click = cx.listener(move |menu: &mut Menu, _, _, cx| {
                settings::smooth(&menu.player, blend, interpolation, cx);
            });
            hint_choice_row(label, label, hint, index == current, on_click)
        },
    ))
}

fn colors(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let state = menu.player.state(cx);
    let sliders = COLORS.map(|(label, tip, property)| {
        let (value, player) = (state.number(property), menu.player.clone());
        let on_change =
            move |value: f64, _: &mut Window, cx: &mut gpui::App| settings::set(&player, property, value, cx);
        slider_row(label, tip, format!("{value:.0}"), Slider::new(label, (-100., 100.), value, 1., on_change))
    });
    Page::new(tr("Colours")).rows(sliders).row(action_row(
        icons::UNDO,
        tr("Reset"),
        cx.listener(|menu, _, _, cx| {
            for (.., property) in COLORS {
                settings::set(&menu.player, property, 0., cx);
            }
        }),
    ))
}

fn aspect(ratio: f64) -> Text {
    let ratio = if ratio > 0. { ratio } else { -2. };
    ASPECTS.iter().find(|(_, _, other)| (ratio - other).abs() < 0.005).map_or(tr("Custom"), |(label, _, _)| *label)
}

fn aspects(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let current = aspect(menu.player.state(cx).number("video-aspect-override"));
    let locked = settings::get(cx).lock_ratio;
    Page::new(tr("Aspect ratio"))
        .rows(ASPECTS.map(|(label, value, _)| {
            let on_click = cx.listener(move |menu: &mut Menu, _, _, _| menu.player.set("video-aspect-override", value));
            choice_row(label, "", label == current, on_click)
        }))
        .row(separator())
        .row(toggle_row(
            icons::LOCK,
            tr("Lock window to it"),
            tr("The window keeps the shape of the video when you resize it, so there are never black bars around it. Not while it is maximized, snapped or in fullscreen."),
            locked,
            cx.listener(move |_, _, _, cx| settings::update(cx, |settings| settings.lock_ratio = !locked)),
            cx,
        ))
}

fn upscaling(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let upscaling = settings::get(cx).upscaling;
    let (sharpen, player) = (upscaling.sharpen, menu.player.clone());
    Page::new(tr("Upscaling"))
        .row(link_row(
            icons::UPSCALING,
            tr("Detail"),
            tr("How the fine structures of the picture are enlarged. This makes the greatest difference."),
            tr(upscaling.upscaler.label().0),
            cx.listener(|menu, _, _, cx| menu.push(upscalers, cx)),
        ))
        .row(link_row(
            icons::COLORS,
            tr("Colour"),
            tr("Most videos store colours more coarsely than brightness. This gives coloured areas cleaner edges."),
            tr(upscaling.chroma.label().0),
            cx.listener(|menu, _, _, cx| menu.push(chroma_upscalers, cx)),
        ))
        .row(icon_slider_row(
            icons::SHARPEN,
            tr("Sharpening"),
            tr("Makes edges crisper. Too much of it shows as bright outlines."),
            if sharpen > 0. { format!("{:.0} %", sharpen * 100.) } else { tr("Off").into() },
            Slider::new(tr("Sharpening"), (0., 2.), sharpen, 0.1, move |sharpen, _, cx| {
                settings::scale(&player, |settings| settings.upscaling.sharpen = sharpen, cx);
            }),
        ))
}

fn upscalers(_: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let current = settings::get(cx).upscaling.upscaler;
    Page::new(tr("Detail")).rows(Upscaler::ALL.map(|upscaler| {
        let (label, hint) = upscaler.label();
        let on_click = cx.listener(move |menu: &mut Menu, _, _, cx| {
            settings::scale(&menu.player, |settings| settings.upscaling.upscaler = upscaler, cx);
        });
        hint_choice_row(label, tr(label), tr(hint), upscaler == current, on_click)
    }))
}

fn chroma_upscalers(_: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let current = settings::get(cx).upscaling.chroma;
    Page::new(tr("Colour")).rows(ChromaUpscaler::ALL.map(|chroma| {
        let (label, hint) = chroma.label();
        let on_click = cx.listener(move |menu: &mut Menu, _, _, cx| {
            settings::scale(&menu.player, |settings| settings.upscaling.chroma = chroma, cx);
        });
        hint_choice_row(label, tr(label), tr(hint), chroma == current, on_click)
    }))
}

fn hdr(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let state = menu.player.state(cx);
    Page::new(tr("HDR"))
        .row(link_row(
            icons::HDR,
            tr("Tone mapping"),
            tr("The method that brings very bright parts down to what your screen can show. Automatic suits most videos."),
            choices::label(TONE_MAPPING, &state.text("tone-mapping")),
            cx.listener(|menu, _, _, cx| {
                menu.push(choices::page(tr("Tone mapping"), "tone-mapping", TONE_MAPPING), cx);
            }),
        ))
        .row(link_row(
            icons::PICTURE,
            tr("Screen peak"),
            tr("The greatest brightness of your screen in nits, for HDR videos that look too dark or too bright. Leave it on Automatic when HDR is off in Windows, as it changes normal videos as well."),
            choices::label(PEAKS, &state.text("target-peak")),
            cx.listener(|menu, _, _, cx| menu.push(choices::page(tr("Screen peak"), "target-peak", PEAKS), cx)),
        ))
        .row(note_row(tr("How videos brighter than your screen are fitted to it")))
}
