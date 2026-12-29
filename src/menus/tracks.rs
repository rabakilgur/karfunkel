//! The popovers of the subtitle, audio and picture buttons. Task F fills them.

use gpui::{Context, Window};

use super::{Menu, Page};
use crate::widgets::note_row;

pub fn subtitles(_: &mut Menu, _: &mut Window, _: &mut Context<Menu>) -> Page {
    Page::new("Subtitles").row(note_row("No subtitles"))
}

pub fn audio(_: &mut Menu, _: &mut Window, _: &mut Context<Menu>) -> Page {
    Page::new("Audio").row(note_row("No audio tracks"))
}

pub fn picture(_: &mut Menu, _: &mut Window, _: &mut Context<Menu>) -> Page {
    Page::new("Picture").row(note_row("No picture settings"))
}
