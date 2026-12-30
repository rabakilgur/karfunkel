//! Translates key presses into mpv's names for them.

use gpui::{Keystroke, SharedString};

use crate::language::{Text, tr};

/// The key as `input.conf` writes it, for example `Ctrl+RIGHT`, `F` or `[`. `None` for keys mpv does not know, and for those that belong to Windows.
pub fn mpv_key(keystroke: &Keystroke) -> Option<String> {
    let modifiers = &keystroke.modifiers;
    let special = special_name(&keystroke.key);
    if modifiers.platform || (modifiers.alt && matches!(&*keystroke.key, "f4" | "space")) {
        return None;
    }
    let typed = keystroke.key_char.as_deref().filter(|text| text.chars().count() == 1);
    let mut name = String::new();
    // AltGr arrives as Ctrl and Alt and is already part of the character.
    let alt_gr = special.is_none() && typed.is_some() && modifiers.control && modifiers.alt;
    if modifiers.control && !alt_gr {
        name += "Ctrl+";
    }
    if modifiers.alt && !alt_gr {
        name += "Alt+";
    }
    if let Some(special) = special {
        if modifiers.shift {
            name += "Shift+";
        }
        return Some(name + &special);
    }
    // The typed character already contains Shift; without one, mpv works out the capital itself.
    let key = match typed {
        Some(typed) => typed,
        None if keystroke.key.chars().count() == 1 => {
            if modifiers.shift {
                name += "Shift+";
            }
            &keystroke.key
        }
        None => return None,
    };
    Some(name + key)
}

/// The keys that type no character: GPUI's name, mpv's, and what is written on them.
const SPECIAL: [(&str, &str, Text); 17] = [
    ("space", "SPACE", tr("Space")),
    ("enter", "ENTER", tr("Enter")),
    ("tab", "TAB", tr("Tab")),
    ("backspace", "BS", tr("Backspace")),
    ("delete", "DEL", tr("Del")),
    ("insert", "INS", tr("Ins")),
    ("home", "HOME", tr("Home")),
    ("end", "END", tr("End")),
    ("pageup", "PGUP", tr("Page Up")),
    ("pagedown", "PGDWN", tr("Page Down")),
    ("escape", "ESC", tr("Esc")),
    ("left", "LEFT", tr("←")),
    ("right", "RIGHT", tr("→")),
    ("up", "UP", tr("↑")),
    ("down", "DOWN", tr("↓")),
    ("menu", "MENU", tr("Menu key")),
    ("#", "SHARP", tr("#")),
];

/// What the window sends for the mouse, without modifiers. It handles the first three itself.
const MOUSE: [(&str, Text); 8] = [
    ("MBTN_LEFT", tr("Click")),
    ("MBTN_LEFT_DBL", tr("Double-click")),
    ("MBTN_RIGHT", tr("Right-click")),
    ("MBTN_MID", tr("Middle mouse button")),
    ("MBTN_BACK", tr("Back button")),
    ("MBTN_FORWARD", tr("Forward button")),
    ("WHEEL_UP", tr("Wheel up")),
    ("WHEEL_DOWN", tr("Wheel down")),
];

fn special_name(key: &str) -> Option<String> {
    if let Some((_, name, _)) = SPECIAL.iter().find(|(gpui, ..)| *gpui == key) {
        return Some((*name).into());
    }
    let number = key.strip_prefix('f')?.parse::<u8>().ok()?;
    Some(format!("F{number}"))
}

