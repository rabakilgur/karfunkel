//! The popover of the picture button.

use gpui::{Context, Window};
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
    player::state::TrackKind,
    settings,
    widgets::{
        Slider, action_row, choice_row, hint_choice_row, icon_slider_row, link_row, note_row, slider_row, toggle_row,
    },
};

/// The properties of the "Colours" page, all from -100 to 100.
const COLORS: [(&str, &str); 5] = [
    ("Brightness", "brightness"),
    ("Contrast", "contrast"),
    ("Saturation", "saturation"),
    ("Gamma", "gamma"),
    ("Hue", "hue"),
];

/// What `video-aspect-override` takes, and the ratio it reports.
const ASPECTS: [(&str, &str, f64); 5] = [
    ("Automatic", "no", -2.),
    ("16:9", "16:9", 16. / 9.),
    ("4:3", "4:3", 4. / 3.),
    ("2.39:1", "2.39:1", 2.39),
    ("1:1", "1:1", 1.),
];

const ROTATIONS: &[Choice] = &[("None", "", "0"), ("90°", "", "90"), ("180°", "", "180"), ("270°", "", "270")];

const DEINTERLACE: &[Choice] = &[
    ("Off", "", "no"),
    ("Automatic", "Where the video says it is interlaced", "auto"),
    ("Always", "If you still see combs on movements", "yes"),
];

const TONE_MAPPING: &[Choice] = &[
    ("Automatic", "", "auto"),
    ("Spline", "Even contrast, a good start", "spline"),
    ("BT.2390", "The standard for HDR on dimmer screens", "bt.2390"),
    ("BT.2446a", "For well mastered films", "bt.2446a"),
    ("ST 2094-40", "Follows HDR10+ scene by scene", "st2094-40"),
    ("Hable", "Keeps detail in lights and shadows", "hable"),
    ("Mobius", "Keeps colours true", "mobius"),
    ("Reinhard", "Simple and bright", "reinhard"),
    ("Clip", "Cuts off what is too bright", "clip"),
];

const PEAKS: &[Choice] = &[
    ("Automatic", "", "auto"),
    ("100 nits", "", "100"),
    ("200 nits", "", "200"),
    ("300 nits", "", "300"),
    ("400 nits", "", "400"),
    ("600 nits", "", "600"),
    ("1000 nits", "", "1000"),
    ("1500 nits", "", "1500"),
];

/// The ways to smoother motion, and whether mpv blends for them.
const MOTIONS: [(&str, &str, bool, Interpolation); 5] = [
    ("Off", "The frames of the video", false, Interpolation::Off),
    ("Blend", "Mixes two frames, easy on the GPU", true, Interpolation::Off),
    ("RIFE fast", "New frames, mid-range GPUs", false, Interpolation::Fast),
    ("RIFE balanced", "Fewer errors around edges", false, Interpolation::Balanced),
    ("RIFE quality", "Finest motion, strong GPUs", false, Interpolation::Quality),
];

