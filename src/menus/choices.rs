//! Pages that offer the values of one mpv property.

use gpui::{Context, Window};

use super::{Menu, Page};
use crate::{settings, widgets::hint_choice_row};

/// A label, a hint and a value the way `mpv.conf` writes it.
pub type Choice = (&'static str, &'static str, &'static str);

/// The label of a value, for the row that leads to the page.
pub fn label(choices: &[Choice], value: &str) -> &'static str {
    choices.iter().find(|(_, _, choice)| *choice == value).map_or("Custom", |(label, _, _)| label)
}

/// Stays open after a choice, so that it is easy to compare them.
pub fn page(
    title: &'static str,
    property: &'static str,
    choices: &'static [Choice],
) -> impl Fn(&mut Menu, &mut Window, &mut Context<Menu>) -> Page {
    move |menu, _, cx| {
        let current = menu.player.state(cx).text(property);
        Page::new(title).rows(choices.iter().map(|&(label, hint, value)| {
            let on_click =
                cx.listener(move |menu: &mut Menu, _, _, cx| settings::set(&menu.player, property, value, cx));
            hint_choice_row(label, label, hint, current == value, on_click)
        }))
    }
}
