//! Translates key presses into mpv's names for them.

use gpui::Keystroke;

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

fn special_name(key: &str) -> Option<String> {
    let name = match key {
        "space" => "SPACE",
        "enter" => "ENTER",
        "tab" => "TAB",
        "backspace" => "BS",
        "delete" => "DEL",
        "insert" => "INS",
        "home" => "HOME",
        "end" => "END",
        "pageup" => "PGUP",
        "pagedown" => "PGDWN",
        "escape" => "ESC",
        "left" => "LEFT",
        "right" => "RIGHT",
        "up" => "UP",
        "down" => "DOWN",
        "menu" => "MENU",
        "#" => "SHARP",
        _ => {
            let number = key.strip_prefix('f')?.parse::<u8>().ok()?;
            return Some(format!("F{number}"));
        }
    };
    Some(name.into())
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
    fn windows_keeps_its_own_keys() {
        assert_eq!(name("alt", "f4", None), None);
        assert_eq!(name("alt", "space", Some(" ")), None);
        assert_eq!(name("win", "d", Some("d")), None);
        assert_eq!(name("", "unknown", None), None);
    }
}