/// What to press for a key as `input.conf` writes it: the labels of the keys to hold together, once for each step, as in `g-s` one follows the other. `None` if the window never sends it.
pub fn key_labels(name: &str) -> Option<Vec<Vec<SharedString>>> {
    let steps =
        name.split_once('-').filter(|(first, rest)| !first.is_empty() && !first.ends_with('+') && !rest.is_empty());
    if let Some((first, rest)) = steps {
        return Some([key_labels(first)?, key_labels(rest)?].concat());
    }
    if let Some((_, label)) = MOUSE.iter().find(|(mouse, _)| *mouse == name) {
        return Some(vec![vec![(*label).into()]]);
    }
    let (mut key, mut control, mut alt, mut shift) = (name, false, false, false);
    while let Some((modifier, rest)) = key.split_once('+').filter(|(_, rest)| !rest.is_empty()) {
        match modifier {
            "Ctrl" => control = true,
            "Alt" => alt = true,
            "Shift" => shift = true,
            _ => return None,
        }
        key = rest;
    }
    let mut characters = key.chars();
    let label = match (characters.next()?, characters.next()) {
        (character, None) => {
            shift |= character.is_uppercase();
            // "ß" has no capital of one letter.
            let capital = character.to_uppercase();
            if capital.len() == 1 { capital.to_string() } else { key.into() }.into()
        }
        ('F', Some(_)) if key[1..].parse::<u8>().is_ok() => SharedString::from(key.to_owned()),
        _ => SPECIAL.iter().find(|(_, special, _)| *special == key)?.2.into(),
    };
    // Windows keeps these.
    if alt && matches!(key, "F4" | "SPACE") {
        return None;
    }
    let held = [(control, tr("Ctrl")), (alt, tr("Alt")), (shift, tr("Shift"))];
    Some(vec![held.into_iter().filter(|(held, _)| *held).map(|(_, label)| label.into()).chain([label]).collect()])
}

#[cfg(test)]
mod tests {
    use gpui::Modifiers;

    use super::*;

    fn name(modifiers: &str, key: &str, typed: Option<&str>) -> Option<String> {
        let held = |name| modifiers.contains(name);
        mpv_key(&Keystroke {
            modifiers: Modifiers {
                control: held("ctrl"),
                alt: held("alt"),
                shift: held("shift"),
                platform: held("win"),
                function: false,
            },
            key: key.into(),
            key_char: typed.map(str::to_owned),
        })
    }

    #[test]
    fn keys_have_mpv_names() {
        let cases = [
            ("", "f", Some("f"), "f"),
            ("shift", "f", Some("F"), "F"),
            ("", "space", Some(" "), "SPACE"),
            ("shift", "left", None, "Shift+LEFT"),
            ("ctrl shift", "backspace", None, "Ctrl+Shift+BS"),
            ("ctrl", "h", None, "Ctrl+h"),
            ("ctrl shift", "a", None, "Ctrl+Shift+a"),
            ("alt", "1", Some("1"), "Alt+1"),
            ("", "f11", None, "F11"),
            ("", "pagedown", None, "PGDWN"),
            ("", "menu", None, "MENU"),
            // A German keyboard: AltGr+8, AltGr+0 and the key beside Enter.
            ("ctrl alt", "8", Some("["), "["),
            ("ctrl alt", "0", Some("}"), "}"),
            ("", "#", Some("#"), "SHARP"),
            ("", "ö", Some("ö"), "ö"),
            ("ctrl", "+", None, "Ctrl++"),
        ];
        for (modifiers, key, typed, expected) in cases {
            assert_eq!(name(modifiers, key, typed).as_deref(), Some(expected), "{modifiers} {key}");
        }
    }

    #[test]
    fn keys_are_called_what_is_written_on_them() {
        let cases = [
            ("j", "J"),
            ("J", "Shift J"),
            ("?", "?"),
            ("ß", "ß"),
            ("SHARP", "#"),
            ("Shift+Ctrl+LEFT", "Ctrl Shift ←"),
            ("Alt++", "Alt +"),
            ("Alt+-", "Alt -"),
            ("-", "-"),
            ("F8", "F8"),
            ("g-S", "G, Shift S"),
            ("Ctrl+x-Ctrl+s", "Ctrl X, Ctrl S"),
            ("WHEEL_UP", "Wheel up"),
        ];
        for (name, expected) in cases {
            let steps = key_labels(name).unwrap_or_default();
            assert_eq!(steps.iter().map(|keys| keys.join(" ")).collect::<Vec<_>>().join(", "), expected, "{name}");
        }
        for name in ["KP1", "PLAY", "Ctrl+WHEEL_UP", "Meta+a", "Alt+F4", "FORWARD", ""] {
            assert_eq!(key_labels(name), None, "{name}");
        }
    }

    #[test]
    fn windows_keeps_its_own_keys() {
        assert_eq!(name("alt", "f4", None), None);
        assert_eq!(name("alt", "space", Some(" ")), None);
        assert_eq!(name("win", "d", Some("d")), None);
        assert_eq!(name("", "unknown", None), None);
    }
}