pub fn picture(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let state = menu.player.state(cx);
    let page = Page::new("Picture");
    if !state.tracks.iter().any(|track| track.kind == TrackKind::Video) {
        return page.row(note_row("This file has no picture"));
    }
    let changed = COLORS.iter().any(|(_, property)| state.number(property) != 0.);
    let (fills, deband) = (state.number("panscan") > 0., state.is_on("deband"));
    let rotation = choices::label(ROTATIONS, &state.text("video-rotate"));
    let deinterlace = choices::label(DEINTERLACE, &state.text("deinterlace"));
    let tone_mapping = choices::label(TONE_MAPPING, &state.text("tone-mapping"));
    let aspect = aspect(state.number("video-aspect-override"));
    let upscaling = settings::get(cx).upscaling;
    let upscaler = match upscaling.upscaler {
        Upscaler::Off if upscaling != Default::default() => "On",
        upscaler => upscaler.label().0,
    };
    page.row(link_row(
        icons::UPSCALING,
        "Upscaling",
        upscaler,
        cx.listener(|menu, _, _, cx| menu.push(self::upscaling, cx)),
    ))
    .row(link_row(
        icons::MOTION,
        "Smooth motion",
        MOTIONS[motion(menu, cx)].0,
        cx.listener(|menu, _, _, cx| menu.push(motions, cx)),
    ))
    .row(link_row(
        icons::COLORS,
        "Colours",
        if changed { "Changed" } else { "Original" },
        cx.listener(|menu, _, _, cx| menu.push(colors, cx)),
    ))
    .row(link_row(icons::ASPECT, "Aspect ratio", aspect, cx.listener(|menu, _, _, cx| menu.push(aspects, cx))))
    .row(link_row(
        icons::ROTATE,
        "Rotate",
        rotation,
        cx.listener(|menu, _, _, cx| menu.push(choices::page("Rotate", "video-rotate", ROTATIONS), cx)),
    ))
    .row(link_row(
        icons::DEINTERLACE,
        "Deinterlace",
        deinterlace,
        cx.listener(|menu, _, _, cx| menu.push(choices::page("Deinterlace", "deinterlace", DEINTERLACE), cx)),
    ))
    .row(link_row(icons::HDR, "HDR", tone_mapping, cx.listener(|menu, _, _, cx| menu.push(hdr, cx))))
    .row(toggle_row(
        icons::FILL,
        "Zoom to fill",
        fills,
        cx.listener(move |menu, _, _, _| menu.player.set("panscan", if fills { 0. } else { 1. })),
        cx,
    ))
    .row(toggle_row(
        icons::DEBAND,
        "Remove banding",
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
    Page::new("Smooth motion").rows(MOTIONS.iter().enumerate().map(|(index, &(label, hint, blend, interpolation))| {
        let on_click = cx.listener(move |menu: &mut Menu, _, _, cx| {
            settings::smooth(&menu.player, blend, interpolation, cx);
        });
        hint_choice_row(label, label, hint, index == current, on_click)
    }))
}

fn colors(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let state = menu.player.state(cx);
    let sliders = COLORS.map(|(label, property)| {
        let (value, player) = (state.number(property), menu.player.clone());
        let on_change =
            move |value: f64, _: &mut Window, cx: &mut gpui::App| settings::set(&player, property, value, cx);
        slider_row(label, format!("{value:.0}"), Slider::new(label, (-100., 100.), value, 1., on_change))
    });
    Page::new("Colours").rows(sliders).row(action_row(
        icons::UNDO,
        "Reset",
        cx.listener(|menu, _, _, cx| {
            for (_, property) in COLORS {
                settings::set(&menu.player, property, 0., cx);
            }
        }),
    ))
}

fn aspect(ratio: f64) -> &'static str {
    let ratio = if ratio > 0. { ratio } else { -2. };
    ASPECTS.iter().find(|(_, _, other)| (ratio - other).abs() < 0.005).map_or("Custom", |(label, _, _)| label)
}

fn aspects(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let current = aspect(menu.player.state(cx).number("video-aspect-override"));
    Page::new("Aspect ratio").rows(ASPECTS.map(|(label, value, _)| {
        let on_click = cx.listener(move |menu: &mut Menu, _, _, _| menu.player.set("video-aspect-override", value));
        choice_row(label, "", label == current, on_click)
    }))
}

fn upscaling(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let upscaling = settings::get(cx).upscaling;
    let (sharpen, player) = (upscaling.sharpen, menu.player.clone());
    Page::new("Upscaling")
        .row(link_row(
            icons::UPSCALING,
            "Detail",
            upscaling.upscaler.label().0,
            cx.listener(|menu, _, _, cx| menu.push(upscalers, cx)),
        ))
        .row(link_row(
            icons::COLORS,
            "Colour",
            upscaling.chroma.label().0,
            cx.listener(|menu, _, _, cx| menu.push(chroma_upscalers, cx)),
        ))
        .row(icon_slider_row(
            icons::SHARPEN,
            "Sharpening",
            if sharpen > 0. { format!("{:.0} %", sharpen * 100.) } else { "Off".into() },
            Slider::new("Sharpening", (0., 2.), sharpen, 0.1, move |sharpen, _, cx| {
                settings::scale(&player, |settings| settings.upscaling.sharpen = sharpen, cx);
            }),
        ))
}

fn upscalers(_: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let current = settings::get(cx).upscaling.upscaler;
    Page::new("Detail").rows(Upscaler::ALL.map(|upscaler| {
        let (label, hint) = upscaler.label();
        let on_click = cx.listener(move |menu: &mut Menu, _, _, cx| {
            settings::scale(&menu.player, |settings| settings.upscaling.upscaler = upscaler, cx);
        });
        hint_choice_row(label, label, hint, upscaler == current, on_click)
    }))
}

fn chroma_upscalers(_: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let current = settings::get(cx).upscaling.chroma;
    Page::new("Colour").rows(ChromaUpscaler::ALL.map(|chroma| {
        let (label, hint) = chroma.label();
        let on_click = cx.listener(move |menu: &mut Menu, _, _, cx| {
            settings::scale(&menu.player, |settings| settings.upscaling.chroma = chroma, cx);
        });
        hint_choice_row(label, label, hint, chroma == current, on_click)
    }))
}

fn hdr(menu: &mut Menu, _: &mut Window, cx: &mut Context<Menu>) -> Page {
    let state = menu.player.state(cx);
    Page::new("HDR")
        .row(link_row(
            icons::HDR,
            "Tone mapping",
            choices::label(TONE_MAPPING, &state.text("tone-mapping")),
            cx.listener(|menu, _, _, cx| {
                menu.push(choices::page("Tone mapping", "tone-mapping", TONE_MAPPING), cx);
            }),
        ))
        .row(link_row(
            icons::PICTURE,
            "Screen peak",
            choices::label(PEAKS, &state.text("target-peak")),
            cx.listener(|menu, _, _, cx| menu.push(choices::page("Screen peak", "target-peak", PEAKS), cx)),
        ))
        .row(note_row("How videos brighter than your screen are fitted to it"))
}
